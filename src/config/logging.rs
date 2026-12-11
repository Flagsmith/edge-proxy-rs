use super::settings::LoggingSettings;
use tracing::{Level, Subscriber};
use tracing_subscriber::{EnvFilter, Layer, Registry, fmt, prelude::*};

pub fn setup_logging(settings: &LoggingSettings) {
    subscriber(settings, Vec::new()).init();
}

/// The log level settings filter only the log output, not `layers`.
pub(crate) fn subscriber(
    settings: &LoggingSettings,
    layers: Vec<Box<dyn Layer<Registry> + Send + Sync>>,
) -> impl Subscriber + Send + Sync + use<> {
    subscriber_with_rust_log(settings, layers, std::env::var("RUST_LOG").ok().as_deref())
}

fn subscriber_with_rust_log(
    settings: &LoggingSettings,
    mut layers: Vec<Box<dyn Layer<Registry> + Send + Sync>>,
    rust_log: Option<&str>,
) -> impl Subscriber + Send + Sync + use<> {
    let log_level = match settings.log_level.to_uppercase().as_str() {
        "CRITICAL" | "ERROR" => Level::ERROR,
        "WARNING" | "WARN" => Level::WARN,
        "INFO" => Level::INFO,
        "DEBUG" => Level::DEBUG,
        "TRACE" => Level::TRACE,
        _ => Level::INFO,
    };

    let env_filter = rust_log
        .and_then(|directives| EnvFilter::try_new(directives).ok())
        .unwrap_or_else(|| EnvFilter::new(log_level.as_str()));

    let fmt_layer = match settings.log_format.as_str() {
        "json" => fmt::layer().json().with_filter(env_filter).boxed(),
        _ => {
            // "generic" format
            fmt::layer()
                .with_ansi(settings.use_colors)
                .with_target(false)
                .with_filter(env_filter)
                .boxed()
        }
    };
    layers.push(fmt_layer);

    tracing_subscriber::registry().with(layers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;
    use std::sync::{Arc, Mutex};
    use tracing::field::{Field, Visit};
    use tracing::{Event, warn};
    use tracing_subscriber::filter::LevelFilter;
    use tracing_subscriber::layer::Context;

    /// Keeps the message of every event it receives.
    #[derive(Clone, Default)]
    struct MessageRecorder(Arc<Mutex<Vec<String>>>);

    impl<S: Subscriber> Layer<S> for MessageRecorder {
        fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
            let mut visitor = MessageVisitor(None);
            event.record(&mut visitor);
            self.0.lock().unwrap().extend(visitor.0);
        }
    }

    struct MessageVisitor(Option<String>);

    impl Visit for MessageVisitor {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0 = Some(format!("{value:?}"));
            }
        }
    }

    fn settings(log_level: &str) -> LoggingSettings {
        LoggingSettings {
            log_level: log_level.to_string(),
            ..LoggingSettings::default()
        }
    }

    #[test]
    fn test_extra_layer_receives_events_below_the_log_level() {
        // Given a log level that hides warnings from the log output
        let recorder = MessageRecorder::default();
        let subscriber =
            subscriber_with_rust_log(&settings("error"), vec![recorder.clone().boxed()], None);

        // When a warning is logged
        tracing::subscriber::with_default(subscriber, || warn!("Something looks off"));

        // Then the extra layer still receives it
        assert_eq!(*recorder.0.lock().unwrap(), vec!["Something looks off"]);
    }

    #[rstest]
    #[case::no_extra_layer(vec![])]
    #[case::extra_layer_filtered_to_errors(vec![
        MessageRecorder::default().with_filter(LevelFilter::ERROR).boxed()
    ])]
    fn test_max_level_stays_at_the_log_level(
        #[case] layers: Vec<Box<dyn Layer<Registry> + Send + Sync>>,
    ) {
        // Given the log level is info
        let subscriber = subscriber_with_rust_log(&settings("info"), layers, None);

        // Then nothing below info, such as a debug span, is switched on
        assert_eq!(subscriber.max_level_hint(), Some(LevelFilter::INFO));
    }
}
