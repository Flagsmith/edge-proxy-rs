use crate::routes::{ENVIRONMENT_DOCUMENT_PATH, FLAGS_PATH, IDENTITIES_PATH};
use crate::state::AppState;
use crate::usage::Resource;
use axum::extract::{MatchedPath, Request, State};
use axum::middleware::Next;
use axum::response::Response;

/// Count a request once the handler has answered: only a 2xx is usage.
pub async fn track_usage(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let Some(tracker) = &state.usage else {
        return next.run(request).await;
    };
    let resource = request
        .extensions()
        .get::<MatchedPath>()
        .and_then(|path| resource_for(path.as_str()));
    let environment_keys = request
        .headers()
        .get("X-Environment-Key")
        .and_then(|value| value.to_str().ok())
        .and_then(|key| state.environments.resolve(key));

    let response = next.run(request).await;

    if !response.status().is_success() {
        return response;
    }
    if let (Some(resource), Some(environment_keys)) = (resource, environment_keys) {
        tracker.track(&environment_keys.client_key, resource);
    }
    response
}

fn resource_for(route: &str) -> Option<Resource> {
    match route {
        FLAGS_PATH => Some(Resource::Flags),
        IDENTITIES_PATH => Some(Resource::Identities),
        ENVIRONMENT_DOCUMENT_PATH => Some(Resource::EnvironmentDocument),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::config::settings::{AppSettings, EnvironmentKeyPair};
    use crate::routes::{Hooks, create_router_with_hooks};
    use crate::usage::{Resource, UsageTracker};
    use axum::http::StatusCode;
    use axum_test::TestServer;
    use parking_lot::Mutex;
    use serde_json::{Value, json};
    use std::sync::Arc;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const CLIENT_KEY: &str = "config_client_key";
    const SERVER_KEY: &str = "ser.config_key";

    /// Remembers every call, in order.
    #[derive(Default)]
    struct RecordingTracker {
        calls: Mutex<Vec<(String, Resource)>>,
    }

    impl UsageTracker for RecordingTracker {
        fn track(&self, client_key: &str, resource: Resource) {
            self.calls.lock().push((client_key.to_string(), resource));
        }
    }

    impl RecordingTracker {
        fn calls(&self) -> Vec<(String, Resource)> {
            self.calls.lock().clone()
        }
    }

    fn environment_key_pair(client_side_key: &str, server_side_key: &str) -> EnvironmentKeyPair {
        EnvironmentKeyPair {
            client_side_key: client_side_key.to_string(),
            server_side_key: server_side_key.to_string(),
        }
    }

    fn document_body() -> Value {
        json!({
            "id": 1,
            "api_key": CLIENT_KEY,
            "name": "Test",
            "updated_at": "2026-08-22T00:00:00Z",
            "allow_client_traits": true,
            "hide_sensitive_data": false,
            "hide_disabled_flags": null,
            "use_identity_composite_key_for_hashing": true,
            "use_identity_overrides_in_local_eval": true,
            "project": {
                "id": 1,
                "name": "project-1",
                "hide_disabled_flags": false,
                "segments": [],
                "server_key_only_feature_ids": [],
                "organisation": {
                    "id": 1,
                    "name": "org-1",
                    "feature_analytics": false,
                    "persist_trait_data": true,
                    "stop_serving_flags": false,
                },
            },
            "feature_states": [
                {
                    "multivariate_feature_state_values": [],
                    "feature_state_value": "config_value",
                    "feature": {"id": 1, "name": "config_flag", "type": "STANDARD"},
                    "enabled": true,
                    "featurestate_uuid": "fs-uuid-1",
                }
            ],
            "identity_overrides": [],
        })
    }

    async fn mount_document(mock_server: &MockServer) {
        Mock::given(method("GET"))
            .and(path("/environment-document/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(document_body()))
            .mount(mock_server)
            .await;
    }

    /// The full router serving `pairs`, with their documents loaded.
    async fn serve(
        mock_server: &MockServer,
        pairs: Vec<EnvironmentKeyPair>,
        usage_tracker: Option<Arc<dyn UsageTracker>>,
    ) -> TestServer {
        let settings = AppSettings {
            environment_key_pairs: pairs,
            api_url: mock_server.uri(),
            ..AppSettings::default()
        };
        let hooks = Hooks {
            usage_tracker,
            ..Hooks::default()
        };
        let (app, state) = create_router_with_hooks(settings, hooks);
        state.environments.refresh_environment_caches().await;
        TestServer::new(app).unwrap()
    }

    #[derive(Default)]
    struct OnDemandSource {
        documents: Mutex<Vec<(crate::environments::EnvironmentKeys, Value)>>,
        lookups: Mutex<Vec<String>>,
        found: Mutex<std::collections::HashSet<String>>,
        batches: Mutex<Vec<Vec<String>>>,
        unavailable: std::sync::atomic::AtomicBool,
    }

    #[async_trait::async_trait]
    impl crate::environments::EnvironmentSource for OnDemandSource {
        async fn environments(&self) -> anyhow::Result<Vec<crate::environments::EnvironmentKeys>> {
            anyhow::ensure!(
                !self.unavailable.load(std::sync::atomic::Ordering::Relaxed),
                "Cannot list loaded environments"
            );
            let found = self.found.lock();
            Ok(self
                .documents
                .lock()
                .iter()
                .filter(|(keys, _)| found.contains(&keys.client_key))
                .map(|(keys, _)| keys.clone())
                .collect())
        }

        async fn find_environment(
            &self,
            key: &str,
        ) -> anyhow::Result<Option<(crate::environments::EnvironmentKeys, Value)>> {
            self.lookups.lock().push(key.to_string());
            tokio::task::yield_now().await;
            if self.unavailable.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(anyhow::anyhow!("Database permission denied")
                    .context("Cannot look up environment"));
            }
            let result = self
                .documents
                .lock()
                .iter()
                .find(|(keys, _)| {
                    key == keys.client_key
                        || keys
                            .server_keys
                            .iter()
                            .any(|server| server.key == key && server.is_valid())
                })
                .cloned();
            if let Some((keys, _)) = &result {
                self.found.lock().insert(keys.client_key.clone());
            }
            Ok(result)
        }
    }

    impl OnDemandSource {
        fn add(&self, client: &str, server: &str) {
            use crate::environments::{EnvironmentKeys, ServerKey};
            let mut document = document_body();
            document["api_key"] = json!(client);
            self.documents.lock().push((
                EnvironmentKeys {
                    client_key: client.to_string(),
                    server_keys: vec![ServerKey {
                        key: server.to_string(),
                        active: true,
                        expires_at: None,
                    }],
                },
                document,
            ));
        }
    }

    #[tokio::test]
    async fn concurrent_first_requests_load_only_the_requested_environment_and_all_are_counted() {
        // Given
        let source = Arc::new(OnDemandSource::default());
        source.add(CLIENT_KEY, SERVER_KEY);
        source.add("other_client", "ser.other");
        let tracker = Arc::new(RecordingTracker::default());
        let (app, state) = create_router_with_hooks(
            AppSettings::default(),
            Hooks {
                environment_source: Some(source.clone()),
                usage_tracker: Some(tracker.clone()),
                ..Hooks::default()
            },
        );
        assert!(state.environments.refresh_environment_caches().await);
        assert!(source.lookups.lock().is_empty());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/v1/flags/", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        // When
        let http = reqwest::Client::new();
        let mut requests = tokio::task::JoinSet::new();
        for _ in 0..50 {
            let request = http.get(&url).header("X-Environment-Key", SERVER_KEY);
            requests.spawn(async move { request.send().await.unwrap().status() });
        }

        // Then
        while let Some(result) = requests.join_next().await {
            assert_eq!(result.unwrap(), StatusCode::OK);
        }
        assert_eq!(*source.lookups.lock(), [SERVER_KEY]);
        assert!(state.environments.resolve("other_client").is_none());
        assert_eq!(
            tracker.calls(),
            vec![(CLIENT_KEY.to_string(), Resource::Flags); 50]
        );
        server.abort();
    }

    #[tokio::test]
    async fn refresh_batches_documents_only_for_environments_that_have_loaded() {
        // Given
        let source = Arc::new(OnDemandSource::default());
        source.add(CLIENT_KEY, SERVER_KEY);
        source.add("second_client", "ser.second");
        source.add("unrequested_client", "ser.unrequested");
        let (app, state) = create_router_with_hooks(
            AppSettings::default(),
            Hooks {
                environment_source: Some(source.clone()),
                environment_document_source: Some(source.clone()),
                ..Hooks::default()
            },
        );
        let server = TestServer::new(app).unwrap();
        for key in [SERVER_KEY, "second_client"] {
            server
                .get("/api/v1/flags")
                .add_header("X-Environment-Key", key)
                .await
                .assert_status_ok();
        }
        source.lookups.lock().clear();

        // When
        let refreshed = state.environments.refresh_environment_caches().await;

        // Then
        assert!(refreshed);
        assert!(source.lookups.lock().is_empty());
        assert_eq!(*source.batches.lock(), [[CLIENT_KEY, "second_client"]]);
        assert!(state.environments.resolve("unrequested_client").is_none());
    }

    #[tokio::test]
    async fn refresh_updates_flags_and_rejects_disabled_keys_and_deleted_environments() {
        // Given
        let source = Arc::new(OnDemandSource::default());
        source.add(CLIENT_KEY, SERVER_KEY);
        source.add("deleted_client", "ser.deleted");
        let (app, state) = create_router_with_hooks(
            AppSettings::default(),
            Hooks {
                environment_source: Some(source.clone()),
                environment_document_source: Some(source.clone()),
                ..Hooks::default()
            },
        );
        let server = TestServer::new(app).unwrap();
        for key in [SERVER_KEY, "deleted_client"] {
            server
                .get("/api/v1/flags")
                .add_header("X-Environment-Key", key)
                .await
                .assert_status_ok();
        }
        {
            let mut documents = source.documents.lock();
            documents.pop();
            let (keys, document) = &mut documents[0];
            let mut replacement = keys.server_keys[0].clone();
            replacement.key = "ser.replacement".to_string();
            keys.server_keys[0].active = false;
            keys.server_keys.push(replacement);
            document["feature_states"][0]["feature_state_value"] = json!("changed_value");
        }

        // When
        assert!(state.environments.refresh_environment_caches().await);
        let flags = server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await;

        // Then
        flags.assert_status_ok();
        assert_eq!(
            flags.json::<Value>()[0]["feature_state_value"],
            "changed_value"
        );
        for key in [SERVER_KEY, "deleted_client", "ser.deleted"] {
            server
                .get("/api/v1/flags")
                .add_header("X-Environment-Key", key)
                .await
                .assert_status(StatusCode::UNAUTHORIZED);
        }
        assert!(
            state
                .environments
                .cache
                .get_environment("deleted_client")
                .await
                .is_none()
        );
    }

    #[tokio::test]
    #[tracing_test::traced_test]
    async fn an_outage_only_blocks_environments_that_have_not_loaded() {
        use std::sync::atomic::Ordering::Relaxed;

        // Given
        let source = Arc::new(OnDemandSource::default());
        source.add(CLIENT_KEY, SERVER_KEY);
        source.add("other_client", "ser.other");
        let (app, state) = create_router_with_hooks(
            AppSettings::default(),
            Hooks {
                environment_source: Some(source.clone()),
                environment_document_source: Some(source.clone()),
                ..Hooks::default()
            },
        );
        let server = TestServer::new(app).unwrap();
        server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await
            .assert_status_ok();

        // When
        source.unavailable.store(true, Relaxed);
        let refreshed = state.environments.refresh_environment_caches().await;
        let cached = server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", SERVER_KEY)
            .await;
        let cold = server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", "other_client")
            .await;
        source.unavailable.store(false, Relaxed);
        let recovered = server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", "other_client")
            .await;

        // Then
        assert!(!refreshed);
        cached.assert_status_ok();
        cold.assert_status(StatusCode::SERVICE_UNAVAILABLE);
        recovered.assert_status_ok();
        assert!(logs_contain(
            "Failed to fetch environments from the environment source"
        ));
        assert!(logs_contain("Environment source lookup failed"));
        assert!(logs_contain(
            "Cannot look up environment: Database permission denied"
        ));
    }

    #[async_trait::async_trait]
    impl crate::environments::EnvironmentDocumentSource for OnDemandSource {
        async fn environment_documents(
            &self,
            client_keys: &[&str],
        ) -> std::collections::HashMap<String, Arc<Value>> {
            self.batches
                .lock()
                .push(client_keys.iter().map(|key| key.to_string()).collect());
            if self.unavailable.load(std::sync::atomic::Ordering::Relaxed) {
                return std::collections::HashMap::new();
            }
            self.documents
                .lock()
                .iter()
                .filter(|(keys, _)| client_keys.contains(&keys.client_key.as_str()))
                .map(|(keys, document)| (keys.client_key.clone(), Arc::new(document.clone())))
                .collect()
        }
    }

    #[tokio::test]
    async fn an_environment_without_a_server_key_requires_a_document_source() {
        // Given
        let source = Arc::new(OnDemandSource::default());
        source.add(CLIENT_KEY, SERVER_KEY);
        source.documents.lock()[0].0.server_keys.clear();
        let (with_document_source, state) = create_router_with_hooks(
            AppSettings::default(),
            Hooks {
                environment_source: Some(source.clone()),
                environment_document_source: Some(source.clone()),
                ..Hooks::default()
            },
        );
        let (without_document_source, _) = create_router_with_hooks(
            AppSettings::default(),
            Hooks {
                environment_source: Some(source),
                ..Hooks::default()
            },
        );
        let with_document_source = TestServer::new(with_document_source).unwrap();
        let without_document_source = TestServer::new(without_document_source).unwrap();

        // When
        let direct = with_document_source
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await;
        let upstream = without_document_source
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await;
        let refreshed = state.environments.refresh_environment_caches().await;

        // Then
        direct.assert_status_ok();
        upstream.assert_status(StatusCode::UNAUTHORIZED);
        assert!(refreshed);
        with_document_source
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await
            .assert_status_ok();
    }

    #[tokio::test]
    async fn an_on_demand_key_cannot_replace_a_configured_environment() {
        // Given
        let upstream = MockServer::start().await;
        mount_document(&upstream).await;
        let source = Arc::new(OnDemandSource::default());
        source.add(CLIENT_KEY, "ser.from_source");
        source.documents.lock()[0].1["feature_states"][0]["feature_state_value"] =
            json!("source_value");
        let settings = AppSettings {
            api_url: upstream.uri(),
            environment_key_pairs: vec![environment_key_pair(CLIENT_KEY, SERVER_KEY)],
            ..AppSettings::default()
        };
        let (app, state) = create_router_with_hooks(
            settings,
            Hooks {
                environment_source: Some(source),
                ..Hooks::default()
            },
        );
        assert!(state.environments.refresh_environment_caches().await);
        let server = TestServer::new(app).unwrap();

        // When
        let alternate = server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", "ser.from_source")
            .await;
        let configured = server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", SERVER_KEY)
            .await;

        // Then
        alternate.assert_status(StatusCode::UNAUTHORIZED);
        configured.assert_status_ok();
        assert_eq!(
            configured.json::<Value>()[0]["feature_state_value"],
            "config_value"
        );
    }

    #[tokio::test]
    async fn served_requests_are_tracked_once_each_under_the_client_key() {
        // Given
        let mock_server = MockServer::start().await;
        mount_document(&mock_server).await;
        let tracker = Arc::new(RecordingTracker::default());
        let server = serve(
            &mock_server,
            vec![environment_key_pair(CLIENT_KEY, SERVER_KEY)],
            Some(tracker.clone()),
        )
        .await;

        // When SDK traffic arrives under both keys
        server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await
            .assert_status_ok();
        server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", SERVER_KEY)
            .await
            .assert_status_ok();
        server
            .get("/api/v1/identities")
            .add_query_param("identifier", "user_1")
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await
            .assert_status_ok();
        server
            .post("/api/v1/identities")
            .json(&json!({"identifier": "user_2"}))
            .add_header("X-Environment-Key", SERVER_KEY)
            .await
            .assert_status_ok();
        server
            .get("/api/v1/environment-document")
            .add_header("X-Environment-Key", SERVER_KEY)
            .await
            .assert_status_ok();

        // Then each request is tracked once, by the client key even when it
        // presented the server key
        assert_eq!(
            tracker.calls(),
            vec![
                (CLIENT_KEY.to_string(), Resource::Flags),
                (CLIENT_KEY.to_string(), Resource::Flags),
                (CLIENT_KEY.to_string(), Resource::Identities),
                (CLIENT_KEY.to_string(), Resource::Identities),
                (CLIENT_KEY.to_string(), Resource::EnvironmentDocument),
            ]
        );
    }

    #[tokio::test]
    async fn unresolved_keys_are_never_tracked() {
        // Given a proxy serving one environment
        let mock_server = MockServer::start().await;
        mount_document(&mock_server).await;
        let tracker = Arc::new(RecordingTracker::default());
        let server = serve(
            &mock_server,
            vec![environment_key_pair(CLIENT_KEY, SERVER_KEY)],
            Some(tracker.clone()),
        )
        .await;

        // When requests present an unknown key or none at all
        server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", "unknown_key")
            .await
            .assert_status_unauthorized();
        server
            .get("/api/v1/flags")
            .await
            .assert_status_unauthorized();

        // Then
        assert!(tracker.calls().is_empty());
    }

    #[tokio::test]
    async fn failed_requests_are_not_tracked() {
        // Given one environment that serves and one whose document never loaded
        let mock_server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/environment-document/"))
            .and(header("X-Environment-Key", "ser.broken_key"))
            .respond_with(ResponseTemplate::new(500))
            .mount(&mock_server)
            .await;
        mount_document(&mock_server).await;
        let tracker = Arc::new(RecordingTracker::default());
        let server = serve(
            &mock_server,
            vec![
                environment_key_pair(CLIENT_KEY, SERVER_KEY),
                environment_key_pair("broken_client", "ser.broken_key"),
            ],
            Some(tracker.clone()),
        )
        .await;

        // When requests fail after their key resolved
        server
            .get("/api/v1/flags")
            .add_query_param("feature", "missing")
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await
            .assert_status(StatusCode::NOT_FOUND);
        server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", "broken_client")
            .await
            .assert_status(StatusCode::SERVICE_UNAVAILABLE);

        // Then
        assert!(tracker.calls().is_empty());
    }

    #[tokio::test]
    async fn requests_are_served_without_a_tracker() {
        // Given
        let mock_server = MockServer::start().await;
        mount_document(&mock_server).await;
        let server = serve(
            &mock_server,
            vec![environment_key_pair(CLIENT_KEY, SERVER_KEY)],
            None,
        )
        .await;

        // When / Then
        server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await
            .assert_status_ok();
    }
}
