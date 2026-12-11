use crate::config::AppSettings;
use crate::identities::IdentityStore;
use crate::routes::create_router;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tracing::{info, warn};

const DEFAULT_HOST: IpAddr = IpAddr::V4(Ipv4Addr::UNSPECIFIED);

/// Logs nothing until the caller installs a logger, for example with
/// [`crate::config::logging::setup_logging`].
pub async fn run(
    settings: AppSettings,
    identity_store: Option<Arc<dyn IdentityStore>>,
) -> anyhow::Result<()> {
    if let Some(path) = &settings.missing_config_file_path {
        info!("Configuration file at {} not found", path);
    }

    info!("Starting Edge Proxy server...");
    info!("API URL: {}", settings.api_url);
    info!(
        "Polling frequency: {}s",
        settings.api_poll_frequency_seconds
    );

    // serde defaults these fields, so a typo'd field name parses as an
    // empty set and the proxy would report healthy while rejecting every
    // request — make that state loud.
    if settings.environment_key_pairs.is_empty() && settings.proxy_key.is_none() {
        warn!(
            "No environments configured: environment_key_pairs and proxy_key \
             are both empty or missing, so every request will be rejected \
             with 401"
        );
    }

    let (app, state) = create_router(settings.clone(), identity_store);

    // Refreshes must never overlap: a delayed older poll finishing after a
    // newer one could restore removed environments or rotated keys. The
    // poll loop is serial, so it just has to start after the initial
    // refresh completes.
    info!("Loading initial environment data...");
    state.environments.refresh_environment_caches().await;

    let polling_service = state.environments.clone();
    tokio::spawn(async move {
        polling_service.poll_environments().await;
    });

    let usage = state.usage.clone();
    tokio::spawn(async move {
        usage.flush_periodically().await;
    });

    let addr = SocketAddr::from((
        settings
            .server
            .host
            .parse::<IpAddr>()
            .unwrap_or(DEFAULT_HOST),
        settings.server.port,
    ));

    info!("Listening on {}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;

    Ok(())
}
