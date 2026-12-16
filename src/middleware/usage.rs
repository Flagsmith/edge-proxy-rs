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
