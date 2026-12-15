//! 作业聚合：队列、领取、完成/失败/取消。

use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::ids::{JobId, ProjectId};
use crate::time::now_ms;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum JobKind {
    Text,
    Image,
    Video,
    Audio,
    /// 语音转写（ASR）：输入音频素材，输出文本。
    Asr,
    /// 视觉分析（VLM）：输入图片素材 + 提示词，输出文本。
    Vision,
    Other,
}

impl JobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Asr => "asr",
            Self::Vision => "vision",
            Self::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "text" => Ok(Self::Text),
            "image" => Ok(Self::Image),
            "video" => Ok(Self::Video),
            "audio" => Ok(Self::Audio),
            "asr" => Ok(Self::Asr),
            "vision" => Ok(Self::Vision),
            "other" => Ok(Self::Other),
            other => Err(DomainError::validation(format!("未知作业类型: {other}"))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum JobState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl JobState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "queued" => Ok(Self::Queued),
            "running" => Ok(Self::Running),
            "succeeded" => Ok(Self::Succeeded),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(DomainError::validation(format!("未知作业状态: {other}"))),
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }

    pub fn can_transition_to(self, next: Self) -> bool {
        use JobState::*;
        matches!(
            (self, next),
            (Queued, Running)
                | (Queued, Cancelled)
                | (Running, Succeeded)
                | (Running, Failed)
                | (Running, Cancelled)
        )
    }

    pub fn transition(self, next: Self) -> Result<Self, DomainError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(DomainError::InvalidTransition {
                from: self.as_str(),
                to: next.as_str(),
            })
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Job {
    pub id: JobId,
    pub project_id: ProjectId,
    pub kind: JobKind,
    pub state: JobState,
    pub input: serde_json::Value,
    pub output: Option<serde_json::Value>,
    pub error: Option<String>,
    pub attempt: u32,
    pub created_at: i64,
    pub updated_at: i64,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
}

impl Job {
    pub fn new(
        id: JobId,
        project_id: ProjectId,
        kind: JobKind,
        input: serde_json::Value,
    ) -> Result<Self, DomainError> {
        if !input.is_object() {
            return Err(DomainError::validation("作业输入必须是 JSON 对象"));
        }
        let now = now_ms();
        Ok(Self {
            id,
            project_id,
            kind,
            state: JobState::Queued,
            input,
            output: None,
            error: None,
            attempt: 0,
            created_at: now,
            updated_at: now,
            started_at: None,
            finished_at: None,
        })
    }

    pub fn claim(&mut self) -> Result<(), DomainError> {
        self.state = self.state.transition(JobState::Running)?;
        self.attempt = self.attempt.saturating_add(1);
        self.started_at = Some(now_ms());
        self.updated_at = now_ms();
        Ok(())
    }

    pub fn succeed(&mut self, output: serde_json::Value) -> Result<(), DomainError> {
        self.state = self.state.transition(JobState::Succeeded)?;
        self.output = Some(output);
        self.error = None;
        self.finished_at = Some(now_ms());
        self.updated_at = now_ms();
        Ok(())
    }

    pub fn fail(&mut self, error: impl Into<String>) -> Result<(), DomainError> {
        let error = error.into();
        if error.trim().is_empty() {
            return Err(DomainError::validation("失败原因不能为空"));
        }
        self.state = self.state.transition(JobState::Failed)?;
        self.error = Some(error);
        self.finished_at = Some(now_ms());
        self.updated_at = now_ms();
        Ok(())
    }

    pub fn cancel(&mut self) -> Result<(), DomainError> {
        self.state = self.state.transition(JobState::Cancelled)?;
        self.finished_at = Some(now_ms());
        self.updated_at = now_ms();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    fn job() -> Job {
        Job::new(
            JobId::from_uuid(Uuid::nil()),
            ProjectId::from_uuid(Uuid::nil()),
            JobKind::Image,
            json!({"prompt": "a cat"}),
        )
        .unwrap()
    }

    #[test]
    fn happy_path_queued_running_succeeded() {
        let mut j = job();
        j.claim().unwrap();
        assert_eq!(j.state, JobState::Running);
        assert_eq!(j.attempt, 1);
        j.succeed(json!({"asset_id": "a"})).unwrap();
        assert_eq!(j.state, JobState::Succeeded);
        assert!(j.output.is_some());
    }

    #[test]
    fn cannot_complete_without_claim() {
        let mut j = job();
        assert!(j.succeed(json!({})).is_err());
        assert!(j.fail("x").is_err());
    }

    #[test]
    fn terminal_jobs_cannot_transition_again() {
        let mut j = job();
        j.claim().unwrap();
        j.fail("boom").unwrap();
        assert!(j.claim().is_err());
        assert!(j.cancel().is_err());
        assert!(j.state.is_terminal());
    }

    #[test]
    fn queued_job_can_be_cancelled() {
        let mut j = job();
        j.cancel().unwrap();
        assert_eq!(j.state, JobState::Cancelled);
    }

    #[test]
    fn empty_failure_reason_is_rejected() {
        let mut j = job();
        j.claim().unwrap();
        assert!(j.fail("  ").is_err());
    }

    #[test]
    fn non_object_input_is_rejected() {
        let id = JobId::from_uuid(Uuid::nil());
        let pid = ProjectId::from_uuid(Uuid::nil());
        assert!(Job::new(id, pid, JobKind::Text, json!("x")).is_err());
    }
}
