//! 生产环境模型可用性状态。
//!
//! 供应商的 `/models` 列表不等于账号已开通该模型。这里记录真实调用结果：
//! 成功标记可用；遇到明确的“模型未开通 / 不存在 / 无权限”错误时，短时间标记
//! 不可用，路由和 Agent 会自动绕开，稍后再次尝试，避免永久误判。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use sdw_app::ports::ModelAvailability;

use crate::provider_catalog::{
    find_provider, normalize_provider_alias, resolve_provider_key, PROVIDERS,
};

const CACHE_VERSION: u32 = 1;
const AVAILABLE_TTL_MS: i64 = 24 * 60 * 60 * 1000;
const UNAVAILABLE_TTL_MS: i64 = 30 * 60 * 1000;
const MAX_REASON_CHARS: usize = 240;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct StoredAvailability {
    provider: String,
    model: String,
    available: bool,
    checked_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AvailabilityFile {
    #[serde(default = "cache_version")]
    version: u32,
    #[serde(default)]
    models: BTreeMap<String, StoredAvailability>,
}

impl Default for AvailabilityFile {
    fn default() -> Self {
        Self {
            version: CACHE_VERSION,
            models: BTreeMap::new(),
        }
    }
}

fn cache_version() -> u32 {
    CACHE_VERSION
}

/// 当前模型可用性的只读快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelAvailabilitySnapshot {
    pub available: bool,
    pub checked_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug)]
struct Inner {
    path: PathBuf,
    cache: AvailabilityFile,
}

/// 可跨服务共享的模型判活存储；写入 `$SDW_HOME/state/model-availability.json`。
#[derive(Debug, Clone)]
pub struct ModelAvailabilityStore {
    inner: Arc<Mutex<Inner>>,
}

impl ModelAvailabilityStore {
    pub fn new(home: &Path) -> Self {
        Self::from_path(model_availability_path(home))
    }

    pub fn from_path(path: PathBuf) -> Self {
        let cache = load_availability_file(&path);
        Self {
            inner: Arc::new(Mutex::new(Inner { path, cache })),
        }
    }

    pub fn snapshot(
        &self,
        provider: &str,
        base_url: Option<&str>,
        model: &str,
    ) -> Option<ModelAvailabilitySnapshot> {
        self.snapshot_at(provider, base_url, model, sdw_domain::time::now_ms())
    }

    pub fn record_success(&self, provider: &str, base_url: Option<&str>, model: &str) {
        self.record_success_at(provider, base_url, model, sdw_domain::time::now_ms());
    }

    /// 仅对明确的模型级错误返回 `true`。限流、网络波动和凭据错误不会误伤模型。
    pub fn record_failure(
        &self,
        provider: &str,
        base_url: Option<&str>,
        model: &str,
        error: &str,
    ) -> bool {
        if !is_model_unavailable_error(error) {
            return false;
        }
        self.record_failure_at(provider, base_url, model, error, sdw_domain::time::now_ms());
        true
    }

    fn snapshot_at(
        &self,
        provider: &str,
        base_url: Option<&str>,
        model: &str,
        now_ms: i64,
    ) -> Option<ModelAvailabilitySnapshot> {
        let provider = canonical_provider_id(provider, base_url);
        let key = model_key(&provider, model);
        let inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        let entry = inner.cache.models.get(&key)?;
        if !entry_is_fresh(entry, now_ms) {
            return None;
        }
        Some(ModelAvailabilitySnapshot {
            available: entry.available,
            checked_at: entry.checked_at,
            reason: entry.reason.clone(),
        })
    }

    fn record_success_at(&self, provider: &str, base_url: Option<&str>, model: &str, now_ms: i64) {
        let provider = canonical_provider_id(provider, base_url);
        let model = model.trim();
        if model.is_empty() {
            return;
        }
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        inner.cache.models.insert(
            model_key(&provider, model),
            StoredAvailability {
                provider,
                model: model.to_string(),
                available: true,
                checked_at: now_ms,
                reason: None,
            },
        );
        persist_locked(&mut inner);
    }

