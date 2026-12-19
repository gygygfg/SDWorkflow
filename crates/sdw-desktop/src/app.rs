//! 原生 Rune 桌面应用状态与数据流。

use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rune::{AppSpec, CloseResponse, Key, KeyEvent, Latest, TextEdit, Tx, Waker};
use serde_json::{Value, json};

use crate::api::{Action, ActionResult, Client, FetchRequest, Snapshot};
use crate::model::*;
use crate::photo::{Adjust, PhotoDoc};
use crate::timeline;
use crate::ui::view;
use crate::workflow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Files,
    Editor,
    Review,
    Jobs,
    Blockout,
    Sources,
    Platforms,
    Exports,
    Config,
}

impl Tab {
    pub const ALL: [Tab; 9] = [
        Tab::Files,
        Tab::Editor,
        Tab::Review,
        Tab::Jobs,
        Tab::Blockout,
        Tab::Sources,
        Tab::Platforms,
        Tab::Exports,
        Tab::Config,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Tab::Files => "files",
            Tab::Editor => "editor",
            Tab::Review => "review",
            Tab::Jobs => "jobs",
            Tab::Blockout => "blockout",
            Tab::Sources => "sources",
            Tab::Platforms => "platforms",
            Tab::Exports => "exports",
            Tab::Config => "config",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tab::Files => "文件",
            Tab::Editor => "剪辑",
            Tab::Review => "审阅",
            Tab::Jobs => "任务",
            Tab::Blockout => "3D",
            Tab::Sources => "素材源",
            Tab::Platforms => "平台",
            Tab::Exports => "导出",
            Tab::Config => "配置",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Tab::Files => "文件：工程、工程包与导出记录（Alt+1）",
            Tab::Editor => "剪辑：素材、预览与时间轴（Alt+2）",
            Tab::Review => "审阅：待审、返工与批量处理（Alt+3）",
            Tab::Jobs => "任务：作业队列与运行记录（Alt+4）",
            Tab::Blockout => "3D 白模（Alt+5）",
            Tab::Sources => "素材源与评测（Alt+6）",
            Tab::Platforms => "平台登录与发布（Alt+7）",
            Tab::Exports => "批次导出（Alt+8）",
            Tab::Config => "配置：提示词、工作流、模型与系统（Alt+9）",
        }
    }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigCat {
    Prompts,
    Workflows,
    Characters,
    Models,
    Cost,
    Devices,
    Desktop,
    Agent,
    Update,
    Diagnostics,
}

impl ConfigCat {
    pub const ALL: [ConfigCat; 10] = [
        ConfigCat::Prompts,
        ConfigCat::Workflows,
        ConfigCat::Characters,
        ConfigCat::Models,
        ConfigCat::Cost,
        ConfigCat::Devices,
        ConfigCat::Desktop,
        ConfigCat::Agent,
        ConfigCat::Update,
        ConfigCat::Diagnostics,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ConfigCat::Prompts => "prompts",
            ConfigCat::Workflows => "workflows",
            ConfigCat::Characters => "characters",
            ConfigCat::Models => "models",
            ConfigCat::Cost => "cost",
            ConfigCat::Devices => "devices",
            ConfigCat::Desktop => "desktop",
            ConfigCat::Agent => "agent",
            ConfigCat::Update => "update",
            ConfigCat::Diagnostics => "diagnostics",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ConfigCat::Prompts => "提示词",
            ConfigCat::Workflows => "工作流",
            ConfigCat::Characters => "角色卡",
            ConfigCat::Models => "模型与供应商",
            ConfigCat::Cost => "用量与账单",
            ConfigCat::Devices => "设备配对",
            ConfigCat::Desktop => "桌面",
            ConfigCat::Agent => "Agent 审批",
            ConfigCat::Update => "更新",
            ConfigCat::Diagnostics => "诊断",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            ConfigCat::Prompts => "编译 / 风格 / 角色",
            ConfigCat::Workflows => "DAG、运行记录",
            ConfigCat::Characters => "人物一致性",
            ConfigCat::Models => "厂商 / 模型列表",
            ConfigCat::Cost => "花费 / 对账",
            ConfigCat::Devices => "手机 / 公网",
            ConfigCat::Desktop => "关窗行为 / 后台服务",
            ConfigCat::Agent => "工具确认",
            ConfigCat::Update => "检查 / 安装",
            ConfigCat::Diagnostics => "计数 / 健康检查",
        }
    }

    pub fn group(self) -> &'static str {
        match self {
            ConfigCat::Prompts | ConfigCat::Workflows | ConfigCat::Characters => "制作",
            ConfigCat::Models => "模型",
            _ => "系统",
        }
    }

    pub fn needs_project(self) -> bool {
        matches!(
            self,
            ConfigCat::Prompts | ConfigCat::Workflows | ConfigCat::Characters
        )
    }
}

pub const ASSET_KINDS: [(&str, &str); 6] = [
    ("all", "全部类型"),
    ("image", "图片"),
    ("video", "视频"),
    ("audio", "音频"),
    ("text", "文本"),
    ("other", "其它"),
];

pub const REVIEW_FILTERS: [(&str, &str); 5] = [
    ("all", "全部"),
    ("pending", "待审"),
    ("rework", "返工"),
    ("rejected", "打回"),
    ("approved", "通过"),
];

pub const QUALITY_FILTERS: [(&str, &str); 5] = [
    ("all", "全部体检"),
    ("pass", "pass"),
    ("warn", "warn"),
    ("fail", "fail"),
    ("unchecked", "未检"),
];

pub const JOB_FILTERS: [(&str, &str); 6] = [
    ("all", "全部状态"),
    ("queued", "排队中"),
    ("running", "运行中"),
    ("succeeded", "成功"),
    ("failed", "失败"),
    ("cancelled", "已取消"),
];

