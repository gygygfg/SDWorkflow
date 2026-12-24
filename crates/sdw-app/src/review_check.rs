//! 审阅素材的大模型自动检查。
//!
//! 检查以隐藏 Agent 会话和内部 `Vision` 作业执行：
//! - 图片交给视觉模型检查一次；
//! - 视频按 0.2 秒间隔抽帧，在同一隐藏会话里逐帧检查；
//! - 检查期间写系统标签 `ai_review=checking`，终态后替换为最终结果。
//!
//! 自动检查只给出建议，不会替用户通过、打回或修改素材。

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use sdw_domain::agent::{AgentMessage, AgentRole, AgentSession, REVIEW_CHECKER_IDENTITY};
use sdw_domain::asset::{Asset, AssetKind, AssetLabel, ReviewState};
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{AgentSessionId, JobId};
use sdw_domain::job::{Job, JobKind, JobState};

use crate::config::ConfigService;
use crate::error::AppError;
use crate::job::{JobService, NewJob};
use crate::ports::{AgentRepo, AssetRepo, ReviewAutoCheckSink, SharedEventSink};
use crate::worker::JobTerminalHook;

pub const AUTO_CHECK_CONFIG_KIND: &str = "review";
pub const AUTO_CHECK_CONFIG_NAME: &str = "auto_check";
pub const REVIEW_AUTO_CHECK_KEY: &str = "review_auto_check";
pub const REVIEW_SESSION_ID_KEY: &str = "review_session_id";
pub const REVIEW_SAMPLE_INTERVAL_KEY: &str = "sample_interval_s";
pub const REVIEW_SAMPLE_INTERVAL_SECS: f64 = 0.2;

pub const REVIEW_CHECK_LABEL_KEY: &str = "ai_review";
pub const REVIEW_CHECK_NOTE_LABEL_KEY: &str = "ai_review_note";

pub const REVIEW_CHECK_PROMPT: &str = "\
你是 SDWorkflow 的自动审阅检查器。请只检查给定画面是否存在不合理、明显错误或影响成片的问题，\
例如人物结构/身份不一致、手指和肢体异常、文字乱码、穿帮、构图遮挡、景深或透视错误、\
物体融合、闪烁、脏画面和连续性异常。不要替用户决定通过或打回，也不要输出与画面无关的内容。\
严格只返回 JSON，不要 Markdown 代码块：\
{\"verdict\":\"pass\"或\"needs_attention\",\"summary\":\"一句话结论\",\
\"issues\":[{\"severity\":\"high\"|\"medium\"|\"low\",\"time_s\":0.0或省略,\
\"bbox\":[x0,y0,x1,y1]或省略,\"problem\":\"问题\",\"suggestion\":\"修改建议\"}]}。\
bbox 使用 0 到 1 的归一化坐标，顺序为左上右下；没有问题时 issues 返回空数组。";

const MAX_NOTE_CHARS: usize = 180;

pub struct ReviewAutoCheckService {
    config: Arc<ConfigService>,
    jobs: Arc<JobService>,
    assets: Arc<dyn AssetRepo>,
    sessions: Arc<dyn AgentRepo>,
    events: SharedEventSink,
}

impl ReviewAutoCheckService {
    pub fn new(
        config: Arc<ConfigService>,
        jobs: Arc<JobService>,
        assets: Arc<dyn AssetRepo>,
        sessions: Arc<dyn AgentRepo>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            config,
            jobs,
            assets,
            sessions,
            events,
        }
    }

    pub fn enabled(&self, project_id: sdw_domain::ids::ProjectId) -> Result<bool, AppError> {
        Ok(self
            .config
            .resolve(
                AUTO_CHECK_CONFIG_KIND,
                AUTO_CHECK_CONFIG_NAME,
                Some(project_id),
            )?
            .and_then(|resolved| {
                resolved
                    .value
                    .get("enabled")
                    .and_then(serde_json::Value::as_bool)
            })
            .unwrap_or(false))
    }

    fn start(&self, asset: &Asset) -> Result<(), AppError> {
        start_review_check(
            self.assets.clone(),
            self.sessions.clone(),
            self.events.clone(),
            asset,
            |input| self.jobs.create_internal(input),
        )
    }
}

