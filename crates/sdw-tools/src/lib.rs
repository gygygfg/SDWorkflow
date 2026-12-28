//! Agent 工具面：schema + 注册表 + 执行。
//!
//! 默认只保留少量受控动作：工作区读写/Shell、数据库副本、作业编排与 Python 脚本。
//! 数据库写入先落在隔离副本，合并前逐表校验并强制绑定当前作用域。
//! 归档/删除/审阅/花费确认不暴露给 Agent。
#![recursion_limit = "256"]

mod process;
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
use sdw_app::ports::{AgentDatabase, ModelAvailability, ToolExecutor};
use sdw_app::project::ProjectService;
use sdw_app::prompt::PromptService;
use sdw_app::workspace::ProjectWorkspace;
use sdw_domain::agent::ToolSpec;
use sdw_domain::ids::{AgentSessionId, JobId, ProjectId};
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
    model_availability: Option<Arc<dyn ModelAvailability>>,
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
            model_availability: None,
        }
    }

    /// 接入生产运行期模型判活结果，避免把真实调用已失败的模型暴露给 Agent。
    pub fn with_model_availability(
        mut self,
        availability: impl ModelAvailability + 'static,
    ) -> Self {
        self.model_availability = Some(Arc::new(availability));
        self
    }

    fn model_config_available(&self, value: &Value) -> bool {
        model_config_available_with(value, self.model_availability.as_deref())
    }

    pub fn execute(
        &self,
        project_id: &ProjectId,
        name: &str,
        args: &Value,
    ) -> Result<Value, ToolError> {
        self.execute_with_session(project_id, None, name, args)
    }

    pub fn execute_for_agent_session(
        &self,
        project_id: &ProjectId,
        session_id: AgentSessionId,
        name: &str,
        args: &Value,
    ) -> Result<Value, ToolError> {
        self.execute_with_session(project_id, Some(session_id), name, args)
    }

    fn execute_with_session(
        &self,
        project_id: &ProjectId,
        session_id: Option<AgentSessionId>,
        name: &str,
        args: &Value,
    ) -> Result<Value, ToolError> {
        let result = match name {
            "workspace" => self.execute_workspace(project_id, args),
            "job" => self.execute_job(project_id, session_id, args),
            "python_run" => self.run_python(project_id, args),
            "ui_guide" => {
                let guide = ui_guide_script(args)?;
                Ok(json!({ "guide": guide }))
            }
            other => Err(ToolError::Unknown(other.to_string())),
        };
        result.map_err(|error| invalid_args_with_example(error, name, args))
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
            "production_playbook" => production_playbook(args),
            "model_config_set" => {
                let mut cleaned = args
                    .as_object()
                    .cloned()
                    .ok_or_else(|| ToolError::InvalidArgs("参数必须是 JSON 对象".into()))?;
                cleaned.remove("action");
                self.set_model_config(project_id, &Value::Object(cleaned))
            }
            other => Err(ToolError::InvalidArgs(format!(
                "workspace action 不支持: {other}；可选 list/read/write/shell/query/config_resolve/production_playbook/model_config_set"
            ))),
        }
    }

    fn execute_job(
        &self,
        project_id: &ProjectId,
        session_id: Option<AgentSessionId>,
        args: &Value,
    ) -> Result<Value, ToolError> {
        reject_explicit_project_arg(args)?;
        match required_str(args, "action")? {
            "create" => self.create_job(project_id, session_id, args),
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
                // 顶层统一参数同样适用于 update；可选指定 provider/model，未指定时自动路由。
                apply_canonical_job_args(args, object)?;
                if object.is_empty() {
                    return Err(ToolError::InvalidArgs(
                        "更新作业至少需要 input、prompt 或统一生成参数".into(),
                    ));
                }
                let (job, previous) = match session_id {
                    Some(session_id) => {
                        self.jobs
                            .revise_for_agent(*project_id, id, patch, session_id)
                    }
                    None => self.jobs.revise(*project_id, id, patch),
                }
                .map_err(failed)?;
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

    fn create_job(
        &self,
        project_id: &ProjectId,
        session_id: Option<AgentSessionId>,
        args: &Value,
    ) -> Result<Value, ToolError> {
        let kind = required_str(args, "kind")?;
        let kind = JobKind::parse(kind).map_err(|e| ToolError::InvalidArgs(e.to_string()))?;
        let prompt = required_str(args, "prompt")?;
        let mut input = Map::new();
        input.insert("prompt".into(), json!(prompt));
        apply_canonical_job_args(args, &mut input)?;
        let input = NewJob {
            project_id: *project_id,
            kind,
            input: Value::Object(input),
        };
        let job = match session_id {
            Some(session_id) => self.jobs.create_for_agent(input, session_id),
            None => self.jobs.create(input),
        }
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
            Some(value) => {
                if kind == "models"
                    && MODEL_ROLES.contains(&name)
                    && !self.model_config_available(&value.value)
                {
                    return Ok(json!({
                        "value": null,
                        "sources": [],
                        "available": false
                    }));
                }
                Ok(json!({
                    "value": sanitize_agent_model_config(&value.value),
                    "sources": value.sources,
                    "available": true
                }))
            }
            None => Ok(json!({ "value": null, "sources": [] })),
        }
    }

    fn query_database(&self, project_id: &ProjectId, args: &Value) -> Result<Value, ToolError> {
        let table = required_str(args, "table")?;
        let visible_columns = match args.get("columns") {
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
        let mut columns = visible_columns.clone();
        if table.eq_ignore_ascii_case("model_config") {
            if let Some(selected) = columns.as_mut() {
                for required in [
                    "role",
                    "provider",
                    "base_url",
                    "model",
                    "key_env",
                    "enabled",
                    "options_json",
                ] {
                    if !selected.iter().any(|column| column == required) {
                        selected.push(required.to_string());
                    }
                }
            }
        }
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
        let mut result_columns = result.columns;
        let mut rows = result.rows;
        if table.eq_ignore_ascii_case("model_config") {
            rows.retain(|row| {
                let row_value = row_model_config_value(&result_columns, row);
                let role = row_value
                    .as_ref()
                    .and_then(|value| value.get("role"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let effective = if MODEL_ROLES.contains(&role) {
                    self.config
                        .resolve("models", role, Some(*project_id))
                        .ok()
                        .flatten()
                        .map(|resolved| resolved.value)
                } else {
                    None
                }
                .or(row_value);
                effective.is_some_and(|value| self.model_config_available(&value))
            });
            if let Some(visible) = visible_columns {
                let indices = visible
                    .iter()
                    .map(|name| result_columns.iter().position(|column| column == name))
                    .collect::<Vec<_>>();
                rows = rows
                    .into_iter()
                    .map(|row| {
                        indices
                            .iter()
                            .map(|index| index.and_then(|index| row.get(index).cloned()))
                            .map(|value| value.unwrap_or(Value::Null))
                            .collect()
                    })
                    .collect();
                result_columns = visible;
            }
        }
        let row_count = rows.len();
        Ok(json!({
            "columns": result_columns,
            "rows": rows,
            "row_count": row_count,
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
        self.validate_database_model_configs(&copy.mirror)?;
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

    fn validate_database_model_configs(&self, mirror_path: &Path) -> Result<(), ToolError> {
        let result = self
            .database
            .query_agent_database(
                mirror_path,
                &sdw_app::ports::AgentDatabaseQuery {
                    table: "model_config".into(),
                    columns: None,
                    filters: BTreeMap::new(),
                    order_by: None,
                    descending: false,
                    limit: 100,
                },
            )
            .map_err(ToolError::Failed)?;
        for row in result.rows {
            let Some(value) = row_model_config_value(&result.columns, &row) else {
                return Err(ToolError::Failed(
                    "数据库副本中的 model_config 行不完整，本次修改未合并".into(),
                ));
            };
            let role = value
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            if !MODEL_ROLES.contains(&role) || !self.model_config_available(&value) {
                return Err(ToolError::Failed(format!(
                    "数据库副本把不可用模型写入了 model_config/{role}，本次修改未合并；\
                     模型必须启用、具备可解析的 provider/base_url/model/密钥环境，\
                     且当前生产调用未被判定为不可用"
                )));
            }
        }
        Ok(())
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
        for role in MODEL_ROLES {
            let resolved = self
                .config
                .resolve("models", *role, Some(*project_id))
                .map_err(failed)?;
            if !resolved
                .as_ref()
                .is_some_and(|item| self.model_config_available(&item.value))
            {
                self.database
                    .remove_agent_model_config(&mirror, role)
                    .map_err(ToolError::Failed)?;
            }
        }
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
        let (role, patch) = parse_model_config_patch(args)?;
        let project_id = *project_id;

        let copy = self.prepare_database_copy(&project_id)?;
        self.database
            .set_agent_model_config(&copy.mirror, &role, &patch)
            .map_err(ToolError::Failed)?;
        self.validate_database_model_configs(&copy.mirror)?;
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
                role.clone(),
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

fn parse_model_config_patch(args: &Value) -> Result<(String, Value), ToolError> {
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
            .ok_or_else(|| ToolError::InvalidArgs("timeout_secs 必须是 1 到 3600 的整数".into()))?;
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
    Ok((role.to_string(), Value::Object(patch)))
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

    fn execute_for_agent_session(
        &self,
        project_id: &ProjectId,
        session_id: AgentSessionId,
        name: &str,
        arguments: &Value,
    ) -> Result<Value, String> {
        ToolRegistry::execute_for_agent_session(self, project_id, session_id, name, arguments)
            .map_err(|e| e.to_string())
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
            description: "当前工作空间的统一入口。action=query 用 table/columns/filters/order_by 做结构化读取，不接受 SQL；action=read/write/list 读写工作区文件；action=shell 在工作区运行受控 Shell；action=config_resolve 读取生效配置；action=production_playbook 查询内置生产配方及其来源；action=model_config_set 修改模型路由。Shell 和 Python 会拿到一份隔离数据库副本，只有通过系统校验的改动才会合并。作用域由系统自动绑定。".into(),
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
                            "production_playbook",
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
                    "name": { "type": "string", "description": "config_resolve 的资源名，或 production_playbook 的配方 id；生产配方不传 name 时返回目录摘要" },
                    "role": { "type": "string", "enum": ["text", "image", "image_edit", "video", "vision", "asr", "audio"] },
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
            description: "作业统一入口。action=compile 编译提示词；action=create 创建并排队作业；action=update 修改指定作业并自动重新排队（运行中的旧执行会被取消，结果不会覆盖新版本）。图片/视频默认引用当前工程设定/风格卡/角色卡，并默认由文本模型按用户原始要求自动优化提示词（豆包式扩写，逐点保留主体/动作/场景/颜色/构图/风格/文字等要点）；可用 include_* 分别关闭引用、用 ai_refine=false 关闭优化。所有供应商共用同一套参数（width/height/duration_s/fps/count/seed/negative/aspect_ratio/首尾帧素材等），并可选指定 provider/model；不指定时系统自动路由。系统会把统一参数转换成各供应商协议参数。作用域由系统自动绑定。".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["create", "compile", "update"] },
                    "kind": { "type": "string", "enum": ["text", "image", "video", "audio", "asr", "vision", "other"] },
                    "prompt": { "type": "string" },
                    "action": { "type": "string", "description": "画面/镜头动作（实例：主角缓慢回头，手指收紧）" },
                    "camera": { "type": "string", "description": "镜头语言（景别、机位、焦段、构图）" },
                    "lighting": { "type": "string", "description": "光线与色彩氛围" },
                    "mood": { "type": "string", "description": "情绪基调" },
                    "location": { "type": "string", "description": "场景环境" },
                    "style": { "type": "string", "description": "画面风格" },
                    "shot_id": { "type": "string", "description": "分镜镜号，如 ep01_s03" },
                    "episode": { "type": "integer", "minimum": 1, "maximum": 10000, "description": "集数" },
                    "scene_id": { "type": "string", "description": "场次 id，同一场次共享空间关系" },
                    "shot_size": { "type": "string", "description": "景别，如 特写 / 中近景 / 远景" },
                    "camera_move": { "type": "string", "description": "单镜运镜，如 缓慢推镜 / 固定 / 跟随" },
                    "emotion": { "type": "string", "description": "本镜情绪" },
                    "transition": { "type": "string", "description": "与下一镜的转场，如 硬切 / 匹配剪辑" },
                    "shot_context": { "type": "string", "description": "本镜站位、构图和衔接约束；每镜重新写清，不要写“如前/仍然”" },
                    "post_tts": { "type": "boolean", "default": false, "description": "台词后配音：开启后不把对白写进视频提示词，并要求画面只保留环境声/音效、不生成口型，适合 H3 避免伪语音" },
                    "provider": { "type": "string", "description": "可选：指定调用渠道（如 ark/minimax/bailian）；不填则系统自动路由" },
                    "model": { "type": "string", "description": "可选：指定模型 ID；不填则系统自动路由，指定时优先使用该模型，失败仍可按系统后备顺序降级" },
                    "ai_refine": { "type": "boolean", "default": true, "description": "是否在生成前让文本模型按用户原始要求自动优化提示词；默认开启，图生图只基于编辑要求改写、不猜测底图内容" },
                    "refine_rounds": { "type": "integer", "minimum": 1, "maximum": 3, "default": 2, "description": "自动提示词优化轮数；第 1 轮扩写，第 2 轮逐点查漏并润色" },
                    "include_project_settings": { "type": "boolean", "default": true, "description": "图片/视频是否引用工程创作设定；默认引用，传 false 关闭；带 asset_id 的图生图默认不引用，显式 true 才补充" },
                    "include_style_card": { "type": "boolean", "default": true, "description": "图片/视频是否引用工程或任务指定的风格卡；默认引用，传 false 关闭；图生图默认不引用，显式 true 才补充" },
                    "include_character_cards": { "type": "boolean", "default": true, "description": "图片/视频是否引用工程或任务指定的角色卡；默认引用，传 false 关闭；图生图默认不引用，显式 true 才补充" },
                    "width": { "type": "integer", "minimum": 1, "maximum": 8192, "description": "统一输出宽度；各供应商自动转换尺寸/画幅/分辨率" },
                    "height": { "type": "integer", "minimum": 1, "maximum": 8192, "description": "统一输出高度；各供应商自动转换尺寸/画幅/分辨率" },
                    "count": { "type": "integer", "minimum": 1, "maximum": 64, "description": "统一生成数量；系统按供应商调用方式拆分" },
                    "duration_s": { "type": "number", "minimum": 0.1, "maximum": 60, "description": "统一时长（秒）；系统换算为各供应商支持的秒数档位" },
                    "fps": { "type": "integer", "minimum": 1, "maximum": 120, "description": "统一帧率" },
                    "seed": { "type": "integer", "minimum": 0, "maximum": 2147483647, "description": "统一随机种子；不支持的供应商自动忽略" },
                    "negative": { "type": "string", "description": "统一负面提示词；不支持负向词的供应商自动忽略" },
                    "lora_name": { "type": "string", "description": "可选：本地 ComfyUI SD 图片生成/编辑挂载的 LoRA 文件名（放在 models/loras/ 下，如角色或人脸一致性 LoRA）" },
                    "lora_strength": { "type": "number", "description": "可选：LoRA 强度，默认 0.8" },
                    "aspect_ratio": { "type": "string", "description": "统一画幅，如 16:9 / 9:16 / 1:1；未填 width/height 时系统据此换算尺寸与比例" },
                    "first_frame_asset_id": { "type": "string", "description": "视频首帧素材 ID（可传图片或视频，系统自动抽帧/转换）" },
                    "last_frame_asset_id": { "type": "string", "description": "视频末帧素材 ID（可传图片或视频，系统自动抽帧/转换）" },
                    "asset_id": { "type": "string", "description": "参考底图/输入素材 ID（图片编辑、视觉/转写等）" },
                    "mask_asset_id": { "type": "string", "description": "局部重绘遮罩素材 ID（不支持的模型会明确报错）" },
                    "reference_asset_ids": { "type": "array", "items": { "type": "string" }, "description": "多参考图素材 ID 列表；与首尾帧互斥。提示词会自动按“图1/图2”编号，按 provider 能力发送" },
                    "reference_assets": {
                        "type": "array",
                        "description": "带职责的多参考图：例如脸锁/角色三视图/场景/道具/风格",
                        "items": {
                            "type": "object",
                            "properties": {
                                "asset_id": { "type": "string" },
                                "role": { "type": "string", "description": "base / character_turnaround / character_reference / scene / prop / style / reference" },
                                "description": { "type": "string", "description": "这张参考图的用途说明" }
                            },
                            "required": ["asset_id"]
                        }
                    },
                    "generate_audio": { "type": "boolean", "description": "统一视频是否生成音频；不支持的供应商自动忽略" },
                    "watermark": { "type": "boolean", "description": "统一水印开关，默认关闭；系统映射到各家水印字段" },
                    "prompt_extend": { "type": "boolean", "description": "统一提示词改写开关；不支持的供应商自动忽略" },
                    "request": { "type": "object", "description": "compile 使用的 PromptRequest" },
                    "job_id": { "type": "string", "description": "update 要修改的作业 ID" },
                    "input": { "type": "object", "description": "update 时合并进原作业输入的对象；同样使用统一生成参数" }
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

/// Agent 作业工具的统一参数：不同供应商共用同一套字段，供应商差异由
/// 执行器/网关按各自协议转换（例如 width/height → size/ratio/resolution，
/// duration_s → duration/档位，negative → negative_prompt，watermark →
/// aigc_watermark 等）。Agent 不允许指定 provider/model，始终自动路由。
fn apply_canonical_job_args(args: &Value, input: &mut Map<String, Value>) -> Result<(), ToolError> {
    if let Some(auto) = optional_bool_arg(args, "ai_refine")? {
        input.insert("ai_refine".into(), json!(auto));
    }
    if let Some(rounds) = optional_u64_arg(args, "refine_rounds", 1, 3)? {
        input.insert("ai_refine_rounds".into(), json!(rounds));
    }
    if let Some(value) = optional_u64_arg(args, "width", 1, 8192)? {
        input.insert("width".into(), json!(value));
    }
    if let Some(value) = optional_u64_arg(args, "height", 1, 8192)? {
        input.insert("height".into(), json!(value));
    }
    if let Some(value) = optional_u64_arg(args, "count", 1, 64)? {
        input.insert("count".into(), json!(value));
    }
    if let Some(value) = optional_u64_arg(args, "fps", 1, 120)? {
        input.insert("fps".into(), json!(value));
    }
    if let Some(value) = optional_u64_arg(args, "seed", 0, 2_147_483_647)? {
        input.insert("seed".into(), json!(value));
    }
    if let Some(value) = optional_f64_arg(args, "duration_s", 0.1, 60.0)? {
        input.insert("duration_s".into(), json!(value));
    }
    if let Some(value) = optional_string_arg(args, "negative")? {
        input.insert("negative".into(), json!(value));
    }
    if let Some(value) = optional_string_arg(args, "aspect_ratio")? {
        if value != "auto" && parse_aspect_ratio_arg(&value).is_none() {
            return Err(ToolError::InvalidArgs(
                "aspect_ratio 必须是 16:9 / 9:16 / 1:1 这样的宽高比，或 auto".into(),
            ));
        }
        if value != "auto" {
            input.insert("aspect_ratio".into(), json!(value));
        }
    }
    for key in [
        "first_frame_asset_id",
        "last_frame_asset_id",
        "asset_id",
        "mask_asset_id",
    ] {
        if let Some(value) = optional_string_arg(args, key)? {
            input.insert(key.into(), json!(value));
        }
    }
    if let Some(episode) = optional_u64_arg(args, "episode", 1, 10_000)? {
        input.insert("episode".into(), json!(episode));
    }
    for key in [
        "action",
        "camera",
        "lighting",
        "mood",
        "location",
        "style",
        "shot_id",
        "scene_id",
        "shot_size",
        "camera_move",
        "emotion",
        "transition",
        "shot_context",
    ] {
        if let Some(value) = optional_string_arg(args, key)? {
            input.insert(key.into(), json!(value));
        }
    }
    if let Some(value) = args.get("reference_asset_ids") {
        match value {
            Value::Null => {}
            Value::Array(items) => {
                let mut ids = Vec::new();
                for item in items {
                    let id = item
                        .as_str()
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .ok_or_else(|| {
                            ToolError::InvalidArgs(
                                "reference_asset_ids 必须是素材 ID 字符串数组".into(),
                            )
                        })?;
                    ids.push(id.to_string());
                }
                input.insert("reference_asset_ids".into(), json!(ids));
            }
            Value::String(raw) if !raw.trim().is_empty() => {
                input.insert("reference_asset_ids".into(), json!(raw.trim()));
            }
            _ => {
                return Err(ToolError::InvalidArgs(
                    "reference_asset_ids 必须是素材 ID 字符串数组".into(),
                ))
            }
        }
    }
    if let Some(value) = args.get("reference_assets") {
        match value {
            Value::Null => {}
            Value::Array(items) => {
                for item in items {
                    let valid = item
                        .get("asset_id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .is_some_and(|id| !id.is_empty());
                    if !valid || !item.is_object() {
                        return Err(ToolError::InvalidArgs(
                            "reference_assets 每项必须是含 asset_id 的对象".into(),
                        ));
                    }
                }
                input.insert("reference_assets".into(), value.clone());
            }
            _ => {
                return Err(ToolError::InvalidArgs(
                    "reference_assets 必须是对象数组".into(),
                ))
            }
        }
    }
    for key in [
        "generate_audio",
        "watermark",
        "prompt_extend",
        "post_tts",
        "include_project_settings",
        "include_style_card",
        "include_character_cards",
    ] {
        if let Some(value) = optional_bool_arg(args, key)? {
            input.insert(key.into(), json!(value));
        }
    }
    // 可选指定模型/渠道；不填时由系统自动路由。
    if let Some(value) = optional_string_arg(args, "provider")? {
        input.insert("provider".into(), json!(value));
    }
    if let Some(value) = optional_string_arg(args, "model")? {
        input.insert("model".into(), json!(value));
    }
    Ok(())
}

fn optional_bool_arg(args: &Value, key: &str) -> Result<Option<bool>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(ToolError::InvalidArgs(format!("{key} 必须是布尔值"))),
    }
}

fn optional_u64_arg(args: &Value, key: &str, min: u64, max: u64) -> Result<Option<u64>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .filter(|value| *value >= min && *value <= max)
            .map(Some)
            .ok_or_else(|| ToolError::InvalidArgs(format!("{key} 必须是 {min}~{max} 的整数"))),
    }
}

fn optional_f64_arg(args: &Value, key: &str, min: f64, max: f64) -> Result<Option<f64>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|value| value.is_finite() && *value >= min && *value <= max)
            .map(Some)
            .ok_or_else(|| ToolError::InvalidArgs(format!("{key} 必须是 {min}~{max} 的数字"))),
    }
}

fn optional_string_arg(args: &Value, key: &str) -> Result<Option<String>, ToolError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => {
            let value = value.trim();
            Ok((!value.is_empty()).then(|| value.to_string()))
        }
        Some(_) => Err(ToolError::InvalidArgs(format!("{key} 必须是字符串"))),
    }
}

fn parse_aspect_ratio_arg(value: &str) -> Option<(u32, u32)> {
    let (left, right) = value.split_once(':')?;
    let width: u32 = left.trim().parse().ok()?;
    let height: u32 = right.trim().parse().ok()?;
    (width > 0 && height > 0 && width <= 300 && height <= 300).then_some((width, height))
}

fn failed(error: impl std::fmt::Display) -> ToolError {
    ToolError::Failed(error.to_string())
}

fn invalid_args_with_example(error: ToolError, tool: &str, args: &Value) -> ToolError {
    match error {
        ToolError::InvalidArgs(message) if !message.contains("正确调用示例") => {
            let example = correct_call_example(tool, args.get("action").and_then(Value::as_str));
            ToolError::InvalidArgs(format!("{message}。正确调用示例：{example}"))
        }
        other => other,
    }
}

fn correct_call_example(tool: &str, action: Option<&str>) -> String {
    let example = match (tool, action) {
        ("workspace", Some("list") | None) => json!({
            "action": "list",
            "path": ""
        }),
        ("workspace", Some("read")) => json!({
            "action": "read",
            "path": "notes/input.txt"
        }),
        ("workspace", Some("write")) => json!({
            "action": "write",
            "path": "notes/input.txt",
            "content": "hello"
        }),
        ("workspace", Some("shell")) => json!({
            "action": "shell",
            "command": "python3 scripts/run.py",
            "timeout_ms": 15000
        }),
        ("workspace", Some("query")) => json!({
            "action": "query",
            "table": "asset",
            "columns": ["id", "kind"],
            "filters": {"kind": "image"},
            "order_by": "created_at",
            "descending": true,
            "max_rows": 20
        }),
        ("workspace", Some("config_resolve")) => json!({
            "action": "config_resolve",
            "kind": "models",
            "name": "text"
        }),
        ("workspace", Some("production_playbook")) => json!({
            "action": "production_playbook",
            "name": "commerce-ugc-15s"
        }),
        ("workspace", Some("model_config_set")) => json!({
            "action": "model_config_set",
            "role": "text",
            "provider": "ark",
            "base_url": "https://ark.cn-beijing.volces.com/api/v3",
            "model": "doubao-seed-1-6",
            "enabled": true
        }),
        ("job", Some("compile")) => json!({
            "action": "compile",
            "request": {
                "provider": "generic",
                "language": "zh",
                "subject": "雨夜对峙",
                "action": "拔剑回身"
            }
        }),
        ("job", Some("update")) => json!({
            "action": "update",
            "job_id": "01900000-0000-7000-8000-000000000001",
            "input": {"prompt": "雨夜对峙，低机位近景"}
        }),
        ("job", Some("create") | None) => json!({
            "action": "create",
            "kind": "image",
            "prompt": "雨夜对峙，低机位近景",
            "ai_refine": true,
            "refine_rounds": 2,
            "width": 1024,
            "height": 1024,
            "count": 1,
            "seed": 42,
            "aspect_ratio": "1:1"
        }),
        ("python_run", _) => json!({
            "code": "import os, sqlite3\ncon = sqlite3.connect(os.environ['SDW_DATABASE'])\nprint(con.execute('select count(*) from asset').fetchone()[0])",
            "timeout_ms": 8000
        }),
        ("ui_guide", _) => json!({
            "title": "新建工程",
            "intro": "按顺序完成工程创建",
            "steps": [
                {"selector": "new-project-name", "instruction": "填写工程名", "wait_for": "input"}
            ]
        }),
        _ => json!({"action": "list", "path": ""}),
    };
    example.to_string()
}

fn production_playbook(args: &Value) -> Result<Value, ToolError> {
    let catalog = sdw_app::playbooks::production_catalog();
    let name = match args.get("name") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            value
                .as_str()
                .ok_or_else(|| ToolError::InvalidArgs("name 必须是字符串".into()))?
                .trim(),
        )
        .filter(|name| !name.is_empty()),
    };
    if let Some(name) = name {
        let playbook = catalog.find(name).ok_or_else(|| {
            let available = catalog
                .playbooks
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            ToolError::InvalidArgs(format!("未知生产配方: {name}；可选 {available}"))
        })?;
        let sources = catalog
            .sources
            .iter()
            .filter(|source| playbook.source_ids.contains(&source.id))
            .cloned()
            .collect::<Vec<_>>();
        return Ok(json!({
            "playbook": playbook,
            "sources": sources,
        }));
    }

    let playbooks = catalog
        .playbooks
        .iter()
        .map(|playbook| {
            json!({
                "id": playbook.id,
                "title": playbook.title,
                "category": playbook.category,
                "source_ids": playbook.source_ids,
                "summary": playbook.summary,
                "target": playbook.target,
                "workflow_id": playbook.workflow_id,
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "version": catalog.version,
        "sources": catalog.sources,
        "camera_grammar": catalog.camera_grammar,
        "pacing_defaults": catalog.pacing_defaults,
        "playbooks": playbooks,
    }))
}

fn row_model_config_value(columns: &[String], row: &[Value]) -> Option<Value> {
    let mut object = Map::new();
    for (name, value) in columns.iter().zip(row) {
        object.insert(name.clone(), value.clone());
    }
    let options = object
        .get("options_json")
        .and_then(Value::as_str)
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .and_then(|value| value.as_object().cloned());
    if let Some(options) = options {
        for field in ["provider", "base_url", "model", "workflow", "workflow_ref"] {
            if object
                .get(field)
                .is_none_or(|value| value.is_null() || value.as_str() == Some(""))
            {
                if let Some(value) = options.get(field) {
                    object.insert(field.to_string(), value.clone());
                }
            }
        }
        if object
            .get("key_env")
            .is_none_or(|value| value.is_null() || value.as_str() == Some(""))
        {
            if let Some(value) = options
                .get("api_key_env")
                .or_else(|| options.get("key_env"))
            {
                object.insert("key_env".into(), value.clone());
            }
        }
    }
    Some(Value::Object(object))
}

#[cfg(test)]
fn model_config_available(value: &Value) -> bool {
    model_config_available_with(value, None)
}

fn model_config_available_with(
    value: &Value,
    availability: Option<&dyn ModelAvailability>,
) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    if object
        .get("enabled")
        .is_some_and(|value| value == &Value::Bool(false) || value.as_i64() == Some(0))
    {
        return false;
    }
    let provider = object
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let base_url = object
        .get("base_url")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .trim_end_matches('/')
        .to_ascii_lowercase();
    let model = object
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if provider.is_empty() || base_url.is_empty() || model.is_empty() {
        return false;
    }
    let key_env = object
        .get("key_env")
        .or_else(|| object.get("api_key_env"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let workflow_ready = object
        .get("workflow")
        .and_then(Value::as_object)
        .is_some_and(|workflow| !workflow.is_empty())
        || object
            .get("workflow_ref")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty());
    let default_local_openai = provider == "openai_compatible"
        && base_url == "http://127.0.0.1:8080/v1"
        && (model == "local-text" || model.starts_with("local-"));
    let default_local_comfy =
        provider == "comfyui" && base_url == "http://127.0.0.1:8188" && !workflow_ready;
    if default_local_openai || default_local_comfy {
        return false;
    }
    if let Some(availability) = availability {
        return availability.configured_available(&provider, &base_url, &model, key_env);
    }
    let local_workflow_provider =
        matches!(provider.as_str(), "comfyui" | "comfy_local" | "h3_local");
    if let Some(name) = key_env.filter(|_| !local_workflow_provider) {
        if !std::env::var(name)
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false)
        {
            return false;
        }
    } else {
        const CLOUD_PROVIDERS: &[&str] = &[
            "ark",
            "doubao",
            "deepseek",
            "minimax",
            "dashscope",
            "bailian",
            "openai",
            "anthropic",
            "gemini",
            "google",
            "openrouter",
            "siliconflow",
        ];
        if CLOUD_PROVIDERS.contains(&provider.as_str()) {
            return false;
        }
    }
    true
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

const MODEL_ROLES: &[&str] = &[
    "text",
    "image",
    "image_edit",
    "video",
    "vision",
    "asr",
    "audio",
];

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
        let workspace = static_specs()
            .into_iter()
            .find(|spec| spec.name == "workspace")
            .unwrap();
        assert!(workspace.parameters["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value == "production_playbook"));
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
    fn invalid_arguments_include_a_parseable_call_example() {
        let error = invalid_args_with_example(
            ToolError::InvalidArgs("content 必须是字符串".into()),
            "workspace",
            &json!({"action": "write", "path": "a.txt"}),
        );
        let ToolError::InvalidArgs(message) = error else {
            panic!("应保持 InvalidArgs");
        };
        let example = message
            .split_once("正确调用示例：")
            .map(|(_, example)| example)
            .expect("缺少调用示例");
        let parsed: Value = serde_json::from_str(example).expect("调用示例必须是合法 JSON");
        assert_eq!(parsed["action"], "write");
        assert!(parsed["content"].is_string());

        let missing = invalid_args_with_example(
            ToolError::InvalidArgs("缺少 kind".into()),
            "job",
            &json!({"action": "create"}),
        );
        assert!(missing.to_string().contains("\"kind\":\"image\""));
    }

    #[test]
    fn production_playbooks_are_queryable_without_spending() {
        let summary = production_playbook(&json!({})).unwrap();
        assert_eq!(summary["version"], 1);
        assert_eq!(summary["playbooks"].as_array().unwrap().len(), 7);
        assert!(summary["pacing_defaults"]["zh_chars_per_sec_min"].is_number());
        assert!(summary["playbooks"][0].get("stages").is_none());

        let detail = production_playbook(&json!({"name": "commerce-ugc-15s"})).unwrap();
        assert_eq!(detail["playbook"]["target"]["exact_duration_s"], 15.0);
        assert_eq!(detail["playbook"]["beats"].as_array().unwrap().len(), 4);
        assert!(detail["sources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|source| source["license_scope"]
                .as_str()
                .is_some_and(|scope| !scope.trim().is_empty())));

        assert!(production_playbook(&json!({"name": "missing"})).is_err());
        assert!(production_playbook(&json!({"name": 42})).is_err());
    }

    #[test]
    fn model_config_example_is_a_valid_tool_call_without_forbidden_fields() {
        let error = invalid_args_with_example(
            ToolError::InvalidArgs("缺少字段".into()),
            "workspace",
            &json!({"action": "model_config_set"}),
        );
        let ToolError::InvalidArgs(message) = error else {
            panic!("应保持 InvalidArgs");
        };
        let example = message
            .split_once("正确调用示例：")
            .map(|(_, example)| example)
            .expect("缺少调用示例");
        assert!(!example.contains("api_key"));
        let mut parsed: Value = serde_json::from_str(example).expect("调用示例必须是合法 JSON");
        parsed.as_object_mut().unwrap().remove("action");
        let (role, patch) = parse_model_config_patch(&parsed).unwrap();
        assert_eq!(role, "text");
        assert_eq!(patch["provider"], "ark");
        assert_eq!(patch["enabled"], true);
        assert!(patch.get("api_key_env").is_none());
    }

    #[test]
    fn unavailable_or_placeholder_models_are_hidden_from_agent() {
        assert!(!model_config_available(&json!({
            "provider": "ark",
            "base_url": "https://ark.example/v1",
            "model": "doubao",
            "key_env": "SDW_TEST_DEFINITELY_MISSING_KEY",
            "enabled": 1
        })));
        assert!(!model_config_available(&json!({
            "provider": "ark",
            "base_url": "https://ark.example/v1",
            "model": "doubao",
            "enabled": true
        })));
        assert!(!model_config_available(&json!({
            "provider": "openai_compatible",
            "base_url": "http://127.0.0.1:8080/v1",
            "model": "local-text",
            "enabled": true
        })));
        assert!(model_config_available(&json!({
            "provider": "comfyui",
            "base_url": "http://127.0.0.1:8188",
            "model": "local-video",
            "workflow": {"node": "workflow.json"},
            "enabled": true
        })));
        assert!(!model_config_available(&json!({
            "provider": "comfyui",
            "base_url": "http://127.0.0.1:8188",
            "model": "local-video",
            "enabled": false
        })));
        let columns = vec![
            "provider".to_string(),
            "base_url".to_string(),
            "model".to_string(),
            "key_env".to_string(),
            "enabled".to_string(),
            "options_json".to_string(),
        ];
        let row = vec![
            json!("openai_compatible"),
            json!("http://127.0.0.1:8080/v1"),
            json!("local-text"),
            Value::Null,
            json!(1),
            json!("{}"),
        ];
        assert!(row_model_config_value(&columns, &row)
            .is_some_and(|value| !model_config_available(&value)));
    }

    #[test]
    fn runtime_model_failure_is_hidden_from_agent_views() {
        struct FailedModel;
        impl ModelAvailability for FailedModel {
            fn can_try(&self, provider: &str, _base_url: &str, model: &str) -> bool {
                !(provider == "openai_compatible" && model == "broken-model")
            }
        }
        let value = json!({
            "provider": "openai_compatible",
            "base_url": "http://127.0.0.1:9001/v1",
            "model": "broken-model",
            "enabled": true
        });
        assert!(model_config_available(&value));
        assert!(!model_config_available_with(&value, Some(&FailedModel)));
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
    #[test]
    fn job_schema_exposes_unified_media_parameters_and_optional_model() {
        let spec = static_specs()
            .into_iter()
            .find(|spec| spec.name == "job")
            .expect("job tool spec");
        let props = spec.parameters["properties"].as_object().unwrap();
        for key in [
            "width",
            "height",
            "count",
            "duration_s",
            "fps",
            "seed",
            "negative",
            "aspect_ratio",
            "first_frame_asset_id",
            "last_frame_asset_id",
            "asset_id",
            "mask_asset_id",
            "generate_audio",
            "watermark",
            "prompt_extend",
        ] {
            assert!(props.contains_key(key), "job schema 缺少统一参数 {key}");
        }
        assert!(props.contains_key("provider"));
        assert!(props.contains_key("model"));
        assert!(!props.contains_key("resolution"));
        assert!(!props.contains_key("ratio"));
    }

    #[test]
    fn canonical_job_args_keep_unified_fields_and_reject_bad_values() {
        let args = json!({
            "width": 1280,
            "height": 720,
            "count": 2,
            "duration_s": 5.5,
            "fps": 24,
            "seed": 42,
            "negative": "  模糊, 水印  ",
            "aspect_ratio": "16:9",
            "first_frame_asset_id": "asset-a",
            "last_frame_asset_id": "asset-b",
            "asset_id": "asset-c",
            "mask_asset_id": "asset-d",
            "generate_audio": false,
            "watermark": true,
            "prompt_extend": false,
            "ai_refine": false,
            "refine_rounds": 3,
            "provider": "minimax",
            "model": "MiniMax-H3",
            "resolution": "2K"
        });
        let mut input = Map::new();
        apply_canonical_job_args(&args, &mut input).unwrap();
        let input = Value::Object(input);
        assert_eq!(input["width"], 1280);
        assert_eq!(input["height"], 720);
        assert_eq!(input["count"], 2);
        assert_eq!(input["duration_s"], 5.5);
        assert_eq!(input["fps"], 24);
        assert_eq!(input["seed"], 42);
        assert_eq!(input["negative"], "模糊, 水印");
        assert_eq!(input["aspect_ratio"], "16:9");
        assert_eq!(input["first_frame_asset_id"], "asset-a");
        assert_eq!(input["last_frame_asset_id"], "asset-b");
        assert_eq!(input["asset_id"], "asset-c");
        assert_eq!(input["mask_asset_id"], "asset-d");
        assert_eq!(input["generate_audio"], false);
        assert_eq!(input["watermark"], true);
        assert_eq!(input["prompt_extend"], false);
        assert_eq!(input["ai_refine"], false);
        assert_eq!(input["ai_refine_rounds"], 3);
        assert_eq!(input["provider"], "minimax");
        assert_eq!(input["model"], "MiniMax-H3");
        assert!(input.get("resolution").is_none());

        // 不指定模型/渠道时保持缺省，交给系统自动路由。
        let mut input = Map::new();
        apply_canonical_job_args(&json!({"width": 1024, "height": 1024}), &mut input).unwrap();
        assert!(!input.contains_key("provider"));
        assert!(!input.contains_key("model"));

        let mut input = Map::new();
        assert!(apply_canonical_job_args(&json!({"width": 0}), &mut input).is_err());
        assert!(apply_canonical_job_args(&json!({"aspect_ratio": "wide"}), &mut input).is_err());
        assert!(apply_canonical_job_args(&json!({"duration_s": 0.0}), &mut input).is_err());
        assert!(apply_canonical_job_args(&json!({"watermark": "yes"}), &mut input).is_err());
    }
    #[test]
    fn canonical_job_args_accept_shot_fields_references_and_post_tts() {
        let mut input = Map::new();
        apply_canonical_job_args(
            &json!({
                "shot_id": "ep01_s03",
                "episode": 1,
                "scene_id": "rooftop",
                "shot_size": "中近景",
                "camera_move": "缓慢推镜",
                "emotion": "紧张",
                "transition": "硬切",
                "shot_context": "女主在画面左侧，天台边缘在右后方",
                "post_tts": true,
                "reference_asset_ids": ["asset-a", "asset-b"],
                "reference_assets": [{"asset_id": "asset-c", "role": "scene", "description": "雨夜天台"}]
            }),
            &mut input,
        )
        .unwrap();
        let input = Value::Object(input);
        assert_eq!(input["shot_id"], "ep01_s03");
        assert_eq!(input["episode"], 1);
        assert_eq!(input["shot_size"], "中近景");
        assert_eq!(input["camera_move"], "缓慢推镜");
        assert_eq!(input["post_tts"], true);
        assert_eq!(input["reference_asset_ids"][1], "asset-b");
        assert_eq!(input["reference_assets"][0]["role"], "scene");

        let mut input = Map::new();
        assert!(
            apply_canonical_job_args(&json!({"reference_asset_ids": [123]}), &mut input).is_err()
        );
        let mut input = Map::new();
        assert!(apply_canonical_job_args(
            &json!({"reference_assets": [{"role": "scene"}]}),
            &mut input
        )
        .is_err());
    }
}
