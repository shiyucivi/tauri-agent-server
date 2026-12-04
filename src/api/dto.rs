pub(super) use crate::models::{ModelConfigInput, ModelConfigPatch};
use serde::Deserialize;

#[derive(Deserialize)]
pub(super) struct LoginRequest {
    pub email: String,
    pub password: String,
}

#[derive(Deserialize)]
pub(super) struct RefreshRequest {
    pub refresh_token: String,
}
