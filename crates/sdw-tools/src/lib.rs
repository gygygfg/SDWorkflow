//! Agent 工具面：schema + 注册表 + 执行。
//!
//! 默认只保留少量受控动作：工程内只读 SQL、Python 脚本、创建作业、编译提示词与
//! 合并配置。普通数据读取交给 `db_query`，计算和文本处理交给 `python_run`。
//! 归档/删除/审阅/花费确认不暴露给 Agent。

mod python;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value};
use thiserror::Error;

use sdw_app::config::ConfigService;
use sdw_app::job::{JobService, NewJob};
use sdw_app::ports::{ReadOnlySql, ToolExecutor};
use sdw_app::project::ProjectService;
use sdw_app::prompt::PromptService;
use sdw_app::AppError;
use sdw_domain::agent::ToolSpec;
use sdw_domain::config::ConfigScope;
use sdw_domain::ids::ProjectId;
use sdw_domain::job::JobKind;
use sdw_domain::prompt::PromptRequest;

#[derive(Debug, Error)]
pub enum ToolError {
    #[error("未知工具: {0}")]
    Unknown(String),

    #[error("参数不合法: {0}")]
    InvalidArgs(String),

    #[error("{0}")]
    Failed(String),
}

pub struct ToolRegistry {
    projects: Arc<ProjectService>,
    jobs: Arc<JobService>,
    prompts: Arc<PromptService>,
    config: Arc<ConfigService>,
    sql: Arc<dyn ReadOnlySql>,
}

impl ToolRegistry {
    pub fn new(
        projects: Arc<ProjectService>,
        jobs: Arc<JobService>,
        prompts: Arc<PromptService>,
        config: Arc<ConfigService>,
        sql: Arc<dyn ReadOnlySql>,
    ) -> Self {
        Self {
            projects,
            jobs,
            prompts,
            config,
            sql,
        }
    }

    pub fn execute(
        &self,
        project_id: &ProjectId,
        name: &str,
        args: &Value,
    ) -> Result<Value, ToolError> {
        match name {
            "job_create" => {
                reject_explicit_project_arg(args)?;
                let kind = required_str(args, "kind")?;
                let kind =
                    JobKind::parse(kind).map_err(|e| ToolError::InvalidArgs(e.to_string()))?;
                let prompt = required_str(args, "prompt")?;
                let mut input = json!({ "prompt": prompt });
                if let Some(auto) = args.get("ai_refine").and_then(Value::as_bool) {
                    input["ai_refine"] = json!(auto);
                }
                if let Some(rounds) = args.get("refine_rounds").and_then(Value::as_u64) {
                    input["ai_refine_rounds"] = json!(rounds.clamp(1, 3));
                }
                let job = self
                    .jobs
                    .create(NewJob {
                        project_id: *project_id,
                        kind,
                        input,
                    })
                    .map_err(failed)?;
                Ok(json!({ "job": job }))
            }
            "prompt_compile" => {
                reject_explicit_project_arg(args)?;
                let mut request: PromptRequest = serde_json::from_value(
                    args.get("request")
                        .cloned()
                        .ok_or_else(|| ToolError::InvalidArgs("缺少 request".into()))?,
                )
                .map_err(|e| ToolError::InvalidArgs(e.to_string()))?;
                let project = self.projects.get(*project_id).map_err(failed)?;
                request.project = Some(project.creative);
                let plan = self.prompts.compile(&request).map_err(failed)?;
                Ok(serde_json::to_value(plan).unwrap_or(Value::Null))
            }
            "config_resolve" => {
                reject_explicit_project_arg(args)?;
                let kind = required_str(args, "kind")?;
                let name = required_str(args, "name")?;
                let resolved = self
                    .config
                    .resolve(kind, name, Some(*project_id))
                    .map_err(failed)?;
                match resolved {
                    Some(value) => Ok(json!({
                        "value": value.value,
                        "sources": value.sources
                    })),
                    None => Ok(json!({ "value": null, "sources": [] })),
                }
            }
            "model_config_set" => self.set_model_config(project_id, args),
            "db_query" => {
                let sql = required_str(args, "sql")?;
                let max_rows = max_rows(args)?;
                let result = self
                    .sql
                    .query_for_project(project_id, sql, max_rows)
                    .map_err(ToolError::Failed)?;
                Ok(json!({
                    "columns": result.columns,
                    "rows": result.rows,
                    "row_count": result.rows.len(),
                    "truncated": result.truncated,
                    "elapsed_ms": result.elapsed_ms
                }))
            }
            "python_run" => {
                let code = required_str(args, "code")?;
                let timeout_ms = timeout_ms(args)?;
                let result = python::run_python(code, Duration::from_millis(timeout_ms))
                    .map_err(ToolError::Failed)?;
                serde_json::to_value(result).map_err(|error| ToolError::Failed(error.to_string()))
            }
            "ui_guide" => {
                let guide = ui_guide_script(args)?;
                Ok(json!({ "guide": guide }))
            }
            other => Err(ToolError::Unknown(other.to_string())),
        }
    }

