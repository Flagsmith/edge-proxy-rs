use edge_proxy::config::logging::setup_logging;
use edge_proxy::config::settings::get_settings;
use tracing_subscriber::layer::Identity;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let settings = get_settings()?;
    setup_logging(&settings.logging, None::<Identity>);
    edge_proxy::run(settings, None).await
}
