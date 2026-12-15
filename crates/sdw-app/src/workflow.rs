//! 工作流编排：DAG 校验、模板/条件求值、按拓扑序调用作业执行器，并记录运行。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::{json, Map, Value};

use sdw_domain::events::EventTopic;
use sdw_domain::ids::{JobId, ProjectId, WorkflowId, WorkflowRunId};
use sdw_domain::job::Job;
use sdw_domain::workflow::{Workflow, WorkflowDoc, WorkflowNode, WorkflowRun, WorkflowRunState};

use crate::error::AppError;
use crate::page::{clamp_limit, finish, Page};
use crate::ports::{
    ExecutorError, JobExecutor, ProjectRepo, SharedEventSink, WorkflowRepo, WorkflowRunRepo,
};

pub struct NewWorkflow {
    pub project_id: ProjectId,
    pub name: String,
    pub doc: WorkflowDoc,
}

/// 一次最多导入多少个工作流。
pub const MAX_IMPORT_WORKFLOWS: usize = 50;

/// 待导入的工作流；`doc` 保留原始 JSON，逐项解析以便单项失败不中断。
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedWorkflow {
    pub name: String,
    pub doc: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowImportSkip {
    pub index: usize,
    pub name: String,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowImportOutcome {
    pub imported: Vec<Workflow>,
    pub skipped: Vec<WorkflowImportSkip>,
}

pub struct WorkflowService {
    workflows: Arc<dyn WorkflowRepo>,
    runs: Arc<dyn WorkflowRunRepo>,
    projects: Arc<dyn ProjectRepo>,
    executor: Arc<dyn JobExecutor>,
    events: SharedEventSink,
}

impl WorkflowService {
    pub fn new(
        workflows: Arc<dyn WorkflowRepo>,
        runs: Arc<dyn WorkflowRunRepo>,
        projects: Arc<dyn ProjectRepo>,
        executor: Arc<dyn JobExecutor>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            workflows,
            runs,
            projects,
            executor,
            events,
        }
    }

    pub fn create(&self, input: NewWorkflow) -> Result<Workflow, AppError> {
        self.projects
            .get(&input.project_id)?
            .ok_or_else(|| AppError::not_found(format!("工程 {} 不存在", input.project_id)))?;
        let workflow = Workflow::new(WorkflowId::new(), input.project_id, input.name, input.doc)?;
        self.workflows.insert(&workflow)?;
        self.publish(Some(workflow.project_id));
        Ok(workflow)
    }

    pub fn list(
        &self,
        project_id: ProjectId,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<Page<Workflow>, AppError> {
        self.projects
            .get(&project_id)?
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))?;
        let limit = clamp_limit(limit);
        let items = self.workflows.list(&project_id, limit + 1, cursor)?;
        Ok(finish(items, limit, |workflow| workflow.id.to_string()))
    }

    pub fn get(&self, id: WorkflowId) -> Result<Workflow, AppError> {
        self.workflows
            .get(&id)?
            .ok_or_else(|| AppError::not_found(format!("工作流 {id} 不存在")))
    }

    pub fn update(
        &self,
        id: WorkflowId,
        expected_revision: i64,
        name: Option<String>,
        doc: Option<WorkflowDoc>,
    ) -> Result<Workflow, AppError> {
        let mut workflow = self.get(id)?;
        workflow.update(expected_revision, name, doc)?;
        if !self.workflows.update(&workflow, expected_revision)? {
            let current = self.get(id)?;
            return Err(AppError::revision_conflict(current.revision as u64));
        }
        self.publish(Some(workflow.project_id));
        Ok(workflow)
    }

    pub fn delete(&self, id: WorkflowId) -> Result<bool, AppError> {
        let workflow = self.get(id)?;
        let deleted = self.workflows.delete(&id)?;
        if deleted {
            self.publish(Some(workflow.project_id));
        }
        Ok(deleted)
    }

    /// 导入工作流：逐项校验/建卡，同名或非法定义记入 `skipped`，不中断其它项。
    pub fn import(
        &self,
        project_id: ProjectId,
        items: Vec<ImportedWorkflow>,
    ) -> Result<WorkflowImportOutcome, AppError> {
        self.projects
            .get(&project_id)?
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))?;
        if items.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "至少导入一个工作流",
            )));
        }
        if items.len() > MAX_IMPORT_WORKFLOWS {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!("一次最多导入 {MAX_IMPORT_WORKFLOWS} 个工作流"),
            )));
        }

        let mut names: std::collections::HashSet<String> = self
            .workflows
            .list(&project_id, 10_000, None)?
            .into_iter()
            .map(|workflow| workflow.name)
            .collect();

        let mut imported = Vec::new();
        let mut skipped = Vec::new();
        for (index, item) in items.into_iter().enumerate() {
            let name = item.name.trim().to_string();
            let name = if name.is_empty() {
                format!("导入工作流 {}", index + 1)
            } else {
                name
            };
            if names.contains(&name) {
                skipped.push(WorkflowImportSkip {
                    index,
                    name,
                    error: "已存在同名工作流".into(),
                });
                continue;
            }
            let doc = match serde_json::from_value::<WorkflowDoc>(item.doc) {
                Ok(doc) => doc,
                Err(error) => {
                    skipped.push(WorkflowImportSkip {
                        index,
                        name,
                        error: format!("工作流定义不合法: {error}"),
                    });
                    continue;
                }
            };
            match Workflow::new(WorkflowId::new(), project_id, name.clone(), doc) {
                Ok(workflow) => {
                    self.workflows.insert(&workflow)?;
                    names.insert(name);
                    imported.push(workflow);
                }
                Err(error) => skipped.push(WorkflowImportSkip {
                    index,
                    name,
                    error: error.to_string(),
                }),
            }
        }
        if !imported.is_empty() {
            self.publish(Some(project_id));
        }
        Ok(WorkflowImportOutcome { imported, skipped })
    }

    /// 创建运行记录（queued），真正的执行由调用方 `run`（通常 tokio::spawn）。
    pub fn start_run(
        &self,
        workflow_id: WorkflowId,
        input: Value,
    ) -> Result<WorkflowRun, AppError> {
        let workflow = self.get(workflow_id)?;
        let run = WorkflowRun::new(WorkflowRunId::new(), &workflow, input)?;
        self.runs.insert(&run)?;
        self.publish(Some(run.project_id));
        Ok(run)
    }

    /// 取消运行：排队中立即取消，运行中在当前节点结束后停止。
    pub fn request_cancel(&self, id: WorkflowRunId) -> Result<WorkflowRun, AppError> {
        let run = self.get_run(id)?;
        if run.state.is_terminal() {
            return Err(AppError::conflict("工作流运行已结束"));
        }
        self.runs.request_cancel(&id)?;
        let run = self.get_run(id)?;
        self.publish(Some(run.project_id));
        Ok(run)
    }

    /// 用同一份定义快照和输入重新排队；只允许终态运行。
    pub fn retry(&self, id: WorkflowRunId) -> Result<WorkflowRun, AppError> {
        let source = self.get_run(id)?;
        if !source.state.is_terminal() {
            return Err(AppError::conflict("只有已结束的运行可以重试"));
        }
        let retried = WorkflowRun::retry(WorkflowRunId::new(), &source)?;
        self.runs.insert(&retried)?;
        self.publish(Some(retried.project_id));
        Ok(retried)
    }

    pub fn get_run(&self, id: WorkflowRunId) -> Result<WorkflowRun, AppError> {
        self.runs
            .get(&id)?
            .ok_or_else(|| AppError::not_found(format!("工作流运行 {id} 不存在")))
    }

    pub fn list_runs(
        &self,
        workflow_id: WorkflowId,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<Page<WorkflowRun>, AppError> {
        self.get(workflow_id)?;
        let limit = clamp_limit(limit);
        let items = self.runs.list(&workflow_id, limit + 1, cursor)?;
        Ok(finish(items, limit, |run| run.id.to_string()))
    }

    /// 执行一次运行。终态运行重复调用会原样返回。
    pub async fn run(&self, id: WorkflowRunId) -> Result<WorkflowRun, AppError> {
        let mut run = self.get_run(id)?;
        if run.state.is_terminal() {
            return Ok(run);
        }
        if run.state == WorkflowRunState::Queued {
            run.start()?;
            self.runs.update(&run)?;
            self.publish(Some(run.project_id));
        }

        let result = self.execute(&run).await;
        // 取消请求可能来自另一个 HTTP 请求：以数据库标记为准。
        let current = self.get_run(id)?;
        if current.cancel_requested {
            let output = result.unwrap_or_else(|_| json!({ "cancelled": true }));
            run.cancel_requested = true;
            run.mark_cancelled(output)?;
        } else {
            match result {
                Ok(output) => {
                    run.succeed(output)?;
                }
                Err(error) => {
                    run.fail(error.to_string())?;
                }
            }
        }
        // 可能被服务重启/其它请求置为终态；以数据库为准。
        if !self.runs.update(&run)? {
            return self.get_run(id);
        }
        self.publish(Some(run.project_id));
        Ok(run)
    }

    /// 服务启动时调用：把上次进程遗留的 queued/running 标记为失败。
    pub fn interrupt_unfinished(&self) -> Result<usize, AppError> {
        Ok(self.runs.interrupt_unfinished()?)
    }

    async fn execute(&self, run: &WorkflowRun) -> Result<Value, AppError> {
        let doc = &run.doc;
        doc.validate()?;
        let order = doc.order()?;

        let mut vars = BTreeMap::new();
        if let Some(input) = run.input.as_object() {
            for (key, value) in input {
                vars.insert(
                    format!("input.{key}"),
                    match value {
                        Value::String(text) => text.clone(),
                        other => other.to_string(),
                    },
                );
            }
        }

        let mut seen: BTreeMap<String, Value> = BTreeMap::new();
        let mut skipped: BTreeSet<String> = BTreeSet::new();
        let mut order_ids = Vec::with_capacity(order.len());

        for index in order {
            let node = &doc.nodes[index];
            if self
                .runs
                .get(&run.id)?
                .is_some_and(|current| current.cancel_requested)
            {
                return Ok(json!({
                    "cancelled": true,
                    "order": order_ids,
                    "nodes": seen,
                    "input": run.input,
                }));
            }
            order_ids.push(node.id.clone());
            if let Some(reason) = skip_reason(doc, node, &vars, &skipped)? {
                skipped.insert(node.id.clone());
                let value = json!({"skipped": true, "reason": reason});
                seen.insert(node.id.clone(), value);
                continue;
            }

            let value = self.execute_node(run.project_id, doc, node, &vars).await?;
            apply_node_vars(&mut vars, &node.id, &value);
            seen.insert(node.id.clone(), value);
        }

        Ok(json!({
            "order": order_ids,
            "nodes": seen,
            "input": run.input,
        }))
    }

    async fn execute_node(
        &self,
        project_id: ProjectId,
        doc: &WorkflowDoc,
        node: &WorkflowNode,
        vars: &BTreeMap<String, String>,
    ) -> Result<Value, AppError> {
        if let Some(spec) = &node.discussion {
            return self
                .execute_discussion(project_id, doc, node, spec, vars)
                .await;
        }
        let combos = node.matrix_combos()?;
        let mut instances = Vec::with_capacity(combos.len());
        for combo in combos {
            let mut scoped = vars.clone();
            for (key, value) in &combo {
                scoped.insert(key.clone(), value.clone());
            }
            if combo.len() == 1 {
                if let Some(value) = combo.values().next() {
                    scoped.insert("item".into(), value.clone());
                }
            }
            let prompt = doc.render(&node.prompt, &scoped)?;
            let rendered_options = render_json(&node.options, doc, &scoped)?;
            let mut input = match &rendered_options {
                Value::Object(map) => map.clone(),
                Value::Null => Map::new(),
                _ => {
                    return Err(AppError::Domain(sdw_domain::DomainError::validation(
                        "节点 options 必须是 JSON 对象",
                    )))
                }
            };
            input.insert("prompt".into(), Value::String(prompt));
            if !combo.is_empty() {
                input.insert(
                    "matrix".into(),
                    Value::Object(
                        combo
                            .iter()
                            .map(|(key, value)| (key.clone(), Value::String(value.clone())))
                            .collect(),
                    ),
                );
            }
            let job = Job::new(JobId::new(), project_id, node.kind, Value::Object(input))?;
            let output = self
                .executor
                .execute(&job)
                .await
                .map_err(|error| node_error(&node.id, error))?;
            instances.push(output);
        }
        Ok(summarize_instances(instances))
    }

    async fn execute_discussion(
        &self,
        project_id: ProjectId,
        doc: &WorkflowDoc,
        node: &WorkflowNode,
        spec: &sdw_domain::workflow::DiscussionSpec,
        vars: &BTreeMap<String, String>,
    ) -> Result<Value, AppError> {
        let topic = doc.render(&node.prompt, vars)?;
        // 讨论记录只保留最近 8000 字，避免多轮后 prompt 无限增长。
        let mut transcript = String::new();
        let mut utterances = Vec::new();
        for round in 1..=spec.rounds {
            for participant in &spec.participants {
                let history = if transcript.trim().is_empty() {
                    "（还没有人发言）".to_string()
                } else {
                    transcript.clone()
                };
                let prompt = format!(
                    "讨论主题/任务：{topic}\n\n已有发言：\n{history}\n\n\
                     你现在的身份是「{participant}」。请只以{participant}的身份补充一段发言，\
                     指出风险、补充细节或提出不同意见；不要复述整段讨论，控制在 200 字内。"
                );
                let output = self.execute_text(project_id, prompt).await?;
                let text: String = output
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .chars()
                    .take(2000)
                    .collect();
                transcript.push_str(&format!("{participant}（第{round}轮）：{text}\n"));
                if transcript.chars().count() > 8000 {
                    let tail: String = transcript.chars().rev().take(8000).collect();
                    transcript = tail.chars().rev().collect();
                }
                utterances.push(json!({
                    "round": round,
                    "participant": participant,
                    "text": text,
                }));
            }
        }

        let synthesis = if spec.synthesis {
            let prompt = format!(
                "根据以下讨论，给出最终结论和可执行方案，分点说明：\n\n主题/任务：{topic}\n\n\
                 讨论记录：\n{transcript}"
            );
            let output = self.execute_text(project_id, prompt).await?;
            output
                .get("text")
                .and_then(Value::as_str)
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
        } else {
            None
        };

        Ok(json!({
            "text": synthesis.clone().unwrap_or_else(|| transcript.clone()),
            "transcript": transcript,
            "synthesis": synthesis,
            "outputs": utterances,
            "count": utterances.len(),
        }))
    }

    async fn execute_text(&self, project_id: ProjectId, prompt: String) -> Result<Value, AppError> {
        let job = Job::new(
            JobId::new(),
            project_id,
            sdw_domain::job::JobKind::Text,
            json!({ "prompt": prompt }),
        )?;
        self.executor
            .execute(&job)
            .await
            .map_err(|error| node_error("discussion", error))
    }

    fn publish(&self, project_id: Option<ProjectId>) {
        self.events
            .publish(EventTopic::Workflows, project_id.map(|p| p.to_string()));
    }
}

