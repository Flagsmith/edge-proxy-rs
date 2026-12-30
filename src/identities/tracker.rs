use crate::models::{APIFeatureState, TraitModel};

/// The flags, valued user traits, and sorted project segment IDs for a served identity.
pub struct ServedIdentity<'a> {
    pub client_key: &'a str,
    pub identifier: &'a str,
    pub flags: &'a [APIFeatureState],
    pub traits: &'a [TraitModel],
    pub segment_ids: &'a [i64],
}

/// Receives each served identity on the request path and must not block.
pub trait IdentityTracker: Send + Sync {
    fn track(&self, served_identity: &ServedIdentity<'_>);
}

#[cfg(test)]
mod tests {
    use super::{IdentityTracker, ServedIdentity};
    use crate::config::settings::{AppSettings, EnvironmentKeyPair};
    use crate::identities::{EnvironmentKeyType, IdentityStore, IdentityTraits};
    use crate::models::{APIFeatureState, IdentityResponse, IdentityWithTraits, TraitModel};
    use crate::routes::{Hooks, create_router_with_hooks};
    use async_trait::async_trait;
    use axum::http::StatusCode;
    use axum_test::TestServer;
    use parking_lot::Mutex;
    use serde_json::{Value, json};
    use std::sync::Arc;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const CLIENT_KEY: &str = "config_client_key";
    const SERVER_KEY: &str = "ser.config_key";

    #[derive(Debug, Clone, PartialEq)]
    struct TrackedIdentity {
        client_key: String,
        identifier: String,
        flags: Vec<APIFeatureState>,
        traits: Vec<TraitModel>,
        segment_ids: Vec<i64>,
    }

    /// Remembers every call, in order.
    #[derive(Default)]
    struct RecordingTracker {
        calls: Mutex<Vec<TrackedIdentity>>,
    }

    impl IdentityTracker for RecordingTracker {
        fn track(&self, identity: &ServedIdentity<'_>) {
            self.calls.lock().push(TrackedIdentity {
                client_key: identity.client_key.to_string(),
                identifier: identity.identifier.to_string(),
                flags: identity.flags.to_vec(),
                traits: identity.traits.to_vec(),
                segment_ids: identity.segment_ids.to_vec(),
            });
        }
    }

    impl RecordingTracker {
        fn calls(&self) -> Vec<TrackedIdentity> {
            self.calls.lock().clone()
        }
    }

    struct FixedIdentityStore(IdentityTraits);

