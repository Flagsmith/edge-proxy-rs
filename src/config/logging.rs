use super::settings::LoggingSettings;
use tracing::Level;
use tracing_subscriber::{EnvFilter, Layer, Registry, fmt, prelude::*};

/// Installs the global logger. The log level settings filter only the log
/// output, so `extra_layer` sees every event and must filter for itself.
/// Pass `None::<Identity>` when there is none: a bare `Identity` asks for
/// every level, which turns on debug spans the log output then discards.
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
