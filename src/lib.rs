use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    set_header::SetResponseHeaderLayer,
};
use uuid::Uuid;

pub struct Config {
    pub supabase_url: String,
    pub publishable_key: String,
    pub bind: SocketAddr,
    pub allowed_origins: Vec<HeaderValue>,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut values = HashMap::new();
        for path in [directory.join("../tauri-agent-app/src-tauri/.env"), directory.join(".env")] {
            if !path.exists() {
                continue;
            }
            let parsed = dotenvy::from_path_iter(path).map_err(|_| "无法读取 .env".to_owned())?;
            for item in parsed {
                let (key, value) = item.map_err(|_| ".env 格式错误".to_owned())?;
                values.insert(key, value);
            }
        }
        let value = |key: &str| std::env::var(key).ok().or_else(|| values.get(key).cloned());
        let supabase_url = value("SUPABASE_URL").ok_or("缺少 SUPABASE_URL")?;
        let url = Url::parse(&supabase_url).map_err(|_| "SUPABASE_URL 无效")?;
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if (url.scheme() != "https" && !(local && url.scheme() == "http"))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != "/"
        {
            return Err("SUPABASE_URL 必须是 HTTPS 项目根地址（本机开发可用 HTTP）".into());
        }
        let publishable_key = value("SUPABASE_PUBLISHABLE_KEY")
            .filter(|key| !key.is_empty())
            .ok_or("缺少 SUPABASE_PUBLISHABLE_KEY")?;
        if !publishable_key.starts_with("sb_publishable_") {
            return Err("请使用 sb_publishable_ 开头的公开密钥".into());
        }
        let bind = value("SERVER_BIND")
            .unwrap_or_else(|| "127.0.0.1:3000".into())
            .parse()
            .map_err(|_| "SERVER_BIND 必须是 IP:端口")?;
        let allowed_origins = value("ALLOWED_ORIGINS").unwrap_or_else(||
            "http://localhost:1420,http://127.0.0.1:1420,tauri://localhost,http://tauri.localhost,https://tauri.localhost".into())
            .split(',').map(|origin| {
                let origin = origin.trim();
                let parsed = Url::parse(origin).map_err(|_| "ALLOWED_ORIGINS 含无效来源")?;
                if !matches!(parsed.scheme(), "http" | "https" | "tauri") || parsed.host_str().is_none()
                    || !matches!(parsed.path(), "" | "/") || parsed.query().is_some() || parsed.fragment().is_some()
                    || !parsed.username().is_empty() || parsed.password().is_some()
                { return Err("ALLOWED_ORIGINS 只接受完整且明确的来源".to_owned()); }
                origin.parse().map_err(|_| "ALLOWED_ORIGINS 含无效来源".to_owned())
            }).collect::<Result<Vec<HeaderValue>, String>>()?;
        Ok(Self {
            supabase_url: supabase_url.trim_end_matches('/').into(),
            publishable_key,
            bind,
            allowed_origins,
        })
    }
}

#[derive(Clone)]
struct AppState {
    client: Client,
    url: String,
    key: HeaderValue,
    attempts: Arc<Mutex<HashMap<IpAddr, (Instant, u32)>>>,
}

pub fn build_router(config: Config) -> Result<Router, String> {
    let key = config
        .publishable_key
        .parse()
        .map_err(|_| "公开密钥格式无效")?;
    let state = AppState {
        client: Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "无法初始化 HTTPS 客户端")?,
        url: config.supabase_url.trim_end_matches('/').into(),
        key,
        attempts: Arc::new(Mutex::new(HashMap::new())),
    };
    let credentials = Router::new()
        .route("/api/auth/login", post(login))
        .route("/api/auth/refresh", post(refresh))
        .route_layer(middleware::from_fn_with_state(state.clone(), rate_limit));
    Ok(Router::new()
        .route(
            "/health",
            get(|| async { Json(serde_json::json!({"status": "ok"})) }),
        )
        .merge(credentials)
        .route("/api/auth/me", get(me))
        .route("/api/auth/logout", post(logout))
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
                .allow_origin(AllowOrigin::list(config.allowed_origins))
                .allow_methods([Method::GET, Method::POST])
                .allow_headers([header::CONTENT_TYPE, header::AUTHORIZATION]),
        ))
}

