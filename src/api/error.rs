use crate::error::{AuthError, ModelConfigError};
use axum::{
    Json,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};

pub(super) enum ApiError {
    Auth(AuthError),
    ModelConfig(ModelConfigError),
    BodyTooLarge,
}

impl From<AuthError> for ApiError {
    fn from(error: AuthError) -> Self {
        Self::Auth(error)
    }
}

impl From<ModelConfigError> for ApiError {
    fn from(error: ModelConfigError) -> Self {
        Self::ModelConfig(error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            Self::Auth(error) => match error {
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
            },
            Self::ModelConfig(error) => match error {
                ModelConfigError::InvalidInput => (
                    StatusCode::BAD_REQUEST,
                    "invalid_model_config",
                    "模型配置格式或字段无效。",
                ),
                ModelConfigError::NotFound => (
                    StatusCode::NOT_FOUND,
                    "model_config_not_found",
                    "模型配置不存在。",
                ),
                ModelConfigError::Unavailable => (
                    StatusCode::BAD_GATEWAY,
                    "model_config_unavailable",
                    "模型配置服务暂时不可用，请稍后重试。",
                ),
                ModelConfigError::DecryptionFailed => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "model_config_unavailable",
                    "模型配置暂时无法读取，请联系管理员。",
                ),
                ModelConfigError::Unauthorized => (
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "登录已失效，请重新登录。",
                ),
                ModelConfigError::RateLimited => (
                    StatusCode::TOO_MANY_REQUESTS,
                    "rate_limited",
                    "请求过于频繁，请稍后重试。",
                ),
            },
            Self::BodyTooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "请求内容过大。",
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
