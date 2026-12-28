//! 从统一配置解析模型路由。
//!
//! 路由按输入/输出模态匹配模型能力。配置了模型但未写 `enabled` 时自动启用，只有显式
//! `enabled: false` 才禁用；云端模型没有手动路由时，从已配置 Key 的供应商里自动选型。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;

use sdw_app::config::ConfigService;
use sdw_app::ports::{
    AgentRouteResolver, ModelAvailability, ModelModality, ModelRoute, ModelRouteRequirement,
    ModelRouteResolver,
};
use sdw_app::styles::StyleFamily;
use sdw_domain::ids::ProjectId;
use sdw_domain::job::JobKind;

use crate::model_availability::ModelAvailabilityStore;
use crate::provider_catalog::{
    canonical_route_provider, find_provider, load_provider_model_cache, normalize_provider_alias,
    preset_models_for, provider_key_env_name, provider_model_cache_path, DiscoveredModel,
    ProviderDefinition, PROVIDERS,
};

const DEFAULT_LOCAL_BASE_URL: &str = "http://127.0.0.1:8080/v1";
const DEFAULT_COMFY_BASE_URL: &str = "http://127.0.0.1:8188";
const CONFIG_ROLES: [&str; 7] = [
    "text",
    "image",
    "image_edit",
    "video",
    "vision",
    "asr",
    "audio",
];
const ARK_SEEDREAM_FLASH: &str = "doubao-seedream-5-0-flash-260915";
const ARK_SEEDREAM_PRO: &str = "doubao-seedream-5-0-pro-260628";
const ARK_SEEDREAM_55: &str = "doubao-seedream-5-5-261028";
const ARK_SEEDREAM_40: &str = "doubao-seedream-4-0-20260415";

pub struct ConfigRouteResolver {
    config: Arc<ConfigService>,
    home: Option<PathBuf>,
    availability: Option<ModelAvailabilityStore>,
}

impl ConfigRouteResolver {
    pub fn new(config: Arc<ConfigService>) -> Self {
        Self {
            config,
            home: None,
            availability: None,
        }
    }

    /// 启用读取 `$SDW_HOME/state/provider-models.json`，让自动选型能使用在线刷新过的模型。
    pub fn with_home(mut self, home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        self.availability = Some(ModelAvailabilityStore::new(&home));
        self.home = Some(home);
        self
    }

    /// 与网关共享同一份运行期判活结果。
    pub fn with_availability(mut self, availability: ModelAvailabilityStore) -> Self {
        self.availability = Some(availability);
        self
    }

    /// 供状态接口预览当前自动路由结果，不依赖具体工程。
    pub fn preview(&self, kind: JobKind) -> Result<Option<ModelRoute>, String> {
        self.resolve_requirement(None, &ModelRouteRequirement::for_kind(kind))
    }

    /// 按输入模态预览路由（例如图生图带底图输入时走 image_edit）。
    pub fn preview_requirement(
        &self,
        requirement: &ModelRouteRequirement,
    ) -> Result<Option<ModelRoute>, String> {
        self.resolve_requirement(None, requirement)
    }

    fn resolve_requirement(
        &self,
        project_id: Option<ProjectId>,
        requirement: &ModelRouteRequirement,
    ) -> Result<Option<ModelRoute>, String> {
        Ok(self
            .resolve_candidates_requirement(project_id, requirement)?
            .into_iter()
            .next())
    }

    fn resolve_role_config(
        &self,
        role: &str,
        project_id: Option<ProjectId>,
    ) -> Result<Option<sdw_app::config::ResolvedConfig>, String> {
        let resolved = self
            .config
            .resolve("models", role, project_id)
            .map_err(|error| error.to_string())?;
        // 兼容只有 models/image 的旧配置：没有单独配置 image_edit 时沿用 image。
        if resolved.is_none() && role == "image_edit" {
            return self
                .config
                .resolve("models", "image", project_id)
                .map_err(|error| error.to_string());
        }
        Ok(resolved)
    }

    fn resolve_candidates_requirement(
        &self,
        project_id: Option<ProjectId>,
        requirement: &ModelRouteRequirement,
    ) -> Result<Vec<ModelRoute>, String> {
        let Some(role) = role_for_requirement(requirement) else {
            return Ok(Vec::new());
        };
        let resolved = self.resolve_role_config(role, project_id)?;

        let mut configured = None;
        if let Some(resolved) = resolved {
            let default_only =
                resolved.sources.len() == 1 && resolved.sources.first() == Some(&"default");
            if default_only && is_placeholder_config_value(&resolved.value) {
                return Ok(self.auto_routes_for(project_id, requirement));
            }
            if resolved.value.get("enabled").and_then(Value::as_bool) == Some(false) {
                return Ok(Vec::new());
            }
            configured = parse_route(&resolved.value)?;
            if configured.is_none() {
                return Ok(Vec::new());
            }
        }

        let Some(mut route) = configured else {
            return Ok(self.auto_routes_for(project_id, requirement));
        };

        if let Some(provider) = provider_for_route(&route) {
            let key_env = provider_key_env_name(provider, &[])
                .unwrap_or_else(|| provider.key_env.to_string());
            let provider_mismatch = !normalize_provider_alias(&route.provider)
                .is_some_and(|configured| configured == provider.id);
            let should_normalize = provider_mismatch
                || !route_key_available(&route)
                || route.api_key_env.is_none()
                || is_placeholder_base(&route.base_url)
                || is_placeholder_model(&route.model)
                || route
                    .api_key_env
                    .as_deref()
                    .is_some_and(|name| name.starts_with("SDW_"));
            if should_normalize {
                route = normalize_provider_route(route, requirement, provider, &key_env);
            }
        }

        let supported = self.known_route_supported(&route, requirement);
        let auto = self.auto_routes_for(project_id, requirement);
        let configured = (supported && route_key_available(&route)).then_some(route.clone());
        let candidates = combine_route_candidates(configured, auto, self.availability.as_ref());
        if !candidates.is_empty() {
            return Ok(candidates);
        }
        if supported && self.route_can_attempt(&route) {
            return Ok(vec![route]);
        }
        Ok(Vec::new())
    }

