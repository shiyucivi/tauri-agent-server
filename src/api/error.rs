use crate::error::AuthError;
use axum::{
    Json,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};

pub(super) struct ApiError(pub AuthError);

impl From<AuthError> for ApiError {
    fn from(error: AuthError) -> Self {
        Self(error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self.0 {
            AuthError::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "登录已失效，请重新登录。",
            ),
            AuthError::Unavailable => (
                StatusCode::BAD_GATEWAY,
                "auth_unavailable",
                "认证服务暂时不可用，请稍后重试。",
            ),
            AuthError::InvalidInput => (
                StatusCode::BAD_REQUEST,
                "invalid_input",
                "请输入有效邮箱和密码。",
            ),
            AuthError::InvalidCredentials => (
                StatusCode::UNAUTHORIZED,
                "invalid_credentials",
                "邮箱或密码不正确，或账号尚未完成验证。",
            ),
            AuthError::ProfileMissing => (
                StatusCode::FORBIDDEN,
                "profile_missing",
                "用户资料尚未创建，请联系管理员。",
            ),
            AuthError::UpstreamRateLimited => (
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "请求过于频繁，请稍后重试。",
            ),
            AuthError::LocalRateLimited => (
                StatusCode::TOO_MANY_REQUESTS,
                "rate_limited",
                "请求过于频繁，请一分钟后重试。",
            ),
        };
        let mut response = (
            status,
            Json(serde_json::json!({"code": code, "message": message})),
        )
            .into_response();
        if status == StatusCode::TOO_MANY_REQUESTS {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        }
        response
    }
}
