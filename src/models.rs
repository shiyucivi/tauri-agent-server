use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Deserialize)]
pub(crate) struct AuthIdentity {
    pub id: Uuid,
    pub email: Option<String>,
    pub role: Option<String>,
}

/// An upstream session still requiring business validation.
#[derive(Deserialize)]
pub(crate) struct AuthSession {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
    pub token_type: String,
    pub user: AuthIdentity,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct User {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub created_at: String,
}

#[derive(Serialize)]
pub(crate) struct Session {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: u64,
    pub token_type: &'static str,
    pub user: User,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ModelConfigInput {
    pub name: String,
    pub model: String,
    pub base_url: String,
    #[serde(default)]
    pub api_key: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ModelConfigPatch {
    #[serde(default, deserialize_with = "present_string")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "present_string")]
    pub model: Option<String>,
    #[serde(default, deserialize_with = "present_string")]
    pub base_url: Option<String>,
    #[serde(default, deserialize_with = "present_string")]
    pub api_key: Option<String>,
}

fn present_string<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
pub(crate) struct StoredModelConfig {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub model: String,
    pub base_url: String,
    pub api_key_encrypted: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelConfigSummary {
    pub id: Uuid,
    pub name: String,
    pub model: String,
    pub base_url: String,
    pub has_api_key: bool,
    pub created_at: String,
    pub updated_at: String,
}

impl From<StoredModelConfig> for ModelConfigSummary {
    fn from(row: StoredModelConfig) -> Self {
        Self {
            id: row.id,
            name: row.name,
            model: row.model,
            base_url: row.base_url,
            has_api_key: row.api_key_encrypted.is_some(),
            created_at: row.created_at,
            updated_at: row.updated_at,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelConfigDetail {
    #[serde(flatten)]
    pub summary: ModelConfigSummary,
    pub api_key: String,
}
