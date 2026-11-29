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
