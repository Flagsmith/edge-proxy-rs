use crate::cache::{EnvironmentsCache, LocalMemEnvironmentsCache};
use crate::config::settings::AppSettings;
use crate::environments::{
    EnvironmentDocumentSource, EnvironmentIndex, EnvironmentKeys, EnvironmentSource,
};
use crate::error::{EdgeProxyError, Result, error_chain};
use crate::identities::{IdentityStore, IdentityTracker};
use crate::models::{APIFeatureState, IdentityResponse, IdentityWithTraits, TraitModel};
use crate::services::feature_utils::{
    filter_out_disabled_flag_results, filter_out_server_key_only_flag_results,
    should_hide_disabled_flags,
};
use chrono::{DateTime, Utc};
use flagsmith_flag_engine::engine::get_evaluation_result;
use flagsmith_flag_engine::engine_eval::{FlagResult, add_identity_to_context};
use flagsmith_flag_engine::identities::Trait as FlagsmithTrait;
use reqwest::header::HeaderMap;
use reqwest::{Client, Url};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock};
use tracing::{debug, error, info, warn};

/// Identifies the proxy to the Flagsmith API, which breaks usage down by
/// `User-Agent` in the form `<name>/<version>`.
pub const USER_AGENT: &str = concat!("flagsmith-edge-proxy/", env!("CARGO_PKG_VERSION"));

pub struct EnvironmentService {
    pub cache: Arc<dyn EnvironmentsCache>,
    client: Client,
    pub settings: AppSettings,
    pub last_updated_at: Arc<RwLock<Option<DateTime<Utc>>>>,
    environments: EnvironmentIndex,
    on_demand: Mutex<HashSet<String>>,
    identity_store: Option<Arc<dyn IdentityStore>>,
    identity_tracker: Option<Arc<dyn IdentityTracker>>,
    environment_source: Option<Arc<dyn EnvironmentSource>>,
    environment_document_source: Option<Arc<dyn EnvironmentDocumentSource>>,
}

