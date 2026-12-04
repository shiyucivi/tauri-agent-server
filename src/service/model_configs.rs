use crate::{
    error::ModelConfigError,
    infrastructure::SupabaseClient,
    models::{ModelConfigDetail, ModelConfigInput, ModelConfigPatch, ModelConfigSummary},
};
use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, Generate, KeyInit, Payload},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Url;
use serde_json::{Map, Value, json};
use uuid::Uuid;

#[derive(Clone)]
pub(crate) struct ModelConfigService {
    supabase: SupabaseClient,
    cipher: Aes256Gcm,
}

impl ModelConfigService {
    pub fn new(supabase: SupabaseClient, key: &[u8; 32]) -> Self {
        Self {
            supabase,
            cipher: Aes256Gcm::new(key.into()),
        }
    }

    pub async fn list(
        &self,
        user_id: Uuid,
        token: &str,
    ) -> Result<Vec<ModelConfigSummary>, ModelConfigError> {
        Ok(self
            .supabase
            .model_configs(user_id, token)
            .await?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    pub async fn get(
        &self,
        user_id: Uuid,
        id: Uuid,
        token: &str,
    ) -> Result<ModelConfigDetail, ModelConfigError> {
        let row = self.supabase.model_config(user_id, id, token).await?;
        let api_key = self.decrypt(user_id, id, row.api_key_encrypted.as_deref())?;
        Ok(ModelConfigDetail {
            summary: row.into(),
            api_key,
        })
    }

    pub async fn create(
        &self,
        user_id: Uuid,
        token: &str,
        input: ModelConfigInput,
    ) -> Result<ModelConfigSummary, ModelConfigError> {
        let id = Uuid::new_v4();
        let name = text(&input.name, 100)?;
        let model = text(&input.model, 255)?;
        let base_url = base_url(&input.base_url)?;
        let key = api_key(&input.api_key)?;
        let body = json!({
            "id": id, "user_id": user_id, "name": name, "model": model,
            "base_url": base_url, "api_key_encrypted": self.encrypt(user_id, id, &key)?,
        });
        Ok(self
            .supabase
            .create_model_config(user_id, id, token, &body)
            .await?
            .into())
    }

    pub async fn update(
        &self,
        user_id: Uuid,
        id: Uuid,
        token: &str,
        input: ModelConfigPatch,
    ) -> Result<ModelConfigSummary, ModelConfigError> {
        let mut body = Map::new();
        if let Some(value) = input.name {
            body.insert("name".into(), text(&value, 100)?.into());
        }
        if let Some(value) = input.model {
            body.insert("model".into(), text(&value, 255)?.into());
        }
        if let Some(value) = input.base_url {
            body.insert("base_url".into(), base_url(&value)?.into());
        }
        if let Some(value) = input.api_key {
            body.insert(
                "api_key_encrypted".into(),
                json!(self.encrypt(user_id, id, &api_key(&value)?)?),
            );
        }
        if body.is_empty() {
            return Err(ModelConfigError::InvalidInput);
        }
        Ok(self
            .supabase
            .update_model_config(user_id, id, token, &Value::Object(body))
            .await?
            .into())
    }

    pub async fn delete(
        &self,
        user_id: Uuid,
        id: Uuid,
        token: &str,
    ) -> Result<(), ModelConfigError> {
        self.supabase.delete_model_config(user_id, id, token).await
    }

    fn encrypt(
        &self,
        user_id: Uuid,
        id: Uuid,
        key: &str,
    ) -> Result<Option<String>, ModelConfigError> {
        if key.is_empty() {
            return Ok(None);
        }
        let nonce = Nonce::try_generate().map_err(|_| ModelConfigError::Unavailable)?;
        let encrypted = self
            .cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: key.as_bytes(),
                    aad: &associated_data(user_id, id),
                },
            )
            .map_err(|_| ModelConfigError::Unavailable)?;
        let mut bytes = nonce.to_vec();
        bytes.extend_from_slice(&encrypted);
        Ok(Some(STANDARD.encode(bytes)))
    }

    fn decrypt(
        &self,
        user_id: Uuid,
        id: Uuid,
        encrypted: Option<&str>,
    ) -> Result<String, ModelConfigError> {
        let Some(encrypted) = encrypted else {
            return Ok(String::new());
        };
        let bytes = STANDARD
            .decode(encrypted)
            .map_err(|_| ModelConfigError::DecryptionFailed)?;
        if bytes.len() < 28 {
            return Err(ModelConfigError::DecryptionFailed);
        }
        let nonce =
            Nonce::try_from(&bytes[..12]).map_err(|_| ModelConfigError::DecryptionFailed)?;
        let plaintext = self
            .cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: &bytes[12..],
                    aad: &associated_data(user_id, id),
                },
            )
            .map_err(|_| ModelConfigError::DecryptionFailed)?;
        String::from_utf8(plaintext).map_err(|_| ModelConfigError::DecryptionFailed)
    }
}

