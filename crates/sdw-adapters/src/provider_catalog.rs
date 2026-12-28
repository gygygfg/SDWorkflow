//! 四家云端模型供应商目录：在线拉取模型列表、识别模型类型与调用方式。
//!
//! 安全边界：
//! - 只请求代码里写死的官方 `base_url`，不接受调用方传入任意地址；
//! - 只读取系统环境变量里的密钥，密钥明文不出本模块；
//! - 响应体限制 2MB，超时 15 秒；网络失败时如实返回错误，不伪造列表。

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use sdw_app::ports::ModelModality;

const MAX_MODELS: usize = 2000;
const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;
const MAX_MODEL_ID_CHARS: usize = 200;
const DISCOVERY_TIMEOUT_SECS: u64 = 15;
/// 在线模型列表与参数类型缓存的默认有效期。
pub const MODEL_CACHE_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// 抓取失败时的短缓存，避免每次打开页面都卡在失败的请求上。
pub const MODEL_CACHE_ERROR_TTL_MS: i64 = 5 * 60 * 1000;
const MODEL_CACHE_VERSION: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefaultModel {
    pub id: &'static str,
    pub model_type: &'static str,
    pub call_method: &'static str,
    pub note: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderDefinition {
    pub id: &'static str,
    pub name: &'static str,
    pub base_url: &'static str,
    pub key_env: &'static str,
    pub fallback_key_envs: &'static [&'static str],
    pub docs_url: &'static str,
    pub summary: &'static str,
    pub default_models: &'static [DefaultModel],
    pub video_call_method: &'static str,
}

pub const PROVIDERS: [ProviderDefinition; 4] = [
    ProviderDefinition {
        id: "bailian",
        name: "阿里百炼",
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        key_env: "DASHSCOPE_API_KEY",
        fallback_key_envs: &["ALIYUN_API_KEY", "BAILIAN_API_KEY"],
        docs_url: "https://help.aliyun.com/zh/model-studio/",
        summary: "通义千问文本/视觉、万相图片与视频，兼容 OpenAI 协议。",
        default_models: &[
            DefaultModel {
                id: "qwen-flash",
                model_type: "text",
                call_method: "chat_completions",
                note: "百炼轻量文本模型",
            },
            DefaultModel {
                id: "qwen3-vl-plus",
                model_type: "vision",
                call_method: "chat_completions",
                note: "百炼视觉理解模型（带图提示词优化/审阅检查）",
            },
            DefaultModel {
                id: "qwen-image-2.0",
                model_type: "image",
                call_method: "images_generations",
                note: "千问图像生成与编辑 2.0（支持文生图 / 图生图 / 图像编辑）",
            },
            DefaultModel {
                id: "wan2.2-t2i-flash",
                model_type: "image",
                call_method: "images_generations",
                note: "万相文生图",
            },
        ],
        video_call_method: "video_async",
    },
    ProviderDefinition {
        id: "ark",
        name: "火山引擎方舟",
        base_url: "https://ark.cn-beijing.volces.com/api/v3",
        key_env: "ARK_API_KEY",
        fallback_key_envs: &["DOUBAO_API_KEY"],
        docs_url: "https://www.volcengine.com/docs/82379",
        summary: "豆包文本/视觉、Seedream 图片、Seedance 视频，兼容 OpenAI 协议。",
        default_models: &[
            DefaultModel {
                id: "doubao-seed-2-0-lite-260428",
                model_type: "text",
                call_method: "chat_completions",
                note: "豆包文本模型",
            },
            DefaultModel {
                id: "doubao-seedream-5-0-flash-260915",
                model_type: "image",
                call_method: "images_generations",
                note: "Seedream 5.0 Flash 快出图",
            },
            DefaultModel {
                id: "doubao-seedream-5-5-261028",
                model_type: "image",
                call_method: "images_generations",
                note: "Seedream 5.5 多参考图与风格一致性",
            },
            DefaultModel {
                id: "doubao-seedream-5-0-pro-260628",
                model_type: "image",
                call_method: "images_generations",
                note: "Seedream 5.0 Pro 高画质",
            },
            DefaultModel {
                id: "doubao-seedream-4-0-20260415",
                model_type: "image",
                call_method: "images_generations",
                note: "Seedream 4.0 组图与分镜",
            },
            DefaultModel {
                id: "doubao-seedance-2-0-fast-260128",
                model_type: "video",
                call_method: "ark_video_tasks",
                note: "Seedance 2.0 Fast 视频生成",
            },
            DefaultModel {
                id: "doubao-seedance-2-0-260128",
                model_type: "video",
                call_method: "ark_video_tasks",
                note: "Seedance 2.0 标准视频生成",
            },
            DefaultModel {
                id: "doubao-seedance-2-5-260628",
                model_type: "video",
                call_method: "ark_video_tasks",
                note: "Seedance 2.5 高质量视频生成",
            },
        ],
        video_call_method: "ark_video_tasks",
    },
    ProviderDefinition {
        id: "minimax",
        name: "MiniMax",
        base_url: "https://api.minimaxi.com/v1",
        key_env: "MINIMAX_API_KEY",
        fallback_key_envs: &[],
        docs_url: "https://platform.minimaxi.com/document",
        summary: "MiniMax 文本、H3-Image 图片与 Hailuo/H3 视频；媒体走原生同步/异步协议。",
        default_models: &[
            DefaultModel {
                id: "MiniMax-M3.1-Flash",
                model_type: "text",
                call_method: "chat_completions",
                note: "MiniMax 文本模型",
            },
            DefaultModel {
                id: "MiniMax-H3-Image",
                model_type: "image",
                call_method: "images_generations",
                note: "MiniMax H3-Image 文生图与图片编辑（原生 /v1/images）",
            },
            DefaultModel {
                id: "MiniMax-H3-Image-Highspeed",
                model_type: "image",
                call_method: "images_generations",
                note: "MiniMax H3-Image Highspeed 文生图与图片编辑",
            },
            DefaultModel {
                id: "MiniMax-Hailuo-2.3-Fast",
                model_type: "video",
                call_method: "minimax_video_v1",
                note: "Hailuo 2.3 Fast 图生视频（v1 异步任务）",
            },
            DefaultModel {
                id: "MiniMax-H3",
                model_type: "video",
                call_method: "minimax_video_v2",
                note: "MiniMax H3 视频生成（v2 异步任务）",
            },
            DefaultModel {
                id: "MiniMax-H3-Highspeed",
                model_type: "video",
                call_method: "minimax_video_v2",
                note: "MiniMax H3 Highspeed 视频生成",
            },
            DefaultModel {
                id: "MiniMax-H3-Lite",
                model_type: "video",
                call_method: "minimax_video_v2",
                note: "MiniMax H3 Lite 视频生成",
            },
        ],
        video_call_method: "minimax_video_v2",
    },
    ProviderDefinition {
        id: "deepseek",
        name: "DeepSeek",
        base_url: "https://api.deepseek.com/v1",
        key_env: "DEEPSEEK_API_KEY",
        fallback_key_envs: &[],
        docs_url: "https://api-docs.deepseek.com/",
        summary: "DeepSeek 对话与推理模型，兼容 OpenAI Chat Completions。",
        default_models: &[
            DefaultModel {
                id: "deepseek-chat",
                model_type: "text",
                call_method: "chat_completions",
                note: "DeepSeek 对话模型",
            },
            DefaultModel {
                id: "deepseek-flash",
                model_type: "text",
                call_method: "chat_completions",
                note: "DeepSeek 轻量模型",
            },
            DefaultModel {
                id: "deepseek-v4-pro",
                model_type: "text",
                call_method: "chat_completions",
                note: "DeepSeek 高能力模型",
            },
        ],
        video_call_method: "video_async",
    },
];