impl EnvironmentService {
    pub fn new(settings: AppSettings) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(settings.api_poll_timeout_seconds))
            .gzip(true)
            .user_agent(USER_AGENT)
            .build()
            .expect("Failed to create HTTP client");

        let environments = EnvironmentIndex::from_settings(&settings.environment_key_pairs);

        Self {
            cache: Arc::new(LocalMemEnvironmentsCache::new()),
            client,
            settings,
            last_updated_at: Arc::new(RwLock::new(None)),
            environments,
            on_demand: Mutex::default(),
            identity_store: None,
            identity_tracker: None,
            environment_source: None,
            environment_document_source: None,
        }
    }

    pub fn with_cache(settings: AppSettings, cache: Arc<dyn EnvironmentsCache>) -> Self {
        let mut service = Self::new(settings);
        service.cache = cache;
        service
    }

    pub fn with_identity_store(mut self, identity_store: Arc<dyn IdentityStore>) -> Self {
        self.identity_store = Some(identity_store);
        self
    }

    pub fn with_identity_tracker(mut self, identity_tracker: Arc<dyn IdentityTracker>) -> Self {
        self.identity_tracker = Some(identity_tracker);
        self
    }

    /// Supplies additional environments to serve.
    pub fn with_environment_source(
        mut self,
        environment_source: Arc<dyn EnvironmentSource>,
    ) -> Self {
        self.environment_source = Some(environment_source);
        self
    }

    pub fn with_environment_document_source(
        mut self,
        environment_document_source: Arc<dyn EnvironmentDocumentSource>,
    ) -> Self {
        self.environment_document_source = Some(environment_document_source);
        self
    }

    pub async fn load_if_unknown(&self, key: &str) -> Result<()> {
        let Some(source) = &self.environment_source else {
            return Ok(());
        };
        if self.environments.contains(key) {
            return Ok(());
        }

        let mut on_demand = self.on_demand.lock().await;
        if self.environments.contains(key) {
            return Ok(());
        }

        let found = source.find_environment(key).await.map_err(|_| {
            error!("Environment source lookup failed");
            EdgeProxyError::ServiceUnavailable("Environment source unavailable".to_string())
        })?;
        let Some((keys, document)) = found else {
            return Ok(());
        };
        let matches_key = key == keys.client_key
            || keys
                .server_keys
                .iter()
                .any(|server_key| server_key.key == key && server_key.is_valid());
        if matches_key && self.can_serve(&keys) && !self.environments.conflicts(&keys) {
            self.cache.put_environment(&keys.client_key, document).await;
            on_demand.insert(keys.client_key.clone());
            self.environments.insert(keys);
        }
        Ok(())
    }

    pub async fn refresh_environment_caches(&self) -> bool {
        let mut on_demand = self.on_demand.lock().await;
        let mut all_success = self.sync_environment_source(&mut on_demand).await;
        let environments: Vec<_> = self
            .environments
            .snapshot()
            .into_iter()
            .filter(|keys| !on_demand.contains(&keys.client_key))
            .collect();
        let mut source_documents = if let Some(source) = &self.environment_document_source {
            let client_keys: Vec<_> = environments
                .iter()
                .map(|keys| keys.client_key.as_str())
                .collect();
            Some(source.environment_documents(&client_keys).await)
        } else {
            None
        };

        for keys in environments {
            let document = if let Some(documents) = &mut source_documents {
                let Some(document) = documents.remove(&keys.client_key) else {
                    continue;
                };
                Ok(Arc::unwrap_or_clone(document))
            } else {
                self.fetch_environment(&keys).await
            };
            match document {
                Ok(document) => {
                    let changed = self.cache.put_environment(&keys.client_key, document).await;

                    if changed {
                        info!("Environment cache updated for key: {}", keys.client_key);
                    }
                }
                Err(e) => {
                    error!(
                        client_key = %keys.client_key,
                        error = %error_chain(&e),
                        "Failed to fetch environment"
                    );
                    all_success = false;
                }
            }
        }

        if all_success {
            let mut last_updated = self.last_updated_at.write().await;
            *last_updated = Some(Utc::now());
        }

        all_success
    }

    /// Stop serving an environment: requests presenting any of its keys
    /// are rejected, and everything cached for it is cleared.
    pub async fn remove_environment(&self, environment_key: &str) {
        let mut on_demand = self.on_demand.lock().await;
        let Some(keys) = self.environments.remove(environment_key) else {
            return;
        };
        on_demand.remove(&keys.client_key);
        self.cache.remove_environment(&keys.client_key).await;
        info!("Environment removed for key: {}", keys.client_key);
    }

    /// Bring the served environments in line with the environment source,
    /// when there is one. Returns false when the source fails, keeping the
    /// current set untouched — an outage can never wipe the proxy. An
    /// environment is removed only when a successful answer no longer
    /// lists it.
    async fn sync_environment_source(&self, on_demand: &mut HashSet<String>) -> bool {
        let Some(environment_source) = &self.environment_source else {
            return true;
        };

        let environments = match environment_source.environments().await {
            Ok(environments) => environments,
            Err(e) => {
                error!(
                    error = %error_chain(e.as_ref()),
                    "Failed to fetch environments from the environment source"
                );
                return false;
            }
        };

        let mut desired: Vec<EnvironmentKeys> = environments
            .into_iter()
            .filter(|keys| !on_demand.contains(&keys.client_key))
            .filter(|keys| {
                let usable = self.can_serve(keys);
                if !usable {
                    debug!(
                        "Skipping environment {}: no usable server-side key",
                        keys.client_key
                    );
                }
                usable
            })
            .collect();
        let mut all_success = true;
        for client_key in on_demand.iter() {
            match environment_source.find_environment(client_key).await {
                Ok(Some((keys, document)))
                    if keys.client_key == *client_key && self.can_serve(&keys) =>
                {
                    if !self.environments.conflicts(&keys) {
                        self.cache.put_environment(client_key, document).await;
                        desired.push(keys);
                    }
                }
                Ok(_) => {}
                Err(_) => {
                    error!("Environment source refresh lookup failed");
                    all_success = false;
                    if let Some(keys) = self.resolve(client_key) {
                        desired.push((*keys).clone());
                    }
                }
            }
        }
        let result = self.environments.sync_to(desired);

        for keys in &result.removed {
            on_demand.remove(&keys.client_key);
            self.cache.remove_environment(&keys.client_key).await;
            info!(
                "Environment removed by the environment source: {}",
                keys.client_key
            );
        }
        if result.changed > 0 || !result.removed.is_empty() {
            info!(
                "Environment source applied: {} changed, {} removed",
                result.changed,
                result.removed.len()
            );
        }

        all_success
    }

    fn can_serve(&self, keys: &EnvironmentKeys) -> bool {
        self.environment_document_source.is_some() || keys.valid_server_key().is_some()
    }

    pub fn resolve(&self, environment_key: &str) -> Option<Arc<EnvironmentKeys>> {
        self.environments.resolve(environment_key)
    }

    fn resolve_key(&self, environment_key: &str) -> Result<Arc<EnvironmentKeys>> {
        self.environments
            .resolve(environment_key)
            .ok_or_else(|| EdgeProxyError::FlagsmithUnknownKey(environment_key.to_string()))
    }

    async fn fetch_environment(&self, keys: &EnvironmentKeys) -> Result<serde_json::Value> {
        let if_modified_since = self
            .cache
            .get_environment(&keys.client_key)
            .await
            .as_deref()
            .and_then(compute_if_modified_since);

        let mut rejection = None;

        for upstream_environment_key in self.upstream_environment_keys(keys) {
            let fetched = match self
                .fetch_document(upstream_environment_key, if_modified_since.clone())
                .await
            {
                Ok(fetched) => fetched,
                Err(error) if is_key_rejection(&error) => {
                    rejection = Some(error);
                    continue;
                }
                Err(error) => return Err(error),
            };

            if rejection.is_some() {
                warn!(
                    environment_key = %keys.client_key,
                    "upstream rejected a configured server-side key; fetched with a later one"
                );
            }

            return match fetched {
                Some(document) => Ok(document),
                // 304: upstream confirmed the cached copy is current.
                None => self
                    .cache
                    .get_environment(&keys.client_key)
                    .await
                    .map(|arc| (*arc).clone())
                    .ok_or_else(|| {
                        EdgeProxyError::ServiceUnavailable("Cache inconsistency".to_string())
                    }),
            };
        }

        Err(rejection.unwrap_or_else(|| {
            EdgeProxyError::ServiceUnavailable(format!(
                "no active server-side key for environment {}",
                keys.client_key
            ))
        }))
    }

    fn upstream_environment_keys<'a>(&self, keys: &'a EnvironmentKeys) -> Vec<&'a str> {
        keys.server_keys
            .iter()
            .filter(|server_key| server_key.is_valid())
            .map(|server_key| server_key.key.as_str())
            .collect()
    }

    fn environment_document_url(&self) -> String {
        format!("{}/environment-document/", self.settings.api_url)
    }

    /// Fetch the (paginated) environment document for `environment_key`.
    /// Returns `Ok(None)` on 304 Not Modified.
    async fn fetch_document(
        &self,
        environment_key: &str,
        if_modified_since: Option<String>,
    ) -> Result<Option<serde_json::Value>> {
        let mut next_url = self.environment_document_url();
        let mut document: Option<serde_json::Value> = None;
        let started_at = Instant::now();
        let mut warned_slow = false;

        loop {
            self.warn_if_slow(started_at, &mut warned_slow);

            let mut request = self
                .client
                .get(&next_url)
                .header("X-Environment-Key", environment_key);
            // If-Modified-Since is meaningful only on the first request; the
            // upstream pagination cursor (page_id) drives subsequent fetches.
            if document.is_none() {
                if let Some(ref value) = if_modified_since {
                    request = request.header("If-Modified-Since", value);
                }
            }

            let response = request.send().await?;

            if document.is_none() && response.status() == reqwest::StatusCode::NOT_MODIFIED {
                return Ok(None);
            }

            response.error_for_status_ref()?;

            let next_link = parse_next_link(response.headers(), &self.settings.api_url)?;
            let body: serde_json::Value = response.json().await?;

            match document.as_mut() {
                None => document = Some(body),
                Some(base) => merge_paginated_overrides(base, body),
            }

            match next_link {
                Some(url) => next_url = url,
                None => break,
            }
        }

        document.map(Some).ok_or_else(|| {
            EdgeProxyError::ServiceUnavailable("environment-document returned no pages".to_string())
        })
    }

    fn warn_if_slow(&self, started_at: Instant, warned: &mut bool) {
        if *warned {
            return;
        }
        let poll_interval = Duration::from_secs(self.settings.api_poll_frequency_seconds);
        let elapsed = started_at.elapsed();
        if elapsed > poll_interval {
            warn!(
                elapsed_seconds = elapsed.as_secs_f64(),
                poll_frequency_seconds = self.settings.api_poll_frequency_seconds,
                "environment-document fetch exceeded the configured poll interval; \
                 raise api_poll_frequency_seconds or trim the environment"
            );
            *warned = true;
        }
    }

    pub async fn get_environment(&self, environment_key: &str) -> Result<Arc<serde_json::Value>> {
        let keys = self.resolve_key(environment_key)?;

        // Documents are cached under the client key, whichever key was presented
        self.cache
            .get_environment(&keys.client_key)
            .await
            .ok_or_else(|| EdgeProxyError::ServiceUnavailable("Environment not loaded".to_string()))
    }

    /// Get pre-serialized environment document bytes
    pub async fn get_environment_bytes(&self, environment_key: &str) -> Result<Arc<[u8]>> {
        let document = self.get_environment(environment_key).await?;
        Ok(serde_json::to_vec(&*document)?.into())
    }

    fn extract_server_key_only_ids(document: &serde_json::Value) -> Vec<u32> {
        document
            .get("project")
            .and_then(|p| p.get("server_key_only_feature_ids"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_u64().map(|n| n as u32))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn hide_flags(
        mut flag_results: Vec<FlagResult>,
        document: &serde_json::Value,
        keys: &EnvironmentKeys,
        environment_key: &str,
    ) -> Vec<FlagResult> {
        if should_hide_disabled_flags(document) {
            flag_results = filter_out_disabled_flag_results(flag_results);
        }
        if environment_key == keys.client_key {
            let server_key_only_ids = Self::extract_server_key_only_ids(document);
            flag_results =
                filter_out_server_key_only_flag_results(flag_results, &server_key_only_ids);
        }
        flag_results
    }

    pub async fn get_flags_response_data(
        &self,
        environment_key: &str,
        feature_name: Option<&str>,
    ) -> Result<Vec<APIFeatureState>> {
        let keys = self.resolve_key(environment_key)?;

        let context = self
            .cache
            .get_identity_free_context(&keys.client_key)
            .await
            .ok_or_else(|| {
                EdgeProxyError::ServiceUnavailable("Environment not loaded".to_string())
            })?;

        let evaluation_result = get_evaluation_result(&context);

        let mut flag_results: Vec<FlagResult> = evaluation_result.flags.into_values().collect();
        if let Some(name) = feature_name {
            flag_results.retain(|flag_result| flag_result.name == name);
        }

        let document = self
            .cache
            .get_environment(&keys.client_key)
            .await
            .ok_or_else(|| {
                EdgeProxyError::ServiceUnavailable("Environment not loaded".to_string())
            })?;
        let flag_results = Self::hide_flags(flag_results, &document, &keys, environment_key);
        if let Some(name) = feature_name {
            if flag_results.is_empty() {
                return Err(EdgeProxyError::FeatureNotFound(name.to_string()));
            }
        }

        Ok(flag_results.iter().map(Into::into).collect())
    }

    pub async fn get_identity_response_data(
        &self,
        identity: &IdentityWithTraits,
        environment_key: &str,
    ) -> Result<IdentityResponse> {
        let keys = self.resolve_key(environment_key)?;
        let response = match &self.identity_store {
            None => {
                self.evaluate_identity(
                    &keys,
                    environment_key,
                    &identity.identifier,
                    &identity.traits,
                    &[],
                    None,
                )
                .await?
            }
            Some(identity_store) => {
                self.evaluate_with_identity_store(
                    identity_store.as_ref(),
                    &keys,
                    environment_key,
                    identity,
                )
                .await?
            }
        };
        if let Some(identity_tracker) = &self.identity_tracker {
            identity_tracker.track(&keys.client_key, &identity.identifier, &response.flags);
        }
        Ok(response)
    }

    async fn evaluate_with_identity_store(
        &self,
        identity_store: &dyn IdentityStore,
        keys: &EnvironmentKeys,
        environment_key: &str,
        identity: &IdentityWithTraits,
    ) -> Result<IdentityResponse> {
        let environment = self
            .cache
            .get_environment(&keys.client_key)
            .await
            .ok_or_else(|| {
                EdgeProxyError::ServiceUnavailable("Environment not loaded".to_string())
            })?;
        let traits = identity_store
            .sync_traits(&environment, identity, keys.key_type(environment_key))
            .await;
        self.evaluate_identity(
            keys,
            environment_key,
            &identity.identifier,
            &traits.traits,
            &traits.system_traits,
            traits.hash_key.as_deref(),
        )
        .await
    }

    async fn evaluate_identity(
        &self,
        keys: &EnvironmentKeys,
        environment_key: &str,
        identifier: &str,
        traits: &[TraitModel],
        system_traits: &[TraitModel],
        hash_key: Option<&str>,
    ) -> Result<IdentityResponse> {
        // Get pre-computed context from cache
        let context = self
            .cache
            .get_context(&keys.client_key)
            .await
            .ok_or_else(|| {
                EdgeProxyError::ServiceUnavailable("Environment not loaded".to_string())
            })?;

        let flagsmith_traits: Vec<FlagsmithTrait> = traits
            .iter()
            .filter(|t| !t.trait_value.is_null())
            .filter(|t| !system_traits.iter().any(|s| s.trait_key == t.trait_key))
            .chain(system_traits)
            .map(Into::into)
            .collect();

        let mut context_with_identity =
            add_identity_to_context(&context, identifier, &flagsmith_traits);
        if let (Some(hash_key), Some(identity)) = (hash_key, &mut context_with_identity.identity) {
            identity.key = hash_key.to_string();
        }

        let evaluation_result = get_evaluation_result(&context_with_identity);

        let document = self
            .cache
            .get_environment(&keys.client_key)
            .await
            .ok_or_else(|| {
                EdgeProxyError::ServiceUnavailable("Environment not loaded".to_string())
            })?;
        let flag_results = Self::hide_flags(
            evaluation_result.flags.into_values().collect(),
            &document,
            keys,
            environment_key,
        );

        let response_traits = if document["hide_sensitive_data"] == true {
            Vec::new()
        } else {
            traits.iter().map(|t| t.to_response_json()).collect()
        };
        Ok(IdentityResponse {
            flags: flag_results.iter().map(Into::into).collect(),
            traits: response_traits,
        })
    }

    pub async fn poll_environments(self: Arc<Self>) {
        let mut interval = tokio::time::interval(Duration::from_secs(
            self.settings.api_poll_frequency_seconds,
        ));
        // The first tick completes immediately; the caller has already done
        // the initial refresh, so consume it to poll one full period later.
        interval.tick().await;

        loop {
            interval.tick().await;
            debug!("Polling environments...");
            self.refresh_environment_caches().await;
        }
    }
}

fn is_key_rejection(error: &EdgeProxyError) -> bool {
    let EdgeProxyError::HttpError(error) = error else {
        return false;
    };
    matches!(
        error.status(),
        Some(reqwest::StatusCode::UNAUTHORIZED | reqwest::StatusCode::FORBIDDEN)
    )
}

/// Format the cached document's `updated_at` as an RFC 2822 `If-Modified-Since`
/// value. Returns `None` if the field is missing or unparseable.
fn compute_if_modified_since(cached_doc: &serde_json::Value) -> Option<String> {
    cached_doc
        .get("updated_at")
        .and_then(|v| v.as_str())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.to_rfc2822())
}

