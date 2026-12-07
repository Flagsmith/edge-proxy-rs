use crate::error::{EdgeProxyError, Result};
use serde::de::{self, DeserializeOwned};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::io;
use validator::Validate;

#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
pub struct EnvironmentKeyPair {
    #[validate(length(min = 1))]
    pub server_side_key: String,
    #[validate(length(min = 1))]
    pub client_side_key: String,
}

impl EnvironmentKeyPair {
    pub fn validate_server_key(&self) -> Result<()> {
        if !self.server_side_key.starts_with("ser.") {
            return Err(EdgeProxyError::ConfigurationError(
                "server_side_key must start with 'ser.'".to_string(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerSettings {
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
}

fn default_host() -> String {
    "0.0.0.0".to_string()
}

fn default_port() -> u16 {
    8000
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            host: default_host(),
            port: default_port(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoggingSettings {
    #[serde(default = "default_log_level")]
    pub log_level: String,
    #[serde(default = "default_log_format")]
    pub log_format: String,
    #[serde(default)]
    pub use_colors: bool,
}

fn default_log_level() -> String {
    "INFO".to_string()
}

fn default_log_format() -> String {
    "generic".to_string()
}

impl Default for LoggingSettings {
    fn default() -> Self {
        Self {
            log_level: default_log_level(),
            log_format: default_log_format(),
            use_colors: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthCheckSettings {
    #[serde(default = "default_environment_update_grace_period_seconds")]
    pub environment_update_grace_period_seconds: Option<u64>,
}

fn default_environment_update_grace_period_seconds() -> Option<u64> {
    Some(120)
}

impl Default for HealthCheckSettings {
    fn default() -> Self {
        Self {
            environment_update_grace_period_seconds:
                default_environment_update_grace_period_seconds(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Validate)]
pub struct AppSettings {
    // Optional so the environment set can also come from runtime discovery
    #[serde(default, deserialize_with = "json_str_or_native")]
    #[validate(nested)]
    pub environment_key_pairs: Vec<EnvironmentKeyPair>,
    /// Credential for the proxy config endpoint; when set, the served
    /// environments are kept in sync with it at every poll.
    #[serde(default)]
    #[validate(length(min = 1))]
    pub proxy_key: Option<String>,
    #[serde(default = "default_api_url")]
    pub api_url: String,
    #[serde(
        default = "default_api_poll_frequency",
        deserialize_with = "json_str_or_native"
    )]
    pub api_poll_frequency_seconds: u64,
    #[serde(
        default = "default_api_poll_timeout",
        deserialize_with = "json_str_or_native"
    )]
    pub api_poll_timeout_seconds: u64,
    #[serde(
        default = "default_allow_origins",
        deserialize_with = "json_str_or_native"
    )]
    pub allow_origins: Vec<String>,
    // A zero interval would panic the flush task silently.
    #[serde(
        default = "default_usage_flush_interval",
        deserialize_with = "json_str_or_native"
    )]
    #[validate(range(min = 1))]
    pub usage_flush_interval_seconds: u64,
    #[serde(default, deserialize_with = "json_str_or_native")]
    pub server: ServerSettings,
    #[serde(default, deserialize_with = "json_str_or_native")]
    pub logging: LoggingSettings,
    #[serde(default, deserialize_with = "json_str_or_native")]
    pub health_check: HealthCheckSettings,
    #[serde(skip)]
    pub missing_config_file_path: Option<String>,
}

fn default_api_url() -> String {
    "https://edge.api.flagsmith.com/api/v1".to_string()
}

fn default_api_poll_frequency() -> u64 {
    60
}

fn default_api_poll_timeout() -> u64 {
    5
}

fn default_allow_origins() -> Vec<String> {
    vec!["*".to_string()]
}

fn default_usage_flush_interval() -> u64 {
    60
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            environment_key_pairs: vec![],
            proxy_key: None,
            api_url: default_api_url(),
            api_poll_frequency_seconds: default_api_poll_frequency(),
            api_poll_timeout_seconds: default_api_poll_timeout(),
            allow_origins: default_allow_origins(),
            usage_flush_interval_seconds: default_usage_flush_interval(),
            server: ServerSettings::default(),
            logging: LoggingSettings::default(),
            health_check: HealthCheckSettings::default(),
            missing_config_file_path: None,
        }
    }
}

impl AppSettings {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_value(value: Value) -> Result<Self> {
        let settings: AppSettings = serde_path_to_error::deserialize(value).map_err(|e| {
            EdgeProxyError::ConfigurationError(format!(
                "Failed to parse config at {}: {}",
                e.path(),
                e.inner()
            ))
        })?;

        settings.validate().map_err(|e| {
            EdgeProxyError::ConfigurationError(format!("Invalid configuration: {}", e))
        })?;

        for pair in &settings.environment_key_pairs {
            pair.validate_server_key()?;
        }

        Ok(settings)
    }
}

fn read_config_file(path: &str) -> Result<Option<Value>> {
    let config_str = match fs::read_to_string(path) {
        Ok(config_str) => config_str,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(EdgeProxyError::ConfigurationError(format!(
                "Failed to read config file: {}",
                e
            )));
        }
    };

    serde_json::from_str(&config_str).map(Some).map_err(|e| {
        EdgeProxyError::ConfigurationError(format!("Failed to parse config file: {}", e))
    })
}

/// Deserialises a setting given natively in the config file or as a JSON string
/// from an environment variable.
pub fn json_str_or_native<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    match Value::deserialize(deserializer)? {
        Value::String(json) => serde_json::from_str(&json).map_err(de::Error::custom),
        value => T::deserialize(value).map_err(de::Error::custom),
    }
}

fn apply_env_overrides(
    mut config: Value,
    defaults: &Value,
    env_vars: impl IntoIterator<Item = (String, String)>,
) -> Result<Value> {
    let Value::Object(fields) = &mut config else {
        return Err(EdgeProxyError::ConfigurationError(
            "Config file must contain a JSON object".to_string(),
        ));
    };

    for (name, raw) in env_vars {
        let key = name.to_lowercase();
        // Compose passes `VAR: ${VAR}` through as empty when unset on the host
        if raw.is_empty() || defaults.get(&key).is_none() {
            continue;
        }
        fields.insert(key, Value::String(raw));
    }

    Ok(config)
}

pub struct LoadedConfig {
    pub config: Value,
    /// Set when the config file does not exist, to the path that was tried
    pub missing_config_file_path: Option<String>,
}

/// Reads the config file and applies environment variable overrides for the
/// top-level settings of `T`, so applications built on this crate can load their
/// own settings the same way.
pub fn load_config<T: Default + Serialize>() -> Result<LoadedConfig> {
    let config_file_path =
        std::env::var("CONFIG_PATH").unwrap_or_else(|_| "./config.json".to_string());

    let (file_config, missing_config_file_path) = match read_config_file(&config_file_path)? {
        Some(file_config) => (file_config, None),
        // Settings may come entirely from environment variables
        None => (Value::Object(Map::new()), Some(config_file_path)),
    };

    let defaults = serde_json::to_value(T::default())?;
    // vars() panics on non-UTF-8 entries, even ones unrelated to the proxy
    let string_env_vars = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)));
    let config = apply_env_overrides(file_config, &defaults, string_env_vars)?;
    Ok(LoadedConfig {
        config,
        missing_config_file_path,
    })
}

