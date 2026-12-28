use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use futures_util::future::join_all;
use serde::Deserialize;
use serde_json::Value;

use sdw_adapters::provider_catalog::{
    cache_entry_after_discovery, discover_models, find_provider, load_provider_model_cache,
    mask_key as mask_provider_key, normalize_provider_alias, preset_models_for,
    provider_model_cache_path, provider_models_cache_fresh, resolve_provider_key,
    save_provider_model_cache, ProviderDefinition, PROVIDERS,
};
use sdw_adapters::ConfigRouteResolver;
use sdw_contract::dto::{
    DiscoverProviderModelsRequest, DiscoveredModelResponse, ProviderCatalogItem,
    ProviderCatalogResponse, ProviderDefaultModelResponse, ProviderDiscoveryResponse,
    ProviderStatus, ProviderStatusResponse,
};
use sdw_contract::envelope::Data;
use sdw_domain::job::JobKind;

use crate::http::error::HttpError;
use crate::http::extractors::{ApiJson, ReqId};
use crate::state::AppState;

/// 模型角色（和 `models/<role>` 配置一一对应）。
const ROLES: [&str; 7] = [
    "text",
    "image",
    "image_edit",
    "video",
    "vision",
    "asr",
    "audio",
];

pub async fn status(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<Data<ProviderStatusResponse>> {
    let routes = ConfigRouteResolver::new(state.config.clone()).with_home(state.home.clone());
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
        let requirement = if role == "image_edit" {
            sdw_app::ports::ModelRouteRequirement::for_kind(JobKind::Image).with_image_input()
        } else {
            sdw_app::ports::ModelRouteRequirement::for_kind(kind_for_role(role))
        };
        let preview = routes.preview_requirement(&requirement).ok().flatten();
        let enabled = preview.is_some();
        let (provider, base_url, model, key_env, timeout_secs) = match preview {
            Some(route) => (
                route.provider,
                Some(route.base_url),
                route.model,
                route.api_key_env,
                Some(route.timeout_secs),
            ),
            None => (
                config.provider,
                config.base_url,
                config.model,
                config.api_key_env,
                config.timeout_secs,
            ),
        };
        let key_env = key_env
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
            enabled,
            provider,
            base_url: base_url.clone(),
            model,
            local: base_url.as_deref().map(is_loopback).unwrap_or(false),
            key_env,
            key_present: key.is_some(),
            key_hint: key.as_deref().map(mask_key),
            timeout_secs,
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

/// 四家内置供应商目录（阿里百炼 / 火山方舟 / MiniMax / DeepSeek）。
///
/// 打开页面时自动读取本地缓存；缓存过期或缺失且已配置 Key 时自动在线刷新，
/// 识别后的模型参数类型与调用方式会写入 `$SDW_HOME/state/provider-models.json`。
pub async fn catalog(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<Data<ProviderCatalogResponse>> {
    let _guard = state.provider_models_lock.lock().await;
    let cache_path = provider_model_cache_path(&state.home);
    let mut cache = load_provider_model_cache(&cache_path);
    let infos = provider_runtime_infos(&state);
    let now = sdw_domain::time::now_ms();
    let had_cache_before: HashSet<String> = cache.providers.keys().cloned().collect();

    let mut refresh_targets = Vec::new();
    for info in &infos {
        if !info.key_present {
            continue;
        }
        let fresh = cache
            .providers
            .get(info.provider.id)
            .is_some_and(|entry| provider_models_cache_fresh(entry, now));
        if !fresh {
            refresh_targets.push((info.provider.id.to_string(), info.extra_envs.clone()));
        }
    }

    let refresh_results = join_all(refresh_targets.into_iter().map(
        |(id, extra_envs)| async move {
            let result = discover_models(&id, &extra_envs).await;
            (id, result)
        },
    ))
    .await;
    let mut refresh_succeeded = HashSet::new();
    let mut refresh_errors = BTreeMap::new();
    let mut cache_dirty = false;
    for (id, result) in refresh_results {
        match result {
            Ok(discovery) => {
                let entry = cache_entry_after_discovery(cache.providers.get(&id), &discovery);
                if discovery.error.is_none() {
                    refresh_succeeded.insert(id.clone());
                }
                cache.providers.insert(id, entry);
                cache_dirty = true;
            }
            Err(message) => {
                refresh_errors.insert(id, message);
            }
        }
    }
    if cache_dirty {
        let _ = save_provider_model_cache(&cache_path, &cache);
    }

    let providers = infos
        .iter()
        .map(|info| {
            let provider = info.provider;
            let (models, models_error, models_fetched_at, models_from_cache) =
                match cache.providers.get(provider.id) {
                    Some(entry) => {
                        let mut error = entry.error.clone();
                        if !info.key_present {
                            error = Some(format!(
                                "未设置环境变量 {}，当前显示已缓存的模型列表",
                                info.key_env
                            ));
                        }
                        let models_from_cache = had_cache_before.contains(provider.id)
                            && !refresh_succeeded.contains(provider.id);
                        (
                            entry.models.clone(),
                            error,
                            Some(entry.fetched_at),
                            models_from_cache,
                        )
                    }
                    None => {
                        let models = preset_models_for(provider.id).unwrap_or_default();
                        let error = if info.key_present {
                            refresh_errors
                                .get(provider.id)
                                .cloned()
                                .unwrap_or_else(|| "模型列表暂未获取，仅显示内置已知模型".into())
                        } else {
                            format!(
                                "未设置环境变量 {}，无法在线获取；仅列出内置已知模型",
                                info.key_env
                            )
                        };
                        (models, Some(error), None, false)
                    }
                };
            ProviderCatalogItem {
                id: provider.id.to_string(),
                name: provider.name.to_string(),
                base_url: provider.base_url.to_string(),
                key_env: info.key_env.clone(),
                key_present: info.key_present,
                key_hint: info.key_hint.clone(),
                docs_url: provider.docs_url.to_string(),
                summary: provider.summary.to_string(),
                default_models: provider
                    .default_models
                    .iter()
                    .map(|model| ProviderDefaultModelResponse {
                        id: model.id.to_string(),
                        model_type: model.model_type.to_string(),
                        call_method: model.call_method.to_string(),
                        note: model.note.to_string(),
                    })
                    .collect(),
                models: models
                    .into_iter()
                    .map(|model| {
                        discovered_model_response(
                            model,
                            provider.id,
                            provider.base_url,
                            &state.model_availability,
                        )
                    })
                    .collect(),
                models_error,
                models_fetched_at,
                models_from_cache,
                configured_roles: info.configured_roles.clone(),
            }
        })
        .collect();
    Json(Data::with_request_id(
        ProviderCatalogResponse { providers },
        req.0,
    ))
}

/// 强制在线刷新某家供应商的模型列表，并自动识别参数类型与调用方式。
///
/// 只接受四家内置供应商；base_url 固定使用代码里的官方地址，密钥只从环境变量读取。
pub async fn discover(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<DiscoverProviderModelsRequest>,
) -> Result<Json<Data<ProviderDiscoveryResponse>>, HttpError> {
    let provider = find_provider(&body.provider).ok_or_else(|| {
        HttpError::validation(format!(
            "不支持的模型供应商: {}（仅支持 bailian / ark / minimax / deepseek）",
            body.provider
        ))
        .with_request_id(&req.0)
    })?;
    let _guard = state.provider_models_lock.lock().await;
    let extra_envs = configured_role_configs(&state)
        .into_iter()
        .filter(|(_, config)| config_matches_provider(config, provider.id))
        .filter_map(|(_, config)| {
            config
                .api_key_env
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty())
        })
        .collect::<Vec<_>>();
    let discovery = discover_models(provider.id, &extra_envs)
        .await
        .map_err(|message| HttpError::internal(message).with_request_id(&req.0))?;
    if discovery.key_present {
        let cache_path = provider_model_cache_path(&state.home);
        let mut cache = load_provider_model_cache(&cache_path);
        let entry = cache_entry_after_discovery(cache.providers.get(provider.id), &discovery);
        cache.providers.insert(provider.id.to_string(), entry);
        let _ = save_provider_model_cache(&cache_path, &cache);
    }
    Ok(Json(Data::with_request_id(
        discovery_response(discovery, &state.model_availability),
        req.0,
    )))
}

struct ProviderRuntimeInfo {
    provider: &'static ProviderDefinition,
    configured_roles: Vec<String>,
    extra_envs: Vec<String>,
    key_env: String,
    key_present: bool,
    key_hint: Option<String>,
}

fn provider_runtime_infos(state: &AppState) -> Vec<ProviderRuntimeInfo> {
    let configured = configured_role_configs(state);
    PROVIDERS
        .iter()
        .map(|provider| {
            let mut extra_envs = Vec::new();
            let mut configured_roles = Vec::new();
            for (role, config) in &configured {
                if config_matches_provider(config, provider.id) {
                    configured_roles.push(role.clone());
                    if let Some(name) = config
                        .api_key_env
                        .as_deref()
                        .map(str::trim)
                        .filter(|name| !name.is_empty())
                    {
                        extra_envs.push(name.to_string());
                    }
                }
            }
            let resolved = resolve_provider_key(provider, &extra_envs);
            let (key_env, key_present, key_hint) = match resolved {
                Some(key) => (key.env_name, true, Some(mask_provider_key(&key.value))),
                None => (
                    extra_envs
                        .first()
                        .cloned()
                        .unwrap_or_else(|| provider.key_env.to_string()),
                    false,
                    None,
                ),
            };
            ProviderRuntimeInfo {
                provider,
                configured_roles,
                extra_envs,
                key_env,
                key_present,
                key_hint,
            }
        })
        .collect()
}

fn discovered_model_response(
    model: sdw_adapters::provider_catalog::DiscoveredModel,
    provider_id: &str,
    base_url: &str,
    availability: &sdw_adapters::ModelAvailabilityStore,
) -> DiscoveredModelResponse {
    let status = availability.snapshot(provider_id, Some(base_url), &model.id);
    DiscoveredModelResponse {
        id: model.id,
        model_type: model.model_type,
        call_method: model.call_method,
        confidence: model.confidence,
        reason: model.reason,
        capabilities: model.capabilities,
        input_modalities: model
            .input_modalities
            .into_iter()
            .map(|modality| modality.as_str().to_string())
            .collect(),
        output_modalities: model
            .output_modalities
            .into_iter()
            .map(|modality| modality.as_str().to_string())
            .collect(),
        capability_edges: model.capability_edges,
        needs_review: model.needs_review,
        source: model.source,
        available: status.as_ref().map(|item| item.available),
        availability_checked_at: status.as_ref().map(|item| item.checked_at),
        availability_reason: status.and_then(|item| item.reason),
    }
}

fn discovery_response(
    discovery: sdw_adapters::provider_catalog::ProviderDiscovery,
    availability: &sdw_adapters::ModelAvailabilityStore,
) -> ProviderDiscoveryResponse {
    let provider_id = discovery.provider.clone();
    let base_url = discovery.base_url.clone();
    ProviderDiscoveryResponse {
        provider: discovery.provider,
        name: discovery.name,
        base_url: discovery.base_url,
        key_env: discovery.key_env,
        key_present: discovery.key_present,
        key_hint: discovery.key_hint,
        models: discovery
            .models
            .into_iter()
            .map(|model| discovered_model_response(model, &provider_id, &base_url, availability))
            .collect(),
        error: discovery.error,
        fetched_at: discovery.fetched_at,
    }
}

fn configured_role_configs(state: &AppState) -> Vec<(String, ProviderConfig)> {
    ROLES
        .iter()
        .map(|role| {
            let resolved = state
                .config
                .resolve("models", *role, None)
                .ok()
                .flatten()
                .map(|resolved| resolved.value)
                .unwrap_or(Value::Null);
            let config = serde_json::from_value(resolved).unwrap_or_default();
            ((*role).to_string(), config)
        })
        .collect()
}

fn config_matches_provider(config: &ProviderConfig, provider_id: &str) -> bool {
    if normalize_provider_alias(&config.provider) == Some(provider_id) {
        return true;
    }
    if !config
        .provider
        .trim()
        .eq_ignore_ascii_case("openai_compatible")
    {
        return false;
    }
    let Some(base_url) = config.base_url.as_deref() else {
        return false;
    };
    let normalized = base_url.trim().trim_end_matches('/').to_ascii_lowercase();
    PROVIDERS.iter().any(|provider| {
        provider.id == provider_id
            && (normalized == provider.base_url.trim_end_matches('/').to_ascii_lowercase()
                || normalized.starts_with(&format!(
                    "{}/",
                    provider.base_url.trim_end_matches('/').to_ascii_lowercase()
                )))
    })
}

#[derive(Debug, Default, Deserialize)]
struct ProviderConfig {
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
    mask_provider_key(key)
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

fn kind_for_role(role: &str) -> JobKind {
    match role {
        "text" => JobKind::Text,
        "image" | "image_edit" => JobKind::Image,
        "video" => JobKind::Video,
        "vision" => JobKind::Vision,
        "asr" => JobKind::Asr,
        "audio" => JobKind::Audio,
        _ => JobKind::Other,
    }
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

    #[test]
    fn provider_matching_accepts_aliases_and_official_base_urls() {
        let aliased = ProviderConfig {
            provider: "dashscope".into(),
            base_url: Some("https://dashscope.aliyuncs.com/compatible-mode/v1".into()),
            ..Default::default()
        };
        assert!(config_matches_provider(&aliased, "bailian"));
        assert!(!config_matches_provider(&aliased, "ark"));

        let compatible = ProviderConfig {
            provider: "openai_compatible".into(),
            base_url: Some("https://ark.cn-beijing.volces.com/api/v3".into()),
            ..Default::default()
        };
        assert!(config_matches_provider(&compatible, "ark"));
        assert!(!config_matches_provider(&compatible, "deepseek"));

        let local = ProviderConfig {
            provider: "openai_compatible".into(),
            base_url: Some("http://127.0.0.1:11434/v1".into()),
            ..Default::default()
        };
        assert!(!config_matches_provider(&local, "bailian"));
    }
}