pub const SOURCE_KINDS: [(&str, &str); 4] = [
    ("", "全部类型"),
    ("image", "图片"),
    ("video", "视频"),
    ("audio", "音频"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorView {
    Timeline,
    Photo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhotoTool {
    Brush,
    Eraser,
    Line,
    Rect,
    Ellipse,
    Blur,
    Fill,
    Eyedropper,
    Text,
    Crop,
}

pub const PHOTO_TOOLS: [(PhotoTool, &str, &str); 10] = [
    (PhotoTool::Brush, "画笔", "B"),
    (PhotoTool::Eraser, "橡皮", "E"),
    (PhotoTool::Line, "直线", "L"),
    (PhotoTool::Rect, "矩形", "R"),
    (PhotoTool::Ellipse, "椭圆", "O"),
    (PhotoTool::Blur, "模糊", "U"),
    (PhotoTool::Fill, "填充", "G"),
    (PhotoTool::Eyedropper, "吸管", "I"),
    (PhotoTool::Text, "文字", "T"),
    (PhotoTool::Crop, "裁剪", "C"),
];

pub const PHOTO_COLORS: [&str; 7] = [
    "#7aa2f7", "#bb9af7", "#f7768e", "#e0af68", "#7bd88f", "#ffffff", "#12141a",
];

pub const PHOTO_BRUSHES: [f32; 5] = [3.0, 7.0, 14.0, 26.0, 44.0];
pub const PHOTO_TEXT_SIZES: [f32; 4] = [20.0, 32.0, 48.0, 72.0];

pub const PROMPT_PROVIDERS: [(&str, &str); 4] = [
    ("generic", "generic"),
    ("h3_local", "h3_local"),
    ("comfy", "comfy"),
    ("seedance", "seedance"),
];
pub const PROMPT_LANGUAGES: [(&str, &str); 2] = [("zh", "中文"), ("en", "English")];

#[derive(Clone, Debug, Default)]
pub struct PhotoFetch {
    pub asset_id: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineDragMode {
    Move,
    TrimLeft,
    TrimRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimelineTool {
    Select,
    Razor,
}

#[derive(Clone, Debug)]
pub struct TimelineDrag {
    pub mode: TimelineDragMode,
    pub clip_id: String,
    pub track: usize,
    pub start_ms: i64,
    pub duration_ms: i64,
    pub recorded: bool,
}

pub struct State {
    pub client: Client,
    pub live: bool,
    pub tab: Tab,
    pub project_id: Option<String>,
    pub health: Option<Health>,
    pub projects: Vec<Project>,
    pub assets: Vec<Asset>,
    pub review_summary: ReviewSummary,
    pub branches: Vec<Branch>,
    pub timeline: Option<TimelineResponse>,
    pub jobs: Vec<Job>,
    pub blockout: Option<BlockoutResponse>,
    pub packs: Vec<Pack>,
    pub exports: Vec<Export>,
    pub export_check: Option<ExportCheck>,
    pub sources: Option<SourcesResponse>,
    pub platforms: Vec<Platform>,
    pub platform_verified: bool,
    pub platform_config_source: String,
    pub platform_id: Option<String>,
    pub platform_works: Option<PlatformWorks>,
    pub platform_publishes: Vec<PublishRecord>,
    pub providers: Option<ProviderStatusResponse>,
    pub provider_catalog: Option<ProviderCatalogResponse>,
    pub provider_models_open: HashSet<String>,
    pub models: Option<ModelsResponse>,
    pub diagnostics: Option<Diagnostics>,
    pub agent_tools: Vec<AgentTool>,
    pub agent_approval: Option<serde_json::Value>,
    pub desktop_config: Option<serde_json::Value>,
    pub usage: Option<UsageSummary>,
    pub budget: Option<serde_json::Value>,
    pub devices: Vec<serde_json::Value>,
    pub p2p: Option<serde_json::Value>,
    pub update: Option<serde_json::Value>,
    pub styles: Vec<serde_json::Value>,
    pub workflows: Vec<Workflow>,
    pub workflow_runs: Vec<WorkflowRun>,
    pub characters: Vec<CharacterCard>,
    pub agent_identities: Vec<AgentIdentity>,
    pub agent_sessions: Vec<AgentSession>,
    pub agent_session_id: Option<String>,
    pub agent_detail: Option<AgentSessionDetail>,
    pub errors: Vec<String>,

    // UI 状态
    pub create_name: TextEdit,
    pub create_root: TextEdit,
    pub asset_query: TextEdit,
    pub asset_kind: usize,
    pub asset_review: usize,
    pub asset_quality: usize,
    pub selected_asset_id: Option<String>,
    pub review_filter: usize,
    pub review_query: TextEdit,
    pub review_note: TextEdit,
    pub review_picked: Vec<String>,
    pub review_detail_id: Option<String>,
    pub job_filter: usize,
    pub job_selected: Option<String>,
    pub job_kind: usize,
    pub job_prompt: TextEdit,
    pub sources_query: TextEdit,
    pub source_verified_only: bool,
    pub source_site: Option<String>,
    pub source_search_query: TextEdit,
    pub source_search_kind: usize,
    pub source_search: Option<SourceSearchResponse>,
    pub source_message: Option<String>,
    pub platforms_query: TextEdit,
    pub platforms_connected_only: bool,
    pub exports_query: TextEdit,
    pub export_picked: Vec<String>,
    pub export_picked_init: bool,
    pub config_cat: ConfigCat,
    pub agent_approval_mode: String,
    pub agent_approval_picked: Vec<String>,
    pub agent_approval_filter: TextEdit,
    pub agent_approval_dirty: bool,
    pub agent_identity: String,
    pub agent_input: TextEdit,
    pub agent_collapsed: bool,
    pub project_menu_open: bool,
    pub delete_confirm: Option<String>,
    pub loading: bool,
    pub action_pending: bool,
    pub toast: Option<String>,
    pub action_error: Option<String>,
    pub refresh: Latest<Result<Snapshot, String>>,
    pub action_loader: Latest<Result<ActionResult, String>>,
    pub photo_loader: Latest<Result<PhotoFetch, String>>,
    next_refresh_at: f64,

    // 原生编辑器：P 图
    pub editor_view: EditorView,
    pub photo_tool: PhotoTool,
    pub photo_color: usize,
    pub photo_picked_color: Option<[u8; 4]>,
    pub photo_brush: usize,
    pub photo_text: TextEdit,
    pub photo_text_size: usize,
    pub photo_anchor: [f32; 2],
    pub photo_doc: Option<PhotoDoc>,
    pub photo_requested: Option<String>,
    pub photo_loading: bool,
    pub photo_error: Option<String>,
    pub photo_message: Option<String>,

    // 原生编辑器：时间轴
    pub timeline_doc: Option<Value>,
    pub timeline_dirty: bool,
    pub timeline_undo: Vec<Value>,
    pub timeline_redo: Vec<Value>,
    pub timeline_context: Option<(String, String)>,
    pub timeline_tool: TimelineTool,
    pub timeline_clipboard: Option<(String, Value)>,
    pub selected_clip_id: Option<String>,
    pub playhead_ms: i64,
    pub timeline_zoom: f32,
    pub subtitle_input: TextEdit,
    pub timeline_message: Option<String>,
    pub timeline_drag: Option<TimelineDrag>,
    pub clip_text_edit: TextEdit,
    pub photo_last_point: Option<[f32; 2]>,
    pub photo_shape_start: Option<[f32; 2]>,

    // 原生编辑器：3D 白模
    pub blockout_scene: Option<Value>,
    pub blockout_dirty: bool,
    pub blockout_selected: Option<String>,
    pub blockout_message: Option<String>,

    // 原生编辑器：工作流 DAG
    pub workflow_id: Option<String>,
    pub workflow_loaded_id: Option<String>,
    pub workflow_name: TextEdit,
    pub workflow_doc: Option<Value>,
    pub workflow_dirty: bool,
    pub workflow_selected_node: Option<String>,
    pub workflow_node_prompt: TextEdit,
    pub workflow_input: TextEdit,
    pub workflow_message: Option<String>,
    pub workflow_layout: HashMap<String, (f32, f32)>,
    pub workflow_layout_workflow: Option<String>,
    pub workflow_drag: Option<(String, (f32, f32))>,

    // 原生编辑器：提示词编译
    pub prompt_provider: usize,
    pub prompt_language: usize,
    pub prompt_subject: TextEdit,
    pub prompt_action: TextEdit,
    pub prompt_camera: TextEdit,
    pub prompt_lighting: TextEdit,
    pub prompt_style: TextEdit,
    pub prompt_negative: TextEdit,
    pub prompt_aspect: TextEdit,
    pub prompt_style_id: Option<String>,
    pub prompt_character_ids: Vec<String>,
    pub prompt_plan: Option<PromptPlan>,
    pub prompt_message: Option<String>,

    // 原生编辑器：平台发布表单
    pub publish_asset_id: Option<String>,
    pub publish_cover_id: Option<String>,
    pub publish_title: TextEdit,
    pub publish_desc: TextEdit,
    pub publish_tags: TextEdit,
    pub publish_message: Option<String>,

    // 原生编辑器：Adobe 导入/导出对话框
    pub adobe_dialog_open: bool,
    pub adobe_path: TextEdit,
    pub adobe_filename: String,
    pub adobe_document: Option<AdobeDocument>,
    pub adobe_error: Option<String>,
    pub adobe_sequence: usize,
    pub adobe_branch_name: TextEdit,
    pub adobe_import_result: Option<AdobeImportResult>,
}

impl State {
    pub fn new() -> Self {
        Self {
            client: Client::from_env(),
            live: true,
            tab: Tab::Editor,
            project_id: None,
            health: None,
            projects: Vec::new(),
            assets: Vec::new(),
            review_summary: ReviewSummary::default(),
            branches: Vec::new(),
            timeline: None,
            jobs: Vec::new(),
            blockout: None,
            packs: Vec::new(),
            exports: Vec::new(),
            export_check: None,
            sources: None,
            platforms: Vec::new(),
            platform_verified: false,
            platform_config_source: String::new(),
            platform_id: None,
            platform_works: None,
            platform_publishes: Vec::new(),
            providers: None,
            provider_catalog: None,
            provider_models_open: HashSet::new(),
            models: None,
            diagnostics: None,
            agent_tools: Vec::new(),
            agent_approval: None,
            desktop_config: None,
            usage: None,
            budget: None,
            devices: Vec::new(),
            p2p: None,
            update: None,
            styles: Vec::new(),
            workflows: Vec::new(),
            workflow_runs: Vec::new(),
            characters: Vec::new(),
            agent_identities: Vec::new(),
            agent_sessions: Vec::new(),
            agent_session_id: None,
            agent_detail: None,
            errors: Vec::new(),
            create_name: TextEdit::default(),
            create_root: TextEdit::new("/tmp/sdw-projects"),
            asset_query: TextEdit::default(),
            asset_kind: 0,
            asset_review: 0,
            asset_quality: 0,
            selected_asset_id: None,
            review_filter: 1,
            review_query: TextEdit::default(),
            review_note: TextEdit::default(),
            review_picked: Vec::new(),
            review_detail_id: None,
            job_filter: 0,
            job_selected: None,
            job_kind: 0,
            job_prompt: TextEdit::default(),
            sources_query: TextEdit::default(),
            source_verified_only: false,
            source_site: None,
            source_search_query: TextEdit::default(),
            source_search_kind: 0,
            source_search: None,
            source_message: None,
            platforms_query: TextEdit::default(),
            platforms_connected_only: false,
            exports_query: TextEdit::default(),
            export_picked: Vec::new(),
            export_picked_init: false,
            config_cat: ConfigCat::Models,
            agent_approval_mode: "none".into(),
            agent_approval_picked: Vec::new(),
            agent_approval_filter: TextEdit::default(),
            agent_approval_dirty: false,
            agent_identity: "assistant".into(),
            agent_input: TextEdit::default(),
            agent_collapsed: false,
            project_menu_open: false,
            delete_confirm: None,
            loading: false,
            action_pending: false,
            toast: None,
            action_error: None,
            refresh: Latest::default(),
            action_loader: Latest::default(),
            photo_loader: Latest::default(),
            next_refresh_at: f64::INFINITY,
            editor_view: EditorView::Timeline,
            photo_tool: PhotoTool::Brush,
            photo_color: 0,
            photo_picked_color: None,
            photo_brush: 2,
            photo_text: TextEdit::default(),
            photo_text_size: 2,
            photo_anchor: [0.08, 0.82],
            photo_doc: None,
            photo_requested: None,
            photo_loading: false,
            photo_error: None,
            photo_message: None,
            timeline_doc: None,
            timeline_dirty: false,
            timeline_undo: Vec::new(),
            timeline_redo: Vec::new(),
            timeline_context: None,
            timeline_tool: TimelineTool::Select,
            timeline_clipboard: None,
            selected_clip_id: None,
            playhead_ms: 0,
            timeline_zoom: 1.0,
            subtitle_input: TextEdit::default(),
            timeline_message: None,
            timeline_drag: None,
            clip_text_edit: TextEdit::default(),
            photo_last_point: None,
            photo_shape_start: None,
            blockout_scene: None,
            blockout_dirty: false,
            blockout_selected: None,
            blockout_message: None,
            workflow_id: None,
            workflow_loaded_id: None,
            workflow_name: TextEdit::default(),
            workflow_doc: None,
            workflow_dirty: false,
            workflow_selected_node: None,
            workflow_node_prompt: TextEdit::default(),
            workflow_input: TextEdit::new("{}"),
            workflow_message: None,
            workflow_layout: HashMap::new(),
            workflow_layout_workflow: None,
            workflow_drag: None,
            prompt_provider: 0,
            prompt_language: 0,
            prompt_subject: TextEdit::default(),
            prompt_action: TextEdit::default(),
            prompt_camera: TextEdit::default(),
            prompt_lighting: TextEdit::default(),
            prompt_style: TextEdit::default(),
            prompt_negative: TextEdit::default(),
            prompt_aspect: TextEdit::new("16:9"),
            prompt_style_id: None,
            prompt_character_ids: Vec::new(),
            prompt_plan: None,
            prompt_message: None,
            publish_asset_id: None,
            publish_cover_id: None,
            publish_title: TextEdit::default(),
            publish_desc: TextEdit::default(),
            publish_tags: TextEdit::default(),
            publish_message: None,
            adobe_dialog_open: false,
            adobe_path: TextEdit::default(),
            adobe_filename: String::new(),
            adobe_document: None,
            adobe_error: None,
            adobe_sequence: 0,
            adobe_branch_name: TextEdit::default(),
            adobe_import_result: None,
        }
    }

    pub fn project(&self) -> Option<&Project> {
        self.project_id
            .as_ref()
            .and_then(|id| self.projects.iter().find(|p| &p.id == id))
            .or_else(|| self.projects.first())
    }

    pub fn current_branch(&self) -> Option<&Branch> {
        self.branches
            .iter()
            .find(|b| b.is_current)
            .or_else(|| self.branches.first())
    }

    pub fn selected_asset(&self) -> Option<&Asset> {
        self.selected_asset_id
            .as_ref()
            .and_then(|id| self.assets.iter().find(|a| &a.id == id))
    }

    pub fn health_ok(&self) -> bool {
        self.health
            .as_ref()
            .is_some_and(|h| h.status == "ok")
    }

    pub fn queued_jobs(&self) -> usize {
        self.jobs.iter().filter(|j| j.state == "queued").count()
    }

    pub fn running_jobs(&self) -> usize {
        self.jobs.iter().filter(|j| j.state == "running").count()
    }

    pub fn filtered_assets(&self) -> Vec<&Asset> {
        let needle = self.asset_query.text.trim().to_lowercase();
        let kind = ASSET_KINDS[self.asset_kind.min(ASSET_KINDS.len() - 1)].0;
        let review = REVIEW_FILTERS[self.asset_review.min(REVIEW_FILTERS.len() - 1)].0;
        let quality = QUALITY_FILTERS[self.asset_quality.min(QUALITY_FILTERS.len() - 1)].0;
        self.assets
            .iter()
            .filter(|a| {
                (kind == "all" || a.kind == kind)
                    && (review == "all" || a.review_state == review)
                    && (quality == "all" || a.quality == quality)
                    && (needle.is_empty()
                        || a.rel_path.to_lowercase().contains(&needle)
                        || a.kind.to_lowercase().contains(&needle))
            })
            .collect()
    }

    pub fn review_assets(&self) -> Vec<&Asset> {
        let needle = self.review_query.text.trim().to_lowercase();
        let filter = REVIEW_FILTERS[self.review_filter.min(REVIEW_FILTERS.len() - 1)].0;
        self.assets
            .iter()
            .filter(|a| {
                (filter == "all" || a.review_state == filter)
                    && (needle.is_empty() || a.rel_path.to_lowercase().contains(&needle))
            })
            .collect()
    }

    pub fn review_detail(&self) -> Option<&Asset> {
        self.review_detail_id
            .as_ref()
            .and_then(|id| self.assets.iter().find(|a| &a.id == id))
    }

    pub fn filtered_jobs(&self) -> Vec<&Job> {
        let filter = JOB_FILTERS[self.job_filter.min(JOB_FILTERS.len() - 1)].0;
        self.jobs
            .iter()
            .filter(|j| filter == "all" || j.state == filter)
            .collect()
    }

    pub fn filtered_sources(&self) -> Vec<&SourceSite> {
        let Some(data) = &self.sources else {
            return Vec::new();
        };
        let needle = self.sources_query.text.trim().to_lowercase();
        data.sites
            .iter()
            .filter(|site| {
                (!self.source_verified_only || !site.unverified)
                    && (needle.is_empty()
                        || site.name.to_lowercase().contains(&needle)
                        || site.notes.to_lowercase().contains(&needle)
                        || site.kinds.iter().any(|k| k.to_lowercase().contains(&needle)))
            })
            .collect()
    }

    pub fn filtered_platforms(&self) -> Vec<&Platform> {
        let needle = self.platforms_query.text.trim().to_lowercase();
        self.platforms
            .iter()
            .filter(|p| {
                (!self.platforms_connected_only || p.connected)
                    && (needle.is_empty()
                        || p.label.to_lowercase().contains(&needle)
                        || p.account
                            .as_ref()
                            .is_some_and(|a| a.display_name.to_lowercase().contains(&needle)))
            })
            .collect()
    }

    pub fn filtered_export_projects(&self) -> Vec<&Project> {
        let needle = self.exports_query.text.trim().to_lowercase();
        self.projects
            .iter()
            .filter(|p| needle.is_empty() || p.name.to_lowercase().contains(&needle))
            .collect()
    }

    pub fn set_tab(&mut self, tab: Tab) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        self.action_error = None;
        self.toast = None;
        self.export_picked_init = false;
        self.start_refresh();
    }

    pub fn select_project(&mut self, id: String) {
        if self.project_id.as_deref() == Some(id.as_str()) {
            return;
        }
        self.project_id = Some(id);
        self.selected_asset_id = None;
        self.review_detail_id = None;
        self.review_picked.clear();
        self.export_picked.clear();
        self.export_picked_init = false;
        self.reset_project_editors();
        self.start_refresh();
    }

    fn reset_project_editors(&mut self) {
        self.timeline_doc = None;
        self.timeline_dirty = false;
        self.timeline_undo.clear();
        self.timeline_redo.clear();
        self.timeline_context = None;
        self.timeline_tool = TimelineTool::Select;
        self.timeline_clipboard = None;
        self.selected_clip_id = None;
        self.playhead_ms = 0;
        self.timeline_message = None;
        self.timeline_drag = None;
        self.clip_text_edit = TextEdit::default();
        self.photo_last_point = None;
        self.photo_shape_start = None;
        self.workflow_drag = None;
        self.blockout_scene = None;
        self.blockout_dirty = false;
        self.blockout_selected = None;
        self.blockout_message = None;
        self.workflow_id = None;
        self.workflow_loaded_id = None;
        self.workflow_doc = None;
        self.workflow_dirty = false;
        self.workflow_selected_node = None;
        self.workflow_node_prompt = TextEdit::default();
        self.workflow_message = None;
        self.workflow_layout.clear();
        self.workflow_layout_workflow = None;
        self.photo_doc = None;
        self.photo_requested = None;
        self.photo_loading = false;
        self.photo_error = None;
        self.photo_message = None;
        self.photo_picked_color = None;
        self.publish_asset_id = None;
        self.publish_cover_id = None;
        self.publish_title = TextEdit::default();
        self.publish_desc = TextEdit::default();
        self.publish_tags = TextEdit::default();
        self.publish_message = None;
        self.prompt_plan = None;
        self.prompt_message = None;
        self.prompt_character_ids.clear();
        self.prompt_style_id = None;
        self.adobe_dialog_open = false;
        self.adobe_document = None;
        self.adobe_error = None;
        self.adobe_import_result = None;
    }

    pub fn current_workflow(&self) -> Option<&Workflow> {
        self.workflow_id
            .as_ref()
            .and_then(|id| self.workflows.iter().find(|w| &w.id == id))
    }

    // ---------------------------------------------------------------- 原生编辑器辅助

    pub fn start_photo_load(&mut self, asset_id: String, title: String, psd_preview: bool) {
        if self.photo_requested.as_deref() == Some(asset_id.as_str())
            && (self.photo_loading
                || self
                    .photo_doc
                    .as_ref()
                    .is_some_and(|d| d.asset_id == asset_id))
        {
            return;
        }
        self.photo_requested = Some(asset_id.clone());
        self.photo_loading = true;
        self.photo_error = None;
        self.photo_message = None;
        self.photo_doc = None;
        let client = self.client.clone();
        let requested = asset_id.clone();
        self.photo_loader.request(asset_id, move |id| {
            let bytes = client.fetch_image_bytes(&id, psd_preview)?;
            let (width, height, rgba) =
                crate::photo::decode_rgba(&bytes, crate::photo::PHOTO_MAX_SIDE)?;
            Ok(PhotoFetch {
                asset_id: requested,
                title,
                width,
                height,
                rgba,
            })
        });
    }

    pub fn reload_photo(&mut self) {
        self.photo_requested = None;
        self.photo_loading = false;
        self.photo_doc = None;
        if let Some(asset) = self.selected_asset().cloned() {
            let psd = asset.rel_path.to_lowercase().ends_with(".psd");
            self.start_photo_load(asset.id.clone(), asset.file_name().to_string(), psd);
        }
    }

    pub fn open_photo_asset(&mut self, asset_id: String, title: String, psd: bool) {
        self.selected_asset_id = Some(asset_id.clone());
        self.start_photo_load(asset_id, title, psd);
    }

    pub fn choose_photo_tool(&mut self, tool: PhotoTool) {
        self.photo_tool = tool;
        self.photo_error = None;
    }

    pub fn photo_current_color(&self) -> [u8; 4] {
        if let Some(color) = self.photo_picked_color {
            return color;
        }
        crate::photo::parse_hex(PHOTO_COLORS[self.photo_color % PHOTO_COLORS.len()])
            .unwrap_or([122, 162, 247, 255])
    }

    pub fn photo_flip_horizontal(&mut self) {
        if let Some(doc) = &mut self.photo_doc {
            doc.flip_horizontal();
            self.photo_message = Some("已水平翻转".into());
        }
    }

    pub fn photo_flip_vertical(&mut self) {
        if let Some(doc) = &mut self.photo_doc {
            doc.flip_vertical();
            self.photo_message = Some("已垂直翻转".into());
        }
    }

    pub fn photo_rotate_cw(&mut self) {
        if let Some(doc) = &mut self.photo_doc {
            doc.rotate_cw();
            self.photo_message = Some("已顺时针旋转 90°".into());
        }
    }

    pub fn photo_apply_adjust(&mut self, adjust: Adjust) {
        if let Some(doc) = &mut self.photo_doc {
            doc.adjust(adjust);
            self.photo_message = Some("已应用调整".into());
        }
    }

    pub fn photo_undo(&mut self) {
        if let Some(doc) = &mut self.photo_doc {
            if doc.undo() {
                self.photo_message = Some("已撤销".into());
            }
        }
    }

    pub fn photo_redo(&mut self) {
        if let Some(doc) = &mut self.photo_doc {
            if doc.redo() {
                self.photo_message = Some("已重做".into());
            }
        }
    }

    pub fn photo_reset(&mut self) {
        if let Some(doc) = &mut self.photo_doc {
            doc.reset();
            self.photo_message = Some("已恢复初始状态".into());
        }
    }

    pub fn photo_add_text(&mut self) {
        let Some(doc) = &mut self.photo_doc else {
            return;
        };
        let text = self.photo_text.text.trim().to_owned();
        if text.is_empty() {
            self.photo_error = Some("先输入文字".into());
            return;
        }
        let size = PHOTO_TEXT_SIZES[self.photo_text_size.min(PHOTO_TEXT_SIZES.len() - 1)];
        let color = crate::photo::parse_hex(PHOTO_COLORS[self.photo_color % PHOTO_COLORS.len()])
            .unwrap_or([255, 255, 255, 255]);
        let x = (self.photo_anchor[0] * doc.width as f32).round() as i32;
        let y = (self.photo_anchor[1] * doc.height as f32).round() as i32;
        match doc.draw_text(&text, x, y, size, color) {
            Ok(()) => {
                self.photo_error = None;
                self.photo_message = Some("已添加文字图层".into());
            }
            Err(err) => self.photo_error = Some(err),
        }
    }

    pub fn photo_export_png(&mut self) {
        let Some(doc) = &self.photo_doc else {
            return;
        };
        let Some(project_id) = self.project_id.clone() else {
            return;
        };
        match doc.to_png() {
            Ok(png) => {
                let stamp = now_stamp();
                self.photo_error = None;
                self.photo_message = Some("正在导出 PNG…".into());
                self.request_action(Action::SavePhotoAsset {
                    project_id,
                    filename: format!("P图作品-{stamp}.png"),
                    png,
                });
            }
            Err(err) => self.photo_error = Some(err),
        }
    }

    pub fn photo_save_psd(&mut self) {
        let Some(doc) = &self.photo_doc else {
            return;
        };
        let Some(project_id) = self.project_id.clone() else {
            return;
        };
        match doc.layer_pngs() {
            Ok(layers) => {
                use base64::Engine;
                let mut out = Vec::new();
                for (name, png) in layers {
                    out.push(json!({
                        "name": name,
                        "visible": true,
                        "opacity": 255,
                        "blend": "norm",
                        "left": 0,
                        "top": 0,
                        "width": doc.width,
                        "height": doc.height,
                        "png_base64": base64::engine::general_purpose::STANDARD.encode(png),
                    }));
                }
                let stamp = now_stamp();
                self.photo_error = None;
                self.photo_message = Some("正在保存分层 PSD…".into());
                self.request_action(Action::SavePhotoPsd {
                    project_id,
                    filename: format!("P图作品-{stamp}.psd"),
                    width: doc.width,
                    height: doc.height,
                    layers: out,
                });
            }
            Err(err) => self.photo_error = Some(err),
        }
    }

    pub fn push_timeline_undo(&mut self) {
        if let Some(doc) = self.timeline_doc.clone() {
            self.timeline_undo.push(doc);
            if self.timeline_undo.len() > 30 {
                self.timeline_undo.remove(0);
            }
            self.timeline_redo.clear();
        }
    }

    pub fn undo_timeline(&mut self) {
        if let Some(prev) = self.timeline_undo.pop() {
            if let Some(cur) = self.timeline_doc.replace(prev) {
                self.timeline_redo.push(cur);
            }
            self.timeline_dirty = true;
            self.timeline_message = Some("未保存".into());
        }
    }

    pub fn redo_timeline(&mut self) {
        if let Some(next) = self.timeline_redo.pop() {
            if let Some(cur) = self.timeline_doc.replace(next) {
                self.timeline_undo.push(cur);
            }
            self.timeline_dirty = true;
            self.timeline_message = Some("未保存".into());
        }
    }

    pub fn save_timeline(&mut self) {
        let Some(doc) = self.timeline_doc.clone() else {
            return;
        };
        let Some(project_id) = self.project_id.clone() else {
            return;
        };
        let expected_revision = self.timeline.as_ref().map(|t| t.revision).unwrap_or(0);
        let branch_id = self.timeline.as_ref().map(|t| t.branch_id.clone());
        self.request_action(Action::SaveTimeline {
            project_id,
            branch_id,
            doc,
            expected_revision,
        });
    }

    pub fn select_clip(&mut self, id: Option<String>) {
        self.clip_text_edit = id
            .as_ref()
            .and_then(|cid| {
                self.timeline_doc
                    .as_ref()
                    .and_then(|doc| timeline::clip_value(doc, cid))
            })
            .map(|clip| {
                let text = clip.get("text").and_then(Value::as_str).unwrap_or("");
                let label = clip.get("label").and_then(Value::as_str).unwrap_or("");
                TextEdit::new(if !text.is_empty() { text } else { label })
            })
            .unwrap_or_default();
        self.selected_clip_id = id;
    }

    pub fn apply_clip_text(&mut self) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        let value = self.clip_text_edit.text.trim().to_owned();
        self.push_timeline_undo();
        let ok = self
            .timeline_doc
            .as_mut()
            .is_some_and(|doc| timeline::set_text(doc, &id, &value));
        if ok {
            self.timeline_dirty = true;
            self.timeline_message = Some("字幕已更新（未保存）".into());
        } else {
            self.timeline_undo.pop();
            self.timeline_message = Some("字幕更新失败".into());
        }
    }

    pub fn timeline_add_track(&mut self, kind: &str) {
        self.push_timeline_undo();
        if let Some(doc) = &mut self.timeline_doc {
            timeline::add_track(doc, kind);
            self.timeline_dirty = true;
            self.timeline_message = Some("未保存".into());
        }
    }

    pub fn add_subtitle(&mut self) {
        let text = self.subtitle_input.text.trim().to_owned();
        if text.is_empty() {
            self.timeline_message = Some("先输入字幕文本".into());
            return;
        }
        self.push_timeline_undo();
        let at = self.playhead_ms;
        let result = self
            .timeline_doc
            .as_mut()
            .map(|doc| timeline::add_text_clip(doc, &text, at));
        match result {
            Some(Ok(id)) => {
                self.subtitle_input.replace_text("");
                self.timeline_dirty = true;
                self.timeline_message = Some("未保存".into());
                self.select_clip(Some(id));
            }
            Some(Err(err)) => {
                self.timeline_undo.pop();
                self.timeline_message = Some(err);
            }
            None => {
                self.timeline_undo.pop();
            }
        }
    }

    pub fn add_selected_asset_to_timeline(&mut self) {
        let Some(asset) = self.selected_asset().cloned() else {
            return;
        };
        if !matches!(asset.kind.as_str(), "image" | "video" | "audio") {
            self.timeline_message = Some("只有图片/视频/音频素材可以加入时间轴".into());
            return;
        }
        self.push_timeline_undo();
        let at = self.playhead_ms;
        let result = self.timeline_doc.as_mut().map(|doc| {
            timeline::add_asset_clip(doc, &asset.id, &asset.kind, asset.file_name(), at)
        });
        match result {
            Some(Ok(id)) => {
                self.timeline_dirty = true;
                self.timeline_message = Some("已加入时间轴（未保存）".into());
                self.select_clip(Some(id));
            }
            Some(Err(err)) => {
                self.timeline_undo.pop();
                self.timeline_message = Some(err);
            }
            None => {
                self.timeline_undo.pop();
            }
        }
    }

    pub fn timeline_split_selected(&mut self) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        let at = self.playhead_ms;
        self.push_timeline_undo();
        let new_id = self
            .timeline_doc
            .as_mut()
            .and_then(|doc| timeline::split_clip(doc, &id, at));
        match new_id {
            Some(right_id) => {
                self.timeline_dirty = true;
                self.timeline_message = Some("已在播放头分割（未保存）".into());
                self.select_clip(Some(right_id));
            }
            None => {
                self.timeline_undo.pop();
                self.timeline_message = Some("播放头需要落在片段内部（离两端至少 0.1s）".into());
            }
        }
    }

    pub fn timeline_delete_selected(&mut self) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        self.push_timeline_undo();
        let removed = self
            .timeline_doc
            .as_mut()
            .is_some_and(|doc| timeline::remove_clip(doc, &id));
        if removed {
            self.timeline_dirty = true;
            self.select_clip(None);
            self.timeline_message = Some("已删除片段（未保存）".into());
        } else {
            self.timeline_undo.pop();
        }
    }

    pub fn timeline_cycle_selected_transition(&mut self) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        self.push_timeline_undo();
        let next = self
            .timeline_doc
            .as_mut()
            .and_then(|doc| timeline::cycle_transition(doc, &id));
        match next {
            Some(kind) => {
                self.timeline_dirty = true;
                self.timeline_message = Some(format!("转场：{kind}（未保存）"));
            }
            None => {
                self.timeline_undo.pop();
            }
        }
    }

    pub fn timeline_nudge(&mut self, start_delta: i64, duration_delta: i64) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        self.push_timeline_undo();
        let mut changed = false;
        if let Some(doc) = &mut self.timeline_doc {
            if start_delta != 0 {
                if let Some(clip) = timeline::clip_value(doc, &id) {
                    let start = timeline::clip_start(&clip);
                    changed |= timeline::move_clip(doc, &id, start + start_delta);
                }
            }
            if duration_delta != 0 {
                if let Some(clip) = timeline::clip_value(doc, &id) {
                    let dur = timeline::clip_duration(&clip);
                    changed |= timeline::trim_right(doc, &id, dur + duration_delta);
                }
            }
            if changed {
                self.timeline_dirty = true;
                self.timeline_message = Some("未保存".into());
            } else {
                self.timeline_undo.pop();
            }
        }
    }

    pub fn timeline_toggle_tool(&mut self, tool: TimelineTool) {
        self.timeline_tool = tool;
        self.timeline_message = Some(match tool {
            TimelineTool::Select => "选择工具：拖动片段移动/修剪".into(),
            TimelineTool::Razor => "剃刀工具：点击片段在该位置切开".into(),
        });
    }

    pub fn timeline_split_all(&mut self) {
        let at = self.playhead_ms;
        self.push_timeline_undo();
        let count = self
            .timeline_doc
            .as_mut()
            .map(|doc| timeline::split_all(doc, at))
            .unwrap_or(0);
        if count > 0 {
            self.timeline_dirty = true;
            self.timeline_message = Some(format!("已在播放头分割 {count} 个片段（未保存）"));
        } else {
            self.timeline_undo.pop();
            self.timeline_message = Some("播放头处没有可分割的片段".into());
        }
    }

    pub fn timeline_copy_selected(&mut self) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        let Some((kind, clip)) = self
            .timeline_doc
            .as_ref()
            .and_then(|doc| timeline::copy_clip(doc, &id))
        else {
            return;
        };
        let label = timeline::clip_label(&clip);
        self.timeline_clipboard = Some((kind, clip));
        self.timeline_message = Some(format!("已复制片段「{label}」，Ctrl+V 粘贴"));
    }

    pub fn timeline_paste_clip(&mut self) {
        let Some((kind, clip)) = self.timeline_clipboard.clone() else {
            self.timeline_message = Some("剪贴板没有片段，先复制一个片段".into());
            return;
        };
        let at = self.playhead_ms;
        self.push_timeline_undo();
        let result = self
            .timeline_doc
            .as_mut()
            .map(|doc| timeline::paste_clip(doc, &kind, &clip, at, None));
        match result {
            Some(Ok(id)) => {
                self.timeline_dirty = true;
                self.select_clip(Some(id));
                self.timeline_message = Some("已粘贴片段（未保存）".into());
            }
            Some(Err(err)) => {
                self.timeline_undo.pop();
                self.timeline_message = Some(err);
            }
            None => {
                self.timeline_undo.pop();
            }
        }
    }

    pub fn timeline_duplicate_selected(&mut self) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        self.push_timeline_undo();
        let result = self
            .timeline_doc
            .as_mut()
            .map(|doc| timeline::duplicate_clip(doc, &id));
        match result {
            Some(Ok(new_id)) => {
                self.timeline_dirty = true;
                self.select_clip(Some(new_id));
                self.timeline_message = Some("已复制片段到后方（未保存）".into());
            }
            Some(Err(err)) => {
                self.timeline_undo.pop();
                self.timeline_message = Some(err);
            }
            None => {
                self.timeline_undo.pop();
            }
        }
    }

    pub fn timeline_ripple_delete_selected(&mut self) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        self.push_timeline_undo();
        let removed = self
            .timeline_doc
            .as_mut()
            .is_some_and(|doc| timeline::ripple_delete(doc, &id));
        if removed {
            self.timeline_dirty = true;
            self.select_clip(None);
            self.timeline_message = Some("已波纹删除并补齐空档（未保存）".into());
        } else {
            self.timeline_undo.pop();
            self.timeline_message = Some("轨道已锁定或片段不存在".into());
        }
    }

    pub fn timeline_toggle_track_flag(&mut self, track_id: &str, key: &str) {
        let current = self
            .timeline_doc
            .as_ref()
            .and_then(|doc| {
                timeline::tracks(doc)
                    .iter()
                    .find(|track| track.get("id").and_then(Value::as_str) == Some(track_id))
                    .map(|track| timeline::track_flag(track, key))
            })
            .unwrap_or(false);
        self.push_timeline_undo();
        let changed = self
            .timeline_doc
            .as_mut()
            .is_some_and(|doc| timeline::set_track_flag(doc, track_id, key, !current));
        if changed {
            self.timeline_dirty = true;
            let name = match key {
                "muted" => "静音",
                "locked" => "锁定",
                "hidden" => "隐藏",
                _ => "轨道",
            };
            self.timeline_message = Some(format!(
                "轨道 {track_id} {name}{}（未保存）",
                if current { "已关闭" } else { "已开启" }
            ));
        } else {
            self.timeline_undo.pop();
        }
    }

    fn timeline_apply_selected(&mut self, message: &str, f: impl FnOnce(&mut Value, &str) -> bool) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        self.push_timeline_undo();
        let changed = self
            .timeline_doc
            .as_mut()
            .is_some_and(|doc| f(doc, &id));
        if changed {
            self.timeline_dirty = true;
            self.timeline_message = Some(message.into());
        } else {
            self.timeline_undo.pop();
        }
    }

    pub fn timeline_adjust_speed(&mut self, delta: f64) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        let current = self
            .timeline_doc
            .as_ref()
            .and_then(|doc| timeline::clip_value(doc, &id))
            .map(|clip| timeline::clip_number(&clip, "speed", 1.0))
            .unwrap_or(1.0);
        let next = (current + delta).clamp(0.1, 8.0);
        self.timeline_apply_selected(&format!("速度 {next:.2}x（未保存）"), move |doc, id| {
            timeline::set_clip_speed(doc, id, next)
        });
    }

    pub fn timeline_adjust_volume(&mut self, delta: f64) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        let current = self
            .timeline_doc
            .as_ref()
            .and_then(|doc| timeline::clip_value(doc, &id))
            .map(|clip| timeline::clip_number(&clip, "volume", 1.0))
            .unwrap_or(1.0);
        let next = (current + delta).clamp(0.0, 2.0);
        self.timeline_apply_selected(&format!("音量 {next:.2}（未保存）"), move |doc, id| {
            timeline::set_clip_volume(doc, id, next)
        });
    }

    pub fn timeline_adjust_fade(&mut self, fade_in: bool, delta_ms: i64) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        let current = self
            .timeline_doc
            .as_ref()
            .and_then(|doc| timeline::clip_value(doc, &id))
            .map(|clip| {
                let key = if fade_in { "fade_in_ms" } else { "fade_out_ms" };
                clip.get(key).and_then(Value::as_i64).unwrap_or(0)
            })
            .unwrap_or(0);
        let next = (current + delta_ms).max(0);
        let label = if fade_in {
            format!("淡入 {:.1}s（未保存）", next as f64 / 1000.0)
        } else {
            format!("淡出 {:.1}s（未保存）", next as f64 / 1000.0)
        };
        self.timeline_apply_selected(&label, move |doc, id| {
            if fade_in {
                timeline::set_clip_fade_in(doc, id, next)
            } else {
                timeline::set_clip_fade_out(doc, id, next)
            }
        });
    }

    pub fn timeline_toggle_selected_enabled(&mut self) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        let current = self
            .timeline_doc
            .as_ref()
            .and_then(|doc| timeline::clip_value(doc, &id))
            .is_some_and(|clip| timeline::clip_enabled(&clip));
        let next = !current;
        self.timeline_apply_selected(
            if next { "已启用片段（未保存）" } else { "已停用片段（未保存）" },
            move |doc, id| timeline::set_clip_enabled(doc, id, next),
        );
    }

    pub fn timeline_move_selected_track(&mut self, delta: i32) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        let info = {
            let Some(doc) = self.timeline_doc.as_ref() else {
                return;
            };
            let Some(ti) = timeline::track_index_of_clip(doc, &id) else {
                return;
            };
            let target = ti as i32 + delta;
            if target < 0 || target as usize >= timeline::tracks(doc).len() {
                self.timeline_message = Some("没有相邻轨道".into());
                return;
            }
            let src_kind = timeline::track_kind_of_clip(doc, &id);
            let dst_kind = timeline::tracks(doc)[target as usize]
                .get("kind")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if src_kind != dst_kind {
                self.timeline_message = Some("目标轨道类型不同，不能移动".into());
                return;
            }
            let start = timeline::clip_value(doc, &id)
                .map(|clip| timeline::clip_start(&clip))
                .unwrap_or(0);
            (target as usize, start)
        };
        let (target, start) = info;
        self.timeline_apply_selected("已移动到相邻轨道（未保存）", move |doc, id| {
            timeline::move_clip_to_track(doc, id, target, start)
        });
    }

    pub fn workflow_node_pos(&self, id: &str) -> (f32, f32) {
        let doc = self.workflow_doc.clone().unwrap_or_else(|| json!({ "nodes": [] }));
        let layout = workflow::layout(&doc, &self.workflow_layout);
        layout.get(id).copied().unwrap_or((24.0, 26.0))
    }

    pub fn blockout_mutate(&mut self, f: impl FnOnce(&mut Value)) {
        let Some(scene) = &mut self.blockout_scene else {
            return;
        };
        f(scene);
        self.blockout_dirty = true;
        self.blockout_message = Some("未保存".into());
    }

    pub fn save_blockout(&mut self) {
        let Some(scene) = self.blockout_scene.clone() else {
            return;
        };
        let Some(project_id) = self.project_id.clone() else {
            return;
        };
        let expected_revision = self.blockout.as_ref().map(|b| b.revision).unwrap_or(0);
        self.request_action(Action::SaveBlockout {
            project_id,
            scene,
            expected_revision,
        });
    }

    pub fn workflow_mutate(&mut self, f: impl FnOnce(&mut Value)) {
        let Some(doc) = &mut self.workflow_doc else {
            return;
        };
        f(doc);
        self.workflow_dirty = true;
        self.workflow_message = Some("未保存".into());
    }

    pub fn ensure_workflow_doc(&mut self) {
        if self.workflow_doc.is_none() {
            self.workflow_doc = Some(json!({ "nodes": [] }));
        }
        if let Some(doc) = &mut self.workflow_doc {
            workflow::normalize(doc);
        }
    }

    pub fn create_workflow(&mut self) {
        let Some(project_id) = self.project_id.clone() else {
            return;
        };
        let name = {
            let n = self.workflow_name.text.trim();
            if n.is_empty() { "未命名工作流".to_string() } else { n.to_string() }
        };
        let doc = json!({
            "nodes": [{ "id": "n1", "kind": "text", "prompt": "写一段关于 {{input.topic}} 的分镜描述" }]
        });
        self.workflow_message = Some("创建中…".into());
        self.request_action(Action::CreateWorkflow {
            project_id,
            name,
            doc,
        });
    }

    pub fn save_workflow(&mut self) {
        let Some(wf) = self.current_workflow().cloned() else {
            return;
        };
        self.ensure_workflow_doc();
        let Some(doc) = self.workflow_doc.clone() else {
            return;
        };
        let name = {
            let n = self.workflow_name.text.trim();
            if n.is_empty() { wf.name.clone() } else { n.to_string() }
        };
        self.request_action(Action::UpdateWorkflow {
            id: wf.id,
            expected_revision: wf.revision,
            name,
            doc,
        });
    }

    pub fn delete_workflow(&mut self) {
        let Some(wf) = self.current_workflow().cloned() else {
            return;
        };
        self.request_action(Action::DeleteWorkflow { id: wf.id });
    }

    pub fn select_workflow(&mut self, id: String) {
        if self.workflow_id.as_deref() == Some(id.as_str()) {
            return;
        }
        self.workflow_id = Some(id);
        self.workflow_loaded_id = None;
        self.workflow_doc = None;
        self.workflow_dirty = false;
        self.workflow_selected_node = None;
        self.workflow_message = None;
        self.start_refresh();
    }

    pub fn select_workflow_node(&mut self, id: String) {
        let prompt = self
            .workflow_doc
            .as_ref()
            .and_then(|d| workflow::find_node(d, &id))
            .map(workflow::node_prompt)
            .unwrap_or_default();
        self.workflow_node_prompt = TextEdit::new(prompt);
        self.workflow_selected_node = Some(id);
    }

    pub fn apply_workflow_node_prompt(&mut self) {
        let Some(id) = self.workflow_selected_node.clone() else {
            return;
        };
        let prompt = self.workflow_node_prompt.text.trim().to_owned();
        self.workflow_mutate(|doc| {
            workflow::set_prompt(doc, &id, &prompt);
        });
        self.workflow_message = Some("节点提示词已更新（记得保存）".into());
    }

    pub fn run_workflow(&mut self) {
        let Some(wf) = self.current_workflow().cloned() else {
            return;
        };
        let raw = self.workflow_input.text.trim();
        let input: Value = if raw.is_empty() {
            json!({})
        } else {
            match serde_json::from_str(raw) {
                Ok(v) => v,
                Err(err) => {
                    self.workflow_message = Some(format!("输入 JSON 错误：{err}"));
                    return;
                }
            }
        };
        self.request_action(Action::StartWorkflowRun { id: wf.id, input });
    }

    pub fn compile_prompt(&mut self) {
        let subject = self.prompt_subject.text.trim();
        if subject.is_empty() {
            self.prompt_message = Some("主体不能为空".into());
            return;
        }
        let provider = PROMPT_PROVIDERS[self.prompt_provider.min(PROMPT_PROVIDERS.len() - 1)].0;
        let language = PROMPT_LANGUAGES[self.prompt_language.min(PROMPT_LANGUAGES.len() - 1)].0;
        let negative: Vec<String> = self
            .prompt_negative
            .text
            .split([',', '，'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let aspect = {
            let a = self.prompt_aspect.text.trim();
            if a.is_empty() { "16:9".to_string() } else { a.to_string() }
        };
        let mut body = json!({
            "provider": provider,
            "language": language,
            "subject": subject,
            "action": self.prompt_action.text.trim(),
            "camera": self.prompt_camera.text.trim(),
            "lighting": self.prompt_lighting.text.trim(),
            "style": self.prompt_style.text.trim(),
            "negative": negative,
            "aspect_ratio": aspect,
        });
        if let Some(pid) = &self.project_id {
            body["project_id"] = json!(pid);
        }
        if !self.prompt_character_ids.is_empty() {
            body["character_ids"] = json!(self.prompt_character_ids);
        }
        if let Some(style_id) = &self.prompt_style_id {
            body["style_id"] = json!(style_id);
        }
        self.prompt_message = Some("编译中…".into());
        self.request_action(Action::CompilePrompt { body });
    }

    pub fn submit_publish(&mut self) {
        let Some(platform_id) = self.platform_id.clone() else {
            return;
        };
        let Some(asset_id) = self.publish_asset_id.clone() else {
            self.publish_message = Some("先选择视频/图片素材".into());
            return;
        };
        let title = self.publish_title.text.trim().to_owned();
        if title.is_empty() {
            self.publish_message = Some("标题不能为空".into());
            return;
        }
        let tags: Vec<String> = self
            .publish_tags
            .text
            .split(|c: char| c.is_whitespace() || c == ',' || c == '，')
            .map(|t| t.trim().trim_start_matches('#').to_string())
            .filter(|t| !t.is_empty())
            .collect();
        let desc = self.publish_desc.text.trim().to_owned();
        let cover = self.publish_cover_id.clone();
        self.publish_message = Some("提交中…".into());
        self.request_action(Action::PlatformPublish {
            platform_id,
            asset_id,
            title,
            desc,
            tags,
            cover_asset_id: cover,
        });
    }

    pub fn open_adobe_dialog(&mut self) {
        self.adobe_dialog_open = true;
        self.adobe_document = None;
        self.adobe_error = None;
        self.adobe_import_result = None;
        self.adobe_sequence = 0;
        self.adobe_filename.clear();
        self.adobe_branch_name = TextEdit::default();
    }

    pub fn submit_adobe_open(&mut self) {
        let Some(project_id) = self.project_id.clone() else {
            self.adobe_error = Some("先选择一个工程".into());
            return;
        };
        let path = self.adobe_path.text.trim().to_owned();
        if path.is_empty() {
            self.adobe_error = Some("先填写或粘贴 .psd / .fla / .prproj 文件路径".into());
            return;
        }
        self.adobe_filename = std::path::Path::new(&path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("adobe-project")
            .to_string();
        let stem = std::path::Path::new(&path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Adobe");
        self.adobe_branch_name = TextEdit::new(format!("{stem} · 导入"));
        self.adobe_error = None;
        self.adobe_document = None;
        self.adobe_import_result = None;
        self.adobe_sequence = 0;
        self.request_action(Action::AdobeOpen { project_id, path });
    }

    pub fn submit_adobe_import(&mut self) {
        let Some(doc) = self.adobe_document.clone() else {
            return;
        };
        let branch_name = {
            let n = self.adobe_branch_name.text.trim();
            if n.is_empty() { None } else { Some(n.to_string()) }
        };
        self.adobe_error = None;
        self.request_action(Action::AdobeImportTimeline {
            asset_id: doc.asset_id,
            sequence_index: self.adobe_sequence,
            branch_name,
        });
    }

    pub fn use_adobe_psd_in_photo(&mut self) {
        let Some(doc) = self.adobe_document.clone() else {
            return;
        };
        self.adobe_dialog_open = false;
        self.tab = Tab::Editor;
        self.editor_view = EditorView::Photo;
        self.open_photo_asset(doc.asset_id.clone(), self.adobe_filename.clone(), true);
    }

    pub fn start_refresh(&mut self) {
        if !self.live {
            return;
        }
        let req = FetchRequest {
            tab: self.tab.id().into(),
            project_id: self.project_id.clone(),
            platform_id: self.platform_id.clone(),
            agent_session_id: self.agent_session_id.clone(),
            config_cat: self.config_cat.id().into(),
            workflow_id: self.workflow_id.clone(),
        };
        let client = self.client.clone();
        self.loading = true;
        self.refresh
            .request(req, move |req| client.load_snapshot(&req));
    }

    pub fn request_action(&mut self, action: Action) {
        self.action_error = None;
        if !self.live {
            self.toast = Some("测试状态：动作未发送到服务".into());
            return;
        }
        self.action_pending = true;
        let client = self.client.clone();
        self.action_loader.request(action, move |a| client.execute(&a));
    }

    pub fn apply_snapshot(&mut self, snap: Snapshot) {
        self.health = snap.health;
        self.projects = snap.projects;
        let prev_project = self.project_id.clone();
        self.project_id = snap.project_id;
        if prev_project.is_some() && prev_project != self.project_id {
            self.reset_project_editors();
        }
        self.assets = snap.assets;
        self.review_summary = snap.review_summary.unwrap_or_default();
        self.branches = snap.branches;
        self.timeline = snap.timeline;
        self.jobs = snap.jobs;
        self.blockout = snap.blockout;
        self.packs = snap.packs;
        self.exports = snap.exports;
        self.export_check = snap.export_check;
        self.sources = snap.sources;
        self.platforms = snap.platforms;
        self.platform_verified = snap.platform_verified;
        self.platform_config_source = snap.platform_config_source;
        self.platform_id = snap.platform_id;
        self.platform_works = snap.platform_works;
        self.platform_publishes = snap.platform_publishes;
        self.providers = snap.providers;
        if snap.provider_catalog.is_some() {
            self.provider_catalog = snap.provider_catalog;
        }
        self.models = snap.models;
        self.diagnostics = snap.diagnostics;
        self.agent_tools = snap.agent_tools;
        self.agent_approval = snap.agent_approval;
        self.desktop_config = snap.desktop_config;
        self.usage = snap.usage;
        self.budget = snap.budget;
        self.devices = snap.devices;
        self.p2p = snap.p2p;
        self.update = snap.update;
        self.styles = snap.styles;
        self.workflows = snap.workflows;
        self.workflow_runs = snap.workflow_runs;
        self.characters = snap.characters;
        self.agent_identities = snap.agent_identities;
        self.agent_sessions = snap.agent_sessions;
        self.agent_session_id = snap.agent_session_id;
        self.agent_detail = snap.agent_detail;
        if !self.action_pending {
            if let Some(session) = self
                .agent_sessions
                .iter()
                .find(|session| Some(&session.id) == self.agent_session_id.as_ref())
            {
                if !session.identity.is_empty() {
                    self.agent_identity = session.identity.clone();
                }
            }
        }
        self.errors = snap.errors;
        if !self.agent_approval_dirty {
            self.sync_agent_approval_from_value();
        }

        // 时间轴：只在未编辑时接受服务端文档；切换分支/工程时重置草稿。
        let ctx = match (&self.project_id, &self.timeline) {
            (Some(p), Some(t)) => Some((p.clone(), t.branch_id.clone())),
            _ => None,
        };
        if self.timeline_context != ctx {
            self.timeline_context = ctx;
            self.timeline_dirty = false;
            self.timeline_undo.clear();
            self.timeline_redo.clear();
            self.selected_clip_id = None;
            self.playhead_ms = 0;
            self.timeline_message = None;
            self.timeline_doc = None;
        }
        if let Some(mut raw) = snap.timeline_raw_doc {
            if !self.timeline_dirty || self.timeline_doc.is_none() {
                timeline::normalize(&mut raw);
                self.timeline_doc = Some(raw);
                self.timeline_dirty = false;
            }
        }

        // 白模场景
        if let Some(mut raw) = snap.blockout_raw_scene {
            if !self.blockout_dirty || self.blockout_scene.is_none() {
                if !raw.is_object() {
                    raw = json!({});
                }
                self.blockout_selected = self
                    .blockout_selected
                    .clone()
                    .filter(|id| {
                        raw.get("objects")
                            .and_then(Value::as_array)
                            .is_some_and(|o| o.iter().any(|x| x.get("id").and_then(Value::as_str) == Some(id.as_str())))
                    });
                self.blockout_scene = Some(raw);
                self.blockout_dirty = false;
            }
        }

        // 工作流与运行记录
        let active_wf = snap.workflow_id.clone();
        let wf_changed = self.workflow_loaded_id != active_wf;
        self.workflow_id = active_wf.clone();
        if let Some(id) = active_wf {
            if wf_changed || self.workflow_doc.is_none() || !self.workflow_dirty {
                let selected = self
                    .workflows
                    .iter()
                    .find(|w| w.id == id)
                    .cloned();
                if let Some(wf) = selected {
                    let mut doc = wf.doc.clone();
                    workflow::normalize(&mut doc);
                    if let Some(sel) = &self.workflow_selected_node
                        && workflow::find_node(&doc, sel).is_none()
                    {
                        self.workflow_selected_node = None;
                    }
                    self.workflow_doc = Some(doc);
                    if wf_changed || self.workflow_loaded_id.is_none() {
                        self.workflow_name = TextEdit::new(wf.name.clone());
                    }
                    self.workflow_dirty = false;
                    self.workflow_loaded_id = Some(id.clone());
                    if self.workflow_layout_workflow.as_deref() != Some(id.as_str()) {
                        self.workflow_layout.clear();
                        self.workflow_layout_workflow = Some(id);
                    }
                }
            }
        } else {
            self.workflow_loaded_id = None;
            self.workflow_doc = None;
            self.workflow_dirty = false;
        }

        if let Some(id) = &self.selected_asset_id
            && !self.assets.iter().any(|a| &a.id == id)
        {
            self.selected_asset_id = None;
        }
        if let Some(id) = &self.review_detail_id
            && !self.assets.iter().any(|a| &a.id == id)
        {
            self.review_detail_id = None;
        }
        if !self.export_picked_init {
            if let Some(pid) = &self.project_id {
                self.export_picked = vec![pid.clone()];
            }
            self.export_picked_init = true;
        }

        // 平台发布表单：保持已选素材有效。
        let is_media = |id: &str| {
            self.assets
                .iter()
                .any(|a| a.id == id && matches!(a.kind.as_str(), "video" | "image"))
        };
        if self.publish_asset_id.as_ref().is_some_and(|id| !is_media(id)) {
            self.publish_asset_id = None;
        }
        if self.publish_asset_id.is_none() {
            self.publish_asset_id = self
                .assets
                .iter()
                .find(|a| matches!(a.kind.as_str(), "video" | "image"))
                .map(|a| a.id.clone());
        }
        let is_image = |id: &str| {
            self.assets
                .iter()
                .any(|a| a.id == id && a.kind == "image")
        };
        if self.publish_cover_id.as_ref().is_some_and(|id| !is_image(id)) {
            self.publish_cover_id = None;
        }

        // 提示词表单：清理不存在的角色/风格选择。
        self.prompt_character_ids
            .retain(|id| self.characters.iter().any(|c| &c.id == id));
        if let Some(sid) = &self.prompt_style_id
            && !self
                .styles
                .iter()
                .any(|s| s.get("id").and_then(Value::as_str) == Some(sid.as_str()))
        {
            self.prompt_style_id = None;
        }

        // P 图：在 P 图视图中自动加载当前选中的图片/PSD。
        if self.tab == Tab::Editor && self.editor_view == EditorView::Photo {
            if let Some(asset) = self.selected_asset().cloned() {
                let is_psd = asset.rel_path.to_lowercase().ends_with(".psd");
                if asset.kind == "image" || is_psd {
                    let title = asset.file_name().to_string();
                    self.start_photo_load(asset.id.clone(), title, is_psd);
                }
            }
        }

        self.loading = false;
    }

    pub fn sync_agent_approval_from_value(&mut self) {
        let value = self.agent_approval.clone().unwrap_or(serde_json::Value::Null);
        let all = value.get("all").and_then(|v| v.as_bool()).unwrap_or(false);
        let tools: Vec<String> = value
            .get("tools")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        self.agent_approval_mode = if all {
            "all".into()
        } else if tools.is_empty() {
            "none".into()
        } else {
            "tools".into()
        };
        self.agent_approval_picked = tools;
    }

    fn apply_action_result(&mut self, outcome: ActionResult) {
        let ActionResult {
            message,
            search,
            created_project_id,
            created_session_id,
            created_workflow_id,
            created_asset_id,
            timeline: updated_timeline,
            timeline_raw_doc,
            blockout_scene,
            blockout_revision,
            prompt_plan,
            adobe_document,
            adobe_import,
        } = outcome;
        if let Some(doc) = timeline_raw_doc {
            let mut raw = doc;
            timeline::normalize(&mut raw);
            self.timeline_doc = Some(raw);
            self.timeline_dirty = false;
            self.timeline_undo.clear();
            self.timeline_redo.clear();
            self.timeline_message = Some("已保存".into());
        }
        if let Some(tl) = updated_timeline {
            self.timeline = Some(tl);
        }
        if let Some(scene) = blockout_scene {
            self.blockout_scene = Some(scene);
            self.blockout_dirty = false;
            self.blockout_message = Some("已保存".into());
        }
        if let Some(rev) = blockout_revision
            && let Some(b) = &mut self.blockout
        {
            b.revision = rev;
            b.exists = true;
        }
        if let Some(plan) = prompt_plan {
            self.prompt_plan = Some(plan);
            self.prompt_message = Some("编译完成".into());
        }
        if let Some(doc) = adobe_document {
            self.adobe_document = Some(doc);
            self.adobe_error = None;
        }
        if let Some(res) = adobe_import {
            self.adobe_import_result = Some(res);
            self.adobe_error = None;
        }
        if let Some(id) = created_workflow_id {
            self.workflow_id = Some(id);
            self.workflow_loaded_id = None;
            self.workflow_doc = None;
            self.workflow_dirty = false;
            self.workflow_selected_node = None;
            self.workflow_message = Some("已创建工作流".into());
        }
        if let Some(id) = created_asset_id {
            self.selected_asset_id = Some(id);
            self.photo_message = Some("已保存为新素材".into());
        }
        if let Some(msg) = message {
            if msg.contains("时间轴") {
                self.timeline_message = Some(msg.clone());
            }
            if msg.contains("白模") {
                self.blockout_message = Some(msg.clone());
            }
            if msg.contains("工作流") {
                self.workflow_message = Some(msg.clone());
            }
            if msg.contains("提示词") {
                self.prompt_message = Some(msg.clone());
            }
            if msg.contains("发布") {
                self.publish_message = Some(msg.clone());
            }
            if msg.contains("PSD") || msg.contains("PSD 图") || msg.contains("图片") || msg.contains("素材") && self.tab == Tab::Editor && self.editor_view == EditorView::Photo {
                self.photo_message = Some(msg.clone());
            }
            if msg.contains("Adobe") || msg.contains("分支") || msg.contains("FLA") || msg.contains("Premiere") {
                if msg.contains("Adobe") || msg.starts_with("已打开 Adobe") {
                    self.adobe_error = None;
                } else {
                    self.publish_message = Some(msg.clone());
                }
            }
            self.toast = Some(msg);
        }
        if let Some(id) = created_project_id {
            self.project_id = Some(id);
            self.reset_project_editors();
        }
        if let Some(id) = created_session_id {
            self.agent_session_id = Some(id);
        }
        if let Some(search) = search {
            self.source_search = Some(search);
        }
        self.action_pending = false;
        self.start_refresh();
    }
}

fn now_stamp() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{ms}")
}

pub fn setup(state: &mut State, waker: Waker) {
    state.refresh.set_waker(waker.clone());
    state.action_loader.set_waker(waker.clone());
    state.photo_loader.set_waker(waker);
}

pub fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(result) = state.photo_loader.take() {
        match result {
            Ok(fetch) => {
                if state.photo_requested.as_deref() == Some(fetch.asset_id.as_str()) {
                    let doc = PhotoDoc::from_rgba(
                        fetch.asset_id,
                        fetch.title,
                        fetch.width,
                        fetch.height,
                        fetch.rgba,
                    );
                    state.photo_doc = Some(doc);
                    state.photo_error = None;
                    state.photo_loading = false;
                    state.photo_message = Some("图片已打开".into());
                }
            }
            Err(err) => {
                state.photo_loading = false;
                state.photo_requested = None;
                state.photo_error = Some(err.clone());
                state.action_error = Some(err);
            }
        }
        changed = true;
    }
    if let Some(result) = state.refresh.take() {
        match result {
            Ok(snap) => state.apply_snapshot(snap),
            Err(err) => {
                state.loading = false;
                state.action_error = Some(err);
            }
        }
        state.next_refresh_at = now + 8.0;
        tx.wake_after(Duration::from_secs_f64(8.0));
        changed = true;
    }
    if let Some(result) = state.action_loader.take() {
        match result {
            Ok(outcome) => state.apply_action_result(outcome),
            Err(err) => {
                state.action_pending = false;
                if state.adobe_dialog_open {
                    state.adobe_error = Some(err.clone());
                }
                if state.timeline_dirty {
                    state.timeline_message = Some(err.clone());
                }
                if state.workflow_dirty {
                    state.workflow_message = Some(err.clone());
                }
                state.action_error = Some(err);
                // 动作失败前服务端可能已经落库了部分结果（例如 Agent 用户消息），
                // 重拉快照让界面与服务端一致。
                state.start_refresh();
            }
        }
        changed = true;
    }
    if state.live && !state.loading && now >= state.next_refresh_at {
        state.next_refresh_at = now + 8.0;
        state.start_refresh();
        changed = true;
    }
    if changed {
        tx.instant();
    }
    changed
}

pub fn on_key(state: &mut State, event: &KeyEvent, _tx: &mut Tx) -> bool {
    if event.key == Key::Escape {
        if state.adobe_dialog_open {
            state.adobe_dialog_open = false;
            return true;
        }
        if state.review_detail_id.is_some() {
            state.review_detail_id = None;
            return true;
        }
        if state.selected_clip_id.is_some() {
            state.selected_clip_id = None;
            return true;
        }
    }
    let letter = match &event.key {
        Key::Text(t) => t.chars().next().map(|c| c.to_ascii_lowercase()),
        Key::Command(c) => Some(c.to_ascii_lowercase()),
        _ => None,
    };
    if (event.mods.ctrl || event.mods.cmd)
        && event.mods.shift
        && !event.mods.alt
        && state.tab == Tab::Editor
    {
        if letter == Some('z') {
            match state.editor_view {
                EditorView::Timeline => state.redo_timeline(),
                EditorView::Photo => state.photo_redo(),
            }
            return true;
        }
    }
    if (event.mods.ctrl || event.mods.cmd) && !event.mods.alt && !event.mods.shift {
        match letter {
            Some('s') => {
                match (state.tab, state.editor_view, state.config_cat) {
                    (Tab::Editor, EditorView::Photo, _) => state.photo_save_psd(),
                    (Tab::Editor, EditorView::Timeline, _) => state.save_timeline(),
                    (Tab::Blockout, _, _) => state.save_blockout(),
                    (Tab::Config, _, ConfigCat::Workflows) => state.save_workflow(),
                    _ => {}
                }
                return true;
            }
            Some('z') if state.tab == Tab::Editor => {
                match state.editor_view {
                    EditorView::Timeline => state.undo_timeline(),
                    EditorView::Photo => state.photo_undo(),
                }
                return true;
            }
            Some('y') if state.tab == Tab::Editor => {
                match state.editor_view {
                    EditorView::Timeline => state.redo_timeline(),
                    EditorView::Photo => state.photo_redo(),
                }
                return true;
            }
            Some('c') if state.tab == Tab::Editor && state.editor_view == EditorView::Timeline => {
                state.timeline_copy_selected();
                return true;
            }
            Some('v') if state.tab == Tab::Editor && state.editor_view == EditorView::Timeline => {
                state.timeline_paste_clip();
                return true;
            }
            Some('d') if state.tab == Tab::Editor && state.editor_view == EditorView::Timeline => {
                state.timeline_duplicate_selected();
                return true;
            }
            Some('k') if state.tab == Tab::Editor && state.editor_view == EditorView::Timeline => {
                state.timeline_split_selected();
                return true;
            }
            _ => {}
        }
    }
    // 编辑器无修饰键快捷键：P 图工具与时间轴选择/剃刀/删除/播放头。
    if !event.mods.ctrl
        && !event.mods.cmd
        && !event.mods.alt
        && !event.mods.shift
        && state.tab == Tab::Editor
    {
        match state.editor_view {
            EditorView::Photo => {
                if let Some(letter) = letter {
                    if let Some((tool, _, _)) = PHOTO_TOOLS
                        .iter()
                        .find(|(_, _, shortcut)| shortcut.eq_ignore_ascii_case(&letter.to_string()))
                    {
                        state.choose_photo_tool(*tool);
                        return true;
                    }
                }
            }
            EditorView::Timeline => {
                if let Some(letter) = letter {
                    match letter {
                        'v' => {
                            state.timeline_toggle_tool(TimelineTool::Select);
                            return true;
                        }
                        'c' => {
                            state.timeline_toggle_tool(TimelineTool::Razor);
                            return true;
                        }
                        _ => {}
                    }
                }
                match event.key {
                    Key::Delete | Key::Backspace => {
                        if state.selected_clip_id.is_some() {
                            state.timeline_delete_selected();
                            return true;
                        }
                    }
                    Key::Left | Key::Right => {
                        let direction = if event.key == Key::Left { -1 } else { 1 };
                        if state.selected_clip_id.is_some() {
                            state.timeline_nudge(direction * 100, 0);
                        } else {
                            let max = state
                                .timeline_doc
                                .as_ref()
                                .map(timeline::duration_ms)
                                .unwrap_or(0);
                            state.playhead_ms = (state.playhead_ms + direction * 100).clamp(0, max);
                        }
                        return true;
                    }
                    Key::Home => {
                        state.playhead_ms = 0;
                        return true;
                    }
                    Key::End => {
                        state.playhead_ms = state
                            .timeline_doc
                            .as_ref()
                            .map(timeline::duration_ms)
                            .unwrap_or(0);
                        return true;
                    }
                    _ => {}
                }
            }
        }
    }
    if !(event.mods.alt && !event.mods.ctrl && !event.mods.shift && !event.mods.cmd) {
        return false;
    }
    let digit = match &event.key {
        Key::Text(text) => text.chars().next().and_then(|c| c.to_digit(10)),
        Key::Command(c) => c.to_digit(10),
        _ => None,
    };
    if let Some(d) = digit.filter(|d| (1..=9).contains(d)) {
        state.set_tab(Tab::ALL[d as usize - 1]);
        return true;
    }
    false
}

/// 关闭窗口时是否收进托盘后台运行（默认 tray；配置页可改为 exit）。
pub fn close_to_tray(s: &State) -> bool {
    s.desktop_config
        .as_ref()
        .and_then(|value| value.get("close_behavior"))
        .and_then(|value| value.as_str())
        .map(|mode| mode != "exit")
        .unwrap_or(true)
}

pub fn close_request(s: &mut State, tx: &mut Tx) -> CloseResponse {
    if !close_to_tray(s) {
        tx.quit();
    }
    CloseResponse::Close
}

pub fn app_spec() -> AppSpec<State> {
    AppSpec {
        min_size: Some((960.0, 640.0)),
        families: (
            "Microsoft YaHei UI, Microsoft YaHei, SimHei, Segoe UI, Noto Sans CJK SC, sans-serif",
            "Consolas, Cascadia Mono, ui-monospace",
        ),
        scenes: &[
            ("default", |_| {}),
            ("files", |s| s.tab = Tab::Files),
            ("review", |s| s.tab = Tab::Review),
            ("jobs", |s| s.tab = Tab::Jobs),
            ("blockout", |s| s.tab = Tab::Blockout),
            ("sources", |s| s.tab = Tab::Sources),
            ("platforms", |s| s.tab = Tab::Platforms),
            ("exports", |s| s.tab = Tab::Exports),
            ("config", |s| {
                s.tab = Tab::Config;
                s.config_cat = ConfigCat::Models;
            }),
        ],
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("SDWorkflow", (1440.0, 900.0), State::new, view)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn asset(id: &str, kind: &str, review: &str, quality: &str) -> Asset {
        Asset {
            id: id.into(),
            project_id: "p1".into(),
            kind: kind.into(),
            rel_path: format!("clips/{id}.png"),
            review_state: review.into(),
            quality: quality.into(),
            media_state: "ready".into(),
            size_bytes: 1024,
            created_at: 1,
        }
    }

    #[test]
    fn close_behavior_defaults_to_tray_and_honours_exit() {
        let mut s = fixture();
        assert!(close_to_tray(&s));
        s.desktop_config = Some(serde_json::json!({ "close_behavior": "exit" }));
        assert!(!close_to_tray(&s));
        s.desktop_config = Some(serde_json::json!({ "close_behavior": "tray" }));
        assert!(close_to_tray(&s));
    }

    pub fn fixture() -> State {
        let mut s = State::new();
        s.live = false;
        s.health = Some(Health {
            status: "ok".into(),
            version: "2.0.0-test".into(),
            schema_version: 7,
            stage: "test".into(),
        });
        s.projects = vec![
            Project {
                id: "p1".into(),
                name: "演示工程".into(),
                root_path: "/tmp/p1".into(),
                status: "active".into(),
                revision: 3,
                updated_at: 1,
            },
            Project {
                id: "p2".into(),
                name: "第二工程".into(),
                root_path: "/tmp/p2".into(),
                status: "archived".into(),
                revision: 1,
                updated_at: 2,
            },
        ];
        s.project_id = Some("p1".into());
        s.assets = vec![
            asset("a1", "image", "pending", "pass"),
            asset("a2", "video", "approved", "warn"),
            asset("a3", "image", "rework", "fail"),
            asset("a4", "audio", "rejected", "unchecked"),
        ];
        s.review_summary = ReviewSummary {
            pending: 1,
            approved: 1,
            rework: 1,
            rejected: 1,
            total: 4,
        };
        s.branches = vec![Branch {
            id: "b1".into(),
            project_id: "p1".into(),
            name: "main".into(),
            is_current: true,
            revision: 2,
        }];
        s.timeline = Some(TimelineResponse {
            branch_id: "b1".into(),
            revision: 2,
            updated_at: 1,
            doc: TimelineDoc {
                width: 1920,
                height: 1080,
                fps: 30,
                tracks: vec![TimelineTrack {
                    id: "v1".into(),
                    kind: "video".into(),
                    clips: vec![TimelineClip {
                        id: "c1".into(),
                        asset_id: Some("a1".into()),
                        start_ms: 0,
                        duration_ms: 3000,
                        label: "镜头一".into(),
                        text: None,
                        enabled: true,
                        speed: 1.0,
                        volume: 1.0,
                        fade_in_ms: 0,
                        fade_out_ms: 0,
                        source_in_ms: 0,
                    }],
                    muted: false,
                    locked: false,
                    hidden: false,
                }],
            },
        });
        s.jobs = vec![Job {
            id: "j1".into(),
            project_id: "p1".into(),
            kind: "image".into(),
            state: "running".into(),
            attempt: 1,
            error: None,
            created_at: 1,
            updated_at: 1,
        }];
        s.sources = Some(SourcesResponse {
            ranked_count: 1,
            unverified_count: 1,
            sites: vec![
                SourceSite {
                    id: "openverse".into(),
                    name: "Openverse".into(),
                    kinds: vec!["image".into()],
                    notes: "CC 搜索".into(),
                    unverified: false,
                    commercial_ok: true,
                    license: "CC".into(),
                    score: Some(SourceScore {
                        total: 9.2,
                        grade: "A".into(),
                        samples: 12,
                        p95_ms: 320,
                        items: 20,
                    }),
                    ..Default::default()
                },
                SourceSite {
                    id: "pexels".into(),
                    name: "Pexels".into(),
                    kinds: vec!["image".into(), "video".into()],
                    unverified: true,
                    ..Default::default()
                },
            ],
        });
        s.platforms = vec![
            Platform {
                id: "douyin".into(),
                label: "抖音".into(),
                connected: true,
                unverified: true,
                publish_enabled: true,
                account: Some(PlatformAccount {
                    platform: "douyin".into(),
                    display_name: "演示账号".into(),
                    status: "logged_in".into(),
                    ..Default::default()
                }),
                ..Default::default()
            },
            Platform {
                id: "kuaishou".into(),
                label: "快手".into(),
                unverified: true,
                ..Default::default()
            },
        ];
        s.platform_id = Some("douyin".into());
        s.exports = vec![Export {
            id: "e1".into(),
            project_id: "p1".into(),
            branch_id: Some("b1".into()),
            size_bytes: 10 * 1024 * 1024,
            sha256: "abc".into(),
            created_at: 1,
        }];
        s.export_check = Some(ExportCheck {
            ok: true,
            ffmpeg: true,
            subtitle_font: true,
            blockers: Vec::new(),
            warnings: Vec::new(),
            timeline: Some(ExportTimelineSummary {
                fps: 30,
                width: 1920,
                height: 1080,
                duration_ms: 3000,
                video_clips: 1,
                overlay_clips: 0,
                audio_clips: 0,
                subtitles: 0,
            }),
        });
        s.blockout = Some(BlockoutResponse {
            exists: true,
            revision: 1,
            scene: Some(BlockoutScene {
                version: 1,
                objects: vec![BlockoutObject {
                    id: "o1".into(),
                    name: Some("房子".into()),
                    shape: "box".into(),
                    position: vec![0.0, 1.0, 0.0],
                    rotation: vec![0.0, 0.0, 0.0],
                    size: vec![2.0, 2.0, 2.0],
                    color: None,
                }],
                lights: vec![BlockoutLight {
                    position: vec![6.0, 10.0, 6.0],
                    intensity: 1.2,
                    color: None,
                }],
                camera: BlockoutCamera {
                    fov: 45.0,
                    position: vec![5.0, 4.0, 8.0],
                    target: vec![0.0, 1.0, 0.0],
                },
            }),
            ..Default::default()
        });
        s.providers = Some(ProviderStatusResponse {
            cloud_count: 0,
            local_count: 3,
            providers: vec![ProviderStatus {
                role: "text".into(),
                provider: "openai_compatible".into(),
                model: "local-text".into(),
                base_url: Some("http://127.0.0.1:8080/v1".into()),
                enabled: true,
                local: true,
                key_env: Some("SDW_TEXT_KEY".into()),
                ..Default::default()
            }],
        });
        s.models = Some(ModelsResponse {
            root: "/models".into(),
            items: vec![ModelItem {
                id: "wan".into(),
                title: "Wan 2.2".into(),
                size_bytes: 5 * 1024 * 1024 * 1024,
                target: "video/wan.safetensors".into(),
                installed: true,
                verified: true,
            }],
        });
        s.diagnostics = Some(Diagnostics {
            version: "2.0.0-test".into(),
            schema_version: 7,
            home: "/tmp/sdw".into(),
            db_path: "/tmp/sdw/sdw.db".into(),
            log_path: "/tmp/sdw/logs/sdwd.log".into(),
            platform: "linux".into(),
            checks: vec![DiagnosticsCheck {
                name: "database".into(),
                ok: true,
                detail: "ok".into(),
            }],
            ..Default::default()
        });
        s.agent_sessions = vec![AgentSession {
            id: "s1".into(),
            project_id: Some("p1".into()),
            title: "新对话".into(),
            identity: "assistant".into(),
            created_at: 1,
            updated_at: 1,
        }];
        s.agent_session_id = Some("s1".into());
        s.agent_detail = Some(AgentSessionDetail {
            session: s.agent_sessions[0].clone(),
            messages: vec![AgentMessage {
                id: "m1".into(),
                session_id: "s1".into(),
                role: "assistant".into(),
                content: "可以帮你列出现有工程和素材。".into(),
                created_at: 1,
                tool_calls: Vec::new(),
            }],
        });
        s.agent_tools = vec![AgentTool {
            name: "list_projects".into(),
            description: "列出工程".into(),
        }];
        s.characters = vec![CharacterCard {
            id: "a1".into(),
            name: "剑客".into(),
            description: Some("雨夜里的女剑客".into()),
        }];
        s.styles = vec![serde_json::json!({
            "id": "style1",
            "name": "霓虹雨夜",
            "summary": "蓝紫霓虹与湿润反光",
            "family": "drama"
        })];
        let base = vec![24u8, 28, 40, 255].repeat(64 * 64);
        s.photo_doc = Some(PhotoDoc::from_rgba(
            "a1".into(),
            "a1.png".into(),
            64,
            64,
            base,
        ));
        s.photo_requested = Some("a1".into());
        s.timeline_doc = Some(serde_json::json!({
            "fps": 30, "width": 1920, "height": 1080,
            "tracks": [
                { "id": "v1", "kind": "video", "clips": [
                    { "id": "c1", "asset_id": "a1", "start_ms": 0, "duration_ms": 3000, "label": "镜头一" }
                ]},
                { "id": "t1", "kind": "text", "clips": [
                    { "id": "c2", "start_ms": 3500, "duration_ms": 1500, "label": "字幕一", "text": "字幕一" }
                ]}
            ]
        }));
        s.timeline_context = Some(("p1".into(), "b1".into()));
        s.blockout_scene = Some(serde_json::json!({
            "version": 1,
            "camera": { "position": [5.0, 4.0, 8.0], "target": [0.0, 1.0, 0.0], "fov": 45.0 },
            "objects": [
                { "id": "o1", "type": "box", "name": "房子", "position": [0.0, 1.0, 0.0], "rotation": [0.0, 0.0, 0.0], "size": [2.0, 2.0, 2.0], "color": "#cbd5e1" }
            ],
            "lights": [{ "position": [6.0, 10.0, 6.0], "intensity": 1.2 }]
        }));
        s.blockout_selected = Some("o1".into());
        let wf_doc = serde_json::json!({
            "nodes": [
                { "id": "n1", "kind": "text", "prompt": "分镜描述" },
                { "id": "n2", "kind": "image", "prompt": "生成关键帧", "depends_on": ["n1"] }
            ]
        });
        s.workflows = vec![Workflow {
            id: "w1".into(),
            project_id: "p1".into(),
            name: "演示工作流".into(),
            doc: wf_doc.clone(),
            revision: 2,
            created_at: 1,
            updated_at: 2,
        }];
        s.workflow_id = Some("w1".into());
        s.workflow_loaded_id = Some("w1".into());
        s.workflow_name = TextEdit::new("演示工作流");
        s.workflow_doc = Some(wf_doc);
        s.workflow_runs = vec![WorkflowRun {
            id: "r1".into(),
            workflow_id: "w1".into(),
            state: "succeeded".into(),
            input: serde_json::json!({"topic": "猫"}),
            output: serde_json::json!({"summary": "ok"}),
            error: None,
            created_at: 1,
            started_at: Some(2),
            finished_at: Some(3),
        }];
        s.publish_asset_id = Some("a2".into());
        s
    }
}