    fn set_model_config(&self, project_id: &ProjectId, args: &Value) -> Result<Value, ToolError> {
        let object = args
            .as_object()
            .ok_or_else(|| ToolError::InvalidArgs("参数必须是 JSON 对象".into()))?;
        reject_secret_model_fields(args, "$")?;

        let role = required_str(args, "role")?;
        if !MODEL_ROLES.contains(&role) {
            return Err(ToolError::InvalidArgs(format!(
                "role 不支持: {role}；可选 {}",
                MODEL_ROLES.join("/")
            )));
        }

        const ALLOWED_FIELDS: &[&str] = &[
            "role",
            "provider",
            "base_url",
            "model",
            "timeout_secs",
            "enabled",
            "workflow",
            "workflow_ref",
            "call_method",
        ];
        if object.contains_key("scope") || object.contains_key("project_id") {
            return Err(ToolError::InvalidArgs(
                "model_config_set 自动作用于当前工程，不要传 scope 或 project_id".into(),
            ));
        }
        if let Some(unknown) = object
            .keys()
            .find(|key| !ALLOWED_FIELDS.contains(&key.as_str()))
        {
            return Err(ToolError::InvalidArgs(format!(
                "model_config_set 不支持字段 {unknown}"
            )));
        }

        let scope = ConfigScope::Project;
        let project_id = Some(*project_id);

        let mut patch = Map::new();
        for field in [
            "provider",
            "base_url",
            "model",
            "workflow_ref",
            "call_method",
        ] {
            if let Some(value) = object.get(field) {
                let Some(text) = value.as_str().map(str::trim) else {
                    return Err(ToolError::InvalidArgs(format!("{field} 必须是字符串")));
                };
                if text.is_empty() {
                    return Err(ToolError::InvalidArgs(format!("{field} 不能为空")));
                }
                patch.insert(field.to_string(), Value::String(text.to_string()));
            }
        }
        if let Some(value) = object.get("timeout_secs") {
            let seconds = value
                .as_u64()
                .filter(|seconds| (1..=3600).contains(seconds))
                .ok_or_else(|| {
                    ToolError::InvalidArgs("timeout_secs 必须是 1 到 3600 的整数".into())
                })?;
            patch.insert("timeout_secs".into(), Value::from(seconds));
        }
        if let Some(value) = object.get("enabled") {
            let enabled = value
                .as_bool()
                .ok_or_else(|| ToolError::InvalidArgs("enabled 必须是布尔值".into()))?;
            patch.insert("enabled".into(), Value::Bool(enabled));
        }
        if let Some(value) = object.get("workflow") {
            if !value.is_object() {
                return Err(ToolError::InvalidArgs("workflow 必须是 JSON 对象".into()));
            }
            patch.insert("workflow".into(), value.clone());
        }
        if patch.is_empty() {
            return Err(ToolError::InvalidArgs(
                "至少提供一个要修改的模型配置字段".into(),
            ));
        }

        let existing = match self.config.get("models", role, scope, project_id) {
            Ok(item) => item.value,
            Err(AppError::NotFound(_)) => Value::Object(Map::new()),
            Err(error) => return Err(failed(error)),
        };
        let mut value = existing.as_object().cloned().ok_or_else(|| {
            ToolError::Failed(format!("现有 models/{role} 配置不是对象，无法安全修改"))
        })?;
        value.extend(patch);
        let item = self
            .config
            .set("models", role, scope, project_id, Value::Object(value))
            .map_err(failed)?;
        let visible = sanitize_agent_model_config(&item.value);
        let row_id = match (scope, project_id) {
            (ConfigScope::Project, Some(_)) => format!("project:{role}"),
            _ => format!("{}:{role}", scope.as_str()),
        };

        Ok(json!({
            "role": role,
            "scope": scope.as_str(),
            "value": visible,
            "sql_table": "model_config",
            "sql_row_id": row_id
        }))
    }
}

impl ToolExecutor for ToolRegistry {
    fn specs(&self) -> Vec<ToolSpec> {
        static_specs()
    }

