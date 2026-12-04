mod dto;
mod error;
mod handlers;
mod middleware;
mod model_configs;

use crate::service::{AuthService, ModelConfigService};
use axum::{
    Json, Router,
    extract::DefaultBodyLimit,
    http::{HeaderValue, Method, header},
    middleware::from_fn_with_state,
    routing::{get, post},
};
pub(crate) use middleware::RateLimiter;
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    set_header::SetResponseHeaderLayer,
};

#[derive(Clone)]
pub(crate) struct AppState {
    pub auth: AuthService,
    pub models: ModelConfigService,
    pub limiter: RateLimiter,
}

pub(crate) fn router(state: AppState, allowed_origins: Vec<HeaderValue>) -> Router {
    let credentials = Router::new()
        .route("/api/auth/login", post(handlers::login))
        .route("/api/auth/refresh", post(handlers::refresh))
        .route_layer(from_fn_with_state(
            state.limiter.clone(),
            middleware::rate_limit,
        ));
    Router::new()
        .route(
            "/health",
            get(|| async { Json(serde_json::json!({"status": "ok"})) }),
        )
        .merge(credentials)
        .route("/api/auth/me", get(handlers::me))
        .route("/api/auth/logout", post(handlers::logout))
        .route(
            "/api/model-configs",
            get(model_configs::list).post(model_configs::create),
        )
        .route(
            "/api/model-configs/{id}",
            get(model_configs::get)
                .patch(model_configs::update)
                .delete(model_configs::delete),
        )
        .with_state(state)
        .layer(DefaultBodyLimit::max(8192))
        .layer(SetResponseHeaderLayer::overriding(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(
            CorsLayer::new()
                .allow_origin(AllowOrigin::list(allowed_origins))
                .allow_methods([Method::GET, Method::POST, Method::PATCH, Method::DELETE])
                .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION]),
        )
}