/// 递归渲染 options 里的模板字符串（首帧素材 id 等也支持 `{{n1.asset_id}}`）。
fn render_json(
    value: &Value,
    doc: &WorkflowDoc,
    vars: &BTreeMap<String, String>,
) -> Result<Value, AppError> {
    Ok(match value {
        Value::String(text) if text.contains("{{") => Value::String(doc.render(text, vars)?),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| render_json(item, doc, vars))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| Ok((key.clone(), render_json(item, doc, vars)?)))
                .collect::<Result<Map<String, Value>, AppError>>()?,
        ),
        other => other.clone(),
    })
}

fn skip_reason(
    doc: &WorkflowDoc,
    node: &WorkflowNode,
    vars: &BTreeMap<String, String>,
    skipped: &BTreeSet<String>,
) -> Result<Option<String>, AppError> {
    if let Some(dep) = node.depends_on.iter().find(|dep| skipped.contains(*dep)) {
        return Ok(Some(format!("依赖节点 {dep} 被跳过")));
    }
    if let Some(condition) = &node.when {
        if !doc.eval_when(condition, vars)? {
            return Ok(Some("条件不满足".into()));
        }
    }
    Ok(None)
}

fn apply_node_vars(vars: &mut BTreeMap<String, String>, id: &str, value: &Value) {
    for key in ["text", "asset_id", "hash", "mime", "model"] {
        if let Some(text) = value.get(key).and_then(Value::as_str) {
            vars.insert(format!("{id}.{key}"), text.to_string());
        }
    }
    let flat = value
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| value.to_string());
    vars.insert(id.to_string(), flat);
    if let Some(outputs) = value.get("outputs") {
        vars.insert(format!("{id}.outputs"), outputs.to_string());
    }
}

