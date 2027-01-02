use crate::{error::Result, state::AppState};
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
    if let Some(key) = request
        .headers()
        .get("X-Environment-Key")
        .and_then(|value| value.to_str().ok())
    {
        state.environments.load_if_unknown(key).await?;
    }
    Ok(next.run(request).await)
}
