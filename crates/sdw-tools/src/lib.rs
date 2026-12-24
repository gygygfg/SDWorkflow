//! Agent 工具面：schema + 注册表 + 执行。
//!
//! 默认只保留少量受控动作：工作区读写/Shell、数据库副本、作业编排与 Python 脚本。
//! 数据库写入先落在隔离副本，合并前逐表校验并强制绑定当前作用域。
//! 归档/删除/审阅/花费确认不暴露给 Agent。

mod python;
mod shell;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};
use thiserror::Error;

use sdw_app::config::ConfigService;
use sdw_app::job::{JobService, NewJob};
use sdw_app::ports::{AgentDatabase, ToolExecutor};
use sdw_app::project::ProjectService;
use sdw_app::prompt::PromptService;
use sdw_app::workspace::ProjectWorkspace;
use sdw_domain::agent::ToolSpec;
use sdw_domain::ids::{JobId, ProjectId};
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

struct DatabaseCopy {
    workspace: PathBuf,
    mirror: PathBuf,
    baseline: PathBuf,
}

impl Drop for DatabaseCopy {
    fn drop(&mut self) {
        cleanup_sqlite(&self.mirror);
        cleanup_sqlite(&self.baseline);
    }
}

pub struct ToolRegistry {
    projects: Arc<ProjectService>,
    jobs: Arc<JobService>,
    prompts: Arc<PromptService>,
    config: Arc<ConfigService>,
    database: Arc<dyn AgentDatabase>,
    home: PathBuf,
}

static DB_OPERATION_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_operation_id() -> String {
    let seq = DB_OPERATION_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{}-{nanos}-{seq}", std::process::id())
}

fn cleanup_sqlite(path: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let target = if suffix.is_empty() {
            path.to_path_buf()
        } else {
            path.with_file_name(format!(
                "{}{suffix}",
                path.file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("agent.sqlite")
            ))
        };
        let _ = fs::remove_file(target);
    }
}

fn parse_filters(value: Option<&Value>) -> Result<BTreeMap<String, Value>, ToolError> {
    let Some(value) = value else {
        return Ok(BTreeMap::new());
    };
    if value.is_null() {
        return Ok(BTreeMap::new());
    }
    let object = value
        .as_object()
        .ok_or_else(|| ToolError::InvalidArgs("filters 必须是 JSON 对象".into()))?;
    let mut filters = BTreeMap::new();
    for (column, item) in object {
        if item.is_array() || item.is_object() {
            return Err(ToolError::InvalidArgs(format!(
                "filters.{column} 只支持字符串、数字、布尔值或 null"
            )));
        }
        filters.insert(column.clone(), item.clone());
    }
    Ok(filters)
}

impl ToolRegistry {
    pub fn new(
        projects: Arc<ProjectService>,
        jobs: Arc<JobService>,
        prompts: Arc<PromptService>,
        config: Arc<ConfigService>,
        database: Arc<dyn AgentDatabase>,
        home: &Path,
    ) -> Self {
        Self {
            projects,
            jobs,
            prompts,
            config,
            database,
            home: home.to_path_buf(),
        }
    }

    pub fn execute(
        &self,
        project_id: &ProjectId,
        name: &str,
        args: &Value,
    ) -> Result<Value, ToolError> {
        match name {
            "workspace" => self.execute_workspace(project_id, args),
            "job" => self.execute_job(project_id, args),
            "python_run" => self.run_python(project_id, args),
            "ui_guide" => {
                let guide = ui_guide_script(args)?;
                Ok(json!({ "guide": guide }))
            }
            other => Err(ToolError::Unknown(other.to_string())),
        }
    }

