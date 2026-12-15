//! Agent 工具面：schema + 注册表 + 执行。
//!
//! 这里只暴露安全、可解释的操作：读工程/素材/作业/时间轴/配置，创建工程和作业，
//! 编译提示词。归档/删除/审阅/花费确认不暴露给 Agent。

use std::str::FromStr;
use std::sync::Arc;

use serde_json::{json, Value};
use thiserror::Error;

use sdw_app::asset::AssetService;
use sdw_app::config::ConfigService;
use sdw_app::job::{JobService, NewJob};
use sdw_app::ports::ToolExecutor;
use sdw_app::project::{NewProject, ProjectService};
use sdw_app::prompt::PromptService;
use sdw_app::timeline::TimelineService;
use sdw_domain::agent::ToolSpec;
use sdw_domain::ids::{BranchId, ProjectId};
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
    assets: Arc<AssetService>,
    jobs: Arc<JobService>,
    prompts: Arc<PromptService>,
    timelines: Arc<TimelineService>,
    config: Arc<ConfigService>,
}

impl ToolRegistry {
    pub fn new(
        projects: Arc<ProjectService>,
        assets: Arc<AssetService>,
        jobs: Arc<JobService>,
        prompts: Arc<PromptService>,
        timelines: Arc<TimelineService>,
        config: Arc<ConfigService>,
    ) -> Self {
        Self {
            projects,
            assets,
            jobs,
            prompts,
            timelines,
            config,
        }
    }

    pub fn execute(&self, name: &str, args: &Value) -> Result<Value, ToolError> {
        match name {
            "project_list" => {
                let limit = limit(args, 50)?;
                let page = self.projects.list(limit, None).map_err(failed)?;
                Ok(json!({
                    "projects": page.items,
                    "next_cursor": page.next_cursor
                }))
            }
            "project_create" => {
                let name = required_str(args, "name")?;
                let root_path = required_str(args, "root_path")?;
                let project = self
                    .projects
                    .create(NewProject {
                        name: name.to_string(),
                        root_path: root_path.to_string(),
                    })
                    .map_err(failed)?;
                Ok(json!({ "project": project }))
            }
            "asset_list" => {
                let project_id = project_id(args)?;
                let limit = limit(args, 50)?;
                let page = self
                    .assets
                    .list_by_project(project_id, limit, None)
                    .map_err(failed)?;
                Ok(json!({
                    "assets": page.items,
                    "next_cursor": page.next_cursor
                }))
            }
            "job_list" => {
                let project_id = project_id(args)?;
                let limit = limit(args, 50)?;
                let page = self
                    .jobs
                    .list(Some(project_id), limit, None)
                    .map_err(failed)?;
                Ok(json!({
                    "jobs": page.items,
                    "next_cursor": page.next_cursor
                }))
            }
            "job_create" => {
                let project_id = project_id(args)?;
                let kind = required_str(args, "kind")?;
                let kind =
                    JobKind::parse(kind).map_err(|e| ToolError::InvalidArgs(e.to_string()))?;
                let prompt = required_str(args, "prompt")?;
                let job = self
                    .jobs
                    .create(NewJob {
                        project_id,
                        kind,
                        input: json!({ "prompt": prompt }),
                    })
                    .map_err(failed)?;
                Ok(json!({ "job": job }))
            }
            "prompt_compile" => {
                let request: PromptRequest = serde_json::from_value(
                    args.get("request")
                        .cloned()
                        .ok_or_else(|| ToolError::InvalidArgs("缺少 request".into()))?,
                )
                .map_err(|e| ToolError::InvalidArgs(e.to_string()))?;
                let plan = self.prompts.compile(&request).map_err(failed)?;
                Ok(serde_json::to_value(plan).unwrap_or(Value::Null))
            }
            "timeline_get" => {
                let project_id = project_id(args)?;
                let branch_id = optional_branch_id(args)?;
                let record = match branch_id {
                    Some(branch_id) => self.timelines.get_branch(project_id, branch_id),
                    None => self.timelines.get(project_id),
                }
                .map_err(failed)?;
                Ok(json!({
                    "project_id": record.project_id,
                    "branch_id": record.branch_id,
                    "doc": record.doc,
                    "revision": record.revision,
                    "updated_at": record.updated_at
                }))
            }
            "config_resolve" => {
                let kind = required_str(args, "kind")?;
                let name = required_str(args, "name")?;
                let project_id = optional_project_id(args)?;
                let resolved = self
                    .config
                    .resolve(kind, name, project_id)
                    .map_err(failed)?;
                match resolved {
                    Some(value) => Ok(json!({
                        "value": value.value,
                        "sources": value.sources
                    })),
                    None => Ok(json!({ "value": null, "sources": [] })),
                }
            }
            other => Err(ToolError::Unknown(other.to_string())),
        }
    }
}

