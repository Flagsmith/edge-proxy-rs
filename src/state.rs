use crate::services::EnvironmentService;
use crate::usage::UsageTracker;
use axum::extract::FromRef;
use std::sync::Arc;

#[derive(Clone, FromRef)]
pub struct AppState {
    pub environments: Arc<EnvironmentService>,
    pub usage: Option<Arc<dyn UsageTracker>>,
}
