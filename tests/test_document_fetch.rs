use async_trait::async_trait;
use edge_proxy::config::settings::{AppSettings, EnvironmentKeyPair};
use edge_proxy::environments::EnvironmentDocumentSource;
use edge_proxy::services::EnvironmentService;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const PROXY_KEY: &str = "pk.test_proxy_key";
const CLIENT_KEY: &str = "config_client_key";
const SERVER_KEY: &str = "ser.config_key";

fn settings(api_url: &str, proxy_key: Option<&str>, pairs: Vec<EnvironmentKeyPair>) -> AppSettings {
    AppSettings {
        environment_key_pairs: pairs,
        proxy_key: proxy_key.map(str::to_string),
        api_url: api_url.to_string(),
        ..AppSettings::default()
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

async fn mount_proxy_document(mock_server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/proxy/environment-document/"))
        .and(header("X-Proxy-Key", PROXY_KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(document_body()))
        .mount(mock_server)
        .await;
}

async fn requests_to(mock_server: &MockServer, url_path: &str) -> Vec<Request> {
    mock_server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .filter(|request| request.url.path() == url_path)
        .collect()
}

#[tokio::test]
async fn test_document_fetch_sends_x_proxy_key_header() {
    // Given a document endpoint that only answers requests carrying the
    // X-Proxy-Key header
    let mock_server = MockServer::start().await;
    mount_proxy_document(&mock_server).await;
    let service = EnvironmentService::new(settings(
        &mock_server.uri(),
        Some(PROXY_KEY),
        vec![environment_key_pair(CLIENT_KEY, SERVER_KEY)],
    ));

    // When / Then
    assert!(service.refresh_environment_caches().await);
    assert!(service.get_environment(CLIENT_KEY).await.is_ok());
}

#[tokio::test]
async fn test_document_fetch_without_proxy_key_sends_no_x_proxy_key_header() {
    // Given a statically configured proxy with no proxy key
    let mock_server = MockServer::start().await;
    mount_document(&mock_server).await;
    let service = EnvironmentService::new(settings(
        &mock_server.uri(),
        None,
        vec![EnvironmentKeyPair {
            client_side_key: CLIENT_KEY.to_string(),
            server_side_key: SERVER_KEY.to_string(),
        }],
    ));

    // When
    assert!(service.refresh_environment_caches().await);

    // Then the document fetch is byte-identical to today's
    let fetches = requests_to(&mock_server, "/environment-document/").await;
    assert!(!fetches.is_empty());
    assert!(
        fetches
            .iter()
            .all(|request| !request.headers.contains_key("X-Proxy-Key"))
    );
}

struct EmptyEnvironmentDocumentSource;

#[async_trait]
impl EnvironmentDocumentSource for EmptyEnvironmentDocumentSource {
    async fn environment_documents(&self, _: &[&str]) -> HashMap<String, Arc<Value>> {
        HashMap::new()
    }
}

#[tokio::test]
async fn an_omitted_document_retains_the_cached_copy_without_http() {
    // Given
    let upstream = MockServer::start().await;
    let service = EnvironmentService::new(settings(
        &upstream.uri(),
        None,
        vec![environment_key_pair(CLIENT_KEY, SERVER_KEY)],
    ))
    .with_environment_document_source(Arc::new(EmptyEnvironmentDocumentSource));
    let cached = document_body();
    service
        .cache
        .put_environment(CLIENT_KEY, cached.clone())
        .await;

    // When
    let refreshed = service.refresh_environment_caches().await;

    // Then
    assert!(refreshed);
    assert!(service.last_updated_at.read().await.is_some());
    assert_eq!(*service.get_environment(CLIENT_KEY).await.unwrap(), cached);
    assert!(upstream.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_omitted_document_stays_unavailable_on_a_cold_start_without_http() {
    // Given
    let upstream = MockServer::start().await;
    let service = EnvironmentService::new(settings(
        &upstream.uri(),
        None,
        vec![environment_key_pair(CLIENT_KEY, SERVER_KEY)],
    ))
    .with_environment_document_source(Arc::new(EmptyEnvironmentDocumentSource));

    // When
    let refreshed = service.refresh_environment_caches().await;

    // Then
    assert!(refreshed);
    assert!(service.get_environment(CLIENT_KEY).await.is_err());
    assert!(upstream.received_requests().await.unwrap().is_empty());
}
