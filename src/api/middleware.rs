use super::error::ApiError;
use crate::error::AuthError;
use axum::{
    extract::{ConnectInfo, Request, State},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Default)]
pub(crate) struct RateLimiter {
    attempts: Arc<Mutex<HashMap<IpAddr, (Instant, u32)>>>,
}

impl RateLimiter {
    fn check(&self, ip: IpAddr) -> Result<(), AuthError> {
        let mut attempts = self.attempts.lock().map_err(|_| AuthError::Unavailable)?;
        attempts.retain(|_, (started, _)| started.elapsed() < Duration::from_secs(60));
        if attempts.len() >= 4096 && !attempts.contains_key(&ip) {
            return Err(AuthError::LocalRateLimited);
        }
        let entry = attempts.entry(ip).or_insert((Instant::now(), 0));
        entry.1 += 1;
        if entry.1 > 10 {
            return Err(AuthError::LocalRateLimited);
        }
        Ok(())
    }
}

pub(super) async fn rate_limit(
    State(limiter): State<RateLimiter>,
    request: Request,
    next: Next,
) -> Response {
    // Use the socket peer, never untrusted X-Forwarded-For headers.
    let ip = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|peer| peer.0.ip())
        .unwrap_or(IpAddr::from([127, 0, 0, 1]));
    if let Err(error) = limiter.check(ip) {
        return ApiError::from(error).into_response();
    }
    next.run(request).await
}