pub fn find_provider(id_or_alias: &str) -> Option<&'static ProviderDefinition> {
    let id = normalize_provider_alias(id_or_alias)?;
    PROVIDERS.iter().find(|provider| provider.id == id)
}

/// 把用户配置里的常见别名归一到四家供应商 ID。
pub fn normalize_provider_alias(value: &str) -> Option<&'static str> {
    let normalized = value
        .trim()
        .trim_start_matches("api:")
        .trim_start_matches("cloud:")
        .to_ascii_lowercase()
        .replace([' ', '_'], "-");
    match normalized.as_str() {
        "bailian" | "dashscope" | "aliyun" | "alibaba" | "ali-bailian" | "阿里百炼" | "百炼"
        | "qwen" | "tongyi" => Some("bailian"),
        "ark" | "volcengine" | "volcano" | "volc-ark" | "doubao" | "火山" | "火山引擎"
        | "火山方舟" => Some("ark"),
        "minimax" | "mini-max" | "hailuo" | "海螺" => Some("minimax"),
        "deepseek" | "deep-seek" => Some("deepseek"),
        _ => None,
    }
}

/// 运行期 provider 规范化：保留旧的 openai_compatible / comfyui，并把四家别名收口。
pub fn canonical_route_provider(value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("openai_compatible") {
        return Ok("openai_compatible".into());
    }
    if trimmed.eq_ignore_ascii_case("comfyui") {
        return Ok("comfyui".into());
    }
    if let Some(provider) = normalize_provider_alias(trimmed) {
        return Ok(provider.into());
    }
    Err(format!("暂不支持的模型 provider: {trimmed}"))
}