    fn execute_workspace(&self, project_id: &ProjectId, args: &Value) -> Result<Value, ToolError> {
        reject_explicit_project_arg(args)?;
        match required_str(args, "action")? {
            "list" => {
                let workspace = self.workspace(project_id)?;
                workspace_list(&workspace, args)
            }
            "read" => {
                let workspace = self.workspace(project_id)?;
                workspace_read(&workspace, args)
            }
            "write" => {
                let workspace = self.workspace(project_id)?;
                workspace_write(&workspace, args)
            }
            "shell" => self.run_shell(project_id, args),
            "query" => self.query_database(project_id, args),
            "config_resolve" => self.resolve_config(project_id, args),
            "model_config_set" => {
                let mut cleaned = args
                    .as_object()
                    .cloned()
                    .ok_or_else(|| ToolError::InvalidArgs("参数必须是 JSON 对象".into()))?;
                cleaned.remove("action");
                self.set_model_config(project_id, &Value::Object(cleaned))
            }
            other => Err(ToolError::InvalidArgs(format!(
                "workspace action 不支持: {other}；可选 list/read/write/shell/query/config_resolve/model_config_set"
            ))),
        }
    }

    fn execute_job(&self, project_id: &ProjectId, args: &Value) -> Result<Value, ToolError> {
        reject_explicit_project_arg(args)?;
        match required_str(args, "action")? {
            "create" => self.create_job(project_id, args),
            "compile" => self.compile_prompt(project_id, args),
            "update" => {
                let id = required_str(args, "job_id")?
                    .parse::<JobId>()
                    .map_err(|error| ToolError::InvalidArgs(format!("job_id 不合法: {error}")))?;
                let mut patch = args.get("input").cloned().unwrap_or_else(|| json!({}));
                let object = patch
                    .as_object_mut()
                    .ok_or_else(|| ToolError::InvalidArgs("input 必须是 JSON 对象".into()))?;
                if let Some(prompt) = args
                    .get("prompt")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|prompt| !prompt.is_empty())
                {
                    object.insert("prompt".into(), json!(prompt));
                }
                if object.is_empty() {
                    return Err(ToolError::InvalidArgs(
                        "更新作业至少需要 input 或 prompt".into(),
                    ));
                }
                let (job, previous) = self.jobs.revise(*project_id, id, patch).map_err(failed)?;
                Ok(json!({
                    "job": job,
                    "revision_of": id,
                    "previous_state": previous.state,
                    "queued": true
                }))
            }
            other => Err(ToolError::InvalidArgs(format!(
                "job action 不支持: {other}；可选 create/compile/update"
            ))),
        }
    }

    fn create_job(&self, project_id: &ProjectId, args: &Value) -> Result<Value, ToolError> {
        let kind = required_str(args, "kind")?;
        let kind = JobKind::parse(kind).map_err(|e| ToolError::InvalidArgs(e.to_string()))?;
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

    fn compile_prompt(&self, project_id: &ProjectId, args: &Value) -> Result<Value, ToolError> {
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

    fn resolve_config(&self, project_id: &ProjectId, args: &Value) -> Result<Value, ToolError> {
        let kind = required_str(args, "kind")?;
        let name = required_str(args, "name")?;
        let resolved = self
            .config
            .resolve(kind, name, Some(*project_id))
            .map_err(failed)?;
        match resolved {
            Some(value) => Ok(json!({
                "value": sanitize_agent_model_config(&value.value),
                "sources": value.sources
            })),
            None => Ok(json!({ "value": null, "sources": [] })),
        }
    }

    fn query_database(&self, project_id: &ProjectId, args: &Value) -> Result<Value, ToolError> {
        let table = required_str(args, "table")?;
        let columns = match args.get("columns") {
            None | Some(Value::Null) => None,
            Some(Value::Array(items)) => {
                let mut columns = Vec::with_capacity(items.len());
                for item in items {
                    let Some(column) = item.as_str() else {
                        return Err(ToolError::InvalidArgs("columns 必须是字符串数组".into()));
                    };
                    columns.push(column.to_string());
                }
                Some(columns)
            }
            _ => {
                return Err(ToolError::InvalidArgs("columns 必须是字符串数组".into()));
            }
        };
        let filters = parse_filters(args.get("filters"))?;
        let order_by = args
            .get("order_by")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let descending = args
            .get("descending")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let limit = max_rows(args)?;
        let copy = self.prepare_database_copy(project_id)?;
        let result = self
            .database
            .query_agent_database(
                &copy.mirror,
                &sdw_app::ports::AgentDatabaseQuery {
                    table: table.to_string(),
                    columns,
                    filters,
                    order_by: order_by.map(str::to_string),
                    descending,
                    limit,
                },
            )
            .map_err(ToolError::Failed)?;
        Ok(json!({
            "columns": result.columns,
            "rows": result.rows,
            "row_count": result.rows.len(),
            "truncated": result.truncated,
            "elapsed_ms": result.elapsed_ms
        }))
    }

    fn run_python(&self, project_id: &ProjectId, args: &Value) -> Result<Value, ToolError> {
        let code = required_str(args, "code")?;
        let timeout_ms = timeout_ms(args)?;
        let copy = self.prepare_database_copy(project_id)?;
        let database = copy
            .mirror
            .to_str()
            .ok_or_else(|| ToolError::Failed("数据库副本路径不是有效 UTF-8".into()))?
            .to_string();
        let result = python::run_python_in_workspace_with_env(
            code,
            Duration::from_millis(timeout_ms),
            &copy.workspace,
            &[("SDW_DATABASE", database.as_str())],
        )
        .map_err(ToolError::Failed)?;
        self.finish_database_run(project_id, &copy, result.ok, result)
    }

    fn run_shell(&self, project_id: &ProjectId, args: &Value) -> Result<Value, ToolError> {
        let command = required_str(args, "command")?;
        let timeout_ms = shell_timeout_ms(args);
        let copy = self.prepare_database_copy(project_id)?;
        let database = copy
            .mirror
            .to_str()
            .ok_or_else(|| ToolError::Failed("数据库副本路径不是有效 UTF-8".into()))?
            .to_string();
        let result = shell::run_shell_in_workspace(
            command,
            Duration::from_millis(timeout_ms),
            &copy.workspace,
            &[("SDW_DATABASE", database.as_str())],
        )
        .map_err(ToolError::Failed)?;
        self.finish_database_run(project_id, &copy, result.ok, result)
    }

    fn finish_database_run<T: serde::Serialize>(
        &self,
        project_id: &ProjectId,
        copy: &DatabaseCopy,
        succeeded: bool,
        result: T,
    ) -> Result<Value, ToolError> {
        let mut output =
            serde_json::to_value(result).map_err(|error| ToolError::Failed(error.to_string()))?;
        if !succeeded {
            output["database_merged"] = json!(false);
            output["database_message"] = json!("命令未成功结束，本次数据库修改未合并");
            return Ok(output);
        }
        let merged = self
            .database
            .merge_agent_database(project_id, &copy.mirror, &copy.baseline)
            .map_err(|error| {
                ToolError::Failed(format!("数据库修改未通过系统校验，已整批回滚：{error}"))
            })?;
        output["database_merged"] = json!(true);
        output["database_changes"] = json!({
            "rows": merged.changed_rows,
            "tables": merged.tables
        });
        Ok(output)
    }

    fn workspace(&self, project_id: &ProjectId) -> Result<ProjectWorkspace, ToolError> {
        ProjectWorkspace::open(&self.home, project_id).map_err(ToolError::Failed)
    }

    fn prepare_database_copy(&self, project_id: &ProjectId) -> Result<DatabaseCopy, ToolError> {
        let workspace = self.workspace(project_id)?;
        let database_dir = workspace.root().join("database");
        fs::create_dir_all(&database_dir)
            .map_err(|error| ToolError::Failed(format!("创建数据库副本目录失败：{error}")))?;
        let id = next_operation_id();
        let mirror = database_dir.join(format!("current-{id}.sqlite"));
        let baseline_dir = self
            .home
            .join("state")
            .join("agent-db-baselines")
            .join(project_id.as_str());
        fs::create_dir_all(&baseline_dir)
            .map_err(|error| ToolError::Failed(format!("创建数据库基线目录失败：{error}")))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&baseline_dir, fs::Permissions::from_mode(0o700));
        }
        let baseline = baseline_dir.join(format!("baseline-{id}.sqlite"));
        self.database
            .export_agent_database(project_id, &mirror)
            .map_err(ToolError::Failed)?;
        if let Err(error) = fs::copy(&mirror, &baseline) {
            cleanup_sqlite(&mirror);
            cleanup_sqlite(&baseline);
            return Err(ToolError::Failed(format!("保存数据库基线失败：{error}")));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&baseline, fs::Permissions::from_mode(0o600));
        }
        Ok(DatabaseCopy {
            workspace: workspace.root().to_path_buf(),
            mirror,
            baseline,
        })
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
                "模型配置自动作用于当前工作空间，不要显式传作用域字段".into(),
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

        let project_id = *project_id;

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

        let copy = self.prepare_database_copy(&project_id)?;
        self.database
            .set_agent_model_config(&copy.mirror, role, &Value::Object(patch))
            .map_err(ToolError::Failed)?;
        let merged = self
            .database
            .merge_agent_database(&project_id, &copy.mirror, &copy.baseline)
            .map_err(|error| {
                ToolError::Failed(format!("模型配置修改未通过系统校验，已整批回滚：{error}"))
            })?;
        let item = self
            .config
            .get(
                "models",
                role,
                sdw_domain::config::ConfigScope::Project,
                Some(project_id),
            )
            .map_err(failed)?;
        let visible = sanitize_agent_model_config(&item.value);

        Ok(json!({
            "role": role,
            "value": visible,
            "stored": true,
            "synced_table": "model_config",
            "database_merged": true,
            "database_changes": {
                "rows": merged.changed_rows,
                "tables": merged.tables
            }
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

    fn workspace_context(&self, project_id: &ProjectId) -> Option<String> {
        self.workspace(project_id)
            .ok()
            .map(|workspace| workspace.root().to_string_lossy().into_owned())
    }
}

fn static_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "workspace".into(),
            description: "当前工作空间的统一入口。action=query 用 table/columns/filters/order_by 做结构化读取，不接受 SQL；action=read/write/list 读写工作区文件；action=shell 在工作区运行受控 Shell；action=config_resolve 读取生效配置；action=model_config_set 修改模型路由。Shell 和 Python 会拿到一份隔离数据库副本，只有通过系统校验的改动才会合并。作用域由系统自动绑定。".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": [
                            "list",
                            "read",
                            "write",
                            "shell",
                            "query",
                            "config_resolve",
                            "model_config_set"
                        ]
                    },
                    "path": { "type": "string", "description": "list/read/write 使用的工作区相对路径" },
                    "content": { "type": "string", "description": "write 要写入的 UTF-8 文本" },
                    "command": { "type": "string", "description": "shell 要执行的命令，只能引用工作区相对路径" },
                    "timeout_ms": { "type": "integer", "minimum": 1000, "maximum": 30000, "default": 15000 },
                    "table": {
                        "type": "string",
                        "enum": [
                            "branch",
                            "asset",
                            "asset_label",
                            "job",
                            "timeline",
                            "review_note",
                            "workflow",
                            "workflow_run",
                            "character_card",
                            "blockout_scene",
                            "cost_usage",
                            "export",
                            "pack",
                            "resource_card",
                            "model_config",
                            "config_item",
                            "episode"
                        ]
                    },
                    "columns": { "type": "array", "items": { "type": "string" } },
                    "filters": { "type": "object" },
                    "order_by": { "type": "string" },
                    "descending": { "type": "boolean", "default": false },
                    "max_rows": { "type": "integer", "minimum": 1, "maximum": 500, "default": 100 },
                    "kind": { "type": "string" },
                    "name": { "type": "string" },
                    "role": { "type": "string", "enum": ["text", "image", "video", "vision", "asr", "audio"] },
                    "provider": { "type": "string" },
                    "base_url": { "type": "string" },
                    "model": { "type": "string" },
                    "timeout_secs": { "type": "integer", "minimum": 1, "maximum": 3600 },
                    "enabled": { "type": "boolean" },
                    "workflow": { "type": "object" },
                    "workflow_ref": { "type": "string" },
                    "call_method": { "type": "string" }
                },
                "required": ["action"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "job".into(),
            description: "作业统一入口。action=compile 编译提示词；action=create 创建并排队作业；action=update 修改指定作业并自动重新排队（运行中的旧执行会被取消，结果不会覆盖新版本）。图片/视频创建前会自动引用当前设定并细化提示词。作用域由系统自动绑定。".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["create", "compile", "update"] },
                    "kind": { "type": "string", "enum": ["text", "image", "video", "audio", "asr", "vision", "other"] },
                    "prompt": { "type": "string" },
                    "ai_refine": { "type": "boolean", "description": "是否在生成前让文本模型循环细化提示词；默认开启（局部重绘默认关闭）" },
                    "refine_rounds": { "type": "integer", "minimum": 1, "maximum": 3, "default": 2 },
                    "request": { "type": "object", "description": "compile 使用的 PromptRequest" },
                    "job_id": { "type": "string", "description": "update 要修改的作业 ID" },
                    "input": { "type": "object", "description": "update 时合并进原作业输入的对象" }
                },
                "required": ["action"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "python_run".into(),
            description: "在当前工作区运行 Python 3 脚本。当前目录、HOME、TMP 都在工作区，环境变量 SDW_DATABASE 指向本次数据库副本；脚本可以像普通 SQLite 文件一样读取和修改副本，系统会在脚本成功后校验并合并，不合规会返回原因并整批回滚。脚本留在 scripts/，产物写到 outputs/；不继承应用密钥，默认 8 秒、最长 15 秒。".into(),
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
                                "selector": { "type": "string", "description": "目标组件：可直接写 data-guide-id/data-testid 的值（如 editor-generate、tab-config），或 CSS 选择器（如 #editor-generate）" },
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

const WORKSPACE_TEXT_LIMIT: u64 = 512 * 1024;
const WORKSPACE_ENTRY_LIMIT: usize = 300;

fn workspace_list(workspace: &ProjectWorkspace, args: &Value) -> Result<Value, ToolError> {
    let relative = args
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .replace('\\', "/");
    let path = workspace
        .resolve(&relative, false)
        .map_err(ToolError::InvalidArgs)?;
    if !path.is_dir() {
        return Err(ToolError::InvalidArgs(format!(
            "工作区路径不是目录：{relative}"
        )));
    }
    let mut entries = fs::read_dir(&path)
        .map_err(|error| ToolError::Failed(format!("读取工作区目录失败：{error}")))?
        .filter_map(Result::ok)
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.file_name());
    let truncated = entries.len() > WORKSPACE_ENTRY_LIMIT;
    entries.truncate(WORKSPACE_ENTRY_LIMIT);
    let mut items = Vec::with_capacity(entries.len());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let file_type = entry.file_type().map_err(|error| {
            ToolError::Failed(format!("读取工作区条目类型失败（{name}）：{error}"))
        })?;
        let (kind, size) = if file_type.is_dir() {
            ("dir", None)
        } else if file_type.is_file() {
            ("file", entry.metadata().ok().map(|meta| meta.len()))
        } else if file_type.is_symlink() {
            ("symlink", None)
        } else {
            ("other", None)
        };
        items.push(json!({
            "name": name,
            "kind": kind,
            "size": size,
            "path": if relative.is_empty() {
                name
            } else {
                format!("{relative}/{}", entry.file_name().to_string_lossy())
            }
        }));
    }
    Ok(json!({
        "path": relative,
        "entries": items,
        "truncated": truncated
    }))
}