struct ApiError(StatusCode, &'static str, &'static str);

impl ApiError {
    fn unauthorized() -> Self {
        Self(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "登录已失效，请重新登录。",
        )
    }
    fn upstream() -> Self {
        Self(
            StatusCode::BAD_GATEWAY,
            "auth_unavailable",
            "认证服务暂时不可用，请稍后重试。",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = (
            self.0,
            Json(serde_json::json!({"code": self.1, "message": self.2})),
        )
            .into_response();
        if self.0 == StatusCode::TOO_MANY_REQUESTS {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        }
        response
    }
}

async fn rate_limit(State(state): State<AppState>, request: Request, next: Next) -> Response {
    // Use the socket peer, never untrusted X-Forwarded-For headers.
    let ip = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|peer| peer.0.ip())
        .unwrap_or(IpAddr::from([127, 0, 0, 1]));
    let allowed = {
        let Ok(mut attempts) = state.attempts.lock() else {
            return ApiError::upstream().into_response();
        };
        attempts.retain(|_, (started, _)| started.elapsed() < Duration::from_secs(60));
        if attempts.len() >= 4096 && !attempts.contains_key(&ip) {
            false
        } else {
            let entry = attempts.entry(ip).or_insert((Instant::now(), 0));
            entry.1 += 1;
            entry.1 <= 10
        }
    };
    if !allowed {
        return ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "请求过于频繁，请一分钟后重试。",
        )
        .into_response();
    }
    next.run(request).await
}

#[derive(Deserialize)]
struct LoginRequest {
    email: String,
    password: String,
}

#[derive(Deserialize)]
struct RefreshRequest {
    refresh_token: String,
}

#[derive(Deserialize)]
struct SupabaseUser {
    id: Uuid,
    email: Option<String>,
    role: Option<String>,
}

#[derive(Deserialize)]
struct SupabaseSession {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
    token_type: String,
    user: SupabaseUser,
}

#[derive(Serialize, Deserialize)]
struct User {
    id: Uuid,
    email: String,
    display_name: String,
    created_at: String,
}

#[derive(Serialize)]
struct Session {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
    token_type: &'static str,
    user: User,
}

