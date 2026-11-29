use crate::{
    error::AuthError,
    models::{AuthIdentity, AuthSession, User},
};
use reqwest::{Client, Method, Response, StatusCode, header::HeaderValue};
use std::time::Duration;
use uuid::Uuid;

#[derive(Clone)]
pub(crate) struct SupabaseClient {
    client: Client,
    url: String,
    key: HeaderValue,
}

impl SupabaseClient {
    pub fn new(url: &str, publishable_key: &str) -> Result<Self, String> {
        let key = publishable_key.parse().map_err(|_| "公开密钥格式无效")?;
        let client = Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "无法初始化 HTTPS 客户端")?;
        Ok(Self {
            client,
            url: url.trim_end_matches('/').into(),
            key,
        })
    }

    fn auth_request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}/auth/v1{path}", self.url))
            .header("apikey", self.key.clone())
    }

    pub async fn login(&self, email: &str, password: &str) -> Result<AuthSession, AuthError> {
        let response = self
            .auth_request(Method::POST, "/token?grant_type=password")
            .json(&serde_json::json!({"email": email, "password": password}))
            .send()
            .await
            .map_err(|_| AuthError::Unavailable)?;
        Self::parse_session(response).await
    }

    pub async fn refresh(&self, refresh_token: &str) -> Result<AuthSession, AuthError> {
        let response = self
            .auth_request(Method::POST, "/token?grant_type=refresh_token")
            .json(&serde_json::json!({"refresh_token": refresh_token}))
            .send()
            .await
            .map_err(|_| AuthError::Unavailable)?;
        Self::parse_session(response).await
    }

    async fn parse_session(response: Response) -> Result<AuthSession, AuthError> {
        match response.status() {
            status if status.is_success() => {
                response.json().await.map_err(|_| AuthError::Unavailable)
            }
            StatusCode::BAD_REQUEST
            | StatusCode::UNAUTHORIZED
            | StatusCode::FORBIDDEN
            | StatusCode::UNPROCESSABLE_ENTITY => Err(AuthError::InvalidCredentials),
            StatusCode::TOO_MANY_REQUESTS => Err(AuthError::UpstreamRateLimited),
            _ => Err(AuthError::Unavailable),
        }
    }

    pub async fn verified_user(&self, token: &str) -> Result<AuthIdentity, AuthError> {
        // Supabase verifies JWT signature, expiry and user state; decoded claims are not trusted.
        let response = self
            .auth_request(Method::GET, "/user")
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| AuthError::Unavailable)?;
        match response.status() {
            status if status.is_success() => {
                response.json().await.map_err(|_| AuthError::Unavailable)
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(AuthError::Unauthorized),
            _ => Err(AuthError::Unavailable),
        }
    }

    pub async fn profiles(&self, user_id: Uuid, token: &str) -> Result<Vec<User>, AuthError> {
        let response = self
            .client
            .get(format!("{}/rest/v1/users", self.url))
            .header("apikey", self.key.clone())
            .bearer_auth(token)
            .query(&[
                ("id", format!("eq.{user_id}")),
                ("select", "id,email,display_name,created_at".into()),
            ])
            .send()
            .await
            .map_err(|_| AuthError::Unavailable)?;
        if !response.status().is_success() {
            return Err(AuthError::Unavailable);
        }
        response.json().await.map_err(|_| AuthError::Unavailable)
    }

    pub async fn logout(&self, token: &str) -> Result<(), AuthError> {
        let response = self
            .auth_request(Method::POST, "/logout?scope=local")
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| AuthError::Unavailable)?;
        match response.status() {
            status if status.is_success() => Ok(()),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Ok(()),
            _ => Err(AuthError::Unavailable),
        }
    }
}
