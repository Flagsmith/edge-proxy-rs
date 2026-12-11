mod fixtures;

use axum_test::TestServer;
use edge_proxy::config::settings::{AppSettings, EnvironmentKeyPair};
use edge_proxy::error::EdgeProxyError;
use edge_proxy::routes::create_router;
use edge_proxy::services::EnvironmentService;
use fixtures::*;
use rstest::rstest;
use serde_json::json;
use tracing_test::traced_test;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const ROTATED_SERVER_KEY: &str = "ser.rotated_key";

fn rotating_settings(api_url: &str) -> AppSettings {
    AppSettings {
        environment_key_pairs: vec![
            EnvironmentKeyPair {
                server_side_key: environment_1_server_key(),
                client_side_key: environment_1_api_key(),
            },
            EnvironmentKeyPair {
                server_side_key: ROTATED_SERVER_KEY.to_string(),
                client_side_key: environment_1_api_key(),
            },
        ],
        api_url: api_url.to_string(),
        ..AppSettings::new()
    }
}

async fn setup_rotating_server() -> TestServer {
    let (app, state) = create_router(rotating_settings("http://test"), None);

    state
        .environments
        .cache
        .put_environment(&environment_1_api_key(), environment_1())
        .await;

    TestServer::new(app).unwrap()
}

#[rstest]
#[case::old_server_key(environment_1_server_key())]
#[case::rotated_server_key(ROTATED_SERVER_KEY.to_string())]
#[tokio::test]
async fn test_environment_document_accepts_every_configured_server_key(#[case] server_key: String) {
    // Given
    let server = setup_rotating_server().await;

    // When
    let response = server
        .get("/api/v1/environment-document")
        .add_header("X-Environment-Key", &server_key)
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    assert_eq!(body["api_key"], environment_1_api_key());
}

#[rstest]
#[case::flags_old(environment_1_server_key(), "/api/v1/flags")]
#[case::flags_rotated(ROTATED_SERVER_KEY.to_string(), "/api/v1/flags")]
#[case::identities_old(
    environment_1_server_key(),
    "/api/v1/identities/?identifier=test_identity"
)]
#[case::identities_rotated(
    ROTATED_SERVER_KEY.to_string(),
    "/api/v1/identities/?identifier=test_identity"
)]
#[tokio::test]
async fn test_get_endpoints_accept_every_configured_server_key(
    #[case] server_key: String,
    #[case] path: &str,
) {
    // Given
    let server = setup_rotating_server().await;

    // When
    let response = server
        .get(path)
        .add_header("X-Environment-Key", &server_key)
        .await;

    // Then
    response.assert_status_ok();
}

#[rstest]
#[case::old_server_key(environment_1_server_key())]
#[case::rotated_server_key(ROTATED_SERVER_KEY.to_string())]
#[tokio::test]
async fn test_post_identities_accepts_every_configured_server_key(#[case] server_key: String) {
    // Given
    let server = setup_rotating_server().await;

    // When
    let response = server
        .post("/api/v1/identities/")
        .add_header("X-Environment-Key", &server_key)
        .json(&json!({"identifier": "test_identity", "traits": []}))
        .await;

    // Then
    response.assert_status_ok();
    let body: serde_json::Value = response.json();
    assert!(body["flags"].is_array());
}

async fn mount_document(
    mock: &MockServer,
    server_key: &str,
    response: ResponseTemplate,
    expected_requests: u64,
) {
    Mock::given(method("GET"))
        .and(path("/api/v1/environment-document/"))
        .and(header("X-Environment-Key", server_key))
        .respond_with(response)
        .expect(expected_requests)
        .mount(mock)
        .await;
}

fn rotating_service(mock: &MockServer) -> EnvironmentService {
    EnvironmentService::new(rotating_settings(&format!("{}/api/v1", mock.uri())))
}

async fn refresh_with_first_key_rejected(rejection_status: u16) -> (bool, EnvironmentService) {
    let mock = MockServer::start().await;
    mount_document(
        &mock,
        &environment_1_server_key(),
        ResponseTemplate::new(rejection_status),
        1,
    )
    .await;
    mount_document(
        &mock,
        ROTATED_SERVER_KEY,
        ResponseTemplate::new(200).set_body_json(environment_1()),
        1,
    )
    .await;
    let service = rotating_service(&mock);

    let all_success = service.refresh_environment_caches().await;
    (all_success, service)
}

#[tokio::test]
#[traced_test]
async fn test_document_fetch_falls_back_when_upstream_answers_401_for_a_server_key() {
    // Given upstream has already revoked the first configured key
    // When
    let (all_success, service) = refresh_with_first_key_rejected(401).await;

    // Then the document still loads, and the fallback is logged
    assert!(all_success);
    assert!(
        service
            .get_environment(&environment_1_api_key())
            .await
            .is_ok()
    );
    assert!(logs_contain(
        "upstream rejected a configured server-side key"
    ));
}

#[tokio::test]
#[traced_test]
async fn test_document_fetch_falls_back_when_upstream_answers_403_for_a_server_key() {
    // Given upstream has already revoked the first configured key
    // When
    let (all_success, service) = refresh_with_first_key_rejected(403).await;

    // Then the document still loads, and the fallback is logged
    assert!(all_success);
    assert!(
        service
            .get_environment(&environment_1_api_key())
            .await
            .is_ok()
    );
    assert!(logs_contain(
        "upstream rejected a configured server-side key"
    ));
}

#[tokio::test]
async fn test_document_fetch_does_not_fall_back_on_an_upstream_error() {
    // Given upstream is failing rather than rejecting the first key
    let mock = MockServer::start().await;
    mount_document(
        &mock,
        &environment_1_server_key(),
        ResponseTemplate::new(500),
        1,
    )
    .await;
    mount_document(
        &mock,
        ROTATED_SERVER_KEY,
        ResponseTemplate::new(200).set_body_json(environment_1()),
        0,
    )
    .await;
    let service = rotating_service(&mock);

    // When
    let all_success = service.refresh_environment_caches().await;

    // Then the refresh fails without spending the remaining key on an outage
    assert!(!all_success);
    assert!(matches!(
        service.get_environment(&environment_1_api_key()).await,
        Err(EdgeProxyError::ServiceUnavailable(_))
    ));
}

#[tokio::test]
async fn test_document_fetch_keeps_cached_document_when_upstream_rejects_every_server_key() {
    // Given upstream rejects both configured keys and a document is cached
    let mock = MockServer::start().await;
    mount_document(
        &mock,
        &environment_1_server_key(),
        ResponseTemplate::new(401),
        1,
    )
    .await;
    mount_document(&mock, ROTATED_SERVER_KEY, ResponseTemplate::new(401), 1).await;
    let service = rotating_service(&mock);
    service
        .cache
        .put_environment(&environment_1_api_key(), environment_1())
        .await;

    // When
    let all_success = service.refresh_environment_caches().await;

    // Then
    assert!(!all_success);
    assert!(
        service
            .get_environment(&environment_1_api_key())
            .await
            .is_ok()
    );
}