    fn record_failure_at(
        &self,
        provider: &str,
        base_url: Option<&str>,
        model: &str,
        error: &str,
        now_ms: i64,
    ) {
        let provider = canonical_provider_id(provider, base_url);
        let model = model.trim();
        if model.is_empty() {
            return;
        }
        let reason = sanitize_reason(error);
        let mut inner = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        inner.cache.models.insert(
            model_key(&provider, model),
            StoredAvailability {
                provider,
                model: model.to_string(),
                available: false,
                checked_at: now_ms,
                reason: (!reason.is_empty()).then_some(reason),
            },
        );
        persist_locked(&mut inner);
    }
}

impl ModelAvailability for ModelAvailabilityStore {
    fn can_try(&self, provider: &str, base_url: &str, model: &str) -> bool {
        self.snapshot(provider, Some(base_url), model)
            .is_none_or(|status| status.available)
    }

    fn configured_available(
        &self,
        provider: &str,
        base_url: &str,
        model: &str,
        key_env: Option<&str>,
    ) -> bool {
        let credential = credential_provider(provider, base_url);
        if let Some(provider) = credential {
            let extras = key_env
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_string)
                .into_iter()
                .collect::<Vec<_>>();
            if resolve_provider_key(provider, &extras).is_none() {
                return false;
            }
        } else if let Some(name) = key_env.map(str::trim).filter(|name| !name.is_empty()) {
            if !std::env::var(name)
                .map(|value| !value.trim().is_empty())
                .unwrap_or(false)
            {
                return false;
            }
        }
        self.can_try(
            credential.map(|item| item.id).unwrap_or(provider),
            base_url,
            model,
        )
    }

    fn unavailable_reason(&self, provider: &str, base_url: &str, model: &str) -> Option<String> {
        self.snapshot(provider, Some(base_url), model)
            .filter(|status| !status.available)
            .and_then(|status| status.reason)
    }
}

fn credential_provider(
    provider: &str,
    base_url: &str,
) -> Option<&'static crate::provider_catalog::ProviderDefinition> {
    if let Some(provider) = find_provider(provider) {
        return Some(provider);
    }
    let normalized_base = base_url.trim().trim_end_matches('/').to_ascii_lowercase();
    PROVIDERS.iter().find(|item| {
        let official = item
            .base_url
            .trim()
            .trim_end_matches('/')
            .to_ascii_lowercase();
        normalized_base == official || normalized_base.starts_with(&format!("{official}/"))
    })
}

pub fn model_availability_path(home: &Path) -> PathBuf {
    home.join("state").join("model-availability.json")
}

pub fn is_model_unavailable_error(error: &str) -> bool {
    let lower = error.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    const PATTERNS: &[&str] = &[
        "modelnotopen",
        "model_not_open",
        "model not open",
        "model not enabled",
        "model_not_enabled",
        "model not found",
        "model_not_found",
        "model not exist",
        "model does not exist",
        "model_not_exist",
        "model doesn't exist",
        "invalidendpointormodel",
        "endpointormodel.notfound",
        "unknown model",
        "invalid model",
        "does not have access to model",
        "no access to model",
        "permission denied for model",
        "model access denied",
        "not authorized to access model",
        "模型未开通",
        "模型不存在",
        "模型未启用",
        "模型不可用",
        "不支持该模型",
        "无权访问该模型",
        "没有该模型权限",
    ];
    if PATTERNS.iter().any(|pattern| lower.contains(pattern)) {
        return true;
    }
    let mentions_model = lower.contains("model") || lower.contains("模型");
    mentions_model
        && (lower.contains("http 404")
            || lower.contains("status 404")
            || lower.contains("404 not found")
            || lower.contains("http 400")
            || lower.contains("status 400"))
}

fn canonical_provider_id(provider: &str, base_url: Option<&str>) -> String {
    if let Some(provider) = normalize_provider_alias(provider) {
        return provider.to_string();
    }
    let normalized_base = base_url
        .unwrap_or_default()
        .trim()
        .trim_end_matches('/')
        .to_ascii_lowercase();
    if !normalized_base.is_empty() {
        if let Some(provider) = PROVIDERS.iter().find(|item| {
            let official = item
                .base_url
                .trim()
                .trim_end_matches('/')
                .to_ascii_lowercase();
            normalized_base == official || normalized_base.starts_with(&format!("{official}/"))
        }) {
            return provider.id.to_string();
        }
    }
    provider.trim().to_ascii_lowercase()
}

fn model_key(provider: &str, model: &str) -> String {
    format!(
        "{}::{}",
        provider.trim().to_ascii_lowercase(),
        model.trim().to_ascii_lowercase()
    )
}

