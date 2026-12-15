//! 未配置模型后端时的执行器。
//!
//! 它不会伪造图片/视频，只会把作业失败并给出明确原因。真实执行器在接入
//! ComfyUI / 云端模型后替换，默认启动不会产生占位产物。

use async_trait::async_trait;
use sdw_app::ports::{ExecutorError, JobExecutor};
use sdw_domain::job::Job;

pub struct UnavailableExecutor {
    reason: String,
}

impl UnavailableExecutor {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl Default for UnavailableExecutor {
    fn default() -> Self {
        Self::new("未配置模型后端：请先在配置中启用本地 ComfyUI 或云端模型")
    }
}

#[async_trait]
impl JobExecutor for UnavailableExecutor {
    async fn execute(&self, _job: &Job) -> Result<serde_json::Value, ExecutorError> {
        Err(ExecutorError::Unavailable(self.reason.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_domain::ids::{JobId, ProjectId};
    use sdw_domain::job::JobKind;
    use serde_json::json;

    #[tokio::test]
    async fn always_returns_unavailable_without_placeholder_output() {
        let executor = UnavailableExecutor::default();
        let job = Job::new(
            JobId::new(),
            ProjectId::new(),
            JobKind::Image,
            json!({"prompt": "cat"}),
        )
        .unwrap();
        let err = executor.execute(&job).await.unwrap_err();
        assert!(matches!(err, ExecutorError::Unavailable(_)));
    }
}
