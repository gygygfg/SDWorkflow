use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use serde::Deserialize;
use serde_json::Value;

use sdw_contract::dto::{ProviderStatus, ProviderStatusResponse};
use sdw_contract::envelope::Data;

use crate::http::extractors::ReqId;
use crate::state::AppState;

/// 模型角色（和 `models/<role>` 配置一一对应）。
const ROLES: [&str; 6] = ["text", "image", "video", "vision", "asr", "audio"];

pub async fn status(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<Data<ProviderStatusResponse>> {
    let mut providers = Vec::with_capacity(ROLES.len());
    for role in ROLES {
        let resolved = state
            .config
            .resolve("models", role, None)
            .ok()
            .flatten()
            .map(|resolved| resolved.value)
            .unwrap_or(Value::Null);
        let config: ProviderConfig = serde_json::from_value(resolved).unwrap_or_default();
        let key_env = config
            .api_key_env
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        let key = key_env
            .as_deref()
            .and_then(|name| std::env::var(name).ok())
            .filter(|value| !value.trim().is_empty());
        providers.push(ProviderStatus {
            role: role.to_string(),
            enabled: config.enabled,
            provider: config.provider,
            base_url: config.base_url.clone(),
            model: config.model,
            local: config.base_url.as_deref().map(is_loopback).unwrap_or(false),
            key_env,
            key_present: key.is_some(),
            key_hint: key.as_deref().map(mask_key),
            timeout_secs: config.timeout_secs,
            workflow_ready: Some(
                config
                    .workflow
                    .as_ref()
                    .map(|workflow| workflow.as_object().is_some_and(|map| !map.is_empty()))
                    .unwrap_or(false)
                    || config
                        .workflow_ref
                        .as_deref()
                        .is_some_and(|id| !id.trim().is_empty()),
            ),
        });
    }
    let local_count = providers.iter().filter(|item| item.local).count();
    let cloud_count = providers.len() - local_count;
    Json(Data::with_request_id(
        ProviderStatusResponse {
            providers,
            local_count,
            cloud_count,
        },
        req.0,
    ))
}

#[derive(Debug, Default, Deserialize)]
struct ProviderConfig {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    model: String,
    #[serde(default)]
    api_key_env: Option<String>,
    #[serde(default)]
    timeout_secs: Option<u64>,
    #[serde(default)]
    workflow: Option<Value>,
    #[serde(default)]
    workflow_ref: Option<String>,
}

/// 只回显前缀，绝不返回完整 key。
fn mask_key(key: &str) -> String {
    let prefix: String = key.trim().chars().take(4).collect();
    format!("{prefix}****")
}

fn is_loopback(base_url: &str) -> bool {
    let Some(rest) = base_url
        .strip_prefix("http://")
        .or_else(|| base_url.strip_prefix("https://"))
    else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next().map(|host| format!("[{host}]"))
    } else {
        authority.split(':').next().map(str::to_string)
    };
    matches!(
        host.as_deref(),
        Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_hint_only_shows_prefix() {
        assert_eq!(mask_key("sk-1234567890"), "sk-1****");
        assert_eq!(mask_key("ab"), "ab****");
        assert_eq!(mask_key("  sk-abc  "), "sk-a****");
        assert!(!mask_key("sk-1234567890").contains("234567890"));
    }

    #[test]
    fn loopback_detection_covers_common_forms() {
        assert!(is_loopback("http://127.0.0.1:8080/v1"));
        assert!(is_loopback("http://localhost:8188"));
        assert!(is_loopback("http://[::1]:8080"));
        assert!(!is_loopback("https://api.openai.com/v1"));
        assert!(!is_loopback("not a url"));
    }
}
