use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use sdw_domain::agent::{AgentMessage, AgentSession, ToolCall, ToolSpec};
use sdw_domain::asset::{Asset, AssetKind, AssetLabel, MediaState, Quality, ReviewState};
use sdw_domain::branch::Branch;
use sdw_domain::character::CharacterCard;
use sdw_domain::config::{ConfigItem, ConfigKey, ConfigScope, ConfigVersion};
use sdw_domain::cost::{CostDecision, CostEstimate};
use sdw_domain::device::{Device, PairingCode};
use sdw_domain::episode::Episode;
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{
    AgentSessionId, AssetId, BranchId, CharacterId, DeviceId, EpisodeId, JobId, PlatformSyncRunId,
    ProjectId, PublishRecordId, SlotId, WorkflowId, WorkflowRunId,
};
use sdw_domain::job::{Job, JobKind};
use sdw_domain::platform::{PlatformAccount, PlatformSyncRun, PlatformWork, PublishRecord};
use sdw_domain::project::Project;
use sdw_domain::review::ReviewNote;
use sdw_domain::timeline::TimelineDoc;

use crate::styles::StyleFamily;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RepoError {
    #[error("{0} 不存在")]
    NotFound(String),

    #[error("{0}")]
    Conflict(String),

    #[error("{0}")]
    Other(String),
}

pub type RepoResult<T> = Result<T, RepoError>;

pub trait ProjectRepo: Send + Sync {
    fn insert(&self, project: &Project) -> RepoResult<()>;
    fn list(&self, limit: usize, after: Option<&str>) -> RepoResult<Vec<Project>>;
    fn get(&self, id: &ProjectId) -> RepoResult<Option<Project>>;
    fn update(&self, project: &Project) -> RepoResult<()>;
    fn delete(&self, id: &ProjectId) -> RepoResult<()>;
}

/// 素材搜索条件。所有字段可选，空条件等价于列表。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssetFilter {
    /// 文件名/相对路径子串，大小写不敏感。
    pub query: Option<String>,
    pub kind: Option<AssetKind>,
    pub review_state: Option<ReviewState>,
    pub quality: Option<Quality>,
    pub media_state: Option<MediaState>,
    /// `Some(true)` 只看回收站；其余情况排除回收站。
    pub trashed: Option<bool>,
}

pub trait AssetRepo: Send + Sync {
    fn insert(&self, asset: &Asset) -> RepoResult<()>;
    fn list_by_project(
        &self,
        project_id: &ProjectId,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<Asset>>;

    /// 按条件搜索素材（游标仍按 id 升序）。
    ///
    /// 默认实现报「不支持」，避免所有测试替身都必须实现；真实存储覆盖它。
    fn search(
        &self,
        _project_id: &ProjectId,
        _filter: &AssetFilter,
        _limit: usize,
        _after: Option<&str>,
    ) -> RepoResult<Vec<Asset>> {
        Err(RepoError::Other("当前存储不支持素材搜索".into()))
    }
    fn find_by_hash(&self, project_id: &ProjectId, hash: &str) -> RepoResult<Option<Asset>>;
    fn get(&self, id: &AssetId) -> RepoResult<Option<Asset>>;
    /// 同一素材槽内的历史版本（按创建顺序）。默认替身没有槽数据时返回空列表。
    fn list_by_slot(&self, _project_id: &ProjectId, _slot_id: &SlotId) -> RepoResult<Vec<Asset>> {
        Ok(Vec::new())
    }
    fn labels(&self, asset_id: &AssetId) -> RepoResult<Vec<AssetLabel>>;
    fn add_label(&self, asset_id: &AssetId, label: &AssetLabel) -> RepoResult<()>;
    fn remove_label(
        &self,
        asset_id: &AssetId,
        key: &str,
        value: &str,
        removed_at: i64,
    ) -> RepoResult<()>;
    fn set_review_state(
        &self,
        asset_id: &AssetId,
        state: sdw_domain::asset::ReviewState,
    ) -> RepoResult<()>;

    /// 未进回收站的素材总数（快照用）。
    fn count_visible(&self) -> RepoResult<u64> {
        Err(RepoError::Other("当前存储不支持素材计数".into()))
    }

    /// 彻底删除素材行（标签/审阅记录由外键级联）。只允许用户确认后的清理路径。
    fn delete(&self, _asset_id: &AssetId) -> RepoResult<()> {
        Err(RepoError::Other("当前存储不支持删除素材".into()))
    }
}

/// 白模场景记录：`doc` 是校验后的 JSON 文本，仓储不解析业务字段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockoutRecord {
    pub revision: i64,
    pub doc: String,
    pub updated_at: i64,
}

pub trait BlockoutRepo: Send + Sync {
    fn get(&self, project_id: &ProjectId) -> RepoResult<Option<BlockoutRecord>>;
    fn put(
        &self,
        project_id: &ProjectId,
        expected_revision: i64,
        doc: &str,
        updated_at: i64,
    ) -> RepoResult<BlockoutRecord>;
}

