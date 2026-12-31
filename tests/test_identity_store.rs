#![allow(non_snake_case)]

mod fixtures;

use async_trait::async_trait;
use axum_test::TestServer;
use edge_proxy::config::settings::{AppSettings, EnvironmentKeyPair};
use edge_proxy::identities::{EnvironmentKeyType, IdentityStore, IdentityTraits};
use edge_proxy::models::engine::Environment;
use edge_proxy::models::{IdentityWithTraits, TraitModel};
use edge_proxy::routes::create_router;
use fixtures::*;
use flagsmith_flag_engine::engine::get_evaluation_result;
use flagsmith_flag_engine::engine_eval::{add_identity_to_context, environment_to_context};
use rstest::rstest;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const HASH_KEY: &str = "1";

#[derive(Debug, PartialEq)]
struct SyncCall {
    environment_api_key: Value,
    identifier: String,
    key_type: EnvironmentKeyType,
}

struct RecordingIdentityStore {
    traits: IdentityTraits,
    sync_calls: Mutex<Vec<SyncCall>>,
}

impl RecordingIdentityStore {
    fn new(traits: Vec<TraitModel>, system_traits: Vec<TraitModel>) -> Self {
        Self {
            traits: IdentityTraits {
                traits,
                system_traits,
                hash_key: None,
            },
            sync_calls: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl IdentityStore for RecordingIdentityStore {
    async fn sync_traits(
        &self,
        environment: &Value,
        identity: &IdentityWithTraits,
        key_type: EnvironmentKeyType,
    ) -> IdentityTraits {
        self.sync_calls.lock().unwrap().push(SyncCall {
            environment_api_key: environment["api_key"].clone(),
            identifier: identity.identifier.clone(),
            key_type,
        });
        self.traits.clone()
    }
}

fn trait_model(trait_key: &str, trait_value: &str) -> TraitModel {
    TraitModel {
        trait_key: trait_key.to_string(),
        trait_value: json!(trait_value),
        transient: false,
    }
}

fn test_settings() -> AppSettings {
    AppSettings {
        environment_key_pairs: vec![EnvironmentKeyPair {
            server_side_key: environment_1_server_key(),
            client_side_key: environment_1_api_key(),
        }],
        api_url: "http://test".to_string(),
        ..AppSettings::new()
    }
}

async fn setup_test_server(identity_store: Option<Arc<dyn IdentityStore>>) -> TestServer {
    setup_test_server_with_environment(identity_store, environment_1()).await
}

async fn setup_test_server_with_environment(
    identity_store: Option<Arc<dyn IdentityStore>>,
    environment: Value,
) -> TestServer {
    let (app, state) = create_router(test_settings(), identity_store);

    state
        .environments
        .cache
        .put_environment(&environment_1_api_key(), environment)
        .await;

    TestServer::new(app).unwrap()
}

/// `environment_1` plus a 50% multivariate feature, `mv_feature`, and a 50%
/// percentage-split segment that overrides `feature_1`, so both depend on how
/// the identity is hashed.
fn hashed_environment() -> Value {
    let mut environment = environment_1();
    environment["feature_states"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "multivariate_feature_state_values": [
                {
                    "multivariate_feature_option": {"value": "variant", "id": 1},
                    "percentage_allocation": 50.0,
                    "id": 1,
                    "mv_fs_value_uuid": "uuid-mv-1",
                }
            ],
            "feature_state_value": "control",
            "feature": {"name": "mv_feature", "type": "MULTIVARIATE", "id": 4},
            "enabled": true,
            "featurestate_uuid": "uuid-4",
        }));
    environment["project"]["segments"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "name": "percentage_split_segment",
            "rules": [
                {
                    "conditions": [
                        {"value": "50", "operator": "PERCENTAGE_SPLIT", "property_": null}
                    ],
                    "type": "ALL",
                    "rules": [],
                }
            ],
            "id": 2,
            "feature_states": [
                {
                    "multivariate_feature_state_values": [],
                    "feature_state_value": "in_split",
                    "feature": {"name": "feature_1", "type": "STANDARD", "id": 1},
                    "enabled": true,
                    "featurestate_uuid": "uuid-segment-1",
                }
            ],
        }));
    environment
}