pub fn get_settings() -> Result<AppSettings> {
    let loaded = load_config::<AppSettings>()?;
    let mut settings = AppSettings::from_value(loaded.config)?;
    settings.missing_config_file_path = loaded.missing_config_file_path;
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_with_empty_proxy_key_is_invalid() {
        // Given an empty proxy_key, which would silently fail every sync
        let settings: AppSettings = serde_json::from_str(r#"{"proxy_key": ""}"#).unwrap();

        // Then
        assert!(settings.validate().is_err());
    }

    #[test]
    fn test_config_with_zero_usage_flush_interval_is_invalid() {
        // Given an interval that would panic the flush task
        let settings: AppSettings =
            serde_json::from_str(r#"{"usage_flush_interval_seconds": 0}"#).unwrap();

        // Then
        assert!(settings.validate().is_err());
    }

    #[test]
    fn test_config_with_only_a_proxy_key_is_valid() {
        // Given a config file that relies entirely on the proxy config
        let settings: AppSettings = serde_json::from_str(r#"{"proxy_key": "pk.secret"}"#).unwrap();

        // Then
        assert_eq!(settings.proxy_key.as_deref(), Some("pk.secret"));
        assert!(settings.environment_key_pairs.is_empty());
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn test_config_without_environment_key_pairs_parses_to_empty_valid_set() {
        // Given a config file omitting environment_key_pairs entirely
        let settings: AppSettings = serde_json::from_str("{}").unwrap();

        // Then it behaves like an explicitly empty list and validates
        assert!(settings.environment_key_pairs.is_empty());
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn test_missing_config_file_reads_as_none() {
        // Given
        let path = "/nonexistent/config.json";

        // When
        let config = read_config_file(path).unwrap();

        // Then
        assert!(config.is_none());
    }

    fn app_defaults() -> Value {
        serde_json::to_value(AppSettings::default()).unwrap()
    }

    #[test]
    fn test_env_overrides_apply_to_the_settings_named_in_defaults() {
        // Given defaults of an application with its own setting
        let defaults = serde_json::json!({"identity_db": null});
        let vars = [("IDENTITY_DB", "{}"), ("API_URL", "https://example.com")];

        // When
        let config = apply_env_overrides(serde_json::json!({}), &defaults, env(&vars)).unwrap();

        // Then only that application's setting is picked up
        assert_eq!(config, serde_json::json!({"identity_db": "{}"}));
    }

    fn env(vars: &[(&str, &str)]) -> Vec<(String, String)> {
        vars.iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    fn settings_from(config: Value, vars: &[(&str, &str)]) -> Result<AppSettings> {
        AppSettings::from_value(apply_env_overrides(config, &app_defaults(), env(vars))?)
    }

    #[test]
    fn test_env_only_config_loads_environment_key_pairs() {
        // Given
        let vars = [(
            "ENVIRONMENT_KEY_PAIRS",
            r#"[{"server_side_key":"ser.abc","client_side_key":"abc"}]"#,
        )];

        // When
        let settings = settings_from(serde_json::json!({}), &vars).unwrap();

        // Then
        assert_eq!(settings.environment_key_pairs.len(), 1);
        assert_eq!(settings.environment_key_pairs[0].client_side_key, "abc");
    }

    #[test]
    fn test_env_takes_precedence_over_config_file() {
        // Given
        let config = serde_json::json!({
            "api_url": "https://file.example.com/api/v1",
            "api_poll_frequency_seconds": 30,
        });
        let vars = [
            ("API_URL", "https://env.example.com/api/v1"),
            ("API_POLL_FREQUENCY_SECONDS", "5"),
        ];

        // When
        let settings = settings_from(config, &vars).unwrap();

        // Then
        assert_eq!(settings.api_url, "https://env.example.com/api/v1");
        assert_eq!(settings.api_poll_frequency_seconds, 5);
    }

    #[test]
    fn test_env_raw_field_keeps_numeric_looking_value_as_string() {
        // Given
        let vars = [("PROXY_KEY", "123")];

        // When
        let settings = settings_from(serde_json::json!({}), &vars).unwrap();

        // Then
        assert_eq!(settings.proxy_key.as_deref(), Some("123"));
    }

    #[test]
    fn test_env_names_are_case_insensitive() {
        // Given
        let vars = [("api_poll_timeout_seconds", "9")];

        // When
        let settings = settings_from(serde_json::json!({}), &vars).unwrap();

        // Then
        assert_eq!(settings.api_poll_timeout_seconds, 9);
    }

    #[test]
    fn test_env_object_replaces_config_file_object() {
        // Given
        let config = serde_json::json!({
            "logging": {"log_level": "INFO", "log_format": "json"},
        });
        let vars = [("LOGGING", r#"{"log_level":"DEBUG"}"#)];

        // When
        let settings = settings_from(config, &vars).unwrap();

        // Then
        assert_eq!(settings.logging.log_level, "DEBUG");
        assert_eq!(settings.logging.log_format, default_log_format());
    }

    #[test]
    fn test_env_string_field_starting_with_brace_stays_a_string() {
        // Given
        let vars = [("PROXY_KEY", "{abc")];

        // When
        let settings = settings_from(serde_json::json!({}), &vars).unwrap();

        // Then
        assert_eq!(settings.proxy_key.as_deref(), Some("{abc"));
    }

    #[test]
    fn test_env_invalid_json_errors_naming_the_field() {
        // Given
        let vars = [("ENVIRONMENT_KEY_PAIRS", "[{oops")];

        // When
        let result = settings_from(serde_json::json!({}), &vars);

        // Then
        let error = result.unwrap_err().to_string();
        assert!(error.contains("environment_key_pairs"), "{error}");
    }

    #[test]
    fn test_config_file_numbers_still_parse() {
        // Given
        let config = serde_json::json!({"api_poll_timeout_seconds": 7});

        // When
        let settings = settings_from(config, &[]).unwrap();

        // Then
        assert_eq!(settings.api_poll_timeout_seconds, 7);
    }

    #[test]
    fn test_env_non_numeric_value_for_number_field_is_rejected() {
        // Given
        let vars = [("API_POLL_FREQUENCY_SECONDS", "soon")];

        // When
        let result = settings_from(serde_json::json!({}), &vars);

        // Then
        assert!(result.is_err());
    }

    #[test]
    fn test_health_check_without_grace_period_uses_default() {
        // Given
        let vars = [("HEALTH_CHECK", "{}")];

        // When
        let settings = settings_from(serde_json::json!({}), &vars).unwrap();

        // Then
        assert_eq!(
            settings
                .health_check
                .environment_update_grace_period_seconds,
            Some(120)
        );
    }

    #[test]
    fn test_health_check_with_null_grace_period_disables_staleness_check() {
        // Given
        let vars = [(
            "HEALTH_CHECK",
            r#"{"environment_update_grace_period_seconds":null}"#,
        )];

        // When
        let settings = settings_from(serde_json::json!({}), &vars).unwrap();

        // Then
        assert_eq!(
            settings
                .health_check
                .environment_update_grace_period_seconds,
            None
        );
    }

    #[test]
    fn test_env_empty_values_are_ignored() {
        // Given
        let config = serde_json::json!({"proxy_key": "pk.from-file"});
        let vars = [("PROXY_KEY", ""), ("ENVIRONMENT_KEY_PAIRS", "")];

        // When
        let settings = settings_from(config, &vars).unwrap();

        // Then
        assert_eq!(settings.proxy_key.as_deref(), Some("pk.from-file"));
        assert!(settings.environment_key_pairs.is_empty());
    }

    #[test]
    fn test_env_unrelated_variables_are_ignored() {
        // Given
        let vars = [("PATH", "/usr/bin"), ("HOME", "not json")];

        // When
        let config =
            apply_env_overrides(serde_json::json!({}), &app_defaults(), env(&vars)).unwrap();

        // Then
        assert_eq!(config, serde_json::json!({}));
    }

    #[test]
    fn test_client_side_key_validation_valid() {
        // Given
        let pair = EnvironmentKeyPair {
            server_side_key: "ser.456".to_string(),
            client_side_key: "abc123".to_string(),
        };

        // When
        let result = pair.validate_server_key();

        // Then
        assert!(result.is_ok());
    }

    #[test]
    fn test_client_side_key_validation_invalid() {
        // Given
        let pair = EnvironmentKeyPair {
            server_side_key: "456".to_string(),
            client_side_key: "abc123".to_string(),
        };

        // When
        let result = pair.validate_server_key();

        // Then
        assert!(result.is_err());
    }

    #[test]
    fn test_client_side_key_validation_empty_server_key() {
        // Given
        let pair = EnvironmentKeyPair {
            server_side_key: "".to_string(),
            client_side_key: "abc123".to_string(),
        };

        // When
        let result = pair.validate();

        // Then
        assert!(result.is_err());
    }

    #[test]
    fn test_client_side_key_validation_empty_client_key() {
        // Given
        let pair = EnvironmentKeyPair {
            server_side_key: "ser.456".to_string(),
            client_side_key: "".to_string(),
        };

        // When
        let result = pair.validate();

        // Then
        assert!(result.is_err());
    }
}