impl AppState {
    fn auth_request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}/auth/v1{path}", self.url))
            .header("apikey", self.key.clone())
    }

    async fn profile(&self, user: SupabaseUser, token: &str) -> Result<User, ApiError> {
        if user.role.as_deref() != Some("authenticated") || user.email.is_none() {
            return Err(ApiError::unauthorized());
        }
        let response = self
            .client
            .get(format!("{}/rest/v1/users", self.url))
            .header("apikey", self.key.clone())
            .bearer_auth(token)
            .query(&[
                ("id", format!("eq.{}", user.id)),
                ("select", "id,email,display_name,created_at".into()),
            ])
            .send()
            .await
            .map_err(|_| ApiError::upstream())?;
        if !response.status().is_success() {
            return Err(ApiError::upstream());
        }
        let profiles: Vec<User> = response.json().await.map_err(|_| ApiError::upstream())?;
        profiles
            .into_iter()
            .find(|profile| profile.id == user.id)
            .ok_or(ApiError(
                StatusCode::FORBIDDEN,
                "profile_missing",
                "用户资料尚未创建，请联系管理员。",
            ))
    }

    async fn verified_user(&self, token: &str) -> Result<SupabaseUser, ApiError> {
        // Supabase verifies the JWT signature, expiry and user state; never trust decoded claims alone.
        let response = self
            .auth_request(reqwest::Method::GET, "/user")
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| ApiError::upstream())?;
        match response.status() {
            status if status.is_success() => {
                response.json().await.map_err(|_| ApiError::upstream())
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(ApiError::unauthorized()),
            _ => Err(ApiError::upstream()),
        }
    }

    async fn session(&self, response: reqwest::Response) -> Result<Json<Session>, ApiError> {
        match response.status() {
            status if status.is_success() => {}
            StatusCode::BAD_REQUEST
            | StatusCode::UNAUTHORIZED
            | StatusCode::FORBIDDEN
            | StatusCode::UNPROCESSABLE_ENTITY => {
                return Err(ApiError(
                    StatusCode::UNAUTHORIZED,
                    "invalid_credentials",
                    "邮箱或密码不正确，或账号尚未完成验证。",
                ));
            }
            StatusCode::TOO_MANY_REQUESTS => {
                return Err(ApiError(
                    StatusCode::TOO_MANY_REQUESTS,
                    "rate_limited",
                    "请求过于频繁，请稍后重试。",
                ));
            }
            _ => return Err(ApiError::upstream()),
        }
        let session: SupabaseSession = response.json().await.map_err(|_| ApiError::upstream())?;
        if session.token_type != "bearer"
            || session.access_token.is_empty()
            || session.refresh_token.is_empty()
            || session.expires_in == 0
            || session.expires_in > 604800
        {
            return Err(ApiError::upstream());
        }
        let user = self.profile(session.user, &session.access_token).await?;
        Ok(Json(Session {
            access_token: session.access_token,
            refresh_token: session.refresh_token,
            expires_in: session.expires_in,
            token_type: "bearer",
            user,
        }))
    }
}

fn bearer(headers: &HeaderMap) -> Result<&str, ApiError> {
    let value = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(ApiError::unauthorized)?;
    let (scheme, token) = value.split_once(' ').ok_or_else(ApiError::unauthorized)?;
    if !scheme.eq_ignore_ascii_case("Bearer")
        || token.is_empty()
        || token.len() > 8192
        || token.chars().any(char::is_whitespace)
    {
        return Err(ApiError::unauthorized());
    }
    Ok(token)
}

async fn login(
    State(state): State<AppState>,
    Json(input): Json<LoginRequest>,
) -> Result<Json<Session>, ApiError> {
    let email = input.email.trim();
    if email.len() > 254
        || !email.contains('@')
        || input.password.is_empty()
        || input.password.len() > 1024
    {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "invalid_input",
            "请输入有效邮箱和密码。",
        ));
    }
    let response = state
        .auth_request(reqwest::Method::POST, "/token?grant_type=password")
        .json(&serde_json::json!({"email": email, "password": input.password}))
        .send()
        .await
        .map_err(|_| ApiError::upstream())?;
    state.session(response).await
}

async fn refresh(
    State(state): State<AppState>,
    Json(input): Json<RefreshRequest>,
) -> Result<Json<Session>, ApiError> {
    if input.refresh_token.is_empty() || input.refresh_token.len() > 4096 {
        return Err(ApiError::unauthorized());
    }
    let response = state
        .auth_request(reqwest::Method::POST, "/token?grant_type=refresh_token")
        .json(&serde_json::json!({"refresh_token": input.refresh_token}))
        .send()
        .await
        .map_err(|_| ApiError::upstream())?;
    state.session(response).await
}

async fn me(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<User>, ApiError> {
    let token = bearer(&headers)?;
    let user = state.verified_user(token).await?;
    Ok(Json(state.profile(user, token).await?))
}

async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Result<StatusCode, ApiError> {
    let token = bearer(&headers)?;
    let response = state
        .auth_request(reqwest::Method::POST, "/logout?scope=local")
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| ApiError::upstream())?;
    match response.status() {
        status if status.is_success() => Ok(StatusCode::NO_CONTENT),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Ok(StatusCode::NO_CONTENT),
        _ => Err(ApiError::upstream()),
    }
}
