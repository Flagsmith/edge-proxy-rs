#![allow(non_snake_case)]

mod fixtures;

use axum_test::TestServer;
use edge_proxy::config::settings::{AppSettings, EnvironmentKeyPair};
use edge_proxy::routes::create_router;
use fixtures::*;
use rstest::rstest;
use serde_json::json;

async fn setup_test_server() -> TestServer {
    setup_test_server_with_environment(environment_1()).await
}

async fn setup_test_server_with_environment(environment: serde_json::Value) -> TestServer {
    let settings = AppSettings {
        environment_key_pairs: vec![EnvironmentKeyPair {
            server_side_key: environment_1_server_key(),
            client_side_key: environment_1_api_key(),
        }],
        api_url: "http://test".to_string(),
        ..AppSettings::new()
    };

    let (app, state) = create_router(settings, None);

    state
        .environments
        .cache
        .put_environment(&environment_1_api_key(), environment)
        .await;

    TestServer::new(app).unwrap()
}

#[rstest]
#[case::client_key(environment_1_api_key(), &["feature_1", "feature_2"])]
#[case::server_key(environment_1_server_key(), &["feature_1", "feature_2", "feature_3"])]
#[tokio::test]
async fn test_get_flags(#[case] environment_key: String, #[case] expected_features: &[&str]) {
    // Given
    let server = setup_test_server().await;

    // When
    let response = server
        .get("/api/v1/flags")
        .add_header("X-Environment-Key", &environment_key)
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    let flags = body.as_array().unwrap();
    let mut feature_names: Vec<&str> = flags
        .iter()
        .map(|f| f["feature"]["name"].as_str().unwrap())
        .collect();
    feature_names.sort();
    assert_eq!(feature_names, expected_features);

    let feature_1 = flags
        .iter()
        .find(|f| f["feature"]["name"] == "feature_1")
        .expect("feature_1 should be in response");
    assert_eq!(feature_1["enabled"], false);
    assert_eq!(feature_1["feature"]["id"], 1);
    assert_eq!(feature_1["feature_state_value"], "feature_1_value");

    let feature_2 = flags
        .iter()
        .find(|f| f["feature"]["name"] == "feature_2")
        .expect("feature_2 should be in response");
    assert_eq!(feature_2["enabled"], true);
    assert_eq!(feature_2["feature"]["id"], 2);
    assert_eq!(feature_2["feature_state_value"], "2.3");
}

#[rstest]
#[tokio::test]
async fn test_get_flags_single_feature(
    #[values(environment_1_api_key(), environment_1_server_key())] environment_key: String,
) {
    // Given
    let server = setup_test_server().await;

    // When
    let response = server
        .get("/api/v1/flags?feature=feature_1")
        .add_header("X-Environment-Key", &environment_key)
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["feature"]["name"], "feature_1");
    assert_eq!(body["enabled"], false);
    assert_eq!(body["feature"]["id"], 1);
    assert_eq!(body["feature_state_value"], "feature_1_value");
}

#[tokio::test]
async fn test_get_flags_single_feature_server_key_only_returns_404() {
    // Given
    let server = setup_test_server().await;

    // When
    let response = server
        .get("/api/v1/flags?feature=feature_3")
        .add_header("X-Environment-Key", &environment_1_api_key())
        .await;

    // Then
    response.assert_status(axum::http::StatusCode::NOT_FOUND);
    let body: serde_json::Value = response.json();
    assert_eq!(body["status"], "not_found");
    assert_eq!(body["message"], "feature 'feature_3' not found");
}