/// Append `identity_overrides` from a follow-up page onto the page-1 base.
///
/// Subsequent pages echo back the same `project`, `feature_states`, etc.,
/// so merging is purely an extend of the override array.
fn merge_paginated_overrides(base: &mut serde_json::Value, page: serde_json::Value) {
    let serde_json::Value::Object(mut page_obj) = page else {
        return;
    };
    let Some(serde_json::Value::Array(mut new_overrides)) = page_obj.remove("identity_overrides")
    else {
        return;
    };
    if new_overrides.is_empty() {
        return;
    }

    let Some(base_obj) = base.as_object_mut() else {
        return;
    };
    let entry = base_obj
        .entry("identity_overrides")
        .or_insert_with(|| serde_json::Value::Array(Vec::new()));

    if let serde_json::Value::Array(arr) = entry {
        arr.append(&mut new_overrides);
    }
}

/// Parse the `Link` response header for the next-page URL (RFC 5988).
///
fn parse_next_link(headers: &HeaderMap, api_url: &str) -> Result<Option<String>> {
    let Ok(base) = Url::parse(api_url) else {
        return Ok(None);
    };

    for header_value in headers.get_all(reqwest::header::LINK).iter() {
        let Ok(raw) = header_value.to_str() else {
            return Ok(None);
        };
        for segment in raw.split(',') {
            let segment = segment.trim();
            let target = match (segment.find('<'), segment.find('>')) {
                (Some(start), Some(end)) if end > start + 1 => &segment[start + 1..end],
                _ => continue,
            };
            let params = &segment[segment.find('>').unwrap() + 1..];
            if !is_next_rel(params) {
                continue;
            }
            let Ok(absolute) = base.join(target) else {
                continue;
            };
            if absolute.origin() != base.origin() {
                return Err(EdgeProxyError::ServiceUnavailable(format!(
                    "refusing cross-origin pagination link {absolute}"
                )));
            }
            return Ok(Some(absolute.into()));
        }
    }
    Ok(None)
}

