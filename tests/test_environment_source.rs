use async_trait::async_trait;
use edge_proxy::config::settings::AppSettings;
use edge_proxy::environments::{EnvironmentKeys, EnvironmentSource, ServerKey};
use edge_proxy::services::EnvironmentService;
use serde_json::{Value, json};
use std::sync::Arc;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const CLIENT_KEY: &str = "source_client_key";
const SERVER_KEY: &str = "ser.source_key";

struct FixedEnvironmentSource {
    environments: Vec<EnvironmentKeys>,
}

#[async_trait]
impl EnvironmentSource for FixedEnvironmentSource {
    async fn environments(&self) -> anyhow::Result<Vec<EnvironmentKeys>> {
        Ok(self.environments.clone())
    }
}

fn source_listing_one_environment() -> Arc<dyn EnvironmentSource> {
    Arc::new(FixedEnvironmentSource {
        environments: vec![EnvironmentKeys {
            client_key: CLIENT_KEY.to_string(),
            server_keys: vec![ServerKey {
                key: SERVER_KEY.to_string(),
                active: true,
                expires_at: None,
            }],
        }],
    })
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
        "feature_states": [],
        "identity_overrides": [],
    })
}

async fn mount_document(mock_server: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/environment-document/"))
        .and(header("X-Environment-Key", SERVER_KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(document_body()))
        .mount(mock_server)
        .await;
}

#[tokio::test]
async fn test_environment_from_environment_source_is_served_after_one_refresh() {
    // Given a service with no proxy key and a source listing one environment
    let mock_server = MockServer::start().await;
    mount_document(&mock_server).await;
    let settings = AppSettings {
        api_url: mock_server.uri(),
        ..AppSettings::default()
    };
    let service =
        EnvironmentService::new(settings).with_environment_source(source_listing_one_environment());

    // When
    let all_success = service.refresh_environment_caches().await;

    // Then both keys serve the environment
    assert!(all_success);
    let by_client_key = service.get_environment(CLIENT_KEY).await.unwrap();
    let by_server_key = service.get_environment(SERVER_KEY).await.unwrap();
    assert_eq!(by_client_key["api_key"], CLIENT_KEY);
    assert_eq!(by_server_key["api_key"], CLIENT_KEY);
}

#[tokio::test]
async fn test_environment_source_replaces_the_proxy_config_fetch() {
    // Given a service with a proxy key and a source listing one environment
    let mock_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/proxy/config/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .expect(0)
        .mount(&mock_server)
        .await;
    mount_document(&mock_server).await;
    let settings = AppSettings {
        proxy_key: Some("pk.test_proxy_key".to_string()),
        api_url: mock_server.uri(),
        ..AppSettings::default()
    };
    let service =
        EnvironmentService::new(settings).with_environment_source(source_listing_one_environment());

    // When
    let all_success = service.refresh_environment_caches().await;

    // Then the source's environment is served and the proxy config is
    // never fetched
    assert!(all_success);
    let environment = service.get_environment(CLIENT_KEY).await.unwrap();
    assert_eq!(environment["api_key"], CLIENT_KEY);
    mock_server.verify().await;
}