    fn execute(
        &self,
        project_id: &ProjectId,
        name: &str,
        arguments: &Value,
    ) -> Result<Value, String> {
        ToolRegistry::execute(self, project_id, name, arguments).map_err(|e| e.to_string())
    }
}

fn static_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "job_create".into(),
            description: "在当前工程内创建并排队作业（不代表已生成完成）；kind 支持 text/image/video/audio/other。图片/视频作业会自动引用当前工程设定并在执行前做多轮提示词细化（可用 ai_refine/refine_rounds 控制）。不要传 project_id。".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "kind": { "type": "string", "enum": ["text", "image", "video", "audio", "other"] },
                    "prompt": { "type": "string" },
                    "ai_refine": { "type": "boolean", "description": "是否在生成前让文本模型循环细化提示词；默认开启（局部重绘默认关闭）" },
                    "refine_rounds": { "type": "integer", "minimum": 1, "maximum": 3, "default": 2 }
                },
                "required": ["kind", "prompt"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "prompt_compile".into(),
            description: "编译提示词，返回 positive/negative/sections；自动注入当前工程创作设定、角色与风格信息。不要传 project_id。".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "request": { "type": "object" }
                },
                "required": ["request"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "config_resolve".into(),
            description: "读取当前工程合并后的配置（默认→全局→当前工程）。不要传 project_id。".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "kind": { "type": "string" },
                    "name": { "type": "string" }
                },
                "required": ["kind", "name"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "model_config_set".into(),
            description: "修改当前工程内某个模型角色的路由配置（text/image/video/vision/asr/audio），写入统一配置并同步到只读 SQL 镜像表 model_config。可配置 provider/base_url/model/timeout_secs/enabled/workflow/workflow_ref/call_method；不接受或回显任何 API Key 字段，已有环境变量名会保留。不要传 scope 或 project_id。".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "role": { "type": "string", "enum": ["text", "image", "video", "vision", "asr", "audio"] },
                    "provider": { "type": "string" },
                    "base_url": { "type": "string" },
                    "model": { "type": "string" },
                    "timeout_secs": { "type": "integer", "minimum": 1, "maximum": 3600 },
                    "enabled": { "type": "boolean", "description": "false 禁用，true 启用；未显式配置时自动启用" },
                    "workflow": { "type": "object", "description": "ComfyUI 工作流 JSON" },
                    "workflow_ref": { "type": "string" },
                    "call_method": { "type": "string" }
                },
                "required": ["role"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "db_query".into(),
            description: "执行当前工程范围内的只读 SQLite 查询。可用表：branch、asset、asset_label、job、timeline、review_note、workflow、workflow_run、character_card、resource_card、blockout_scene、model_config、project_export、project_pack、cost_usage、episode。所有表已自动过滤到当前工程并隐藏 project_id；model_config 只含当前工程覆盖项与 key_env 环境变量名，不含密钥明文。只允许单条 SELECT/WITH，禁止写入、DDL、PRAGMA、多语句和危险函数；工程表、全局配置、设备、跨工程数据和 sqlite_master 不可读。".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "sql": { "type": "string", "description": "单条只读 SELECT 或 WITH 查询" },
                    "max_rows": { "type": "integer", "minimum": 1, "maximum": 500, "default": 100 }
                },
                "required": ["sql"]
            }),
        },
        ToolSpec {
            name: "python_run".into(),
            description: "运行一段 Python 3 脚本，用于数据计算、JSON/文本处理和分析。脚本在临时目录执行，不继承应用密钥环境变量，默认 8 秒超时、stdout/stderr 各 32KB 上限。这是受控执行，不是完整 OS 沙箱。".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "code": { "type": "string", "description": "Python 3 脚本正文" },
                    "timeout_ms": { "type": "integer", "minimum": 1000, "maximum": 15000, "default": 8000 }
                },
                "required": ["code"]
            }),
        },
        ToolSpec {
            name: "ui_guide".into(),
            description: "编写界面引导脚本：按步骤高亮界面组件、在旁边显示操作文字，并等待用户点击/输入/手动继续。用户可随时退出引导。用于手把手教用户完成操作，不会自动点击界面。".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "引导标题（最多 100 字）" },
                    "intro": { "type": "string", "description": "开始前的说明（最多 1000 字）" },
                    "steps": {
                        "type": "array",
                        "minItems": 1,
                        "maxItems": 20,
                        "items": {
                            "type": "object",
                            "properties": {
                                "selector": { "type": "string", "description": "目标组件：可直接写 data-guide-id/data-testid 的值（如 new-project-name、editor-generate、tab-config），或 CSS 选择器（如 #new-project-name）" },
                                "instruction": { "type": "string", "description": "高亮旁边显示的操作引导文字" },
                                "wait_for": { "type": "string", "enum": ["click", "input", "change", "dblclick", "hover", "manual"], "default": "click", "description": "等待用户执行的动作；manual 表示等用户点「下一步」" },
                                "placement": { "type": "string", "enum": ["auto", "top", "bottom", "left", "right"], "default": "auto" },
                                "timeout_ms": { "type": "integer", "minimum": 0, "maximum": 600000, "default": 0 }
                            },
                            "required": ["selector", "instruction"]
                        }
                    }
                },
                "required": ["steps"]
            }),
        },
    ]
}

