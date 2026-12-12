use crate::config::AppSettings;
use crate::config::logging::subscriber;
use crate::environments::EnvironmentSource;
use crate::identities::IdentityStore;
use crate::routes::create_router_for_service;
use crate::services::EnvironmentService;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use tracing::{info, warn};
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{Layer, Registry};

const DEFAULT_HOST: IpAddr = IpAddr::V4(Ipv4Addr::UNSPECIFIED);

pub async fn run(
    settings: AppSettings,
    identity_store: Option<Arc<dyn IdentityStore>>,
) -> anyhow::Result<()> {
    Server {
        settings,
        identity_store,
        environment_source: None,
        log_layers: Vec::new(),
    }
    .run()
    .await
}

/// [`run`] with optional extras.
///
/// ```no_run
/// # use edge_proxy::{config::AppSettings, identities::IdentityStore};
/// # use std::sync::Arc;
/// use tracing_subscriber::{Layer, filter::LevelFilter, fmt};
///
/// # async fn example(settings: AppSettings, store: Arc<dyn IdentityStore>) -> anyhow::Result<()> {
/// let errors_to_stderr = fmt::layer()
///     .with_writer(std::io::stderr)
///     .with_filter(LevelFilter::ERROR);
/// edge_proxy::Server::new(settings)
///     .identity_store(store)
///     .log_layer(errors_to_stderr)
///     .run()
///     .await
/// # }
/// ```
pub struct Server {
    settings: AppSettings,
    identity_store: Option<Arc<dyn IdentityStore>>,
    environment_source: Option<Arc<dyn EnvironmentSource>>,
    log_layers: Vec<Box<dyn Layer<Registry> + Send + Sync>>,
}

impl Server {
    pub fn new(settings: AppSettings) -> Self {
        Self {
            settings,
            identity_store: None,
            environment_source: None,
            log_layers: Vec::new(),
        }
    }

    pub fn identity_store(mut self, store: Arc<dyn IdentityStore>) -> Self {
        self.identity_store = Some(store);
        self
    }

    /// Serves the environments `source` lists on top of the statically
    /// configured ones, in place of the built-in proxy config fetch.
    pub fn environment_source(mut self, source: Arc<dyn EnvironmentSource>) -> Self {
        self.environment_source = Some(source);
        self
    }

    /// `layer` sees every log event, whatever the log level settings say.
    /// Give it its own filter, or debug logging is turned on process-wide.
    pub fn log_layer(mut self, layer: impl Layer<Registry> + Send + Sync + 'static) -> Self {
        self.log_layers.push(layer.boxed());
        self
    }

    /// Installs the global logger, then serves.
    pub async fn run(self) -> anyhow::Result<()> {
        subscriber(&self.settings.logging, self.log_layers).init();
        serve(self.settings, self.identity_store, self.environment_source).await
    }
}

async fn serve(
    settings: AppSettings,
    identity_store: Option<Arc<dyn IdentityStore>>,
    environment_source: Option<Arc<dyn EnvironmentSource>>,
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
    if settings.environment_key_pairs.is_empty()
        && settings.proxy_key.is_none()
        && environment_source.is_none()
    {
        warn!(
            "No environments configured: environment_key_pairs and proxy_key \
             are both empty or missing, so every request will be rejected \
             with 401"
        );
    }

    let mut environment_service = EnvironmentService::new(settings.clone());
    if let Some(identity_store) = identity_store {
        environment_service = environment_service.with_identity_store(identity_store);
    }
    if let Some(environment_source) = environment_source {
        environment_service = environment_service.with_environment_source(environment_source);
    }
    let (app, state) = create_router_for_service(environment_service);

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