fn associated_data(user_id: Uuid, id: Uuid) -> [u8; 32] {
    let mut data = [0; 32];
    data[..16].copy_from_slice(user_id.as_bytes());
    data[16..].copy_from_slice(id.as_bytes());
    data
}

fn text(value: &str, maximum: usize) -> Result<String, ModelConfigError> {
    let value = value.trim();
    if value.is_empty() || value.contains('\0') || value.chars().count() > maximum {
        return Err(ModelConfigError::InvalidInput);
    }
    Ok(value.into())
}

fn base_url(value: &str) -> Result<String, ModelConfigError> {
    let value = text(value, 2048)?;
    let url = Url::parse(&value).map_err(|_| ModelConfigError::InvalidInput)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(ModelConfigError::InvalidInput);
    }
    text(url.as_str().trim_end_matches('/'), 2048)
}

fn api_key(value: &str) -> Result<String, ModelConfigError> {
    let value = value.trim();
    if value.len() > 4096 || !value.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        return Err(ModelConfigError::InvalidInput);
    }
    Ok(value.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(key: u8) -> ModelConfigService {
        ModelConfigService::new(
            SupabaseClient::new("https://example.test", "sb_publishable_test").unwrap(),
            &[key; 32],
        )
    }

    #[test]
    fn encryption_round_trip_uses_random_nonces_and_binds_both_ids() {
        let service = service(7);
        let (user, id) = (Uuid::new_v4(), Uuid::new_v4());
        let first = service.encrypt(user, id, "test-key").unwrap();
        let second = service.encrypt(user, id, "test-key").unwrap();
        assert_ne!(first, second);
        assert_eq!(
            service.decrypt(user, id, first.as_deref()).unwrap(),
            "test-key"
        );
        assert!(
            service
                .decrypt(Uuid::new_v4(), id, first.as_deref())
                .is_err()
        );
        assert!(
            service
                .decrypt(user, Uuid::new_v4(), first.as_deref())
                .is_err()
        );
        assert!(
            super::tests::service(8)
                .decrypt(user, id, first.as_deref())
                .is_err()
        );
        let mut bytes = STANDARD.decode(first.as_ref().unwrap()).unwrap();
        bytes[12] ^= 1;
        assert!(
            service
                .decrypt(user, id, Some(&STANDARD.encode(bytes)))
                .is_err()
        );
        for invalid in ["!", "", "YWJj"] {
            assert!(service.decrypt(user, id, Some(invalid)).is_err());
        }
        assert!(service.encrypt(user, id, "").unwrap().is_none());
        assert_eq!(service.decrypt(user, id, None).unwrap(), "");
    }

    #[test]
    fn validation_matches_desktop_configuration_rules_and_limits() {
        assert_eq!(
            base_url(" http://localhost:11434/v1/// ").unwrap(),
            "http://localhost:11434/v1"
        );
        assert_eq!(text(" 测试 ", 100).unwrap(), "测试");
        assert_eq!(api_key(" key ").unwrap(), "key");
        assert!(api_key("").is_ok());
        for value in [
            "bad-url",
            "ftp://example.test",
            "https://user:pass@example.test",
            "https://example.test?key=secret",
            "https://example.test#fragment",
        ] {
            assert!(base_url(value).is_err());
        }
        assert!(text(" ", 100).is_err());
        assert!(text("model\0name", 100).is_err());
        assert!(text(&"字".repeat(101), 100).is_err());
        assert!(text(&"m".repeat(256), 255).is_err());
        assert!(base_url(&format!("https://example.test/{}", "a".repeat(2048))).is_err());
        for value in ["secret\nkey".into(), "密钥".into(), "k".repeat(4097)] {
            assert!(api_key(&value).is_err());
        }
        assert!(text(&"字".repeat(100), 100).is_ok());
        assert!(api_key(&"k".repeat(4096)).is_ok());
    }

    #[test]
    fn patch_distinguishes_missing_and_empty_strings_and_rejects_null() {
        let input: ModelConfigPatch = serde_json::from_value(json!({"name": "new"})).unwrap();
        assert!(input.api_key.is_none());
        let input: ModelConfigPatch = serde_json::from_value(json!({"apiKey": ""})).unwrap();
        assert_eq!(input.api_key.as_deref(), Some(""));
        for value in [
            json!({"apiKey": null}),
            json!({"name": null}),
            json!({"model": 123}),
            json!({"userId": "other"}),
        ] {
            assert!(serde_json::from_value::<ModelConfigPatch>(value).is_err());
        }
    }
}
