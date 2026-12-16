//! 从统一配置解析模型路由。
//!
//! 只支持本地 OpenAI-compatible；provider/字段解析独立成纯函数，便于测试。

use std::sync::Arc;

use serde_json::Value;

use sdw_app::config::ConfigService;
use sdw_app::ports::{AgentRouteResolver, ModelRoute, ModelRouteResolver};
use sdw_domain::ids::ProjectId;
use sdw_domain::job::JobKind;

use crate::provider_catalog::canonical_route_provider;

pub struct ConfigRouteResolver {
    config: Arc<ConfigService>,
}

impl ConfigRouteResolver {
    pub fn new(config: Arc<ConfigService>) -> Self {
        Self { config }
    }
}

impl ModelRouteResolver for ConfigRouteResolver {
    fn resolve(&self, project_id: ProjectId, kind: JobKind) -> Result<Option<ModelRoute>, String> {
        let name = match kind {
            JobKind::Text => "text",
            JobKind::Image => "image",
            JobKind::Video => "video",
            JobKind::Audio => "audio",
            JobKind::Asr => "asr",
            JobKind::Vision => "vision",
            _ => return Ok(None),
        };
        let Some(resolved) = self
            .config
            .resolve("models", name, Some(project_id))
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        parse_route(&resolved.value)
    }
}

impl AgentRouteResolver for ConfigRouteResolver {
    fn resolve_text(&self, project_id: Option<ProjectId>) -> Result<Option<ModelRoute>, String> {
        let Some(resolved) = self
            .config
            .resolve("models", "text", project_id)
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        parse_route(&resolved.value)
    }
}

pub fn parse_route(value: &Value) -> Result<Option<ModelRoute>, String> {
    let Some(object) = value.as_object() else {
        return Err("模型配置必须是对象".into());
    };
    let enabled = object
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !enabled {
        return Ok(None);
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
        assert!(parse_route(&json!({})).unwrap().is_none());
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
}
