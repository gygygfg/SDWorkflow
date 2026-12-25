use std::sync::Arc;

use sdw_domain::events::EventTopic;
use sdw_domain::ids::AgentSessionId;
use sdw_domain::ids::{JobId, ProjectId};
use sdw_domain::job::{Job, JobKind, JobState};

use crate::error::AppError;
use crate::page::{clamp_limit, finish, Page};
use crate::ports::{JobRepo, SharedEventSink};
use crate::worker::JobTerminalHook;

/// Agent 创建/修改作业时写入的系统关联字段；外部输入不允许伪造。
pub const AGENT_SESSION_ID_KEY: &str = "agent_session_id";
/// 审阅修改作业要追加到的素材版本槽；外部输入不允许伪造。
pub const REVISION_ASSET_ID_KEY: &str = "revision_asset_id";

#[derive(Debug, Clone, PartialEq)]
pub struct NewJob {
    pub project_id: ProjectId,
    pub kind: JobKind,
    pub input: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobQueueSnapshot {
    pub queued: usize,
    pub running: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub cancelled: usize,
    pub total: usize,
    pub active: Vec<Job>,
}

/// 一次最多批量取消多少个作业。
pub const MAX_BATCH_JOBS: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchCancelItem {
    pub job_id: JobId,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchCancelOutcome {
    pub items: Vec<BatchCancelItem>,
    pub ok_count: usize,
    pub failed_count: usize,
}

pub struct JobService {
    repo: Arc<dyn JobRepo>,
    events: SharedEventSink,
    terminal_hooks: Vec<Arc<dyn JobTerminalHook>>,
}

impl JobService {
    pub fn new(repo: Arc<dyn JobRepo>, events: SharedEventSink) -> Self {
        Self {
            repo,
            events,
            terminal_hooks: Vec::new(),
        }
    }

    pub fn with_terminal_hook(mut self, hook: Arc<dyn JobTerminalHook>) -> Self {
        self.terminal_hooks.push(hook);
        self
    }

    pub fn create(&self, input: NewJob) -> Result<Job, AppError> {
        if has_system_internal_keys(&input.input) {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "作业输入包含系统保留字段，不能由外部创建",
            )));
        }
        self.insert_new(input)
    }

    /// Agent 工具创建作业：由系统写入会话关联，终态后把结果消息送回该会话。
    pub fn create_for_agent(
        &self,
        mut input: NewJob,
        session_id: AgentSessionId,
    ) -> Result<Job, AppError> {
        if has_system_internal_keys(&input.input) {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "作业输入包含系统保留字段，不能由 Agent 工具伪造",
            )));
        }
        let object = input.input.as_object_mut().ok_or_else(|| {
            AppError::Domain(sdw_domain::DomainError::validation(
                "作业输入必须是 JSON 对象",
            ))
        })?;
        object.insert(
            AGENT_SESSION_ID_KEY.into(),
            serde_json::Value::String(session_id.to_string()),
        );
        self.insert_new(input)
    }

    /// 系统内部任务入口（例如审阅自动检查）。这些输入字段不接受用户或 Agent 写入。
    pub fn create_internal(&self, input: NewJob) -> Result<Job, AppError> {
        self.insert_new(input)
    }

    fn insert_new(&self, input: NewJob) -> Result<Job, AppError> {
        let input_value = prepare_job_input(input.kind, input.input)?;
        let job = Job::new(JobId::new(), input.project_id, input.kind, input_value)?;
        self.repo.insert(&job)?;
        self.events
            .publish(EventTopic::Jobs, Some(job.project_id.to_string()));
        Ok(job)
    }

    pub fn list(
        &self,
        project_id: Option<ProjectId>,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<Page<Job>, AppError> {
        let limit = clamp_limit(limit);
        let items = self.repo.list(project_id.as_ref(), limit + 1, cursor)?;
        Ok(finish(items, limit, |j| j.id.to_string()))
    }

    /// 队列概览：各状态数量 + 排队/运行中的作业（快照用）。
    pub fn snapshot(&self) -> Result<JobQueueSnapshot, AppError> {
        let jobs = self.repo.list(None, 10_000, None)?;
        let count = |state: JobState| jobs.iter().filter(|job| job.state == state).count();
        let active = jobs
            .iter()
            .filter(|job| job.state == JobState::Queued || job.state == JobState::Running)
            .take(50)
            .cloned()
            .collect();
        Ok(JobQueueSnapshot {
            queued: count(JobState::Queued),
            running: count(JobState::Running),
            succeeded: count(JobState::Succeeded),
            failed: count(JobState::Failed),
            cancelled: count(JobState::Cancelled),
            total: jobs.len(),
            active,
        })
    }

    pub fn get(&self, id: JobId) -> Result<Job, AppError> {
        self.repo
            .get(&id)?
            .ok_or_else(|| AppError::not_found(format!("作业 {id} 不存在")))
    }

    pub fn claim(&self, id: JobId) -> Result<Job, AppError> {
        let mut job = self.get(id)?;
        job.claim()?;
        self.save(&job)?;
        Ok(job)
    }

    pub fn complete(&self, id: JobId, output: serde_json::Value) -> Result<Job, AppError> {
        let mut job = self.get(id)?;
        job.succeed(output)?;
        self.save(&job)?;
        Ok(job)
    }

    pub fn fail(&self, id: JobId, error: impl Into<String>) -> Result<Job, AppError> {
        let mut job = self.get(id)?;
        job.fail(error)?;
        self.save(&job)?;
        Ok(job)
    }

    /// 用户取消排队中/运行中的作业。终态作业会返回冲突，不会原地改状态。
    /// 批量取消：只处理传入 id，逐项返回结果；终态/不存在只记在该项。
    pub fn cancel_many(&self, ids: &[JobId]) -> Result<BatchCancelOutcome, AppError> {
        if ids.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "至少选择一个作业",
            )));
        }
        if ids.len() > MAX_BATCH_JOBS {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!("一次最多取消 {MAX_BATCH_JOBS} 个作业"),
            )));
        }
        let mut unique = std::collections::HashSet::new();
        for id in ids {
            if !unique.insert(*id) {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    format!("作业 {id} 重复出现"),
                )));
            }
        }
        let mut items = Vec::with_capacity(ids.len());
        for id in ids {
            match self.cancel(*id) {
                Ok(_) => items.push(BatchCancelItem {
                    job_id: *id,
                    error: None,
                }),
                Err(error) => items.push(BatchCancelItem {
                    job_id: *id,
                    error: Some(error.to_string()),
                }),
            }
        }
        let ok_count = items.iter().filter(|item| item.error.is_none()).count();
        let failed_count = items.len() - ok_count;
        Ok(BatchCancelOutcome {
            items,
            ok_count,
            failed_count,
        })
    }

    pub fn cancel(&self, id: JobId) -> Result<Job, AppError> {
        let mut job = self.get(id)?;
        job.cancel()?;
        self.save(&job)?;
        Ok(job)
    }

    /// 删除作业记录。必须显式二次确认；运行中的作业要先取消，避免和 worker 竞争。
    pub fn delete(&self, id: JobId, confirm: bool) -> Result<(), AppError> {
        if !confirm {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "删除作业需要二次确认",
            )));
        }
        let job = self.get(id)?;
        if has_review_internal_keys(&job.input) {
            return Err(AppError::conflict("自动检查作业由系统管理，不能手动删除"));
        }
        if job.state == JobState::Running {
            return Err(AppError::conflict("运行中的作业请先取消，再删除"));
        }
        if !self.repo.delete(&id)? {
            return Err(AppError::conflict(format!(
                "作业 {id} 状态已变化或不存在，请刷新后重试"
            )));
        }
        self.events
            .publish(EventTopic::Jobs, Some(job.project_id.to_string()));
        Ok(())
    }

    /// 失败作业重做：保留原失败记录，创建一条新的 queued 作业。
    pub fn retry(
        &self,
        id: JobId,
        modified_input: Option<serde_json::Value>,
    ) -> Result<Job, AppError> {
        let original = self.get(id)?;
        if original.state != JobState::Failed {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "只有失败的作业可以修改并重做",
            )));
        }
        let changed = modified_input
            .as_ref()
            .is_some_and(|input| input != &original.input);
        let mut input = modified_input.unwrap_or_else(|| original.input.clone());
        let mut object = input.as_object().cloned().ok_or_else(|| {
            AppError::Domain(sdw_domain::DomainError::validation(
                "重做作业输入必须是 JSON 对象",
            ))
        })?;
        if let Some(original_object) = original.input.as_object() {
            if !object.contains_key("prompt_session_id") {
                if let Some(session_id) = original_object.get("prompt_session_id") {
                    object.insert("prompt_session_id".into(), session_id.clone());
                } else {
                    object.insert(
                        "prompt_session_id".into(),
                        serde_json::Value::String(AgentSessionId::new().to_string()),
                    );
                }
            }
        }
        object.remove("revision_request");
        if changed {
            object.insert(
                "revision_of".into(),
                serde_json::Value::String(original.id.to_string()),
            );
            let original_prompt = original
                .input
                .get("prompt")
                .and_then(serde_json::Value::as_str)
                .map(str::trim);
            let revised_prompt = object
                .get("prompt")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|prompt| !prompt.is_empty() && Some(*prompt) != original_prompt);
            if let Some(prompt) = revised_prompt {
                object.insert(
                    "revision_request".into(),
                    serde_json::Value::String(prompt.to_string()),
                );
            }
        }
        input = serde_json::Value::Object(object);
        if has_review_internal_keys(&input) {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "自动检查作业由系统管理，不能手动重做",
            )));
        }
        self.insert_new(NewJob {
            project_id: original.project_id,
            kind: original.kind,
            input,
        })
    }

    /// Agent 修改作业：把改动合并进原输入，并自动重新排队。
    ///
    /// 原作业仍在排队或执行时先置为 cancelled；旧 worker 的结果会因终态保护被丢弃。
    /// 已结束的作业保留原记录，新版本作为 queued 作业进入队列。
    pub fn revise(
        &self,
        project_id: ProjectId,
        id: JobId,
        patch: serde_json::Value,
    ) -> Result<(Job, Job), AppError> {
        self.revise_inner(project_id, id, patch, None)
    }

    /// Agent 修改作业：新版本继续绑定当前 Agent 会话，终态后自动回报结果。
    pub fn revise_for_agent(
        &self,
        project_id: ProjectId,
        id: JobId,
        patch: serde_json::Value,
        session_id: AgentSessionId,
    ) -> Result<(Job, Job), AppError> {
        self.revise_inner(project_id, id, patch, Some(session_id))
    }

    fn revise_inner(
        &self,
        project_id: ProjectId,
        id: JobId,
        patch: serde_json::Value,
        agent_session: Option<AgentSessionId>,
    ) -> Result<(Job, Job), AppError> {
        let original = self.get(id)?;
        if original.project_id != project_id {
            return Err(AppError::not_found(format!("作业 {id} 不存在")));
        }
        if has_review_internal_keys(&original.input) {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "自动检查作业由系统管理，不能通过 Agent 修改",
            )));
        }
        let patch = patch
            .as_object()
            .ok_or_else(|| {
                AppError::Domain(sdw_domain::DomainError::validation(
                    "作业修改内容必须是 JSON 对象",
                ))
            })?
            .clone();
        if patch.keys().any(|key| is_system_internal_key(key)) {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "作业修改包含系统保留字段，已拒绝",
            )));
        }
        let mut input = original.input.as_object().cloned().unwrap_or_default();
        let old_prompt = input.get("prompt").cloned();
        input.extend(patch);
        if let Some(session_id) = agent_session {
            input.insert(
                AGENT_SESSION_ID_KEY.into(),
                serde_json::Value::String(session_id.to_string()),
            );
        }
        let new_prompt = input
            .get("prompt")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|prompt| !prompt.is_empty());
        if new_prompt.is_some() && input.get("prompt").cloned() != old_prompt {
            input.insert(
                "revision_request".into(),
                serde_json::Value::String(new_prompt.unwrap_or_default().to_string()),
            );
        }
        let mut input = serde_json::Value::Object(input);
        if input != original.input {
            if let Some(object) = input.as_object_mut() {
                object.insert(
                    "revision_of".into(),
                    serde_json::Value::String(original.id.to_string()),
                );
            }
        }
        input = prepare_job_input(original.kind, input)?;
        let queued = Job::new(JobId::new(), project_id, original.kind, input)?;
        if !original.state.is_terminal() {
            self.cancel(id)?;
        }
        self.repo.insert(&queued)?;
        self.publish(&queued);
        Ok((queued, original))
    }

    fn save(&self, job: &Job) -> Result<(), AppError> {
        if !self.repo.update(job)? {
            return Err(AppError::conflict(format!(
                "作业 {} 状态已变化（可能已完成/取消），请刷新后重试",
                job.id
            )));
        }
        if job.state.is_terminal() {
            for hook in &self.terminal_hooks {
                hook.on_terminal(job);
            }
        }
        self.publish(job);
        Ok(())
    }

    fn publish(&self, job: &Job) {
        self.events
            .publish(EventTopic::Jobs, Some(job.project_id.to_string()));
    }
}

