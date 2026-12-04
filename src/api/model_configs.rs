use super::{
    AppState,
    dto::{ModelConfigInput, ModelConfigPatch},
    error::ApiError,
    handlers::bearer,
};
use crate::{
    error::ModelConfigError,
    models::{ModelConfigDetail, ModelConfigSummary},
};
use axum::{
    Json,
    extract::{
        Path, State,
        rejection::{JsonRejection, PathRejection},
    },
    http::{HeaderMap, StatusCode},
};
use uuid::Uuid;

fn body<T>(input: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    input.map(|Json(input)| input).map_err(|error| {
        if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
            ApiError::BodyTooLarge
        } else {
            ModelConfigError::InvalidInput.into()
        }
    })
}

fn id(path: Result<Path<Uuid>, PathRejection>) -> Result<Uuid, ModelConfigError> {
    path.map(|Path(id)| id)
        .map_err(|_| ModelConfigError::InvalidInput)
}

pub(super) async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<Vec<ModelConfigSummary>>, ApiError> {
    let token = bearer(&headers)?;
    let user = state.auth.me(token).await?;
    Ok(Json(state.models.list(user.id, token).await?))
}

pub(super) async fn get(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<ModelConfigDetail>, ApiError> {
    let token = bearer(&headers)?;
    let user = state.auth.me(token).await?;
    Ok(Json(state.models.get(user.id, id(path)?, token).await?))
}

pub(super) async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    input: Result<Json<ModelConfigInput>, JsonRejection>,
) -> Result<(StatusCode, Json<ModelConfigSummary>), ApiError> {
    let token = bearer(&headers)?;
    let user = state.auth.me(token).await?;
    Ok((
        StatusCode::CREATED,
        Json(state.models.create(user.id, token, body(input)?).await?),
    ))
}

pub(super) async fn update(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<ModelConfigPatch>, JsonRejection>,
) -> Result<Json<ModelConfigSummary>, ApiError> {
    let token = bearer(&headers)?;
    let user = state.auth.me(token).await?;
    Ok(Json(
        state
            .models
            .update(user.id, id(path)?, token, body(input)?)
            .await?,
    ))
}

pub(super) async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<StatusCode, ApiError> {
    let token = bearer(&headers)?;
    let user = state.auth.me(token).await?;
    state.models.delete(user.id, id(path)?, token).await?;
    Ok(StatusCode::NO_CONTENT)
}
