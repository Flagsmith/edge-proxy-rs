use crate::models::APIFeatureState;

/// Told about each identity request that was served. Called on the
/// request path, so it must not block.
pub trait IdentityTracker: Send + Sync {
    fn track(&self, client_key: &str, identifier: &str, flags: &[APIFeatureState]);
}

#[cfg(test)]
mod tests {
    use super::IdentityTracker;
    use crate::config::settings::{AppSettings, EnvironmentKeyPair};
    use crate::models::{APIFeatureState, IdentityResponse};
    use crate::routes::{Hooks, create_router_with_hooks};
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
        calls: Mutex<Vec<(String, String, Vec<APIFeatureState>)>>,
    }

    impl IdentityTracker for RecordingTracker {
        fn track(&self, client_key: &str, identifier: &str, flags: &[APIFeatureState]) {
            self.calls.lock().push((
                client_key.to_string(),
                identifier.to_string(),
                flags.to_vec(),
            ));
        }
    }

    impl RecordingTracker {
        fn calls(&self) -> Vec<(String, String, Vec<APIFeatureState>)> {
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
                // Client-key responses leave this flag out, so the tracker
                // must not see it for them either
                "server_key_only_feature_ids": [2],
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
                },
                {
                    "multivariate_feature_state_values": [],
                    "feature_state_value": "server_value",
                    "feature": {"id": 2, "name": "server_flag", "type": "STANDARD"},
                    "enabled": true,
                    "featurestate_uuid": "fs-uuid-2",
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
        identity_tracker: Option<Arc<dyn IdentityTracker>>,
    ) -> TestServer {
        let settings = AppSettings {
            environment_key_pairs: pairs,
            api_url: mock_server.uri(),
            ..AppSettings::default()
        };
        let hooks = Hooks {
            identity_tracker,
            ..Hooks::default()
        };
        let (app, state) = create_router_with_hooks(settings, hooks);
        state.environments.refresh_environment_caches().await;
        TestServer::new(app).unwrap()
    }

    #[tokio::test]
    async fn served_identity_requests_are_tracked_with_the_identifier_and_served_flags() {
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

        // When
        let get_response = server
            .get("/api/v1/identities")
            .add_query_param("identifier", "user_1")
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await;
        let post_response = server
            .post("/api/v1/identities")
            .json(&json!({"identifier": "user_2"}))
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await;

        // Then each request is tracked once, with exactly the flags it served
        get_response.assert_status_ok();
        post_response.assert_status_ok();
        assert_eq!(
            tracker.calls(),
            vec![
                (
                    CLIENT_KEY.to_string(),
                    "user_1".to_string(),
                    get_response.json::<IdentityResponse>().flags,
                ),
                (
                    CLIENT_KEY.to_string(),
                    "user_2".to_string(),
                    post_response.json::<IdentityResponse>().flags,
                ),
            ]
        );
    }

    #[tokio::test]
    async fn identity_requests_with_the_server_key_are_tracked_under_the_client_key() {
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

        // When
        let response = server
            .get("/api/v1/identities")
            .add_query_param("identifier", "user_1")
            .add_header("X-Environment-Key", SERVER_KEY)
            .await;

        // Then
        response.assert_status_ok();
        assert_eq!(
            tracker.calls(),
            vec![(
                CLIENT_KEY.to_string(),
                "user_1".to_string(),
                response.json::<IdentityResponse>().flags,
            )]
        );
    }

    #[tokio::test]
    async fn failed_identity_requests_are_not_tracked() {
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

        // When identity requests fail on an unknown key, or after their key resolved
        server
            .get("/api/v1/identities")
            .add_query_param("identifier", "user_1")
            .add_header("X-Environment-Key", "unknown_key")
            .await
            .assert_status_unauthorized();
        server
            .get("/api/v1/identities")
            .add_query_param("identifier", "user_1")
            .add_header("X-Environment-Key", "broken_client")
            .await
            .assert_status(StatusCode::SERVICE_UNAVAILABLE);

        // Then
        assert!(tracker.calls().is_empty());
    }

    #[tokio::test]
    async fn flags_requests_are_not_tracked() {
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

        // When
        server
            .get("/api/v1/flags")
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await
            .assert_status_ok();

        // Then
        assert!(tracker.calls().is_empty());
    }

    #[tokio::test]
    async fn identity_requests_are_served_without_a_tracker() {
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
            .get("/api/v1/identities")
            .add_query_param("identifier", "user_1")
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await
            .assert_status_ok();
    }
}