fn has_review_internal_keys(input: &serde_json::Value) -> bool {
    input
        .as_object()
        .is_some_and(|object| object.keys().any(|key| is_review_internal_key(key)))
}

fn has_system_internal_keys(input: &serde_json::Value) -> bool {
    input
        .as_object()
        .is_some_and(|object| object.keys().any(|key| is_system_internal_key(key)))
}

fn is_system_internal_key(key: &str) -> bool {
    is_review_internal_key(key) || matches!(key, AGENT_SESSION_ID_KEY | REVISION_ASSET_ID_KEY)
}

fn is_review_internal_key(key: &str) -> bool {
    matches!(
        key,
        crate::review_check::REVIEW_AUTO_CHECK_KEY
            | crate::review_check::REVIEW_SESSION_ID_KEY
            | crate::review_check::REVIEW_SAMPLE_INTERVAL_KEY
    )
}

fn prepare_job_input(
    kind: JobKind,
    input: serde_json::Value,
) -> Result<serde_json::Value, AppError> {
    if !matches!(kind, JobKind::Image | JobKind::Video) {
        return Ok(input);
    }
    let mut object = input.as_object().cloned().ok_or_else(|| {
        AppError::Domain(sdw_domain::DomainError::validation(
            "作业输入必须是 JSON 对象",
        ))
    })?;
    object
        .entry("prompt_session_id")
        .or_insert_with(|| serde_json::Value::String(AgentSessionId::new().to_string()));
    Ok(serde_json::Value::Object(object))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use sdw_domain::ids::AssetId;
    use sdw_domain::job::JobState;
    use serde_json::json;

    use super::*;
    use crate::ports::{RepoResult, SharedJobRepo};

    #[derive(Default)]
    struct FakeJobRepo {
        rows: Mutex<BTreeMap<String, Job>>,
    }

    impl JobRepo for FakeJobRepo {
        fn insert(&self, job: &Job) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(job.id.to_string(), job.clone());
            Ok(())
        }

        fn list(
            &self,
            project_id: Option<&ProjectId>,
            limit: usize,
            after: Option<&str>,
        ) -> RepoResult<Vec<Job>> {
            let rows = self.rows.lock().unwrap();
            Ok(rows
                .values()
                .filter(|j| project_id.map(|p| j.project_id == *p).unwrap_or(true))
                .filter(|j| after.map(|a| j.id.to_string().as_str() > a).unwrap_or(true))
                .take(limit)
                .cloned()
                .collect())
        }

        fn get(&self, id: &JobId) -> RepoResult<Option<Job>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }

        fn update(&self, job: &Job) -> RepoResult<bool> {
            let mut rows = self.rows.lock().unwrap();
            if !rows.contains_key(&job.id.to_string()) {
                return Ok(false);
            }
            rows.insert(job.id.to_string(), job.clone());
            Ok(true)
        }

        fn claim_next(&self) -> RepoResult<Option<Job>> {
            let mut rows = self.rows.lock().unwrap();
            let Some(mut job) = rows
                .values()
                .find(|job| job.state == JobState::Queued)
                .cloned()
            else {
                return Ok(None);
            };
            job.claim()
                .map_err(|e| crate::ports::RepoError::Other(e.to_string()))?;
            rows.insert(job.id.to_string(), job.clone());
            Ok(Some(job))
        }

        fn delete(&self, id: &JobId) -> RepoResult<bool> {
            let mut rows = self.rows.lock().unwrap();
            let Some(job) = rows.get(&id.to_string()) else {
                return Ok(false);
            };
            if job.state == JobState::Running {
                return Ok(false);
            }
            rows.remove(&id.to_string());
            Ok(true)
        }
    }

    #[derive(Default)]
    struct FakeEvents {
        count: Mutex<usize>,
    }

    impl crate::ports::EventSink for FakeEvents {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {
            *self.count.lock().unwrap() += 1;
        }
    }

    fn service() -> (JobService, SharedJobRepo) {
        let repo: SharedJobRepo = Arc::new(FakeJobRepo::default());
        let events = Arc::new(FakeEvents::default());
        (JobService::new(repo.clone(), events), repo)
    }

    #[test]
    fn create_claim_complete_flow() {
        let (svc, _) = service();
        let job = svc
            .create(NewJob {
                project_id: ProjectId::new(),
                kind: JobKind::Image,
                input: json!({"prompt": "cat"}),
            })
            .unwrap();
        assert_eq!(job.state, JobState::Queued);
        let running = svc.claim(job.id).unwrap();
        assert_eq!(running.state, JobState::Running);
        let done = svc.complete(job.id, json!({"asset_id": "a"})).unwrap();
        assert_eq!(done.state, JobState::Succeeded);
    }

    #[test]
    fn external_jobs_cannot_set_review_internal_fields_or_revise_checks() {
        let (svc, _) = service();
        let project_id = ProjectId::new();
        let error = svc
            .create(NewJob {
                project_id,
                kind: JobKind::Vision,
                input: json!({
                    "asset_id": AssetId::new().to_string(),
                    "review_auto_check": true
                }),
            })
            .unwrap_err();
        assert!(error.to_string().contains("系统保留字段"));

        let error = svc
            .create(NewJob {
                project_id,
                kind: JobKind::Image,
                input: json!({
                    "prompt": "cat",
                    "revision_asset_id": AssetId::new().to_string()
                }),
            })
            .unwrap_err();
        assert!(error.to_string().contains("系统保留字段"));

        let internal = svc
            .create_internal(NewJob {
                project_id,
                kind: JobKind::Vision,
                input: json!({
                    "asset_id": AssetId::new().to_string(),
                    "review_auto_check": true,
                    "review_session_id": AgentSessionId::new().to_string(),
                    "sample_interval_s": 0.2
                }),
            })
            .unwrap();
        let error = svc
            .revise(project_id, internal.id, json!({"prompt": "篡改检查"}))
            .unwrap_err();
        assert!(error.to_string().contains("自动检查作业"));
        let error = svc.delete(internal.id, true).unwrap_err();
        assert!(error.to_string().contains("不能手动删除"));
    }

    #[test]
    fn cannot_complete_a_queued_job() {
        let (svc, _) = service();
        let job = svc
            .create(NewJob {
                project_id: ProjectId::new(),
                kind: JobKind::Text,
                input: json!({}),
            })
            .unwrap();
        assert!(svc.complete(job.id, json!({})).is_err());
    }

    #[test]
    fn list_filters_by_project() {
        let (svc, _) = service();
        let p1 = ProjectId::new();
        let p2 = ProjectId::new();
        for _ in 0..3 {
            svc.create(NewJob {
                project_id: p1,
                kind: JobKind::Text,
                input: json!({}),
            })
            .unwrap();
        }
        svc.create(NewJob {
            project_id: p2,
            kind: JobKind::Text,
            input: json!({}),
        })
        .unwrap();
        let page = svc.list(Some(p1), 10, None).unwrap();
        assert_eq!(page.items.len(), 3);
        assert!(page.items.iter().all(|j| j.project_id == p1));
    }

    #[test]
    fn retry_creates_new_queued_job_and_keeps_original_failure() {
        let (svc, _) = service();
        let job = svc
            .create(NewJob {
                project_id: ProjectId::new(),
                kind: JobKind::Image,
                input: json!({"prompt": "old"}),
            })
            .unwrap();
        svc.claim(job.id).unwrap();
        svc.fail(job.id, "boom").unwrap();
        let retried = svc.retry(job.id, Some(json!({"prompt": "fixed"}))).unwrap();
        assert_ne!(retried.id, job.id);
        assert_eq!(retried.state, JobState::Queued);
        assert_eq!(retried.input["prompt"], "fixed");
        assert_eq!(svc.get(job.id).unwrap().state, JobState::Failed);
        assert!(svc.retry(JobId::new(), None).is_err());
    }

    #[test]
    fn delete_requires_confirmation_and_rejects_running() {
        let (svc, _) = service();
        let job = svc
            .create(NewJob {
                project_id: ProjectId::new(),
                kind: JobKind::Text,
                input: json!({"prompt": "delete me"}),
            })
            .unwrap();

        assert!(svc.delete(job.id, false).is_err());
        assert_eq!(svc.get(job.id).unwrap().state, JobState::Queued);

        svc.claim(job.id).unwrap();
        assert!(svc.delete(job.id, true).is_err());
        assert_eq!(svc.get(job.id).unwrap().state, JobState::Running);

        svc.cancel(job.id).unwrap();
        svc.delete(job.id, true).unwrap();
        assert!(svc.get(job.id).is_err());
    }

    #[test]
    fn retry_only_attaches_a_new_revision_when_the_prompt_changes() {
        let (svc, _) = service();
        let job = svc
            .create(NewJob {
                project_id: ProjectId::new(),
                kind: JobKind::Image,
                input: json!({"prompt": "原提示词", "seed": 1}),
            })
            .unwrap();
        svc.claim(job.id).unwrap();
        svc.fail(job.id, "boom").unwrap();

        let seed_only = svc
            .retry(job.id, Some(json!({"prompt": "原提示词", "seed": 2})))
            .unwrap();
        assert_eq!(
            seed_only.input["prompt_session_id"],
            job.input["prompt_session_id"]
        );
        assert_eq!(seed_only.input["revision_of"], job.id.to_string());
        assert!(seed_only.input.get("revision_request").is_none());

        svc.claim(seed_only.id).unwrap();
        svc.fail(seed_only.id, "boom again").unwrap();
        let revised = svc
            .retry(
                seed_only.id,
                Some(json!({
                    "prompt": "改版后的提示词",
                    "seed": 2,
                    "prompt_session_id": job.input["prompt_session_id"],
                    "revision_request": "旧改版要求",
                })),
            )
            .unwrap();
        assert_eq!(revised.input["revision_request"], "改版后的提示词");
        assert_eq!(revised.input["revision_of"], seed_only.id.to_string());
        assert_eq!(
            revised.input["prompt_session_id"],
            job.input["prompt_session_id"]
        );

        svc.claim(revised.id).unwrap();
        svc.fail(revised.id, "boom third").unwrap();
        let plain_retry = svc.retry(revised.id, None).unwrap();
        assert!(plain_retry.input.get("revision_request").is_none());
        assert_eq!(
            plain_retry.input["prompt_session_id"],
            job.input["prompt_session_id"]
        );
    }

    #[test]
    fn revise_cancels_running_job_and_queues_modified_replacement() {
        let (svc, _) = service();
        let project = ProjectId::new();
        let job = svc
            .create(NewJob {
                project_id: project,
                kind: JobKind::Image,
                input: json!({"prompt": "running", "seed": 1}),
            })
            .unwrap();
        svc.claim(job.id).unwrap();

        let (next, previous) = svc
            .revise(project, job.id, json!({"prompt": "new", "seed": 2}))
            .unwrap();
        assert_eq!(previous.id, job.id);
        assert_eq!(svc.get(job.id).unwrap().state, JobState::Cancelled);
        assert_eq!(next.state, JobState::Queued);
        assert_eq!(next.input["prompt"], "new");
        assert_eq!(next.input["seed"], 2);
        assert_eq!(next.input["revision_of"], job.id.to_string());
        assert_eq!(next.input["revision_request"], "new");
        assert!(svc
            .revise(ProjectId::new(), next.id, json!({"prompt": "x"}))
            .is_err());
    }
}