fn workspace_read(workspace: &ProjectWorkspace, args: &Value) -> Result<Value, ToolError> {
    let relative = required_str(args, "path")?;
    let path = workspace
        .resolve(relative, false)
        .map_err(ToolError::InvalidArgs)?;
    let metadata = fs::metadata(&path)
        .map_err(|error| ToolError::Failed(format!("读取工作区文件信息失败：{error}")))?;
    if !metadata.is_file() {
        return Err(ToolError::InvalidArgs(format!(
            "工作区路径不是文件：{relative}"
        )));
    }
    if metadata.len() > WORKSPACE_TEXT_LIMIT {
        return Err(ToolError::InvalidArgs(format!(
            "文件超过 {}KB 上限",
            WORKSPACE_TEXT_LIMIT / 1024
        )));
    }
    let content = fs::read_to_string(&path)
        .map_err(|error| ToolError::Failed(format!("文件不是有效 UTF-8 或读取失败：{error}")))?;
    Ok(json!({
        "path": relative.replace('\\', "/"),
        "content": content,
        "bytes": metadata.len()
    }))
}

fn workspace_write(workspace: &ProjectWorkspace, args: &Value) -> Result<Value, ToolError> {
    let relative = required_str(args, "path")?;
    let content = args
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::InvalidArgs("content 必须是字符串".into()))?;
    if content.len() as u64 > WORKSPACE_TEXT_LIMIT {
        return Err(ToolError::InvalidArgs(format!(
            "写入内容超过 {}KB 上限",
            WORKSPACE_TEXT_LIMIT / 1024
        )));
    }
    let path = workspace
        .resolve(relative, true)
        .map_err(ToolError::InvalidArgs)?;
    if path.is_dir() {
        return Err(ToolError::InvalidArgs(format!(
            "工作区路径是目录，不能写入：{relative}"
        )));
    }
    fs::write(&path, content)
        .map_err(|error| ToolError::Failed(format!("写入工作区文件失败：{error}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(json!({
        "path": relative.replace('\\', "/"),
        "bytes": content.len(),
        "written": true
    }))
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