fn start_review_check(
    assets: Arc<dyn AssetRepo>,
    sessions: Arc<dyn AgentRepo>,
    events: SharedEventSink,
    asset: &Asset,
    create_job: impl FnOnce(NewJob) -> Result<Job, AppError>,
) -> Result<(), AppError> {
    let session_id = AgentSessionId::new();
    let title = format!("自动检查 · {}", short_text(asset.rel_path.as_str(), 48));
    let mut session = AgentSession::new(session_id, Some(asset.project_id), Some(&title))?;
    session.identity = REVIEW_CHECKER_IDENTITY.to_string();
    sessions
        .insert_session(&session)
        .map_err(|error| AppError::internal(format!("创建自动检查会话失败: {error}")))?;

    let system = AgentMessage::system(
        session_id,
        "这是系统创建的自动审阅检查会话。只分析画面并给出问题与修改建议，不执行生成、修改、通过或打回操作。",
    );
    let user = match AgentMessage::user(
        session_id,
        format!(
            "请检查素材 {}（{}）。图片直接检查；视频按 {} 秒间隔抽帧后逐帧检查。提示词：{}",
            asset.id,
            asset.kind.as_str(),
            REVIEW_SAMPLE_INTERVAL_SECS,
            REVIEW_CHECK_PROMPT
        ),
    ) {
        Ok(message) => message,
        Err(error) => {
            let _ = sessions.delete_session(&session_id);
            return Err(error.into());
        }
    };
    let _ = sessions.append_message(&system);
    let _ = sessions.append_message(&user);

    // 先清掉旧终态并写上 checking，再创建作业。否则 worker 可能先完成作业，
    // 随后这里补写 checking，导致审阅遮罩永久卡住。
    let now = sdw_domain::time::now_ms();
    if let Ok(labels) = assets.labels(&asset.id) {
        for label in labels {
            if label.is_active()
                && (label.key == REVIEW_CHECK_LABEL_KEY || label.key == REVIEW_CHECK_NOTE_LABEL_KEY)
            {
                let _ = assets.remove_label(&asset.id, &label.key, &label.value, now);
            }
        }
    }
    let checking = AssetLabel::new(REVIEW_CHECK_LABEL_KEY, "checking", "auto")?;
    if let Err(error) = assets.add_label(&asset.id, &checking) {
        let _ = sessions.delete_session(&session_id);
        return Err(AppError::internal(format!("写入自动检查状态失败: {error}")));
    }

    let input = serde_json::json!({
        "asset_id": asset.id.to_string(),
        REVIEW_AUTO_CHECK_KEY: true,
        REVIEW_SESSION_ID_KEY: session_id.to_string(),
        REVIEW_SAMPLE_INTERVAL_KEY: REVIEW_SAMPLE_INTERVAL_SECS,
        "prompt": REVIEW_CHECK_PROMPT,
    });
    if let Err(error) = create_job(NewJob {
        project_id: asset.project_id,
        kind: JobKind::Vision,
        input,
    }) {
        let removed_at = sdw_domain::time::now_ms();
        let _ = assets.remove_label(&asset.id, REVIEW_CHECK_LABEL_KEY, "checking", removed_at);
        let _ = sessions.delete_session(&session_id);
        events.publish(EventTopic::Assets, Some(asset.project_id.to_string()));
        return Err(error);
    }

    events.publish(EventTopic::Assets, Some(asset.project_id.to_string()));
    Ok(())
}

pub struct ReviewAutoCheckTracker {
    assets: Arc<dyn AssetRepo>,
    sessions: Arc<dyn AgentRepo>,
    events: SharedEventSink,
    finished: Mutex<HashSet<JobId>>,
}

