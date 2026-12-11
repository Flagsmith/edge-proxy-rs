use super::settings::LoggingSettings;
use tracing::Level;
use tracing_subscriber::{EnvFilter, Layer, Registry, fmt, prelude::*};

/// `extra_layer` is not filtered by the log level settings. Pass
/// `None::<Identity>` when there is none.
pub fn setup_logging<L>(settings: &LoggingSettings, extra_layer: L)
where
    L: Layer<Registry> + Send + Sync + 'static,
{
    let log_level = match settings.log_level.to_uppercase().as_str() {
        "CRITICAL" | "ERROR" => Level::ERROR,
        "WARNING" | "WARN" => Level::WARN,
        "INFO" => Level::INFO,
        "DEBUG" => Level::DEBUG,
        "TRACE" => Level::TRACE,
        _ => Level::INFO,
    };

    let env_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(log_level.as_str()));

    let subscriber = tracing_subscriber::registry().with(extra_layer);

    match settings.log_format.as_str() {
        "json" => {
            let fmt_layer = fmt::layer().json().with_filter(env_filter);
            subscriber.with(fmt_layer).init();
        }
        _ => {
            // "generic" format
            let fmt_layer = fmt::layer()
                .with_ansi(settings.use_colors)
                .with_target(false)
                .with_filter(env_filter);
            subscriber.with(fmt_layer).init();
        }
    }
}
