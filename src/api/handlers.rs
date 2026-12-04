use super::{
    AppState,
    dto::{LoginRequest, RefreshRequest},
    error::ApiError,
};
use crate::{
    error::AuthError,
    models::{Session, User},
};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header},
};

pub(super) fn bearer(headers: &HeaderMap) -> Result<&str, AuthError> {
    let value = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .ok_or(AuthError::Unauthorized)?;
    let (scheme, token) = value.split_once(' ').ok_or(AuthError::Unauthorized)?;
    if !scheme.eq_ignore_ascii_case("Bearer")
        || token.is_empty()
        || token.len() > 8192
        || token.chars().any(char::is_whitespace)
    {
        return Err(AuthError::Unauthorized);
    }
    Ok(token)
}

pub(super) async fn login(
    State(state): State<AppState>,
    Json(input): Json<LoginRequest>,
) -> Result<Json<Session>, ApiError> {
    Ok(Json(state.auth.login(&input.email, &input.password).await?))
}

pub(super) async fn refresh(
    State(state): State<AppState>,
    Json(input): Json<RefreshRequest>,
) -> Result<Json<Session>, ApiError> {
    Ok(Json(state.auth.refresh(&input.refresh_token).await?))
}

pub(super) async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<User>, ApiError> {
    Ok(Json(state.auth.me(bearer(&headers)?).await?))
}

pub(super) async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    state.auth.logout(bearer(&headers)?).await?;
    Ok(StatusCode::NO_CONTENT)
}