fn entry_is_fresh(entry: &StoredAvailability, now_ms: i64) -> bool {
    let ttl = if entry.available {
        AVAILABLE_TTL_MS
    } else {
        UNAVAILABLE_TTL_MS
    };
    now_ms.saturating_sub(entry.checked_at) < ttl
}

fn sanitize_reason(error: &str) -> String {
    error
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_REASON_CHARS)
        .collect()
}

fn load_availability_file(path: &Path) -> AvailabilityFile {
    let Ok(text) = std::fs::read_to_string(path) else {
        return AvailabilityFile::default();
    };
    let Ok(mut cache) = serde_json::from_str::<AvailabilityFile>(&text) else {
        return AvailabilityFile::default();
    };
    if cache.version != CACHE_VERSION {
        return AvailabilityFile::default();
    }
    cache
        .models
        .retain(|_, entry| !entry.provider.trim().is_empty() && !entry.model.trim().is_empty());
    cache
}

fn persist_locked(inner: &mut Inner) {
    let Some(parent) = inner.path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let Ok(bytes) = serde_json::to_vec_pretty(&inner.cache) else {
        return;
    };
    let temp = inner
        .path
        .with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
    if std::fs::write(&temp, bytes).is_err() {
        let _ = std::fs::remove_file(&temp);
        return;
    }
    if std::fs::rename(&temp, &inner.path).is_err() {
        let _ = std::fs::remove_file(&inner.path);
        let _ = std::fs::rename(&temp, &inner.path);
        let _ = std::fs::remove_file(&temp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (ModelAvailabilityStore, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("sdw-model-availability-{}", uuid::Uuid::new_v4()));
        let store = ModelAvailabilityStore::from_path(model_availability_path(&dir));
        (store, dir)
    }

    #[test]
    fn explicit_model_errors_block_temporarily_and_transient_errors_do_not() {
        let (store, dir) = store();
        assert!(store.record_failure(
            "ark",
            Some("https://ark.cn-beijing.volces.com/api/v3"),
            "doubao-seedream-5-0-flash-260915",
            r#"HTTP 404: {"Code":"ModelNotOpen","Message":"model is not open"}"#,
        ));
        assert!(!store.can_try(
            "ark",
            "https://ark.cn-beijing.volces.com/api/v3",
            "doubao-seedream-5-0-flash-260915",
        ));
        assert!(!store.record_failure(
            "minimax",
            Some("https://api.minimaxi.com/v1"),
            "MiniMax-H3",
            "HTTP 503 service unavailable",
        ));
        assert!(store.can_try("minimax", "https://api.minimaxi.com/v1", "MiniMax-H3",));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn availability_is_shared_across_instances_and_expires() {
        let (store, dir) = store();
        store.record_success_at(
            "doubao",
            Some("https://ark.cn-beijing.volces.com/api/v3"),
            "doubao-seedream-5-0-pro-260628",
            100,
        );
        store.record_failure_at(
            "ark",
            Some("https://ark.cn-beijing.volces.com/api/v3"),
            "doubao-seedream-5-0-flash-260915",
            "ModelNotOpen",
            100,
        );

        let reloaded = ModelAvailabilityStore::from_path(model_availability_path(&dir));
        assert_eq!(
            reloaded
                .snapshot_at(
                    "ark",
                    Some("https://ark.cn-beijing.volces.com/api/v3"),
                    "doubao-seedream-5-0-pro-260628",
                    101,
                )
                .map(|item| item.available),
            Some(true)
        );
        assert!(
            reloaded
                .snapshot_at(
                    "ark",
                    Some("https://ark.cn-beijing.volces.com/api/v3"),
                    "doubao-seedream-5-0-flash-260915",
                    100 + UNAVAILABLE_TTL_MS,
                )
                .is_none(),
            "不可用状态过期后必须重新探测"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn error_classifier_does_not_mask_bad_credentials_or_rate_limits() {
        assert!(!is_model_unavailable_error("HTTP 401 密钥无效"));
        assert!(!is_model_unavailable_error("HTTP 403 账号余额不足"));
        assert!(!is_model_unavailable_error("HTTP 429 rate limit"));
        assert!(is_model_unavailable_error(
            "The requested model does not exist or you do not have access to it"
        ));
        assert!(is_model_unavailable_error("模型未开通"));
    }
}