fn engine_feature_value(feature_name: &str, hash_key: Option<&str>) -> Value {
    let environment: Environment = serde_json::from_value(hashed_environment()).unwrap();
    let context = environment_to_context(environment.to_flagsmith_environment());
    let mut context = add_identity_to_context(&context, "identity_1", &[]);
    if let Some(hash_key) = hash_key {
        context.identity.as_mut().unwrap().key = hash_key.to_string();
    }
    serde_json::to_value(&get_evaluation_result(&context).flags[feature_name].value).unwrap()
}

async fn post_identity(server: &TestServer, environment_key: &str, traits: Value) -> Value {
    let response = server
        .post("/api/v1/identities/")
        .add_header("X-Environment-Key", environment_key)
        .json(&json!({"identifier": "identity_1", "traits": traits}))
        .await;
    response.assert_status_ok();
    response.json()
}

fn feature_2_value(body: &Value) -> &Value {
    &body["flags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["feature"]["name"] == "feature_2")
        .unwrap()["feature_state_value"]
}

fn flags_by_feature_name(body: &Value) -> BTreeMap<&str, &Value> {
    body["flags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|flag| (flag["feature"]["name"].as_str().unwrap(), flag))
        .collect()
}

#[rstest]
#[case::segment_match("test", "segment_override")]
#[case::segment_miss("other", "2.3")]
#[tokio::test]
async fn test_post_identities_without_store_uses_request_traits(
    #[case] first_name: &str,
    #[case] expected_feature_2_value: &str,
) {
    // Given
    let server = setup_test_server(None).await;
    let request_traits = json!([{"trait_key": "first_name", "trait_value": first_name}]);

    // When
    let body = post_identity(&server, &environment_1_api_key(), request_traits.clone()).await;

    // Then
    assert_eq!(feature_2_value(&body), expected_feature_2_value);
    assert_eq!(body["traits"], request_traits);
}

#[rstest]
#[case::trait_matches_segment(vec![trait_model("first_name", "test")], vec![], "segment_override")]
#[case::trait_misses_segment(vec![trait_model("first_name", "other")], vec![], "2.3")]
#[case::system_trait_overrides_trait(
    vec![trait_model("first_name", "other")],
    vec![trait_model("first_name", "test")],
    "segment_override"
)]
#[tokio::test]
async fn test_post_identities_with_store_evaluates_store_traits_not_request_traits(
    #[case] traits: Vec<TraitModel>,
    #[case] system_traits: Vec<TraitModel>,
    #[case] expected_feature_2_value: &str,
) {
    // Given
    let identity_store = Arc::new(RecordingIdentityStore::new(traits, system_traits));
    let server = setup_test_server(Some(identity_store)).await;

    // When
    let body = post_identity(
        &server,
        &environment_1_api_key(),
        json!([{"trait_key": "first_name", "trait_value": "ignored"}]),
    )
    .await;

    // Then
    assert_eq!(feature_2_value(&body), expected_feature_2_value);
}

#[tokio::test]
async fn test_post_identities_with_store_returns_traits_not_request_or_system_traits() {
    // Given
    let identity_store = Arc::new(RecordingIdentityStore::new(
        vec![trait_model("stored_key", "stored_value")],
        vec![trait_model("system_key", "system_value")],
    ));
    let server = setup_test_server(Some(identity_store)).await;

    // When
    let body = post_identity(
        &server,
        &environment_1_api_key(),
        json!([{"trait_key": "request_key", "trait_value": "request_value"}]),
    )
    .await;

    // Then
    assert_eq!(
        body["traits"],
        json!([{"trait_key": "stored_key", "trait_value": "stored_value"}])
    );
}

#[rstest]
#[case::client_key(environment_1_api_key(), EnvironmentKeyType::Client)]
#[case::server_key(environment_1_server_key(), EnvironmentKeyType::Server)]
#[tokio::test]
async fn test_post_identities_with_store_syncs_traits_once_with_key_type(
    #[case] environment_key: String,
    #[case] expected_key_type: EnvironmentKeyType,
) {
    // Given
    let identity_store = Arc::new(RecordingIdentityStore::new(Vec::new(), Vec::new()));
    let server = setup_test_server(Some(identity_store.clone())).await;

    // When
    post_identity(&server, &environment_key, json!([])).await;

    // Then
    assert_eq!(
        *identity_store.sync_calls.lock().unwrap(),
        vec![SyncCall {
            environment_api_key: json!(environment_1_api_key()),
            identifier: "identity_1".to_string(),
            key_type: expected_key_type,
        }]
    );
}

