//! 作业 worker：领取一条 queued 作业，交给执行器，再把结果/失败写回。
//!
//! 执行器是端口；生产用真实模型适配器，测试用 fake。worker 本身不生成占位图/视频。

use std::sync::Arc;

use sdw_domain::events::EventTopic;
use sdw_domain::job::{Job, JobState};

use crate::error::AppError;
use crate::ports::{ExecutorError, JobExecutor, JobRepo, SharedEventSink};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerOutcome {
    Idle,
    Succeeded(Job),
    Failed(Job),
    Cancelled(Job),
}

/// 作业进入终态后的内部钩子。用于清理自动检查遮罩等旁路状态。
pub trait JobTerminalHook: Send + Sync {
    fn on_terminal(&self, job: &Job);
}

pub struct JobWorker {
    repo: Arc<dyn JobRepo>,
    executor: Arc<dyn JobExecutor>,
    events: SharedEventSink,
    terminal_hook: Option<Arc<dyn JobTerminalHook>>,
}

impl JobWorker {
    pub fn new(
        repo: Arc<dyn JobRepo>,
        executor: Arc<dyn JobExecutor>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            repo,
            executor,
            events,
            terminal_hook: None,
        }
    }

    pub fn with_terminal_hook(mut self, hook: Arc<dyn JobTerminalHook>) -> Self {
        self.terminal_hook = Some(hook);
        self
    }

    pub async fn run_once(&self) -> Result<WorkerOutcome, AppError> {
        let Some(mut job) = self.repo.claim_next()? else {
            return Ok(WorkerOutcome::Idle);
        };
        self.publish(&job);

        enum Done {
            Succeeded,
            Cancelled,
            Failed,
        }

        let done = match self.executor.execute(&job).await {
            Ok(output) => {
                job.succeed(output)?;
                Done::Succeeded
            }
            Err(ExecutorError::Cancelled) => {
                job.cancel()?;
                Done::Cancelled
            }
            Err(ExecutorError::Failed(error)) | Err(ExecutorError::Unavailable(error)) => {
                let error = if error.trim().is_empty() {
                    "执行器失败".to_string()
                } else {
                    error
                };
                job.fail(error)?;
                Done::Failed
            }
        };

        // 运行期间用户可能已经取消；终态行不允许再被覆盖。
        if !self.repo.update(&job)? {
            if let Some(current) = self.repo.get(&job.id)? {
                if current.state == JobState::Cancelled {
                    self.after_terminal(&current);
                    return Ok(WorkerOutcome::Cancelled(current));
                }
            }
            return Err(AppError::conflict(format!(
                "作业 {} 状态已变化，结果未写回",
                job.id
            )));
        }
        self.after_terminal(&job);
        Ok(match done {
            Done::Succeeded => WorkerOutcome::Succeeded(job),
            Done::Cancelled => WorkerOutcome::Cancelled(job),
            Done::Failed => WorkerOutcome::Failed(job),
        })
    }

    fn after_terminal(&self, job: &Job) {
        if let Some(hook) = &self.terminal_hook {
            hook.on_terminal(job);
        }
        self.publish(job);
    }

    fn publish(&self, job: &Job) {
        self.events
            .publish(EventTopic::Jobs, Some(job.project_id.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use async_trait::async_trait;
    use serde_json::json;
    use uuid::Uuid;

    use sdw_domain::ids::{JobId, ProjectId};
    use sdw_domain::job::{JobKind, JobState};

    use super::*;
    use crate::ports::{RepoError, RepoResult};

    #[derive(Default)]
    struct FakeJobs {
        rows: Mutex<BTreeMap<String, Job>>,
    }

    impl JobRepo for FakeJobs {
        fn insert(&self, job: &Job) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(job.id.to_string(), job.clone());
            Ok(())
        }
        fn list(
            &self,
            _project_id: Option<&ProjectId>,
            _limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<Job>> {
            Ok(self.rows.lock().unwrap().values().cloned().collect())
        }
        fn get(&self, id: &JobId) -> RepoResult<Option<Job>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn update(&self, job: &Job) -> RepoResult<bool> {
            let mut rows = self.rows.lock().unwrap();
            let Some(current) = rows.get(&job.id.to_string()) else {
                return Ok(false);
            };
            if current.state.is_terminal() {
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
            job.claim().map_err(|e| RepoError::Other(e.to_string()))?;
            rows.insert(job.id.to_string(), job.clone());
            Ok(Some(job))
        }
    }

    fn job() -> Job {
        Job::new(
            JobId::new(),
            ProjectId::from_uuid(Uuid::nil()),
            JobKind::Text,
            json!({"prompt": "hello"}),
        )
        .unwrap()
    }

    #[derive(Default)]
    struct FakeEvents {
        count: AtomicUsize,
    }

    impl crate::ports::EventSink for FakeEvents {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {
            self.count.fetch_add(1, Ordering::SeqCst);
        }
    }

    struct FakeExecutor {
        result: Mutex<Result<serde_json::Value, ExecutorError>>,
        calls: AtomicUsize,
    }

    impl FakeExecutor {
        fn new(result: Result<serde_json::Value, ExecutorError>) -> Self {
            Self {
                result: Mutex::new(result),
                calls: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl JobExecutor for FakeExecutor {
        async fn execute(&self, _job: &Job) -> Result<serde_json::Value, ExecutorError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.result.lock().unwrap().clone()
        }
    }

    fn setup(
        result: Result<serde_json::Value, ExecutorError>,
    ) -> (JobWorker, Arc<FakeJobs>, Arc<FakeEvents>, Arc<FakeExecutor>) {
        let repo = Arc::new(FakeJobs::default());
        let events = Arc::new(FakeEvents::default());
        let executor = Arc::new(FakeExecutor::new(result));
        let worker = JobWorker::new(repo.clone(), executor.clone(), events.clone());
        (worker, repo, events, executor)
    }

    #[tokio::test]
    async fn idle_when_queue_is_empty() {
        let (worker, _repo, events, executor) = setup(Ok(json!({})));
        assert_eq!(worker.run_once().await.unwrap(), WorkerOutcome::Idle);
        assert_eq!(executor.calls.load(Ordering::SeqCst), 0);
        assert_eq!(events.count.load(Ordering::SeqCst), 0);
    }

    struct CancellingExecutor {
        repo: Arc<FakeJobs>,
    }

    #[async_trait]
    impl JobExecutor for CancellingExecutor {
        async fn execute(&self, job: &Job) -> Result<serde_json::Value, ExecutorError> {
            // 模拟用户在 worker 执行期间点了“取消”。
            let mut current = self.repo.get(&job.id).unwrap().unwrap();
            current.cancel().unwrap();
            assert!(self.repo.update(&current).unwrap());
            Ok(json!({"asset_id": "late"}))
        }
    }

    #[tokio::test]
    async fn user_cancel_during_execution_is_not_overwritten() {
        let repo = Arc::new(FakeJobs::default());
        let events = Arc::new(FakeEvents::default());
        let worker = JobWorker::new(
            repo.clone(),
            Arc::new(CancellingExecutor { repo: repo.clone() }),
            events,
        );
        let j = job();
        JobRepo::insert(&*repo, &j).unwrap();
        let outcome = worker.run_once().await.unwrap();
        let WorkerOutcome::Cancelled(current) = outcome else {
            panic!("expected cancelled, got {outcome:?}");
        };
        assert_eq!(current.state, JobState::Cancelled);
        let stored = repo.get(&j.id).unwrap().unwrap();
        assert_eq!(stored.state, JobState::Cancelled);
        assert!(stored.output.is_none());
    }

    #[tokio::test]
    async fn success_writes_output_and_publishes_twice() {
        let (worker, repo, events, executor) = setup(Ok(json!({"asset_id": "a"})));
        let j = job();
        JobRepo::insert(&*repo, &j).unwrap();

        let outcome = worker.run_once().await.unwrap();
        let WorkerOutcome::Succeeded(job) = outcome else {
            panic!("expected success");
        };
        assert_eq!(job.state, JobState::Succeeded);
        assert_eq!(job.output.unwrap()["asset_id"], "a");
        assert_eq!(executor.calls.load(Ordering::SeqCst), 1);
        assert_eq!(events.count.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn executor_failure_marks_job_failed() {
        let (worker, repo, _events, _executor) = setup(Err(ExecutorError::Failed("boom".into())));
        JobRepo::insert(&*repo, &job()).unwrap();
        let WorkerOutcome::Failed(job) = worker.run_once().await.unwrap() else {
            panic!("expected failure");
        };
        assert_eq!(job.state, JobState::Failed);
        assert_eq!(job.error.as_deref(), Some("boom"));
    }

    #[tokio::test]
    async fn unavailable_and_cancel_are_distinct_outcomes() {
        let (worker, repo, _events, _executor) =
            setup(Err(ExecutorError::Unavailable("no model".into())));
        JobRepo::insert(&*repo, &job()).unwrap();
        let WorkerOutcome::Failed(failed_job) = worker.run_once().await.unwrap() else {
            panic!("expected failure");
        };
        assert_eq!(failed_job.error.as_deref(), Some("no model"));

        let (worker, repo, _events, _executor) = setup(Err(ExecutorError::Cancelled));
        JobRepo::insert(&*repo, &job()).unwrap();
        let WorkerOutcome::Cancelled(cancelled_job) = worker.run_once().await.unwrap() else {
            panic!("expected cancelled");
        };
        assert_eq!(cancelled_job.state, JobState::Cancelled);
    }

    #[tokio::test]
    async fn only_one_job_is_claimed_at_a_time() {
        let (worker, repo, _events, _executor) = setup(Ok(json!({})));
        let a = job();
        let b = job();
        JobRepo::insert(&*repo, &a).unwrap();
        JobRepo::insert(&*repo, &b).unwrap();
        worker.run_once().await.unwrap();
        let rows = repo.rows.lock().unwrap();
        let running = rows
            .values()
            .filter(|j| j.state == JobState::Running)
            .count();
        let queued = rows
            .values()
            .filter(|j| j.state == JobState::Queued)
            .count();
        // 第一个被领取并成功，第二个仍排队。
        assert_eq!(running, 0);
        assert_eq!(queued, 1);
    }

    struct BarrierExecutor {
        barrier: Arc<tokio::sync::Barrier>,
        calls: AtomicUsize,
    }

    #[async_trait]
    impl JobExecutor for BarrierExecutor {
        async fn execute(&self, _job: &Job) -> Result<serde_json::Value, ExecutorError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.barrier.wait().await;
            Ok(json!({}))
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn separate_workers_execute_claimed_jobs_in_parallel() {
        let repo = Arc::new(FakeJobs::default());
        let events = Arc::new(FakeEvents::default());
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let executor = Arc::new(BarrierExecutor {
            barrier,
            calls: AtomicUsize::new(0),
        });
        let worker = Arc::new(JobWorker::new(repo.clone(), executor.clone(), events));
        JobRepo::insert(&*repo, &job()).unwrap();
        JobRepo::insert(&*repo, &job()).unwrap();

        let (left, right) = tokio::join!(worker.run_once(), worker.run_once());
        assert!(matches!(left.unwrap(), WorkerOutcome::Succeeded(_)));
        assert!(matches!(right.unwrap(), WorkerOutcome::Succeeded(_)));
        assert_eq!(executor.calls.load(Ordering::SeqCst), 2);
    }
}