/// 只回显前 4 个字符，绝不返回完整 key。
pub fn mask_key(key: &str) -> String {
    let prefix: String = key.trim().chars().take(4).collect();
    format!("{prefix}****")
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ModelHints<'a> {
    pub declared_type: Option<&'a str>,
    pub modalities: Option<&'a str>,
    pub capabilities: Option<&'a str>,
    pub owned_by: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassifiedModel {
    pub model_type: String,
    pub call_method: String,
    pub confidence: u8,
    pub reason: String,
    pub capabilities: Vec<String>,
    pub input_modalities: Vec<ModelModality>,
    pub output_modalities: Vec<ModelModality>,
    /// 输入 × 输出的完整二部图组合，例如 `text->image`、`image->image`。
    pub capability_edges: Vec<String>,
    pub needs_review: bool,
}

fn cache_version() -> u32 {
    MODEL_CACHE_VERSION
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredModel {
    pub id: String,
    pub model_type: String,
    pub call_method: String,
    pub confidence: u8,
    pub reason: String,
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub input_modalities: Vec<ModelModality>,
    #[serde(default)]
    pub output_modalities: Vec<ModelModality>,
    #[serde(default)]
    pub capability_edges: Vec<String>,
    pub needs_review: bool,
    /// `remote` 表示在线 /models 返回；`preset` 表示来自仓库价格表的已知默认模型。
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderDiscovery {
    pub provider: String,
    pub name: String,
    pub base_url: String,
    pub key_env: String,
    pub key_present: bool,
    pub key_hint: Option<String>,
    pub models: Vec<DiscoveredModel>,
    pub error: Option<String>,
    pub fetched_at: i64,
}

/// 写入 `$SDW_HOME/state/provider-models.json` 的单个供应商缓存。
///
/// 只保存模型 ID、识别后的参数类型与调用方式、错误和缓存时间；不保存 Key、
/// 也不保存 Key 明文。`last_attempt_at` 用于失败后的短暂避让。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedProviderModels {
    pub provider: String,
    pub name: String,
    pub base_url: String,
    pub key_env: String,
    pub models: Vec<DiscoveredModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub fetched_at: i64,
    #[serde(default)]
    pub last_attempt_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderModelCache {
    #[serde(default = "cache_version")]
    pub version: u32,
    #[serde(default)]
    pub providers: BTreeMap<String, CachedProviderModels>,
}

impl Default for ProviderModelCache {
    fn default() -> Self {
        Self {
            version: MODEL_CACHE_VERSION,
            providers: BTreeMap::new(),
        }
    }
}

pub fn provider_model_cache_path(home: &Path) -> PathBuf {
    home.join("state").join("provider-models.json")
}

/// 读取本地缓存；文件缺失、损坏或版本不符时返回空缓存，不影响在线刷新。
pub fn load_provider_model_cache(path: &Path) -> ProviderModelCache {
    let Ok(text) = std::fs::read_to_string(path) else {
        return ProviderModelCache::default();
    };
    let Ok(mut cache) = serde_json::from_str::<ProviderModelCache>(&text) else {
        return ProviderModelCache::default();
    };
    if cache.version != MODEL_CACHE_VERSION {
        return ProviderModelCache::default();
    }
    cache
        .providers
        .retain(|id, entry| find_provider(id).is_some() && entry.provider == *id);
    cache
}

pub fn save_provider_model_cache(path: &Path, cache: &ProviderModelCache) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Err("缓存路径没有父目录".into());
    };
    std::fs::create_dir_all(parent).map_err(|e| format!("创建模型缓存目录失败: {e}"))?;
    let bytes = serde_json::to_vec_pretty(cache).map_err(|e| format!("序列化模型缓存失败: {e}"))?;
    let temp = path.with_extension(format!("tmp-{}", uuid::Uuid::new_v4()));
    std::fs::write(&temp, bytes).map_err(|e| format!("写入模型缓存失败: {e}"))?;
    if let Err(first) = std::fs::rename(&temp, path) {
        if path.exists() {
            std::fs::remove_file(path).map_err(|e| format!("替换模型缓存失败: {e}"))?;
            std::fs::rename(&temp, path).map_err(|e| format!("替换模型缓存失败: {e}"))?;
        } else {
            let _ = std::fs::remove_file(&temp);
            return Err(format!("写入模型缓存失败: {first}"));
        }
    }
    Ok(())
}

/// 成功结果缓存 24 小时；失败或只有内置模型的结果只缓存 5 分钟。
pub fn provider_models_cache_fresh(entry: &CachedProviderModels, now_ms: i64) -> bool {
    let has_remote = entry.models.iter().any(|model| model.source == "remote");
    let ttl = if has_remote && entry.error.is_none() {
        MODEL_CACHE_TTL_MS
    } else {
        MODEL_CACHE_ERROR_TTL_MS
    };
    let attempted_at = entry.last_attempt_at.max(entry.fetched_at);
    now_ms.saturating_sub(attempted_at) < ttl
}

/// 把一次自动获取结果合并进缓存：刷新失败时保留旧的在线模型列表，只更新错误与尝试时间。
pub fn cache_entry_after_discovery(
    previous: Option<&CachedProviderModels>,
    discovery: &ProviderDiscovery,
) -> CachedProviderModels {
    let keep_previous = discovery.error.is_some()
        && previous.is_some_and(|entry| entry.models.iter().any(|m| m.source == "remote"));
    if keep_previous {
        let previous = previous.expect("keep_previous implies previous");
        return CachedProviderModels {
            provider: discovery.provider.clone(),
            name: discovery.name.clone(),
            base_url: discovery.base_url.clone(),
            key_env: discovery.key_env.clone(),
            models: previous.models.clone(),
            error: discovery.error.clone(),
            fetched_at: previous.fetched_at,
            last_attempt_at: discovery.fetched_at,
        };
    }
    CachedProviderModels {
        provider: discovery.provider.clone(),
        name: discovery.name.clone(),
        base_url: discovery.base_url.clone(),
        key_env: discovery.key_env.clone(),
        models: discovery.models.clone(),
        error: discovery.error.clone(),
        fetched_at: discovery.fetched_at,
        last_attempt_at: discovery.fetched_at,
    }
}

/// 内置已知模型（无 Key 或离线时用于展示，并明确标记 `source="preset"`）。
pub fn preset_models_for(provider_id: &str) -> Option<Vec<DiscoveredModel>> {
    find_provider(provider_id).map(preset_models)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedKey {
    pub env_name: String,
    pub value: String,
}

/// 按供应商推荐顺序找出已设置的环境变量名；不读取、不返回 key 明文。
pub fn provider_key_env_name(
    provider: &ProviderDefinition,
    extra_envs: &[String],
) -> Option<String> {
    let mut names: Vec<&str> = Vec::new();
    names.push(provider.key_env);
    names.extend(provider.fallback_key_envs.iter().copied());
    names.extend(extra_envs.iter().map(String::as_str));
    let mut seen = HashSet::new();
    for name in names {
        let name = name.trim();
        if name.is_empty() || !seen.insert(name) {
            continue;
        }
        if std::env::var(name)
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false)
        {
            return Some(name.to_string());
        }
    }
    None
}

/// 按供应商推荐顺序读取环境变量；不会把 key 输出到返回值之外。
pub fn resolve_provider_key(
    provider: &ProviderDefinition,
    extra_envs: &[String],
) -> Option<ResolvedKey> {
    let env_name = provider_key_env_name(provider, extra_envs)?;
    let value = std::env::var(&env_name).ok()?.trim().to_string();
    if value.is_empty() {
        return None;
    }
    Some(ResolvedKey { env_name, value })
}

fn array_from_response(value: &Value) -> Option<&[Value]> {
    if let Some(array) = value.as_array() {
        return Some(array);
    }
    for key in ["data", "models", "result", "items", "list"] {
        if let Some(array) = value.get(key).and_then(Value::as_array) {
            return Some(array);
        }
        if let Some(nested) = value
            .get(key)
            .and_then(|node| {
                node.get("data")
                    .or_else(|| node.get("models"))
                    .or_else(|| node.get("items"))
            })
            .and_then(Value::as_array)
        {
            return Some(nested);
        }
    }
    value
        .get("output")
        .and_then(|node| node.get("models"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
}

fn has_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn hints_text(hints: &ModelHints<'_>) -> String {
    [
        hints.declared_type,
        hints.modalities,
        hints.capabilities,
        hints.owned_by,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ")
    .to_ascii_lowercase()
}

/// 生成输入 × 输出的完整二部图边列表。
pub fn modality_edges(inputs: &[ModelModality], outputs: &[ModelModality]) -> Vec<String> {
    let mut edges = Vec::with_capacity(inputs.len() * outputs.len());
    for input in inputs {
        for output in outputs {
            let edge = format!("{}->{}", input.as_str(), output.as_str());
            if !edges.contains(&edge) {
                edges.push(edge);
            }
        }
    }
    edges
}

/// 纯函数：根据供应商、模型 ID 和可选元数据识别模型类型与调用方式。
pub fn classify_model(provider: &str, id: &str, hints: &ModelHints<'_>) -> ClassifiedModel {
    let provider_id = normalize_provider_alias(provider).unwrap_or("");
    let model = id.trim().to_ascii_lowercase();
    let declared = hints
        .declared_type
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let modalities = hints.modalities.unwrap_or("").trim().to_ascii_lowercase();
    let meta = hints_text(hints);
    let combined = format!("{model} {meta}");

    let mut capabilities: Vec<String> = Vec::new();
    let mut push_cap = |cap: &str| {
        if !capabilities.iter().any(|item| item == cap) {
            capabilities.push(cap.to_string());
        }
    };

    let build = |model_type: &str,
                 call_method: &str,
                 confidence: u8,
                 reason: String,
                 caps: Vec<String>,
                 inputs: Vec<ModelModality>,
                 outputs: Vec<ModelModality>|
     -> ClassifiedModel {
        ClassifiedModel {
            model_type: model_type.into(),
            call_method: call_method.into(),
            confidence,
            reason,
            capabilities: caps,
            capability_edges: modality_edges(&inputs, &outputs),
            input_modalities: inputs,
            output_modalities: outputs,
            // 当前模型角色没有 embedding 槽位，即使识别置信度高也必须让人确认，
            // 不能静默落到文本角色上。
            needs_review: model_type == "unknown" || model_type == "embedding" || confidence < 70,
        }
    };

    let metadata_says = |needle: &str| meta.contains(needle);
    let declared_says = |needle: &str| declared.contains(needle);
    let modalities_say = |needle: &str| modalities.contains(needle);

    // 1) 明确属于嵌入模型；现有模型角色里没有 embedding，因此标记需要人工确认。
    if has_any(
        &combined,
        &["embedding", "embed-", "text-embed", "bge-", "m3e"],
    ) {
        push_cap("embedding");
        return build(
            "embedding",
            "embeddings",
            95,
            "模型名/元数据包含 embedding 特征".into(),
            capabilities,
            vec![ModelModality::Text],
            Vec::new(),
        );
    }

    // 2) 语音转写（先于通用水印，避免 speech-to-text 被认成 TTS）。
    if has_any(
        &combined,
        &[
            "whisper",
            "paraformer",
            "sensevoice",
            "transcribe",
            "speech-to-text",
            "asr",
        ],
    ) || metadata_says("transcription")
    {
        push_cap("audio");
        push_cap("asr");
        return build(
            "asr",
            "audio_transcriptions",
            95,
            "模型名/元数据包含语音转写特征".into(),
            capabilities,
            vec![ModelModality::Audio],
            vec![ModelModality::Text],
        );
    }

    // 3) 视频生成（先于图片，避免 wan2.2-i2v / t2v 因 "wan2" 被误判成文生图）。
    // MiniMax-H3-Image 虽然带 `h3-`，但它是图片模型，必须先排除。
    let minimax_h3_image = provider_id == "minimax" && model.contains("h3-image");
    if !minimax_h3_image
        && (has_any(
            &combined,
            &[
                "seedance",
                "hailuo",
                "minimax-h3",
                "h3-",
                "video",
                "sora",
                "veo",
                "kling",
                "i2v",
                "t2v",
                "flf2v",
                "kf2v",
                "text2video",
                "text-to-video",
            ],
        ) || declared_says("video")
            || metadata_says("video_generation")
            || metadata_says("video-generation"))
    {
        push_cap("video");
        let method = match provider_id {
            "minimax" if model.contains("h3") => "minimax_video_v2",
            "minimax" => "minimax_video_v1",
            "ark" => "ark_video_tasks",
            _ => "video_async",
        };
        let reason = match provider_id {
            "minimax" if model.contains("h3") => "MiniMax H3 走原生 v2 异步任务协议",
            "minimax" => "MiniMax Hailuo 走原生 v1 异步任务协议",
            "ark" => "火山方舟视频模型走 contents/generations/tasks 异步任务协议",
            _ => "模型名/元数据表明支持视频生成",
        };
        let text_only = has_any(&combined, &["t2v", "text2video", "text-to-video"])
            && !has_any(&combined, &["i2v", "image-to-video", "flf2v", "kf2v"]);
        let inputs = if text_only {
            vec![ModelModality::Text]
        } else {
            vec![ModelModality::Text, ModelModality::Image]
        };
        return build(
            "video",
            method,
            94,
            reason.into(),
            capabilities,
            inputs,
            vec![ModelModality::Video],
        );
    }

    // 4) 图片生成 / 编辑。
    // 注意：模态里的 "image" 可能只是视觉模型的输入能力，不能直接当成图片生成。
    let image_generation = has_any(
        &combined,
        &[
            "seedream",
            "wanx",
            "wan2",
            "flux",
            "stable-diffusion",
            "sdxl",
            "dall-e",
            "kolors",
            "text2image",
            "text-to-image",
            "t2i",
            "i2i",
            "inpaint",
            "image-edit",
            "image_edit",
            "edit_image",
            "images/edits",
            "images/generations",
            "image_gen",
            "image-gen",
            "imagegen",
        ],
    ) || model.contains("image")
        || declared_says("image")
        || metadata_says("image_generation")
        || metadata_says("image-generation");
    if image_generation {
        push_cap("image");
        let edit = has_any(
            &combined,
            &[
                "inpaint",
                "i2i",
                "image-edit",
                "image_edit",
                "edit_image",
                "images/edits",
            ],
        ) || metadata_says("inpaint")
            || metadata_says("image_edit")
            || metadata_says("image-edit");
        // 火山方舟 Seedream 4.x / 5.x 的图生图与参考图编辑仍走
        // `images/generations`（请求里带 `image` 字段），不是 OpenAI 的
        // `images/edits`。这里必须把图片输入模态标出来，否则图生图作业在
        // 路由阶段就会被误判成“未配置 models/image”。
        let ark_seedream_reference =
            provider_id == "ark" && (model.contains("seedream-4") || model.contains("seedream-5"));
        // 阿里百炼 qwen-image 系列通过原生多模态接口支持参考图/图生图，
        // 兼容层没有 images/edits；调用方式仍记为 images_generations，
        // 实际由 BailianGateway 走 DashScope 原生协议。
        let bailian_native_reference = provider_id == "bailian" && model.starts_with("qwen-image");
        // MiniMax-H3-Image 通过 /v1/images/edits 支持参考图编辑，但路由调用方式
        // 统一记 images_generations，由 MiniMaxGateway 按 media/edit_image 分发。
        let minimax_image_reference = provider_id == "minimax" && model.contains("h3-image");
        let native_reference =
            ark_seedream_reference || bailian_native_reference || minimax_image_reference;
        let supports_image_input = edit || native_reference;
        let (method, reason) = if edit && !ark_seedream_reference {
            ("images_edits", "模型名/元数据表明支持图片编辑或局部重绘")
        } else if ark_seedream_reference {
            (
                "images_generations",
                "火山方舟 Seedream 支持参考图输入，图生图走 images/generations",
            )
        } else if bailian_native_reference {
            (
                "images_generations",
                "阿里百炼 qwen-image 支持参考图输入，图生图走原生多模态接口",
            )
        } else if minimax_image_reference {
            (
                "images_generations",
                "MiniMax-H3-Image 支持参考图输入，图生图走 /v1/images/edits",
            )
        } else {
            ("images_generations", "模型名/元数据表明支持图片生成")
        };
        if native_reference {
            push_cap("image_edit");
        }
        let inputs = if supports_image_input {
            vec![ModelModality::Text, ModelModality::Image]
        } else {
            vec![ModelModality::Text]
        };
        return build(
            "image",
            method,
            92,
            reason.into(),
            capabilities,
            inputs,
            vec![ModelModality::Image],
        );
    }

    // 5) TTS / 音频生成。
    if has_any(
        &combined,
        &[
            "tts",
            "cosyvoice",
            "sambert",
            "speech-",
            "audio",
            "voice",
            "music",
            "sound",
        ],
    ) || metadata_says("audio")
        || metadata_says("speech")
    {
        push_cap("audio");
        return build(
            "audio",
            "audio_speech",
            90,
            "模型名/元数据包含语音合成或音频生成特征".into(),
            capabilities,
            vec![ModelModality::Text],
            vec![ModelModality::Audio],
        );
    }

    // 6) 视觉理解（多模态对话）。
    if has_any(
        &combined,
        &[
            "-vl",
            "vl-",
            "vision",
            "multimodal",
            "omni",
            "gpt-4o",
            "gpt-4.1",
            "gemini",
            "glm-4v",
            "qwen-vl",
            "doubao-vision",
        ],
    ) || declared_says("vision")
        || modalities_say("image")
        || metadata_says("vision")
        || metadata_says("image-in")
    {
        push_cap("text");
        push_cap("vision");
        return build(
            "vision",
            "chat_completions",
            93,
            "模型名/元数据表明支持图像理解，可走 Chat Completions".into(),
            capabilities,
            vec![ModelModality::Text, ModelModality::Image],
            vec![ModelModality::Text],
        );
    }

    // 7) 文本对话 / 推理。
    if has_any(
        &combined,
        &[
            "gpt",
            "qwen",
            "deepseek",
            "doubao",
            "minimax-m",
            "minimax-text",
            "abab",
            "chat",
            "reasoner",
            "reasoning",
            "llama",
            "claude",
            "glm",
            "moonshot",
            "mistral",
            "yi-",
            "o1",
            "o3",
            "o4",
            "text-",
            "-text",
        ],
    ) || declared_says("text")
        || metadata_says("text")
        || metadata_says("chat")
    {
        push_cap("text");
        return build(
            "text",
            "chat_completions",
            88,
            "模型名/元数据表明是文本对话模型，走 Chat Completions".into(),
            capabilities,
            vec![ModelModality::Text],
            vec![ModelModality::Text],
        );
    }

    build(
        "unknown",
        "unknown",
        20,
        "无法从模型名或响应元数据判断类型，请确认模型用途".into(),
        capabilities,
        Vec::new(),
        Vec::new(),
    )
}

fn preset_models(provider: &ProviderDefinition) -> Vec<DiscoveredModel> {
    provider
        .default_models
        .iter()
        .map(|model| {
            let hints = ModelHints {
                declared_type: Some(model.model_type),
                ..Default::default()
            };
            let classified = classify_model(provider.id, model.id, &hints);
            DiscoveredModel {
                id: model.id.to_string(),
                model_type: model.model_type.to_string(),
                call_method: model.call_method.to_string(),
                confidence: classified.confidence.max(80),
                reason: format!(
                    "{}（仓库价格表中的已知默认模型，非在线获取结果）",
                    model.note
                ),
                capabilities: classified.capabilities,
                input_modalities: classified.input_modalities,
                output_modalities: classified.output_modalities,
                capability_edges: classified.capability_edges,
                needs_review: classified.needs_review
                    || model.model_type == "embedding"
                    || model.model_type == "unknown",
                source: "preset".into(),
            }
        })
        .collect()
}

fn brief_body(text: &str) -> String {
    let cleaned = text.replace(['\n', '\r'], " ");
    let trimmed = cleaned.trim();
    let cut: String = trimmed.chars().take(200).collect();
    if trimmed.chars().count() > 200 {
        format!("{cut}…")
    } else {
        cut
    }
}

#[derive(Debug, Clone, Default)]
struct ModelHintsOwned {
    declared_type: Option<String>,
    modalities: Option<String>,
    capabilities: Option<String>,
    owned_by: Option<String>,
}

impl ModelHintsOwned {
    fn as_hints(&self) -> ModelHints<'_> {
        ModelHints {
            declared_type: self.declared_type.as_deref(),
            modalities: self.modalities.as_deref(),
            capabilities: self.capabilities.as_deref(),
            owned_by: self.owned_by.as_deref(),
        }
    }
}

fn raw_models_from_value(value: &Value) -> Vec<RawModel> {
    let Some(items) = array_from_response(value) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for item in items {
        let (id, hints, capabilities) = match item {
            Value::String(id) => {
                let id = id.trim();
                if id.is_empty() {
                    continue;
                }
                (id.to_string(), ModelHintsOwned::default(), Vec::new())
            }
            Value::Object(map) => {
                let Some(id) = [
                    "id",
                    "model",
                    "name",
                    "model_name",
                    "model_id",
                    "endpoint_id",
                ]
                .iter()
                .find_map(|key| map.get(*key).and_then(Value::as_str))
                .map(str::trim)
                .filter(|id| !id.is_empty()) else {
                    continue;
                };
                let string_or_join = |key: &str| -> Option<String> {
                    match map.get(key) {
                        Some(Value::String(s)) => Some(s.clone()),
                        Some(Value::Array(items)) => {
                            let joined = items
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(" ");
                            (!joined.is_empty()).then_some(joined)
                        }
                        _ => None,
                    }
                };
                let hints = ModelHintsOwned {
                    declared_type: map
                        .get("type")
                        .or_else(|| map.get("task"))
                        .or_else(|| map.get("model_type"))
                        .or_else(|| map.get("object"))
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    modalities: string_or_join("modalities"),
                    capabilities: string_or_join("capabilities"),
                    owned_by: map
                        .get("owned_by")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                };
                let caps = map
                    .get("capabilities")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                (id.to_string(), hints, caps)
            }
            _ => continue,
        };
        if id.chars().count() > MAX_MODEL_ID_CHARS || !seen.insert(id.clone()) {
            continue;
        }
        out.push(RawModel {
            id,
            hints,
            capabilities,
        });
        if out.len() >= MAX_MODELS {
            break;
        }
    }
    out
}

struct RawModel {
    id: String,
    hints: ModelHintsOwned,
    capabilities: Vec<String>,
}

fn classify_raw(provider: &ProviderDefinition, raw: RawModel, source: &str) -> DiscoveredModel {
    let classified = classify_model(provider.id, &raw.id, &raw.hints.as_hints());
    let mut capabilities = classified.capabilities;
    for cap in raw.capabilities {
        let cap = cap.trim().to_ascii_lowercase();
        if !cap.is_empty() && !capabilities.iter().any(|item| item == &cap) {
            capabilities.push(cap);
        }
    }
    DiscoveredModel {
        id: raw.id,
        model_type: classified.model_type,
        call_method: classified.call_method,
        confidence: classified.confidence,
        reason: classified.reason,
        capabilities,
        input_modalities: classified.input_modalities,
        output_modalities: classified.output_modalities,
        capability_edges: classified.capability_edges,
        needs_review: classified.needs_review,
        source: source.to_string(),
    }
}

async fn fetch_remote_raw(
    provider: &ProviderDefinition,
    key: &str,
) -> Result<Vec<RawModel>, String> {
    let url = format!("{}/models", provider.base_url.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(DISCOVERY_TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::limited(2))
        .user_agent("SDWorkflow/2 provider-catalog")
        .build()
        .map_err(|e| format!("模型列表客户端初始化失败: {e}"))?;
    let response = client
        .get(&url)
        .bearer_auth(key)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "获取模型列表超时（15 秒），请检查网络后重试".to_string()
            } else {
                format!("获取模型列表失败: {e}")
            }
        })?;
    let status = response.status();
    if response
        .content_length()
        .is_some_and(|len| len as usize > MAX_RESPONSE_BYTES)
    {
        return Err("供应商返回的模型列表超过 2MB 上限".into());
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("读取模型列表失败: {e}"))?;
        if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err("供应商返回的模型列表超过 2MB 上限".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let text = String::from_utf8_lossy(&bytes).to_string();
    if !status.is_success() {
        let code = status.as_u16();
        return Err(match code {
            401 | 403 => format!(
                "密钥无效或没有模型列表权限（HTTP {code}）：{}",
                brief_body(&text)
            ),
            404 | 405 => {
                format!("该供应商未提供 /models 列表接口（HTTP {code}）；仅列出内置已知模型")
            }
            _ => format!("供应商返回 HTTP {code}：{}", brief_body(&text)),
        });
    }
    let value: Value =
        serde_json::from_str(&text).map_err(|e| format!("模型列表响应不是合法 JSON: {e}"))?;
    let parsed = raw_models_from_value(&value);
    if parsed.is_empty() {
        return Err("供应商返回成功，但模型列表为空或格式无法识别".into());
    }
    Ok(parsed)
}

/// 在线获取某家供应商的模型列表，并自动识别参数类型与调用方式。
///
/// 密钥只从环境变量读取；即使网络失败也会把仓库价格表里的已知默认模型放在
/// `models` 中（`source="preset"`），同时在 `error` 说明在线失败原因。
pub async fn discover_models(
    provider_id: &str,
    extra_key_envs: &[String],
) -> Result<ProviderDiscovery, String> {
    let provider =
        find_provider(provider_id).ok_or_else(|| format!("不支持的模型供应商: {provider_id}"))?;
    let resolved = resolve_provider_key(provider, extra_key_envs);
    let (key_present, key_env, key_hint) = match &resolved {
        Some(key) => (true, key.env_name.clone(), Some(mask_key(&key.value))),
        None => (false, provider.key_env.to_string(), None),
    };
    let fetched_at = sdw_domain::time::now_ms();
    if !key_present {
        return Ok(ProviderDiscovery {
            provider: provider.id.into(),
            name: provider.name.into(),
            base_url: provider.base_url.into(),
            key_env: key_env.clone(),
            key_present: false,
            key_hint: None,
            models: preset_models(provider),
            error: Some(format!(
                "未设置环境变量 {key_env}，无法在线获取；下面仅列出内置已知模型"
            )),
            fetched_at,
        });
    }

    let key = resolved.expect("key_present checked").value;
    let mut remote = BTreeMap::new();
    let error = match fetch_remote_raw(provider, &key).await {
        Ok(raw) => {
            for item in raw {
                remote.insert(item.id.clone(), classify_raw(provider, item, "remote"));
            }
            None
        }
        Err(message) => Some(message),
    };
    let mut models = merge_discovered_models(provider, remote.into_values().collect(), &error);
    models.sort_by(|a, b| {
        let source_rank = |source: &str| match source {
            "remote" => 0,
            "preset" => 1,
            _ => 2,
        };
        source_rank(&a.source)
            .cmp(&source_rank(&b.source))
            .then_with(|| a.model_type.cmp(&b.model_type))
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(ProviderDiscovery {
        provider: provider.id.into(),
        name: provider.name.into(),
        base_url: provider.base_url.into(),
        key_env,
        key_present: true,
        key_hint,
        models,
        error,
        fetched_at,
    })
}

/// 在线列表成功时以供应商返回为准，不再把本地预设冒充成账号可用模型；
/// 只有在列表接口失败或无 Key 时才用内建目录兜底展示。
fn merge_discovered_models(
    provider: &ProviderDefinition,
    remote: Vec<DiscoveredModel>,
    error: &Option<String>,
) -> Vec<DiscoveredModel> {
    let mut models = remote;
    if error.is_some() {
        for preset in preset_models(provider) {
            if !models.iter().any(|model| model.id == preset.id) {
                models.push(preset);
            }
        }
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn four_providers_have_official_defaults_and_env_names() {
        assert_eq!(PROVIDERS.len(), 4);
        let ids: Vec<_> = PROVIDERS.iter().map(|p| p.id).collect();
        assert_eq!(ids, vec!["bailian", "ark", "minimax", "deepseek"]);
        assert_eq!(find_provider("阿里百炼").unwrap().id, "bailian");
        assert_eq!(find_provider("volcengine").unwrap().id, "ark");
        assert_eq!(find_provider("doubao").unwrap().id, "ark");
        assert_eq!(find_provider("minimax").unwrap().key_env, "MINIMAX_API_KEY");
        assert_eq!(
            find_provider("deepseek").unwrap().key_env,
            "DEEPSEEK_API_KEY"
        );
    }

    #[test]
    fn route_provider_aliases_are_canonicalized() {
        assert_eq!(canonical_route_provider("dashscope").unwrap(), "bailian");
        assert_eq!(canonical_route_provider("volcengine").unwrap(), "ark");
        assert_eq!(canonical_route_provider("MINIMAX").unwrap(), "minimax");
        assert_eq!(canonical_route_provider("DeepSeek").unwrap(), "deepseek");
        assert_eq!(
            canonical_route_provider("openai_compatible").unwrap(),
            "openai_compatible"
        );
        assert!(canonical_route_provider("unknown").is_err());
    }

    #[test]
    fn classifier_detects_types_and_call_methods() {
        let c = classify_model("deepseek", "deepseek-chat", &ModelHints::default());
        assert_eq!(c.model_type, "text");
        assert_eq!(c.call_method, "chat_completions");
        assert!(!c.needs_review);

        let c = classify_model("bailian", "qwen-vl-max", &ModelHints::default());
        assert_eq!(c.model_type, "vision");
        assert_eq!(c.call_method, "chat_completions");

        let c = classify_model("bailian", "wan2.2-t2i-flash", &ModelHints::default());
        assert_eq!(c.model_type, "image");
        assert_eq!(c.call_method, "images_generations");

        let c = classify_model(
            "ark",
            "doubao-seedance-2-0-fast-260128",
            &ModelHints::default(),
        );
        assert_eq!(c.model_type, "video");
        assert_eq!(c.call_method, "ark_video_tasks");

        let c = classify_model("minimax", "MiniMax-Hailuo-2.3-Fast", &ModelHints::default());
        assert_eq!(c.model_type, "video");
        assert_eq!(c.call_method, "minimax_video_v1");
        let c = classify_model("minimax", "MiniMax-H3", &ModelHints::default());
        assert_eq!(c.model_type, "video");
        assert_eq!(c.call_method, "minimax_video_v2");
        let c = classify_model("minimax", "MiniMax-H3-Image", &ModelHints::default());
        assert_eq!(c.model_type, "image");
        assert_eq!(c.call_method, "images_generations");
        assert!(c.input_modalities.contains(&ModelModality::Image));
        assert!(c.capabilities.iter().any(|cap| cap == "image_edit"));

        let c = classify_model("bailian", "paraformer-v2", &ModelHints::default());
        assert_eq!(c.model_type, "asr");
        assert_eq!(c.call_method, "audio_transcriptions");

        let c = classify_model("bailian", "cosyvoice-v2", &ModelHints::default());
        assert_eq!(c.model_type, "audio");
        assert_eq!(c.call_method, "audio_speech");

        let c = classify_model("bailian", "text-embedding-v4", &ModelHints::default());
        assert_eq!(c.model_type, "embedding");
        assert_eq!(c.call_method, "embeddings");
        assert!(c.needs_review, "embedding 没有对应角色，必须人工确认");
    }

    #[test]
    fn classifier_builds_full_input_output_bipartite_edges() {
        let vision = classify_model("bailian", "qwen-vl-max", &ModelHints::default());
        assert_eq!(
            vision.input_modalities,
            vec![ModelModality::Text, ModelModality::Image]
        );
        assert_eq!(vision.output_modalities, vec![ModelModality::Text]);
        assert_eq!(vision.capability_edges, vec!["text->text", "image->text"]);

        let edit = classify_model("bailian", "qwen-image-edit", &ModelHints::default());
        assert_eq!(edit.capability_edges, vec!["text->image", "image->image"]);

        let seedream = classify_model(
            "ark",
            "doubao-seedream-5-0-flash-260915",
            &ModelHints::default(),
        );
        assert_eq!(seedream.call_method, "images_generations");
        assert!(seedream.capabilities.iter().any(|cap| cap == "image_edit"));
        assert_eq!(
            seedream.input_modalities,
            vec![ModelModality::Text, ModelModality::Image]
        );
        assert_eq!(
            seedream.capability_edges,
            vec!["text->image", "image->image"]
        );

        let qwen = classify_model("bailian", "qwen-image-2.0", &ModelHints::default());
        assert_eq!(qwen.call_method, "images_generations");
        assert!(qwen.capabilities.iter().any(|cap| cap == "image_edit"));
        assert_eq!(
            qwen.input_modalities,
            vec![ModelModality::Text, ModelModality::Image]
        );

        let text_to_video = classify_model("bailian", "wan2.2-t2v-plus", &ModelHints::default());
        assert_eq!(text_to_video.capability_edges, vec!["text->video"]);

        let image_to_video = classify_model("bailian", "wan2.2-i2v-flash", &ModelHints::default());
        assert_eq!(
            image_to_video.capability_edges,
            vec!["text->video", "image->video"]
        );

        let asr = classify_model("bailian", "paraformer-v2", &ModelHints::default());
        assert_eq!(asr.capability_edges, vec!["audio->text"]);

        let tts = classify_model("bailian", "cosyvoice-v2", &ModelHints::default());
        assert_eq!(tts.capability_edges, vec!["text->audio"]);
    }

    #[test]
    fn classifier_uses_metadata_and_marks_unknown_for_review() {
        let hints = ModelHints {
            declared_type: Some("video-generation"),
            ..Default::default()
        };
        let c = classify_model("ark", "ep-2026-custom", &hints);
        assert_eq!(c.model_type, "video");
        assert_eq!(c.call_method, "ark_video_tasks");

        let c = classify_model("bailian", "mystery-model", &ModelHints::default());
        assert_eq!(c.model_type, "unknown");
        assert_eq!(c.call_method, "unknown");
        assert!(c.needs_review);
    }

    #[test]
    fn classifier_orders_video_before_image_and_respects_modalities() {
        // wan2 系列里同时有文生图和图生视频；i2v/t2v 必须先识别为视频。
        let c = classify_model("bailian", "wan2.2-i2v-flash", &ModelHints::default());
        assert_eq!(c.model_type, "video");
        assert_eq!(c.call_method, "video_async");
        let c = classify_model("bailian", "wan2.2-t2v-plus", &ModelHints::default());
        assert_eq!(c.model_type, "video");

        // "image" 只是输入模态时不能误判为文生图。
        let hints = ModelHints {
            modalities: Some("text image"),
            ..Default::default()
        };
        let c = classify_model("bailian", "qwen-multimodal-preview", &hints);
        assert_eq!(c.model_type, "vision");
        assert_eq!(c.call_method, "chat_completions");

        let c = classify_model("bailian", "qwen-image-edit", &ModelHints::default());
        assert_eq!(c.model_type, "image");
        assert_eq!(c.call_method, "images_edits");

        let c = classify_model("minimax", "MiniMax-Text-01", &ModelHints::default());
        assert_eq!(c.model_type, "text");
        assert_eq!(c.call_method, "chat_completions");
    }

    #[test]
    fn preset_models_keep_embedding_marked_for_review() {
        let provider = ProviderDefinition {
            id: "bailian",
            name: "测试",
            base_url: "https://example.invalid/v1",
            key_env: "TEST_KEY",
            fallback_key_envs: &[],
            docs_url: "https://example.invalid",
            summary: "测试",
            default_models: &[DefaultModel {
                id: "text-embedding-v4",
                model_type: "embedding",
                call_method: "embeddings",
                note: "向量模型",
            }],
            video_call_method: "video_async",
        };
        let models = preset_models(&provider);
        assert_eq!(models.len(), 1);
        assert!(models[0].needs_review);
    }

    #[test]
    fn parses_openai_ark_and_minimax_model_shapes() {
        let openai =
            json!({"object":"list","data":[{"id":"deepseek-chat"},{"id":"deepseek-chat"}]});
        let models = raw_models_from_value(&openai);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "deepseek-chat");

        let ark = json!({"data":[{"id":"doubao-seed-2-0-lite-260428","object":"model","capabilities":["chat"]}],"total":1});
        let models = raw_models_from_value(&ark);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].capabilities, vec!["chat"]);

        let minimax =
            json!({"models":[{"model_name":"MiniMax-H3"},{"model_name":"MiniMax-M3.1-Flash"}]});
        let models = raw_models_from_value(&minimax);
        assert_eq!(models.len(), 2);

        let result = json!({"result":{"data":[{"name":"qwen-flash"}]}});
        let models = raw_models_from_value(&result);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "qwen-flash");
    }

    #[test]
    fn successful_remote_list_does_not_pad_unreturned_presets() {
        let provider = find_provider("ark").unwrap();
        let remote = vec![discovered_for_test(
            provider,
            "doubao-seedance-2-0-fast-260128",
        )];
        let models = merge_discovered_models(provider, remote, &None);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "doubao-seedance-2-0-fast-260128");

        let fallback = merge_discovered_models(provider, Vec::new(), &Some("timeout".into()));
        assert!(fallback
            .iter()
            .any(|model| model.id == "doubao-seedream-5-0-pro-260628"));
        assert!(fallback.iter().all(|model| model.source == "preset"));
    }

    #[tokio::test]
    async fn missing_key_returns_presets_and_clear_error() {
        let result = discover_models("deepseek", &[]).await.unwrap();
        assert_eq!(result.provider, "deepseek");
        assert_eq!(result.key_env, "DEEPSEEK_API_KEY");
        if std::env::var("DEEPSEEK_API_KEY").is_err() {
            assert!(!result.key_present);
            assert!(result.error.unwrap().contains("DEEPSEEK_API_KEY"));
            assert!(result.models.iter().any(|m| m.id == "deepseek-chat"));
            assert!(result.models.iter().all(|m| m.source == "preset"));
        }
    }

    #[test]
    fn model_cache_roundtrips_types_without_leaking_keys() {
        let dir = std::env::temp_dir().join(format!("sdw-provider-cache-{}", uuid::Uuid::new_v4()));
        let path = provider_model_cache_path(&dir);
        let discovery = ProviderDiscovery {
            provider: "bailian".into(),
            name: "阿里百炼".into(),
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".into(),
            key_env: "DASHSCOPE_API_KEY".into(),
            key_present: true,
            key_hint: Some("sk-s****".into()),
            models: vec![DiscoveredModel {
                id: "qwen-vl-max".into(),
                model_type: "vision".into(),
                call_method: "chat_completions".into(),
                confidence: 93,
                reason: "测试".into(),
                capabilities: vec!["text".into(), "vision".into()],
                input_modalities: vec![ModelModality::Text, ModelModality::Image],
                output_modalities: vec![ModelModality::Text],
                capability_edges: vec!["text->text".into(), "image->text".into()],
                needs_review: false,
                source: "remote".into(),
            }],
            error: None,
            fetched_at: 1_760_000_000_000,
        };
        let mut cache = ProviderModelCache::default();
        cache.providers.insert(
            "bailian".into(),
            cache_entry_after_discovery(None, &discovery),
        );
        save_provider_model_cache(&path, &cache).unwrap();

        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains("qwen-vl-max"));
        assert!(raw.contains("\"model_type\": \"vision\""));
        assert!(raw.contains("\"call_method\": \"chat_completions\""));
        assert!(!raw.contains("sk-s****"));

        let loaded = load_provider_model_cache(&path);
        let entry = loaded.providers.get("bailian").unwrap();
        assert_eq!(entry.models[0].model_type, "vision");
        assert_eq!(entry.models[0].call_method, "chat_completions");
        assert!(provider_models_cache_fresh(
            entry,
            1_760_000_000_000 + 1_000
        ));
        assert!(!provider_models_cache_fresh(
            entry,
            1_760_000_000_000 + MODEL_CACHE_TTL_MS + 1
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_refresh_keeps_previous_remote_models_with_short_retry_ttl() {
        let previous = CachedProviderModels {
            provider: "bailian".into(),
            name: "阿里百炼".into(),
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".into(),
            key_env: "DASHSCOPE_API_KEY".into(),
            models: vec![DiscoveredModel {
                id: "qwen-vl-max".into(),
                model_type: "vision".into(),
                call_method: "chat_completions".into(),
                confidence: 93,
                reason: "缓存".into(),
                capabilities: vec!["vision".into()],
                input_modalities: vec![ModelModality::Image],
                output_modalities: vec![ModelModality::Text],
                capability_edges: vec!["image->text".into()],
                needs_review: false,
                source: "remote".into(),
            }],
            error: None,
            fetched_at: 1_760_000_000_000,
            last_attempt_at: 1_760_000_000_000,
        };
        let failed = ProviderDiscovery {
            provider: "bailian".into(),
            name: "阿里百炼".into(),
            base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1".into(),
            key_env: "DASHSCOPE_API_KEY".into(),
            key_present: true,
            key_hint: Some("sk-s****".into()),
            models: preset_models_for("bailian").unwrap(),
            error: Some("获取模型列表超时".into()),
            fetched_at: 1_760_086_400_000,
        };

        let merged = cache_entry_after_discovery(Some(&previous), &failed);
        assert_eq!(merged.models, previous.models);
        assert_eq!(merged.error.as_deref(), Some("获取模型列表超时"));
        assert_eq!(merged.fetched_at, previous.fetched_at);
        assert_eq!(merged.last_attempt_at, failed.fetched_at);
        assert!(provider_models_cache_fresh(
            &merged,
            failed.fetched_at + 1_000
        ));
        assert!(!provider_models_cache_fresh(
            &merged,
            failed.fetched_at + MODEL_CACHE_ERROR_TTL_MS + 1
        ));
    }

    #[test]
    fn corrupt_or_missing_cache_is_ignored() {
        let dir =
            std::env::temp_dir().join(format!("sdw-provider-cache-bad-{}", uuid::Uuid::new_v4()));
        let path = provider_model_cache_path(&dir);
        assert!(load_provider_model_cache(&path).providers.is_empty());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"{not-json").unwrap();
        assert!(load_provider_model_cache(&path).providers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn discovered_for_test(provider: &ProviderDefinition, id: &str) -> DiscoveredModel {
        let classified = classify_model(
            provider.id,
            id,
            &ModelHints {
                declared_type: None,
                modalities: None,
                capabilities: None,
                owned_by: None,
            },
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
            source: "remote".into(),
        }
    }
}