fn shell_timeout_ms(args: &Value) -> u64 {
    args.get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(15_000)
        .clamp(1_000, 30_000)
}

fn reject_explicit_project_arg(args: &Value) -> Result<(), ToolError> {
    if args.get("project_id").is_some() {
        return Err(ToolError::InvalidArgs(
            "作用域由系统自动绑定，不要显式传作用域字段".into(),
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

    #[test]
    fn workspace_tools_keep_projects_isolated_and_login_scripts_editable() {
        let home =
            std::env::temp_dir().join(format!("sdw-tools-workspaces-{}", std::process::id()));
        let first = ProjectWorkspace::open(&home, &ProjectId::new()).unwrap();
        let second = ProjectWorkspace::open(&home, &ProjectId::new()).unwrap();

        let written = workspace_write(
            &first,
            &json!({
                "path": "platforms/douyin/login.js",
                "content": "window.__agentUpdated = true;"
            }),
        )
        .unwrap();
        assert_eq!(written["written"], true);
        assert_eq!(
            workspace_read(&first, &json!({"path": "platforms/douyin/login.js"})).unwrap()
                ["content"],
            "window.__agentUpdated = true;"
        );
        assert!(
            workspace_read(&second, &json!({"path": "platforms/douyin/login.js"})).is_err(),
            "另一个工程不能读取当前工程的登录脚本"
        );
        assert!(workspace_write(
            &first,
            &json!({"path": "../other/leak.txt", "content": "x"})
        )
        .is_err());
        assert!(
            workspace_write(&first, &json!({"path": "/tmp/leak.txt", "content": "x"})).is_err()
        );
        let listed = workspace_list(&first, &json!({})).unwrap();
        assert!(listed["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "platforms"));
        let _ = std::fs::remove_dir_all(home);
    }
}