pub trait JobRepo: Send + Sync {
    fn insert(&self, job: &Job) -> RepoResult<()>;
    fn list(
        &self,
        project_id: Option<&ProjectId>,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<Job>>;
    fn get(&self, id: &JobId) -> RepoResult<Option<Job>>;
    /// 写入新状态；只有当前行不是终态时才更新。返回 false 表示作业已被
    /// 完成/失败/取消（用于防止 worker 覆盖用户取消）。
    fn update(&self, job: &Job) -> RepoResult<bool>;

    /// 原子领取最早入队的作业，并置为 running（attempt+1、started_at）。
    fn claim_next(&self) -> RepoResult<Option<Job>>;
    /// 删除排队中或终态的作业记录；运行中作业必须由调用方先取消。
    fn delete(&self, _id: &JobId) -> RepoResult<bool> {
        Err(RepoError::Other("当前存储不支持删除作业".into()))
    }
}

pub trait WorkflowRepo: Send + Sync {
    fn insert(&self, workflow: &sdw_domain::workflow::Workflow) -> RepoResult<()>;
    /// 条件更新：只有当前 revision 等于 `expected_revision` 才写入。
    fn update(
        &self,
        workflow: &sdw_domain::workflow::Workflow,
        expected_revision: i64,
    ) -> RepoResult<bool>;
    fn get(&self, id: &WorkflowId) -> RepoResult<Option<sdw_domain::workflow::Workflow>>;
    fn list(
        &self,
        project_id: Option<&ProjectId>,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<sdw_domain::workflow::Workflow>>;
    fn delete(&self, id: &WorkflowId) -> RepoResult<bool>;
}

pub trait WorkflowRunRepo: Send + Sync {
    fn insert(&self, run: &sdw_domain::workflow::WorkflowRun) -> RepoResult<()>;
    fn update(&self, run: &sdw_domain::workflow::WorkflowRun) -> RepoResult<bool>;
    fn get(&self, id: &WorkflowRunId) -> RepoResult<Option<sdw_domain::workflow::WorkflowRun>>;
    fn list(
        &self,
        workflow_id: &WorkflowId,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<sdw_domain::workflow::WorkflowRun>>;
    /// 请求取消：排队中直接落 cancelled，运行中只置标记。返回是否有变化。
    fn request_cancel(&self, id: &WorkflowRunId) -> RepoResult<bool>;
    /// 服务重启后把遗留的 queued/running 标记为失败，返回条数。
    fn interrupt_unfinished(&self) -> RepoResult<usize>;
}

pub trait ConfigRepo: Send + Sync {
    fn list(
        &self,
        kind: &str,
        scope: ConfigScope,
        project_id: Option<&ProjectId>,
    ) -> RepoResult<Vec<ConfigItem>>;
    fn get(&self, key: &ConfigKey) -> RepoResult<Option<ConfigItem>>;
    fn upsert(&self, item: &ConfigItem) -> RepoResult<()>;
    fn delete(&self, key: &ConfigKey) -> RepoResult<()>;
    fn versions(&self, key: &ConfigKey) -> RepoResult<Vec<ConfigVersion>>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimelineRecord {
    pub project_id: ProjectId,
    pub branch_id: BranchId,
    pub doc: TimelineDoc,
    pub revision: u64,
    pub updated_at: i64,
}

pub trait TimelineRepo: Send + Sync {
    fn get(
        &self,
        project_id: &ProjectId,
        branch_id: &BranchId,
    ) -> RepoResult<Option<TimelineRecord>>;
    fn upsert(&self, record: &TimelineRecord) -> RepoResult<()>;
}

/// 工程分支仓储。`is_current` 在每个工程内唯一（数据库部分索引兜底）。
pub trait BranchRepo: Send + Sync {
    fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<Branch>>;
    fn get(&self, project_id: &ProjectId, id: &BranchId) -> RepoResult<Option<Branch>>;
    fn current(&self, project_id: &ProjectId) -> RepoResult<Option<Branch>>;
    fn insert(&self, branch: &Branch) -> RepoResult<()>;
    /// 事务内把 `branch_id` 设为当前分支；分支不属于该工程时 NotFound。
    fn set_current(
        &self,
        project_id: &ProjectId,
        branch_id: &BranchId,
        updated_at: i64,
    ) -> RepoResult<()>;
}

pub trait ReviewRepo: Send + Sync {
    fn add_note(&self, note: &ReviewNote) -> RepoResult<()>;
    fn notes(&self, asset_id: &AssetId) -> RepoResult<Vec<ReviewNote>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackRecord {
    pub id: String,
    pub project_id: ProjectId,
    pub rel_path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub created_at: i64,
}

pub trait PackRepo: Send + Sync {
    fn insert(&self, pack: &PackRecord) -> RepoResult<()>;
    fn get(&self, id: &str) -> RepoResult<Option<PackRecord>>;
    fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<PackRecord>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackEntry {
    pub path: String,
    pub bytes: Vec<u8>,
}

pub trait PackWriter: Send + Sync {
    /// 本地文件系统实现返回包根目录，供桌面端定位已生成的 `.sdwpack`。
    fn root(&self) -> Option<&Path> {
        None
    }

    fn write(
        &self,
        project_id: &ProjectId,
        pack_id: &str,
        entries: &[PackEntry],
    ) -> Result<(String, u64, String), String>;

    /// 原样保存上传的 `.sdwpack` 字节（导入时保留源包，便于再次下载/校验）。
    fn store(
        &self,
        project_id: &ProjectId,
        pack_id: &str,
        bytes: &[u8],
    ) -> Result<(String, u64, String), String>;

