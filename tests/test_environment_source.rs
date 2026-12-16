use async_trait::async_trait;
use edge_proxy::config::settings::{AppSettings, EnvironmentKeyPair};
use edge_proxy::environments::{EnvironmentKeys, EnvironmentSource, ServerKey};
use edge_proxy::error::EdgeProxyError;
use edge_proxy::services::EnvironmentService;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tracing_test::traced_test;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const CLIENT_KEY: &str = "source_client_key";
const SERVER_KEY: &str = "ser.source_key";
const PROXY_KEY: &str = "pk.test_proxy_key";

/// A list of environments, or the message of the error the source fails
/// with.
type Answer = Result<Vec<EnvironmentKeys>, String>;

/// Gives its answers in order, one per call, then keeps repeating the last.
struct QueuedEnvironmentSource {
    answers: Mutex<VecDeque<Answer>>,
}

fn queued_source(answers: Vec<Answer>) -> Arc<dyn EnvironmentSource> {
    Arc::new(QueuedEnvironmentSource {
        answers: Mutex::new(answers.into()),
    })
}

#[async_trait]
impl EnvironmentSource for QueuedEnvironmentSource {
    async fn environments(&self) -> anyhow::Result<Vec<EnvironmentKeys>> {
        let mut answers = self.answers.lock().unwrap();
        let answer = if answers.len() > 1 {
            answers.pop_front().unwrap()
        } else {
            answers[0].clone()
        };
        answer.map_err(anyhow::Error::msg)
    }
}

fn environment(client_key: &str, server_key: &str) -> EnvironmentKeys {
    EnvironmentKeys {
        client_key: client_key.to_string(),
        server_keys: vec![ServerKey {
            key: server_key.to_string(),
            active: true,
            expires_at: None,
        }],
    }
}

/// The environment `CLIENT_KEY` with its only server key deactivated.
fn deactivated_environment() -> EnvironmentKeys {
    EnvironmentKeys {
        client_key: CLIENT_KEY.to_string(),
        server_keys: vec![ServerKey {
            key: SERVER_KEY.to_string(),
            active: false,
            expires_at: None,
        }],
    }
}

fn settings(api_url: &str, pairs: Vec<EnvironmentKeyPair>) -> AppSettings {
    AppSettings {
        environment_key_pairs: pairs,
        api_url: api_url.to_string(),
        ..AppSettings::default()
    }
}

fn document_body(client_key: &str) -> Value {
    json!({
        "id": 1,
        "api_key": client_key,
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
                "feature_state_value": "source_value",
                "feature": {"id": 1, "name": "source_flag", "type": "STANDARD"},
                "enabled": true,
                "featurestate_uuid": "fs-uuid-1",
            }
        ],
        "identity_overrides": [],
    })
}

async fn mount_document(mock_server: &MockServer, server_key: &str, client_key: &str) {
    Mock::given(method("GET"))
        .and(path("/environment-document/"))
        .and(header("X-Environment-Key", server_key))
        .respond_with(ResponseTemplate::new(200).set_body_json(document_body(client_key)))
        .mount(mock_server)
        .await;
}