#[rstest]
#[case::project_on(None, true, false)]
#[case::environment_off(Some(false), true, true)]
#[case::environment_on(Some(true), false, false)]
#[tokio::test]
async fn test_disabled_flag_visibility_follows_environment_then_project(
    #[case] environment_setting: Option<bool>,
    #[case] project_setting: bool,
    #[case] disabled_flag_visible: bool,
    #[values(environment_1_api_key(), environment_1_server_key())] environment_key: String,
    #[values("/api/v1/flags/", "/api/v1/identities/?identifier=test_identity")] endpoint: &str,
) {
    // Given
    let mut environment = environment_1();
    environment["project"]["hide_disabled_flags"] = json!(project_setting);
    if let Some(setting) = environment_setting {
        environment["hide_disabled_flags"] = json!(setting);
    }
    let server = setup_test_server_with_environment(environment).await;

    // When
    let response = server
        .get(endpoint)
        .add_header("X-Environment-Key", &environment_key)
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    let flags = body
        .as_array()
        .or_else(|| body["flags"].as_array())
        .unwrap();
    let mut names: Vec<_> = flags
        .iter()
        .map(|flag| flag["feature"]["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    let expected: &[&str] = if !disabled_flag_visible {
        &["feature_2"]
    } else if environment_key == environment_1_server_key() {
        &["feature_1", "feature_2", "feature_3"]
    } else {
        &["feature_1", "feature_2"]
    };
    assert_eq!(names, expected);
}

#[rstest]
#[tokio::test]
async fn test_hidden_disabled_flag_is_not_found_by_name(
    #[values(environment_1_api_key(), environment_1_server_key())] environment_key: String,
) {
    // Given
    let mut environment = environment_1();
    environment["project"]["hide_disabled_flags"] = json!(true);
    let server = setup_test_server_with_environment(environment).await;

    // When
    let response = server
        .get("/api/v1/flags/?feature=feature_1")
        .add_header("X-Environment-Key", &environment_key)
        .await;

    // Then
    response.assert_status(axum::http::StatusCode::NOT_FOUND);
    let body: serde_json::Value = response.json();
    assert_eq!(body["message"], "feature 'feature_1' not found");
}

#[tokio::test]
async fn test_get_flags_unknown_key() {
    // Given
    let server = setup_test_server().await;

    // When
    let response = server
        .get("/api/v1/flags")
        .add_header("X-Environment-Key", "unknown_key")
        .await;

    // Then
    response.assert_status(axum::http::StatusCode::UNAUTHORIZED);
    let body: serde_json::Value = response.json();
    assert_eq!(body["status"], "unauthorized");
    assert!(body["message"].as_str().unwrap().contains("unknown key"));
}

#[tokio::test]
async fn test_get_flags__segment_needing_identity__returns_environment_default() {
    // Given
    let mut environment = environment_1();
    environment["project"]["segments"] = json!([{
        "id": 2,
        "name": "without_plan",
        "rules": [{
            "type": "ALL",
            "rules": [],
            "conditions": [{"operator": "IS_NOT_SET", "property_": "plan", "value": null}],
        }],
        "feature_states": [{
            "multivariate_feature_state_values": [],
            "feature_state_value": "segment_override",
            "feature": {"name": "feature_2", "type": "STANDARD", "id": 2},
            "enabled": true,
            "featurestate_uuid": "uuid-segment-2",
        }],
    }]);
    let server = setup_test_server_with_environment(environment).await;

    // When
    let response = server
        .get("/api/v1/flags?feature=feature_2")
        .add_header("X-Environment-Key", &environment_1_api_key())
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["feature_state_value"], "2.3");
}

#[tokio::test]
async fn test_get_flags__segment_depending_on_flag__returns_segment_override() {
    // Given
    let mut environment = environment_1();
    environment["project"]["hide_disabled_flags"] = json!(true);
    environment["project"]["segments"] = json!([{
        "id": 2,
        "name": "feature_2_on",
        "rules": [{
            "type": "ALL",
            "rules": [],
            "conditions": [{"operator": "EQUAL", "property_": "$.flags.feature_2.enabled", "value": "true"}],
        }],
        "feature_states": [{
            "multivariate_feature_state_values": [],
            "feature_state_value": "segment_override",
            "feature": {"name": "feature_1", "type": "STANDARD", "id": 1},
            "enabled": true,
            "featurestate_uuid": "uuid-segment-1",
        }],
    }]);
    let server = setup_test_server_with_environment(environment).await;

    // When
    let response = server
        .get("/api/v1/flags?feature=feature_1")
        .add_header("X-Environment-Key", &environment_1_api_key())
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["enabled"], true);
    assert_eq!(body["feature_state_value"], "segment_override");
}

#[rstest]
#[case::client_key(environment_1_api_key(), &["feature_1", "feature_2"])]
#[case::server_key(environment_1_server_key(), &["feature_1", "feature_2", "feature_3"])]
#[tokio::test]
async fn test_post_identity_with_traits(
    #[case] environment_key: String,
    #[case] expected_features: &[&str],
) {
    // Given
    let server = setup_test_server().await;
    let identity_data = json!({
        "identifier": "test_identity",
        "traits": [
            {"trait_key": "email", "trait_value": "test@example.com"}
        ]
    });

    // When
    let response = server
        .post("/api/v1/identities/")
        .add_header("X-Environment-Key", &environment_key)
        .json(&identity_data)
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    assert!(body["flags"].is_array());
    let flags = body["flags"].as_array().unwrap();
    assert_eq!(body["traits"][0]["trait_key"], "email");
    assert_eq!(body["traits"][0]["trait_value"], "test@example.com");

    let mut feature_names: Vec<&str> = flags
        .iter()
        .map(|f| f["feature"]["name"].as_str().unwrap())
        .collect();
    feature_names.sort();
    assert_eq!(feature_names, expected_features);
}