    fn auto_routes_for(
        &self,
        project_id: Option<ProjectId>,
        requirement: &ModelRouteRequirement,
    ) -> Vec<ModelRoute> {
        if requirement.outputs.is_empty() {
            return Vec::new();
        }
        let configured = CONFIG_ROLES
            .iter()
            .filter_map(|role| {
                self.config
                    .resolve("models", *role, project_id)
                    .ok()
                    .flatten()
                    .map(|resolved| resolved.value)
            })
            .collect::<Vec<_>>();
        let routes = auto_routes_with(
            requirement,
            |provider| {
                let extra_envs = configured
                    .iter()
                    .filter(|value| config_matches_provider(value, provider.id))
                    .filter_map(|value| {
                        value
                            .get("api_key_env")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|name| !name.is_empty())
                            .map(str::to_string)
                    })
                    .collect::<Vec<_>>();
                provider_key_env_name(provider, &extra_envs)
            },
            |provider| self.models_for(provider),
        );
        filter_available_routes(routes, self.availability.as_ref())
    }

    fn models_for(&self, provider: &ProviderDefinition) -> Vec<DiscoveredModel> {
        let mut seen = HashSet::new();
        let mut models = Vec::new();
        if let Some(home) = &self.home {
            let cache = load_provider_model_cache(&provider_model_cache_path(home));
            if let Some(entry) = cache.providers.get(provider.id) {
                let remote_authoritative = entry.error.is_none()
                    && entry.models.iter().any(|model| model.source == "remote");
                if remote_authoritative {
                    return entry.models.clone();
                }
                for model in &entry.models {
                    if seen.insert(model.id.clone()) {
                        models.push(model.clone());
                    }
                }
            }
        }
        for model in preset_models_for(provider.id).unwrap_or_default() {
            if seen.insert(model.id.clone()) {
                models.push(model);
            }
        }
        models
    }

    fn known_route_supported(
        &self,
        route: &ModelRoute,
        requirement: &ModelRouteRequirement,
    ) -> bool {
        let Some(provider) = provider_for_route(route) else {
            return true;
        };
        if provider.id == "bailian" && requirement.kind == JobKind::Video {
            return false;
        }
        let Some(model) = self
            .models_for(provider)
            .into_iter()
            .find(|model| model.id.eq_ignore_ascii_case(route.model.trim()))
        else {
            return true;
        };
        supports_requirement(&model, requirement)
            && call_method_matches(&model, requirement)
            && provider_supports_call_method(provider, &model.call_method)
            && model_supports_media_mode(provider.id, &model, requirement)
    }

    fn route_can_attempt(&self, route: &ModelRoute) -> bool {
        self.availability.as_ref().is_none_or(|availability| {
            availability.can_try(&route.provider, &route.base_url, &route.model)
        })
    }
}

impl ModelRouteResolver for ConfigRouteResolver {
    fn resolve(&self, project_id: ProjectId, kind: JobKind) -> Result<Option<ModelRoute>, String> {
        self.resolve_for(project_id, &ModelRouteRequirement::for_kind(kind))
    }

    fn resolve_for(
        &self,
        project_id: ProjectId,
        requirement: &ModelRouteRequirement,
    ) -> Result<Option<ModelRoute>, String> {
        self.resolve_requirement(Some(project_id), requirement)
    }

    fn resolve_candidates_for(
        &self,
        project_id: ProjectId,
        requirement: &ModelRouteRequirement,
    ) -> Result<Vec<ModelRoute>, String> {
        self.resolve_candidates_requirement(Some(project_id), requirement)
    }
}

impl AgentRouteResolver for ConfigRouteResolver {
    fn resolve_text(&self, project_id: Option<ProjectId>) -> Result<Option<ModelRoute>, String> {
        self.resolve_requirement(project_id, &ModelRouteRequirement::for_kind(JobKind::Text))
    }

    fn resolve_text_candidates(
        &self,
        project_id: Option<ProjectId>,
    ) -> Result<Vec<ModelRoute>, String> {
        self.resolve_candidates_requirement(
            project_id,
            &ModelRouteRequirement::for_kind(JobKind::Text),
        )
    }
}

fn role_for_kind(kind: JobKind) -> Option<&'static str> {
    match kind {
        JobKind::Text => Some("text"),
        JobKind::Image => Some("image"),
        JobKind::Video => Some("video"),
        JobKind::Audio => Some("audio"),
        JobKind::Asr => Some("asr"),
        JobKind::Vision => Some("vision"),
        JobKind::Other => None,
    }
}

fn role_for_requirement(requirement: &ModelRouteRequirement) -> Option<&'static str> {
    if requirement.kind == JobKind::Image && requirement.inputs.contains(&ModelModality::Image) {
        return Some("image_edit");
    }
    role_for_kind(requirement.kind)
}

fn route_key_available(route: &ModelRoute) -> bool {
    // 本地 ComfyUI/H3 工作流不读云端 API key；即使旧配置继承了 api_key_env 也不能因此
    // 把本地路由丢掉或降级到云端。
    if matches!(
        route.provider.trim().to_ascii_lowercase().as_str(),
        "comfyui" | "comfy_local" | "h3_local"
    ) {
        return true;
    }
    match route.api_key_env.as_deref() {
        None => true,
        Some(name) => std::env::var(name)
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false),
    }
}

fn filter_available_routes(
    routes: Vec<ModelRoute>,
    availability: Option<&ModelAvailabilityStore>,
) -> Vec<ModelRoute> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(routes.len());
    for mut route in routes {
        if availability.is_some_and(|availability| {
            !availability.can_try(&route.provider, &route.base_url, &route.model)
        }) {
            continue;
        }
        let key = format!(
            "{}\0{}",
            route.provider.to_ascii_lowercase(),
            route.model.to_ascii_lowercase()
        );
        if !seen.insert(key) {
            continue;
        }
        let index = out.len();
        if let Some(options) = route.options.as_object_mut() {
            options.insert("fallback_index".into(), Value::from(index as u64));
        }
        out.push(route);
    }
    out
}