fn failed(error: impl std::fmt::Display) -> ToolError {
    ToolError::Failed(error.to_string())
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, ToolError> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ToolError::InvalidArgs(format!("缺少 {key}")))
}

const MODEL_ROLES: &[&str] = &["text", "image", "video", "vision", "asr", "audio"];

fn is_secret_model_field(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "api_key",
        "apikey",
        "secret",
        "token",
        "password",
        "cookie",
        "credential",
        "authorization",
        "private_key",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn reject_secret_model_fields(value: &Value, path: &str) -> Result<(), ToolError> {
    match value {
        Value::Object(object) => {
            for (key, item) in object {
                let child = format!("{path}.{key}");
                if is_secret_model_field(key) {
                    return Err(ToolError::InvalidArgs(format!(
                        "模型配置工具不能接收密钥字段 {child}；密钥只能由用户在配置文件或环境变量中设置"
                    )));
                }
                reject_secret_model_fields(item, &child)?;
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                reject_secret_model_fields(item, &format!("{path}[{index}]"))?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn sanitize_agent_model_config(value: &Value) -> Value {
    match value {
        Value::Object(object) => Value::Object(
            object
                .iter()
                .filter(|(key, _)| {
                    matches!(key.as_str(), "api_key_env" | "key_env") || !is_secret_model_field(key)
                })
                .map(|(key, item)| (key.clone(), sanitize_agent_model_config(item)))
                .collect(),
        ),
        Value::Array(items) => {
            Value::Array(items.iter().map(sanitize_agent_model_config).collect())
        }
        other => other.clone(),
    }
}

fn max_rows(args: &Value) -> Result<usize, ToolError> {
    let value = args.get("max_rows").and_then(Value::as_u64).unwrap_or(100);
    Ok(value.clamp(1, 500) as usize)
}

fn timeout_ms(args: &Value) -> Result<u64, ToolError> {
    let value = args
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(8_000);
    Ok(value.clamp(1_000, 15_000))
}

fn reject_explicit_project_arg(args: &Value) -> Result<(), ToolError> {
    if args.get("project_id").is_some() {
        return Err(ToolError::InvalidArgs(
            "工程由用户管理；工具自动作用于当前工程，不要传 project_id".into(),
        ));
    }
    Ok(())
}

static GUIDE_SEQ: AtomicU64 = AtomicU64::new(1);

fn ui_guide_script(args: &Value) -> Result<Value, ToolError> {
    let title = args
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .unwrap_or("界面操作引导");
    if title.chars().count() > 100 {
        return Err(ToolError::InvalidArgs("引导标题最多 100 字".into()));
    }
    let intro = args
        .get("intro")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    if intro.chars().count() > 1000 {
        return Err(ToolError::InvalidArgs("引导说明最多 1000 字".into()));
    }
    let raw_steps = args
        .get("steps")
        .and_then(Value::as_array)
        .ok_or_else(|| ToolError::InvalidArgs("缺少 steps 数组".into()))?;
    if raw_steps.is_empty() || raw_steps.len() > 20 {
        return Err(ToolError::InvalidArgs("steps 需要 1–20 个步骤".into()));
    }
    let mut steps = Vec::with_capacity(raw_steps.len());
    for (index, step) in raw_steps.iter().enumerate() {
        if !step.is_object() {
            return Err(ToolError::InvalidArgs(format!(
                "第 {} 步必须是对象",
                index + 1
            )));
        }
        let selector = step
            .get("selector")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| ToolError::InvalidArgs(format!("第 {} 步缺少 selector", index + 1)))?;
        if selector.chars().count() > 300 || selector.chars().any(char::is_control) {
            return Err(ToolError::InvalidArgs(format!(
                "第 {} 步 selector 不合法",
                index + 1
            )));
        }
        let instruction = step
            .get("instruction")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| {
                ToolError::InvalidArgs(format!("第 {} 步缺少 instruction", index + 1))
            })?;
        if instruction.chars().count() > 1000 {
            return Err(ToolError::InvalidArgs(format!(
                "第 {} 步引导文字最多 1000 字",
                index + 1
            )));
        }
        let wait_for = step
            .get("wait_for")
            .and_then(Value::as_str)
            .unwrap_or("click");
        if !matches!(
            wait_for,
            "click" | "input" | "change" | "dblclick" | "hover" | "manual"
        ) {
            return Err(ToolError::InvalidArgs(format!(
                "第 {} 步 wait_for 不支持: {wait_for}",
                index + 1
            )));
        }
        let placement = step
            .get("placement")
            .and_then(Value::as_str)
            .unwrap_or("auto");
        if !matches!(placement, "auto" | "top" | "bottom" | "left" | "right") {
            return Err(ToolError::InvalidArgs(format!(
                "第 {} 步 placement 不支持: {placement}",
                index + 1
            )));
        }
        let timeout_ms = step
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(600_000);
        steps.push(json!({
            "index": index,
            "selector": selector,
            "instruction": instruction,
            "wait_for": wait_for,
            "placement": placement,
            "timeout_ms": timeout_ms,
        }));
    }
    let seq = GUIDE_SEQ.fetch_add(1, Ordering::Relaxed);
    Ok(json!({
        "id": format!("guide-{}-{seq}", sdw_domain::time::now_ms()),
        "title": title,
        "intro": intro,
        "steps": steps,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn specs_are_unique_and_have_object_parameters() {
        let specs = static_specs();
        let mut seen = HashSet::new();
        for spec in specs {
            assert!(seen.insert(spec.name.clone()), "重复工具 {}", spec.name);
            assert_eq!(spec.parameters["type"], "object");
            assert!(!spec.description.trim().is_empty());
        }
        assert!(!seen.contains("project_create"));
        for spec in static_specs() {
            let exposes_project_id = spec
                .parameters
                .get("properties")
                .and_then(Value::as_object)
                .is_some_and(|properties| properties.contains_key("project_id"));
            assert!(!exposes_project_id, "{} 不应暴露 project_id", spec.name);
        }
    }

    #[test]
    fn missing_arguments_are_reported_as_invalid() {
        assert!(matches!(
            required_str(&json!({}), "kind"),
            Err(ToolError::InvalidArgs(_))
        ));
        assert!(matches!(
            reject_explicit_project_arg(&json!({"project_id": "not-a-uuid"})),
            Err(ToolError::InvalidArgs(_))
        ));
        assert_eq!(max_rows(&json!({"max_rows": 999})).unwrap(), 500);
        assert_eq!(timeout_ms(&json!({"timeout_ms": 99})).unwrap(), 1_000);
    }

    #[test]
    fn ui_guide_validates_and_normalizes_steps() {
        let guide = ui_guide_script(&json!({
            "title": "新建工程",
            "steps": [
                {"selector": "new-project-name", "instruction": "填写工程名"},
                {"selector": "#new-project-submit", "instruction": "点击创建", "wait_for": "manual", "timeout_ms": 999999}
            ]
        }))
        .unwrap();
        assert_eq!(guide["title"], "新建工程");
        assert_eq!(guide["steps"][0]["wait_for"], "click");
        assert_eq!(guide["steps"][1]["timeout_ms"], 600000);
        assert!(guide["id"].as_str().unwrap().starts_with("guide-"));

        assert!(ui_guide_script(&json!({"steps": []})).is_err());
        assert!(ui_guide_script(&json!({
            "steps": [{"selector": "x", "instruction": "y", "wait_for": "dance"}]
        }))
        .is_err());
    }

    #[test]
    fn model_config_tool_rejects_keys_and_keeps_env_names_outside_secret_values() {
        let secret = json!({
            "role": "text",
            "api_key": "sk-plaintext",
            "workflow": {"api_key": "sk-nested"}
        });
        let error = reject_secret_model_fields(&secret, "$").unwrap_err();
        assert!(error.to_string().contains("api_key"));

        let sanitized = sanitize_agent_model_config(&json!({
            "provider": "ark",
            "model": "doubao",
            "api_key": "sk-plaintext",
            "api_key_env": "ARK_API_KEY"
        }));
        assert_eq!(sanitized["provider"], "ark");
        assert_eq!(sanitized["api_key_env"], "ARK_API_KEY");
        assert!(sanitized.get("api_key").is_none());
    }
}
