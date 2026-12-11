use edge_proxy::config::logging::setup_logging;
use edge_proxy::config::settings::LoggingSettings;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber, error};
use tracing_subscriber::Layer;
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

// setup_logging installs a process-wide logger, so this file holds one test.
#[test]
fn test_extra_layer_receives_errors_the_log_output_filters_out() {
    // Given RUST_LOG hiding every event from the log output, and an error
    // reporter that wants errors only
    // SAFETY: the only test in this binary, so no other thread reads the
    // environment
    unsafe { std::env::set_var("RUST_LOG", "off") };
    let recorder = MessageRecorder::default();
    setup_logging(
        &LoggingSettings::default(),
        recorder.clone().with_filter(LevelFilter::ERROR),
    );

    // When an error is logged
    error!("Something broke");

    // Then the error reporter still receives it
    assert_eq!(*recorder.0.lock().unwrap(), vec!["Something broke"]);
}