#[rstest]
#[case::client_key(environment_1_api_key(), EnvironmentKeyType::Client)]
#[case::server_key(environment_1_server_key(), EnvironmentKeyType::Server)]
#[tokio::test]
async fn test_get_identities_with_store_syncs_traits_once_with_key_type(
    #[case] environment_key: String,
    #[case] expected_key_type: EnvironmentKeyType,
) {
    // Given
    let identity_store = Arc::new(RecordingIdentityStore::new(Vec::new(), Vec::new()));
    let server = setup_test_server(Some(identity_store.clone())).await;

    // When
    let response = server
        .get("/api/v1/identities/?identifier=identity_1")
        .add_header("X-Environment-Key", environment_key)
        .await;

    // Then
    response.assert_status_ok();
    assert_eq!(
        *identity_store.sync_calls.lock().unwrap(),
        vec![SyncCall {
            environment_api_key: json!(environment_1_api_key()),
            identifier: "identity_1".to_string(),
            key_type: expected_key_type,
        }]
    );
}

#[rstest]
#[tokio::test]
async fn test_get_identities__hide_sensitive_data_on__returns_no_stored_traits(
    #[values(environment_1_api_key(), environment_1_server_key())] environment_key: String,
) {
    // Given
    let mut environment = environment_1();
    environment["hide_sensitive_data"] = json!(true);
    let identity_store = Arc::new(RecordingIdentityStore::new(
        vec![trait_model("first_name", "test")],
        vec![],
    ));
    let server = setup_test_server_with_environment(Some(identity_store), environment).await;

    // When
    let response = server
        .get("/api/v1/identities/?identifier=identity_1")
        .add_header("X-Environment-Key", environment_key)
        .await;

    // Then
    response.assert_status_ok();
    let body: Value = response.json();
    assert_eq!(body["traits"], json!([]));
    assert_eq!(feature_2_value(&body), "segment_override");
}

#[tokio::test]
async fn test_post_identities_with_store_returns_503_without_syncing_when_environment_not_loaded() {
    // Given
    let identity_store = Arc::new(RecordingIdentityStore::new(Vec::new(), Vec::new()));
    let (app, _) = create_router(test_settings(), Some(identity_store.clone()));
    let server = TestServer::new(app).unwrap();

    // When
    let response = server
        .post("/api/v1/identities/")
        .add_header("X-Environment-Key", environment_1_api_key())
        .json(&json!({"identifier": "identity_1", "traits": []}))
        .await;

    // Then
    response.assert_status(axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert!(identity_store.sync_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn test_post_identities_with_store_without_hash_key_returns_flags_of_server_without_store() {
    // Given
    let server_without_store = setup_test_server_with_environment(None, hashed_environment()).await;
    let identity_store = Arc::new(RecordingIdentityStore::new(Vec::new(), Vec::new()));
    let server_with_store =
        setup_test_server_with_environment(Some(identity_store), hashed_environment()).await;

    // When
    let body_without_store =
        post_identity(&server_without_store, &environment_1_api_key(), json!([])).await;
    let body_with_store =
        post_identity(&server_with_store, &environment_1_api_key(), json!([])).await;

    // Then
    assert_eq!(
        flags_by_feature_name(&body_with_store),
        flags_by_feature_name(&body_without_store)
    );
}

#[rstest]
#[case::multivariate("mv_feature")]
#[case::percentage_split("feature_1")]
#[tokio::test]
async fn test_post_identities_with_store_hash_key_hashes_identity_with_it(
    #[case] feature_name: &str,
) {
    // Given
    let expected_value = engine_feature_value(feature_name, Some(HASH_KEY));
    // The default key gives another value, so ignoring the hash key fails this test
    assert_ne!(expected_value, engine_feature_value(feature_name, None));
    let mut identity_store = RecordingIdentityStore::new(Vec::new(), Vec::new());
    identity_store.traits.hash_key = Some(HASH_KEY.to_string());
    let server =
        setup_test_server_with_environment(Some(Arc::new(identity_store)), hashed_environment())
            .await;

    // When
    let body = post_identity(&server, &environment_1_api_key(), json!([])).await;

    // Then
    assert_eq!(
        flags_by_feature_name(&body)[feature_name]["feature_state_value"],
        expected_value
    );
}
