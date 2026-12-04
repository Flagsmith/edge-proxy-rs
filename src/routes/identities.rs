use crate::error::Result;
use crate::models::{IdentityResponse, IdentityWithTraits};
use crate::routes::extractors::extract_environment_key;
use crate::services::EnvironmentService;
use axum::{
    Json,
    extract::{Query, State},
    http::HeaderMap,
};
use serde::Deserialize;
use std::sync::Arc;
use validator::Validate;

#[derive(Deserialize)]
pub struct IdentitiesQuery {
    pub identifier: String,
}

pub async fn get_identities(
    State(service): State<Arc<EnvironmentService>>,
    headers: HeaderMap,
    Query(query): Query<IdentitiesQuery>,
) -> Result<Json<IdentityResponse>> {
    let environment_key = extract_environment_key(&headers)?;

    let identity = IdentityWithTraits::new(query.identifier);
    identity.validate()?;
    let response = service
        .get_identity_response_data(&identity, &environment_key)
        .await?;

    Ok(Json(response))
}

pub async fn post_identities(
    State(service): State<Arc<EnvironmentService>>,
    headers: HeaderMap,
    Json(identity): Json<IdentityWithTraits>,
) -> Result<Json<IdentityResponse>> {
    let environment_key = extract_environment_key(&headers)?;
    identity.validate()?;
    let identity = identity.with_unique_traits();

    let response = service
        .get_identity_response_data(&identity, &environment_key)
        .await?;

    Ok(Json(response))
}
