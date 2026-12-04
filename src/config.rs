use axum::http::HeaderValue;
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Url;
use std::{collections::HashMap, net::SocketAddr, path::Path};

pub struct Config {
    pub supabase_url: String,
    pub publishable_key: String,
    pub model_api_key_encryption_key: [u8; 32],
    pub bind: SocketAddr,
    pub allowed_origins: Vec<HeaderValue>,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut values = HashMap::new();
        for path in [
            directory.join("../tauri-agent-app/src-tauri/.env"),
            directory.join(".env"),
        ] {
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
        let model_api_key_encryption_key = parse_encryption_key(
            &value("MODEL_API_KEY_ENCRYPTION_KEY").ok_or("缺少 MODEL_API_KEY_ENCRYPTION_KEY")?,
        )?;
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
            model_api_key_encryption_key,
            bind,
            allowed_origins,
        })
    }
}

fn parse_encryption_key(value: &str) -> Result<[u8; 32], String> {
    STANDARD
        .decode(value)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| "MODEL_API_KEY_ENCRYPTION_KEY 必须是 Base64 编码的 32 字节密钥".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encryption_key_requires_exactly_32_base64_encoded_bytes() {
        assert_eq!(
            parse_encryption_key(&STANDARD.encode([7; 32])).unwrap(),
            [7; 32]
        );
        for value in [
            String::new(),
            "not base64!".into(),
            STANDARD.encode([7; 31]),
            STANDARD.encode([7; 33]),
        ] {
            assert!(parse_encryption_key(&value).is_err());
        }
    }
}
