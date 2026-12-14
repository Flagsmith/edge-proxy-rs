use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;
use thiserror::Error;
use validator::{ValidationErrors, ValidationErrorsKind};

#[derive(Error, Debug)]
pub enum EdgeProxyError {
    #[error("validation error: {0}")]
    Validation(String),

    #[error("unknown key '{0}'")]
    FlagsmithUnknownKey(String),

    #[error("feature '{0}' not found")]
    FeatureNotFound(String),

    #[error("service unavailable: {0}")]
    ServiceUnavailable(String),

    #[error("configuration error: {0}")]
    ConfigurationError(String),

    #[error("HTTP request failed")]
    HttpError(#[from] reqwest::Error),

    #[error("JSON serialization error")]
    SerializationError(#[from] serde_json::Error),
}

/// An error's message followed by the message of each underlying cause.
/// Use it when logging: an error's own message leaves its causes out, and
/// `reqwest` says only "error sending request" at the top level; the timeout,
/// connection or DNS failure behind it sits further down the chain.
pub fn error_chain(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(": ");
        message.push_str(&cause.to_string());
        source = cause.source();
    }
    message
}

impl IntoResponse for EdgeProxyError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            EdgeProxyError::Validation(msg) => (StatusCode::BAD_REQUEST, msg),
            EdgeProxyError::FlagsmithUnknownKey(key) => {
                (StatusCode::UNAUTHORIZED, format!("unknown key '{}'", key))
            }
            EdgeProxyError::FeatureNotFound(feature) => (
                StatusCode::NOT_FOUND,
                format!("feature '{}' not found", feature),
            ),
            EdgeProxyError::ServiceUnavailable(msg) => (StatusCode::SERVICE_UNAVAILABLE, msg),
            EdgeProxyError::ConfigurationError(msg) => (StatusCode::INTERNAL_SERVER_ERROR, msg),
            EdgeProxyError::HttpError(e) => (StatusCode::BAD_GATEWAY, e.to_string()),
            EdgeProxyError::SerializationError(e) => {
                (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
            }
        };

        let status_name = match status {
            StatusCode::BAD_REQUEST => "bad_request",
            StatusCode::UNAUTHORIZED => "unauthorized",
            StatusCode::NOT_FOUND => "not_found",
            StatusCode::SERVICE_UNAVAILABLE => "service_unavailable",
            _ => "error",
        };

        let body = Json(json!({
            "status": status_name,
            "message": message,
        }));

        (status, body).into_response()
    }
}

impl From<ValidationErrors> for EdgeProxyError {
    fn from(errors: ValidationErrors) -> Self {
        let mut messages = flatten_validation_errors(&errors);
        messages.sort();
        EdgeProxyError::Validation(messages.join("; "))
    }
}

fn flatten_validation_errors(errors: &ValidationErrors) -> Vec<String> {
    let mut messages = Vec::new();
    for (field, kind) in errors.errors() {
        match kind {
            ValidationErrorsKind::Field(field_errors) => {
                for error in field_errors {
                    let message = error.message.as_deref().unwrap_or(&error.code);
                    messages.push(format!("{field}: {message}"));
                }
            }
            ValidationErrorsKind::Struct(nested) => {
                for message in flatten_validation_errors(nested) {
                    messages.push(format!("{field}.{message}"));
                }
            }
            ValidationErrorsKind::List(items) => {
                for (index, nested) in items {
                    for message in flatten_validation_errors(nested) {
                        messages.push(format!("{field}[{index}].{message}"));
                    }
                }
            }
        }
    }
    messages
}

pub type Result<T> = std::result::Result<T, EdgeProxyError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Error, Debug)]
    #[error("outer")]
    struct Outer(#[source] Inner);

    #[derive(Error, Debug)]
    #[error("inner")]
    struct Inner;

    #[test]
    fn error_chain_appends_every_cause() {
        // Given
        let error = Outer(Inner);

        // When
        let message = error_chain(&error);

        // Then
        assert_eq!(message, "outer: inner");
    }

    #[test]
    fn error_chain_of_an_error_without_a_cause_is_its_message() {
        // Given
        let error = Inner;

        // When
        let message = error_chain(&error);

        // Then
        assert_eq!(message, "inner");
    }

    #[tokio::test]
    async fn error_chain_of_a_failed_request_names_the_underlying_cause() {
        // Given a request to a port that refuses connections
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        drop(listener);
        let cause = reqwest::get(&url).await.unwrap_err();
        let expected = format!("HTTP request failed: {}", error_chain(&cause));

        // When
        let message = error_chain(&EdgeProxyError::from(cause));

        // Then each cause appears once, down to the refused connection
        assert_eq!(message, expected);
        assert_eq!(message.matches("error sending request").count(), 1);
        assert!(message.to_lowercase().contains("connection refused"));
    }
}