impl ReviewAutoCheckTracker {
    pub fn new(
        assets: Arc<dyn AssetRepo>,
        sessions: Arc<dyn AgentRepo>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            assets,
            sessions,
            events,
            finished: Mutex::default(),
        }
    }

    fn finish(&self, job: &Job) {
        if !is_auto_check_job(job) {
            return;
        }
        let mut finished = self
            .finished
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if finished.contains(&job.id) {
            return;
        }
        let Some(asset_id) = parse_asset_id(&job.input) else {
            return;
        };
        let session_id = job
            .input
            .get(REVIEW_SESSION_ID_KEY)
            .and_then(serde_json::Value::as_str)
            .and_then(|raw| raw.parse::<AgentSessionId>().ok());

        let (status, note, message) = terminal_result(job);
        if let Ok(Some(asset)) = self.assets.get(&asset_id) {
            let now = sdw_domain::time::now_ms();
            if let Ok(labels) = self.assets.labels(&asset_id) {
                if has_terminal_review_status(&labels) {
                    finished.insert(job.id);
                    return;
                }
                for label in labels {
                    if label.is_active()
                        && (label.key == REVIEW_CHECK_LABEL_KEY
                            || label.key == REVIEW_CHECK_NOTE_LABEL_KEY)
                    {
                        let _ = self
                            .assets
                            .remove_label(&asset_id, &label.key, &label.value, now);
                    }
                }
            }
            if let Ok(label) = AssetLabel::new(REVIEW_CHECK_LABEL_KEY, status, "auto") {
                let _ = self.assets.add_label(&asset_id, &label);
            }
            if let Ok(label) = AssetLabel::new(REVIEW_CHECK_NOTE_LABEL_KEY, note, "auto") {
                let _ = self.assets.add_label(&asset_id, &label);
            }
            self.events
                .publish(EventTopic::Assets, Some(asset.project_id.to_string()));
        }

        if let Some(session_id) = session_id {
            let message_logged = self
                .sessions
                .messages(&session_id, 100)
                .map(|messages| {
                    messages
                        .iter()
                        .any(|item| item.role == AgentRole::Assistant && item.content == message)
                })
                .unwrap_or(false);
            if !message_logged {
                if let Ok(message) = AgentMessage::assistant(session_id, message, Vec::new()) {
                    let _ = self.sessions.append_message(&message);
                }
                if let Ok(Some(mut session)) = self.sessions.get_session(&session_id) {
                    session.touch();
                    let _ = self.sessions.update_session(&session);
                }
            }
        }
        finished.insert(job.id);
    }
}

impl ReviewAutoCheckSink for ReviewAutoCheckService {
    fn schedule(&self, asset: &Asset) -> Result<(), AppError> {
        if asset.review_state != ReviewState::Pending
            || !matches!(asset.kind, AssetKind::Image | AssetKind::Video)
            || !self.enabled(asset.project_id)?
        {
            return Ok(());
        }
        self.start(asset)
    }
}

impl JobTerminalHook for ReviewAutoCheckTracker {
    fn on_terminal(&self, job: &Job) {
        self.finish(job);
    }
}

pub fn is_auto_check_job(job: &Job) -> bool {
    job.kind == JobKind::Vision
        && job
            .input
            .get(REVIEW_AUTO_CHECK_KEY)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
}

pub fn parse_asset_id(input: &serde_json::Value) -> Option<sdw_domain::ids::AssetId> {
    input
        .get("asset_id")
        .and_then(serde_json::Value::as_str)
        .and_then(|raw| raw.parse().ok())
}

fn terminal_result(job: &Job) -> (&'static str, String, String) {
    match job.state {
        JobState::Succeeded => {
            let output = job.output.as_ref();
            let status = match output
                .and_then(|value| value.get("status"))
                .and_then(serde_json::Value::as_str)
            {
                Some("passed") => "passed",
                _ => "needs_attention",
            };
            let summary = output
                .and_then(|value| value.get("summary"))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or(if status == "passed" {
                    "自动检查未发现明显问题"
                } else {
                    "自动检查发现需要人工关注的内容"
                });
            let message = output
                .map(|value| {
                    serde_json::to_string_pretty(value).unwrap_or_else(|_| summary.to_string())
                })
                .unwrap_or_else(|| summary.to_string());
            (status, short_text(summary, MAX_NOTE_CHARS), message)
        }
        JobState::Failed => {
            let reason = job
                .error
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or("自动检查执行失败");
            (
                "failed",
                short_text(reason, MAX_NOTE_CHARS),
                format!("自动检查失败：{reason}"),
            )
        }
        JobState::Cancelled => (
            "cancelled",
            "自动检查已取消".to_string(),
            "自动检查已取消。".to_string(),
        ),
        JobState::Queued | JobState::Running => (
            "checking",
            "自动检查仍在进行".to_string(),
            "自动检查仍在进行。".to_string(),
        ),
    }
}