async fn mount_proxy_document(mock_server: &MockServer, client_key: &str) {
    Mock::given(method("GET"))
        .and(path("/proxy/environment-document/"))
        .and(header("X-Environment-Key", client_key))
        .and(header("X-Proxy-Key", PROXY_KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(document_body(client_key)))
        .mount(mock_server)
        .await;
}

#[tokio::test]
async fn test_environment_from_environment_source_is_served_after_one_refresh() {
    // Given a source listing one environment
    let mock_server = MockServer::start().await;
    mount_document(&mock_server, SERVER_KEY, CLIENT_KEY).await;
    let service = EnvironmentService::new(settings(&mock_server.uri(), vec![]))
        .with_environment_source(queued_source(vec![Ok(vec![environment(
            CLIENT_KEY, SERVER_KEY,
        )])]));

    // When
    let all_success = service.refresh_environment_caches().await;

    // Then both keys serve the environment, flags included
    assert!(all_success);
    let by_client_key = service.get_environment(CLIENT_KEY).await.unwrap();
    let by_server_key = service.get_environment(SERVER_KEY).await.unwrap();
    assert_eq!(by_client_key["api_key"], CLIENT_KEY);
    assert_eq!(by_server_key["api_key"], CLIENT_KEY);
    let flags = service
        .get_flags_response_data(CLIENT_KEY, None)
        .await
        .unwrap();
    assert_eq!(flags.len(), 1);
}

#[tokio::test]
async fn test_environment_dropped_by_environment_source_is_removed_and_uncached() {
    // Given a served environment with a primed flags endpoint cache
    let mock_server = MockServer::start().await;
    mount_document(&mock_server, SERVER_KEY, CLIENT_KEY).await;
    let service = EnvironmentService::new(settings(&mock_server.uri(), vec![]))
        .with_environment_source(queued_source(vec![
            Ok(vec![environment(CLIENT_KEY, SERVER_KEY)]),
            Ok(vec![]),
        ]));
    service.refresh_environment_caches().await;
    assert!(
        service
            .get_flags_response_data(CLIENT_KEY, None)
            .await
            .is_ok()
    );

    // When the source's next answer omits the environment
    let all_success = service.refresh_environment_caches().await;

    // Then neither key is served and its cached document is gone
    assert!(all_success);
    assert!(matches!(
        service.get_flags_response_data(CLIENT_KEY, None).await,
        Err(EdgeProxyError::FlagsmithUnknownKey(_))
    ));
    assert!(matches!(
        service.get_environment(SERVER_KEY).await,
        Err(EdgeProxyError::FlagsmithUnknownKey(_))
    ));
    assert!(service.cache.get_environment(CLIENT_KEY).await.is_none());
}

#[tokio::test]
async fn test_static_environment_absent_from_environment_source_is_never_removed() {
    // Given a statically configured environment the source never lists
    let mock_server = MockServer::start().await;
    mount_document(&mock_server, "ser.static_key", "static_client").await;
    let service = EnvironmentService::new(settings(
        &mock_server.uri(),
        vec![EnvironmentKeyPair {
            client_side_key: "static_client".to_string(),
            server_side_key: "ser.static_key".to_string(),
        }],
    ))
    .with_environment_source(queued_source(vec![Ok(vec![])]));

    // When
    let all_success = service.refresh_environment_caches().await;

    // Then the static environment keeps being served
    assert!(all_success);
    assert!(service.get_environment("static_client").await.is_ok());
    assert!(service.get_environment("ser.static_key").await.is_ok());
}

#[tokio::test]
#[traced_test]
async fn test_environment_source_failure_removes_nothing() {
    // Given a served environment and a source that starts failing
    let mock_server = MockServer::start().await;
    mount_document(&mock_server, SERVER_KEY, CLIENT_KEY).await;
    let service = EnvironmentService::new(settings(&mock_server.uri(), vec![]))
        .with_environment_source(queued_source(vec![
            Ok(vec![environment(CLIENT_KEY, SERVER_KEY)]),
            Err("source unavailable".to_string()),
        ]));
    assert!(service.refresh_environment_caches().await);

    // When the next sync fails
    let all_success = service.refresh_environment_caches().await;

    // Then the failure is reported, with the source's error, but nothing
    // is removed
    assert!(!all_success);
    assert!(logs_contain(
        "Failed to fetch environments from the environment source"
    ));
    assert!(logs_contain("error=source unavailable"));
    assert!(service.get_environment(CLIENT_KEY).await.is_ok());
    assert!(service.get_environment(SERVER_KEY).await.is_ok());
}

#[tokio::test]
async fn test_server_key_rotation_stops_serving_the_old_key() {
    // Given a served environment whose document bytes are cached under
    // the old server key
    let mock_server = MockServer::start().await;
    mount_document(&mock_server, "ser.old_key", CLIENT_KEY).await;
    mount_document(&mock_server, "ser.new_key", CLIENT_KEY).await;
    let service = EnvironmentService::new(settings(&mock_server.uri(), vec![]))
        .with_environment_source(queued_source(vec![
            Ok(vec![environment(CLIENT_KEY, "ser.old_key")]),
            Ok(vec![environment(CLIENT_KEY, "ser.new_key")]),
        ]));
    service.refresh_environment_caches().await;
    assert!(service.get_environment_bytes("ser.old_key").await.is_ok());

    // When the source rotates the server key
    let all_success = service.refresh_environment_caches().await;

    // Then the old key stops serving — cached bytes included — and the
    // new key works
    assert!(all_success);
    assert!(matches!(
        service.get_environment_bytes("ser.old_key").await,
        Err(EdgeProxyError::FlagsmithUnknownKey(_))
    ));
    assert!(service.get_environment_bytes("ser.new_key").await.is_ok());
    assert!(service.get_environment(CLIENT_KEY).await.is_ok());
}

#[tokio::test]
async fn test_environment_without_usable_keys_is_skipped_not_failed() {
    // Given no proxy key, and a source listing a healthy environment and
    // a brand-new one with no server-side keys yet
    let mock_server = MockServer::start().await;
    mount_document(&mock_server, SERVER_KEY, CLIENT_KEY).await;
    let keyless = EnvironmentKeys {
        client_key: "keyless_client".to_string(),
        server_keys: vec![],
    };
    let service =
        EnvironmentService::new(settings(&mock_server.uri(), vec![])).with_environment_source(
            queued_source(vec![Ok(vec![environment(CLIENT_KEY, SERVER_KEY), keyless])]),
        );

    // When
    let all_success = service.refresh_environment_caches().await;

    // Then the poll succeeds — /health stays green — the healthy
    // environment serves, and the key-less one is simply not indexed
    assert!(all_success);
    assert!(service.get_environment(CLIENT_KEY).await.is_ok());
    assert!(matches!(
        service.get_environment("keyless_client").await,
        Err(EdgeProxyError::FlagsmithUnknownKey(_))
    ));
}

#[tokio::test]
async fn test_environment_without_server_keys_is_served_by_its_client_key_with_a_proxy_key() {
    // Given a proxy key, and a source listing one environment with a
    // server-side key and one with none
    let mock_server = MockServer::start().await;
    mount_proxy_document(&mock_server, CLIENT_KEY).await;
    mount_proxy_document(&mock_server, "keyless_client").await;
    let keyless = EnvironmentKeys {
        client_key: "keyless_client".to_string(),
        server_keys: vec![],
    };
    let service = EnvironmentService::new(AppSettings {
        proxy_key: Some(PROXY_KEY.to_string()),
        ..settings(&mock_server.uri(), vec![])
    })
    .with_environment_source(queued_source(vec![Ok(vec![
        environment(CLIENT_KEY, SERVER_KEY),
        keyless,
    ])]));

    // When
    let all_success = service.refresh_environment_caches().await;

    // Then both environments serve
    assert!(all_success);
    assert!(service.get_environment(CLIENT_KEY).await.is_ok());
    assert!(service.get_environment("keyless_client").await.is_ok());
}

#[tokio::test]
async fn test_environment_whose_only_key_is_deactivated_is_dropped() {
    // Given no proxy key, and a served environment whose only key the
    // source then reports as inactive
    let mock_server = MockServer::start().await;
    mount_document(&mock_server, SERVER_KEY, CLIENT_KEY).await;
    let service = EnvironmentService::new(settings(&mock_server.uri(), vec![]))
        .with_environment_source(queued_source(vec![
            Ok(vec![environment(CLIENT_KEY, SERVER_KEY)]),
            Ok(vec![deactivated_environment()]),
        ]));
    service.refresh_environment_caches().await;
    assert!(service.get_environment(SERVER_KEY).await.is_ok());

    // When
    let all_success = service.refresh_environment_caches().await;

    // Then the environment is dropped entirely and the poll stays healthy
    assert!(all_success);
    assert!(matches!(
        service.get_environment(SERVER_KEY).await,
        Err(EdgeProxyError::FlagsmithUnknownKey(_))
    ));
    assert!(matches!(
        service.get_environment(CLIENT_KEY).await,
        Err(EdgeProxyError::FlagsmithUnknownKey(_))
    ));
}

#[tokio::test]
async fn test_environment_whose_only_server_key_is_deactivated_keeps_serving_its_client_key_with_a_proxy_key()
 {
    // Given a proxy key, and a served environment whose only key the
    // source then reports as inactive
    let mock_server = MockServer::start().await;
    mount_proxy_document(&mock_server, CLIENT_KEY).await;
    let service = EnvironmentService::new(AppSettings {
        proxy_key: Some(PROXY_KEY.to_string()),
        ..settings(&mock_server.uri(), vec![])
    })
    .with_environment_source(queued_source(vec![
        Ok(vec![environment(CLIENT_KEY, SERVER_KEY)]),
        Ok(vec![deactivated_environment()]),
    ]));
    service.refresh_environment_caches().await;
    assert!(service.get_environment(SERVER_KEY).await.is_ok());

    // When
    let all_success = service.refresh_environment_caches().await;

    // Then the server-side key stops serving and the client-side key
    // keeps serving
    assert!(all_success);
    assert!(matches!(
        service.get_environment(SERVER_KEY).await,
        Err(EdgeProxyError::FlagsmithUnknownKey(_))
    ));
    assert!(service.get_environment(CLIENT_KEY).await.is_ok());
}

#[tokio::test]
async fn test_proxy_key_without_environment_source_never_calls_the_proxy_config_endpoint() {
    // Given a proxy key, no installed source, and a proxy config endpoint
    // that would list an environment
    let mock_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/proxy/config/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "client_side_key": CLIENT_KEY,
            "server_side_keys": [{"key": SERVER_KEY, "active": true, "expires_at": null}],
        }])))
        .expect(0)
        .mount(&mock_server)
        .await;
    mount_document(&mock_server, SERVER_KEY, CLIENT_KEY).await;
    let service = EnvironmentService::new(AppSettings {
        proxy_key: Some(PROXY_KEY.to_string()),
        ..settings(&mock_server.uri(), vec![])
    });

    // When
    service.refresh_environment_caches().await;

    // Then the endpoint is never called and nothing is served
    mock_server.verify().await;
    assert!(matches!(
        service.get_environment(CLIENT_KEY).await,
        Err(EdgeProxyError::FlagsmithUnknownKey(_))
    ));
}

/// Fails with an error that has an underlying cause.
struct FailingEnvironmentSource;

#[async_trait]
impl EnvironmentSource for FailingEnvironmentSource {
    async fn environments(&self) -> anyhow::Result<Vec<EnvironmentKeys>> {
        Err(anyhow::anyhow!("connection refused").context("could not reach the API"))
    }
}

#[tokio::test]
#[traced_test]
async fn test_environment_source_failure_logs_the_underlying_cause() {
    // Given a source whose error has an underlying cause
    let mock_server = MockServer::start().await;
    let service = EnvironmentService::new(settings(&mock_server.uri(), vec![]))
        .with_environment_source(Arc::new(FailingEnvironmentSource));

    // When the source fails
    let all_success = service.refresh_environment_caches().await;

    // Then the log names the cause, not only the outer message
    assert!(!all_success);
    assert!(logs_contain(
        "Failed to fetch environments from the environment source"
    ));
    assert!(logs_contain(
        "error=could not reach the API: connection refused"
    ));
}