    fn read(&self, rel_path: &str) -> Result<Vec<u8>, String>;
}

/// 读取 `.sdwpack`（zip）字节。实现方负责拒绝不安全路径、超量条目和压缩炸弹。
pub trait PackReader: Send + Sync {
    fn unpack(&self, bytes: &[u8]) -> Result<Vec<PackEntry>, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportRecord {
    pub id: String,
    pub project_id: ProjectId,
    /// 导出时所用的分支；旧记录/批次导出可能为空。
    pub branch_id: Option<BranchId>,
    pub rel_path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub created_at: i64,
}

pub trait ExportRepo: Send + Sync {
    fn insert(&self, export: &ExportRecord) -> RepoResult<()>;
    fn get(&self, id: &str) -> RepoResult<Option<ExportRecord>>;
    fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<ExportRecord>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposeTransition {
    Fade,
    Dissolve,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComposeEffect {
    pub kind: sdw_domain::timeline::EffectKind,
    pub duration_ms: u64,
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComposeClip {
    pub rel_path: String,
    pub kind: AssetKind,
    /// 主轨上的起点；片段之间的空隙会在导出中保留为黑场。
    pub start_ms: u64,
    pub duration_ms: u64,
    /// 与前一个片段之间的转场；`None`/0 表示硬切。
    pub transition: Option<(ComposeTransition, u64)>,
    pub effect: Option<ComposeEffect>,
    pub source_in_ms: u64,
    pub speed: f64,
    pub volume: f64,
    pub fade_in_ms: u64,
    pub fade_out_ms: u64,
}

/// 叠加轨片段：画中画/贴片，按时间窗口叠在主轨上。
#[derive(Debug, Clone, PartialEq)]
pub struct ComposeOverlay {
    pub rel_path: String,
    pub kind: AssetKind,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub effect: Option<ComposeEffect>,
    pub source_in_ms: u64,
    pub speed: f64,
    pub fade_in_ms: u64,
    pub fade_out_ms: u64,
    /// 相对画布中心的偏移（画布宽/高比例，-1..=1）。
    pub x: f64,
    pub y: f64,
    /// 叠加画面宽度占画布宽度的比例（0.05..=1）。
    pub scale: f64,
    /// 不透明度（0..=1）。
    pub opacity: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComposeAudioClip {
    pub rel_path: String,
    pub start_ms: u64,
    pub duration_ms: u64,
    pub source_in_ms: u64,
    pub speed: f64,
    pub volume: f64,
    pub fade_in_ms: u64,
    pub fade_out_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposeSubtitle {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComposeSpec {
    pub id: String,
    pub project_id: ProjectId,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub clips: Vec<ComposeClip>,
    /// 主轨之上的叠加片段，按数组顺序从下往上叠。
    pub overlays: Vec<ComposeOverlay>,
    pub audio: Vec<ComposeAudioClip>,
    pub subtitles: Vec<ComposeSubtitle>,
}

/// 图片序列 → 视频（白模运镜、逐帧动画）。每帧等长，时长 = 帧数 / fps。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameSequenceSpec {
    pub project_id: ProjectId,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// 按播放顺序排列的素材相对路径。
    pub frames: Vec<String>,
}

pub trait VideoComposer: Send + Sync {
    fn compose(&self, spec: &ComposeSpec) -> Result<(String, u64, String), String>;
    fn read(&self, rel_path: &str) -> Result<Vec<u8>, String>;
    /// 写入一个导出文件（短视频/交换包/剪映草稿 ZIP 等）；路径必须位于 `exports/` 下。
    fn write_export(&self, _rel_path: &str, _bytes: &[u8]) -> Result<(), String> {
        Err("当前合成器不支持写入导出文件".into())
    }
    /// 返回导出根目录；远程/内存合成器返回 `None`。
    fn export_root(&self) -> Option<PathBuf> {
        None
    }
    /// 直接返回 MP4 字节，不落导出目录；调用方负责入库。
    fn compose_frames(&self, spec: &FrameSequenceSpec) -> Result<Vec<u8>, String>;
    /// 本机 ffmpeg 是否可执行（导出前检查用）。
    fn is_available(&self) -> bool {
        true
    }
    /// 烧录字幕需要的字体是否可用。
    fn subtitle_font_available(&self) -> bool {
        true
    }
}

/// 媒体体检得到的原始事实；质量判定在应用层做。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaFacts {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<u64>,
    pub has_video: bool,
    pub has_audio: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MediaProbeOutcome {
    Facts(MediaFacts),
    /// 本机没有探测器（例如 ffprobe 缺失）：保持 unchecked。
    Unavailable(String),
    /// 文本/其它类型不需要体检。
    Unsupported,
    /// 文件本身解不开：判 fail。
    Invalid(String),
}

/// 媒体体检端口：图片读头部，音视频走 ffprobe。
pub trait MediaProbe: Send + Sync {
    fn probe(&self, bytes: &[u8], kind: AssetKind, extension: &str) -> MediaProbeOutcome;
}

/// 资产体检结论。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QualityVerdict {
    pub quality: Quality,
    pub reason: Option<String>,
}

/// 事件端口。实现方可以是内存广播、SSE、或未来的持久化 outbox。
pub trait EventSink: Send + Sync {
    fn publish(&self, topic: EventTopic, project_id: Option<String>);

    /// 带安全元数据的失效通知。默认实现退化为普通失效，兼容测试替身。
    fn publish_data(
        &self,
        topic: EventTopic,
        project_id: Option<String>,
        _data: serde_json::Value,
    ) {
        self.publish(topic, project_id);
    }
}

/// 结构化数据库查询结果。结果只包含列名与 JSON 值，不携带连接或语句句柄。
#[derive(Debug, Clone, PartialEq)]
pub struct SqlQueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    pub truncated: bool,
    pub elapsed_ms: u64,
}

/// Agent 对隔离数据库副本的结构化查询条件。
#[derive(Debug, Clone, PartialEq)]
pub struct AgentDatabaseQuery {
    pub table: String,
    pub columns: Option<Vec<String>>,
    pub filters: BTreeMap<String, serde_json::Value>,
    pub order_by: Option<String>,
    pub descending: bool,
    pub limit: usize,
}

/// Agent 数据库副本合并结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentDatabaseMerge {
    pub changed_rows: usize,
    pub tables: Vec<String>,
}

/// Agent 的隔离数据库端口。
///
/// 实现方负责把当前作用域的数据导出成不含作用域字段的镜像库，并在合并时逐行校验：
/// 只接受白名单表和字段、只允许修改当前作用域行；任何不合规改动都必须整体拒绝。
pub trait AgentDatabase: Send + Sync {
    /// 按当前作用域生成一份 Agent 可修改的镜像库。
    fn export_agent_database(
        &self,
        project_id: &ProjectId,
        mirror_path: &Path,
    ) -> Result<(), String>;

    /// 对比镜像与生成时的基线快照，校验后原子合并到主库。
    fn merge_agent_database(
        &self,
        project_id: &ProjectId,
        mirror_path: &Path,
        baseline_path: &Path,
    ) -> Result<AgentDatabaseMerge, String>;

    /// 对镜像执行结构化只读查询；不接受 SQL 文本。
    fn query_agent_database(
        &self,
        mirror_path: &Path,
        query: &AgentDatabaseQuery,
    ) -> Result<SqlQueryResult, String>;

    /// 在隔离副本中写入一个模型路由覆盖项；尚未落盘，需调用方继续走校验合并。
    fn set_agent_model_config(
        &self,
        mirror_path: &Path,
        role: &str,
        patch: &serde_json::Value,
    ) -> Result<(), String>;

    /// 从隔离副本中移除不可用模型，避免 Python/Shell 绕过工具层直接读到。
    fn remove_agent_model_config(&self, mirror_path: &Path, role: &str) -> Result<(), String>;
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BlobError {
    #[error("文件存储失败: {0}")]
    Io(String),

    #[error("{0}")]
    Invalid(String),

    #[error("{0} 不存在")]
    NotFound(String),
}

/// 素材二进制存储。内容寻址；实现方负责落盘和路径安全。
pub trait BlobStore: Send + Sync {
    fn put(
        &self,
        project_id: &ProjectId,
        hash: &str,
        extension: &str,
        bytes: &[u8],
    ) -> Result<String, BlobError>;

    fn read(&self, rel_path: &str) -> Result<Vec<u8>, BlobError>;

    /// 只判断文件在不在，不读内容；默认实现退化为 read。
    fn exists(&self, rel_path: &str) -> bool {
        self.read(rel_path).is_ok()
    }

    /// 删除文件；返回是否真的删掉了。不支持删除的存储默认视为「文件本来就不在」。
    fn remove(&self, _rel_path: &str) -> Result<bool, BlobError> {
        Ok(false)
    }
}

pub trait CharacterRepo: Send + Sync {
    fn list(&self, project_id: Option<&ProjectId>) -> RepoResult<Vec<CharacterCard>>;
    fn get(&self, id: &CharacterId) -> RepoResult<Option<CharacterCard>>;
    fn insert(&self, card: &CharacterCard) -> RepoResult<()>;
    fn update(&self, card: &CharacterCard) -> RepoResult<()>;
    fn delete(&self, id: &CharacterId) -> RepoResult<()>;
}

pub trait EpisodeRepo: Send + Sync {
    fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<Episode>>;
    fn get(&self, id: &EpisodeId) -> RepoResult<Option<Episode>>;
    fn next_number(&self, project_id: &ProjectId) -> RepoResult<u32>;
    fn insert(&self, episode: &Episode) -> RepoResult<()>;
    fn update(&self, episode: &Episode) -> RepoResult<()>;
    fn delete(&self, id: &EpisodeId) -> RepoResult<bool>;
}

/// 风格卡 / 特效模板的自定义资源行。`doc` 保存完整领域对象 JSON。
#[derive(Debug, Clone, PartialEq)]
pub struct ResourceCardRecord {
    pub id: String,
    pub kind: sdw_domain::library::ResourceKind,
    pub scope: sdw_domain::library::ResourceScope,
    pub project_id: Option<ProjectId>,
    pub doc: serde_json::Value,
    pub created_at: i64,
    pub updated_at: i64,
}

pub trait ResourceCardRepo: Send + Sync {
    /// `project_id = None` 列出全局行；`Some` 列出该工程的行。
    fn list(
        &self,
        kind: sdw_domain::library::ResourceKind,
        project_id: Option<&ProjectId>,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<ResourceCardRecord>>;
    fn get(&self, id: &str) -> RepoResult<Option<ResourceCardRecord>>;
    fn insert(&self, record: &ResourceCardRecord) -> RepoResult<()>;
    fn update(&self, record: &ResourceCardRecord) -> RepoResult<bool>;
    fn delete(&self, id: &str) -> RepoResult<bool>;
}

/// 设备与一次性配对码仓储。设备撤销写 `revoked_at`，不物理删除。
pub trait DeviceRepo: Send + Sync {
    fn insert_device(&self, device: &Device) -> RepoResult<()>;
    fn list_devices(&self) -> RepoResult<Vec<Device>>;
    fn get_device(&self, id: &DeviceId) -> RepoResult<Option<Device>>;
    /// 只撤销未撤销的设备；返回是否真的写入了 `revoked_at`。
    fn revoke_device(&self, id: &DeviceId, revoked_at: i64) -> RepoResult<bool>;
    fn find_by_token_hash(&self, token_hash: &str) -> RepoResult<Option<Device>>;
    fn touch_device(&self, id: &DeviceId, last_seen_at: i64) -> RepoResult<()>;

    fn insert_pairing_code(&self, code: &PairingCode) -> RepoResult<()>;
    fn get_pairing_code(&self, code_hash: &str) -> RepoResult<Option<PairingCode>>;
    /// 原子消费：只有未使用且未过期时才写 `used_at`。
    fn consume_pairing_code(&self, code_hash: &str, used_at: i64, now: i64) -> RepoResult<bool>;
    /// 清理过期/已用码，并只保留最近 `keep` 个未使用码；返回删除行数。
    fn prune_pairing_codes(&self, keep: usize, now: i64) -> RepoResult<usize>;
}

/// 设备能力需要知道本机 HTTPS 指纹与局域网地址；由组合根注入。
pub trait DeviceEnvironment: Send + Sync {
    fn ca_fingerprint(&self) -> Option<String>;
    /// 已去掉结尾 `/` 的 `https://<局域网地址>:<端口>`。
    fn https_base_url(&self) -> Option<String>;
}

/// 一次平台同步的完成状态。
#[derive(Debug, Clone, Copy)]
pub struct PlatformSyncFinish<'a> {
    pub status: &'a str,
    pub source: &'a str,
    pub items: i64,
    pub note: &'a str,
    pub error: Option<&'a str>,
    pub finished_at: i64,
}

/// 平台账号 / 发布记录 / 作品快照。
///
/// 作品同步是整批替换：同平台本次没返回的作品视为已删除，避免旧数据一直挂着。
pub trait PlatformRepo: Send + Sync {
    fn list_accounts(&self) -> RepoResult<Vec<PlatformAccount>>;
    fn get_account(&self, platform: &str) -> RepoResult<Option<PlatformAccount>>;
    fn upsert_account(&self, account: &PlatformAccount) -> RepoResult<()>;

    fn insert_publish(&self, record: &PublishRecord) -> RepoResult<()>;
    fn update_publish(&self, record: &PublishRecord) -> RepoResult<bool>;
    fn get_publish(&self, id: &PublishRecordId) -> RepoResult<Option<PublishRecord>>;
    fn list_publishes(&self, platform: &str, limit: usize) -> RepoResult<Vec<PublishRecord>>;

    /// 按 `(platform, platform_work_id)` upsert；本次没返回的旧作品保留，
    /// 避免平台只返回第一页时把后面的作品误删。
    fn upsert_works(&self, platform: &str, works: &[PlatformWork]) -> RepoResult<usize>;
    fn list_works(&self, platform: &str, limit: usize) -> RepoResult<Vec<PlatformWork>>;

    fn insert_sync_run(&self, run: &PlatformSyncRun) -> RepoResult<()>;
    fn finish_sync_run(
        &self,
        id: &PlatformSyncRunId,
        finish: PlatformSyncFinish<'_>,
    ) -> RepoResult<()>;
    /// 最近一次成功同步完成的时间；没同步过就是 None。
    fn last_synced_at(&self, platform: &str) -> RepoResult<Option<i64>>;
}

/// 浏览器自动化失败原因。`Unavailable` = 本机没法开浏览器；`NeedsLogin` = 会话过期；
/// `Failed` = 页面改版/选择器失配/平台拒绝。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum BrowserError {
    #[error("{0}")]
    Unavailable(String),
    #[error("{0}")]
    NeedsLogin(String),
    #[error("{0}")]
    Failed(String),
}

pub type BrowserResult<T> = Result<T, BrowserError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginOpen {
    pub url: String,
    pub reused: bool,
    pub headed: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginProbe {
    pub logged_in: bool,
    pub url: String,
    pub cookie_count: i64,
    pub matched_cookies: Vec<String>,
    pub message: String,
}

/// 同步抓取结果：平台接口响应体原样带回，由领域层纯解析器归一化。
#[derive(Debug, Clone, PartialEq)]
pub struct WorksFetch {
    pub url: String,
    pub source: String,
    pub api_bodies: Vec<serde_json::Value>,
    pub dom_items: Vec<serde_json::Value>,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishSelectors {
    pub file_input: String,
    pub title: String,
    pub desc: String,
    pub submit_labels: Vec<String>,
    pub upload_entry_labels: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishRequest {
    pub platform: String,
    pub publish_url: String,
    pub title: String,
    pub desc: String,
    pub tags: Vec<String>,
    pub file_path: PathBuf,
    pub cover_path: Option<PathBuf>,
    pub selectors: PublishSelectors,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishOutcome {
    Published,
    NeedsUserAction,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishAttempt {
    pub outcome: PublishOutcome,
    pub message: String,
    pub remote_id: Option<String>,
    pub url: Option<String>,
}

/// 有头/无头 Chrome + CDP。生产实现由 `sdw-adapters` 提供；测试用 fake。
#[async_trait]
pub trait PlatformBrowser: Send + Sync {
    async fn open_login(
        &self,
        spec: &crate::platform::PlatformSpec,
        profile_dir: &Path,
        login_script: Option<&Path>,
    ) -> BrowserResult<LoginOpen>;

    async fn probe_login(&self, spec: &crate::platform::PlatformSpec) -> BrowserResult<LoginProbe>;

    async fn close(&self, platform: &str) -> BrowserResult<()>;

    async fn fetch_works(
        &self,
        spec: &crate::platform::PlatformSpec,
        profile_dir: &Path,
    ) -> BrowserResult<WorksFetch>;

    async fn publish(
        &self,
        spec: &crate::platform::PlatformSpec,
        profile_dir: &Path,
        request: &PublishRequest,
    ) -> BrowserResult<PublishAttempt>;
}

pub type SharedProjectRepo = Arc<dyn ProjectRepo>;
pub type SharedAssetRepo = Arc<dyn AssetRepo>;
pub type SharedJobRepo = Arc<dyn JobRepo>;
pub type SharedConfigRepo = Arc<dyn ConfigRepo>;
pub type SharedTimelineRepo = Arc<dyn TimelineRepo>;
pub type SharedBranchRepo = Arc<dyn BranchRepo>;
pub type SharedReviewRepo = Arc<dyn ReviewRepo>;
pub type SharedPackRepo = Arc<dyn PackRepo>;
pub type SharedPackWriter = Arc<dyn PackWriter>;
pub type SharedPackReader = Arc<dyn PackReader>;
pub type SharedExportRepo = Arc<dyn ExportRepo>;
pub type SharedPlatformRepo = Arc<dyn PlatformRepo>;
pub type SharedPlatformBrowser = Arc<dyn PlatformBrowser>;
pub type SharedVideoComposer = Arc<dyn VideoComposer>;
pub type SharedEventSink = Arc<dyn EventSink>;
pub type SharedBlobStore = Arc<dyn BlobStore>;
pub type SharedThumbnailer = Arc<dyn Thumbnailer>;
pub type SharedDeviceRepo = Arc<dyn DeviceRepo>;
pub type SharedDeviceEnvironment = Arc<dyn DeviceEnvironment>;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ThumbError {
    #[error("{0}")]
    Unsupported(String),

    #[error("{0}")]
    Io(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumbnail {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

pub trait Thumbnailer: Send + Sync {
    fn thumb(&self, hash: &str, bytes: &[u8], width: u32) -> Result<Thumbnail, ThumbError>;
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ExecutorError {
    #[error("{0}")]
    Failed(String),

    #[error("{0}")]
    Unavailable(String),

    #[error("作业已取消")]
    Cancelled,
}

/// 作业执行器。真实模型/本地渲染由 adapters 实现；测试用 fake。
#[async_trait]
pub trait JobExecutor: Send + Sync {
    async fn execute(&self, job: &Job) -> Result<serde_json::Value, ExecutorError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRoute {
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub api_key_env: Option<String>,
    pub timeout_secs: u64,
    /// provider 专属配置（ComfyUI workflow 等）。
    pub options: serde_json::Value,
}

/// 模型输入/输出模态。路由按这些模态匹配模型的二部图能力。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelModality {
    Text,
    Image,
    Audio,
    Video,
}

impl ModelModality {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Audio => "audio",
            Self::Video => "video",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "text" => Some(Self::Text),
            "image" => Some(Self::Image),
            "audio" => Some(Self::Audio),
            "video" => Some(Self::Video),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRouteRequirement {
    pub kind: JobKind,
    pub inputs: Vec<ModelModality>,
    pub outputs: Vec<ModelModality>,
    /// 图片/视频作业绑定的风格家族；自动路由据此决定首选模型与替换顺序。
    pub style_family: Option<StyleFamily>,
    /// 风格卡自定义的模型次序（`provider:model` 或纯模型 ID）。
    pub model_order: Vec<String>,
}

impl ModelRouteRequirement {
    pub fn for_kind(kind: JobKind) -> Self {
        match kind {
            JobKind::Text => Self {
                kind,
                inputs: vec![ModelModality::Text],
                outputs: vec![ModelModality::Text],
                style_family: None,
                model_order: Vec::new(),
            },
            JobKind::Image => Self {
                kind,
                inputs: vec![ModelModality::Text],
                outputs: vec![ModelModality::Image],
                style_family: None,
                model_order: Vec::new(),
            },
            JobKind::Video => Self {
                kind,
                inputs: vec![ModelModality::Text],
                outputs: vec![ModelModality::Video],
                style_family: None,
                model_order: Vec::new(),
            },
            JobKind::Audio => Self {
                kind,
                inputs: vec![ModelModality::Text],
                outputs: vec![ModelModality::Audio],
                style_family: None,
                model_order: Vec::new(),
            },
            JobKind::Asr => Self {
                kind,
                inputs: vec![ModelModality::Audio],
                outputs: vec![ModelModality::Text],
                style_family: None,
                model_order: Vec::new(),
            },
            JobKind::Vision => Self {
                kind,
                inputs: vec![ModelModality::Text, ModelModality::Image],
                outputs: vec![ModelModality::Text],
                style_family: None,
                model_order: Vec::new(),
            },
            JobKind::Other => Self {
                kind,
                inputs: Vec::new(),
                outputs: Vec::new(),
                style_family: None,
                model_order: Vec::new(),
            },
        }
    }

    pub fn with_image_input(mut self) -> Self {
        if !self.inputs.contains(&ModelModality::Image) {
            self.inputs.push(ModelModality::Image);
        }
        self
    }

    pub fn with_style_family(mut self, style_family: Option<StyleFamily>) -> Self {
        self.style_family = style_family;
        self
    }

    pub fn with_model_order(mut self, model_order: Vec<String>) -> Self {
        self.model_order = model_order;
        self
    }
}

pub trait ModelRouteResolver: Send + Sync {
    fn resolve(&self, project_id: ProjectId, kind: JobKind) -> Result<Option<ModelRoute>, String>;

    /// 按具体输入/输出模态选择路由；旧实现默认退回按作业类型解析。
    fn resolve_for(
        &self,
        project_id: ProjectId,
        requirement: &ModelRouteRequirement,
    ) -> Result<Option<ModelRoute>, String> {
        self.resolve(project_id, requirement.kind)
    }

    /// 按优先级返回候选路由。执行器只在外部模型调用失败时按顺序替换。
    fn resolve_candidates_for(
        &self,
        project_id: ProjectId,
        requirement: &ModelRouteRequirement,
    ) -> Result<Vec<ModelRoute>, String> {
        Ok(self
            .resolve_for(project_id, requirement)?
            .into_iter()
            .collect())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GatewayError {
    #[error("{0}")]
    Unavailable(String),

    #[error("{0}")]
    Failed(String),
}

/// 一次生成的真实用量。只用于对账/展示，不参与花费确认（金额仍由价格表算）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct UsageStats {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub media_seconds: f64,
    pub characters: u64,
}

impl UsageStats {
    pub fn is_empty(&self) -> bool {
        self.prompt_tokens == 0
            && self.completion_tokens == 0
            && self.media_seconds <= 0.0
            && self.characters == 0
    }
}

/// 语音转写请求：文件字节 + 可选语言/提示词。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptionRequest {
    pub bytes: Vec<u8>,
    pub filename: String,
    pub mime: String,
    pub language: Option<String>,
    pub prompt: Option<String>,
    /// 请求分段时间戳（verbose_json）。
    pub segments: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptionSegment {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Transcription {
    pub text: String,
    /// provider 回报的音频时长；没有时为 0。
    pub seconds: f64,
    pub segments: Vec<TranscriptionSegment>,
}

/// 视觉分析请求：图片字节 + 提示词。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisionRequest {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub prompt: String,
    pub max_tokens: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VisionResult {
    pub text: String,
    pub usage: UsageStats,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GeneratedMedia {
    pub bytes: Vec<u8>,
    pub mime: String,
    /// provider 明确返回的时长/秒数；本地/未返回时为 0。
    pub usage: UsageStats,
}

/// 图片局部重绘请求：底图 + 可选遮罩 + 提示词。
///
/// 和普通生成一样按图片价格估价；遮罩必须是同尺寸图片（透明区域为可编辑区）。
#[derive(Debug, Clone, PartialEq)]
pub struct ImageEditRequest {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub mask: Option<AssetBytes>,
    pub prompt: String,
    pub width: u32,
    pub height: u32,
    /// 作业原始输入。ComfyUI 从里面读 `negative`/`seed`/`steps`/`job_id`，
    /// OpenAI-compatible 忽略它。
    pub options: serde_json::Value,
}

/// 媒体生成请求：金额估价和实际生成都用同一组参数，避免“按 720p 估价、
/// 实际生成 1080p”这种不一致。`options` 是作业原始输入，provider 专用字段
/// （voice/format 等）从这里读，不参与截图/资产元数据。
#[derive(Debug, Clone, PartialEq)]
pub struct MediaRequest {
    pub kind: JobKind,
    pub prompt: String,
    pub count: u64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub duration_s: f64,
    pub options: serde_json::Value,
}

impl MediaRequest {
    pub fn size(&self) -> String {
        format!("{}x{}", self.width, self.height)
    }
}

#[async_trait]
pub trait ModelGateway: Send + Sync {
    async fn chat(
        &self,
        route: &ModelRoute,
        prompt: &str,
        max_tokens: u64,
    ) -> Result<String, GatewayError>;

    /// 与 `chat` 相同，但额外返回供应商报告的真实 token 用量。
    /// 默认实现兼容只返回文本的实现；真实网关应覆盖它。
    async fn chat_with_usage(
        &self,
        route: &ModelRoute,
        prompt: &str,
        max_tokens: u64,
    ) -> Result<(String, UsageStats), GatewayError> {
        Ok((
            self.chat(route, prompt, max_tokens).await?,
            UsageStats::default(),
        ))
    }

    /// 视觉分析（图片 + 提示词 → 文本）。默认不支持。
    async fn vision(
        &self,
        _route: &ModelRoute,
        _request: &VisionRequest,
    ) -> Result<VisionResult, GatewayError> {
        Err(GatewayError::Unavailable(
            "当前模型网关不支持视觉分析".into(),
        ))
    }

    /// 语音转写。默认不支持；OpenAI-compatible 应覆盖。
    async fn transcribe(
        &self,
        _route: &ModelRoute,
        _request: &TranscriptionRequest,
    ) -> Result<Transcription, GatewayError> {
        Err(GatewayError::Unavailable(
            "当前模型网关不支持语音转写".into(),
        ))
    }

    /// 生成 image/video/audio。`Other` 由实现返回 Unavailable。
    async fn media(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError>;

    /// 图片局部重绘（底图 + 可选遮罩）。默认不支持。
    async fn edit_image(
        &self,
        _route: &ModelRoute,
        _request: &ImageEditRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        Err(GatewayError::Unavailable(
            "当前模型网关不支持图片局部重绘".into(),
        ))
    }
}

/// 供 Agent 工具和路由层读取生产环境的模型判活结果。
pub trait ModelAvailability: Send + Sync {
    fn can_try(&self, provider: &str, base_url: &str, model: &str) -> bool;

    /// 判断一份模型配置能否进入生产候选链。实现可用供应商标准环境变量
    /// 修正旧配置里遗留的 `SDW_*` env 名，再叠加真实调用判活结果。
    fn configured_available(
        &self,
        provider: &str,
        base_url: &str,
        model: &str,
        key_env: Option<&str>,
    ) -> bool {
        if let Some(name) = key_env {
            if !std::env::var(name)
                .map(|value| !value.trim().is_empty())
                .unwrap_or(false)
            {
                return false;
            }
        }
        self.can_try(provider, base_url, model)
    }

    fn unavailable_reason(&self, _provider: &str, _base_url: &str, _model: &str) -> Option<String> {
        None
    }
}

/// 视频镜头切分结果（纯检测，不生成素材）。
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedShots {
    pub duration_s: f64,
    pub shots: Vec<(f64, f64)>,
}

/// 单个镜头的本地运动取证结果。数值来自低分辨率灰度帧，只描述画面变化，
/// 不直接证明素材是实拍、AI 生成还是静图运动。
#[derive(Debug, Clone, PartialEq)]
pub struct ShotMotionEvidence {
    pub start_s: f64,
    pub end_s: f64,
    pub sampled_frames: u32,
    pub sample_interval_s: f64,
    /// 抽样帧平均亮度，范围 0–255。
    pub mean_luma: f64,
    /// 相邻抽样帧的平均绝对亮度差，范围 0–255。
    pub mean_frame_diff: f64,
    /// 相邻抽样帧中，亮度变化超过阈值的像素比例，范围 0–1。
    pub changed_pixel_ratio: f64,
    /// 相邻抽样帧几乎不变的帧对比例，范围 0–1。
    pub freeze_ratio: f64,
    /// 全局平移提示，按画面宽度/高度的百分比每秒计；符号表示方向。
    pub global_shift_x_pct_per_s: f64,
    pub global_shift_y_pct_per_s: f64,
    pub motion_hint: ShotMotionHint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShotMotionHint {
    InsufficientSamples,
    Frozen,
    GlobalShift,
    Moving,
}

impl ShotMotionHint {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InsufficientSamples => "insufficient_samples",
            Self::Frozen => "frozen",
            Self::GlobalShift => "global_shift",
            Self::Moving => "moving",
        }
    }
}

/// 镜头切分与本地运动证据。运动取证失败时仍保留切镜结果，并明确记录失败原因。
#[derive(Debug, Clone, PartialEq)]
pub struct DetectedVideo {
    pub shots: DetectedShots,
    pub motion_evidence: Vec<ShotMotionEvidence>,
    pub motion_error: Option<String>,
}

/// 一次素材源搜索命中的条目（还没下载入库）。
#[derive(Debug, Clone, PartialEq)]
pub struct SourceHit {
    pub site: String,
    pub id: String,
    pub title: String,
    /// image / video / audio / model / icon
    pub kind: String,
    pub page_url: String,
    pub download_url: String,
    pub preview_url: Option<String>,
    pub license: String,
    pub author: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub commercial_ok: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceSearchQuery {
    pub q: String,
    pub kind: Option<String>,
    pub site: Option<String>,
    pub limit: usize,
}

/// 单个站点的搜索状态；`status` 是 ok/empty/missing_key/unmapped/unsupported/error。
#[derive(Debug, Clone, PartialEq)]
pub struct SourceSiteOutcome {
    pub site: String,
    pub status: String,
    pub reason: Option<String>,
    pub count: usize,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceSearchReport {
    pub results: Vec<SourceHit>,
    pub sites: Vec<SourceSiteOutcome>,
}

/// 从素材源下载回来的原始字节。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedSource {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub filename: String,
}

/// 素材源下载器。实现必须做 SSRF 校验（只允许公网 http/https）和大小上限。
#[async_trait]
pub trait SourceDownloader: Send + Sync {
    async fn download(&self, url: &str, max_bytes: u64) -> Result<DownloadedSource, String>;
}

/// 给导入的素材补标签（来源/许可/作者）；AssetService 实现它。
pub trait AssetLabelSink: Send + Sync {
    fn add_label(
        &self,
        asset_id: AssetId,
        key: &str,
        value: &str,
        source: &str,
    ) -> Result<(), crate::error::AppError>;
    fn labels(
        &self,
        asset_id: AssetId,
    ) -> Result<Vec<sdw_domain::asset::AssetLabel>, crate::error::AppError>;
}

/// 单个素材站的搜索适配器。只允许访问该站固定官方接口。
#[async_trait]
pub trait SourceSearcher: Send + Sync {
    fn site_id(&self) -> &'static str;
    async fn search(
        &self,
        q: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SourceHit>, String>;
}

pub trait ShotDetector: Send + Sync {
    fn detect(&self, bytes: &[u8], extension: &str) -> Result<DetectedShots, String>;

    /// 对已切好的镜头做低分辨率运动取证。默认实现不提供证据，保持旧适配器兼容。
    fn analyze_motion(
        &self,
        _bytes: &[u8],
        _extension: &str,
        _shots: &[(f64, f64)],
    ) -> Result<Vec<ShotMotionEvidence>, String> {
        Ok(Vec::new())
    }

    /// 切镜并附带运动证据。未覆写时分别调用 `detect` 与 `analyze_motion`；
    /// ffmpeg 适配器会覆写以复用同一份临时输入文件。
    fn detect_with_motion(&self, bytes: &[u8], extension: &str) -> Result<DetectedVideo, String> {
        let shots = self.detect(bytes, extension)?;
        match self.analyze_motion(bytes, extension, &shots.shots) {
            Ok(evidence) if evidence.is_empty() => Ok(DetectedVideo {
                shots,
                motion_evidence: evidence,
                motion_error: None,
            }),
            Ok(evidence) if evidence.len() == shots.shots.len() => Ok(DetectedVideo {
                shots,
                motion_evidence: evidence,
                motion_error: None,
            }),
            Ok(evidence) => {
                let shot_count = shots.shots.len();
                Ok(DetectedVideo {
                    shots,
                    motion_evidence: Vec::new(),
                    motion_error: Some(format!(
                        "运动证据数量与镜头数不一致：证据 {}，镜头 {shot_count}",
                        evidence.len()
                    )),
                })
            }
            Err(error) => Ok(DetectedVideo {
                shots,
                motion_evidence: Vec::new(),
                motion_error: Some(error),
            }),
        }
    }
}

/// 从视频里抽一帧（镜头分析用，纯本地、不产生费用）。
pub trait FrameExtractor: Send + Sync {
    fn extract(&self, bytes: &[u8], extension: &str, at_s: f64) -> Result<AssetBytes, String>;

    /// 从视频里抽最后一帧（用于把已有视频尾帧作为下一个视频的首帧）。
    fn extract_last(&self, _bytes: &[u8], _extension: &str) -> Result<AssetBytes, String> {
        Err("未装配末帧抽取（需要 ffmpeg）".into())
    }

    /// 顺序抽帧并把每一帧立即交给调用方。
    ///
    /// 默认实现逐个调用 `extract`；真实 ffmpeg 实现复用一次临时输入文件，
    /// 并可通过阻塞回调反压长视频检查，避免所有帧同时驻留内存。
    fn extract_many_with(
        &self,
        bytes: &[u8],
        extension: &str,
        times: &[f64],
        visit: &mut dyn FnMut(f64, AssetBytes) -> Result<(), String>,
    ) -> Result<(), String> {
        for at_s in times {
            let frame = self.extract(bytes, extension, *at_s)?;
            visit(*at_s, frame)?;
        }
        Ok(())
    }

    /// 批量抽帧。默认逐个调用 `extract`；实现可以复用同一个临时输入文件。
    fn extract_many(
        &self,
        bytes: &[u8],
        extension: &str,
        times: &[f64],
    ) -> Result<Vec<AssetBytes>, String> {
        let mut frames = Vec::with_capacity(times.len());
        self.extract_many_with(bytes, extension, times, &mut |_, frame| {
            frames.push(frame);
            Ok(())
        })?;
        Ok(frames)
    }
}

/// 读取素材原始字节（首帧等需要把素材内容传给 provider）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetBytes {
    pub bytes: Vec<u8>,
    pub mime: String,
}

pub trait AssetFileSource: Send + Sync {
    fn read(&self, id: AssetId) -> Result<AssetBytes, crate::error::AppError>;
}

/// 生成结果入库端口。实现由 AssetService 提供，测试用 fake。
pub trait GeneratedAssetSink: Send + Sync {
    fn import(
        &self,
        project_id: ProjectId,
        filename: &str,
        bytes: &[u8],
    ) -> Result<Asset, crate::error::AppError>;

    /// 生成结果写入指定版本槽；同一批次或继续编辑的版本共用 `slot_id`。
    fn import_version(
        &self,
        project_id: ProjectId,
        filename: &str,
        bytes: &[u8],
        _slot_id: SlotId,
    ) -> Result<Asset, crate::error::AppError> {
        self.import(project_id, filename, bytes)
    }

    fn slot_for_asset(&self, _asset_id: AssetId) -> Option<SlotId> {
        None
    }

    /// 把本次生成实际使用的参数写为系统标签；重复标签由实现跳过。
    fn add_generated_labels(
        &self,
        _asset_id: AssetId,
        _labels: &[(String, String)],
    ) -> Result<(), crate::error::AppError> {
        Ok(())
    }
}

/// 新素材进入待审队列后的自动检查调度端口。
///
/// 调度失败不能阻断素材入库，因此调用方会把这里视为尽力而为的旁路能力。
pub trait ReviewAutoCheckSink: Send + Sync {
    fn schedule(&self, asset: &Asset) -> Result<(), crate::error::AppError>;
}

/// Agent 会话仓储。消息按写入顺序追加，不原地修改。
pub trait AgentRepo: Send + Sync {
    fn insert_session(&self, session: &AgentSession) -> RepoResult<()>;
    fn update_session(&self, session: &AgentSession) -> RepoResult<()>;
    fn delete_session(&self, id: &AgentSessionId) -> RepoResult<bool>;
    fn get_session(&self, id: &AgentSessionId) -> RepoResult<Option<AgentSession>>;
    fn list_sessions(
        &self,
        project_id: Option<&ProjectId>,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<AgentSession>>;
    /// 用户可见会话。内部提示词子会话 (`prompt_refiner`) 必须隐藏。
    fn list_visible_sessions(
        &self,
        project_id: Option<&ProjectId>,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<AgentSession>> {
        Ok(self
            .list_sessions(project_id, limit, after)?
            .into_iter()
            .filter(|session| {
                !matches!(
                    session.identity.as_str(),
                    sdw_domain::agent::PROMPT_REFINER_IDENTITY
                        | sdw_domain::agent::REVIEW_CHECKER_IDENTITY
                )
            })
            .collect())
    }
    fn append_message(&self, message: &AgentMessage) -> RepoResult<()>;
    fn messages(&self, session_id: &AgentSessionId, limit: usize) -> RepoResult<Vec<AgentMessage>>;
}

/// 模型返回的一轮结果：普通文本、工具调用，或两者都有。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AgentReply {
    pub content: Option<String>,
    pub tool_calls: Vec<ToolCall>,
    /// 供应商报告的真实 token 用量（缺失时为零）。
    pub usage: UsageStats,
}

/// 支持 tool calling 的对话端口。协议细节留在 adapters。
#[async_trait]
pub trait AgentModel: Send + Sync {
    async fn chat(
        &self,
        route: &ModelRoute,
        messages: &[AgentMessage],
        tools: &[ToolSpec],
        max_output_tokens: u64,
    ) -> Result<AgentReply, GatewayError>;
}

/// Agent 工具面端口。`sdw-tools` 实现，`sdw-app` 只负责编排。
pub trait ToolExecutor: Send + Sync {
    fn specs(&self) -> Vec<ToolSpec>;
    fn execute(
        &self,
        project_id: &ProjectId,
        name: &str,
        arguments: &serde_json::Value,
    ) -> Result<serde_json::Value, String>;

    /// 在 Agent 会话上下文执行工具。默认与普通执行一致；
    /// 作业工具会用它记录异步结果应回传的会话。
    fn execute_for_agent_session(
        &self,
        project_id: &ProjectId,
        _session_id: AgentSessionId,
        name: &str,
        arguments: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        self.execute(project_id, name, arguments)
    }

    /// 当前工程隔离工作区的绝对路径；只用于提示模型工作目录，不开放跨工程访问。
    fn workspace_context(&self, _project_id: &ProjectId) -> Option<String> {
        None
    }
}

/// 一次挂起中的工具审批。
#[derive(Debug, Clone, PartialEq)]
pub struct ToolAsk {
    pub id: String,
    pub session_id: AgentSessionId,
    pub project_id: Option<ProjectId>,
    pub tool: String,
    pub arguments: serde_json::Value,
    pub created_at: i64,
}

/// 工具审批策略：只有配置里列出的工具才需要用户确认。
pub trait ToolApprovalPolicy: Send + Sync {
    fn requires_approval(&self, tool: &str, project_id: Option<ProjectId>) -> bool;
}

/// 工具审批网关：挂起、排队、通知与用户决策。
#[async_trait]
pub trait ToolApprovalGate: Send + Sync {
    async fn ask(&self, ask: ToolAsk) -> sdw_domain::agent::ToolDecision;
    async fn pending(&self) -> Option<ToolAsk>;
    async fn answer(&self, id: &str, decision: sdw_domain::agent::ToolDecision) -> bool;
}

/// `ask_user` 的一个可点击选项。`value` 会回灌给 Agent，`label` 用于界面展示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserAskOption {
    pub value: String,
    pub label: String,
    pub description: String,
    pub group: Option<String>,
    pub preview_url: Option<String>,
}

/// 一次挂起中的 Agent 提问。与花费/工具审批分开，用户选择的是业务答案。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserAsk {
    pub id: String,
    pub session_id: AgentSessionId,
    pub project_id: Option<ProjectId>,
    /// `visual_style` 表示生成前缺少风格；其它值来自模型主动调用 ask_user。
    pub kind: String,
    pub question: String,
    pub detail: String,
    pub options: Vec<UserAskOption>,
    pub multiple: bool,
    pub allow_cancel: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserAskAnswer {
    pub selected: Vec<String>,
    pub cancelled: bool,
}

/// `ask_user` 挂起队列：Agent 等待用户点选后继续当前一轮工具调用。
#[async_trait]
pub trait UserAskGate: Send + Sync {
    async fn ask(&self, ask: UserAsk) -> UserAskAnswer;
    async fn pending(&self) -> Vec<UserAsk>;
    async fn answer(&self, id: &str, answer: UserAskAnswer) -> bool;
}

/// 生成前风格弹窗的数据来源。实现只返回当前工程可见的全局/工程风格卡。
pub trait StyleChoiceProvider: Send + Sync {
    fn style_options(&self, project_id: &ProjectId) -> Result<Vec<UserAskOption>, String>;
    fn style_exists(&self, style_id: &str) -> Result<bool, String>;
}

/// 对话模型路由：允许不绑定工程的全局会话。
pub trait AgentRouteResolver: Send + Sync {
    fn resolve_text(&self, project_id: Option<ProjectId>) -> Result<Option<ModelRoute>, String>;

    /// 按优先级返回文本模型候选；某一路由在真实调用中不可用时，本轮即可切换下一项。
    fn resolve_text_candidates(
        &self,
        project_id: Option<ProjectId>,
    ) -> Result<Vec<ModelRoute>, String> {
        Ok(self.resolve_text(project_id)?.into_iter().collect())
    }
}

/// 程序侧估价。实现只读价格表，不接受调用方传金额。
pub trait CostEstimator: Send + Sync {
    fn estimate_text(
        &self,
        route: &ModelRoute,
        prompt_chars: usize,
        max_output_tokens: u64,
    ) -> CostEstimate;
    fn estimate_media(&self, route: &ModelRoute, input: MediaCostInput) -> CostEstimate;
    fn threshold_cny(&self) -> f64;
    /// 按 provider 回报的真实 token 用量重算文本费用。价格表查不到时返回 None。
    fn actual_text_cost(
        &self,
        route: &ModelRoute,
        prompt_tokens: u64,
        completion_tokens: u64,
    ) -> Option<f64> {
        let _ = (route, prompt_tokens, completion_tokens);
        None
    }
}

/// 图片/视频估价的业务参数；数量/秒数/画布来自作业输入。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MediaCostInput {
    pub kind: JobKind,
    pub count: u64,
    pub duration_s: f64,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// 已放行的付费调用记录，用于月度预算与对账。
///
/// `total` 是放行时的程序估价（预算按它计算，偏保守）；`actual_total` 是
/// provider 回报真实用量后按价格表重算的金额，未必等于估价。
#[derive(Debug, Clone, PartialEq)]
pub struct CostUsage {
    pub id: String,
    pub project_id: Option<ProjectId>,
    pub subject: String,
    pub kind: String,
    pub provider: String,
    pub model: String,
    pub total: f64,
    /// 按真实 token/秒数重算的金额；没有真实用量时为 None。
    pub actual_total: Option<f64>,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub media_seconds: f64,
    pub characters: u64,
    pub currency: String,
    pub created_at: i64,
}

/// 调用结束后回写真实用量。`id` 来自 `CostTicket`。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsageUpdate {
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub media_seconds: f64,
    pub characters: u64,
    pub actual_total: Option<f64>,
}

/// 按 provider/model/kind 聚合的对账行。
#[derive(Debug, Clone, PartialEq)]
pub struct CostSummary {
    pub provider: String,
    pub model: String,
    pub kind: String,
    pub calls: u64,
    pub estimated_total: f64,
    pub actual_total: f64,
    pub unsettled_calls: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub media_seconds: f64,
    pub characters: u64,
}

/// 用户导入的供应商账单。
pub trait BillRepo: Send + Sync {
    fn insert(&self, bill: &sdw_domain::bill::CostBill) -> RepoResult<()>;
    fn list(
        &self,
        limit: usize,
        after: Option<&str>,
    ) -> RepoResult<Vec<sdw_domain::bill::CostBill>>;
    /// 与给定窗口有重叠的账单（按币种过滤）。
    fn list_between(
        &self,
        currency: &str,
        since_ms: i64,
        until_ms: i64,
        limit: usize,
    ) -> RepoResult<Vec<sdw_domain::bill::CostBill>>;
    fn delete(&self, id: &sdw_domain::ids::CostBillId) -> RepoResult<bool>;
}

pub trait CostLedger: Send + Sync {
    fn record(&self, usage: &CostUsage) -> RepoResult<()>;
    /// 回写真实用量。行不存在或已经回写过时返回 Ok(false)。
    fn update_usage(&self, id: &str, update: &UsageUpdate) -> RepoResult<bool> {
        let _ = (id, update);
        Ok(false)
    }
    /// 调用失败时作废预先记账的估算行（只删还没回写真实用量的行）。
    fn void_usage(&self, id: &str) -> RepoResult<bool> {
        let _ = id;
        Ok(false)
    }
    /// 当前自然月（UTC）的累计花费。
    fn month_total(&self, currency: &str) -> RepoResult<f64>;
    /// 按 provider/model/kind 聚合某时间点之后的用量。
    fn summary(&self, since_ms: i64) -> RepoResult<Vec<CostSummary>> {
        let _ = since_ms;
        Ok(Vec::new())
    }
    /// 指定币种 + 时间窗口内的用量（账单对账用）。
    fn summary_between(
        &self,
        currency: &str,
        since_ms: i64,
        until_ms: i64,
    ) -> RepoResult<Vec<CostSummary>> {
        let _ = (currency, since_ms, until_ms);
        Ok(Vec::new())
    }
}

/// 一次挂起中的花费确认。金额来自 `CostEstimate`。
#[derive(Debug, Clone, PartialEq)]
pub struct CostAsk {
    pub id: String,
    pub summary: String,
    pub estimate: CostEstimate,
    pub local_available: bool,
    pub local_reason: String,
    pub created_at: i64,
}

/// 花费确认网关。多个调用并发时由实现排队，一次只展示一个。
#[async_trait]
pub trait CostGate: Send + Sync {
    async fn ask(
        &self,
        summary: String,
        estimate: CostEstimate,
        local_available: bool,
        local_reason: String,
    ) -> CostDecision;
    async fn pending(&self) -> Option<CostAsk>;
    async fn answer(&self, id: &str, decision: CostDecision) -> bool;
}

/// Adobe 工程格式编解码（PSD / XFL / prproj）。
///
/// 实现放在适配器层（`sdw-adapters::adobe`），应用层只依赖这个端口。
pub trait AdobeCodec: Send + Sync {
    fn read_psd(&self, bytes: &[u8]) -> Result<crate::adobe::PsdDocument, String>;
    fn write_psd(&self, doc: &crate::adobe::PsdDocument) -> Result<Vec<u8>, String>;
    fn read_xfl(&self, bytes: &[u8]) -> Result<crate::adobe::XflDocument, String>;
    fn write_xfl(&self, doc: &crate::adobe::XflDocument) -> Result<Vec<u8>, String>;
    fn read_prproj(&self, bytes: &[u8]) -> Result<crate::adobe::PrProject, String>;
}