    #[async_trait]
    impl IdentityStore for FixedIdentityStore {
        async fn sync_traits(
            &self,
            _: &Value,
            _: &IdentityWithTraits,
            _: EnvironmentKeyType,
        ) -> IdentityTraits {
            self.0.clone()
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
        identity_store: Option<Arc<dyn IdentityStore>>,
    ) -> TestServer {
        let settings = AppSettings {
            environment_key_pairs: pairs,
            api_url: mock_server.uri(),
            ..AppSettings::default()
        };
        let hooks = Hooks {
            identity_tracker,
            identity_store,
            ..Hooks::default()
        };
        let (app, state) = create_router_with_hooks(settings, hooks);
        state.environments.refresh_environment_caches().await;
        TestServer::builder().http_transport().build(app).unwrap()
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
            None,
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
            .json(&json!({
                "identifier": "user_2",
                "traits": [
                    {"trait_key": "plan", "trait_value": "pro", "transient": true},
                    {"trait_key": "deleted", "trait_value": null},
                ]
            }))
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await;

        // Then each request is tracked once, with exactly the flags it served
        get_response.assert_status_ok();
        post_response.assert_status_ok();
        assert_eq!(
            tracker.calls(),
            vec![
                TrackedIdentity {
                    client_key: CLIENT_KEY.to_string(),
                    identifier: "user_1".to_string(),
                    flags: get_response.json::<IdentityResponse>().flags,
                    traits: vec![],
                    segment_ids: vec![],
                },
                TrackedIdentity {
                    client_key: CLIENT_KEY.to_string(),
                    identifier: "user_2".to_string(),
                    flags: post_response.json::<IdentityResponse>().flags,
                    traits: vec![TraitModel {
                        trait_key: "plan".to_string(),
                        trait_value: json!("pro"),
                        transient: true,
                    }],
                    segment_ids: vec![],
                },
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
            None,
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
            vec![TrackedIdentity {
                client_key: CLIENT_KEY.to_string(),
                identifier: "user_1".to_string(),
                flags: response.json::<IdentityResponse>().flags,
                traits: vec![],
                segment_ids: vec![],
            }]
        );
    }

    #[tokio::test]
    async fn only_matched_project_segments_are_tracked_in_id_order() {
        // Given
        let mock_server = MockServer::start().await;
        let mut document = document_body();
        document["project"]["segments"] = json!(
            [(20, "pro"), (u32::MAX, "pro"), (2, "pro"), (3, "free")].map(|(id, plan)| json!({
                "id": id,
                "name": format!("plan-{id}"),
                "rules": [{"type": "ALL", "conditions": [
                    {"operator": "EQUAL", "property_": "plan", "value": plan}
                ], "rules": []}],
                "feature_states": []
            }))
        );
        document["identity_overrides"] = json!([{
            "identifier": "user_1",
            "identity_uuid": "0f21cde8-63c5-4e50-baca-87897fa6cd01",
            "created_date": "2019-08-27T14:53:45.698555Z",
            "environment_api_key": CLIENT_KEY,
            "identity_features": [{
                "django_id": 1,
                "feature": {"id": 1, "name": "config_flag", "type": "STANDARD"},
                "featurestate_uuid": "1bddb9a5-7e59-42c6-9be9-625fa369749f",
                "feature_state_value": "identity_override",
                "enabled": true,
            }],
            "identity_traits": []
        }]);
        Mock::given(method("GET"))
            .and(path("/environment-document/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(document))
            .mount(&mock_server)
            .await;
        let tracker = Arc::new(RecordingTracker::default());
        let server = serve(
            &mock_server,
            vec![environment_key_pair(CLIENT_KEY, SERVER_KEY)],
            Some(tracker.clone()),
            None,
        )
        .await;

        // When
        let response = server
            .post("/api/v1/identities")
            .json(&json!({"identifier": "user_1", "traits": [
                {"trait_key": "plan", "trait_value": "pro"}
            ]}))
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await;

        // Then
        response.assert_status_ok();
        assert_eq!(
            response.json::<Value>()["flags"][0]["feature_state_value"],
            "identity_override"
        );
        assert_eq!(
            tracker.calls()[0].segment_ids,
            vec![2, 20, i64::from(u32::MAX)]
        );
    }

    #[tokio::test]
    async fn only_valued_identity_traits_from_the_store_are_tracked() {
        // Given
        let mock_server = MockServer::start().await;
        mount_document(&mock_server).await;
        let stored_trait = TraitModel {
            trait_key: "plan".to_string(),
            trait_value: json!("stored"),
            transient: false,
        };
        let identity_store = FixedIdentityStore(IdentityTraits {
            traits: vec![
                stored_trait.clone(),
                TraitModel {
                    trait_key: "deleted".to_string(),
                    trait_value: Value::Null,
                    transient: false,
                },
            ],
            system_traits: vec![TraitModel {
                trait_key: "system".to_string(),
                trait_value: json!(true),
                transient: false,
            }],
            hash_key: None,
        });
        let tracker = Arc::new(RecordingTracker::default());
        let server = serve(
            &mock_server,
            vec![environment_key_pair(CLIENT_KEY, SERVER_KEY)],
            Some(tracker.clone()),
            Some(Arc::new(identity_store)),
        )
        .await;

        // When
        let response = server
            .post("/api/v1/identities")
            .json(&json!({"identifier": "user_1", "traits": [
                {"trait_key": "plan", "trait_value": "request"},
                {"trait_key": "request_only", "trait_value": true}
            ]}))
            .add_header("X-Environment-Key", CLIENT_KEY)
            .await;

        // Then
        response.assert_status_ok();
        assert_eq!(tracker.calls()[0].traits, vec![stored_trait]);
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
            None,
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
            None,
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
