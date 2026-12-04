use crate::{
    error::{AuthError, ModelConfigError},
    models::{AuthIdentity, AuthSession, StoredModelConfig, User},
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

    fn model_config_request(
        &self,
        method: Method,
        user_id: Uuid,
        token: &str,
    ) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}/rest/v1/model_api_configs", self.url))
            .header("apikey", self.key.clone())
            .bearer_auth(token)
            .query(&[
                ("user_id", format!("eq.{user_id}")),
                (
                    "select",
                    "id,user_id,name,model,base_url,api_key_encrypted,created_at,updated_at".into(),
                ),
            ])
    }

    async fn model_config_response(
        request: reqwest::RequestBuilder,
    ) -> Result<Response, ModelConfigError> {
        let response = request
            .send()
            .await
            .map_err(|_| ModelConfigError::Unavailable)?;
        match response.status() {
            status if status.is_success() => Ok(response),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(ModelConfigError::Unauthorized),
            StatusCode::TOO_MANY_REQUESTS => Err(ModelConfigError::RateLimited),
            _ => Err(ModelConfigError::Unavailable),
        }
    }

    async fn model_config_rows(
        response: Response,
        user_id: Uuid,
        id: Option<Uuid>,
    ) -> Result<Vec<StoredModelConfig>, ModelConfigError> {
        let rows: Vec<StoredModelConfig> = response
            .json()
            .await
            .map_err(|_| ModelConfigError::Unavailable)?;
        if rows
            .iter()
            .any(|row| row.user_id != user_id || id.is_some_and(|id| row.id != id))
        {
            return Err(ModelConfigError::Unavailable);
        }
        Ok(rows)
    }

    async fn one_model_config(
        request: reqwest::RequestBuilder,
        user_id: Uuid,
        id: Uuid,
    ) -> Result<StoredModelConfig, ModelConfigError> {
        let response = Self::model_config_response(request).await?;
        let mut rows = Self::model_config_rows(response, user_id, Some(id)).await?;
        match rows.len() {
            0 => Err(ModelConfigError::NotFound),
            1 => Ok(rows.remove(0)),
            _ => Err(ModelConfigError::Unavailable),
        }
    }

    pub async fn model_configs(
        &self,
        user_id: Uuid,
        token: &str,
    ) -> Result<Vec<StoredModelConfig>, ModelConfigError> {
        let mut rows = Vec::new();
        loop {
            let response = Self::model_config_response(
                self.model_config_request(Method::GET, user_id, token)
                    .header("Prefer", "count=exact")
                    .query(&[
                        ("order", "created_at.asc,id.asc".to_owned()),
                        ("limit", "100".into()),
                        ("offset", rows.len().to_string()),
                    ]),
            )
            .await?;
            let total: usize = response
                .headers()
                .get("content-range")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.rsplit_once('/'))
                .and_then(|(_, total)| total.parse().ok())
                .ok_or(ModelConfigError::Unavailable)?;
            let page = Self::model_config_rows(response, user_id, None).await?;
            if page.is_empty() && rows.len() < total {
                return Err(ModelConfigError::Unavailable);
            }
            rows.extend(page);
            if rows.len() >= total {
                return Ok(rows);
            }
        }
    }

    pub async fn model_config(
        &self,
        user_id: Uuid,
        id: Uuid,
        token: &str,
    ) -> Result<StoredModelConfig, ModelConfigError> {
        Self::one_model_config(
            self.model_config_request(Method::GET, user_id, token)
                .query(&[("id", format!("eq.{id}"))]),
            user_id,
            id,
        )
        .await
    }

    pub async fn create_model_config(
        &self,
        user_id: Uuid,
        id: Uuid,
        token: &str,
        body: &serde_json::Value,
    ) -> Result<StoredModelConfig, ModelConfigError> {
        Self::one_model_config(
            self.model_config_request(Method::POST, user_id, token)
                .header("Prefer", "return=representation")
                .json(body),
            user_id,
            id,
        )
        .await
    }

    pub async fn update_model_config(
        &self,
        user_id: Uuid,
        id: Uuid,
        token: &str,
        body: &serde_json::Value,
    ) -> Result<StoredModelConfig, ModelConfigError> {
        Self::one_model_config(
            self.model_config_request(Method::PATCH, user_id, token)
                .query(&[("id", format!("eq.{id}"))])
                .header("Prefer", "return=representation")
                .json(body),
            user_id,
            id,
        )
        .await
    }

    pub async fn delete_model_config(
        &self,
        user_id: Uuid,
        id: Uuid,
        token: &str,
    ) -> Result<(), ModelConfigError> {
        Self::one_model_config(
            self.model_config_request(Method::DELETE, user_id, token)
                .query(&[("id", format!("eq.{id}"))])
                .header("Prefer", "return=representation"),
            user_id,
            id,
        )
        .await?;
        Ok(())
    }
}