fn combine_route_candidates(
    configured: Option<ModelRoute>,
    automatic: Vec<ModelRoute>,
    availability: Option<&ModelAvailabilityStore>,
) -> Vec<ModelRoute> {
    filter_available_routes(
        configured.into_iter().chain(automatic).collect(),
        availability,
    )
}

fn is_placeholder_base(base_url: &str) -> bool {
    base_url
        .trim()
        .trim_end_matches('/')
        .eq_ignore_ascii_case(DEFAULT_LOCAL_BASE_URL)
}

fn is_placeholder_model(model: &str) -> bool {
    let model = model.trim().to_ascii_lowercase();
    model.starts_with("local-") || model == "whisper-1"
}

#[cfg(test)]
fn is_placeholder_local_text(route: &ModelRoute) -> bool {
    route.provider.eq_ignore_ascii_case("openai_compatible")
        && is_placeholder_base(&route.base_url)
        && route.model.trim().eq_ignore_ascii_case("local-text")
}

fn is_placeholder_config_value(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let provider = object
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("openai_compatible");
    let base_url = object
        .get("base_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(DEFAULT_LOCAL_BASE_URL);
    let model = object
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("local-text");

    let default_local_openai = provider.eq_ignore_ascii_case("openai_compatible")
        && is_placeholder_base(base_url)
        && is_placeholder_model(model);
    let workflow_ready = object
        .get("workflow")
        .and_then(Value::as_object)
        .is_some_and(|workflow| !workflow.is_empty())
        || object
            .get("workflow_ref")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty());
    let default_comfy_video = provider.eq_ignore_ascii_case("comfyui")
        && base_url.trim().trim_end_matches('/') == DEFAULT_COMFY_BASE_URL
        && model.eq_ignore_ascii_case("local-video")
        && !workflow_ready;
    default_local_openai || default_comfy_video
}

fn provider_for_route(route: &ModelRoute) -> Option<&'static ProviderDefinition> {
    if let Some(provider) = find_provider(&route.provider) {
        return Some(provider);
    }
    let base = route
        .base_url
        .trim()
        .trim_end_matches('/')
        .to_ascii_lowercase();
    PROVIDERS.iter().find(|provider| {
        let official = provider
            .base_url
            .trim()
            .trim_end_matches('/')
            .to_ascii_lowercase();
        base == official || base.starts_with(&format!("{official}/"))
    })
}

