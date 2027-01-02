pub mod environment_document;
pub mod extractors;
pub mod flags;
pub mod health;
pub mod identities;

use crate::config::AppSettings;
use crate::environments::{EnvironmentDocumentSource, EnvironmentSource};
use crate::identities::{IdentityStore, IdentityTracker};
use crate::middleware::{cors, load, usage};
use crate::services::EnvironmentService;
use crate::state::AppState;
use crate::usage::UsageTracker;
use axum::{
    Router,
    middleware::{from_fn_with_state, map_response},
    routing::{get, post},
};
use std::sync::Arc;
use tower_http::{compression::CompressionLayer, normalize_path::NormalizePath, trace::TraceLayer};

pub(crate) const FLAGS_PATH: &str = "/api/v1/flags";
pub(crate) const IDENTITIES_PATH: &str = "/api/v1/identities";
pub(crate) const ENVIRONMENT_DOCUMENT_PATH: &str = "/api/v1/environment-document";

#[derive(Default)]
pub(crate) struct Hooks {
    pub(crate) identity_store: Option<Arc<dyn IdentityStore>>,
    pub(crate) identity_tracker: Option<Arc<dyn IdentityTracker>>,
    pub(crate) environment_source: Option<Arc<dyn EnvironmentSource>>,
    pub(crate) environment_document_source: Option<Arc<dyn EnvironmentDocumentSource>>,
    pub(crate) usage_tracker: Option<Arc<dyn UsageTracker>>,
}

pub fn create_router(
    settings: AppSettings,
    identity_store: Option<Arc<dyn IdentityStore>>,
) -> (Router, AppState) {
    create_router_with_hooks(
        settings,
        Hooks {
            identity_store,
            ..Hooks::default()
        },
    )
}

// Every hook is applied here and nowhere else, so the server and the tests
// run the same wiring.
pub(crate) fn create_router_with_hooks(settings: AppSettings, hooks: Hooks) -> (Router, AppState) {
    let cors = cors::layer(&settings.allow_origins);
    let mut environment_service = EnvironmentService::new(settings);
    if let Some(identity_store) = hooks.identity_store {
        environment_service = environment_service.with_identity_store(identity_store);
    }
    if let Some(identity_tracker) = hooks.identity_tracker {
        environment_service = environment_service.with_identity_tracker(identity_tracker);
    }
    if let Some(environment_source) = hooks.environment_source {
        environment_service = environment_service.with_environment_source(environment_source);
    }
    if let Some(environment_document_source) = hooks.environment_document_source {
        environment_service =
            environment_service.with_environment_document_source(environment_document_source);
    }
    let state = AppState {
        usage: hooks.usage_tracker,
        environments: Arc::new(environment_service),
    };

    let router = Router::new()
        // Flags routes (with and without trailing slash)
        .route(FLAGS_PATH, get(flags::get_flags))
        // Identities routes (with and without trailing slash)
        .route(IDENTITIES_PATH, get(identities::get_identities))
        .route(IDENTITIES_PATH, post(identities::post_identities))
        // Environment document route
        .route(
            ENVIRONMENT_DOCUMENT_PATH,
            get(environment_document::get_environment_document),
        )
        // Middleware layers
        .route_layer(from_fn_with_state(state.clone(), usage::track_usage))
        .route_layer(from_fn_with_state(state.clone(), load::load_environment))
        .route("/health", get(health::health_check))
        .route("/proxy/health", get(health::health_check))
        .route("/proxy/health/readiness", get(health::health_check))
        .route("/proxy/health/liveness", get(health::liveness_check))
        .layer(CompressionLayer::new())
        .layer(cors)
        .layer(map_response(cors::merge_vary))
        .layer(TraceLayer::new_for_http())
        .with_state(state.clone());

    // Trailing-slash normalization must wrap the router itself: axum matches
    // routes before `Router::layer` middleware runs
    let app = Router::new().fallback_service(NormalizePath::trim_trailing_slash(router));

    (app, state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::{EnvironmentKeys, ServerKey};
    use async_trait::async_trait;
    use wiremock::MockServer;

    struct OneEnvironmentSource;

    struct FakeEnvironmentDocumentSource;

    #[async_trait]
    impl EnvironmentDocumentSource for FakeEnvironmentDocumentSource {
        async fn environment_documents(
            &self,
            client_keys: &[&str],
        ) -> std::collections::HashMap<String, Arc<serde_json::Value>> {
            assert_eq!(client_keys, ["config_client_key", "source_client_key"]);
            client_keys
                .iter()
                .map(|key| {
                    (
                        key.to_string(),
                        Arc::new(serde_json::json!({"api_key": key})),
                    )
                })
                .collect()
        }
    }

    #[tokio::test]
    async fn proxy_serves_documents_for_configured_and_discovered_environments_in_one_poll() {
        // Given
        let upstream = MockServer::start().await;
        let settings = AppSettings {
            api_url: upstream.uri(),
            environment_key_pairs: vec![crate::config::settings::EnvironmentKeyPair {
                client_side_key: "config_client_key".to_string(),
                server_side_key: "ser.config_key".to_string(),
            }],
            ..AppSettings::default()
        };
        let hooks = Hooks {
            environment_document_source: Some(Arc::new(FakeEnvironmentDocumentSource)),
            environment_source: Some(Arc::new(OneEnvironmentSource)),
            ..Hooks::default()
        };
        let (router, state) = create_router_with_hooks(settings, hooks);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();

        // When
        let refreshed = state.environments.refresh_environment_caches().await;
        let proxy = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let response = reqwest::Client::new()
            .get(format!("http://{address}{ENVIRONMENT_DOCUMENT_PATH}"))
            .header("X-Environment-Key", "ser.source_key")
            .send()
            .await
            .unwrap();

        // Then
        assert!(refreshed);
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert_eq!(
            response.json::<serde_json::Value>().await.unwrap(),
            serde_json::json!({"api_key": "source_client_key"})
        );
        proxy.abort();
        assert!(upstream.received_requests().await.unwrap().is_empty());
    }

    #[async_trait]
    impl EnvironmentSource for OneEnvironmentSource {
        async fn environments(&self) -> anyhow::Result<Vec<EnvironmentKeys>> {
            Ok(vec![EnvironmentKeys {
                client_key: "source_client_key".to_string(),
                server_keys: vec![ServerKey {
                    key: "ser.source_key".to_string(),
                    active: true,
                    expires_at: None,
                }],
            }])
        }
    }

    #[tokio::test]
    async fn router_with_an_environment_source_knows_its_environments() {
        // Given
        let mock_server = MockServer::start().await;
        let settings = AppSettings {
            // Keeps the document fetch off the real API
            api_url: mock_server.uri(),
            ..AppSettings::default()
        };
        let hooks = Hooks {
            environment_source: Some(Arc::new(OneEnvironmentSource)),
            ..Hooks::default()
        };

        // When
        let (_router, state) = create_router_with_hooks(settings, hooks);
        state.environments.refresh_environment_caches().await;

        // Then
        assert!(state.environments.resolve("source_client_key").is_some());
    }
}