fn summarize_instances(mut instances: Vec<Value>) -> Value {
    let count = instances.len();
    let mut value = if count == 1 {
        instances.remove(0)
    } else {
        json!({})
    };
    // 单实例也保留 outputs，便于下游统一用 `{{id.outputs}}`。
    let outputs = if count == 1 {
        vec![value.clone()]
    } else {
        std::mem::take(&mut instances)
    };
    if count > 1 {
        let texts: Vec<String> = outputs
            .iter()
            .filter_map(|item| item.get("text").and_then(Value::as_str))
            .map(str::to_string)
            .collect();
        if !texts.is_empty() {
            value["text"] = Value::String(texts.join("\n"));
        }
        if let Some(asset) = outputs
            .iter()
            .find_map(|item| item.get("asset_id").and_then(Value::as_str))
        {
            value["asset_id"] = Value::String(asset.to_string());
        }
    }
    value["outputs"] = Value::Array(outputs);
    value["count"] = json!(count);
    value
}

fn node_error(node: &str, error: ExecutorError) -> AppError {
    match error {
        ExecutorError::Unavailable(message) => {
            AppError::unavailable(format!("节点 {node} 不可用: {message}"))
        }
        ExecutorError::Failed(message) => {
            AppError::internal(format!("节点 {node} 执行失败: {message}"))
        }
        ExecutorError::Cancelled => AppError::unavailable("工作流已取消"),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use async_trait::async_trait;
    use uuid::Uuid;

    use sdw_domain::job::JobKind;
    use sdw_domain::project::Project;

    use super::*;
    use crate::ports::RepoResult;

    #[derive(Default)]
    struct Workflows {
        rows: Mutex<BTreeMap<String, Workflow>>,
    }

    impl WorkflowRepo for Workflows {
        fn insert(&self, workflow: &Workflow) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(workflow.id.to_string(), workflow.clone());
            Ok(())
        }
        fn update(&self, workflow: &Workflow, expected_revision: i64) -> RepoResult<bool> {
            let mut rows = self.rows.lock().unwrap();
            let Some(current) = rows.get(&workflow.id.to_string()) else {
                return Ok(false);
            };
            if current.revision != expected_revision {
                return Ok(false);
            }
            rows.insert(workflow.id.to_string(), workflow.clone());
            Ok(true)
        }
        fn get(&self, id: &WorkflowId) -> RepoResult<Option<Workflow>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn list(
            &self,
            project_id: &ProjectId,
            limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<Workflow>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|workflow| workflow.project_id == *project_id)
                .take(limit)
                .cloned()
                .collect())
        }
        fn delete(&self, id: &WorkflowId) -> RepoResult<bool> {
            Ok(self.rows.lock().unwrap().remove(&id.to_string()).is_some())
        }
    }

    #[derive(Default)]
    struct Runs {
        rows: Mutex<BTreeMap<String, WorkflowRun>>,
    }

    impl WorkflowRunRepo for Runs {
        fn insert(&self, run: &WorkflowRun) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(run.id.to_string(), run.clone());
            Ok(())
        }
        fn update(&self, run: &WorkflowRun) -> RepoResult<bool> {
            let mut rows = self.rows.lock().unwrap();
            let Some(current) = rows.get(&run.id.to_string()) else {
                return Ok(false);
            };
            if current.state.is_terminal() {
                return Ok(false);
            }
            rows.insert(run.id.to_string(), run.clone());
            Ok(true)
        }
        fn get(&self, id: &WorkflowRunId) -> RepoResult<Option<WorkflowRun>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn list(
            &self,
            workflow_id: &WorkflowId,
            limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<WorkflowRun>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|run| run.workflow_id == *workflow_id)
                .take(limit)
                .cloned()
                .collect())
        }
        fn request_cancel(&self, id: &WorkflowRunId) -> RepoResult<bool> {
            let mut rows = self.rows.lock().unwrap();
            let Some(run) = rows.get_mut(&id.to_string()) else {
                return Ok(false);
            };
            if run.state.is_terminal() {
                return Ok(false);
            }
            if run.state == WorkflowRunState::Queued {
                run.state = WorkflowRunState::Cancelled;
                run.finished_at = Some(sdw_domain::time::now_ms());
            } else {
                run.cancel_requested = true;
            }
            Ok(true)
        }

        fn interrupt_unfinished(&self) -> RepoResult<usize> {
            let mut count = 0;
            for run in self.rows.lock().unwrap().values_mut() {
                if !run.state.is_terminal() {
                    run.interrupt().ok();
                    count += 1;
                }
            }
            Ok(count)
        }
    }

    struct Projects {
        project: Project,
    }

    impl ProjectRepo for Projects {
        fn insert(&self, _project: &Project) -> RepoResult<()> {
            Ok(())
        }
        fn update(&self, _project: &Project) -> RepoResult<()> {
            Ok(())
        }
        fn get(&self, id: &ProjectId) -> RepoResult<Option<Project>> {
            Ok((self.project.id == *id).then(|| self.project.clone()))
        }
        fn list(&self, _limit: usize, _after: Option<&str>) -> RepoResult<Vec<Project>> {
            Ok(vec![self.project.clone()])
        }
        fn delete(&self, _id: &ProjectId) -> RepoResult<()> {
            Ok(())
        }
    }

    type JobHook = Box<dyn Fn(usize) + Send + Sync>;

    #[derive(Default)]
    struct Executor {
        jobs: Mutex<Vec<Job>>,
        fail_on: Option<String>,
        on_job: Mutex<Option<JobHook>>,
    }

    #[async_trait]
    impl JobExecutor for Executor {
        async fn execute(&self, job: &Job) -> Result<Value, ExecutorError> {
            let index = {
                let mut jobs = self.jobs.lock().unwrap();
                jobs.push(job.clone());
                jobs.len() - 1
            };
            if let Some(hook) = self.on_job.lock().unwrap().as_ref() {
                hook(index);
            }
            let prompt = job.input["prompt"].as_str().unwrap_or_default().to_string();
            if self
                .fail_on
                .as_ref()
                .is_some_and(|needle| prompt.contains(needle))
            {
                return Err(ExecutorError::Failed("模拟失败".into()));
            }
            Ok(match job.kind {
                JobKind::Text => json!({"text": format!("T:{prompt}")}),
                _ => json!({"asset_id": "asset-1", "hash": "h", "mime": "image/png"}),
            })
        }
    }

    fn project() -> Project {
        Project::new(ProjectId::new(), "demo", format!("/tmp/{}", Uuid::new_v4())).unwrap()
    }

    fn service(executor: Arc<Executor>) -> (WorkflowService, ProjectId, Arc<Workflows>, Arc<Runs>) {
        let workflows = Arc::new(Workflows::default());
        let runs = Arc::new(Runs::default());
        let project = project();
        let project_id = project.id;
        let service = WorkflowService::new(
            workflows.clone(),
            runs.clone(),
            Arc::new(Projects { project }),
            executor,
            Arc::new(Events::default()),
        );
        (service, project_id, workflows, runs)
    }

    #[derive(Default)]
    struct Events {
        count: Mutex<usize>,
    }

    impl crate::ports::EventSink for Events {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {
            *self.count.lock().unwrap() += 1;
        }
    }

    fn node(id: &str) -> WorkflowNode {
        WorkflowNode {
            id: id.into(),
            kind: JobKind::Text,
            prompt: "写 {id}".replace("{id}", id),
            ..WorkflowNode::default()
        }
    }

    #[tokio::test]
    async fn runs_text_nodes_in_dependency_order_with_templates() {
        let executor = Arc::new(Executor::default());
        let (service, p, _workflows, _runs) = service(executor.clone());
        let mut second = node("n2");
        second.prompt = "基于：{{n1.text}}".into();
        second.depends_on = vec!["n1".into()];
        let workflow = service
            .create(NewWorkflow {
                project_id: p,
                name: "demo".into(),
                doc: WorkflowDoc {
                    nodes: vec![node("n1"), second],
                },
            })
            .unwrap();
        let run = service
            .start_run(workflow.id, json!({"topic": "猫"}))
            .unwrap();
        let run = service.run(run.id).await.unwrap();
        assert_eq!(run.state, WorkflowRunState::Succeeded);
        let output = &run.output["nodes"];
        assert_eq!(output["n1"]["text"], "T:写 n1");
        assert_eq!(output["n2"]["text"], "T:基于：T:写 n1");
        let jobs = executor.jobs.lock().unwrap();
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[1].input["prompt"], "基于：T:写 n1");
    }

    #[tokio::test]
    async fn conditions_skip_nodes_and_block_dependents() {
        let executor = Arc::new(Executor::default());
        let (service, p, _workflows, _runs) = service(executor.clone());
        let mut cond = node("n2");
        cond.prompt = "画猫".into();
        cond.when = Some("{{n1.text}} contains 猫".into());
        cond.depends_on = vec!["n1".into()];
        let mut child = node("n3");
        child.depends_on = vec!["n2".into()];
        let workflow = service
            .create(NewWorkflow {
                project_id: p,
                name: "cond".into(),
                doc: WorkflowDoc {
                    nodes: vec![node("n1"), cond, child],
                },
            })
            .unwrap();
        let run = service.start_run(workflow.id, json!({})).unwrap();
        let run = service.run(run.id).await.unwrap();
        assert_eq!(run.state, WorkflowRunState::Succeeded);
        assert_eq!(run.output["nodes"]["n1"]["text"], "T:写 n1");
        // n1 的输出不含“猫”，但 contains 检查的是 n1.text（T:写 n1），所以跳过。
        assert_eq!(run.output["nodes"]["n2"]["skipped"], true);
        assert_eq!(run.output["nodes"]["n3"]["skipped"], true);
        assert_eq!(executor.jobs.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn matrix_runs_once_per_combo_and_collects_outputs() {
        let executor = Arc::new(Executor::default());
        let (service, p, _workflows, _runs) = service(executor.clone());
        let mut matrix = node("n2");
        matrix.prompt = "画 {{style}} 的 {{item}}".into();
        matrix
            .matrix
            .insert("style".into(), vec!["水彩".into(), "油画".into()]);
        let workflow = service
            .create(NewWorkflow {
                project_id: p,
                name: "matrix".into(),
                doc: WorkflowDoc {
                    nodes: vec![node("n1"), matrix],
                },
            })
            .unwrap();
        let run = service.start_run(workflow.id, json!({})).unwrap();
        let run = service.run(run.id).await.unwrap();
        let outputs = run.output["nodes"]["n2"]["outputs"].as_array().unwrap();
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0]["text"], "T:画 水彩 的 水彩");
        assert_eq!(outputs[1]["text"], "T:画 油画 的 油画");
        assert_eq!(run.output["nodes"]["n2"]["count"], 2);
    }

    #[tokio::test]
    async fn options_templates_resolve_previous_assets() {
        let executor = Arc::new(Executor::default());
        let (service, p, _workflows, _runs) = service(executor.clone());
        let mut first = node("n1");
        first.kind = JobKind::Image;
        first.prompt = "先出图".into();
        let mut video = node("n2");
        video.kind = JobKind::Video;
        video.prompt = "让画面动起来".into();
        video.depends_on = vec!["n1".into()];
        video.options = json!({"first_frame_asset_id": "{{n1.asset_id}}"});
        let workflow = service
            .create(NewWorkflow {
                project_id: p,
                name: "first-frame".into(),
                doc: WorkflowDoc {
                    nodes: vec![first, video],
                },
            })
            .unwrap();
        let run = service.start_run(workflow.id, json!({})).unwrap();
        let run = service.run(run.id).await.unwrap();
        assert_eq!(run.state, WorkflowRunState::Succeeded);
        let jobs = executor.jobs.lock().unwrap();
        assert_eq!(jobs[1].kind, JobKind::Video);
        assert_eq!(jobs[1].input["first_frame_asset_id"], "asset-1");
    }

    #[tokio::test]
    async fn discussion_runs_participants_rounds_and_synthesis() {
        let executor = Arc::new(Executor::default());
        let (service, p, _workflows, _runs) = service(executor.clone());
        let mut discuss = node("n1");
        discuss.prompt = "设计一个雨夜追逐镜头".into();
        discuss.discussion = Some(sdw_domain::workflow::DiscussionSpec {
            participants: vec!["导演".into(), "摄影".into()],
            rounds: 2,
            synthesis: true,
        });
        let workflow = service
            .create(NewWorkflow {
                project_id: p,
                name: "discuss".into(),
                doc: WorkflowDoc {
                    nodes: vec![discuss],
                },
            })
            .unwrap();
        let run = service.start_run(workflow.id, json!({})).unwrap();
        let run = service.run(run.id).await.unwrap();
        assert_eq!(run.state, WorkflowRunState::Succeeded);
        let node = &run.output["nodes"]["n1"];
        assert_eq!(node["count"], 4);
        assert_eq!(node["outputs"].as_array().unwrap().len(), 4);
        assert!(node["synthesis"].as_str().unwrap().contains("根据以下讨论"));
        // 2 人 × 2 轮 + 1 次总结。
        let jobs = executor.jobs.lock().unwrap();
        assert_eq!(jobs.len(), 5);
        assert!(jobs[4].input["prompt"]
            .as_str()
            .unwrap()
            .contains("讨论记录"));
    }

    #[tokio::test]
    async fn executor_failure_marks_run_failed() {
        let executor = Arc::new(Executor {
            fail_on: Some("boom".into()),
            ..Executor::default()
        });
        let (service, p, _workflows, _runs) = service(executor.clone());
        let mut bad = node("n2");
        bad.prompt = "boom".into();
        let workflow = service
            .create(NewWorkflow {
                project_id: p,
                name: "fail".into(),
                doc: WorkflowDoc {
                    nodes: vec![node("n1"), bad],
                },
            })
            .unwrap();
        let run = service.start_run(workflow.id, json!({})).unwrap();
        let run = service.run(run.id).await.unwrap();
        assert_eq!(run.state, WorkflowRunState::Failed);
        assert!(run.error.unwrap().contains("n2"));
    }

    #[tokio::test]
    async fn queued_run_can_be_cancelled_before_execution() {
        let executor = Arc::new(Executor::default());
        let (service, p, _workflows, _runs) = service(executor.clone());
        let workflow = service
            .create(NewWorkflow {
                project_id: p,
                name: "cancel".into(),
                doc: WorkflowDoc {
                    nodes: vec![node("n1")],
                },
            })
            .unwrap();
        let run = service.start_run(workflow.id, json!({})).unwrap();
        let cancelled = service.request_cancel(run.id).unwrap();
        assert_eq!(cancelled.state, WorkflowRunState::Cancelled);
        let after = service.run(run.id).await.unwrap();
        assert_eq!(after.state, WorkflowRunState::Cancelled);
        assert!(executor.jobs.lock().unwrap().is_empty());
        // 终态不能再取消。
        assert!(service.request_cancel(run.id).is_err());
    }

    #[tokio::test]
    async fn running_run_stops_after_current_node_when_cancelled() {
        let executor = Arc::new(Executor::default());
        let (service, p, _workflows, runs) = service(executor.clone());
        let mut second = node("n2");
        second.depends_on = vec!["n1".into()];
        let mut third = node("n3");
        third.depends_on = vec!["n2".into()];
        let workflow = service
            .create(NewWorkflow {
                project_id: p,
                name: "cancel-mid".into(),
                doc: WorkflowDoc {
                    nodes: vec![node("n1"), second, third],
                },
            })
            .unwrap();
        let run = service.start_run(workflow.id, json!({})).unwrap();
        let run_id = run.id;
        let repo: Arc<dyn WorkflowRunRepo> = runs.clone();
        *executor.on_job.lock().unwrap() = Some(Box::new(move |index| {
            if index == 0 {
                repo.request_cancel(&run_id).unwrap();
            }
        }));

        let done = service.run(run.id).await.unwrap();
        assert_eq!(done.state, WorkflowRunState::Cancelled);
        assert_eq!(done.output["cancelled"], true);
        // 只执行了第一个节点。
        assert_eq!(executor.jobs.lock().unwrap().len(), 1);
        assert_eq!(done.output["nodes"]["n1"]["text"], "T:写 n1");
    }

    #[tokio::test]
    async fn retry_requeues_terminal_run_with_snapshot() {
        let executor = Arc::new(Executor {
            fail_on: Some("boom".into()),
            ..Executor::default()
        });
        let (service, p, _workflows, _runs) = service(executor.clone());
        let mut bad = node("n1");
        bad.prompt = "boom".into();
        let workflow = service
            .create(NewWorkflow {
                project_id: p,
                name: "retry".into(),
                doc: WorkflowDoc { nodes: vec![bad] },
            })
            .unwrap();
        let first = service.start_run(workflow.id, json!({"x": 1})).unwrap();
        let failed = service.run(first.id).await.unwrap();
        assert_eq!(failed.state, WorkflowRunState::Failed);

        let retried = service.retry(first.id).unwrap();
        assert_ne!(retried.id, first.id);
        assert_eq!(retried.state, WorkflowRunState::Queued);
        assert_eq!(retried.input["x"], 1);
        assert_eq!(retried.doc, failed.doc);
        assert!(service.retry(retried.id).is_err());
        let again = service.run(retried.id).await.unwrap();
        assert_eq!(again.state, WorkflowRunState::Failed);
    }

    #[tokio::test]
    async fn update_checks_revision_and_delete_removes() {
        let executor = Arc::new(Executor::default());
        let (service, p, _workflows, _runs) = service(executor);
        let workflow = service
            .create(NewWorkflow {
                project_id: p,
                name: "demo".into(),
                doc: WorkflowDoc {
                    nodes: vec![node("n1")],
                },
            })
            .unwrap();
        let updated = service
            .update(workflow.id, 1, Some("改名".into()), None)
            .unwrap();
        assert_eq!(updated.revision, 2);
        assert!(service
            .update(workflow.id, 1, Some("旧".into()), None)
            .is_err());
        assert!(service.delete(workflow.id).unwrap());
        assert!(service.get(workflow.id).is_err());
    }
}