fn config_matches_provider(value: &Value, provider_id: &str) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    let configured = object
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("openai_compatible");
    if normalize_provider_alias(configured) == Some(provider_id) {
        return true;
    }
    if !configured.trim().eq_ignore_ascii_case("openai_compatible") {
        return false;
    }
    let Some(base_url) = object.get("base_url").and_then(Value::as_str) else {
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

fn normalize_provider_route(
    route: ModelRoute,
    requirement: &ModelRouteRequirement,
    provider: &ProviderDefinition,
    key_env: &str,
) -> ModelRoute {
    let use_official_base = is_placeholder_base(&route.base_url)
        || !find_provider(&route.provider).is_some_and(|configured| configured.id == provider.id);
    let base_url = if use_official_base {
        provider.base_url.to_string()
    } else {
        route.base_url.clone()
    };
    let model = if is_placeholder_model(&route.model) {
        default_model_for_requirement(provider, requirement)
            .map(|model| model.id)
            .unwrap_or_else(|| route.model.clone())
    } else {
        route.model.clone()
    };
    let timeout_secs = route.timeout_secs.clamp(1, 3600);
    let mut normalized = ModelRoute {
        provider: provider.id.to_string(),
        base_url,
        model: model.clone(),
        api_key_env: Some(key_env.to_string()),
        timeout_secs,
        options: route.options,
    };
    let call_method = preset_models_for(provider.id).and_then(|models| {
        models
            .into_iter()
            .find(|item| item.id.eq_ignore_ascii_case(&model))
            .map(|item| item.call_method)
    });
    fill_route_options(&mut normalized, call_method.as_deref(), false);
    normalized
}

fn default_model_for_requirement(
    provider: &ProviderDefinition,
    requirement: &ModelRouteRequirement,
) -> Option<DiscoveredModel> {
    let mut models = preset_models_for(provider.id)?;
    models.sort_by_key(|model| -model_route_score(provider, model, requirement));
    models.into_iter().find(|model| {
        !model.needs_review
            && supports_requirement(model, requirement)
            && call_method_matches(model, requirement)
    })
}

#[cfg(test)]
fn repair_provider_key_with(
    route: ModelRoute,
    mut key_env_for: impl FnMut(&ProviderDefinition) -> Option<String>,
) -> Option<ModelRoute> {
    let provider = provider_for_route(&route)?;
    let key_env = key_env_for(provider)?;
    Some(normalize_provider_route(
        route,
        &ModelRouteRequirement::for_kind(JobKind::Text),
        provider,
        &key_env,
    ))
}

#[cfg(test)]
fn auto_route_with<K, M>(
    requirement: &ModelRouteRequirement,
    key_env_for: K,
    models_for: M,
) -> Option<ModelRoute>
where
    K: FnMut(&ProviderDefinition) -> Option<String>,
    M: FnMut(&ProviderDefinition) -> Vec<DiscoveredModel>,
{
    auto_routes_with(requirement, key_env_for, models_for)
        .into_iter()
        .next()
}

fn auto_routes_with<K, M>(
    requirement: &ModelRouteRequirement,
    mut key_env_for: K,
    mut models_for: M,
) -> Vec<ModelRoute>
where
    K: FnMut(&ProviderDefinition) -> Option<String>,
    M: FnMut(&ProviderDefinition) -> Vec<DiscoveredModel>,
{
    let mut candidates: Vec<(Option<usize>, i32, usize, usize, ModelRoute)> = Vec::new();
    for (provider_index, provider) in PROVIDERS.iter().enumerate() {
        let Some(key_env) = key_env_for(provider) else {
            continue;
        };
        for (model_index, model) in models_for(provider).into_iter().enumerate() {
            if model.needs_review
                || model.confidence < 70
                || matches!(model.model_type.as_str(), "unknown" | "embedding")
                || !supports_requirement(&model, requirement)
                || !call_method_matches(&model, requirement)
                || !provider_supports_call_method(provider, &model.call_method)
                || !model_supports_media_mode(provider.id, &model, requirement)
            {
                continue;
            }
            let score = model_route_score(provider, &model, requirement);
            let preference =
                model_preference_rank(&requirement.model_order, provider.id, &model.id);
            let timeout_secs = timeout_for_kind(requirement.kind);
            let mut route = ModelRoute {
                provider: provider.id.to_string(),
                base_url: provider.base_url.to_string(),
                model: model.id.clone(),
                api_key_env: Some(key_env.clone()),
                timeout_secs,
                options: serde_json::json!({}),
            };
            fill_route_options(&mut route, Some(&model.call_method), true);
            if let Some(rank) = preference {
                if let Some(options) = route.options.as_object_mut() {
                    options.insert("style_model_order_rank".into(), Value::from(rank as u64));
                }
            }
            candidates.push((preference, score, provider_index, model_index, route));
        }
    }
    candidates.sort_by(|left, right| {
        left.0
            .unwrap_or(usize::MAX)
            .cmp(&right.0.unwrap_or(usize::MAX))
            .then_with(|| right.1.cmp(&left.1))
            .then_with(|| left.2.cmp(&right.2))
            .then_with(|| left.3.cmp(&right.3))
    });

    let mut seen = HashSet::new();
    let mut routes = Vec::with_capacity(candidates.len());
    for (_, _, _, _, mut route) in candidates {
        if !seen.insert(format!("{}\0{}", route.provider, route.model)) {
            continue;
        }
        let fallback_index = routes.len();
        if let Some(options) = route.options.as_object_mut() {
            options.insert("fallback_index".into(), Value::from(fallback_index as u64));
            if let Some(family) = requirement.style_family {
                options.insert("style_family".into(), Value::String(family.code().into()));
            }
        }
        routes.push(route);
    }
    routes
}

fn model_preference_rank(order: &[String], provider_id: &str, model_id: &str) -> Option<usize> {
    order.iter().position(|raw| {
        let raw = raw.trim();
        if let Some((provider, model)) = raw.split_once(':') {
            if let Some(provider) = normalize_provider_alias(provider) {
                return provider == provider_id && model.trim().eq_ignore_ascii_case(model_id);
            }
        }
        raw.eq_ignore_ascii_case(model_id)
    })
}

fn model_route_score(
    provider: &ProviderDefinition,
    model: &DiscoveredModel,
    requirement: &ModelRouteRequirement,
) -> i32 {
    let mut score = i32::from(model.confidence);
    if model.model_type == requirement.kind.as_str() {
        score += 1000;
    }
    if model.source == "preset" {
        score += 100;
    }
    if requirement.kind == JobKind::Image && provider.id == "ark" {
        let order = seedream_model_order(requirement.style_family);
        if let Some(rank) = order.iter().position(|id| *id == model.id) {
            score += 4000 - rank as i32 * 100;
        }
    }
    score
}

/// 图片生成首选与失败替换顺序。
///
/// 写实/科幻优先 Pro 画质档；国风、绘画、手工、复古印刷与实验类优先 5.5 的
/// 参考图/材质一致性；动漫首选 5.5，失败后先试可做组图的 4.0；图形极简类优先 Flash。
/// 每一档都保留完整的后备链，避免单一型号未开通或临时限流时整单失败。
fn seedream_model_order(family: Option<StyleFamily>) -> [&'static str; 4] {
    match family {
        Some(StyleFamily::Film | StyleFamily::SciFi) => [
            ARK_SEEDREAM_PRO,
            ARK_SEEDREAM_55,
            ARK_SEEDREAM_FLASH,
            ARK_SEEDREAM_40,
        ],
        Some(StyleFamily::Anime) => [
            ARK_SEEDREAM_55,
            ARK_SEEDREAM_PRO,
            ARK_SEEDREAM_40,
            ARK_SEEDREAM_FLASH,
        ],
        Some(
            StyleFamily::Chinese
            | StyleFamily::Painting
            | StyleFamily::Craft3d
            | StyleFamily::RetroPrint
            | StyleFamily::Experimental,
        ) => [
            ARK_SEEDREAM_55,
            ARK_SEEDREAM_PRO,
            ARK_SEEDREAM_FLASH,
            ARK_SEEDREAM_40,
        ],
        Some(StyleFamily::Graphic) | None => [
            ARK_SEEDREAM_FLASH,
            ARK_SEEDREAM_55,
            ARK_SEEDREAM_PRO,
            ARK_SEEDREAM_40,
        ],
    }
}

fn timeout_for_kind(kind: JobKind) -> u64 {
    match kind {
        JobKind::Video => 600,
        JobKind::Asr => 300,
        JobKind::Image | JobKind::Vision | JobKind::Audio => 120,
        _ => 60,
    }
}

fn supports_requirement(model: &DiscoveredModel, requirement: &ModelRouteRequirement) -> bool {
    if !model.input_modalities.is_empty() || !model.output_modalities.is_empty() {
        let inputs_ok = requirement
            .inputs
            .iter()
            .all(|input| model.input_modalities.contains(input));
        let outputs_ok = requirement
            .outputs
            .iter()
            .any(|output| model.output_modalities.contains(output));
        return inputs_ok && outputs_ok;
    }
    if requirement.kind == JobKind::Text {
        return model.model_type == "text"
            || (model.model_type == "vision"
                && model.capabilities.iter().any(|item| item == "text"));
    }
    model.model_type == requirement.kind.as_str()
}

fn call_method_matches(model: &DiscoveredModel, requirement: &ModelRouteRequirement) -> bool {
    match requirement.kind {
        JobKind::Text | JobKind::Vision => model.call_method == "chat_completions",
        JobKind::Image => {
            if requirement.inputs.contains(&ModelModality::Image) {
                // 通用 OpenAI 协议用 images/edits；火山方舟 Seedream 的图生图
                // 复用 images/generations，请求体里带参考图 `image`。
                model.call_method == "images_edits"
                    || (model.call_method == "images_generations"
                        && model.input_modalities.contains(&ModelModality::Image))
            } else {
                model.call_method == "images_generations"
            }
        }
        JobKind::Video => matches!(
            model.call_method.as_str(),
            "ark_video_tasks"
                | "minimax_video_v1"
                | "minimax_video_v2"
                | "video_async"
                | "video_sync"
        ),
        JobKind::Audio => model.call_method == "audio_speech",
        JobKind::Asr => model.call_method == "audio_transcriptions",
        JobKind::Other => false,
    }
}

fn provider_supports_call_method(provider: &ProviderDefinition, call_method: &str) -> bool {
    // 百炼图片已由 BailianGateway 走原生多模态接口；百炼视频仍没有原生适配器，
    // 不能误路由到通用网关拿 404。
    !(provider.id == "bailian" && matches!(call_method, "video_async" | "video_sync"))
}

/// 官方模型能力细分：MiniMax-Hailuo-2.3-Fast 只支持图生视频，
/// 纯文生视频自动路由时必须跳过它，否则会先拿到 400/2013 再降级。
fn model_supports_media_mode(
    provider_id: &str,
    model: &DiscoveredModel,
    requirement: &ModelRouteRequirement,
) -> bool {
    if provider_id == "minimax"
        && model.id.eq_ignore_ascii_case("MiniMax-Hailuo-2.3-Fast")
        && requirement.kind == JobKind::Video
        && !requirement.inputs.contains(&ModelModality::Image)
    {
        return false;
    }
    true
}

fn fill_route_options(route: &mut ModelRoute, call_method: Option<&str>, auto_selected: bool) {
    if !route.options.is_object() {
        route.options = serde_json::json!({});
    }
    if let Some(options) = route.options.as_object_mut() {
        options.insert("enabled".into(), Value::Bool(true));
        options.insert("provider".into(), Value::String(route.provider.clone()));
        options.insert("base_url".into(), Value::String(route.base_url.clone()));
        options.insert("model".into(), Value::String(route.model.clone()));
        options.insert(
            "api_key_env".into(),
            route
                .api_key_env
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
        );
        options.insert("timeout_secs".into(), Value::from(route.timeout_secs));
        if let Some(method) = call_method {
            options.insert("call_method".into(), Value::String(method.to_string()));
        }
        if auto_selected {
            options.insert("auto_selected".into(), Value::Bool(true));
        }
    }
}

pub fn parse_route(value: &Value) -> Result<Option<ModelRoute>, String> {
    let Some(object) = value.as_object() else {
        return Err("模型配置必须是对象".into());
    };
    match object.get("enabled") {
        Some(Value::Bool(false)) => return Ok(None),
        Some(Value::Bool(true)) | None | Some(Value::Null) => {}
        Some(_) => return Err("模型配置 enabled 必须是布尔值".into()),
    }

    let provider = object
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("openai_compatible");
    let provider = canonical_route_provider(provider)?;

    let base_url = required_string(object.get("base_url"), "base_url")?;
    let model = required_string(object.get("model"), "model")?;
    let api_key_env = object
        .get("api_key_env")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let timeout_secs = object
        .get("timeout_secs")
        .and_then(Value::as_u64)
        .unwrap_or(60)
        // 云端视频（MiniMax H3 2K）可能跑几分钟，允许配到 1 小时。
        .clamp(1, 3600);

    Ok(Some(ModelRoute {
        provider,
        base_url,
        model,
        api_key_env,
        timeout_secs,
        options: value.clone(),
    }))
}

fn required_string(value: Option<&Value>, field: &str) -> Result<String, String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("模型配置缺少 {field}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn disabled_returns_none() {
        assert!(parse_route(&json!({"enabled": false})).unwrap().is_none());
        assert!(parse_route(&json!({})).is_err());
    }

    #[test]
    fn route_without_enabled_is_automatically_enabled() {
        let route = parse_route(&json!({
            "provider": "bailian",
            "base_url": "https://dashscope.aliyuncs.com/compatible-mode/v1",
            "model": "qwen-flash"
        }))
        .unwrap()
        .expect("缺少 enabled 应自动启用");
        assert_eq!(route.provider, "bailian");
        assert_eq!(route.model, "qwen-flash");
    }

    #[test]
    fn image_edit_uses_dedicated_role_and_local_comfy_needs_no_api_key() {
        let edit = ModelRouteRequirement::for_kind(JobKind::Image).with_image_input();
        assert_eq!(role_for_requirement(&edit), Some("image_edit"));
        assert_eq!(
            role_for_requirement(&ModelRouteRequirement::for_kind(JobKind::Image)),
            Some("image")
        );

        let mut local = parse_route(&json!({
            "enabled": true,
            "provider": "comfyui",
            "base_url": "http://127.0.0.1:8188",
            "model": "sd15-emaonly",
            "workflow_ref": "sd15_i2i",
            "api_key_env": "SDW_IMAGE_KEY"
        }))
        .unwrap()
        .unwrap();
        let missing = format!("SDW_MISSING_LOCAL_KEY_{}", std::process::id());
        local.api_key_env = Some(missing);
        assert!(route_key_available(&local));

        let missing_cloud = format!("SDW_MISSING_CLOUD_KEY_{}", std::process::id());
        let cloud = parse_route(&json!({
            "enabled": true,
            "provider": "ark",
            "base_url": "https://ark.cn-beijing.volces.com/api/v3",
            "model": "doubao-seedream-5-0-pro-260628",
            "api_key_env": missing_cloud
        }))
        .unwrap()
        .unwrap();
        assert!(!route_key_available(&cloud));
    }

    #[test]
    fn valid_route_parses_defaults_and_clamps_timeout() {
        let route = parse_route(&json!({
            "enabled": true,
            "base_url": "http://127.0.0.1:8080/v1",
            "model": "local",
            "timeout_secs": 9999
        }))
        .unwrap()
        .unwrap();
        assert_eq!(route.provider, "openai_compatible");
        assert_eq!(route.model, "local");
        // 云端视频可能跑几分钟；上限放到 1 小时。
        assert_eq!(route.timeout_secs, 3600);
        assert!(route.api_key_env.is_none());
        assert_eq!(route.options["model"], "local");
    }

    #[test]
    fn minimax_provider_is_accepted() {
        let route = parse_route(&json!({
            "enabled": true,
            "provider": "minimax",
            "base_url": "https://api.example.com",
            "model": "MiniMax-H3",
            "api_key_env": "MINIMAX_API_KEY",
            "timeout_secs": 900
        }))
        .unwrap()
        .unwrap();
        assert_eq!(route.provider, "minimax");
        assert_eq!(route.timeout_secs, 900);
        assert_eq!(route.api_key_env.as_deref(), Some("MINIMAX_API_KEY"));
    }

    #[test]
    fn cloud_provider_aliases_are_canonicalized() {
        for (configured, expected) in [
            ("dashscope", "bailian"),
            ("阿里百炼", "bailian"),
            ("volcengine", "ark"),
            ("doubao", "ark"),
            ("MiniMax", "minimax"),
            ("DeepSeek", "deepseek"),
        ] {
            let route = parse_route(&json!({
                "enabled": true,
                "provider": configured,
                "base_url": "https://api.example.com/v1",
                "model": "m"
            }))
            .unwrap()
            .unwrap();
            assert_eq!(route.provider, expected, "configured={configured}");
        }
    }

    #[test]
    fn missing_required_fields_and_bad_provider_are_errors() {
        assert!(parse_route(&json!({"enabled": true, "model": "x"})).is_err());
        assert!(parse_route(&json!({"enabled": true, "base_url": "x"})).is_err());
        assert!(parse_route(&json!({
            "enabled": true,
            "provider": "other",
            "base_url": "http://127.0.0.1:1",
            "model": "x"
        }))
        .is_err());
    }

    #[test]
    fn placeholder_default_config_is_detected() {
        assert!(is_placeholder_config_value(&json!({
            "enabled": false,
            "provider": "openai_compatible",
            "base_url": "http://127.0.0.1:8080/v1",
            "model": "local-text",
            "api_key_env": "SDW_TEXT_KEY"
        })));
        assert!(is_placeholder_config_value(&json!({})));
        assert!(!is_placeholder_config_value(&json!({
            "enabled": false,
            "provider": "bailian",
            "base_url": "https://dashscope.aliyuncs.com/compatible-mode/v1",
            "model": "qwen-flash"
        })));
    }

    #[test]
    fn placeholder_local_route_is_detected() {
        let route = parse_route(&json!({
            "enabled": true,
            "provider": "openai_compatible",
            "base_url": "http://127.0.0.1:8080/v1/",
            "model": "local-text",
            "api_key_env": "SDW_TEXT_KEY"
        }))
        .unwrap()
        .unwrap();
        assert!(is_placeholder_local_text(&route));
        let custom = parse_route(&json!({
            "enabled": true,
            "provider": "openai_compatible",
            "base_url": "http://127.0.0.1:9000/v1",
            "model": "my-local"
        }))
        .unwrap()
        .unwrap();
        assert!(!is_placeholder_local_text(&custom));
    }

    #[test]
    fn auto_text_route_picks_first_provider_with_available_key() {
        let route = auto_route_with(
            &ModelRouteRequirement::for_kind(JobKind::Text),
            |provider| match provider.id {
                "ark" => Some("ARK_API_KEY".into()),
                _ => None,
            },
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        )
        .expect("fallback route");
        assert_eq!(route.provider, "ark");
        assert_eq!(route.model, "doubao-seed-2-0-lite-260428");
        assert_eq!(route.api_key_env.as_deref(), Some("ARK_API_KEY"));
        assert_eq!(route.base_url, "https://ark.cn-beijing.volces.com/api/v3");
        assert!(auto_route_with(
            &ModelRouteRequirement::for_kind(JobKind::Text),
            |_| None,
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        )
        .is_none());
    }

    #[test]
    fn auto_route_matches_input_output_modalities_not_only_roles() {
        let image = ModelRouteRequirement::for_kind(JobKind::Image);
        let route = auto_route_with(
            &image,
            |provider| (provider.id == "ark").then(|| "ARK_API_KEY".into()),
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        )
        .expect("图片自动路由");
        assert_eq!(route.provider, "ark");
        assert_eq!(route.model, "doubao-seedream-5-0-flash-260915");
        assert_eq!(route.options["call_method"], "images_generations");

        let route = auto_route_with(
            &image,
            |provider| (provider.id == "bailian").then(|| "DASHSCOPE_API_KEY".into()),
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        )
        .expect("百炼文生图自动路由");
        assert_eq!(route.provider, "bailian");
        assert_eq!(route.model, "qwen-image-2.0");
        assert_eq!(route.options["call_method"], "images_generations");

        let route = auto_route_with(
            &image,
            |provider| (provider.id == "minimax").then(|| "MINIMAX_API_KEY".into()),
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        )
        .expect("MiniMax 文生图自动路由");
        assert_eq!(route.provider, "minimax");
        assert_eq!(route.model, "MiniMax-H3-Image");
        assert_eq!(route.options["call_method"], "images_generations");

        let edit = image.clone().with_image_input();
        let route = auto_route_with(
            &edit,
            |provider| (provider.id == "minimax").then(|| "MINIMAX_API_KEY".into()),
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        )
        .expect("MiniMax 图生图自动路由");
        assert_eq!(route.provider, "minimax");
        assert_eq!(route.model, "MiniMax-H3-Image");
        assert_eq!(route.options["call_method"], "images_generations");

        let route = auto_route_with(
            &edit,
            |provider| (provider.id == "bailian").then(|| "DASHSCOPE_API_KEY".into()),
            |provider| {
                if provider.id == "bailian" {
                    vec![
                        discovered("bailian", "wan2.2-t2i-flash"),
                        discovered("bailian", "qwen-image-edit"),
                    ]
                } else {
                    Vec::new()
                }
            },
        )
        .expect("百炼图片编辑自动路由");
        assert_eq!(route.provider, "bailian");
        assert_eq!(route.model, "qwen-image-edit");
        assert_eq!(route.options["call_method"], "images_edits");

        let route = auto_route_with(
            &edit,
            |provider| (provider.id == "bailian").then(|| "DASHSCOPE_API_KEY".into()),
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        )
        .expect("百炼 qwen-image 图生图自动路由");
        assert_eq!(route.provider, "bailian");
        assert_eq!(route.model, "qwen-image-2.0");
        assert_eq!(route.options["call_method"], "images_generations");

        let route = auto_route_with(
            &edit,
            |provider| (provider.id == "ark").then(|| "ARK_API_KEY".into()),
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        )
        .expect("方舟 Seedream 图生图自动路由");
        assert_eq!(route.provider, "ark");
        assert_eq!(route.model, ARK_SEEDREAM_FLASH);
        assert_eq!(route.options["call_method"], "images_generations");

        let video = ModelRouteRequirement::for_kind(JobKind::Video).with_image_input();
        let bailian_video = auto_route_with(
            &video,
            |provider| (provider.id == "bailian").then(|| "DASHSCOPE_API_KEY".into()),
            |_provider| vec![discovered("bailian", "wan2.6-i2v")],
        );
        assert!(
            bailian_video.is_none(),
            "百炼视频尚无原生适配器，不能误路由到 OpenAI 兼容网关"
        );
        let route = auto_route_with(
            &video,
            |provider| (provider.id == "minimax").then(|| "MINIMAX_API_KEY".into()),
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        )
        .expect("图生视频自动路由");
        assert_eq!(route.provider, "minimax");
        assert_eq!(route.model, "MiniMax-Hailuo-2.3-Fast");
        assert_eq!(route.options["call_method"], "minimax_video_v1");

        let t2v = ModelRouteRequirement::for_kind(JobKind::Video);
        let route = auto_route_with(
            &t2v,
            |provider| (provider.id == "minimax").then(|| "MINIMAX_API_KEY".into()),
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        )
        .expect("MiniMax 文生视频自动路由");
        assert_eq!(route.model, "MiniMax-H3");
        assert_eq!(route.options["call_method"], "minimax_video_v2");

        let asr = ModelRouteRequirement::for_kind(JobKind::Asr);
        let route = auto_route_with(
            &asr,
            |provider| (provider.id == "bailian").then(|| "DASHSCOPE_API_KEY".into()),
            |provider| {
                if provider.id == "bailian" {
                    vec![discovered("bailian", "paraformer-v2")]
                } else {
                    Default::default()
                }
            },
        )
        .expect("语音转写自动路由");
        assert_eq!(route.model, "paraformer-v2");
        assert_eq!(route.options["call_method"], "audio_transcriptions");

        let vision = ModelRouteRequirement::for_kind(JobKind::Vision);
        let route = auto_route_with(
            &vision,
            |provider| (provider.id == "bailian").then(|| "DASHSCOPE_API_KEY".into()),
            |provider| {
                if provider.id == "bailian" {
                    vec![discovered("bailian", "qwen-vl-max")]
                } else {
                    Default::default()
                }
            },
        )
        .expect("视觉理解自动路由");
        assert_eq!(route.model, "qwen-vl-max");
    }

    #[test]
    fn auto_vision_route_uses_bailian_default_vision_preset_without_discovery_cache() {
        let vision = ModelRouteRequirement::for_kind(JobKind::Vision);
        let route = auto_route_with(
            &vision,
            |provider| (provider.id == "bailian").then(|| "DASHSCOPE_API_KEY".into()),
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        )
        .expect("视觉理解应能直接使用默认视觉模型");
        assert_eq!(route.provider, "bailian");
        assert_eq!(route.model, "qwen3-vl-plus");
        assert_eq!(route.options["call_method"], "chat_completions");
    }

    #[test]
    fn auto_image_route_skips_unsupported_bailian_endpoint_and_picks_ark() {
        let image = ModelRouteRequirement::for_kind(JobKind::Image);
        let route = auto_route_with(
            &image,
            |provider| match provider.id {
                "bailian" => Some("DASHSCOPE_API_KEY".into()),
                "ark" => Some("ARK_API_KEY".into()),
                _ => None,
            },
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        )
        .expect("图片自动路由应跳过百炼的 OpenAI 兼容图片接口");
        assert_eq!(route.provider, "ark");
        assert_eq!(route.model, "doubao-seedream-5-0-flash-260915");
        assert_eq!(route.options["call_method"], "images_generations");
    }

    #[test]
    fn auto_image_routes_follow_style_family_and_fallback_order() {
        let cases = [
            (
                None,
                [
                    ARK_SEEDREAM_FLASH,
                    ARK_SEEDREAM_55,
                    ARK_SEEDREAM_PRO,
                    ARK_SEEDREAM_40,
                ],
            ),
            (
                Some(StyleFamily::Film),
                [
                    ARK_SEEDREAM_PRO,
                    ARK_SEEDREAM_55,
                    ARK_SEEDREAM_FLASH,
                    ARK_SEEDREAM_40,
                ],
            ),
            (
                Some(StyleFamily::Chinese),
                [
                    ARK_SEEDREAM_55,
                    ARK_SEEDREAM_PRO,
                    ARK_SEEDREAM_FLASH,
                    ARK_SEEDREAM_40,
                ],
            ),
            (
                Some(StyleFamily::Anime),
                [
                    ARK_SEEDREAM_55,
                    ARK_SEEDREAM_PRO,
                    ARK_SEEDREAM_40,
                    ARK_SEEDREAM_FLASH,
                ],
            ),
            (
                Some(StyleFamily::SciFi),
                [
                    ARK_SEEDREAM_PRO,
                    ARK_SEEDREAM_55,
                    ARK_SEEDREAM_FLASH,
                    ARK_SEEDREAM_40,
                ],
            ),
            (
                Some(StyleFamily::Painting),
                [
                    ARK_SEEDREAM_55,
                    ARK_SEEDREAM_PRO,
                    ARK_SEEDREAM_FLASH,
                    ARK_SEEDREAM_40,
                ],
            ),
            (
                Some(StyleFamily::Craft3d),
                [
                    ARK_SEEDREAM_55,
                    ARK_SEEDREAM_PRO,
                    ARK_SEEDREAM_FLASH,
                    ARK_SEEDREAM_40,
                ],
            ),
            (
                Some(StyleFamily::RetroPrint),
                [
                    ARK_SEEDREAM_55,
                    ARK_SEEDREAM_PRO,
                    ARK_SEEDREAM_FLASH,
                    ARK_SEEDREAM_40,
                ],
            ),
            (
                Some(StyleFamily::Graphic),
                [
                    ARK_SEEDREAM_FLASH,
                    ARK_SEEDREAM_55,
                    ARK_SEEDREAM_PRO,
                    ARK_SEEDREAM_40,
                ],
            ),
            (
                Some(StyleFamily::Experimental),
                [
                    ARK_SEEDREAM_55,
                    ARK_SEEDREAM_PRO,
                    ARK_SEEDREAM_FLASH,
                    ARK_SEEDREAM_40,
                ],
            ),
        ];

        for (family, expected) in cases {
            let requirement =
                ModelRouteRequirement::for_kind(JobKind::Image).with_style_family(family);
            let routes = auto_routes_with(
                &requirement,
                |provider| (provider.id == "ark").then(|| "ARK_API_KEY".into()),
                |provider| preset_models_for(provider.id).unwrap_or_default(),
            );
            let models: Vec<&str> = routes.iter().map(|route| route.model.as_str()).collect();
            assert_eq!(models, expected.to_vec(), "family={family:?}");
            for (index, route) in routes.iter().enumerate() {
                assert_eq!(route.options["fallback_index"], json!(index));
                assert_eq!(route.options["auto_selected"], json!(true));
            }
            if let Some(family) = family {
                assert_eq!(routes[0].options["style_family"], json!(family.code()));
            }
        }
    }

    #[test]
    fn style_model_order_overrides_family_default_and_keeps_fallback_chain() {
        let image = ModelRouteRequirement::for_kind(JobKind::Image)
            .with_style_family(Some(StyleFamily::Film))
            .with_model_order(vec![
                format!("ark:{ARK_SEEDREAM_FLASH}"),
                format!("ark:{ARK_SEEDREAM_PRO}"),
            ]);
        let routes = auto_routes_with(
            &image,
            |provider| (provider.id == "ark").then(|| "ARK_API_KEY".into()),
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        );
        let models: Vec<&str> = routes.iter().map(|route| route.model.as_str()).collect();
        assert_eq!(
            models,
            vec![
                ARK_SEEDREAM_FLASH,
                ARK_SEEDREAM_PRO,
                ARK_SEEDREAM_55,
                ARK_SEEDREAM_40
            ]
        );
        assert_eq!(routes[0].options["style_model_order_rank"], json!(0));
        assert_eq!(routes[1].options["style_model_order_rank"], json!(1));

        let video = ModelRouteRequirement::for_kind(JobKind::Video).with_model_order(vec![
            "minimax:MiniMax-H3".into(),
            "ark:doubao-seedance-2-0-fast-260128".into(),
        ]);
        let routes = auto_routes_with(
            &video,
            |provider| match provider.id {
                "ark" => Some("ARK_API_KEY".into()),
                "minimax" => Some("MINIMAX_API_KEY".into()),
                _ => None,
            },
            |provider| preset_models_for(provider.id).unwrap_or_default(),
        );
        assert_eq!(routes[0].provider, "minimax");
        assert_eq!(routes[0].model, "MiniMax-H3");
        assert_eq!(routes[1].provider, "ark");
        assert_eq!(routes[1].model, "doubao-seedance-2-0-fast-260128");
    }

    #[test]
    fn unavailable_primary_is_skipped_and_fallback_indices_are_rebuilt() {
        let dir =
            std::env::temp_dir().join(format!("sdw-route-availability-{}", uuid::Uuid::new_v4()));
        let store = ModelAvailabilityStore::new(&dir);
        let primary = ModelRoute {
            provider: "ark".into(),
            base_url: "https://ark.cn-beijing.volces.com/api/v3".into(),
            model: ARK_SEEDREAM_FLASH.into(),
            api_key_env: Some("ARK_API_KEY".into()),
            timeout_secs: 60,
            options: json!({"fallback_index": 0}),
        };
        let backup = ModelRoute {
            model: ARK_SEEDREAM_PRO.into(),
            options: json!({"fallback_index": 1}),
            ..primary.clone()
        };
        assert!(store.record_failure(
            "ark",
            Some(&primary.base_url),
            &primary.model,
            "ModelNotOpen",
        ));

        let routes = combine_route_candidates(Some(primary), vec![backup.clone()], Some(&store));
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].model, ARK_SEEDREAM_PRO);
        assert_eq!(routes[0].options["fallback_index"], json!(0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn provider_route_missing_key_is_repaired_to_provider_env_and_model() {
        let route = parse_route(&json!({
            "enabled": true,
            "provider": "bailian",
            "base_url": "https://dashscope.aliyuncs.com/compatible-mode/v1",
            "model": "local-text",
            "api_key_env": "SDW_TEXT_KEY"
        }))
        .unwrap()
        .unwrap();
        let repaired = repair_provider_key_with(route, |provider| {
            (provider.id == "bailian").then(|| "DASHSCOPE_API_KEY".into())
        })
        .expect("repaired route");
        assert_eq!(repaired.provider, "bailian");
        assert_eq!(repaired.model, "qwen-flash");
        assert_eq!(repaired.api_key_env.as_deref(), Some("DASHSCOPE_API_KEY"));
        assert_eq!(repaired.options["api_key_env"], "DASHSCOPE_API_KEY");
        assert_eq!(repaired.options["model"], "qwen-flash");
    }

    fn discovered(provider: &str, id: &str) -> DiscoveredModel {
        let classified = crate::provider_catalog::classify_model(
            provider,
            id,
            &crate::provider_catalog::ModelHints::default(),
        );
        DiscoveredModel {
            id: id.to_string(),
            model_type: classified.model_type,
            call_method: classified.call_method,
            confidence: classified.confidence,
            reason: classified.reason,
            capabilities: classified.capabilities,
            input_modalities: classified.input_modalities,
            output_modalities: classified.output_modalities,
            capability_edges: classified.capability_edges,
            needs_review: classified.needs_review,
            source: "preset".into(),
        }
    }
}