impl ToolExecutor for ToolRegistry {
    fn specs(&self) -> Vec<ToolSpec> {
        static_specs()
    }

    fn execute(&self, name: &str, arguments: &Value) -> Result<Value, String> {
        ToolRegistry::execute(self, name, arguments).map_err(|e| e.to_string())
    }
}

fn static_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "project_list".into(),
            description: "列出工程".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                }
            }),
        },
        ToolSpec {
            name: "project_create".into(),
            description: "创建工程".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "root_path": { "type": "string" }
                },
                "required": ["name", "root_path"]
            }),
        },
        ToolSpec {
            name: "asset_list".into(),
            description: "列出工程素材".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                },
                "required": ["project_id"]
            }),
        },
        ToolSpec {
            name: "job_list".into(),
            description: "列出工程作业".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                },
                "required": ["project_id"]
            }),
        },
        ToolSpec {
            name: "job_create".into(),
            description: "创建作业；kind 支持 text/image/video/audio/other".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "kind": { "type": "string", "enum": ["text", "image", "video", "audio", "other"] },
                    "prompt": { "type": "string" }
                },
                "required": ["project_id", "kind", "prompt"]
            }),
        },
        ToolSpec {
            name: "prompt_compile".into(),
            description: "编译提示词，返回 positive/negative/sections".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "request": { "type": "object" }
                },
                "required": ["request"]
            }),
        },
        ToolSpec {
            name: "timeline_get".into(),
            description: "读取工程时间轴（默认当前分支）".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "project_id": { "type": "string" },
                    "branch_id": { "type": "string" }
                },
                "required": ["project_id"]
            }),
        },
        ToolSpec {
            name: "config_resolve".into(),
            description: "读取合并后的配置（默认→全局→工程）".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "kind": { "type": "string" },
                    "name": { "type": "string" },
                    "project_id": { "type": "string" }
                },
                "required": ["kind", "name"]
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

fn limit(args: &Value, default: usize) -> Result<usize, ToolError> {
    let value = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(default as u64);
    Ok(value.clamp(1, 200) as usize)
}

fn project_id(args: &Value) -> Result<ProjectId, ToolError> {
    let raw = required_str(args, "project_id")?;
    ProjectId::from_str(raw).map_err(|e| ToolError::InvalidArgs(format!("project_id: {e}")))
}

fn optional_branch_id(args: &Value) -> Result<Option<BranchId>, ToolError> {
    match args.get("branch_id").and_then(Value::as_str) {
        Some(raw) if !raw.trim().is_empty() => BranchId::from_str(raw)
            .map(Some)
            .map_err(|e| ToolError::InvalidArgs(format!("branch_id: {e}"))),
        _ => Ok(None),
    }
}

fn optional_project_id(args: &Value) -> Result<Option<ProjectId>, ToolError> {
    match args.get("project_id").and_then(Value::as_str) {
        Some(raw) if !raw.trim().is_empty() => ProjectId::from_str(raw)
            .map(Some)
            .map_err(|e| ToolError::InvalidArgs(format!("project_id: {e}"))),
        _ => Ok(None),
    }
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
    }

    #[test]
    fn missing_arguments_are_reported_as_invalid() {
        assert!(matches!(
            project_id(&json!({})),
            Err(ToolError::InvalidArgs(_))
        ));
        assert!(matches!(
            optional_project_id(&json!({"project_id": "not-a-uuid"})),
            Err(ToolError::InvalidArgs(_))
        ));
        assert!(matches!(
            optional_branch_id(&json!({"branch_id": "not-a-uuid"})),
            Err(ToolError::InvalidArgs(_))
        ));
        assert!(optional_branch_id(&json!({})).unwrap().is_none());
        assert_eq!(limit(&json!({"limit": 999}), 50).unwrap(), 200);
    }
}