fn is_next_rel(params: &str) -> bool {
    params.split(';').any(|param| {
        let param = param.trim();
        let Some(value) = param.strip_prefix("rel") else {
            return false;
        };
        let value = value.trim_start();
        let Some(value) = value.strip_prefix('=') else {
            return false;
        };
        let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
        value
            .split_ascii_whitespace()
            .any(|rel| rel.eq_ignore_ascii_case("next"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderMap, HeaderValue, LINK};

    fn link(value: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(LINK, HeaderValue::from_str(value).unwrap());
        h
    }

    #[test]
    fn parse_next_link_relative() {
        let headers = link(
            "</api/v1/environment-document/?page_id=identity_override%3A1%3Aabc>; rel=\"next\"",
        );
        let next = parse_next_link(&headers, "https://edge.api.flagsmith.com/api/v1").unwrap();
        assert_eq!(
            next.unwrap(),
            "https://edge.api.flagsmith.com/api/v1/environment-document/?page_id=identity_override%3A1%3Aabc"
        );
    }

    #[test]
    fn parse_next_link_absolute_same_origin() {
        let headers = link(
            "<https://edge.api.flagsmith.com/api/v1/environment-document/?page_id=x>; rel=\"next\"",
        );
        let next = parse_next_link(&headers, "https://edge.api.flagsmith.com/api/v1").unwrap();
        assert_eq!(
            next.unwrap(),
            "https://edge.api.flagsmith.com/api/v1/environment-document/?page_id=x"
        );
    }

    #[test]
    fn parse_next_link_rejects_cross_origin() {
        let headers =
            link("<https://example.test/api/v1/environment-document/?page_id=x>; rel=\"next\"");
        assert!(parse_next_link(&headers, "https://edge.api.flagsmith.com/api/v1").is_err());
    }

    #[test]
    fn parse_next_link_picks_next_among_multiple_rels() {
        let headers = link("</api/v1/page/prev>; rel=\"prev\", </api/v1/page/next>; rel=\"next\"");
        let next = parse_next_link(&headers, "https://edge.api.flagsmith.com/api/v1").unwrap();
        assert_eq!(
            next.unwrap(),
            "https://edge.api.flagsmith.com/api/v1/page/next"
        );
    }

    #[test]
    fn parse_next_link_returns_none_when_only_other_rels() {
        let headers = link("</prev>; rel=\"prev\", </self>; rel=\"self\"");
        assert!(
            parse_next_link(&headers, "https://edge.api.flagsmith.com/api/v1")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn parse_next_link_handles_unquoted_rel() {
        let headers = link("</api/v1/page/next>; rel=next");
        let next = parse_next_link(&headers, "https://edge.api.flagsmith.com/api/v1").unwrap();
        assert_eq!(
            next.unwrap(),
            "https://edge.api.flagsmith.com/api/v1/page/next"
        );
    }

    #[test]
    fn merge_paginated_overrides_appends() {
        let mut base = serde_json::json!({
            "identity_overrides": [{"identifier": "a"}],
            "feature_states": []
        });
        let page = serde_json::json!({
            "identity_overrides": [{"identifier": "b"}, {"identifier": "c"}]
        });
        merge_paginated_overrides(&mut base, page);
        let arr = base["identity_overrides"].as_array().unwrap();
        assert_eq!(arr.len(), 3);
        assert_eq!(arr[0]["identifier"], "a");
        assert_eq!(arr[1]["identifier"], "b");
        assert_eq!(arr[2]["identifier"], "c");
    }

    #[test]
    fn merge_paginated_overrides_creates_array_when_missing() {
        let mut base = serde_json::json!({"feature_states": []});
        let page = serde_json::json!({"identity_overrides": [{"identifier": "a"}]});
        merge_paginated_overrides(&mut base, page);
        assert_eq!(base["identity_overrides"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn merge_paginated_overrides_noop_when_page_has_none() {
        let mut base = serde_json::json!({"identity_overrides": [{"identifier": "a"}]});
        let page = serde_json::json!({"identity_overrides": []});
        merge_paginated_overrides(&mut base, page);
        assert_eq!(base["identity_overrides"].as_array().unwrap().len(), 1);
    }
}
