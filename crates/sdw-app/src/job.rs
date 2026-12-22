use std::sync::Arc;

use sdw_domain::events::EventTopic;
use sdw_domain::ids::{JobId, ProjectId};
use sdw_domain::job::{Job, JobKind, JobState};

use crate::error::AppError;
use crate::page::{clamp_limit, finish, Page};
use crate::ports::{JobRepo, SharedEventSink};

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
}

impl JobService {
    pub fn new(repo: Arc<dyn JobRepo>, events: SharedEventSink) -> Self {
        Self { repo, events }
    }

    pub fn create(&self, input: NewJob) -> Result<Job, AppError> {
        let job = Job::new(JobId::new(), input.project_id, input.kind, input.input)?;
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
        self.create(NewJob {
            project_id: original.project_id,
            kind: original.kind,
            input: modified_input.unwrap_or(original.input),
        })
    }

    fn save(&self, job: &Job) -> Result<(), AppError> {
        if !self.repo.update(job)? {
            return Err(AppError::conflict(format!(
                "作业 {} 状态已变化（可能已完成/取消），请刷新后重试",
                job.id
            )));
        }
        self.publish(job);
        Ok(())
    }

    fn publish(&self, job: &Job) {
        self.events
            .publish(EventTopic::Jobs, Some(job.project_id.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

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
                .filter(|j| {
                    after
                        .map(|a| j.id.to_string() > a.to_string())
                        .unwrap_or(true)
                })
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
}