#[rstest]
#[tokio::test]
async fn test_post_identity__hide_sensitive_data_on__returns_no_traits_and_same_flags(
    #[values(environment_1_api_key(), environment_1_server_key())] environment_key: String,
) {
    // Given
    let mut environment = environment_1();
    environment["hide_sensitive_data"] = json!(true);
    let server = setup_test_server_with_environment(environment).await;
    let identity_data = json!({
        "identifier": "test_identity",
        "traits": [{"trait_key": "first_name", "trait_value": "test"}]
    });

    // When
    let response = server
        .post("/api/v1/identities/")
        .add_header("X-Environment-Key", &environment_key)
        .json(&identity_data)
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["traits"], json!([]));
    let flag = body["flags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|flag| flag["feature"]["name"] == "feature_2")
        .unwrap();
    assert_eq!(flag["feature_state_value"], "segment_override");
}

#[rstest]
#[tokio::test]
async fn test_post_identity_with_override(
    #[values(environment_1_api_key(), environment_1_server_key())] environment_key: String,
) {
    // Given
    let mut environment = environment_1();
    environment["project"]["hide_disabled_flags"] = json!(true);
    let server = setup_test_server_with_environment(environment).await;
    let identity_data = json!({
        "identifier": "overridden-id",
        "traits": []
    });

    // When
    let response = server
        .post("/api/v1/identities/")
        .add_header("X-Environment-Key", &environment_key)
        .json(&identity_data)
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    let flags = body["flags"].as_array().unwrap();
    let feature_1 = flags
        .iter()
        .find(|f| f["feature"]["name"] == "feature_1")
        .expect("feature_1 should be in response");
    assert_eq!(feature_1["feature_state_value"], "identity_override");
    assert_eq!(feature_1["enabled"], true);
}

#[rstest]
#[case::flag_on_for_identity("overridden-id", "segment_override")]
#[case::flag_off_for_identity("test_identity", "2.3")]
#[tokio::test]
async fn test_post_identity__segment_depending_on_flag__returns_value_by_identity_flag(
    #[case] identifier: &str,
    #[case] expected_value: &str,
) {
    // Given
    let mut environment = environment_1();
    environment["project"]["segments"] = json!([{
        "id": 2,
        "name": "feature_1_on",
        "rules": [{
            "type": "ALL",
            "rules": [],
            "conditions": [{"operator": "EQUAL", "property_": "$.flags.feature_1.enabled", "value": "true"}],
        }],
        "feature_states": [{
            "multivariate_feature_state_values": [],
            "feature_state_value": "segment_override",
            "feature": {"name": "feature_2", "type": "STANDARD", "id": 2},
            "enabled": true,
            "featurestate_uuid": "uuid-segment-2",
        }],
    }]);
    let server = setup_test_server_with_environment(environment).await;

    // When
    let response = server
        .post("/api/v1/identities/")
        .add_header("X-Environment-Key", &environment_1_api_key())
        .json(&json!({"identifier": identifier, "traits": []}))
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    let feature_2 = body["flags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["feature"]["name"] == "feature_2")
        .expect("feature_2 should be in response");
    assert_eq!(feature_2["feature_state_value"], expected_value);
}

#[rstest]
#[case::client_key(environment_1_api_key(), &["feature_1", "feature_2"])]
#[case::server_key(environment_1_server_key(), &["feature_1", "feature_2", "feature_3"])]
#[tokio::test]
async fn test_get_identities(#[case] environment_key: String, #[case] expected_features: &[&str]) {
    // Given
    let server = setup_test_server().await;

    // When
    let response = server
        .get("/api/v1/identities/?identifier=test_identity")
        .add_header("X-Environment-Key", &environment_key)
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    let mut feature_names: Vec<&str> = body["flags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["feature"]["name"].as_str().unwrap())
        .collect();
    feature_names.sort();
    assert_eq!(feature_names, expected_features);
    assert!(body["traits"].is_array());
    assert_eq!(body["traits"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn test_get_environment_document() {
    // Given
    let mut environment = environment_1();
    environment["project"]["hide_disabled_flags"] = json!(true);
    let server = setup_test_server_with_environment(environment.clone()).await;

    // When
    let response = server
        .get("/api/v1/environment-document")
        .add_header("X-Environment-Key", environment_1_server_key())
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body, environment);
}

#[tokio::test]
async fn test_get_environment_document_missing_key() {
    // Given
    let server = setup_test_server().await;

    // When
    let response = server.get("/api/v1/environment-document").await;

    // Then
    response.assert_status(axum::http::StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_get_environment_document_client_key_rejected() {
    // Given
    let server = setup_test_server().await;

    // When
    let response = server
        .get("/api/v1/environment-document")
        .add_header("X-Environment-Key", &environment_1_api_key())
        .await;

    // Then
    response.assert_status(axum::http::StatusCode::UNAUTHORIZED);
}

#[rstest]
#[case::identifier_too_long(
    json!({"identifier": "i".repeat(2001), "traits": []}),
    "identifier: must be at most 2000 characters"
)]
#[case::trait_key_too_long(
    json!({"identifier": "id", "traits": [{"trait_key": "k".repeat(201), "trait_value": "v"}]}),
    "traits[0].trait_key: must be at most 200 characters"
)]
#[case::second_trait_value_too_long(
    json!({"identifier": "id", "traits": [
        {"trait_key": "ok", "trait_value": "v"},
        {"trait_key": "k", "trait_value": "v".repeat(2001)}
    ]}),
    "traits[1].trait_value: must be at most 2000 characters"
)]
#[tokio::test]
async fn test_post_identities_returns_400_naming_field_over_limit(
    #[case] identity_data: serde_json::Value,
    #[case] message: &str,
) {
    // Given
    let server = setup_test_server().await;

    // When
    let response = server
        .post("/api/v1/identities/")
        .add_header("X-Environment-Key", &environment_1_api_key())
        .json(&identity_data)
        .await;

    // Then
    response.assert_status(axum::http::StatusCode::BAD_REQUEST);
    let body: serde_json::Value = response.json();
    assert_eq!(body["status"], "bad_request");
    assert_eq!(body["message"], message);
}

