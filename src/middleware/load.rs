use crate::{error::Result, routes::extractors::extract_environment_key, state::AppState};
use axum::{
    extract::{Request, State},
    middleware::Next,
    response::Response,
};

pub async fn load_environment(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Result<Response> {
    if let Ok(key) = extract_environment_key(request.headers()) {
        state.environments.load_if_unknown(&key).await?;
    }
    Ok(next.run(request).await)
}
