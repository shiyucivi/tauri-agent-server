mod api;
mod config;
mod error;
mod infrastructure;
mod models;
mod service;

pub use config::Config;

use api::{AppState, RateLimiter};
use axum::Router;
use infrastructure::SupabaseClient;
use service::AuthService;

pub fn build_router(config: Config) -> Result<Router, String> {
    let supabase = SupabaseClient::new(&config.supabase_url, &config.publishable_key)?;
    let state = AppState {
        auth: AuthService::new(supabase),
        limiter: RateLimiter::default(),
    };
    Ok(api::router(state, config.allowed_origins))
}