fn has_terminal_review_status(labels: &[AssetLabel]) -> bool {
    let mut checking = false;
    let mut terminal = false;
    for label in labels.iter().filter(|label| label.is_active()) {
        if label.key != REVIEW_CHECK_LABEL_KEY {
            continue;
        }
        if label.value == "checking" {
            checking = true;
        } else {
            terminal = true;
        }
    }
    terminal && !checking
}

fn short_text(value: &str, max_chars: usize) -> String {
    let value = value.trim();
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    let mut out: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use sdw_domain::ids::{AssetId, JobId, ProjectId};

    use super::*;
    use crate::ports::{EventSink, RepoError, RepoResult};

    #[derive(Default)]
    struct TestAssets {
        rows: Mutex<BTreeMap<String, Asset>>,
        labels: Mutex<BTreeMap<String, Vec<AssetLabel>>>,
    }

    impl AssetRepo for TestAssets {
        fn insert(&self, asset: &Asset) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(asset.id.to_string(), asset.clone());
            Ok(())
        }

        fn list_by_project(
            &self,
            project_id: &ProjectId,
            limit: usize,
            after: Option<&str>,
        ) -> RepoResult<Vec<Asset>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|asset| asset.project_id == *project_id)
                .filter(|asset| {
                    after
                        .map(|cursor| asset.id.to_string().as_str() > cursor)
                        .unwrap_or(true)
                })
                .take(limit)
                .cloned()
                .collect())
        }

        fn find_by_hash(&self, project_id: &ProjectId, hash: &str) -> RepoResult<Option<Asset>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .find(|asset| asset.project_id == *project_id && asset.hash == hash)
                .cloned())
        }

        fn get(&self, id: &AssetId) -> RepoResult<Option<Asset>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }

        fn labels(&self, asset_id: &AssetId) -> RepoResult<Vec<AssetLabel>> {
            Ok(self
                .labels
                .lock()
                .unwrap()
                .get(&asset_id.to_string())
                .cloned()
                .unwrap_or_default())
        }

        fn add_label(&self, asset_id: &AssetId, label: &AssetLabel) -> RepoResult<()> {
            self.labels
                .lock()
                .unwrap()
                .entry(asset_id.to_string())
                .or_default()
                .push(label.clone());
            Ok(())
        }

        fn remove_label(
            &self,
            asset_id: &AssetId,
            key: &str,
            value: &str,
            removed_at: i64,
        ) -> RepoResult<()> {
            let mut labels = self.labels.lock().unwrap();
            let Some(label) = labels.get_mut(&asset_id.to_string()).and_then(|items| {
                items
                    .iter_mut()
                    .find(|label| label.is_active() && label.key == key && label.value == value)
            }) else {
                return Err(RepoError::NotFound(format!("{key}={value}")));
            };
            label.removed_at = Some(removed_at);
            Ok(())
        }

        fn set_review_state(
            &self,
            asset_id: &AssetId,
            state: sdw_domain::asset::ReviewState,
        ) -> RepoResult<()> {
            let mut rows = self.rows.lock().unwrap();
            let Some(asset) = rows.get_mut(&asset_id.to_string()) else {
                return Err(RepoError::NotFound(asset_id.to_string()));
            };
            asset.review_state = state;
            Ok(())
        }
    }

    #[derive(Default)]
    struct TestSessions {
        rows: Mutex<BTreeMap<String, AgentSession>>,
        messages: Mutex<Vec<AgentMessage>>,
    }

    impl AgentRepo for TestSessions {
        fn insert_session(&self, session: &AgentSession) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(session.id.to_string(), session.clone());
            Ok(())
        }

        fn update_session(&self, session: &AgentSession) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(session.id.to_string(), session.clone());
            Ok(())
        }

        fn delete_session(&self, id: &AgentSessionId) -> RepoResult<bool> {
            let removed = self.rows.lock().unwrap().remove(&id.to_string()).is_some();
            if removed {
                self.messages
                    .lock()
                    .unwrap()
                    .retain(|message| message.session_id != *id);
            }
            Ok(removed)
        }

        fn get_session(&self, id: &AgentSessionId) -> RepoResult<Option<AgentSession>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }

        fn list_sessions(
            &self,
            project_id: Option<&ProjectId>,
            limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<AgentSession>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|session| {
                    project_id
                        .map(|project_id| session.project_id == Some(*project_id))
                        .unwrap_or(true)
                })
                .take(limit)
                .cloned()
                .collect())
        }

        fn append_message(&self, message: &AgentMessage) -> RepoResult<()> {
            self.messages.lock().unwrap().push(message.clone());
            Ok(())
        }

        fn messages(
            &self,
            session_id: &AgentSessionId,
            limit: usize,
        ) -> RepoResult<Vec<AgentMessage>> {
            let messages = self.messages.lock().unwrap();
            let mut filtered: Vec<_> = messages
                .iter()
                .filter(|message| message.session_id == *session_id)
                .cloned()
                .collect();
            if filtered.len() > limit {
                filtered = filtered.split_off(filtered.len() - limit);
            }
            Ok(filtered)
        }
    }

    struct TestEvents;

    impl EventSink for TestEvents {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {}
    }

    fn test_asset() -> Asset {
        Asset::new(
            AssetId::new(),
            ProjectId::new(),
            None,
            AssetKind::Image,
            "hash",
            "blobs/hash.png",
            4,
        )
        .unwrap()
    }

    #[test]
    fn writes_checking_and_clears_old_labels_before_creating_job() {
        let assets = Arc::new(TestAssets::default());
        let sessions = Arc::new(TestSessions::default());
        let asset = test_asset();
        assets.insert(&asset).unwrap();
        for (key, value) in [
            (REVIEW_CHECK_LABEL_KEY, "passed"),
            (REVIEW_CHECK_NOTE_LABEL_KEY, "旧结论"),
        ] {
            assets
                .add_label(&asset.id, &AssetLabel::new(key, value, "auto").unwrap())
                .unwrap();
        }

        let guard_assets = Arc::clone(&assets);
        let guard_sessions = Arc::clone(&sessions);
        let asset_id = asset.id;
        let project_id = asset.project_id;
        let result = start_review_check(
            assets.clone(),
            sessions.clone(),
            Arc::new(TestEvents),
            &asset,
            move |input| {
                let active: Vec<_> = guard_assets
                    .labels(&asset_id)
                    .unwrap()
                    .into_iter()
                    .filter(AssetLabel::is_active)
                    .collect();
                assert_eq!(
                    active
                        .iter()
                        .filter(|label| label.key == REVIEW_CHECK_LABEL_KEY)
                        .map(|label| label.value.as_str())
                        .collect::<Vec<_>>(),
                    vec!["checking"]
                );
                assert!(active
                    .iter()
                    .all(|label| label.key != REVIEW_CHECK_NOTE_LABEL_KEY));
                assert_eq!(guard_sessions.messages.lock().unwrap().len(), 2);
                Ok(Job::new(JobId::new(), project_id, input.kind, input.input)?)
            },
        );

        assert!(result.is_ok());
        let active: Vec<_> = assets
            .labels(&asset.id)
            .unwrap()
            .into_iter()
            .filter(AssetLabel::is_active)
            .collect();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].key, REVIEW_CHECK_LABEL_KEY);
        assert_eq!(active[0].value, "checking");
    }

    #[test]
    fn failed_job_creation_removes_checking_and_hidden_session() {
        let assets = Arc::new(TestAssets::default());
        let sessions = Arc::new(TestSessions::default());
        let asset = test_asset();
        assets.insert(&asset).unwrap();

        let result = start_review_check(
            assets.clone(),
            sessions.clone(),
            Arc::new(TestEvents),
            &asset,
            |_| Err(AppError::internal("队列不可用")),
        );

        assert!(result.is_err());
        assert!(assets
            .labels(&asset.id)
            .unwrap()
            .into_iter()
            .all(|label| !label.is_active()));
        assert!(sessions.rows.lock().unwrap().is_empty());
        assert!(sessions.messages.lock().unwrap().is_empty());
    }
}