#[tokio::test]
async fn test_get_identities_returns_400_when_identifier_too_long() {
    // Given
    let server = setup_test_server().await;

    // When
    let response = server
        .get(&format!(
            "/api/v1/identities/?identifier={}",
            "i".repeat(2001)
        ))
        .add_header("X-Environment-Key", &environment_1_api_key())
        .await;

    // Then
    response.assert_status(axum::http::StatusCode::BAD_REQUEST);
    let body: serde_json::Value = response.json();
    assert_eq!(body["status"], "bad_request");
    assert_eq!(
        body["message"],
        "identifier: must be at most 2000 characters"
    );
}

#[tokio::test]
async fn test_post_identities_keeps_last_value_of_duplicate_trait_key() {
    // Given
    let server = setup_test_server().await;
    let identity_data = json!({
        "identifier": "id",
        "traits": [
            {"trait_key": "plan", "trait_value": "free"},
            {"trait_key": "plan", "trait_value": "pro"}
        ]
    });

    // When
    let response = server
        .post("/api/v1/identities/")
        .add_header("X-Environment-Key", &environment_1_api_key())
        .json(&identity_data)
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(
        body["traits"],
        json!([{"trait_key": "plan", "trait_value": "pro"}])
    );
}

#[rstest]
#[case::is_not_set_matches("IS_NOT_SET", "segment_override")]
#[case::is_set_does_not_match("IS_SET", "2.3")]
#[tokio::test]
async fn test_post_identity_null_trait_value_is_treated_as_unset(
    #[case] operator: &str,
    #[case] expected_value: &str,
) {
    // Given
    let mut environment = environment_1();
    environment["project"]["segments"] = json!([{
        "id": 2,
        "name": "plan_presence",
        "rules": [{
            "type": "ALL",
            "rules": [],
            "conditions": [{"operator": operator, "property_": "plan", "value": null}],
        }],
        "feature_states": [{
            "multivariate_feature_state_values": [],
            "feature_state_value": "segment_override",
            "feature": {"name": "feature_2", "type": "STANDARD", "id": 2},
            "enabled": true,
            "featurestate_uuid": "uuid-segment-2",
        }],
    }]);
    let server = setup_test_server_with_environment(environment).await;
    let null_trait = json!({"trait_key": "plan", "trait_value": null});

    // When
    let response = server
        .post("/api/v1/identities/")
        .add_header("X-Environment-Key", &environment_1_api_key())
        .json(&json!({"identifier": "test_identity", "traits": [null_trait]}))
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    let feature_2 = body["flags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["feature"]["name"] == "feature_2")
        .expect("feature_2 should be in response");
    assert_eq!(feature_2["feature_state_value"], expected_value);
    assert_eq!(body["traits"], json!([null_trait]));
}
