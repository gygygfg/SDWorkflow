//! 原生 Rune 桌面应用状态与数据流。

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
#[cfg(not(target_os = "android"))]
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rune::{
    AppSpec, CloseResponse, Key, KeyEvent, Latest, Live, LiveText, Pixels, TextEdit, Tx, Waker,
    WindowPlacement,
};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{Action, ActionResult, Client, FetchRequest, Snapshot};
use crate::job_fields;
use crate::model::*;
use crate::photo::{Adjust, PhotoDoc};
use crate::scene3d;
use crate::timeline;
use crate::ui::view;
use crate::video_preview::{PreparedVideo, VideoPreview};
use crate::workflow;

pub const STYLE_FAMILIES: [(&str, &str); 9] = [
    ("film", "写实影像"),
    ("chinese", "国风传统"),
    ("anime", "二次元动漫"),
    ("sci_fi", "科幻潮流未来"),
    ("painting", "手绘绘画艺术"),
    ("craft_3d", "立体手工定格"),
    ("retro_print", "印刷复古介质"),
    ("graphic", "极简图形信息"),
    ("experimental", "混合实验先锋"),
];

pub const JOB_KINDS: [&str; 6] = ["text", "image", "video", "audio", "asr", "vision"];
pub const AGENT_INPUT_MAX_CHARS: usize = 8_000;
pub const APP_INSTANCE_ID: &str = "com.sdworkflow.desktop";
const WINDOW_STATE_KEY: &str = "window.state";
const WINDOW_STATE_DEBOUNCE_SECS: f64 = 0.4;
const THUMBNAIL_STAGGER_SECS: f64 = 0.12;
const TIMELINE_SCRUB_INTERVAL: Duration = Duration::from_millis(80);
const GLOBAL_TOAST_LIFETIME: Duration = Duration::from_secs(5);
const GLOBAL_TOAST_LIMIT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastTone {
    Info,
    Success,
    Danger,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotificationTarget {
    pub project_id: String,
    pub asset_id: String,
    pub job_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskNotification {
    pub id: String,
    pub title: String,
    pub body: String,
    pub tone: ToastTone,
    pub target: NotificationTarget,
}

#[derive(Debug, Clone)]
pub struct GlobalToast {
    pub id: u64,
    pub title: String,
    pub body: String,
    pub tone: ToastTone,
    pub target: Option<NotificationTarget>,
    created_at: Instant,
}

#[derive(Clone, Default)]
struct OptimisticRollback {
    projects: Option<Vec<Project>>,
    project_id: Option<Option<String>>,
    assets: Option<Vec<Asset>>,
    review_summary: Option<ReviewSummary>,
    jobs: Option<Vec<Job>>,
    episodes: Option<Vec<Episode>>,
    characters: Option<Vec<CharacterCard>>,
    global_characters: Option<Vec<CharacterCard>>,
    styles: Option<Vec<Value>>,
    global_styles: Option<Vec<Value>>,
    effects: Option<Vec<Value>>,
    global_effects: Option<Vec<Value>>,
    workflows: Option<Vec<Workflow>>,
    global_workflows: Option<Vec<Workflow>>,
    workflow_runs: Option<Vec<WorkflowRun>>,
    timeline_doc: Option<Option<Value>>,
    timeline_dirty: Option<bool>,
    timeline_message: Option<Option<String>>,
    blockout_scene: Option<Option<Value>>,
    blockout_dirty: Option<bool>,
    blockout_message: Option<Option<String>>,
    review_picked: Option<Vec<String>>,
    review_detail_id: Option<Option<String>>,
    review_rework_ids: Option<Vec<String>>,
    review_rework_note: Option<TextEdit>,
    review_rework_fields: Option<HashMap<String, TextEdit>>,
    review_rework_extra: Option<TextEdit>,
    review_auto_approve: Option<bool>,
    review_auto_check: Option<bool>,
    cost_confirmation_enabled: Option<bool>,
    desktop_config: Option<Option<Value>>,
    layout: Option<LayoutPrefs>,
    layout_dirty: Option<bool>,
    layout_message: Option<Option<String>>,
    job_prompt: Option<TextEdit>,
    job_selected: Option<Option<String>>,
    job_retry_open: Option<bool>,
    job_retry_original: Option<Option<Value>>,
    job_retry_fields: Option<HashMap<String, TextEdit>>,
    episode_selected: Option<Option<String>>,
    episode_editor_open: Option<bool>,
    episode_message: Option<Option<String>>,
    character_selected: Option<Option<String>>,
    character_editor_open: Option<bool>,
    character_message: Option<Option<String>>,
    style_selected: Option<Option<String>>,
    style_editor_open: Option<bool>,
    style_message: Option<Option<String>>,
    effect_selected: Option<Option<String>>,
    effect_editor_open: Option<bool>,
    effect_message: Option<Option<String>>,
    workflow_id: Option<Option<String>>,
    workflow_editor_open: Option<bool>,
    workflow_new: Option<bool>,
    workflow_doc: Option<Option<Value>>,
    workflow_dirty: Option<bool>,
    workflow_message: Option<Option<String>>,
    creative_message: Option<Option<String>>,
    creative_editor_open: Option<bool>,
    agent_detail: Option<Option<AgentSessionDetail>>,
    agent_run: Option<Option<AgentRunTrace>>,
    agent_input: Option<TextEdit>,
    agent_pending_user: Option<Option<AgentPendingUser>>,
    agent_auto_send: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct AgentCodeResult {
    pub output: String,
    pub is_error: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedWindowState {
    pub position: (i32, i32),
    pub content_position: (i32, i32),
    pub content_size: (u32, u32),
    pub scale: f64,
    pub maximized: bool,
    pub full_screen: bool,
    pub restore: Option<((i32, i32), (u32, u32))>,
    pub display: Option<((i32, i32), (u32, u32))>,
    pub work_area: Option<((i32, i32), (u32, u32))>,
}

impl From<WindowPlacement> for SavedWindowState {
    fn from(placement: WindowPlacement) -> Self {
        Self {
            position: placement.position,
            content_position: placement.content_position,
            content_size: placement.content_size,
            scale: placement.scale,
            maximized: placement.maximized,
            full_screen: placement.full_screen,
            restore: placement.restore,
            display: placement.display,
            work_area: placement.work_area,
        }
    }
}

impl SavedWindowState {
    pub fn into_placement(self) -> Option<WindowPlacement> {
        let effective_size = self
            .restore
            .map(|(_, size)| size)
            .unwrap_or(self.content_size);
        if effective_size.0 == 0 || effective_size.1 == 0 {
            return None;
        }
        let scale = if self.scale.is_finite() && self.scale > 0.0 {
            self.scale
        } else {
            1.0
        };
        Some(WindowPlacement {
            position: self.position,
            content_position: self.content_position,
            content_size: self.content_size,
            scale,
            maximized: self.maximized,
            minimized: false,
            full_screen: self.full_screen,
            restore: self.restore,
            display: self.display,
            work_area: self.work_area,
        })
    }
}

pub fn load_window_placement() -> Option<WindowPlacement> {
    let prefs = rune::prefs::Prefs::open(APP_INSTANCE_ID);
    let saved: SavedWindowState = prefs.get(WINDOW_STATE_KEY)?;
    saved.into_placement()
}

pub fn save_window_placement(placement: WindowPlacement) {
    let mut prefs = rune::prefs::Prefs::open(APP_INSTANCE_ID);
    let saved = SavedWindowState::from(placement);
    if let Err(error) = prefs.set(WINDOW_STATE_KEY, &saved) {
        eprintln!("保存窗口状态失败: {error}");
    }
}

pub fn on_window_placement(state: &mut State, placement: WindowPlacement, tx: &mut Tx) -> bool {
    state.window_placement = Some(placement);
    tx.wake_after(Duration::from_secs_f64(WINDOW_STATE_DEBOUNCE_SECS));
    false
}

pub fn flush_window_placement(state: &mut State) {
    if let Some(placement) = state.window_placement.take() {
        save_window_placement(placement);
    }
    state.window_placement_flush_at = None;
}

pub fn canonical_style_family(raw: &str) -> &'static str {
    let normalized = raw.trim().to_ascii_lowercase().replace(['-', ' '], "_");
    match normalized.as_str() {
        "film" | "drama" => "film",
        "chinese" => "chinese",
        "anime" => "anime",
        "sci_fi" | "scifi" => "sci_fi",
        "painting" => "painting",
        "craft_3d" | "craft3d" => "craft_3d",
        "retro_print" => "retro_print",
        "graphic" | "mg" => "graphic",
        "experimental" => "experimental",
        _ => "graphic",
    }
}

pub fn style_family_label(raw: &str) -> String {
    let code = canonical_style_family(raw);
    STYLE_FAMILIES
        .iter()
        .find(|(family, _)| *family == code)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| raw.trim().to_string())
}

pub fn default_style_image_models(family: &str) -> Vec<String> {
    let flash = "ark:doubao-seedream-5-0-flash-260915";
    let pro = "ark:doubao-seedream-5-0-pro-260628";
    let v55 = "ark:doubao-seedream-5-5-261028";
    let v40 = "ark:doubao-seedream-4-0-20260415";
    let order = match canonical_style_family(family) {
        "film" | "sci_fi" => [pro, v55, flash, v40],
        "anime" => [v55, pro, v40, flash],
        "graphic" => [flash, v55, pro, v40],
        _ => [v55, pro, flash, v40],
    };
    order.into_iter().map(str::to_string).collect()
}

pub fn default_style_video_models(family: &str) -> Vec<String> {
    let v25 = "ark:doubao-seedance-2-5-260628";
    let std = "ark:doubao-seedance-2-0-260128";
    let fast = "ark:doubao-seedance-2-0-fast-260128";
    let h3 = "minimax:MiniMax-H3";
    let hailuo = "minimax:MiniMax-Hailuo-2.3-Fast";
    let order = match canonical_style_family(family) {
        "graphic" => [fast, hailuo, std, h3, v25],
        "anime" | "retro_print" | "experimental" => [std, v25, h3, fast, hailuo],
        _ => [v25, std, h3, fast, hailuo],
    };
    order.into_iter().map(str::to_string).collect()
}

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
            Tab::Review => "审阅：待审、修改与批量处理（Alt+3）",
            Tab::Jobs => "任务：作业队列与运行记录（Alt+4）",
            Tab::Blockout => "3D 白模（Alt+5）",
            Tab::Sources => "素材源与评测（Alt+6）",
            Tab::Platforms => "平台登录与发布（Alt+7）",
            Tab::Exports => "批次导出（Alt+8）",
            Tab::Config => "配置：项目设定、工作流、模型与系统（Alt+9）",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigCat {
    Creative,
    Workflows,
    Characters,
    Styles,
    Effects,
    Layout,
    Models,
    Providers,
    Cost,
    Devices,
    Desktop,
    Review,
    Agent,
    Update,
    Diagnostics,
}

impl ConfigCat {
    pub const ALL: [ConfigCat; 15] = [
        ConfigCat::Creative,
        ConfigCat::Workflows,
        ConfigCat::Characters,
        ConfigCat::Styles,
        ConfigCat::Effects,
        ConfigCat::Layout,
        ConfigCat::Models,
        ConfigCat::Providers,
        ConfigCat::Cost,
        ConfigCat::Devices,
        ConfigCat::Desktop,
        ConfigCat::Review,
        ConfigCat::Agent,
        ConfigCat::Update,
        ConfigCat::Diagnostics,
    ];

    pub fn id(self) -> &'static str {
        match self {
            ConfigCat::Creative => "creative",
            ConfigCat::Workflows => "workflows",
            ConfigCat::Characters => "characters",
            ConfigCat::Styles => "styles",
            ConfigCat::Effects => "effects",
            ConfigCat::Layout => "layout",
            ConfigCat::Models => "models",
            ConfigCat::Providers => "providers",
            ConfigCat::Cost => "cost",
            ConfigCat::Devices => "devices",
            ConfigCat::Desktop => "desktop",
            ConfigCat::Review => "review",
            ConfigCat::Agent => "agent",
            ConfigCat::Update => "update",
            ConfigCat::Diagnostics => "diagnostics",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ConfigCat::Creative => "项目设定",
            ConfigCat::Workflows => "工作流",
            ConfigCat::Characters => "角色卡",
            ConfigCat::Styles => "风格卡",
            ConfigCat::Effects => "特效模板",
            ConfigCat::Layout => "布局",
            ConfigCat::Models => "模型",
            ConfigCat::Providers => "供应商",
            ConfigCat::Cost => "用量与账单",
            ConfigCat::Devices => "设备配对",
            ConfigCat::Desktop => "桌面",
            ConfigCat::Review => "审阅",
            ConfigCat::Agent => "Agent",
            ConfigCat::Update => "更新",
            ConfigCat::Diagnostics => "诊断",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            ConfigCat::Creative => "画风 / 人物 / 场景 / 约束",
            ConfigCat::Workflows => "DAG、运行记录",
            ConfigCat::Characters => "人物一致性",
            ConfigCat::Styles => "全局 / 工程风格库",
            ConfigCat::Effects => "转场 / 强调 / 文字",
            ConfigCat::Layout => "组件大小 / 位置 / 密度",
            ConfigCat::Models => "本机模型 / ComfyUI",
            ConfigCat::Providers => "云端模型 / 密钥状态",
            ConfigCat::Cost => "花费 / 对账",
            ConfigCat::Devices => "手机 / 公网",
            ConfigCat::Desktop => "关窗行为 / 后台服务",
            ConfigCat::Review => "手动导入 / 自动通过",
            ConfigCat::Agent => "发送方式 / 工具确认",
            ConfigCat::Update => "检查 / 安装",
            ConfigCat::Diagnostics => "计数 / 健康检查",
        }
    }

    pub fn group(self) -> &'static str {
        match self {
            ConfigCat::Creative
            | ConfigCat::Workflows
            | ConfigCat::Characters
            | ConfigCat::Styles
            | ConfigCat::Effects => "制作",
            ConfigCat::Layout => "系统",
            ConfigCat::Models | ConfigCat::Providers => "模型",
            _ => "系统",
        }
    }

    pub fn needs_project(self) -> bool {
        matches!(self, ConfigCat::Creative)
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
    ("rework", "修改"),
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

#[derive(Clone, Debug, PartialEq)]
pub struct LayoutPrefs {
    pub sidebar_width: f32,
    pub agent_width: f32,
    pub topbar_height: f32,
    pub statusbar_height: f32,
    pub main_width_pct: u32,
    pub main_align: String,
    pub agent_position: String,
    pub main_padding: f32,
    pub main_gap: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourcePickerTarget {
    CreativeStyle,
    CreativeCharacters,
    CharacterThumbnail,
    CharacterTurnaround(usize),
    StyleThumbnail,
}

impl ResourcePickerTarget {
    pub fn is_multiple(self) -> bool {
        matches!(self, Self::CreativeCharacters)
    }

    pub fn uses_project_images(self) -> bool {
        matches!(
            self,
            Self::CharacterThumbnail | Self::CharacterTurnaround(_) | Self::StyleThumbnail
        )
    }
}

impl Default for LayoutPrefs {
    fn default() -> Self {
        Self {
            sidebar_width: 236.0,
            agent_width: 312.0,
            topbar_height: 54.0,
            statusbar_height: 27.0,
            main_width_pct: 100,
            main_align: "start".into(),
            agent_position: "right".into(),
            main_padding: 12.0,
            main_gap: 8.0,
        }
    }
}

impl LayoutPrefs {
    pub fn from_desktop_config(value: Option<&Value>) -> Self {
        let mut layout = Self::default();
        let Some(raw) = value.and_then(|value| value.get("layout")) else {
            return layout;
        };
        if let Some(number) = raw.get("sidebar_width").and_then(Value::as_f64) {
            layout.sidebar_width = number as f32;
        }
        if let Some(number) = raw.get("agent_width").and_then(Value::as_f64) {
            layout.agent_width = number as f32;
        }
        if let Some(number) = raw.get("topbar_height").and_then(Value::as_f64) {
            layout.topbar_height = number as f32;
        }
        if let Some(number) = raw.get("statusbar_height").and_then(Value::as_f64) {
            layout.statusbar_height = number as f32;
        }
        if let Some(number) = raw.get("main_width_pct").and_then(Value::as_u64) {
            layout.main_width_pct = number as u32;
        }
        if let Some(align) = raw.get("main_align").and_then(Value::as_str) {
            layout.main_align = align.to_string();
        }
        if let Some(position) = raw.get("agent_position").and_then(Value::as_str) {
            layout.agent_position = position.to_string();
        }
        if let Some(number) = raw.get("main_padding").and_then(Value::as_f64) {
            layout.main_padding = number as f32;
        }
        if let Some(number) = raw.get("main_gap").and_then(Value::as_f64) {
            layout.main_gap = number as f32;
        }
        layout.clamp();
        layout
    }

    pub fn clamp(&mut self) {
        self.sidebar_width = self.sidebar_width.clamp(180.0, 360.0).round();
        self.agent_width = self.agent_width.clamp(260.0, 520.0).round();
        self.topbar_height = self.topbar_height.clamp(44.0, 72.0).round();
        self.statusbar_height = self.statusbar_height.clamp(22.0, 40.0).round();
        self.main_width_pct = self.main_width_pct.clamp(60, 100);
        if !matches!(self.main_align.as_str(), "start" | "center" | "end") {
            self.main_align = "start".into();
        }
        if !matches!(self.agent_position.as_str(), "left" | "right") {
            self.agent_position = "right".into();
        }
        self.main_padding = self.main_padding.clamp(4.0, 28.0).round();
        self.main_gap = self.main_gap.clamp(4.0, 24.0).round();
    }

    pub fn to_value(&self) -> Value {
        json!({
            "sidebar_width": self.sidebar_width,
            "agent_width": self.agent_width,
            "topbar_height": self.topbar_height,
            "statusbar_height": self.statusbar_height,
            "main_width_pct": self.main_width_pct,
            "main_align": self.main_align,
            "agent_position": self.agent_position,
            "main_padding": self.main_padding,
            "main_gap": self.main_gap,
        })
    }
}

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
pub const EFFECT_RENDERERS: [(&str, &str); 4] = [
    ("fade", "淡入淡出"),
    ("whip_pan", "甩镜"),
    ("freeze_zoom", "定格推近"),
    ("title_pop", "标题弹入"),
];

pub const CREATIVE_FIELDS: &[(&str, &str, bool)] = &[
    ("genre", "题材/类型", false),
    ("logline", "一句话故事", true),
    ("visual_style", "自定义画风", true),
    ("aspect_ratio", "默认画幅", false),
    ("premise", "故事前提", true),
    ("theme", "核心主题", false),
    ("tone", "情绪基调", false),
    ("audience", "目标受众", false),
    ("era", "时代", false),
    ("region", "地域与文化", false),
    ("world_rules", "世界观规则", true),
    ("color_palette", "色彩基调", false),
    ("lighting", "光线氛围", false),
    ("camera_language", "镜头语言", false),
    ("composition", "构图偏好", false),
    ("texture", "材质质感", false),
    ("pacing", "叙事节奏", false),
    ("target_duration", "目标时长", false),
    ("language", "台词语言", false),
    ("structure", "叙事结构", false),
    ("mood_curve", "情绪曲线", false),
    ("conflict", "核心冲突", true),
    ("cast", "额外人物与关系", true),
    ("props", "关键道具", false),
    ("costume", "服装造型", false),
    ("sound", "声音与配乐", false),
    ("dialogue_style", "台词风格", false),
    ("references", "参考作品/视觉参考", true),
    ("constraints", "必须遵守", true),
    ("negative", "避免/禁止", true),
    ("notes", "补充说明", true),
];

pub const CREATIVE_PRESETS: &[(&str, &[&str])] = &[
    (
        "aspect_ratio",
        &["16:9", "9:16", "1:1", "4:3", "3:4", "21:9"],
    ),
    ("language", &["中文", "English", "中英混排", "粤语", "方言"]),
    (
        "tone",
        &[
            "冷峻",
            "悬疑",
            "温暖",
            "热血",
            "轻松幽默",
            "治愈",
            "史诗",
            "荒诞",
        ],
    ),
    ("audience", &["全年龄", "儿童", "青少年", "青年", "成人向"]),
    (
        "era",
        &["现代", "近未来", "赛博未来", "民国", "近现代", "架空古代"],
    ),
    ("pacing", &["快节奏", "中节奏", "慢燃", "每 6 秒一个钩子"]),
    ("structure", &["三幕式", "单元剧", "双线", "倒叙", "环形"]),
    (
        "target_duration",
        &["15 秒", "30 秒", "60 秒", "3 分钟", "5 分钟"],
    ),
    (
        "color_palette",
        &[
            "冷蓝青橙",
            "低饱和电影感",
            "高对比霓虹",
            "暖金复古",
            "黑白灰",
        ],
    ),
    (
        "lighting",
        &["自然光", "侧逆光", "霓虹", "低调高反差", "柔和漫射"],
    ),
    (
        "camera_language",
        &[
            "固定机位",
            "手持跟拍",
            "长镜头",
            "低机位仰拍",
            "高机位俯拍",
            "浅景深特写",
        ],
    ),
    (
        "composition",
        &["三分法", "中心构图", "对称构图", "框中框", "留白"],
    ),
    (
        "texture",
        &["写实", "胶片颗粒", "湿润反光", "磨砂金属", "手绘质感"],
    ),
    (
        "sound",
        &["电影配乐", "环境声", "低频氛围", "轻快节奏", "静默留白"],
    ),
    (
        "dialogue_style",
        &["短句克制", "自然口语", "文学化", "冷幽默", "热血直白"],
    ),
];

pub fn creative_field_presets(key: &str) -> &'static [&'static str] {
    CREATIVE_PRESETS
        .iter()
        .find_map(|(field, presets)| (*field == key).then_some(*presets))
        .unwrap_or(&[])
}

pub fn creative_field_default(key: &str) -> Option<&'static str> {
    match key {
        "aspect_ratio" => Some("16:9"),
        "language" => Some("中文"),
        _ => None,
    }
}

pub const EPISODE_STATUSES: [(&str, &str); 3] = [
    ("planned", "规划中"),
    ("active", "制作中"),
    ("done", "已完成"),
];

#[derive(Clone, Debug, Default)]
pub struct PhotoFetch {
    pub asset_id: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct ThumbFetch {
    pub key: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub struct VideoFetch {
    pub asset_id: String,
    pub prepared: PreparedVideo,
}

#[derive(Clone, Debug)]
pub struct ReviewGenerationSource {
    pub asset_id: String,
    pub input: Option<Value>,
    pub labels: Vec<AssetLabel>,
    pub first_seed: Option<String>,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetDragPayload {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct AgentRunStep {
    pub step: u32,
    pub kind: String,
    pub tool: Option<String>,
    pub arguments: Option<serde_json::Value>,
    pub status: String,
    pub round: Option<u32>,
    pub elapsed_ms: Option<u64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct AgentRunTrace {
    pub active: bool,
    pub ok: Option<bool>,
    pub cancelled: bool,
    pub steps: Vec<AgentRunStep>,
    pub started_at_ms: i64,
    pub final_elapsed_ms: Option<u64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct AgentPendingUser {
    pub session_id: String,
    pub content: String,
    pub created_at: i64,
}

impl AgentRunTrace {
    pub fn elapsed_ms(&self) -> u64 {
        self.final_elapsed_ms
            .unwrap_or_else(|| (epoch_ms().saturating_sub(self.started_at_ms)).max(0) as u64)
    }
}

pub struct State {
    pub client: Client,
    pub live: bool,
    pub service_booting: bool,
    pub service_error: Option<String>,
    service_boot_rx: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    service_waker: Option<Waker>,
    pub window_placement: Option<WindowPlacement>,
    pub(crate) window_placement_flush_at: Option<f64>,
    pub tab: Tab,
    pub project_id: Option<String>,
    pub health: Option<Health>,
    pub projects: Vec<Project>,
    pub assets: Vec<Asset>,
    pub review_summary: ReviewSummary,
    pub branches: Vec<Branch>,
    pub timeline: Option<TimelineResponse>,
    pub jobs: Vec<Job>,
    pub episodes: Vec<Episode>,
    pub thumbnails: HashMap<String, Pixels>,
    pub thumb_requested: HashSet<String>,
    pub thumb_failed: HashSet<String>,
    pub thumb_current: Option<String>,
    pub thumb_loader: Latest<Result<ThumbFetch, String>>,
    pub thumb_next_at: Option<f64>,
    pub blockout: Option<BlockoutResponse>,
    pub packs: Vec<Pack>,
    pub exports: Vec<Export>,
    pub export_check: Option<ExportCheck>,
    pub sources: Option<SourcesResponse>,
    pub platforms: Vec<Platform>,
    pub platform_verified: bool,
    pub platform_config_source: String,
    pub platform_id: Option<String>,
    pub platform_login_watch: Option<(String, String)>,
    pub platform_login_polling: bool,
    pub platform_login_next_at: f64,
    platform_login_retries: u8,
    pub platform_login_message: Option<String>,
    pub platform_works: Option<PlatformWorks>,
    pub platform_publishes: Vec<PublishRecord>,
    pub providers: Option<ProviderStatusResponse>,
    pub provider_catalog: Option<ProviderCatalogResponse>,
    pub provider_models_open: HashSet<String>,
    pub models: Option<ModelsResponse>,
    pub diagnostics: Option<Diagnostics>,
    pub diagnostics_loading: bool,
    pub diagnostics_error: Option<String>,
    pub diagnostics_logs: Option<DiagnosticsLogsResponse>,
    pub diagnostics_logs_loading: bool,
    pub diagnostics_logs_error: Option<String>,
    pub diagnostics_log_level: usize,
    pub log_upload_settings: Option<LogUploadSettings>,
    pub log_upload_url: TextEdit,
    pub log_upload_token: TextEdit,
    pub log_upload_note: TextEdit,
    pub log_upload_message: Option<String>,
    pub log_upload_loaded: bool,
    pub agent_tools: Vec<AgentTool>,
    pub agent_approval: Option<serde_json::Value>,
    pub mobile_agent_open: bool,
    pub mobile_sidebar_open: bool,
    pub desktop_config: Option<serde_json::Value>,
    pub review_auto_approve: bool,
    pub review_auto_check: bool,
    pub layout: LayoutPrefs,
    pub layout_drag_base: Option<LayoutPrefs>,
    pub layout_dirty: bool,
    pub layout_message: Option<String>,
    pub usage: Option<UsageSummary>,
    pub budget: Option<serde_json::Value>,
    pub devices: Vec<serde_json::Value>,
    pub p2p: Option<serde_json::Value>,
    pub pairing_code: Option<PairingCode>,
    pub pairing_message: Option<String>,
    pub update: Option<serde_json::Value>,
    pub mobile_client: bool,
    pub mobile_version: String,
    pub styles: Vec<serde_json::Value>,
    pub global_styles: Vec<serde_json::Value>,
    pub effects: Vec<serde_json::Value>,
    pub global_effects: Vec<serde_json::Value>,
    pub workflows: Vec<Workflow>,
    pub global_workflows: Vec<Workflow>,
    pub workflow_runs: Vec<WorkflowRun>,
    pub characters: Vec<CharacterCard>,
    pub global_characters: Vec<CharacterCard>,
    pub library_global: bool,
    pub character_selected: Option<String>,
    pub character_editor_open: bool,
    pub character_name: TextEdit,
    pub character_appearance: TextEdit,
    pub character_wardrobe: TextEdit,
    pub character_consistency: TextEdit,
    pub character_negative: TextEdit,
    pub character_refs: Vec<String>,
    pub character_turnaround: Vec<String>,
    pub character_thumbnail: Option<String>,
    pub character_message: Option<String>,
    pub style_selected: Option<String>,
    pub style_family_open: HashSet<String>,
    pub style_base: Option<serde_json::Value>,
    pub style_name: TextEdit,
    pub style_en: TextEdit,
    pub style_family: String,
    pub style_summary: TextEdit,
    pub style_image_prompt: TextEdit,
    pub style_video_prompt: TextEdit,
    pub style_negative: TextEdit,
    pub style_use_for: TextEdit,
    pub style_aspect: TextEdit,
    pub style_texture: TextEdit,
    pub style_text_policy: TextEdit,
    pub style_checks: TextEdit,
    pub style_palette_bg: TextEdit,
    pub style_palette_ink: TextEdit,
    pub style_palette_accent: TextEdit,
    pub style_palette_extra: TextEdit,
    pub style_palette_grade: TextEdit,
    pub style_font_title: TextEdit,
    pub style_font_body: TextEdit,
    pub style_font_mono: TextEdit,
    pub style_motion_bpm: TextEdit,
    pub style_motion_cut_frames: TextEdit,
    pub style_motion_easing: TextEdit,
    pub style_motion_camera: TextEdit,
    pub style_motion_transition: TextEdit,
    pub style_thumbnail: Option<String>,
    pub style_image_models: Vec<String>,
    pub style_video_models: Vec<String>,
    pub style_message: Option<String>,
    pub style_editor_open: bool,
    pub effect_selected: Option<String>,
    pub effect_base: Option<serde_json::Value>,
    pub effect_name: TextEdit,
    pub effect_category: TextEdit,
    pub effect_summary: TextEdit,
    pub effect_renderer: TextEdit,
    pub effect_tags: TextEdit,
    pub effect_params: TextEdit,
    pub effect_editor_open: bool,
    pub effect_message: Option<String>,
    pub creative_editor_open: bool,
    pub creative_fields: HashMap<String, TextEdit>,
    pub creative_keywords: TextEdit,
    pub creative_scenes: TextEdit,
    pub creative_style_id: Option<String>,
    pub creative_character_ids: Vec<String>,
    pub creative_message: Option<String>,
    pub resource_picker: Option<ResourcePickerTarget>,
    pub resource_picker_selected: Vec<String>,
    pub resource_picker_query: TextEdit,
    pub workflow_editor_open: bool,
    pub agent_sessions: Vec<AgentSession>,
    pub agent_session_id: Option<String>,
    pub agent_sessions_open: bool,
    pub agent_detail: Option<AgentSessionDetail>,
    pub cost_pending: Option<CostAsk>,
    pub cost_confirmation_enabled: bool,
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
    pub review_picked: Vec<String>,
    pub review_detail_id: Option<String>,
    pub review_rework_ids: Vec<String>,
    pub review_rework_note: TextEdit,
    pub review_rework_fields: HashMap<String, TextEdit>,
    pub review_rework_extra: TextEdit,
    pub review_rework_picker: Option<String>,
    pub review_preview_id: Option<String>,
    pub review_preview_doc: Option<PhotoDoc>,
    pub review_preview_requested: Option<String>,
    pub review_preview_loading: bool,
    pub review_preview_error: Option<String>,
    pub review_video: Option<VideoPreview>,
    pub review_video_requested: Option<String>,
    pub job_filter: usize,
    pub job_selected: Option<String>,
    pub job_kind: usize,
    pub job_prompt: TextEdit,
    pub job_width: TextEdit,
    pub job_height: TextEdit,
    pub job_count: TextEdit,
    pub job_duration_s: TextEdit,
    pub job_fps: TextEdit,
    pub job_seed: TextEdit,
    pub job_ai_refine: bool,
    pub job_ai_refine_rounds: u32,
    pub job_first_frame_id: Option<String>,
    pub job_last_frame_id: Option<String>,
    pub job_base_asset_id: Option<String>,
    pub job_retry_open: bool,
    pub job_retry_original: Option<Value>,
    pub job_retry_fields: HashMap<String, TextEdit>,
    pub job_retry_picker: Option<String>,
    pub retrying_job_id: Option<String>,
    pub episode_editor_open: bool,
    pub episode_selected: Option<String>,
    pub episode_number: TextEdit,
    pub episode_title: TextEdit,
    pub episode_summary: TextEdit,
    pub episode_status: usize,
    pub episode_message: Option<String>,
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
    pub export_message: Option<String>,
    pub config_cat: ConfigCat,
    pub agent_approval_mode: String,
    pub agent_approval_picked: Vec<String>,
    pub agent_approval_filter: TextEdit,
    pub agent_approval_dirty: bool,
    pub agent_input: TextEdit,
    pub agent_collapsed: bool,
    pub agent_run: Option<AgentRunTrace>,
    pub agent_run_expanded: bool,
    pub agent_tool_expanded: HashSet<String>,
    pub agent_tool_detail_expanded: HashSet<String>,
    pub agent_pending_user: Option<AgentPendingUser>,
    pub agent_user_ask: Option<AgentUserAsk>,
    pub agent_code_results: HashMap<String, AgentCodeResult>,
    pub agent_code_pending: Option<String>,
    pub agent_pending_content: Option<String>,
    pub agent_ask_selected: HashSet<String>,
    pub agent_ask_submitting: bool,
    pub agent_auto_send: bool,
    pub agent_cancelling: bool,
    pub agent_drag_over: bool,
    pub file_drop_over: bool,
    pub agent_live_rx: Option<std::sync::mpsc::Receiver<AgentLiveEvent>>,
    optimistic_rollback: Option<OptimisticRollback>,
    optimistic_quiet: bool,
    optimistic_temp_id: Option<String>,
    optimistic_seq: u64,
    pub project_menu_open: bool,
    pub delete_confirm: Option<String>,
    pub loading: bool,
    pub action_pending: bool,
    pub agent_sending: bool,
    pub update_checking: bool,
    /// 各目标当前正在下载/校验并准备启动安装器；桌面端和移动端互相独立，可同时进行。
    pub update_applying_targets: HashSet<String>,
    /// 安装器已经启动、正在等待系统完成安装的目标；请求结束后也不能退回下载按钮。
    pub update_installing_targets: HashSet<String>,
    pub toast: Option<String>,
    pub global_toasts: Vec<GlobalToast>,
    toast_seq: u64,
    jobs_seen: HashMap<String, String>,
    jobs_context: Option<String>,
    pending_notification: Option<NotificationTarget>,
    pub action_error: Option<String>,
    pub refresh: Latest<Result<Snapshot, String>>,
    /// 诊断页独立的诊断主体/日志加载通道，不依赖整份页面快照完成。
    diagnostics_loader: Latest<Result<(Diagnostics, Option<LogUploadSettings>), String>>,
    diagnostics_logs_loader: Latest<Result<DiagnosticsLogsResponse, String>>,
    pub action_loader: Latest<Result<ActionResult, String>>,
    /// 桌面端/移动端更新各自独立的请求通道，一个在下载时另一个仍可点击。
    update_desktop_loader: Latest<Result<ActionResult, String>>,
    update_mobile_loader: Latest<Result<ActionResult, String>>,
    pub agent_ask_loader: Latest<Result<ActionResult, String>>,
    pub agent_cancel_loader: Latest<Result<ActionResult, String>>,
    pub platform_login_loader: Latest<Result<ActionResult, String>>,
    pub photo_loader: Latest<Result<PhotoFetch, String>>,
    pub review_preview_loader: Latest<Result<PhotoFetch, String>>,
    pub review_rework_loader: Latest<Result<ReviewGenerationSource, String>>,
    pub editor_video_loader: Latest<Result<VideoFetch, String>>,
    pub review_video_loader: Latest<Result<VideoFetch, String>>,
    next_refresh_at: f64,
    video_tick_at: f64,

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
    pub editor_video: Option<VideoPreview>,
    pub editor_video_asset_id: Option<String>,
    pub editor_video_requested: Option<String>,
    pub editor_video_seek_ms: Option<u64>,
    editor_video_autoplay: bool,
    pub editor_video_loading: bool,
    pub editor_video_error: Option<String>,

    // 原生编辑器：时间轴
    pub timeline_doc: Option<Value>,
    pub timeline_saved_doc: Option<Value>,
    pub timeline_dirty: bool,
    pub timeline_autosave_at: Option<f64>,
    pub timeline_save_submitted: Option<Value>,
    pub timeline_last_failed_save: Option<Value>,
    pub timeline_undo: Vec<Value>,
    pub timeline_redo: Vec<Value>,
    pub timeline_context: Option<(String, String)>,
    pub timeline_tool: TimelineTool,
    pub timeline_clipboard: Option<(String, Value)>,
    pub selected_clip_id: Option<String>,
    pub playhead_ms: i64,
    pub timeline_playhead_rect: Live<[f32; 4]>,
    pub timeline_clock_text: LiveText,
    timeline_playhead_layout: Cell<[f32; 3]>,
    timeline_scrub_pending: Option<i64>,
    timeline_scrub_due: Option<Instant>,
    timeline_scrub_active: bool,
    pub timeline_playing: bool,
    pub timeline_preview_gap: bool,
    timeline_preview_clip_id: Option<String>,
    timeline_play_last_tick: Option<f64>,
    pub timeline_zoom: f32,
    pub subtitle_input: TextEdit,
    pub timeline_message: Option<String>,
    pub timeline_drag: Option<TimelineDrag>,
    pub timeline_drag_over: bool,
    pub clip_text_edit: TextEdit,
    pub photo_last_point: Option<[f32; 2]>,
    pub photo_shape_start: Option<[f32; 2]>,

    // 原生编辑器：3D 白模
    pub blockout_scene: Option<Value>,
    pub blockout_saved_scene: Option<Value>,
    pub blockout_dirty: bool,
    pub blockout_selected: Option<String>,
    pub blockout_message: Option<String>,
    pub blockout_playing: bool,
    pub blockout_preview_ms: i64,
    pub blockout_selected_key: Option<usize>,
    pub blockout_follow_camera: bool,
    pub blockout_preview_camera: Option<Value>,
    blockout_last_tick: Option<f64>,

    // 原生编辑器：工作流 DAG
    pub workflow_id: Option<String>,
    pub workflow_loaded_id: Option<String>,
    pub workflow_new: bool,
    pub workflow_name: TextEdit,
    pub workflow_doc: Option<Value>,
    pub workflow_dirty: bool,
    pub workflow_selected_node: Option<String>,
    pub workflow_node_prompt: TextEdit,
    pub workflow_node_label: TextEdit,
    pub workflow_node_when: TextEdit,
    pub workflow_node_options: TextEdit,
    pub workflow_node_matrix: TextEdit,
    pub workflow_node_loop_var: TextEdit,
    pub workflow_node_loop_items: TextEdit,
    pub workflow_node_discuss_participants: TextEdit,
    pub workflow_node_discuss_rounds: TextEdit,
    pub workflow_node_discuss_synthesis: bool,
    pub workflow_node_pos_x: TextEdit,
    pub workflow_node_pos_y: TextEdit,
    pub workflow_input: TextEdit,
    pub workflow_message: Option<String>,
    pub workflow_layout: HashMap<String, (f32, f32)>,
    pub workflow_layout_workflow: Option<String>,
    pub workflow_drag: Option<(String, (f32, f32))>,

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
            service_booting: true,
            service_error: None,
            service_boot_rx: None,
            service_waker: None,
            window_placement: None,
            window_placement_flush_at: None,
            tab: Tab::Editor,
            project_id: None,
            health: None,
            projects: Vec::new(),
            assets: Vec::new(),
            review_summary: ReviewSummary::default(),
            branches: Vec::new(),
            timeline: None,
            jobs: Vec::new(),
            episodes: Vec::new(),
            thumbnails: HashMap::new(),
            thumb_requested: HashSet::new(),
            thumb_failed: HashSet::new(),
            thumb_current: None,
            thumb_loader: Latest::default(),
            thumb_next_at: None,
            blockout: None,
            packs: Vec::new(),
            exports: Vec::new(),
            export_check: None,
            sources: None,
            platforms: Vec::new(),
            platform_verified: false,
            platform_config_source: String::new(),
            platform_id: None,
            platform_login_watch: None,
            platform_login_polling: false,
            platform_login_next_at: f64::INFINITY,
            platform_login_retries: 0,
            platform_login_message: None,
            platform_works: None,
            platform_publishes: Vec::new(),
            providers: None,
            provider_catalog: None,
            provider_models_open: HashSet::new(),
            models: None,
            diagnostics: None,
            diagnostics_loading: false,
            diagnostics_error: None,
            diagnostics_logs: None,
            diagnostics_logs_loading: false,
            diagnostics_logs_error: None,
            diagnostics_log_level: 0,
            log_upload_settings: None,
            log_upload_url: TextEdit::default(),
            log_upload_token: TextEdit::default(),
            log_upload_note: TextEdit::default(),
            log_upload_message: None,
            log_upload_loaded: false,
            agent_tools: Vec::new(),
            agent_approval: None,
            mobile_agent_open: false,
            mobile_sidebar_open: false,
            desktop_config: None,
            review_auto_approve: false,
            review_auto_check: false,
            layout: LayoutPrefs::default(),
            layout_drag_base: None,
            layout_dirty: false,
            layout_message: None,
            usage: None,
            budget: None,
            devices: Vec::new(),
            p2p: None,
            pairing_code: None,
            pairing_message: None,
            update: None,
            mobile_client: cfg!(target_os = "android"),
            mobile_version: env!("SDW_APP_VERSION").to_string(),
            styles: Vec::new(),
            global_styles: Vec::new(),
            effects: Vec::new(),
            global_effects: Vec::new(),
            workflows: Vec::new(),
            global_workflows: Vec::new(),
            workflow_runs: Vec::new(),
            characters: Vec::new(),
            global_characters: Vec::new(),
            library_global: false,
            character_selected: None,
            character_editor_open: false,
            character_name: TextEdit::default(),
            character_appearance: TextEdit::default(),
            character_wardrobe: TextEdit::default(),
            character_consistency: TextEdit::default(),
            character_negative: TextEdit::default(),
            character_refs: Vec::new(),
            character_turnaround: vec![String::new(), String::new(), String::new()],
            character_thumbnail: None,
            character_message: None,
            style_selected: None,
            style_family_open: STYLE_FAMILIES
                .iter()
                .map(|(code, _)| (*code).to_string())
                .collect(),
            style_base: None,
            style_name: TextEdit::default(),
            style_en: TextEdit::default(),
            style_family: "graphic".into(),
            style_summary: TextEdit::default(),
            style_image_prompt: TextEdit::default(),
            style_video_prompt: TextEdit::default(),
            style_negative: TextEdit::default(),
            style_use_for: TextEdit::default(),
            style_aspect: TextEdit::default(),
            style_texture: TextEdit::default(),
            style_text_policy: TextEdit::default(),
            style_checks: TextEdit::default(),
            style_palette_bg: TextEdit::default(),
            style_palette_ink: TextEdit::default(),
            style_palette_accent: TextEdit::default(),
            style_palette_extra: TextEdit::default(),
            style_palette_grade: TextEdit::default(),
            style_font_title: TextEdit::default(),
            style_font_body: TextEdit::default(),
            style_font_mono: TextEdit::default(),
            style_motion_bpm: TextEdit::new("0"),
            style_motion_cut_frames: TextEdit::new("0"),
            style_motion_easing: TextEdit::default(),
            style_motion_camera: TextEdit::default(),
            style_motion_transition: TextEdit::default(),
            style_thumbnail: None,
            style_image_models: default_style_image_models("graphic"),
            style_video_models: default_style_video_models("graphic"),
            style_message: None,
            style_editor_open: false,
            effect_selected: None,
            effect_base: None,
            effect_name: TextEdit::default(),
            effect_category: TextEdit::default(),
            effect_summary: TextEdit::default(),
            effect_renderer: TextEdit::new("fade"),
            effect_tags: TextEdit::default(),
            effect_params: TextEdit::new("{}"),
            effect_editor_open: false,
            effect_message: None,
            creative_editor_open: false,
            creative_fields: HashMap::new(),
            creative_keywords: TextEdit::default(),
            creative_scenes: TextEdit::default(),
            creative_style_id: None,
            creative_character_ids: Vec::new(),
            creative_message: None,
            resource_picker: None,
            resource_picker_selected: Vec::new(),
            resource_picker_query: TextEdit::default(),
            workflow_editor_open: false,
            agent_sessions: Vec::new(),
            agent_session_id: None,
            agent_sessions_open: false,
            agent_detail: None,
            cost_pending: None,
            cost_confirmation_enabled: true,
            errors: Vec::new(),
            create_name: TextEdit::default(),
            create_root: TextEdit::new(""),
            asset_query: TextEdit::default(),
            asset_kind: 0,
            asset_review: 0,
            asset_quality: 0,
            selected_asset_id: None,
            review_filter: 1,
            review_query: TextEdit::default(),
            review_picked: Vec::new(),
            review_detail_id: None,
            review_rework_ids: Vec::new(),
            review_rework_note: TextEdit::default(),
            review_rework_fields: HashMap::new(),
            review_rework_extra: TextEdit::default(),
            review_rework_picker: None,
            review_preview_id: None,
            review_preview_doc: None,
            review_preview_requested: None,
            review_preview_loading: false,
            review_preview_error: None,
            review_video: None,
            review_video_requested: None,
            job_filter: 0,
            job_selected: None,
            job_kind: 0,
            job_prompt: TextEdit::default(),
            job_width: TextEdit::new("1024"),
            job_height: TextEdit::new("1024"),
            job_count: TextEdit::new("1"),
            job_duration_s: TextEdit::new("6"),
            job_fps: TextEdit::new("24"),
            job_seed: TextEdit::default(),
            job_ai_refine: true,
            job_ai_refine_rounds: 2,
            job_first_frame_id: None,
            job_last_frame_id: None,
            job_base_asset_id: None,
            job_retry_open: false,
            job_retry_original: None,
            job_retry_fields: HashMap::new(),
            job_retry_picker: None,
            retrying_job_id: None,
            episode_editor_open: false,
            episode_selected: None,
            episode_number: TextEdit::default(),
            episode_title: TextEdit::default(),
            episode_summary: TextEdit::default(),
            episode_status: 0,
            episode_message: None,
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
            export_message: None,
            config_cat: ConfigCat::Models,
            agent_approval_mode: "none".into(),
            agent_approval_picked: Vec::new(),
            agent_approval_filter: TextEdit::default(),
            agent_approval_dirty: false,
            agent_input: TextEdit::default(),
            agent_collapsed: false,
            agent_run: None,
            agent_run_expanded: false,
            agent_tool_expanded: HashSet::new(),
            agent_tool_detail_expanded: HashSet::new(),
            agent_pending_user: None,
            agent_user_ask: None,
            agent_code_results: HashMap::new(),
            agent_code_pending: None,
            agent_pending_content: None,
            agent_ask_selected: HashSet::new(),
            agent_ask_submitting: false,
            agent_auto_send: false,
            agent_cancelling: false,
            agent_drag_over: false,
            file_drop_over: false,
            agent_live_rx: None,
            optimistic_rollback: None,
            optimistic_quiet: false,
            optimistic_temp_id: None,
            optimistic_seq: 0,
            project_menu_open: false,
            delete_confirm: None,
            loading: false,
            action_pending: false,
            agent_sending: false,
            update_checking: false,
            update_applying_targets: HashSet::new(),
            update_installing_targets: HashSet::new(),
            toast: None,
            global_toasts: Vec::new(),
            toast_seq: 0,
            jobs_seen: HashMap::new(),
            jobs_context: None,
            pending_notification: None,
            action_error: None,
            refresh: Latest::default(),
            diagnostics_loader: Latest::default(),
            diagnostics_logs_loader: Latest::default(),
            action_loader: Latest::default(),
            update_desktop_loader: Latest::default(),
            update_mobile_loader: Latest::default(),
            agent_ask_loader: Latest::default(),
            agent_cancel_loader: Latest::default(),
            platform_login_loader: Latest::default(),
            photo_loader: Latest::default(),
            review_preview_loader: Latest::default(),
            review_rework_loader: Latest::default(),
            editor_video_loader: Latest::default(),
            review_video_loader: Latest::default(),
            next_refresh_at: f64::INFINITY,
            video_tick_at: f64::INFINITY,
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
            editor_video: None,
            editor_video_asset_id: None,
            editor_video_requested: None,
            editor_video_seek_ms: None,
            editor_video_autoplay: false,
            editor_video_loading: false,
            editor_video_error: None,
            timeline_doc: None,
            timeline_saved_doc: None,
            timeline_dirty: false,
            timeline_autosave_at: None,
            timeline_save_submitted: None,
            timeline_last_failed_save: None,
            timeline_undo: Vec::new(),
            timeline_redo: Vec::new(),
            timeline_context: None,
            timeline_tool: TimelineTool::Select,
            timeline_clipboard: None,
            selected_clip_id: None,
            playhead_ms: 0,
            timeline_playhead_rect: Live::new([8.0, 0.0, 1.5, 60.0]),
            timeline_clock_text: LiveText::new("00:00 / 00:00"),
            timeline_playhead_layout: Cell::new([56.0, 780.0, 60.0]),
            timeline_scrub_pending: None,
            timeline_scrub_due: None,
            timeline_scrub_active: false,
            timeline_playing: false,
            timeline_preview_gap: false,
            timeline_preview_clip_id: None,
            timeline_play_last_tick: None,
            timeline_zoom: 1.0,
            subtitle_input: TextEdit::default(),
            timeline_message: None,
            timeline_drag: None,
            timeline_drag_over: false,
            clip_text_edit: TextEdit::default(),
            photo_last_point: None,
            photo_shape_start: None,
            blockout_scene: None,
            blockout_saved_scene: None,
            blockout_dirty: false,
            blockout_selected: None,
            blockout_message: None,
            blockout_playing: false,
            blockout_preview_ms: 0,
            blockout_selected_key: None,
            blockout_follow_camera: false,
            blockout_preview_camera: None,
            blockout_last_tick: None,
            workflow_id: None,
            workflow_loaded_id: None,
            workflow_new: false,
            workflow_name: TextEdit::default(),
            workflow_doc: None,
            workflow_dirty: false,
            workflow_selected_node: None,
            workflow_node_prompt: TextEdit::default(),
            workflow_node_label: TextEdit::default(),
            workflow_node_when: TextEdit::default(),
            workflow_node_options: TextEdit::new("{}"),
            workflow_node_matrix: TextEdit::new("{}"),
            workflow_node_loop_var: TextEdit::default(),
            workflow_node_loop_items: TextEdit::default(),
            workflow_node_discuss_participants: TextEdit::default(),
            workflow_node_discuss_rounds: TextEdit::new("2"),
            workflow_node_discuss_synthesis: true,
            workflow_node_pos_x: TextEdit::default(),
            workflow_node_pos_y: TextEdit::default(),
            workflow_input: TextEdit::new("{}"),
            workflow_message: None,
            workflow_layout: HashMap::new(),
            workflow_layout_workflow: None,
            workflow_drag: None,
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

    pub fn with_service_waker(mut self, waker: Waker) -> Self {
        self.service_waker = Some(waker);
        self
    }

    pub(crate) fn timeline_preview_clip_id(&self) -> Option<&str> {
        self.timeline_preview_clip_id.as_deref()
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
        self.health.as_ref().is_some_and(|h| h.status == "ok")
    }

    pub fn waiting_for_first_snapshot(&self) -> bool {
        self.live
            && (self.service_booting
                || self.service_error.is_some()
                || (self.health.is_none() && self.action_error.is_none()))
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
                a.review_state == "approved"
                    && (kind == "all" || a.kind == kind)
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

    /// 同槽素材版本按创建时间升序排列；没有槽的历史素材视为自己的 V1。
    pub fn asset_versions(&self, asset_id: &str) -> Vec<&Asset> {
        let Some(asset) = self.assets.iter().find(|asset| asset.id == asset_id) else {
            return Vec::new();
        };
        let mut versions: Vec<&Asset> = match asset.slot_id.as_deref() {
            Some(slot_id) => self
                .assets
                .iter()
                .filter(|item| item.slot_id.as_deref() == Some(slot_id))
                .collect(),
            None => vec![asset],
        };
        versions.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        versions
    }

    pub fn latest_asset_version_id(&self, asset_id: &str) -> String {
        self.asset_versions(asset_id)
            .last()
            .map(|asset| asset.id.clone())
            .unwrap_or_else(|| asset_id.to_string())
    }

    pub fn open_review_detail(&mut self, asset_id: String) {
        self.review_detail_id = Some(self.latest_asset_version_id(&asset_id));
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
                        || site
                            .kinds
                            .iter()
                            .any(|k| k.to_lowercase().contains(&needle)))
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
            self.mobile_sidebar_open = false;
            return;
        }
        if self.tab == Tab::Blockout {
            self.stop_blockout_playback();
        }
        if tab != Tab::Editor {
            self.stop_timeline_playback();
            self.stop_editor_video();
        }
        if tab != Tab::Review {
            self.close_review_preview();
        }
        self.agent_sessions_open = false;
        self.mobile_agent_open = false;
        self.mobile_sidebar_open = false;
        self.tab = tab;
        self.action_error = None;
        self.toast = None;
        self.export_picked_init = false;
        self.start_refresh();
    }

    pub fn open_notification_click(&mut self, click: &rune_notify::Click) {
        let target = NotificationTarget {
            project_id: click.get("project_id").unwrap_or_default().to_string(),
            asset_id: click.get("asset_id").unwrap_or_default().to_string(),
            job_id: click.get("job_id").unwrap_or_default().to_string(),
        };
        if target.project_id.is_empty() && target.asset_id.is_empty() && target.job_id.is_empty() {
            return;
        }
        self.pending_notification = Some(target);
        self.apply_pending_notification();
    }

    pub fn open_notification_target(&mut self, target: NotificationTarget) {
        self.pending_notification = Some(target);
        self.apply_pending_notification();
    }

    fn apply_pending_notification(&mut self) {
        let Some(target) = self.pending_notification.clone() else {
            return;
        };
        if !target.project_id.is_empty()
            && self.project_id.as_deref() != Some(target.project_id.as_str())
        {
            self.select_project(target.project_id);
            return;
        }
        if !target.asset_id.is_empty() {
            if !self.assets.iter().any(|asset| asset.id == target.asset_id) {
                return;
            }
            if self.tab != Tab::Review {
                self.set_tab(Tab::Review);
            }
            self.review_filter = 0;
            self.selected_asset_id = Some(target.asset_id.clone());
            self.review_detail_id = Some(target.asset_id);
            self.pending_notification = None;
            return;
        }
        if !target.job_id.is_empty() && self.jobs.iter().any(|job| job.id == target.job_id) {
            if self.tab != Tab::Jobs {
                self.set_tab(Tab::Jobs);
            }
            self.job_selected = Some(target.job_id);
            self.job_retry_open = false;
            self.pending_notification = None;
        }
    }

    fn push_global_toast(
        &mut self,
        title: impl Into<String>,
        body: impl Into<String>,
        tone: ToastTone,
        target: Option<NotificationTarget>,
    ) {
        self.toast_seq = self.toast_seq.wrapping_add(1);
        self.global_toasts.push(GlobalToast {
            id: self.toast_seq,
            title: title.into(),
            body: body.into(),
            tone,
            target,
            created_at: Instant::now(),
        });
        if self.global_toasts.len() > GLOBAL_TOAST_LIMIT {
            let drop_count = self.global_toasts.len() - GLOBAL_TOAST_LIMIT;
            self.global_toasts.drain(0..drop_count);
        }
    }

    pub(crate) fn post_system_notification(notice: &TaskNotification) {
        #[cfg(any(windows, target_os = "android"))]
        {
            let mut notification =
                rune_notify::Notification::new(notice.id.clone(), notice.title.clone())
                    .body(notice.body.clone());
            if !notice.target.project_id.is_empty() {
                notification = notification.info("project_id", notice.target.project_id.clone());
            }
            if !notice.target.asset_id.is_empty() {
                notification = notification.info("asset_id", notice.target.asset_id.clone());
            }
            if !notice.target.job_id.is_empty() {
                notification = notification.info("job_id", notice.target.job_id.clone());
            }
            #[cfg(target_os = "android")]
            {
                // 任务创建只留在通知栏，真正完成/失败/审阅检查才响铃提醒。
                notification = notification
                    .sound(!matches!(notice.tone, ToastTone::Info))
                    .group("sdworkflow-tasks");
            }
            let _ = rune_notify::post(&notification);
        }
        #[cfg(not(any(windows, target_os = "android")))]
        {
            let _ = notice;
        }
    }

    fn notify_job_snapshot(&mut self, context_changed: bool) {
        let (next_seen, notices) =
            job_snapshot_notifications(&self.jobs_seen, &self.jobs, context_changed);
        self.jobs_seen = next_seen;
        for notice in notices {
            self.push_global_toast(
                notice.title.clone(),
                notice.body.clone(),
                notice.tone,
                Some(notice.target.clone()),
            );
            Self::post_system_notification(&notice);
        }
    }

    pub fn select_project(&mut self, id: String) {
        self.mobile_sidebar_open = false;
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
        self.stop_timeline_playback();
        self.stop_editor_video();
        self.close_review_preview();
        self.timeline_doc = None;
        self.timeline_saved_doc = None;
        self.timeline_dirty = false;
        self.timeline_autosave_at = None;
        self.timeline_save_submitted = None;
        self.timeline_last_failed_save = None;
        self.timeline_undo.clear();
        self.timeline_redo.clear();
        self.timeline_context = None;
        self.timeline_tool = TimelineTool::Select;
        self.timeline_clipboard = None;
        self.selected_clip_id = None;
        self.playhead_ms = 0;
        self.timeline_scrub_pending = None;
        self.timeline_scrub_due = None;
        self.timeline_scrub_active = false;
        self.publish_timeline_playhead_live();
        self.timeline_preview_gap = false;
        self.timeline_preview_clip_id = None;
        self.timeline_message = None;
        self.timeline_drag = None;
        self.timeline_drag_over = false;
        self.clip_text_edit = TextEdit::default();
        self.photo_last_point = None;
        self.photo_shape_start = None;
        self.workflow_drag = None;
        self.blockout_scene = None;
        self.blockout_saved_scene = None;
        self.blockout_dirty = false;
        self.blockout_selected = None;
        self.blockout_message = None;
        self.blockout_playing = false;
        self.blockout_preview_ms = 0;
        self.blockout_selected_key = None;
        self.blockout_follow_camera = false;
        self.blockout_preview_camera = None;
        self.blockout_last_tick = None;
        self.workflow_id = None;
        self.workflow_loaded_id = None;
        self.workflow_new = false;
        self.workflow_doc = None;
        self.workflow_dirty = false;
        self.workflow_selected_node = None;
        self.workflow_node_prompt = TextEdit::default();
        self.workflow_node_label = TextEdit::default();
        self.workflow_node_when = TextEdit::default();
        self.workflow_node_options = TextEdit::new("{}");
        self.workflow_node_matrix = TextEdit::new("{}");
        self.workflow_node_loop_var = TextEdit::default();
        self.workflow_node_loop_items = TextEdit::default();
        self.workflow_node_discuss_participants = TextEdit::default();
        self.workflow_node_discuss_rounds = TextEdit::new("2");
        self.workflow_node_discuss_synthesis = true;
        self.workflow_node_pos_x = TextEdit::default();
        self.workflow_node_pos_y = TextEdit::default();
        self.workflow_message = None;
        self.workflow_layout.clear();
        self.workflow_layout_workflow = None;
        self.photo_doc = None;
        self.photo_requested = None;
        self.photo_loading = false;
        self.photo_error = None;
        self.photo_message = None;
        self.photo_picked_color = None;
        self.review_preview_id = None;
        self.review_preview_doc = None;
        self.review_preview_requested = None;
        self.review_preview_loading = false;
        self.review_preview_error = None;
        self.review_rework_ids.clear();
        self.review_rework_note = TextEdit::default();
        self.review_rework_fields.clear();
        self.review_rework_extra = TextEdit::default();
        self.review_rework_picker = None;
        self.publish_asset_id = None;
        self.publish_cover_id = None;
        self.publish_title = TextEdit::default();
        self.publish_desc = TextEdit::default();
        self.publish_tags = TextEdit::default();
        self.publish_message = None;
        self.character_selected = None;
        self.character_editor_open = false;
        self.character_name = TextEdit::default();
        self.character_appearance = TextEdit::default();
        self.character_wardrobe = TextEdit::default();
        self.character_consistency = TextEdit::default();
        self.character_negative = TextEdit::default();
        self.character_refs.clear();
        self.character_turnaround = vec![String::new(), String::new(), String::new()];
        self.character_thumbnail = None;
        self.character_message = None;
        self.style_selected = None;
        self.style_base = None;
        self.style_name = TextEdit::default();
        self.style_en = TextEdit::default();
        self.style_family = "graphic".into();
        self.style_summary = TextEdit::default();
        self.style_image_prompt = TextEdit::default();
        self.style_video_prompt = TextEdit::default();
        self.style_negative = TextEdit::default();
        self.style_use_for = TextEdit::default();
        self.style_aspect = TextEdit::default();
        self.style_texture = TextEdit::default();
        self.style_text_policy = TextEdit::default();
        self.style_checks = TextEdit::default();
        self.style_palette_bg = TextEdit::default();
        self.style_palette_ink = TextEdit::default();
        self.style_palette_accent = TextEdit::default();
        self.style_palette_extra = TextEdit::default();
        self.style_palette_grade = TextEdit::default();
        self.style_font_title = TextEdit::default();
        self.style_font_body = TextEdit::default();
        self.style_font_mono = TextEdit::default();
        self.style_motion_bpm = TextEdit::new("0");
        self.style_motion_cut_frames = TextEdit::new("0");
        self.style_motion_easing = TextEdit::default();
        self.style_motion_camera = TextEdit::default();
        self.style_motion_transition = TextEdit::default();
        self.style_thumbnail = None;
        self.style_image_models = default_style_image_models("graphic");
        self.style_video_models = default_style_video_models("graphic");
        self.style_message = None;
        self.style_editor_open = false;
        self.effect_selected = None;
        self.effect_base = None;
        self.effect_name = TextEdit::default();
        self.effect_category = TextEdit::default();
        self.effect_summary = TextEdit::default();
        self.effect_renderer = TextEdit::new("fade");
        self.effect_tags = TextEdit::default();
        self.effect_params = TextEdit::new("{}");
        self.effect_editor_open = false;
        self.effect_message = None;
        self.creative_editor_open = false;
        self.creative_fields.clear();
        self.creative_keywords = TextEdit::default();
        self.creative_scenes = TextEdit::default();
        self.creative_style_id = None;
        self.creative_character_ids.clear();
        self.creative_message = None;
        self.resource_picker = None;
        self.resource_picker_selected.clear();
        self.resource_picker_query = TextEdit::default();
        self.workflow_editor_open = false;
        self.job_retry_open = false;
        self.job_retry_original = None;
        self.job_retry_fields.clear();
        self.job_retry_picker = None;
        self.job_first_frame_id = None;
        self.job_last_frame_id = None;
        self.job_base_asset_id = None;
        self.retrying_job_id = None;
        self.episode_selected = None;
        self.episode_number = TextEdit::default();
        self.episode_title = TextEdit::default();
        self.episode_summary = TextEdit::default();
        self.episode_status = 0;
        self.episode_message = None;
        self.agent_sessions.clear();
        self.agent_session_id = None;
        self.agent_sessions_open = false;
        self.agent_detail = None;
        self.agent_pending_user = None;
        self.agent_auto_send = false;
        self.agent_run = None;
        self.agent_run_expanded = false;
        self.agent_tool_expanded.clear();
        self.agent_tool_detail_expanded.clear();
        self.agent_input.replace_text("");
        self.adobe_dialog_open = false;
        self.adobe_document = None;
        self.adobe_error = None;
        self.layout_drag_base = None;
        self.adobe_import_result = None;
    }

    pub fn current_workflow(&self) -> Option<&Workflow> {
        self.workflow_id.as_ref().and_then(|id| {
            self.workflows
                .iter()
                .find(|w| &w.id == id)
                .or_else(|| self.global_workflows.iter().find(|w| &w.id == id))
        })
    }

    pub fn can_edit_workflow(&self) -> bool {
        self.current_workflow().is_some()
    }

    // ---------------------------------------------------------------- 原生编辑器辅助

    pub fn thumbnail(&self, key: &str) -> Option<&Pixels> {
        self.thumbnails.get(key)
    }

    pub fn style_frame_key(style_id: &str) -> String {
        format!("style:{style_id}")
    }

    pub fn character_thumbnail_key(character_id: &str) -> String {
        format!("character:{character_id}")
    }

    pub fn queue_next_thumbnail(&mut self) {
        if !self.live || self.thumb_current.is_some() || self.thumb_next_at.is_some() {
            return;
        }
        let mut candidates: Vec<(String, Option<String>)> = Vec::new();
        let mut seen = HashSet::new();
        if self.character_editor_open {
            for asset_id in self
                .character_thumbnail
                .iter()
                .chain(self.character_turnaround.iter())
                .filter(|id| !id.is_empty())
            {
                if seen.insert(asset_id.clone()) {
                    candidates.push((asset_id.clone(), None));
                }
            }
            if let Some(card) = self
                .character_selected
                .as_deref()
                .and_then(|id| self.find_character(id))
                .filter(|card| {
                    card.thumbnail_asset_id.is_none()
                        && card.turnaround_asset_ids.iter().all(String::is_empty)
                        && card.ref_asset_ids.is_empty()
                        && card.has_thumbnail
                })
            {
                let key = Self::character_thumbnail_key(&card.id);
                if seen.insert(key.clone()) {
                    candidates.push((key, Some(format!("character:{}", card.id))));
                }
            }
        }
        if self.style_editor_open
            && let Some(asset_id) = self.style_thumbnail.as_ref().filter(|id| !id.is_empty())
            && seen.insert(asset_id.clone())
        {
            candidates.push((asset_id.clone(), None));
        }
        if self
            .resource_picker
            .is_some_and(ResourcePickerTarget::uses_project_images)
        {
            for asset in self.assets.iter().filter(|asset| asset.kind == "image") {
                if seen.insert(asset.id.clone()) {
                    candidates.push((asset.id.clone(), None));
                }
            }
        }
        if matches!(self.tab, Tab::Review | Tab::Editor) {
            for asset in self
                .assets
                .iter()
                .filter(|asset| matches!(asset.kind.as_str(), "image" | "video"))
            {
                if seen.insert(asset.id.clone()) {
                    candidates.push((asset.id.clone(), None));
                }
            }
        }
        let cards_visible = self.character_editor_open
            || self.resource_picker == Some(ResourcePickerTarget::CreativeCharacters)
            || (self.tab == Tab::Config && self.config_cat == ConfigCat::Characters);
        if cards_visible {
            for card in self.characters.iter().chain(self.global_characters.iter()) {
                let asset_id = card
                    .thumbnail_asset_id
                    .clone()
                    .or_else(|| {
                        card.turnaround_asset_ids
                            .iter()
                            .find(|id| !id.is_empty())
                            .cloned()
                    })
                    .or_else(|| card.ref_asset_ids.first().cloned());
                if let Some(asset_id) = asset_id
                    && seen.insert(asset_id.clone())
                {
                    candidates.push((asset_id, None));
                } else if card.has_thumbnail {
                    let key = Self::character_thumbnail_key(&card.id);
                    if seen.insert(key.clone()) {
                        candidates.push((key, Some(format!("character:{}", card.id))));
                    }
                }
            }
        }
        let styles_visible = self.style_editor_open
            || self.resource_picker == Some(ResourcePickerTarget::CreativeStyle)
            || (self.tab == Tab::Config && self.config_cat == ConfigCat::Styles);
        if styles_visible {
            for card in self.styles.iter().chain(self.global_styles.iter()) {
                if let Some(asset_id) = card
                    .get("thumbnail_asset_id")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty())
                {
                    if seen.insert(asset_id.to_string()) {
                        candidates.push((asset_id.to_string(), None));
                    }
                    continue;
                }
                if card
                    .get("has_frame")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    && let Some(style_id) = card.get("id").and_then(Value::as_str)
                {
                    let key = Self::style_frame_key(style_id);
                    if seen.insert(key.clone()) {
                        candidates.push((key, Some(format!("style:{style_id}"))));
                    }
                }
            }
        }
        for (key, source) in candidates {
            if self.thumbnails.contains_key(&key)
                || self.thumb_requested.contains(&key)
                || self.thumb_failed.contains(&key)
            {
                continue;
            }
            self.thumb_requested.insert(key.clone());
            self.thumb_current = Some(key.clone());
            let client = self.client.clone();
            let request_key = key.clone();
            self.thumb_loader.request(key, move |_| {
                let bytes = match source.as_deref() {
                    Some(source) if source.starts_with("character:") => client
                        .fetch_character_thumbnail_bytes(source.trim_start_matches("character:"))?,
                    Some(source) if source.starts_with("style:") => {
                        client.fetch_style_frame_bytes(source.trim_start_matches("style:"))?
                    }
                    None => client.fetch_thumbnail_bytes(&request_key)?,
                    Some(_) => client.fetch_thumbnail_bytes(&request_key)?,
                };
                let (width, height, rgba) = crate::photo::decode_rgba(&bytes, 320)?;
                Ok(ThumbFetch {
                    key: request_key,
                    width,
                    height,
                    rgba,
                })
            });
            break;
        }
    }

    pub fn open_review_preview(&mut self, asset_id: String, title: String, psd_preview: bool) {
        let is_video = self
            .assets
            .iter()
            .any(|asset| asset.id == asset_id && asset.kind == "video");
        if self.review_preview_id.as_deref() == Some(asset_id.as_str()) {
            let ready = if is_video {
                self.review_preview_loading || self.review_video.is_some()
            } else {
                self.review_preview_loading
                    || self
                        .review_preview_doc
                        .as_ref()
                        .is_some_and(|doc| doc.asset_id == asset_id)
            };
            if ready {
                return;
            }
        }
        self.close_review_preview();
        self.review_preview_id = Some(asset_id.clone());
        self.review_preview_error = None;
        self.review_preview_doc = None;
        self.review_preview_loading = false;
        self.review_preview_requested = None;
        if is_video {
            let Some(asset) = self
                .assets
                .iter()
                .find(|asset| asset.id == asset_id)
                .cloned()
            else {
                return;
            };
            if !self.live {
                self.review_preview_error = Some("测试状态：视频预览未发送到服务".into());
                return;
            }
            self.review_video_requested = Some(asset.id.clone());
            self.review_preview_loading = true;
            let client = self.client.clone();
            let requested = asset.id.clone();
            let fetch_id = asset.id.clone();
            let rel_path = asset.rel_path.clone();
            self.review_video_loader.request(asset.id, move |_| {
                let bytes = client.fetch_asset_file_bytes(&fetch_id)?;
                let (_, ext) = video_mime_ext(&rel_path);
                let prepared = PreparedVideo::prepare(bytes, &ext)?;
                Ok(VideoFetch {
                    asset_id: requested,
                    prepared,
                })
            });
            return;
        }
        if !self.live {
            return;
        }
        self.review_preview_requested = Some(asset_id.clone());
        self.review_preview_loading = true;
        let client = self.client.clone();
        let requested = asset_id.clone();
        self.review_preview_loader.request(asset_id, move |id| {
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

    pub fn open_review_rework(&mut self, asset_id: String) {
        // 修改提交请求还在进行中（提交修改/优化参数）时忽略再次打开，
        // 避免关闭弹窗后的点击穿透或重复点击把同一修改界面重新弹出来。
        if self.action_pending {
            return;
        }
        self.review_rework_ids = vec![self.latest_asset_version_id(&asset_id)];
        self.review_rework_note = TextEdit::default();
        self.prepare_review_rework_fields();
        self.load_review_rework_generation();
        self.queue_next_thumbnail();
        self.toast = None;
    }

    pub fn select_review_rework_version(&mut self, asset_id: String) {
        if self.review_rework_ids.is_empty() {
            return;
        }
        self.review_rework_ids[0] = asset_id.clone();
        if self.review_detail_id.is_some() {
            self.review_detail_id = Some(asset_id);
        }
        self.prepare_review_rework_fields();
        self.load_review_rework_generation();
        self.queue_next_thumbnail();
    }

    pub fn open_review_batch_rework(&mut self) {
        if self.action_pending || self.review_picked.is_empty() {
            return;
        }
        self.review_rework_ids = self.review_picked.clone();
        self.review_rework_note = TextEdit::default();
        self.prepare_review_rework_fields();
        self.toast = None;
    }

    fn prepare_review_rework_fields(&mut self) {
        let kind = self.review_rework_kind();
        self.review_rework_fields = job_fields::rework_fields(kind)
            .into_iter()
            .map(|field| (field.path, TextEdit::default()))
            .collect();
        self.review_rework_extra = TextEdit::new("{}");
        self.review_rework_picker = None;
    }

    fn review_rework_kind(&self) -> &'static str {
        let kinds: HashSet<&str> = self
            .review_rework_ids
            .iter()
            .filter_map(|id| {
                self.assets
                    .iter()
                    .find(|asset| asset.id == *id)
                    .map(|asset| asset.kind.as_str())
            })
            .collect();
        if kinds.contains("video") {
            "video"
        } else if kinds.contains("image") {
            "image"
        } else if kinds.contains("audio") {
            "audio"
        } else if kinds.contains("text") {
            "text"
        } else {
            "other"
        }
    }

    fn load_review_rework_generation(&mut self) {
        if !self.live || self.review_rework_ids.len() != 1 {
            return;
        }
        let asset_id = self.review_rework_ids[0].clone();
        let first_asset_id = self
            .asset_versions(&asset_id)
            .first()
            .map(|asset| asset.id.clone())
            .unwrap_or_else(|| asset_id.clone());
        let kind = self.review_rework_kind().to_string();
        let client = self.client.clone();
        let requested_id = asset_id.clone();
        self.review_rework_loader.request(asset_id, move |_| {
            let labels = client.fetch_asset_labels(&requested_id)?;
            let input = labels
                .iter()
                .find(|label| label.key == "job_id" && label.removed_at.is_none())
                .and_then(|label| client.fetch_job(&label.value).ok())
                .map(|job| job.input);
            let first_seed = client
                .fetch_asset_labels(&first_asset_id)
                .ok()
                .and_then(|labels| {
                    let pairs: Vec<(String, String)> = labels
                        .into_iter()
                        .filter(|label| label.removed_at.is_none())
                        .map(|label| (label.key, label.value))
                        .collect();
                    let input = pairs
                        .iter()
                        .find(|(key, _)| key == "job_id")
                        .and_then(|(_, value)| client.fetch_job(value).ok())
                        .map(|job| job.input);
                    job_fields::rework_fields_from_generation(&kind, input.as_ref(), &pairs)
                        .into_iter()
                        .find(|field| field.path == "seed")
                        .map(|field| field.value)
                        .filter(|value| !value.is_empty())
                });
            Ok(ReviewGenerationSource {
                asset_id: requested_id,
                input,
                labels,
                first_seed,
            })
        });
    }

    fn apply_review_generation(&mut self, source: ReviewGenerationSource) {
        if self.review_rework_ids.len() != 1
            || self.review_rework_ids.first() != Some(&source.asset_id)
        {
            return;
        }
        let labels: Vec<(String, String)> = source
            .labels
            .into_iter()
            .filter(|label| label.removed_at.is_none())
            .map(|label| (label.key, label.value))
            .collect();
        let fields = job_fields::rework_fields_from_generation(
            self.review_rework_kind(),
            source.input.as_ref(),
            &labels,
        );
        if let Some(seed) = source.first_seed {
            let edit = self
                .review_rework_fields
                .entry("seed".into())
                .or_insert_with(|| TextEdit::new(""));
            if edit.text.is_empty() {
                edit.replace_text(seed);
            }
        }
        for field in fields {
            let edit = self
                .review_rework_fields
                .entry(field.path)
                .or_insert_with(|| TextEdit::new(""));
            if edit.text.is_empty() && !field.value.is_empty() {
                edit.replace_text(field.value);
            }
        }
        // 图片修改的底图必须是被修改的当前版本素材，不能用首版生成时记录的旧底图。
        if self.review_rework_kind() == "image" {
            self.review_rework_fields
                .entry("asset_id".into())
                .or_default()
                .replace_text(source.asset_id.clone());
        }
        let extra = job_fields::rework_extra_from_generation(source.input.as_ref(), &labels);
        if !extra.is_empty() && matches!(self.review_rework_extra.text.trim(), "" | "{}") {
            self.review_rework_extra = TextEdit::new(workflow::pretty_json(&Value::Object(extra)));
        }
    }

    pub fn close_review_rework(&mut self) {
        self.review_rework_ids.clear();
        self.review_rework_note = TextEdit::default();
        self.review_rework_fields.clear();
        self.review_rework_extra = TextEdit::default();
        self.review_rework_picker = None;
    }

    pub fn submit_review_rework(&mut self) {
        if self.action_pending || self.review_rework_ids.is_empty() {
            return;
        }
        let note = self.review_rework_note.text.trim().to_owned();
        let kind = self.review_rework_kind();
        let mut fields = job_fields::rework_fields(kind);
        for field in &mut fields {
            if let Some(edit) = self.review_rework_fields.get(&field.path) {
                field.value = edit.text.clone();
            }
        }
        let extra = match parse_json_object(&self.review_rework_extra.text, "扩展参数") {
            Ok(value) => value,
            Err(error) => {
                self.action_error = Some(error);
                return;
            }
        };
        let parameters = match job_fields::restore_optional_fields(&extra, &fields) {
            Ok(value) => value
                .as_object()
                .filter(|object| !object.is_empty())
                .cloned()
                .map(Value::Object),
            Err(error) => {
                self.action_error = Some(error);
                return;
            }
        };
        if matches!(kind, "image" | "video")
            && note.is_empty()
            && !parameters.as_ref().is_some_and(|parameters| {
                parameters
                    .get("prompt")
                    .and_then(Value::as_str)
                    .is_some_and(|prompt| !prompt.trim().is_empty())
                    || parameters
                        .get("prompt_request")
                        .is_some_and(|value| !value.is_null())
            })
        {
            self.action_error = Some("修改需要填写修改要求或提示词".into());
            return;
        }
        self.action_error = None;
        let ids = self.review_rework_ids.clone();
        if !self.live {
            self.close_review_rework();
        }
        if ids.len() == 1 {
            self.request_action(Action::ReviewAsset {
                asset_id: ids[0].clone(),
                action: "rework".into(),
                note,
                parameters,
            });
            return;
        }
        let project_id = self.project_id.clone();
        if !self.live {
            self.review_picked.clear();
        }
        self.request_action(Action::BatchReview {
            asset_ids: ids,
            action: "rework".into(),
            note,
            parameters,
            project_id,
        });
    }

    pub fn close_review_preview(&mut self) {
        self.review_video = None;
        self.review_preview_id = None;
        self.review_preview_requested = None;
        self.review_video_requested = None;
        self.review_preview_loading = false;
        self.review_preview_error = None;
    }

    pub fn toggle_review_video(&mut self) {
        if self
            .review_video
            .as_ref()
            .is_some_and(VideoPreview::is_failed)
        {
            if let Some(id) = self.review_preview_id.clone() {
                self.close_review_preview();
                self.open_review_preview(id, String::new(), false);
            }
            return;
        }
        if let Some(video) = &self.review_video {
            video.toggle();
            return;
        }
        let Some(id) = self.review_preview_id.clone() else {
            return;
        };
        if self
            .assets
            .iter()
            .any(|asset| asset.id == id && asset.kind == "video")
        {
            self.review_preview_error = None;
            self.open_review_preview(id, String::new(), false);
        }
    }

    pub fn select_editor_asset(&mut self, id: String, title: String, psd_preview: bool) {
        self.mobile_sidebar_open = false;
        self.pause_timeline_playback();
        self.timeline_preview_gap = false;
        self.timeline_preview_clip_id = None;
        if self.selected_asset_id.as_deref() != Some(id.as_str()) {
            self.stop_editor_video();
        }
        self.selected_asset_id = Some(id.clone());
        let photo_capable = self
            .assets
            .iter()
            .find(|asset| asset.id == id)
            .is_some_and(|asset| asset.kind == "image" || psd_preview);
        if self.editor_view == EditorView::Photo && photo_capable {
            self.start_photo_load(id, title, psd_preview);
        }
    }

    pub fn open_editor_video(&mut self, asset_id: String) {
        if self.editor_video.is_some()
            && self.editor_video_asset_id.as_deref() == Some(asset_id.as_str())
        {
            self.selected_asset_id = Some(asset_id);
            self.toggle_editor_video();
            return;
        }
        self.open_editor_video_inner(asset_id, None, true);
    }

    fn open_editor_video_inner(&mut self, asset_id: String, seek_ms: Option<u64>, autoplay: bool) {
        let Some(asset) = self
            .assets
            .iter()
            .find(|asset| asset.id == asset_id && asset.kind == "video")
            .cloned()
        else {
            self.editor_video_error = Some("只有视频素材可以播放预览".into());
            return;
        };
        if self.editor_video.is_some()
            && self.editor_video_asset_id.as_deref() == Some(asset.id.as_str())
        {
            self.selected_asset_id = Some(asset.id.clone());
            self.editor_video_error = None;
            if let Some(video) = &self.editor_video {
                let result = match seek_ms {
                    Some(seek_ms) => video
                        .seek_ms(seek_ms)
                        .and_then(|()| if autoplay { video.play() } else { Ok(()) }),
                    None if autoplay => video.play(),
                    None => Ok(()),
                };
                if let Err(error) = result {
                    self.editor_video_error = Some(format!("视频播放失败：{error}"));
                }
            }
            return;
        }
        if self.editor_video_requested.as_deref() == Some(asset.id.as_str()) {
            self.selected_asset_id = Some(asset.id.clone());
            if let Some(seek_ms) = seek_ms {
                self.editor_video_seek_ms = Some(seek_ms);
            }
            self.editor_video_autoplay = autoplay;
            return;
        }
        self.stop_editor_video();
        self.selected_asset_id = Some(asset.id.clone());
        self.editor_video_asset_id = Some(asset.id.clone());
        self.editor_video_seek_ms = seek_ms;
        self.editor_video_autoplay = autoplay;
        if !self.live {
            self.editor_video_error = Some("测试状态：视频预览未发送到服务".into());
            return;
        }
        self.editor_video_requested = Some(asset.id.clone());
        self.editor_video_loading = true;
        let client = self.client.clone();
        let requested = asset.id.clone();
        let fetch_id = asset.id.clone();
        let rel_path = asset.rel_path.clone();
        self.editor_video_loader.request(asset.id, move |_| {
            let bytes = client.fetch_asset_file_bytes(&fetch_id)?;
            let (_, ext) = video_mime_ext(&rel_path);
            let prepared = PreparedVideo::prepare(bytes, &ext)?;
            Ok(VideoFetch {
                asset_id: requested,
                prepared,
            })
        });
    }

    fn scrub_editor_video_to(&mut self, asset_id: String, seek_ms: u64) {
        if self.editor_video.is_some()
            && self.editor_video_asset_id.as_deref() == Some(asset_id.as_str())
        {
            self.selected_asset_id = Some(asset_id);
            self.editor_video_error = None;
            if let Some(video) = &self.editor_video
                && let Err(error) = video.scrub_ms(seek_ms)
            {
                self.editor_video_error = Some(format!("视频定位失败：{error}"));
            }
            return;
        }
        if self.editor_video_requested.as_deref() == Some(asset_id.as_str()) {
            self.selected_asset_id = Some(asset_id);
            self.editor_video_seek_ms = Some(seek_ms);
            self.editor_video_autoplay = false;
            return;
        }
        self.open_editor_video_inner(asset_id, Some(seek_ms), false);
    }

    pub fn stop_editor_video(&mut self) {
        self.editor_video = None;
        self.editor_video_asset_id = None;
        self.editor_video_requested = None;
        self.editor_video_seek_ms = None;
        self.editor_video_autoplay = false;
        self.editor_video_loading = false;
        self.editor_video_error = None;
    }

    pub fn toggle_editor_video(&mut self) {
        if self
            .editor_video
            .as_ref()
            .is_some_and(VideoPreview::is_failed)
        {
            if let Some(id) = self.editor_video_asset_id.clone() {
                self.stop_editor_video();
                self.selected_asset_id = Some(id.clone());
                self.open_editor_video(id);
            }
            return;
        }
        if self.timeline_playing {
            self.toggle_timeline_playback();
            return;
        }
        if let Some(video) = &self.editor_video {
            video.toggle();
            return;
        }
        if let Some(id) = self.selected_asset_id.clone() {
            self.open_editor_video(id);
        }
    }

    fn video_preview(&self, fetch: VideoFetch) -> VideoPreview {
        let waker = self
            .service_waker
            .clone()
            .unwrap_or_else(|| std::sync::Arc::new(|| {}));
        fetch.prepared.into_preview(waker, !rune::is_headless())
    }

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
        if let Some(doc) = &mut self.photo_doc
            && doc.undo()
        {
            self.photo_message = Some("已撤销".into());
        }
    }

    pub fn photo_redo(&mut self) {
        if let Some(doc) = &mut self.photo_doc
            && doc.redo()
        {
            self.photo_message = Some("已重做".into());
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
        self.pause_timeline_playback();
        if let Some(doc) = self.timeline_doc.clone() {
            self.timeline_undo.push(doc);
            if self.timeline_undo.len() > 30 {
                self.timeline_undo.remove(0);
            }
            self.timeline_redo.clear();
        }
    }

    pub fn undo_timeline(&mut self) {
        self.pause_timeline_playback();
        if let Some(prev) = self.timeline_undo.pop() {
            if let Some(cur) = self.timeline_doc.replace(prev) {
                self.timeline_redo.push(cur);
            }
            self.timeline_dirty = true;
            self.timeline_message = Some("未保存".into());
        }
    }

    pub fn redo_timeline(&mut self) {
        self.pause_timeline_playback();
        if let Some(next) = self.timeline_redo.pop() {
            if let Some(cur) = self.timeline_doc.replace(next) {
                self.timeline_undo.push(cur);
            }
            self.timeline_dirty = true;
            self.timeline_message = Some("未保存".into());
        }
    }

    pub fn save_timeline(&mut self) {
        if self.action_pending {
            return;
        }
        let Some(doc) = self.timeline_doc.clone() else {
            return;
        };
        let Some(project_id) = self.project_id.clone() else {
            return;
        };
        if !self.live {
            self.timeline_message = Some("测试状态：时间轴保存未发送到服务".into());
            return;
        }
        let expected_revision = self.timeline.as_ref().map(|t| t.revision).unwrap_or(0);
        let branch_id = self.timeline.as_ref().map(|t| t.branch_id.clone());
        self.timeline_autosave_at = None;
        self.timeline_last_failed_save = None;
        self.timeline_save_submitted = Some(doc.clone());
        self.timeline_message = Some("保存中…".into());
        self.request_action(Action::SaveTimeline {
            project_id,
            branch_id,
            doc,
            expected_revision,
        });
    }

    pub fn select_clip(&mut self, id: Option<String>) {
        self.pause_timeline_playback();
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
        self.selected_clip_id = id.clone();
        if let Some(clip_id) = id {
            let at_ms = self.playhead_ms;
            let visual = self
                .timeline_doc
                .as_ref()
                .and_then(|doc| timeline::visual_clip_for_id(doc, &clip_id, at_ms));
            if let Some(visual) = visual {
                self.timeline_preview_gap = false;
                self.timeline_preview_clip_id = Some(visual.clip_id.clone());
                self.preview_timeline_visual(visual, true);
            }
        }
    }

    pub fn set_timeline_playhead(&mut self, at_ms: i64) {
        self.timeline_scrub_pending = None;
        self.timeline_scrub_due = None;
        self.timeline_scrub_active = false;
        self.pause_timeline_playback();
        let max_ms = self
            .timeline_doc
            .as_ref()
            .map(timeline::duration_ms)
            .unwrap_or(0);
        self.playhead_ms = at_ms.clamp(0, max_ms);
        self.publish_timeline_playhead_live();
        self.sync_timeline_preview(true);
    }

    /// 时间轴按下：只平移 Live 播放头并暂停播放，保持长按选中和手势识别可用。
    pub fn preview_timeline_press(&mut self, at_ms: i64) {
        if self.timeline_playing {
            self.pause_timeline_playback();
        }
        let max_ms = self
            .timeline_doc
            .as_ref()
            .map(timeline::duration_ms)
            .unwrap_or(0);
        self.playhead_ms = at_ms.clamp(0, max_ms);
        self.timeline_scrub_pending = None;
        self.timeline_scrub_due = None;
        self.timeline_scrub_active = false;
        self.publish_timeline_playhead_live();
    }

    /// 时间轴拖动中的 `Move`：只更新 Live 播放头和最新的待定位目标，避免每个鼠标事件都重建整页。
    /// 返回 `true` 时调用方需要做一次完整同步（仅在拖动开始时仍在播放的情况下）。
    pub fn preview_timeline_drag(&mut self, at_ms: i64) -> bool {
        let max_ms = self
            .timeline_doc
            .as_ref()
            .map(timeline::duration_ms)
            .unwrap_or(0);
        let next = at_ms.clamp(0, max_ms);
        let was_playing = self.timeline_playing;
        self.playhead_ms = next;
        self.publish_timeline_playhead_live();
        if was_playing {
            self.timeline_scrub_pending = None;
            self.timeline_scrub_due = None;
            self.timeline_scrub_active = false;
            return true;
        }
        self.timeline_scrub_pending = Some(next);
        self.timeline_scrub_active = true;
        if self.timeline_scrub_due.is_none() {
            self.timeline_scrub_due = Some(Instant::now() + TIMELINE_SCRUB_INTERVAL);
        }
        false
    }

    pub fn timeline_is_scrubbing(&self) -> bool {
        self.timeline_scrub_active
    }

    pub fn wake_timeline_scrub(&self, tx: &mut Tx) {
        if let Some(due) = self.timeline_scrub_due {
            let delay = due
                .saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1));
            tx.wake_after(delay);
        }
    }

    pub fn remember_timeline_playhead_layout(&self, pps: f32, lane_width: f32, lane_height: f32) {
        self.timeline_playhead_layout.set([
            pps.max(1.0),
            lane_width.max(1.0),
            lane_height.max(1.0),
        ]);
        self.publish_timeline_playhead_live();
    }

    fn publish_timeline_playhead_live(&self) {
        let [pps, lane_width, lane_height] = self.timeline_playhead_layout.get();
        let playhead_x = (8.0 + (self.playhead_ms.max(0) as f32 / 1000.0) * pps)
            .clamp(0.0, (lane_width - 2.0).max(0.0));
        self.timeline_playhead_rect
            .set([playhead_x, 0.0, 1.5, lane_height]);
        let duration = self
            .timeline_doc
            .as_ref()
            .map(timeline::duration_ms)
            .unwrap_or(0);
        self.timeline_clock_text.set(format!(
            "{} / {}",
            timeline_clock(self.playhead_ms),
            timeline_clock(duration)
        ));
    }

    fn flush_timeline_scrub(&mut self) -> bool {
        self.timeline_scrub_due = None;
        let Some(at_ms) = self.timeline_scrub_pending.take() else {
            return false;
        };
        let max_ms = self
            .timeline_doc
            .as_ref()
            .map(timeline::duration_ms)
            .unwrap_or(0);
        self.playhead_ms = at_ms.clamp(0, max_ms);
        self.publish_timeline_playhead_live();
        let before_clip = self.timeline_preview_clip_id.clone();
        let before_gap = self.timeline_preview_gap;
        let before_selected = self.selected_asset_id.clone();
        let before_video = self.editor_video_asset_id.clone();
        let before_loading = self.editor_video_loading;
        let before_error = self.editor_video_error.clone();
        self.sync_timeline_preview(true);
        before_clip != self.timeline_preview_clip_id
            || before_gap != self.timeline_preview_gap
            || before_selected != self.selected_asset_id
            || before_video != self.editor_video_asset_id
            || before_loading != self.editor_video_loading
            || before_error != self.editor_video_error
    }

    pub fn toggle_timeline_playback(&mut self) {
        if self.timeline_playing {
            self.pause_timeline_playback();
            return;
        }
        if self.tab != Tab::Editor || self.editor_view != EditorView::Timeline {
            return;
        }
        let duration = self
            .timeline_doc
            .as_ref()
            .map(timeline::duration_ms)
            .unwrap_or(0);
        if duration <= 0 || self.playhead_ms >= duration {
            self.timeline_message = Some("时间指针已在末尾".into());
            return;
        }
        self.timeline_scrub_pending = None;
        self.timeline_scrub_due = None;
        self.timeline_scrub_active = false;
        self.timeline_playing = true;
        self.timeline_play_last_tick = None;
        self.sync_timeline_preview(true);
    }

    pub(crate) fn pause_timeline_playback(&mut self) {
        self.timeline_playing = false;
        self.timeline_play_last_tick = None;
        self.editor_video_autoplay = false;
        if let Some(video) = &self.editor_video {
            video.pause();
        }
    }

    fn stop_timeline_playback(&mut self) {
        self.pause_timeline_playback();
    }

    fn advance_timeline_playback(&mut self, now: f64) -> bool {
        if !self.timeline_playing {
            return false;
        }
        if self.tab != Tab::Editor || self.editor_view != EditorView::Timeline {
            self.stop_timeline_playback();
            return true;
        }
        let duration = self
            .timeline_doc
            .as_ref()
            .map(timeline::duration_ms)
            .unwrap_or(0);
        if duration <= 0 || self.playhead_ms >= duration {
            self.playhead_ms = duration.max(0);
            self.publish_timeline_playhead_live();
            self.stop_timeline_playback();
            self.sync_timeline_preview(true);
            return true;
        }
        if self.editor_video_loading || self.editor_video_requested.is_some() {
            self.timeline_play_last_tick = Some(now);
            return false;
        }
        let Some(previous) = self.timeline_play_last_tick.replace(now) else {
            return false;
        };
        let elapsed = (now - previous).clamp(0.0, 1.0);
        if elapsed <= 0.0 {
            return false;
        }
        let next = self
            .playhead_ms
            .saturating_add((elapsed * 1000.0).round() as i64);
        if next >= duration {
            self.playhead_ms = duration;
            self.publish_timeline_playhead_live();
            self.stop_timeline_playback();
            self.sync_timeline_preview(true);
            return true;
        }
        self.playhead_ms = next;
        self.publish_timeline_playhead_live();
        self.sync_timeline_preview(false);
        true
    }

    fn sync_timeline_preview(&mut self, force_seek: bool) {
        let visual = self
            .timeline_doc
            .as_ref()
            .and_then(|doc| timeline::visual_clip_at(doc, self.playhead_ms));
        let Some(visual) = visual else {
            self.timeline_preview_gap = true;
            self.timeline_preview_clip_id = None;
            self.stop_editor_video();
            return;
        };
        let Some(kind) = self
            .assets
            .iter()
            .find(|asset| asset.id == visual.asset_id)
            .map(|asset| asset.kind.clone())
        else {
            self.timeline_preview_gap = true;
            self.timeline_preview_clip_id = None;
            self.stop_editor_video();
            return;
        };
        let same_clip = self.timeline_preview_clip_id.as_deref() == Some(visual.clip_id.as_str());
        let force_seek = force_seek || !same_clip;
        self.timeline_preview_gap = false;
        self.timeline_preview_clip_id = Some(visual.clip_id.clone());
        match kind.as_str() {
            "image" => {
                if !same_clip || self.editor_video.is_some() {
                    self.stop_editor_video();
                }
                self.selected_asset_id = Some(visual.asset_id);
            }
            "video" => {
                self.selected_asset_id = Some(visual.asset_id.clone());
                if same_clip && !force_seek {
                    if self.timeline_playing {
                        let failed = self
                            .editor_video
                            .as_ref()
                            .is_some_and(VideoPreview::is_failed);
                        if failed {
                            self.stop_editor_video();
                            self.open_editor_video_inner(
                                visual.asset_id,
                                Some(visual.source_ms.max(0) as u64),
                                true,
                            );
                        } else if let Some(video) = &self.editor_video
                            && !video.is_playing()
                        {
                            let _ = video.play();
                        }
                    }
                    return;
                }
                if self.timeline_playing {
                    self.open_editor_video_inner(
                        visual.asset_id,
                        Some(visual.source_ms.max(0) as u64),
                        true,
                    );
                } else {
                    self.scrub_editor_video_to(visual.asset_id, visual.source_ms.max(0) as u64);
                }
            }
            _ => {
                self.timeline_preview_gap = true;
                self.timeline_preview_clip_id = None;
                self.stop_editor_video();
            }
        }
    }

    fn preview_timeline_visual(&mut self, visual: timeline::TimelineVisual, force_seek: bool) {
        if self.timeline_playing {
            self.open_editor_video_inner(
                visual.asset_id,
                Some(visual.source_ms.max(0) as u64),
                true,
            );
        } else {
            self.preview_timeline_visual_inner(visual, force_seek);
        }
    }

    fn preview_timeline_visual_inner(
        &mut self,
        visual: timeline::TimelineVisual,
        force_seek: bool,
    ) {
        let Some(kind) = self
            .assets
            .iter()
            .find(|asset| asset.id == visual.asset_id)
            .map(|asset| asset.kind.clone())
        else {
            return;
        };
        match kind.as_str() {
            "image" => {
                self.stop_editor_video();
                self.selected_asset_id = Some(visual.asset_id);
            }
            "video" if force_seek => {
                self.scrub_editor_video_to(visual.asset_id, visual.source_ms.max(0) as u64);
            }
            "video" => {
                self.selected_asset_id = Some(visual.asset_id);
            }
            _ => {}
        }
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
        self.add_asset_to_timeline_by_id(&asset.id, None);
    }

    /// 把素材加入时间轴；时间轴不存在时自动创建，已有片段时按重叠检查合并到末尾。
    pub fn add_asset_to_timeline_by_id(&mut self, asset_id: &str, at_ms: Option<i64>) -> bool {
        self.timeline_drag_over = false;
        let Some(asset) = self
            .assets
            .iter()
            .find(|asset| asset.id == asset_id)
            .cloned()
        else {
            self.timeline_message = Some("素材已不存在，无法加入时间轴".into());
            return false;
        };
        if !matches!(asset.kind.as_str(), "image" | "video" | "audio") {
            self.timeline_message = Some("只有图片/视频/音频素材可以加入时间轴".into());
            return false;
        }
        let had_timeline = self.timeline_doc.is_some();
        if had_timeline {
            self.push_timeline_undo();
        } else {
            self.timeline_redo.clear();
        }
        let mut doc = self.timeline_doc.clone().unwrap_or_else(|| json!({}));
        timeline::normalize(&mut doc);
        let at = at_ms.unwrap_or(self.playhead_ms).max(0);
        match timeline::add_asset_clip(&mut doc, &asset.id, &asset.kind, asset.file_name(), at) {
            Ok(id) => {
                self.timeline_doc = Some(doc);
                self.timeline_dirty = true;
                self.timeline_message = Some(if had_timeline {
                    "已合并到时间轴（未保存）".into()
                } else {
                    "已自动创建时间轴并加入素材（未保存）".into()
                });
                self.select_clip(Some(id));
                true
            }
            Err(err) => {
                if had_timeline {
                    self.timeline_undo.pop();
                }
                self.timeline_message = Some(err);
                false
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

    pub fn timeline_cycle_selected_effect(&mut self) {
        let Some(id) = self.selected_clip_id.clone() else {
            return;
        };
        let mut seen = HashSet::new();
        let templates: Vec<(String, String, Value)> = self
            .effects
            .iter()
            .chain(self.global_effects.iter())
            .filter_map(|effect| {
                let id = effect.get("id").and_then(Value::as_str)?.trim().to_string();
                if id.is_empty() || !seen.insert(id.clone()) {
                    return None;
                }
                let renderer = effect
                    .get("renderer")
                    .and_then(Value::as_str)?
                    .trim()
                    .to_string();
                if !matches!(
                    renderer.as_str(),
                    "fade" | "whip_pan" | "freeze_zoom" | "title_pop"
                ) {
                    return None;
                }
                let params = effect.get("params").cloned().unwrap_or_else(|| json!({}));
                Some((id, renderer, params))
            })
            .collect();
        let current = self
            .timeline_doc
            .as_ref()
            .and_then(|doc| timeline::clip_value(doc, &id))
            .and_then(|clip| clip.get("effect").cloned())
            .and_then(|effect| {
                effect
                    .get("template_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        self.push_timeline_undo();
        let changed = if templates.is_empty() {
            self.timeline_doc
                .as_mut()
                .and_then(|doc| timeline::cycle_effect(doc, &id))
                .map(|kind| (kind.clone(), kind))
        } else {
            let next = if let Some(current) = current.as_deref() {
                templates
                    .iter()
                    .position(|(id, _, _)| id == current)
                    .and_then(|index| templates.get(index + 1))
            } else {
                templates.first()
            };
            self.timeline_doc.as_mut().and_then(|doc| match next {
                Some((template_id, renderer, params)) => timeline::set_effect_with_template(
                    doc,
                    &id,
                    renderer,
                    Some(template_id),
                    params,
                )
                .then(|| (renderer.clone(), template_id.clone())),
                None => timeline::set_effect(doc, &id, "none")
                    .then(|| ("无".to_string(), "无".to_string())),
            })
        };
        match changed {
            Some((kind, label)) => {
                self.timeline_dirty = true;
                self.timeline_message = Some(format!("程序特效：{label} · {kind}（未保存）"));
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
            if start_delta != 0
                && let Some(clip) = timeline::clip_value(doc, &id)
            {
                let start = timeline::clip_start(&clip);
                changed |= timeline::move_clip(doc, &id, start + start_delta);
            }
            if duration_delta != 0
                && let Some(clip) = timeline::clip_value(doc, &id)
            {
                let dur = timeline::clip_duration(&clip);
                changed |= timeline::trim_right(doc, &id, dur + duration_delta);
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
        if tool == TimelineTool::Razor {
            self.timeline_split_all();
            self.timeline_tool = TimelineTool::Select;
            if self
                .timeline_message
                .as_deref()
                .is_some_and(|message| message.starts_with("已在播放头分割"))
            {
                self.timeline_message = Some("已在播放头切开，剃刀已自动恢复选择工具".into());
            }
            return;
        }
        self.timeline_tool = TimelineTool::Select;
        self.timeline_message = Some("选择工具：拖动片段移动/修剪".into());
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
        let changed = self.timeline_doc.as_mut().is_some_and(|doc| f(doc, &id));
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
        self.timeline_apply_selected(
            &format!("速度 {next:.2}x（未保存）"),
            move |doc, id| timeline::set_clip_speed(doc, id, next),
        );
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
        self.timeline_apply_selected(
            &format!("音量 {next:.2}（未保存）"),
            move |doc, id| timeline::set_clip_volume(doc, id, next),
        );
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
            if next {
                "已启用片段（未保存）"
            } else {
                "已停用片段（未保存）"
            },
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
        let doc = self
            .workflow_doc
            .clone()
            .unwrap_or_else(|| json!({ "nodes": [] }));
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

    pub fn blockout_display_scene(&self) -> Option<Value> {
        let mut scene = self.blockout_scene.clone()?;
        if self.blockout_follow_camera
            && let Some(camera) = &self.blockout_preview_camera
        {
            if !scene.is_object() {
                scene = json!({});
            }
            scene["camera"] = camera.clone();
        }
        Some(scene)
    }

    pub fn stop_blockout_playback(&mut self) {
        self.blockout_playing = false;
        self.blockout_follow_camera = false;
        self.blockout_preview_camera = None;
        self.blockout_last_tick = None;
    }

    pub fn seek_blockout_preview(&mut self, delta_ms: i64) {
        let max_ms = self
            .blockout_scene
            .as_ref()
            .map(scene3d::animation_duration_s)
            .map(|seconds| (seconds * 1000.0).round() as i64)
            .filter(|value| *value > 0)
            .unwrap_or(3_600_000);
        self.blockout_preview_ms = (self.blockout_preview_ms + delta_ms).clamp(0, max_ms);
        if self.blockout_follow_camera {
            self.blockout_preview_camera = self.blockout_scene.as_ref().and_then(|scene| {
                scene3d::camera_at(scene, self.blockout_preview_ms as f64 / 1000.0)
            });
        }
    }

    pub fn set_blockout_camera_mode(&mut self, follow: bool) {
        self.blockout_follow_camera = follow;
        self.blockout_preview_camera = if follow {
            self.blockout_scene.as_ref().and_then(|scene| {
                scene3d::camera_at(scene, self.blockout_preview_ms as f64 / 1000.0)
            })
        } else {
            None
        };
    }

    pub fn toggle_blockout_playback(&mut self) {
        if self.blockout_playing {
            self.blockout_playing = false;
            self.blockout_last_tick = None;
            return;
        }
        let duration = self
            .blockout_scene
            .as_ref()
            .map(scene3d::animation_duration_s)
            .unwrap_or(0.0);
        if duration <= 0.0 {
            self.blockout_message = Some("先捕获至少一个相机关键帧再播放".into());
            return;
        }
        let max_ms = (duration * 1000.0).round() as i64;
        if self.blockout_preview_ms >= max_ms {
            self.blockout_preview_ms = 0;
        }
        self.blockout_playing = true;
        self.blockout_last_tick = None;
        if self.blockout_follow_camera {
            self.blockout_preview_camera = self.blockout_scene.as_ref().and_then(|scene| {
                scene3d::camera_at(scene, self.blockout_preview_ms as f64 / 1000.0)
            });
        }
    }

    pub fn select_blockout_key(&mut self, index: usize) {
        let Some(scene) = self.blockout_scene.as_ref() else {
            return;
        };
        let Some(time_s) = scene3d::key_time_s(scene, index) else {
            return;
        };
        self.blockout_playing = false;
        self.blockout_last_tick = None;
        self.blockout_selected_key = Some(index);
        self.blockout_preview_ms = (time_s * 1000.0).round() as i64;
        self.blockout_follow_camera = true;
        self.blockout_preview_camera = scene3d::camera_at(scene, time_s);
    }

    pub fn capture_blockout_key(&mut self) {
        let preview_camera = self.blockout_preview_camera.clone();
        let follow = self.blockout_follow_camera;
        let time_s = self.blockout_preview_ms as f64 / 1000.0;
        let selected = self.blockout_scene.as_mut().and_then(|scene| {
            let camera = if follow {
                preview_camera
            } else {
                scene.get("camera").cloned()
            }?;
            scene3d::capture_key(scene, time_s, &camera)
        });
        let Some(selected) = selected else {
            self.blockout_message = Some("当前机位无效，无法捕获关键帧".into());
            return;
        };
        let actual_time = self
            .blockout_scene
            .as_ref()
            .and_then(|scene| scene3d::key_time_s(scene, selected))
            .unwrap_or(time_s);
        self.blockout_selected_key = Some(selected);
        self.blockout_preview_ms = (actual_time * 1000.0).round() as i64;
        self.blockout_preview_camera = self
            .blockout_scene
            .as_ref()
            .and_then(|scene| scene3d::camera_at(scene, actual_time));
        self.blockout_dirty = true;
        self.blockout_message = Some(format!("已捕获第 {} 个关键帧", selected + 1));
    }

    pub fn delete_blockout_key(&mut self) {
        let Some(index) = self.blockout_selected_key else {
            return;
        };
        let Some(scene) = self.blockout_scene.as_mut() else {
            return;
        };
        let keys = scene3d::animation_keys(scene).len();
        if index >= keys {
            self.blockout_selected_key = None;
            return;
        }
        let next_hint = scene3d::delete_key(scene, index);
        let remaining = scene3d::animation_keys(scene).len();
        let next = if remaining == 0 {
            None
        } else {
            Some(next_hint.unwrap_or(0).min(remaining - 1))
        };
        self.blockout_selected_key = next;
        if let Some(next) = next {
            let time_s = scene3d::key_time_s(scene, next).unwrap_or(0.0);
            self.blockout_preview_ms = (time_s * 1000.0).round() as i64;
            self.blockout_preview_camera = scene3d::camera_at(scene, time_s);
        } else {
            self.blockout_preview_ms = 0;
            self.blockout_preview_camera = None;
            self.stop_blockout_playback();
        }
        self.blockout_dirty = true;
        self.blockout_message = Some("已删除相机关键帧".into());
    }

    pub fn adjust_blockout_key_time(&mut self, delta: f64) {
        let Some(index) = self.blockout_selected_key else {
            return;
        };
        let Some(scene) = self.blockout_scene.as_mut() else {
            return;
        };
        let Some(time_s) = scene3d::key_time_s(scene, index) else {
            return;
        };
        if scene3d::set_key_time_s(scene, index, time_s + delta) {
            let actual = scene3d::key_time_s(scene, index).unwrap_or(time_s + delta);
            self.blockout_preview_ms = (actual * 1000.0).round() as i64;
            self.blockout_preview_camera = scene3d::camera_at(scene, actual);
            self.blockout_dirty = true;
            self.blockout_message = Some(format!("帧时间已调整为 {actual:.2}s"));
        } else {
            self.blockout_message = Some("关键帧时间不能越过相邻帧".into());
        }
    }

    pub fn adjust_blockout_key(&mut self, field: &str, axis: usize, delta: f64) {
        let Some(index) = self.blockout_selected_key else {
            return;
        };
        let changed = self
            .blockout_scene
            .as_mut()
            .is_some_and(|scene| scene3d::adjust_key(scene, index, field, axis, delta));
        if changed {
            self.blockout_preview_camera = self.blockout_scene.as_ref().and_then(|scene| {
                scene3d::camera_at(scene, self.blockout_preview_ms as f64 / 1000.0)
            });
            self.blockout_dirty = true;
            self.blockout_message = Some("相机关键帧已更新".into());
        } else {
            self.blockout_message = Some("该关键帧修改无效".into());
        }
    }

    pub fn cycle_blockout_fps(&mut self) {
        let Some(scene) = self.blockout_scene.as_mut() else {
            return;
        };
        let fps = scene3d::cycle_animation_fps(scene);
        self.blockout_dirty = true;
        self.blockout_message = Some(format!("运镜帧率已设为 {fps} fps"));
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
        let name = {
            let n = self.workflow_name.text.trim();
            if n.is_empty() {
                "未命名工作流".to_string()
            } else {
                n.to_string()
            }
        };
        let doc = json!({
            "nodes": [{ "id": "n1", "kind": "text", "prompt": "写一段关于 {{input.topic}} 的分镜描述" }]
        });
        let scope = if self.library_global || self.project_id.is_none() {
            "global"
        } else {
            "project"
        };
        if scope == "project" && self.project_id.is_none() {
            self.workflow_message = Some("先选择一个工程".into());
            return;
        }
        self.workflow_message = Some("创建中…".into());
        self.request_action(Action::CreateLibraryWorkflow {
            scope: scope.to_string(),
            project_id: if scope == "project" {
                self.project_id.clone()
            } else {
                None
            },
            name,
            doc,
        });
    }

    pub fn open_new_workflow_editor(&mut self) {
        self.workflow_new = true;
        self.workflow_id = None;
        self.workflow_loaded_id = None;
        self.workflow_name = TextEdit::default();
        self.workflow_doc = Some(json!({ "nodes": [] }));
        self.workflow_dirty = false;
        self.workflow_selected_node = None;
        self.workflow_layout.clear();
        self.workflow_layout_workflow = None;
        self.workflow_message = None;
        self.workflow_editor_open = true;
    }

    pub fn save_workflow(&mut self) {
        let scope = match self.current_workflow() {
            Some(wf) if !wf.builtin && !wf.readonly => wf.scope.clone(),
            _ if self.library_global || self.project_id.is_none() => "global".to_string(),
            _ => "project".to_string(),
        };
        self.save_workflow_to(&scope);
    }

    pub fn save_workflow_to(&mut self, scope: &str) {
        let Some(wf) = self.current_workflow().cloned() else {
            self.workflow_message = Some("先选择或新建工作流".into());
            return;
        };
        self.ensure_workflow_doc();
        let Some(doc) = self.workflow_doc.clone() else {
            return;
        };
        let name = {
            let n = self.workflow_name.text.trim();
            if n.is_empty() {
                wf.name.clone()
            } else {
                n.to_string()
            }
        };
        if scope == "project" && self.project_id.is_none() {
            self.workflow_message = Some("先选择一个工程".into());
            return;
        }
        if scope == "project" {
            self.library_global = false;
        }
        self.workflow_message = Some("保存中…".into());
        if scope == wf.scope && !wf.builtin && !wf.readonly {
            self.request_action(Action::UpdateWorkflow {
                id: wf.id,
                expected_revision: wf.revision,
                name,
                doc,
            });
        } else {
            self.request_action(Action::CreateLibraryWorkflow {
                scope: scope.to_string(),
                project_id: if scope == "project" {
                    self.project_id.clone()
                } else {
                    None
                },
                name,
                doc,
            });
        }
    }

    pub fn delete_workflow(&mut self) {
        let Some(wf) = self.current_workflow().cloned() else {
            return;
        };
        if wf.builtin || wf.readonly {
            self.workflow_message = Some("内置工作流只读，不能删除".into());
            return;
        }
        self.request_action(Action::DeleteWorkflow { id: wf.id });
    }

    pub fn select_workflow(&mut self, id: String) {
        self.workflow_new = false;
        self.workflow_editor_open = true;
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
        let node = self
            .workflow_doc
            .as_ref()
            .and_then(|d| workflow::find_node(d, &id))
            .cloned()
            .unwrap_or(Value::Null);
        self.workflow_node_prompt = TextEdit::new(workflow::node_prompt(&node));
        self.workflow_node_label = TextEdit::new(workflow::node_label_raw(&node));
        self.workflow_node_when = TextEdit::new(workflow::node_when(&node));
        self.workflow_node_options = TextEdit::new(workflow::pretty_json(
            node.get("options").unwrap_or(&json!({})),
        ));
        self.workflow_node_matrix = TextEdit::new(workflow::pretty_json(
            node.get("matrix").unwrap_or(&json!({})),
        ));
        let (loop_var, loop_items) = workflow::node_loop(&node);
        self.workflow_node_loop_var = TextEdit::new(loop_var);
        self.workflow_node_loop_items = TextEdit::new(loop_items);
        let (participants, rounds, synthesis) = workflow::node_discussion(&node);
        self.workflow_node_discuss_participants = TextEdit::new(participants);
        self.workflow_node_discuss_rounds = TextEdit::new(rounds.to_string());
        self.workflow_node_discuss_synthesis = synthesis;
        let (px, py) = workflow::node_position(&node).unwrap_or((0.0, 0.0));
        self.workflow_node_pos_x = TextEdit::new(if workflow::has_position(&node) {
            (px.round() as i64).to_string()
        } else {
            String::new()
        });
        self.workflow_node_pos_y = TextEdit::new(if workflow::has_position(&node) {
            (py.round() as i64).to_string()
        } else {
            String::new()
        });
        self.workflow_selected_node = Some(id);
    }

    pub fn begin_agent_run(&mut self) {
        self.agent_run = Some(AgentRunTrace {
            active: true,
            started_at_ms: epoch_ms(),
            ..AgentRunTrace::default()
        });
        self.agent_run_expanded = false;
        self.agent_drag_over = false;
    }

    pub fn queue_agent_user_message(&mut self, session_id: String, content: String) {
        self.agent_pending_user = Some(AgentPendingUser {
            session_id,
            content,
            created_at: epoch_ms(),
        });
        self.begin_agent_run();
    }

    pub fn select_agent_session(&mut self, id: String) {
        self.agent_sessions_open = false;
        if self.agent_session_id.as_deref() == Some(id.as_str())
            || !self.agent_sessions.iter().any(|session| session.id == id)
        {
            return;
        }
        self.agent_session_id = Some(id);
        self.agent_detail = None;
        self.agent_run = None;
        self.agent_run_expanded = false;
        self.agent_tool_expanded.clear();
        self.agent_tool_detail_expanded.clear();
        self.agent_pending_user = None;
        self.agent_user_ask = None;
        self.agent_ask_selected.clear();
        self.agent_ask_submitting = false;
        self.agent_drag_over = false;
        self.start_refresh();
    }

    pub fn insert_agent_asset_ref(&mut self, asset: &AssetDragPayload) {
        let reference = format!("[素材: {} ({})]", asset.name, asset.id);
        let needs_space = !self.agent_input.text.is_empty()
            && !self
                .agent_input
                .text
                .chars()
                .last()
                .is_some_and(char::is_whitespace);
        let projected = self.agent_input.text.chars().count()
            + usize::from(needs_space)
            + reference.chars().count();
        if projected > AGENT_INPUT_MAX_CHARS {
            self.toast = Some(format!(
                "Agent 输入最多 {AGENT_INPUT_MAX_CHARS} 个字符，素材引用未插入"
            ));
            return;
        }
        if needs_space {
            self.agent_input.set_caret(self.agent_input.text.len());
            self.agent_input.insert(" ");
        }
        self.agent_input.set_caret(self.agent_input.text.len());
        self.agent_input.insert(&reference);
        self.agent_drag_over = false;
    }

    pub fn choose_agent_ask_option(&mut self, value: String) {
        let Some(ask) = self.agent_user_ask.as_ref() else {
            return;
        };
        if ask.multiple {
            if !self.agent_ask_selected.insert(value.clone()) {
                self.agent_ask_selected.remove(&value);
            }
        } else {
            self.agent_ask_selected.clear();
            self.agent_ask_selected.insert(value);
            self.submit_agent_ask(false);
        }
    }

    pub fn submit_agent_ask(&mut self, cancelled: bool) {
        if self.agent_ask_submitting {
            return;
        }
        let Some(ask) = self.agent_user_ask.clone() else {
            return;
        };
        let selected: Vec<String> = if cancelled {
            Vec::new()
        } else {
            self.agent_ask_selected.iter().cloned().collect()
        };
        if !cancelled {
            if selected.is_empty() {
                self.toast = Some("请先选择一个选项".into());
                return;
            }
            if !ask.multiple && selected.len() != 1 {
                self.toast = Some("这个提问只能选择一个选项".into());
                return;
            }
        }
        if !self.live {
            self.toast = Some("测试状态：动作未发送到服务".into());
            return;
        }
        self.agent_ask_submitting = true;
        let client = self.client.clone();
        let action = Action::AnswerAgentUserAsk {
            id: ask.id,
            selected,
            cancelled,
        };
        self.agent_ask_loader
            .request(action, move |action| client.execute(&action));
    }

    pub fn cancel_agent_run(&mut self) {
        let running = self.agent_sending || self.agent_run.as_ref().is_some_and(|run| run.active);
        if !running || self.agent_cancelling {
            return;
        }
        let Some(session_id) = self.agent_session_id.clone() else {
            if self.agent_auto_send {
                self.agent_auto_send = false;
                self.agent_pending_user = None;
                self.mark_agent_run_cancelled();
                self.toast = Some("Agent 已暂停".into());
            }
            return;
        };
        if !self.live {
            self.toast = Some("测试状态：动作未发送到服务".into());
            return;
        }
        self.agent_cancelling = true;
        let client = self.client.clone();
        let action = Action::CancelAgentChat { session_id };
        self.agent_cancel_loader
            .request(action, move |action| client.execute(&action));
    }

    pub fn mark_agent_run_cancelled(&mut self) {
        if let Some(run) = &mut self.agent_run
            && run.active
        {
            let elapsed = run.elapsed_ms();
            run.active = false;
            run.ok = Some(false);
            run.cancelled = true;
            run.final_elapsed_ms = Some(elapsed);
            run.error = None;
            for item in &mut run.steps {
                if item.status == "running" {
                    item.status = "cancelled".into();
                }
            }
        }
        self.agent_user_ask = None;
        self.agent_ask_selected.clear();
        self.agent_ask_submitting = false;
        self.agent_cancelling = false;
    }

    pub fn apply_agent_progress(&mut self, event: AgentProgressEvent) {
        if self.agent_session_id.as_deref() != Some(event.session_id.as_str()) {
            return;
        }
        if event.phase == "cancelled" {
            self.mark_agent_run_cancelled();
            if let Some(run) = &mut self.agent_run {
                run.final_elapsed_ms = event.elapsed_ms;
            }
            return;
        }
        let run = self.agent_run.get_or_insert_with(AgentRunTrace::default);
        match event.phase.as_str() {
            "started" => {
                *run = AgentRunTrace {
                    active: true,
                    started_at_ms: epoch_ms(),
                    ..AgentRunTrace::default()
                };
            }
            "thinking" => {
                run.active = true;
                let step = event
                    .step
                    .unwrap_or_else(|| run.steps.last().map(|item| item.step + 1).unwrap_or(1));
                for item in &mut run.steps {
                    if item.status == "running" && item.kind == "thinking" {
                        item.status = "done".into();
                    }
                }
                let item = AgentRunStep {
                    step,
                    kind: "thinking".into(),
                    tool: None,
                    arguments: None,
                    status: "running".into(),
                    round: event.round,
                    elapsed_ms: None,
                    error: None,
                };
                if let Some(existing) = run.steps.iter_mut().find(|item| item.step == step) {
                    *existing = item;
                } else {
                    run.steps.push(item);
                }
                run.steps.sort_by_key(|item| item.step);
            }
            "tool_started" => {
                run.active = true;
                let step = event
                    .step
                    .unwrap_or_else(|| run.steps.last().map(|item| item.step + 1).unwrap_or(1));
                for item in &mut run.steps {
                    if item.status == "running" {
                        item.status = "done".into();
                    }
                }
                let item = AgentRunStep {
                    step,
                    kind: "tool".into(),
                    tool: event.tool,
                    arguments: event.arguments.clone(),
                    status: "running".into(),
                    round: event.round,
                    elapsed_ms: None,
                    error: None,
                };
                if let Some(existing) = run.steps.iter_mut().find(|item| item.step == step) {
                    *existing = item;
                } else {
                    run.steps.push(item);
                }
                run.steps.sort_by_key(|item| item.step);
            }
            "tool_finished" => {
                run.active = true;
                let step = event
                    .step
                    .unwrap_or_else(|| run.steps.last().map(|item| item.step).unwrap_or(1));
                let status = if event.rejected == Some(true) {
                    "rejected"
                } else if event.ok == Some(false) {
                    "failed"
                } else {
                    "done"
                };
                let error = event
                    .error
                    .clone()
                    .or_else(|| (status == "failed").then(|| "工具执行失败".to_string()));
                if let Some(item) = run.steps.iter_mut().find(|item| item.step == step) {
                    if event.tool.is_some() {
                        item.tool = event.tool.clone();
                    }
                    if event.arguments.is_some() {
                        item.arguments = event.arguments.clone();
                    }
                    item.status = status.into();
                    item.elapsed_ms = event.elapsed_ms;
                    item.error = error;
                } else {
                    run.steps.push(AgentRunStep {
                        step,
                        kind: "tool".into(),
                        tool: event.tool.clone(),
                        arguments: event.arguments.clone(),
                        status: status.into(),
                        round: event.round,
                        elapsed_ms: event.elapsed_ms,
                        error,
                    });
                    run.steps.sort_by_key(|item| item.step);
                }
            }
            "completed" => {
                run.active = false;
                run.ok = Some(true);
                run.final_elapsed_ms = event.elapsed_ms;
                run.error = None;
                for item in &mut run.steps {
                    if item.status == "running" {
                        item.status = "done".into();
                    }
                }
            }
            "failed" => {
                run.active = false;
                run.ok = Some(false);
                run.final_elapsed_ms = event.elapsed_ms;
                run.error = event.error;
                for item in &mut run.steps {
                    if item.status == "running" {
                        item.status = "failed".into();
                    }
                }
            }
            _ => {}
        }
        if matches!(event.phase.as_str(), "completed" | "failed") {
            self.agent_user_ask = None;
            self.agent_ask_selected.clear();
            self.agent_ask_submitting = false;
            self.agent_cancelling = false;
        }
    }

    pub fn apply_workflow_node_params(&mut self) {
        let Some(id) = self.workflow_selected_node.clone() else {
            return;
        };
        let prompt = self.workflow_node_prompt.text.trim().to_owned();
        let label = self.workflow_node_label.text.trim().to_owned();
        let when = self.workflow_node_when.text.trim().to_owned();
        let options = match workflow::parse_options(&self.workflow_node_options.text) {
            Ok(value) => value,
            Err(error) => {
                self.workflow_message = Some(error);
                return;
            }
        };
        let matrix = match workflow::parse_matrix(&self.workflow_node_matrix.text) {
            Ok(value) => value,
            Err(error) => {
                self.workflow_message = Some(error);
                return;
            }
        };
        let loop_var = self.workflow_node_loop_var.text.trim().to_owned();
        let loop_items = workflow::parse_string_list(&self.workflow_node_loop_items.text);
        let has_loop = !loop_var.is_empty() || !loop_items.is_empty();
        if has_loop && (loop_var.is_empty() || loop_items.is_empty()) {
            self.workflow_message = Some("loop 需要同时填写变量名和取值".into());
            return;
        }
        let has_matrix = matrix.as_object().is_some_and(|object| !object.is_empty());
        if has_loop && has_matrix {
            self.workflow_message = Some("matrix 与 loop 只能二选一".into());
            return;
        }
        let participants =
            workflow::parse_string_list(&self.workflow_node_discuss_participants.text);
        let rounds_raw = self.workflow_node_discuss_rounds.text.trim();
        let rounds = if rounds_raw.is_empty() {
            2u32
        } else {
            match rounds_raw.parse::<u32>() {
                Ok(value) => value,
                Err(_) => {
                    self.workflow_message = Some("讨论轮数必须是整数".into());
                    return;
                }
            }
        };
        let synthesis = self.workflow_node_discuss_synthesis;
        if !participants.is_empty() && (has_loop || has_matrix) {
            self.workflow_message = Some("discussion 不能叠加 matrix/loop".into());
            return;
        }
        let pos_x = self.workflow_node_pos_x.text.trim().to_owned();
        let pos_y = self.workflow_node_pos_y.text.trim().to_owned();
        let position = if pos_x.is_empty() && pos_y.is_empty() {
            None
        } else {
            match (pos_x.parse::<i32>(), pos_y.parse::<i32>()) {
                (Ok(x), Ok(y)) => Some((x, y)),
                _ => {
                    self.workflow_message = Some("位置坐标需同时填写整数 x / y".into());
                    return;
                }
            }
        };
        let mut rejected = None;
        self.workflow_mutate(|doc| {
            if let Some(node) = workflow::find_node(doc, &id)
                && !participants.is_empty()
                && workflow::node_kind(node) != "text"
            {
                rejected = Some("discussion 只能用于 text 节点".to_string());
                return;
            }
            workflow::set_prompt(doc, &id, &prompt);
            workflow::set_label(doc, &id, &label);
            workflow::set_when(doc, &id, &when);
            workflow::set_options(doc, &id, options);
            workflow::set_matrix(doc, &id, matrix);
            workflow::set_loop(doc, &id, &loop_var, &loop_items);
            workflow::set_discussion(doc, &id, &participants, rounds, synthesis);
            if let Some((x, y)) = position {
                workflow::set_position(doc, &id, x as f32, y as f32);
            } else {
                workflow::clear_position(doc, &id);
            }
        });
        if let Some(message) = rejected {
            self.workflow_dirty = false;
            self.workflow_message = Some(message);
            return;
        }
        self.workflow_layout.remove(&id);
        self.workflow_message = Some("节点参数已更新（记得保存）".into());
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
        let project_id = self.project_id.clone();
        self.request_action(Action::StartWorkflowRun {
            id: wf.id,
            project_id,
            input,
        });
    }

    pub fn close_making_dialogs(&mut self) {
        self.workflow_editor_open = false;
        self.workflow_new = false;
        self.workflow_drag = None;
        self.character_editor_open = false;
        self.effect_editor_open = false;
        self.style_editor_open = false;
        self.creative_editor_open = false;
        self.episode_editor_open = false;
    }

    pub fn open_project_creative_editor(&mut self) {
        let creative = self
            .project()
            .map(|project| project.creative.clone())
            .unwrap_or(Value::Null);
        let mut fields = HashMap::new();
        for &(key, _, _) in CREATIVE_FIELDS {
            let value = json_string(&creative, key);
            let value = if value.trim().is_empty() {
                creative_field_default(key).unwrap_or_default().to_string()
            } else {
                value
            };
            fields.insert(key.to_string(), TextEdit::new(value));
        }
        self.creative_fields = fields;
        self.creative_scenes = TextEdit::new(
            creative
                .get("scenes")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default(),
        );
        self.creative_keywords = TextEdit::new(json_string_list(&creative, "keywords"));
        self.creative_style_id = creative
            .get("visual_style_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        self.creative_character_ids = creative
            .get("character_ids")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        self.creative_message = None;
        self.creative_editor_open = true;
    }

    pub fn save_project_creative(&mut self) {
        let Some(project_id) = self.project_id.clone() else {
            self.creative_message = Some("先选择一个工程".into());
            return;
        };
        let mut fields = serde_json::Map::new();
        for &(key, _, _) in CREATIVE_FIELDS {
            let value = self
                .creative_fields
                .get(key)
                .map(|edit| edit.text.trim().to_string())
                .unwrap_or_default();
            fields.insert(key.to_string(), Value::String(value));
        }
        fields.insert(
            "visual_style_id".into(),
            self.creative_style_id
                .clone()
                .map(Value::String)
                .unwrap_or(Value::String(String::new())),
        );
        fields.insert(
            "character_ids".into(),
            Value::Array(
                self.creative_character_ids
                    .iter()
                    .cloned()
                    .map(Value::String)
                    .collect(),
            ),
        );
        fields.insert(
            "scenes".into(),
            Value::Array(
                self.creative_scenes
                    .text
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .map(|line| Value::String(line.to_owned()))
                    .collect(),
            ),
        );
        fields.insert(
            "keywords".into(),
            Value::Array(
                workflow::parse_string_list(&self.creative_keywords.text)
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ),
        );
        self.creative_message = Some("保存中…".into());
        self.request_action(Action::UpdateProjectCreative {
            id: project_id,
            creative: Value::Object(fields),
        });
    }

    pub fn select_job(&mut self, id: String) {
        self.job_retry_open = false;
        self.job_retry_fields.clear();
        self.job_retry_picker = None;
        self.job_retry_original = self
            .jobs
            .iter()
            .find(|job| job.id == id)
            .map(|job| job.input.clone());
        if let Some(job) = self.jobs.iter().find(|job| job.id == id) {
            for field in job_fields::retry_fields(&job.kind, &job.input) {
                self.job_retry_fields
                    .insert(field.path, TextEdit::new(field.value));
            }
        }
        self.job_selected = Some(id);
    }

    pub fn submit_new_job(&mut self) {
        if self.action_pending {
            return;
        }
        let Some(project_id) = self.project_id.clone() else {
            self.action_error = Some("先在文件 / 剪辑页选择工程".into());
            return;
        };
        let prompt = self.job_prompt.text.trim().to_owned();
        if prompt.is_empty() {
            return;
        }
        let kind = JOB_KINDS[self.job_kind.min(JOB_KINDS.len() - 1)].to_string();
        let mut input = json!({
            "prompt": prompt,
            "description": prompt,
        });
        if matches!(kind.as_str(), "image" | "video") {
            let width = match parse_u32_range(&self.job_width.text, "宽度", 1, 8192) {
                Ok(value) => value,
                Err(error) => {
                    self.action_error = Some(error);
                    return;
                }
            };
            let height = match parse_u32_range(&self.job_height.text, "高度", 1, 8192) {
                Ok(value) => value,
                Err(error) => {
                    self.action_error = Some(error);
                    return;
                }
            };
            let count = match parse_u32_range(&self.job_count.text, "生成数量", 1, 64) {
                Ok(value) => value,
                Err(error) => {
                    self.action_error = Some(error);
                    return;
                }
            };
            input["width"] = json!(width);
            input["height"] = json!(height);
            input["count"] = json!(count);
            input["ai_refine"] = json!(self.job_ai_refine);
            input["ai_refine_rounds"] = json!(self.job_ai_refine_rounds.clamp(1, 3));
            if !self.job_seed.text.trim().is_empty() {
                let seed = match parse_u64_range(&self.job_seed.text, "种子", 0, u64::MAX) {
                    Ok(value) => value,
                    Err(error) => {
                        self.action_error = Some(error);
                        return;
                    }
                };
                input["seed"] = json!(seed);
            }
            if kind == "image" {
                if let Some(base) = self.job_base_asset_id.clone() {
                    input["asset_id"] = json!(base);
                }
            }
            if kind == "video" {
                let duration = match parse_f64_range(&self.job_duration_s.text, "时长", 0.1, 60.0)
                {
                    Ok(value) => value,
                    Err(error) => {
                        self.action_error = Some(error);
                        return;
                    }
                };
                let fps = match parse_u32_range(&self.job_fps.text, "帧率", 1, 120) {
                    Ok(value) => value,
                    Err(error) => {
                        self.action_error = Some(error);
                        return;
                    }
                };
                input["duration_s"] = json!(duration);
                input["fps"] = json!(fps);
                if let Some(first_frame) = self.job_first_frame_id.clone() {
                    input["first_frame_asset_id"] = json!(first_frame);
                }
                if let Some(last_frame) = self.job_last_frame_id.clone() {
                    input["last_frame_asset_id"] = json!(last_frame);
                }
            }
        }
        self.action_error = None;
        if !self.live {
            self.job_prompt.replace_text("");
        }
        self.request_action(Action::CreateJob {
            project_id,
            kind,
            input,
        });
    }

    pub fn submit_job_retry(&mut self, modified: bool) {
        if self.action_pending || self.retrying_job_id.is_some() {
            return;
        }
        let Some(job) = self
            .job_selected
            .as_deref()
            .and_then(|id| self.jobs.iter().find(|job| job.id == id))
            .cloned()
        else {
            return;
        };
        if job.state != "failed" {
            return;
        }
        let input = if modified {
            let original = self
                .job_retry_original
                .clone()
                .unwrap_or_else(|| job.input.clone());
            let mut fields = job_fields::retry_fields(&job.kind, &original);
            for field in &mut fields {
                if let Some(edit) = self.job_retry_fields.get(&field.path) {
                    field.value = edit.text.clone();
                }
            }
            match job_fields::restore_fields(&original, &fields) {
                Ok(value) => {
                    self.job_retry_original = Some(value.clone());
                    for field in job_fields::retry_fields(&job.kind, &value) {
                        self.job_retry_fields
                            .entry(field.path)
                            .or_insert_with(|| TextEdit::new(field.value));
                    }
                    Some(value)
                }
                Err(error) => {
                    self.action_error = Some(error);
                    return;
                }
            }
        } else {
            None
        };
        self.request_action(Action::RetryJob { id: job.id, input });
    }

    pub fn new_episode(&mut self) {
        if self.project_id.is_none() {
            self.episode_message = Some("先选择一个工程".into());
            return;
        }
        self.episode_selected = None;
        self.episode_number = TextEdit::default();
        self.episode_title = TextEdit::default();
        self.episode_summary = TextEdit::default();
        self.episode_status = 0;
        self.episode_message = None;
        self.episode_editor_open = true;
    }

    pub fn edit_episode(&mut self, id: &str) {
        let Some(episode) = self.episodes.iter().find(|item| item.id == id).cloned() else {
            return;
        };
        self.episode_selected = Some(episode.id.clone());
        self.episode_number = TextEdit::new(episode.number.to_string());
        self.episode_title = TextEdit::new(episode.title);
        self.episode_summary = TextEdit::new(episode.summary);
        self.episode_status = EPISODE_STATUSES
            .iter()
            .position(|(value, _)| *value == episode.status)
            .unwrap_or(0);
        self.episode_message = None;
        self.episode_editor_open = true;
    }

    pub fn save_episode(&mut self) {
        let title = self.episode_title.text.trim().to_owned();
        if title.is_empty() {
            self.episode_message = Some("集数标题不能为空".into());
            return;
        }
        let raw_number = self.episode_number.text.trim();
        let number = if raw_number.is_empty() {
            None
        } else {
            match raw_number.parse::<u32>() {
                Ok(value) if (1..=9999).contains(&value) => Some(value),
                _ => {
                    self.episode_message = Some("集数序号必须是 1-9999 的整数".into());
                    return;
                }
            }
        };
        let status = EPISODE_STATUSES[self.episode_status.min(EPISODE_STATUSES.len() - 1)]
            .0
            .to_string();
        let summary = self.episode_summary.text.trim().to_owned();
        self.episode_message = Some("保存中…".into());
        if let Some(id) = self.episode_selected.clone() {
            self.request_action(Action::UpdateEpisode {
                id,
                number,
                title,
                summary,
                status,
            });
            return;
        }
        let Some(project_id) = self.project_id.clone() else {
            self.episode_message = Some("先选择一个工程".into());
            return;
        };
        self.request_action(Action::CreateEpisode {
            project_id,
            number,
            title,
            summary,
            status,
        });
    }

    pub fn delete_episode(&mut self, id: String) {
        self.episode_message = Some("删除中…".into());
        self.request_action(Action::DeleteEpisode { id });
    }

    // ---------------------------------------------------------------- 资源库编辑

    pub fn find_character(&self, id: &str) -> Option<CharacterCard> {
        self.characters
            .iter()
            .chain(self.global_characters.iter())
            .find(|card| card.id == id)
            .cloned()
    }

    pub fn new_character(&mut self) {
        self.character_selected = None;
        self.character_editor_open = true;
        self.character_name = TextEdit::default();
        self.character_appearance = TextEdit::default();
        self.character_wardrobe = TextEdit::default();
        self.character_consistency = TextEdit::default();
        self.character_negative = TextEdit::default();
        self.character_refs.clear();
        self.character_turnaround = vec![String::new(), String::new(), String::new()];
        self.character_thumbnail = None;
        self.character_message = None;
    }

    pub fn edit_character(&mut self, id: &str) {
        let Some(card) = self.find_character(id) else {
            return;
        };
        self.character_selected = Some(card.id.clone());
        self.character_editor_open = true;
        self.character_name = TextEdit::new(card.name);
        self.character_appearance = TextEdit::new(card.appearance);
        self.character_wardrobe = TextEdit::new(card.wardrobe);
        self.character_consistency = TextEdit::new(card.consistency);
        self.character_negative = TextEdit::new(card.negative);
        self.character_refs = card.ref_asset_ids;
        self.character_turnaround = (0..3)
            .map(|index| {
                card.turnaround_asset_ids
                    .get(index)
                    .cloned()
                    .unwrap_or_default()
            })
            .collect();
        self.character_thumbnail = card.thumbnail_asset_id;
        self.character_message = None;
    }

    pub fn save_character(&mut self, scope: &str) {
        let name = self.character_name.text.trim().to_owned();
        if name.is_empty() {
            self.character_message = Some("角色名不能为空".into());
            return;
        }
        if scope == "project" && self.project_id.is_none() {
            self.character_message = Some("先选择一个工程".into());
            return;
        }
        if scope == "project" {
            self.library_global = false;
        }
        let selected = self
            .character_selected
            .as_deref()
            .and_then(|id| self.find_character(id));
        let refs = if scope == "project" {
            selected
                .as_ref()
                .map(|card| card.ref_asset_ids.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let turnaround: Vec<String> = if scope == "project" {
            let mut seen = HashSet::new();
            self.character_turnaround
                .iter()
                .filter(|id| !id.is_empty())
                .filter(|id| seen.insert((*id).clone()))
                .take(3)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let thumbnail = if scope == "project" {
            self.character_thumbnail.clone()
        } else {
            None
        };
        let card = json!({
            "name": name,
            "appearance": self.character_appearance.text.trim(),
            "wardrobe": self.character_wardrobe.text.trim(),
            "consistency": self.character_consistency.text.trim(),
            "negative": self.character_negative.text.trim(),
            "ref_asset_ids": refs,
            "turnaround_asset_ids": turnaround,
            "thumbnail_asset_id": thumbnail,
        });
        self.character_message = Some("保存中…".into());
        if let Some(selected) = selected
            && !selected.builtin
            && !selected.readonly
            && selected.scope == scope
        {
            self.request_action(Action::UpdateCharacter {
                id: selected.id,
                card,
            });
            return;
        }
        self.request_action(Action::CreateCharacter {
            scope: scope.to_string(),
            project_id: if scope == "project" {
                self.project_id.clone()
            } else {
                None
            },
            card,
        });
    }

    pub fn delete_character(&mut self) {
        let Some(selected) = self
            .character_selected
            .as_deref()
            .and_then(|id| self.find_character(id))
        else {
            return;
        };
        if selected.builtin || selected.readonly {
            self.character_message = Some("内置角色卡只读，不能删除".into());
            return;
        }
        self.character_message = Some("删除中…".into());
        self.request_action(Action::DeleteCharacter { id: selected.id });
    }

    pub fn open_resource_picker(&mut self, target: ResourcePickerTarget) {
        self.resource_picker_selected = match target {
            ResourcePickerTarget::CreativeStyle => {
                self.creative_style_id.clone().into_iter().collect()
            }
            ResourcePickerTarget::CreativeCharacters => self.creative_character_ids.clone(),
            ResourcePickerTarget::CharacterThumbnail => {
                self.character_thumbnail.clone().into_iter().collect()
            }
            ResourcePickerTarget::CharacterTurnaround(slot) => self
                .character_turnaround
                .get(slot)
                .filter(|id| !id.is_empty())
                .cloned()
                .into_iter()
                .collect(),
            ResourcePickerTarget::StyleThumbnail => {
                self.style_thumbnail.clone().into_iter().collect()
            }
        };
        self.resource_picker_query = TextEdit::default();
        self.resource_picker = Some(target);
        if matches!(
            target,
            ResourcePickerTarget::CreativeStyle | ResourcePickerTarget::CreativeCharacters
        ) {
            self.start_refresh();
        }
        self.queue_next_thumbnail();
    }

    pub fn close_resource_picker(&mut self) {
        self.resource_picker = None;
        self.resource_picker_selected.clear();
        self.resource_picker_query = TextEdit::default();
    }

    pub fn use_style_card_from_picker(&mut self, id: String) {
        if self.resource_picker != Some(ResourcePickerTarget::CreativeStyle) {
            return;
        }
        self.creative_style_id = Some(id);
        self.close_resource_picker();
    }

    pub fn toggle_resource_picker_choice(&mut self, id: String) {
        let Some(target) = self.resource_picker else {
            return;
        };
        if !target.is_multiple() {
            self.resource_picker_selected.clear();
            self.resource_picker_selected.push(id);
            return;
        }
        if let Some(index) = self
            .resource_picker_selected
            .iter()
            .position(|item| item == &id)
        {
            self.resource_picker_selected.remove(index);
        } else {
            self.resource_picker_selected.push(id);
        }
    }

    pub fn confirm_resource_picker(&mut self) {
        let Some(target) = self.resource_picker else {
            return;
        };
        let selected = self.resource_picker_selected.clone();
        self.apply_resource_picker(target, selected);
        self.close_resource_picker();
    }

    pub fn clear_resource_picker(&mut self) {
        let Some(target) = self.resource_picker else {
            return;
        };
        self.apply_resource_picker(target, Vec::new());
        self.close_resource_picker();
    }

    fn apply_resource_picker(&mut self, target: ResourcePickerTarget, selected: Vec<String>) {
        match target {
            ResourcePickerTarget::CreativeStyle => {
                self.creative_style_id = selected.into_iter().next();
            }
            ResourcePickerTarget::CreativeCharacters => {
                self.creative_character_ids = selected;
            }
            ResourcePickerTarget::CharacterThumbnail => {
                self.character_thumbnail = selected.into_iter().next();
                self.queue_next_thumbnail();
            }
            ResourcePickerTarget::CharacterTurnaround(slot) => {
                if slot >= 3 {
                    return;
                }
                self.character_turnaround.resize(3, String::new());
                let picked = selected.into_iter().next().unwrap_or_default();
                if !picked.is_empty() {
                    for (index, current) in self.character_turnaround.iter_mut().enumerate() {
                        if index != slot && current == &picked {
                            current.clear();
                        }
                    }
                }
                self.character_turnaround[slot] = picked;
                self.queue_next_thumbnail();
            }
            ResourcePickerTarget::StyleThumbnail => {
                self.style_thumbnail = selected.into_iter().next();
                self.queue_next_thumbnail();
            }
        }
    }

    pub fn find_style(&self, id: &str) -> Option<Value> {
        self.styles
            .iter()
            .chain(self.global_styles.iter())
            .find(|card| card.get("id").and_then(Value::as_str) == Some(id))
            .cloned()
    }

    pub fn new_style(&mut self) {
        self.style_selected = None;
        self.style_base = None;
        self.style_name = TextEdit::default();
        self.style_en = TextEdit::default();
        self.style_family = "graphic".into();
        self.style_summary = TextEdit::default();
        self.style_image_prompt = TextEdit::default();
        self.style_video_prompt = TextEdit::default();
        self.style_negative = TextEdit::default();
        self.style_use_for = TextEdit::default();
        self.style_aspect = TextEdit::new("16:9");
        self.style_texture = TextEdit::default();
        self.style_text_policy = TextEdit::default();
        self.style_checks = TextEdit::default();
        self.style_palette_bg = TextEdit::new("#0B1320");
        self.style_palette_ink = TextEdit::new("#F5F5F5");
        self.style_palette_accent = TextEdit::new("#6EA8FE");
        self.style_palette_extra = TextEdit::default();
        self.style_palette_grade = TextEdit::default();
        self.style_font_title = TextEdit::default();
        self.style_font_body = TextEdit::default();
        self.style_font_mono = TextEdit::default();
        self.style_motion_bpm = TextEdit::new("0");
        self.style_motion_cut_frames = TextEdit::new("0");
        self.style_motion_easing = TextEdit::default();
        self.style_motion_camera = TextEdit::default();
        self.style_motion_transition = TextEdit::default();
        self.style_thumbnail = None;
        self.style_image_models = default_style_image_models("graphic");
        self.style_video_models = default_style_video_models("graphic");
        self.style_message = None;
        self.style_editor_open = true;
    }

    pub fn edit_style(&mut self, id: &str) {
        let Some(card) = self.find_style(id) else {
            return;
        };
        self.style_selected = Some(id.to_string());
        self.style_name = TextEdit::new(json_string(&card, "name"));
        self.style_en = TextEdit::new(json_string(&card, "en"));
        self.style_family = canonical_style_family(&json_string(&card, "family")).to_string();
        self.style_summary = TextEdit::new(json_string(&card, "summary"));
        self.style_image_prompt = TextEdit::new(json_string(&card, "image_prompt"));
        self.style_video_prompt = TextEdit::new(json_string(&card, "video_prompt"));
        self.style_negative = TextEdit::new(json_string(&card, "negative"));
        self.style_use_for = TextEdit::new(json_string_list(&card, "use_for"));
        self.style_aspect = TextEdit::new(json_string_list(&card, "aspect"));
        self.style_texture = TextEdit::new(json_string(&card, "texture"));
        self.style_text_policy = TextEdit::new(json_string(&card, "text_policy"));
        self.style_checks = TextEdit::new(json_string_list(&card, "checks"));
        self.style_palette_bg = TextEdit::new(json_nested_string(&card, "palette", "bg"));
        self.style_palette_ink = TextEdit::new(json_nested_string(&card, "palette", "ink"));
        self.style_palette_accent = TextEdit::new(json_nested_string(&card, "palette", "accent"));
        self.style_palette_extra = TextEdit::new(json_nested_list(&card, "palette", "extra"));
        self.style_palette_grade = TextEdit::new(json_nested_list(&card, "palette", "grade"));
        self.style_font_title = TextEdit::new(json_nested_string(&card, "fonts", "title"));
        self.style_font_body = TextEdit::new(json_nested_string(&card, "fonts", "body"));
        self.style_font_mono = TextEdit::new(json_nested_string(&card, "fonts", "mono"));
        self.style_motion_bpm = TextEdit::new(json_u32(&card, Some("motion"), "bpm").to_string());
        self.style_motion_cut_frames =
            TextEdit::new(json_u32(&card, Some("motion"), "cut_frames").to_string());
        self.style_motion_easing = TextEdit::new(json_nested_string(&card, "motion", "easing"));
        self.style_motion_camera = TextEdit::new(json_nested_string(&card, "motion", "camera"));
        self.style_motion_transition =
            TextEdit::new(json_nested_string(&card, "motion", "transition"));
        self.style_thumbnail = card
            .get("thumbnail_asset_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let image_models = json_string_values(&card, "image_model_order");
        self.style_image_models = if image_models.is_empty() {
            default_style_image_models(&self.style_family)
        } else {
            image_models
        };
        let video_models = json_string_values(&card, "video_model_order");
        self.style_video_models = if video_models.is_empty() {
            default_style_video_models(&self.style_family)
        } else {
            video_models
        };
        self.style_base = Some(card);
        self.style_message = None;
        self.style_editor_open = true;
    }

    pub fn save_style(&mut self, scope: &str) {
        let name = self.style_name.text.trim().to_owned();
        if name.is_empty() {
            self.style_message = Some("风格卡名称不能为空".into());
            return;
        }
        if scope == "project" && self.project_id.is_none() {
            self.style_message = Some("先选择一个工程".into());
            return;
        }
        if scope == "project" {
            self.library_global = false;
        }
        let base = self.style_base.clone();
        let selected_id = self.style_selected.clone();
        let builtin = base
            .as_ref()
            .and_then(|card| card.get("builtin"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let readonly = base
            .as_ref()
            .and_then(|card| card.get("readonly"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let selected_scope = base
            .as_ref()
            .and_then(|card| card.get("scope"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                let in_global = selected_id.as_deref().is_some_and(|id| {
                    self.global_styles
                        .iter()
                        .any(|card| card.get("id").and_then(Value::as_str) == Some(id))
                });
                if in_global {
                    "global".into()
                } else {
                    "project".into()
                }
            });
        let mut card = base.unwrap_or_else(|| json!({}));
        if !card.is_object() {
            card = json!({});
        }
        card["name"] = json!(name);
        card["en"] = json!(self.style_en.text.trim());
        card["family"] = json!(canonical_style_family(&self.style_family));
        card["image_model_order"] = json!(self.style_image_models);
        card["video_model_order"] = json!(self.style_video_models);
        card["summary"] = json!(self.style_summary.text.trim());
        card["image_prompt"] = json!(self.style_image_prompt.text.trim());
        card["video_prompt"] = json!(self.style_video_prompt.text.trim());
        card["negative"] = json!(self.style_negative.text.trim());
        card["use_for"] = json!(workflow::parse_string_list(&self.style_use_for.text));
        card["aspect"] = json!(workflow::parse_string_list(&self.style_aspect.text));
        card["texture"] = json!(self.style_texture.text.trim());
        card["text_policy"] = json!(self.style_text_policy.text.trim());
        card["checks"] = json!(workflow::parse_string_list(&self.style_checks.text));
        card["palette"] = json!({
            "bg": self.style_palette_bg.text.trim(),
            "ink": self.style_palette_ink.text.trim(),
            "accent": self.style_palette_accent.text.trim(),
            "extra": workflow::parse_string_list(&self.style_palette_extra.text),
            "grade": workflow::parse_string_list(&self.style_palette_grade.text),
        });
        card["fonts"] = json!({
            "title": self.style_font_title.text.trim(),
            "body": self.style_font_body.text.trim(),
            "mono": self.style_font_mono.text.trim(),
        });
        card["motion"] = json!({
            "bpm": self.style_motion_bpm.text.trim().parse::<u32>().unwrap_or(0),
            "cut_frames": self.style_motion_cut_frames.text.trim().parse::<u32>().unwrap_or(0),
            "easing": self.style_motion_easing.text.trim(),
            "camera": self.style_motion_camera.text.trim(),
            "transition": self.style_motion_transition.text.trim(),
        });
        card["thumbnail_asset_id"] = if scope == "project" {
            self.style_thumbnail
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        self.style_message = Some("保存中…".into());
        if let Some(id) = selected_id {
            if !builtin && !readonly && selected_scope == scope {
                self.request_action(Action::UpdateStyle { id, card });
                return;
            }
            if let Some(object) = card.as_object_mut() {
                object.remove("id");
            }
        }
        self.request_action(Action::CreateStyle {
            scope: scope.to_string(),
            project_id: if scope == "project" {
                self.project_id.clone()
            } else {
                None
            },
            card,
        });
    }

    pub fn delete_style(&mut self) {
        let Some(id) = self.style_selected.clone() else {
            return;
        };
        let Some(card) = self.find_style(&id) else {
            return;
        };
        if card
            .get("builtin")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || card
                .get("readonly")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        {
            self.style_message = Some("内置风格卡只读，不能删除".into());
            return;
        }
        self.style_message = Some("删除中…".into());
        self.request_action(Action::DeleteStyle { id });
    }

    pub fn find_effect(&self, id: &str) -> Option<Value> {
        self.effects
            .iter()
            .chain(self.global_effects.iter())
            .find(|effect| effect.get("id").and_then(Value::as_str) == Some(id))
            .cloned()
    }

    pub fn new_effect(&mut self) {
        self.effect_selected = None;
        self.effect_base = None;
        self.effect_editor_open = true;
        self.effect_name = TextEdit::default();
        self.effect_category = TextEdit::default();
        self.effect_summary = TextEdit::default();
        self.effect_renderer = TextEdit::new("fade");
        self.effect_tags = TextEdit::default();
        self.effect_params = TextEdit::new("{}");
        self.effect_message = None;
    }

    pub fn edit_effect(&mut self, id: &str) {
        let Some(effect) = self.find_effect(id) else {
            return;
        };
        self.effect_selected = Some(id.to_string());
        self.effect_editor_open = true;
        self.effect_name = TextEdit::new(json_string(&effect, "name"));
        self.effect_category = TextEdit::new(json_string(&effect, "category"));
        self.effect_summary = TextEdit::new(json_string(&effect, "summary"));
        let renderer = json_string(&effect, "renderer");
        self.effect_renderer = TextEdit::new(if renderer.is_empty() {
            "fade".into()
        } else {
            renderer
        });
        self.effect_tags = TextEdit::new(json_string_list(&effect, "tags"));
        let params = effect.get("params").cloned().unwrap_or_else(|| json!({}));
        self.effect_params = TextEdit::new(workflow::pretty_json(&params));
        self.effect_base = Some(effect);
        self.effect_message = None;
    }

    pub fn save_effect(&mut self, scope: &str) {
        let name = self.effect_name.text.trim().to_owned();
        if name.is_empty() {
            self.effect_message = Some("特效模板名称不能为空".into());
            return;
        }
        if scope == "project" && self.project_id.is_none() {
            self.effect_message = Some("先选择一个工程".into());
            return;
        }
        if scope == "project" {
            self.library_global = false;
        }
        let params = match parse_json_object(&self.effect_params.text, "params") {
            Ok(value) => value,
            Err(error) => {
                self.effect_message = Some(error);
                return;
            }
        };
        let base = self.effect_base.clone();
        let selected_id = self.effect_selected.clone();
        let builtin = base
            .as_ref()
            .and_then(|effect| effect.get("builtin"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let readonly = base
            .as_ref()
            .and_then(|effect| effect.get("readonly"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let selected_scope = base
            .as_ref()
            .and_then(|effect| effect.get("scope"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                let in_global = selected_id.as_deref().is_some_and(|id| {
                    self.global_effects
                        .iter()
                        .any(|effect| effect.get("id").and_then(Value::as_str) == Some(id))
                });
                if in_global {
                    "global".into()
                } else {
                    "project".into()
                }
            });
        let mut card = base.unwrap_or_else(|| json!({}));
        if !card.is_object() {
            card = json!({});
        }
        card["name"] = json!(name);
        card["category"] = json!(self.effect_category.text.trim());
        card["summary"] = json!(self.effect_summary.text.trim());
        card["renderer"] = json!(self.effect_renderer.text.trim());
        card["tags"] = json!(workflow::parse_string_list(&self.effect_tags.text));
        card["params"] = params;
        self.effect_message = Some("保存中…".into());
        if let Some(id) = selected_id {
            if !builtin && !readonly && selected_scope == scope {
                self.request_action(Action::UpdateEffect { id, card });
                return;
            }
            if let Some(object) = card.as_object_mut() {
                object.remove("id");
            }
        }
        self.request_action(Action::CreateEffect {
            scope: scope.to_string(),
            project_id: if scope == "project" {
                self.project_id.clone()
            } else {
                None
            },
            card,
        });
    }

    pub fn delete_effect(&mut self) {
        let Some(id) = self.effect_selected.clone() else {
            return;
        };
        let Some(effect) = self.find_effect(&id) else {
            return;
        };
        if effect
            .get("builtin")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || effect
                .get("readonly")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        {
            self.effect_message = Some("内置特效模板只读，不能删除".into());
            return;
        }
        self.effect_message = Some("删除中…".into());
        self.request_action(Action::DeleteEffect { id });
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

    /// 从资源管理器拖入文件：Adobe 工程沿用现有解析入口，媒体文件走素材导入接口。
    pub fn import_dropped_files(&mut self, paths: &[std::path::PathBuf]) {
        self.file_drop_over = false;
        if paths.is_empty() {
            return;
        }
        if let Some(path) = paths.iter().find(|path| is_adobe_drop_path(path)) {
            self.adobe_path = TextEdit::new(path.display().to_string());
            self.submit_adobe_open();
            return;
        }
        let Some(project_id) = self.project_id.clone() else {
            self.toast = Some("先选择一个工程，再拖入素材".into());
            return;
        };
        self.toast = Some(format!("正在导入 {} 个素材…", paths.len()));
        self.request_action(Action::ImportAssets {
            project_id,
            paths: paths.to_vec(),
        });
    }

    pub fn submit_adobe_import(&mut self) {
        let Some(doc) = self.adobe_document.clone() else {
            return;
        };
        let branch_name = {
            let n = self.adobe_branch_name.text.trim();
            if n.is_empty() {
                None
            } else {
                Some(n.to_string())
            }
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

    /// 立即重新加载诊断主体、日志上传设置与运行日志（诊断页进入/手动刷新时调用）。
    pub fn refresh_diagnostics(&mut self) {
        self.diagnostics_error = None;
        self.diagnostics_logs_error = None;
        self.load_diagnostics();
        self.load_diagnostics_logs();
    }

    pub fn load_diagnostics(&mut self) {
        if !self.live {
            return;
        }
        self.diagnostics_loading = true;
        self.diagnostics_error = None;
        let client = self.client.clone();
        self.diagnostics_loader
            .request((), move |_| client.load_diagnostics());
    }

    pub fn load_diagnostics_logs(&mut self) {
        if !self.live {
            return;
        }
        self.diagnostics_logs_loading = true;
        self.diagnostics_logs_error = None;
        let client = self.client.clone();
        self.diagnostics_logs_loader
            .request((), move |_| client.load_diagnostics_logs());
    }

    fn apply_diagnostics_result(
        &mut self,
        result: Result<(Diagnostics, Option<LogUploadSettings>), String>,
    ) {
        self.diagnostics_loading = false;
        match result {
            Ok((diagnostics, settings)) => {
                self.diagnostics = Some(diagnostics);
                self.diagnostics_error = None;
                if let Some(settings) = settings {
                    if !self.log_upload_loaded {
                        self.log_upload_url = TextEdit::new(settings.url.clone());
                        self.log_upload_loaded = true;
                    }
                    self.log_upload_settings = Some(settings);
                }
            }
            Err(error) => {
                self.diagnostics_error = Some(error);
            }
        }
    }

    fn apply_diagnostics_logs_result(&mut self, result: Result<DiagnosticsLogsResponse, String>) {
        self.diagnostics_logs_loading = false;
        match result {
            Ok(logs) => {
                self.diagnostics_logs = Some(logs);
                self.diagnostics_logs_error = None;
            }
            Err(error) => {
                self.diagnostics_logs_error = Some(error);
            }
        }
    }

    pub fn start_refresh(&mut self) {
        if !self.live {
            return;
        }
        if self.tab == Tab::Config
            && self.config_cat == ConfigCat::Diagnostics
            && self.diagnostics.is_none()
            && !self.diagnostics_loading
            && self.diagnostics_error.is_none()
        {
            self.load_diagnostics();
        }
        let req = FetchRequest {
            tab: self.tab.id().into(),
            project_id: self.project_id.clone(),
            platform_id: self.platform_id.clone(),
            agent_session_id: self.agent_session_id.clone(),
            config_cat: self.config_cat.id().into(),
            workflow_id: self.workflow_id.clone(),
            library_global: self.library_global,
        };
        let client = self.client.clone();
        self.loading = true;
        self.refresh
            .request(req, move |req| client.load_snapshot(&req));
    }

    fn begin_service_boot(&mut self, waker: Waker) {
        if !self.live {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.service_booting = true;
        self.service_error = None;
        self.service_boot_rx = Some(rx);
        self.loading = true;
        let client = self.client.clone();
        let result = std::thread::Builder::new()
            .name("sdw-service-boot".into())
            .spawn(move || {
                let result = ensure_service_connection(&client);
                let _ = tx.send(result);
                waker();
            });
        if let Err(error) = result {
            self.service_booting = false;
            self.service_boot_rx = None;
            self.loading = false;
            self.service_error = Some(format!("无法启动服务连接线程：{error}"));
        }
    }

    pub fn retry_service_boot(&mut self) {
        if let Some(waker) = self.service_waker.clone() {
            self.begin_service_boot(waker);
        }
    }

    fn start_agent_progress_stream(&mut self) {
        if !self.live || self.agent_live_rx.is_some() {
            return;
        }
        let Some(waker) = self.service_waker.clone() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.agent_live_rx = Some(rx);
        let client = self.client.clone();
        let wake = move || waker();
        std::thread::spawn(move || {
            loop {
                if !client.stream_agent_events(&tx, &wake) {
                    break;
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
    }

    fn finish_service_boot(&mut self, result: Result<(), String>) -> bool {
        self.service_boot_rx = None;
        self.service_booting = false;
        match result {
            Ok(()) => {
                self.service_error = None;
                self.action_error = None;
                self.loading = true;
                self.start_agent_progress_stream();
                self.start_refresh();
            }
            Err(error) => {
                self.loading = false;
                self.service_error = Some(error.clone());
                self.action_error = Some(error);
            }
        }
        true
    }

    pub fn adjust_layout(&mut self, f: impl FnOnce(&mut LayoutPrefs)) {
        f(&mut self.layout);
        self.layout.clamp();
        self.layout_dirty = true;
        self.layout_message = Some("布局已修改，保存后写入统一配置".into());
    }

    pub fn save_layout(&mut self) {
        let mut value = self
            .desktop_config
            .clone()
            .and_then(|config| config.as_object().cloned())
            .unwrap_or_default();
        value.insert("layout".into(), self.layout.to_value());
        self.layout_message = Some("正在保存布局…".into());
        self.request_action(Action::SaveDesktopConfig {
            value: Value::Object(value),
        });
    }

    pub fn reset_layout(&mut self) {
        self.layout = LayoutPrefs::default();
        self.layout_dirty = true;
        self.save_layout();
    }

    pub fn save_cost_confirmation(&mut self, enabled: bool) {
        if self.action_pending {
            return;
        }
        if !self.live {
            self.cost_confirmation_enabled = enabled;
        }
        self.request_action(Action::SaveCostConfirmation { enabled });
    }

    pub fn save_close_behavior(&mut self, tray: bool) {
        self.request_action(Action::SaveCloseBehavior { tray });
    }

    pub fn save_agent_send_mode(&mut self, mode: &str) {
        let mode = if mode == "enter" {
            "enter"
        } else {
            "ctrl_enter"
        };
        if self.agent_send_mode() == mode {
            return;
        }
        self.request_action(Action::SaveAgentSendMode {
            mode: mode.to_string(),
        });
    }

    pub fn agent_send_mode(&self) -> &'static str {
        if self
            .desktop_config
            .as_ref()
            .and_then(|value| value.get("agent_send_mode"))
            .and_then(Value::as_str)
            == Some("enter")
        {
            "enter"
        } else {
            "ctrl_enter"
        }
    }

    pub fn agent_enter_sends(&self) -> bool {
        self.agent_send_mode() == "enter"
    }

    pub fn mobile_update_available(&self, latest: &str) -> bool {
        self.mobile_client && version_is_newer(latest, &self.mobile_version)
    }

    pub fn save_review_auto_approve(&mut self, auto_approve: bool) {
        if self.action_pending || self.review_auto_approve == auto_approve {
            return;
        }
        self.request_action(Action::SaveReviewConfig { auto_approve });
    }

    pub fn save_review_auto_check(&mut self, enabled: bool) {
        if self.action_pending || self.review_auto_check == enabled {
            return;
        }
        self.request_action(Action::SaveReviewAutoCheck { enabled });
    }

    fn next_optimistic_id(&mut self, prefix: &str) -> String {
        self.optimistic_seq = self.optimistic_seq.wrapping_add(1);
        let id = format!("local-{prefix}-{}", self.optimistic_seq);
        self.optimistic_temp_id = Some(id.clone());
        id
    }

    fn recompute_review_summary(&mut self) {
        let count = |state: &str| {
            self.assets
                .iter()
                .filter(|asset| asset.review_state == state)
                .count() as u64
        };
        self.review_summary = ReviewSummary {
            pending: count("pending"),
            approved: count("approved"),
            rejected: count("rejected"),
            rework: count("rework"),
            total: self.assets.len() as u64,
        };
    }

    fn apply_review_optimistically(&mut self, ids: &[String], action: &str) {
        if !matches!(action, "approve" | "reject" | "rework") {
            return;
        }
        let target = match action {
            "approve" => "approved",
            "reject" => "rejected",
            _ => "rework",
        };
        for asset in &mut self.assets {
            if ids.contains(&asset.id) {
                asset.review_state = target.to_string();
            }
        }
        self.recompute_review_summary();
    }

    fn optimistic_character_from_card(
        value: &Value,
        id: String,
        scope: &str,
        project_id: Option<String>,
    ) -> CharacterCard {
        let mut parsed = serde_json::from_value::<CharacterCard>(value.clone()).unwrap_or_default();
        parsed.id = id;
        parsed.scope = scope.to_string();
        parsed.project_id = project_id;
        parsed
    }

    fn restore_optimistic(&mut self, rollback: OptimisticRollback) {
        if let Some(value) = rollback.projects {
            self.projects = value;
        }
        if let Some(value) = rollback.project_id {
            self.project_id = value;
        }
        if let Some(value) = rollback.assets {
            self.assets = value;
        }
        if let Some(value) = rollback.review_summary {
            self.review_summary = value;
        }
        if let Some(value) = rollback.jobs {
            self.jobs = value;
        }
        if let Some(value) = rollback.episodes {
            self.episodes = value;
        }
        if let Some(value) = rollback.characters {
            self.characters = value;
        }
        if let Some(value) = rollback.global_characters {
            self.global_characters = value;
        }
        if let Some(value) = rollback.styles {
            self.styles = value;
        }
        if let Some(value) = rollback.global_styles {
            self.global_styles = value;
        }
        if let Some(value) = rollback.effects {
            self.effects = value;
        }
        if let Some(value) = rollback.global_effects {
            self.global_effects = value;
        }
        if let Some(value) = rollback.workflows {
            self.workflows = value;
        }
        if let Some(value) = rollback.global_workflows {
            self.global_workflows = value;
        }
        if let Some(value) = rollback.workflow_runs {
            self.workflow_runs = value;
        }
        if let Some(value) = rollback.timeline_doc {
            self.timeline_doc = value;
        }
        if let Some(value) = rollback.timeline_dirty {
            self.timeline_dirty = value;
        }
        if let Some(value) = rollback.timeline_message {
            self.timeline_message = value;
        }
        if let Some(value) = rollback.blockout_scene {
            self.blockout_scene = value;
        }
        if let Some(value) = rollback.blockout_dirty {
            self.blockout_dirty = value;
        }
        if let Some(value) = rollback.blockout_message {
            self.blockout_message = value;
        }
        if let Some(value) = rollback.review_picked {
            self.review_picked = value;
        }
        if let Some(value) = rollback.review_detail_id {
            self.review_detail_id = value;
        }
        if let Some(value) = rollback.review_rework_ids {
            self.review_rework_ids = value;
        }
        if let Some(value) = rollback.review_rework_note {
            self.review_rework_note = value;
        }
        if let Some(value) = rollback.review_rework_fields {
            self.review_rework_fields = value;
        }
        if let Some(value) = rollback.review_rework_extra {
            self.review_rework_extra = value;
        }
        if let Some(value) = rollback.review_auto_approve {
            self.review_auto_approve = value;
        }
        if let Some(value) = rollback.review_auto_check {
            self.review_auto_check = value;
        }
        if let Some(value) = rollback.cost_confirmation_enabled {
            self.cost_confirmation_enabled = value;
        }
        if let Some(value) = rollback.desktop_config {
            self.desktop_config = value;
        }
        if let Some(value) = rollback.layout {
            self.layout = value;
        }
        if let Some(value) = rollback.layout_dirty {
            self.layout_dirty = value;
        }
        if let Some(value) = rollback.layout_message {
            self.layout_message = value;
        }
        if let Some(value) = rollback.job_prompt {
            self.job_prompt = value;
        }
        if let Some(value) = rollback.job_selected {
            self.job_selected = value;
        }
        if let Some(value) = rollback.job_retry_open {
            self.job_retry_open = value;
        }
        if let Some(value) = rollback.job_retry_original {
            self.job_retry_original = value;
        }
        if let Some(value) = rollback.job_retry_fields {
            self.job_retry_fields = value;
        }
        if let Some(value) = rollback.episode_selected {
            self.episode_selected = value;
        }
        if let Some(value) = rollback.episode_editor_open {
            self.episode_editor_open = value;
        }
        if let Some(value) = rollback.episode_message {
            self.episode_message = value;
        }
        if let Some(value) = rollback.character_selected {
            self.character_selected = value;
        }
        if let Some(value) = rollback.character_editor_open {
            self.character_editor_open = value;
        }
        if let Some(value) = rollback.character_message {
            self.character_message = value;
        }
        if let Some(value) = rollback.style_selected {
            self.style_selected = value;
        }
        if let Some(value) = rollback.style_editor_open {
            self.style_editor_open = value;
        }
        if let Some(value) = rollback.style_message {
            self.style_message = value;
        }
        if let Some(value) = rollback.effect_selected {
            self.effect_selected = value;
        }
        if let Some(value) = rollback.effect_editor_open {
            self.effect_editor_open = value;
        }
        if let Some(value) = rollback.effect_message {
            self.effect_message = value;
        }
        if let Some(value) = rollback.workflow_id {
            self.workflow_id = value;
        }
        if let Some(value) = rollback.workflow_editor_open {
            self.workflow_editor_open = value;
        }
        if let Some(value) = rollback.workflow_new {
            self.workflow_new = value;
        }
        if let Some(value) = rollback.workflow_doc {
            self.workflow_doc = value;
        }
        if let Some(value) = rollback.workflow_dirty {
            self.workflow_dirty = value;
        }
        if let Some(value) = rollback.workflow_message {
            self.workflow_message = value;
        }
        if let Some(value) = rollback.creative_message {
            self.creative_message = value;
        }
        if let Some(value) = rollback.creative_editor_open {
            self.creative_editor_open = value;
        }
        if let Some(value) = rollback.agent_detail {
            self.agent_detail = value;
        }
        if let Some(value) = rollback.agent_run {
            self.agent_run = value;
        }
        if let Some(value) = rollback.agent_input {
            self.agent_input = value;
        }
        if let Some(value) = rollback.agent_pending_user {
            self.agent_pending_user = value;
        }
        if let Some(value) = rollback.agent_auto_send {
            self.agent_auto_send = value;
        }
        self.optimistic_temp_id = None;
    }

    fn begin_optimistic(&mut self, action: &Action) -> Option<OptimisticRollback> {
        match action {
            Action::ReviewAsset {
                asset_id, action, ..
            } => {
                let mut rollback = OptimisticRollback {
                    assets: Some(self.assets.clone()),
                    review_summary: Some(self.review_summary.clone()),
                    review_detail_id: Some(self.review_detail_id.clone()),
                    ..OptimisticRollback::default()
                };
                if action == "rework" {
                    rollback.review_picked = Some(self.review_picked.clone());
                    rollback.review_rework_ids = Some(self.review_rework_ids.clone());
                    rollback.review_rework_note = Some(self.review_rework_note.clone());
                    rollback.review_rework_fields = Some(self.review_rework_fields.clone());
                    rollback.review_rework_extra = Some(self.review_rework_extra.clone());
                }
                self.apply_review_optimistically(std::slice::from_ref(asset_id), action);
                if action == "rework" {
                    self.close_review_rework();
                }
                Some(rollback)
            }
            Action::BatchReview {
                asset_ids, action, ..
            } => {
                let rollback = OptimisticRollback {
                    assets: Some(self.assets.clone()),
                    review_summary: Some(self.review_summary.clone()),
                    review_picked: Some(self.review_picked.clone()),
                    review_detail_id: Some(self.review_detail_id.clone()),
                    review_rework_ids: Some(self.review_rework_ids.clone()),
                    review_rework_note: Some(self.review_rework_note.clone()),
                    review_rework_fields: Some(self.review_rework_fields.clone()),
                    review_rework_extra: Some(self.review_rework_extra.clone()),
                    ..OptimisticRollback::default()
                };
                self.apply_review_optimistically(asset_ids, action);
                self.review_picked.clear();
                if action == "rework" {
                    self.close_review_rework();
                }
                Some(rollback)
            }
            Action::UpdateProjectCreative { id, creative } => {
                let rollback = OptimisticRollback {
                    projects: Some(self.projects.clone()),
                    creative_message: Some(self.creative_message.clone()),
                    creative_editor_open: Some(self.creative_editor_open),
                    ..OptimisticRollback::default()
                };
                if let Some(project) = self.projects.iter_mut().find(|project| project.id == *id) {
                    project.creative = creative.clone();
                }
                self.creative_message = Some("已保存".into());
                self.creative_editor_open = false;
                Some(rollback)
            }
            Action::UpdateProjectStatus { id, status } => {
                let rollback = OptimisticRollback {
                    projects: Some(self.projects.clone()),
                    ..OptimisticRollback::default()
                };
                if let Some(project) = self.projects.iter_mut().find(|project| project.id == *id) {
                    project.status = status.clone();
                }
                Some(rollback)
            }
            Action::CreateJob {
                project_id,
                kind,
                input,
            } => {
                let rollback = OptimisticRollback {
                    jobs: Some(self.jobs.clone()),
                    job_prompt: Some(self.job_prompt.clone()),
                    job_selected: Some(self.job_selected.clone()),
                    job_retry_open: Some(self.job_retry_open),
                    ..OptimisticRollback::default()
                };
                let id = self.next_optimistic_id("job");
                let now = epoch_ms();
                self.jobs.insert(
                    0,
                    Job {
                        id: id.clone(),
                        project_id: project_id.clone(),
                        kind: kind.clone(),
                        state: "queued".into(),
                        attempt: 0,
                        error: None,
                        created_at: now,
                        updated_at: now,
                        input: input.clone(),
                        output: Value::Null,
                    },
                );
                self.job_selected = Some(id);
                self.job_retry_open = false;
                self.job_prompt.replace_text("");
                Some(rollback)
            }
            Action::CancelJob { id } => {
                let rollback = OptimisticRollback {
                    jobs: Some(self.jobs.clone()),
                    ..OptimisticRollback::default()
                };
                if let Some(job) = self.jobs.iter_mut().find(|job| job.id == *id)
                    && matches!(job.state.as_str(), "queued" | "running")
                {
                    job.state = "cancelled".into();
                }
                Some(rollback)
            }
            Action::RetryJob { id, input } => {
                let rollback = OptimisticRollback {
                    jobs: Some(self.jobs.clone()),
                    job_selected: Some(self.job_selected.clone()),
                    job_retry_open: Some(self.job_retry_open),
                    job_retry_original: Some(self.job_retry_original.clone()),
                    job_retry_fields: Some(self.job_retry_fields.clone()),
                    ..OptimisticRollback::default()
                };
                if let Some(original) = self.jobs.iter().find(|job| job.id == *id).cloned() {
                    let id = self.next_optimistic_id("job");
                    let now = epoch_ms();
                    self.jobs.insert(
                        0,
                        Job {
                            id: id.clone(),
                            project_id: original.project_id,
                            kind: original.kind,
                            state: "queued".into(),
                            attempt: 0,
                            error: None,
                            created_at: now,
                            updated_at: now,
                            input: input.clone().unwrap_or(original.input),
                            output: Value::Null,
                        },
                    );
                    self.job_selected = Some(id);
                    self.job_retry_open = false;
                }
                Some(rollback)
            }
            Action::CreateEpisode {
                project_id,
                number,
                title,
                summary,
                status,
            } => {
                let rollback = OptimisticRollback {
                    episodes: Some(self.episodes.clone()),
                    episode_selected: Some(self.episode_selected.clone()),
                    episode_editor_open: Some(self.episode_editor_open),
                    episode_message: Some(self.episode_message.clone()),
                    ..OptimisticRollback::default()
                };
                let id = self.next_optimistic_id("episode");
                let now = epoch_ms();
                self.episodes.push(Episode {
                    id: id.clone(),
                    project_id: project_id.clone(),
                    number: number.unwrap_or(0),
                    title: title.clone(),
                    summary: summary.clone(),
                    status: status.clone(),
                    created_at: now,
                    updated_at: now,
                });
                self.episode_selected = Some(id);
                self.episode_editor_open = false;
                self.episode_message = Some("已添加集数".into());
                Some(rollback)
            }
            Action::UpdateEpisode {
                id,
                number,
                title,
                summary,
                status,
            } => {
                let rollback = OptimisticRollback {
                    episodes: Some(self.episodes.clone()),
                    episode_selected: Some(self.episode_selected.clone()),
                    episode_editor_open: Some(self.episode_editor_open),
                    episode_message: Some(self.episode_message.clone()),
                    ..OptimisticRollback::default()
                };
                if let Some(episode) = self.episodes.iter_mut().find(|episode| episode.id == *id) {
                    if let Some(number) = number {
                        episode.number = *number;
                    }
                    episode.title = title.clone();
                    episode.summary = summary.clone();
                    episode.status = status.clone();
                    episode.updated_at = epoch_ms();
                }
                self.episode_selected = Some(id.clone());
                self.episode_editor_open = false;
                self.episode_message = Some("已更新集数".into());
                Some(rollback)
            }
            Action::DeleteEpisode { id } => {
                let rollback = OptimisticRollback {
                    episodes: Some(self.episodes.clone()),
                    episode_selected: Some(self.episode_selected.clone()),
                    episode_editor_open: Some(self.episode_editor_open),
                    episode_message: Some(self.episode_message.clone()),
                    ..OptimisticRollback::default()
                };
                self.episodes.retain(|episode| episode.id != *id);
                if self.episode_selected.as_deref() == Some(id.as_str()) {
                    self.episode_selected = None;
                    self.episode_editor_open = false;
                }
                self.episode_message = Some("已删除集数".into());
                Some(rollback)
            }
            Action::CreateCharacter {
                scope,
                project_id,
                card,
            } => {
                let rollback = OptimisticRollback {
                    characters: Some(self.characters.clone()),
                    global_characters: Some(self.global_characters.clone()),
                    character_selected: Some(self.character_selected.clone()),
                    character_editor_open: Some(self.character_editor_open),
                    character_message: Some(self.character_message.clone()),
                    ..OptimisticRollback::default()
                };
                let id = self.next_optimistic_id("character");
                let created = Self::optimistic_character_from_card(
                    card,
                    id.clone(),
                    scope,
                    project_id.clone(),
                );
                if scope == "global" {
                    self.global_characters.push(created);
                } else {
                    self.characters.push(created);
                }
                self.character_selected = Some(id);
                self.character_editor_open = false;
                self.character_message = Some("已保存角色卡".into());
                Some(rollback)
            }
            Action::UpdateCharacter { id, card } => {
                let rollback = OptimisticRollback {
                    characters: Some(self.characters.clone()),
                    global_characters: Some(self.global_characters.clone()),
                    character_selected: Some(self.character_selected.clone()),
                    character_editor_open: Some(self.character_editor_open),
                    character_message: Some(self.character_message.clone()),
                    ..OptimisticRollback::default()
                };
                let parsed =
                    serde_json::from_value::<CharacterCard>(card.clone()).unwrap_or_default();
                if let Some(existing) = self
                    .characters
                    .iter_mut()
                    .chain(self.global_characters.iter_mut())
                    .find(|existing| existing.id == *id)
                {
                    existing.name = parsed.name;
                    existing.appearance = parsed.appearance;
                    existing.wardrobe = parsed.wardrobe;
                    existing.consistency = parsed.consistency;
                    existing.negative = parsed.negative;
                    existing.ref_asset_ids = parsed.ref_asset_ids;
                    existing.turnaround_asset_ids = parsed.turnaround_asset_ids;
                    existing.thumbnail_asset_id = parsed.thumbnail_asset_id;
                    existing.has_thumbnail = existing.thumbnail_asset_id.is_some();
                }
                self.character_selected = Some(id.clone());
                self.character_editor_open = false;
                self.character_message = Some("角色卡已保存".into());
                Some(rollback)
            }
            Action::DeleteCharacter { id } => {
                let rollback = OptimisticRollback {
                    characters: Some(self.characters.clone()),
                    global_characters: Some(self.global_characters.clone()),
                    character_selected: Some(self.character_selected.clone()),
                    character_editor_open: Some(self.character_editor_open),
                    character_message: Some(self.character_message.clone()),
                    ..OptimisticRollback::default()
                };
                self.characters.retain(|card| card.id != *id);
                self.global_characters.retain(|card| card.id != *id);
                if self.character_selected.as_deref() == Some(id.as_str()) {
                    self.character_selected = None;
                    self.character_editor_open = false;
                }
                self.character_message = Some("角色卡已删除".into());
                Some(rollback)
            }
            Action::CreateStyle {
                scope,
                project_id,
                card,
            } => {
                let rollback = OptimisticRollback {
                    styles: Some(self.styles.clone()),
                    global_styles: Some(self.global_styles.clone()),
                    style_selected: Some(self.style_selected.clone()),
                    style_editor_open: Some(self.style_editor_open),
                    style_message: Some(self.style_message.clone()),
                    ..OptimisticRollback::default()
                };
                let id = self.next_optimistic_id("style");
                let mut created = card.clone();
                if let Some(object) = created.as_object_mut() {
                    object.insert("id".into(), Value::String(id.clone()));
                    object.insert("scope".into(), Value::String(scope.clone()));
                    object.insert(
                        "project_id".into(),
                        project_id.clone().map(Value::String).unwrap_or(Value::Null),
                    );
                }
                if scope == "global" {
                    self.global_styles.push(created);
                } else {
                    self.styles.push(created);
                }
                self.style_selected = Some(id);
                self.style_editor_open = false;
                self.style_message = Some("风格卡已保存".into());
                Some(rollback)
            }
            Action::UpdateStyle { id, card } => {
                let rollback = OptimisticRollback {
                    styles: Some(self.styles.clone()),
                    global_styles: Some(self.global_styles.clone()),
                    style_selected: Some(self.style_selected.clone()),
                    style_editor_open: Some(self.style_editor_open),
                    style_message: Some(self.style_message.clone()),
                    ..OptimisticRollback::default()
                };
                if let Some(existing) = self
                    .styles
                    .iter_mut()
                    .chain(self.global_styles.iter_mut())
                    .find(|card| card.get("id").and_then(Value::as_str) == Some(id.as_str()))
                {
                    *existing = card.clone();
                    if let Some(object) = existing.as_object_mut() {
                        object.insert("id".into(), Value::String(id.clone()));
                    }
                }
                self.style_selected = Some(id.clone());
                self.style_editor_open = false;
                self.style_message = Some("风格卡已保存".into());
                Some(rollback)
            }
            Action::DeleteStyle { id } => {
                let rollback = OptimisticRollback {
                    styles: Some(self.styles.clone()),
                    global_styles: Some(self.global_styles.clone()),
                    style_selected: Some(self.style_selected.clone()),
                    style_editor_open: Some(self.style_editor_open),
                    style_message: Some(self.style_message.clone()),
                    ..OptimisticRollback::default()
                };
                self.styles
                    .retain(|card| card.get("id").and_then(Value::as_str) != Some(id.as_str()));
                self.global_styles
                    .retain(|card| card.get("id").and_then(Value::as_str) != Some(id.as_str()));
                if self.style_selected.as_deref() == Some(id.as_str()) {
                    self.style_selected = None;
                    self.style_editor_open = false;
                }
                self.style_message = Some("风格卡已删除".into());
                Some(rollback)
            }
            Action::CreateEffect {
                scope,
                project_id,
                card,
            } => {
                let rollback = OptimisticRollback {
                    effects: Some(self.effects.clone()),
                    global_effects: Some(self.global_effects.clone()),
                    effect_selected: Some(self.effect_selected.clone()),
                    effect_editor_open: Some(self.effect_editor_open),
                    effect_message: Some(self.effect_message.clone()),
                    ..OptimisticRollback::default()
                };
                let id = self.next_optimistic_id("effect");
                let mut created = card.clone();
                if let Some(object) = created.as_object_mut() {
                    object.insert("id".into(), Value::String(id.clone()));
                    object.insert("scope".into(), Value::String(scope.clone()));
                    object.insert(
                        "project_id".into(),
                        project_id.clone().map(Value::String).unwrap_or(Value::Null),
                    );
                }
                if scope == "global" {
                    self.global_effects.push(created);
                } else {
                    self.effects.push(created);
                }
                self.effect_selected = Some(id);
                self.effect_editor_open = false;
                self.effect_message = Some("特效模板已保存".into());
                Some(rollback)
            }
            Action::UpdateEffect { id, card } => {
                let rollback = OptimisticRollback {
                    effects: Some(self.effects.clone()),
                    global_effects: Some(self.global_effects.clone()),
                    effect_selected: Some(self.effect_selected.clone()),
                    effect_editor_open: Some(self.effect_editor_open),
                    effect_message: Some(self.effect_message.clone()),
                    ..OptimisticRollback::default()
                };
                if let Some(existing) = self
                    .effects
                    .iter_mut()
                    .chain(self.global_effects.iter_mut())
                    .find(|effect| effect.get("id").and_then(Value::as_str) == Some(id.as_str()))
                {
                    *existing = card.clone();
                    if let Some(object) = existing.as_object_mut() {
                        object.insert("id".into(), Value::String(id.clone()));
                    }
                }
                self.effect_selected = Some(id.clone());
                self.effect_editor_open = false;
                self.effect_message = Some("特效模板已保存".into());
                Some(rollback)
            }
            Action::DeleteEffect { id } => {
                let rollback = OptimisticRollback {
                    effects: Some(self.effects.clone()),
                    global_effects: Some(self.global_effects.clone()),
                    effect_selected: Some(self.effect_selected.clone()),
                    effect_editor_open: Some(self.effect_editor_open),
                    effect_message: Some(self.effect_message.clone()),
                    ..OptimisticRollback::default()
                };
                self.effects
                    .retain(|effect| effect.get("id").and_then(Value::as_str) != Some(id.as_str()));
                self.global_effects
                    .retain(|effect| effect.get("id").and_then(Value::as_str) != Some(id.as_str()));
                if self.effect_selected.as_deref() == Some(id.as_str()) {
                    self.effect_selected = None;
                    self.effect_editor_open = false;
                }
                self.effect_message = Some("特效模板已删除".into());
                Some(rollback)
            }
            Action::CreateLibraryWorkflow {
                scope,
                project_id,
                name,
                doc,
            } => {
                let rollback = OptimisticRollback {
                    workflows: Some(self.workflows.clone()),
                    global_workflows: Some(self.global_workflows.clone()),
                    workflow_id: Some(self.workflow_id.clone()),
                    workflow_editor_open: Some(self.workflow_editor_open),
                    workflow_new: Some(self.workflow_new),
                    workflow_doc: Some(self.workflow_doc.clone()),
                    workflow_dirty: Some(self.workflow_dirty),
                    workflow_message: Some(self.workflow_message.clone()),
                    ..OptimisticRollback::default()
                };
                let id = self.next_optimistic_id("workflow");
                let now = epoch_ms();
                let workflow = Workflow {
                    id: id.clone(),
                    scope: scope.clone(),
                    project_id: project_id.clone(),
                    name: name.clone(),
                    doc: doc.clone(),
                    revision: 1,
                    created_at: now,
                    updated_at: now,
                    builtin: false,
                    readonly: false,
                };
                if scope == "global" {
                    self.global_workflows.push(workflow);
                } else {
                    self.workflows.push(workflow);
                }
                self.workflow_id = Some(id.clone());
                self.workflow_loaded_id = Some(id);
                self.workflow_doc = Some(doc.clone());
                self.workflow_dirty = false;
                self.workflow_new = false;
                self.workflow_editor_open = false;
                self.workflow_message = Some("工作流已保存".into());
                Some(rollback)
            }
            Action::UpdateWorkflow { id, name, doc, .. } => {
                let rollback = OptimisticRollback {
                    workflows: Some(self.workflows.clone()),
                    global_workflows: Some(self.global_workflows.clone()),
                    workflow_id: Some(self.workflow_id.clone()),
                    workflow_editor_open: Some(self.workflow_editor_open),
                    workflow_doc: Some(self.workflow_doc.clone()),
                    workflow_dirty: Some(self.workflow_dirty),
                    workflow_message: Some(self.workflow_message.clone()),
                    ..OptimisticRollback::default()
                };
                if let Some(existing) = self
                    .workflows
                    .iter_mut()
                    .chain(self.global_workflows.iter_mut())
                    .find(|workflow| workflow.id == *id)
                {
                    existing.name = name.clone();
                    existing.doc = doc.clone();
                    existing.revision += 1;
                    existing.updated_at = epoch_ms();
                }
                self.workflow_doc = Some(doc.clone());
                self.workflow_dirty = false;
                self.workflow_editor_open = false;
                self.workflow_message = Some("工作流已保存".into());
                Some(rollback)
            }
            Action::DeleteWorkflow { id } => {
                let rollback = OptimisticRollback {
                    workflows: Some(self.workflows.clone()),
                    global_workflows: Some(self.global_workflows.clone()),
                    workflow_id: Some(self.workflow_id.clone()),
                    workflow_editor_open: Some(self.workflow_editor_open),
                    workflow_doc: Some(self.workflow_doc.clone()),
                    workflow_dirty: Some(self.workflow_dirty),
                    workflow_message: Some(self.workflow_message.clone()),
                    ..OptimisticRollback::default()
                };
                self.workflows.retain(|workflow| workflow.id != *id);
                self.global_workflows.retain(|workflow| workflow.id != *id);
                if self.workflow_id.as_deref() == Some(id.as_str()) {
                    self.workflow_id = None;
                    self.workflow_doc = None;
                    self.workflow_editor_open = false;
                }
                self.workflow_message = Some("工作流已删除".into());
                Some(rollback)
            }
            Action::SaveAgentSendMode { .. } | Action::SaveCloseBehavior { .. } => {
                let rollback = OptimisticRollback {
                    desktop_config: Some(self.desktop_config.clone()),
                    ..OptimisticRollback::default()
                };
                let mut value = self
                    .desktop_config
                    .as_ref()
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                match action {
                    Action::SaveAgentSendMode { mode } => {
                        value.insert("agent_send_mode".into(), Value::String(mode.clone()));
                    }
                    Action::SaveCloseBehavior { tray } => {
                        value.insert(
                            "close_behavior".into(),
                            Value::String(if *tray { "tray" } else { "exit" }.into()),
                        );
                    }
                    _ => {}
                }
                self.desktop_config = Some(Value::Object(value));
                Some(rollback)
            }
            Action::SaveReviewConfig { auto_approve } => {
                let rollback = OptimisticRollback {
                    review_auto_approve: Some(self.review_auto_approve),
                    ..OptimisticRollback::default()
                };
                self.review_auto_approve = *auto_approve;
                Some(rollback)
            }
            Action::SaveReviewAutoCheck { enabled } => {
                let rollback = OptimisticRollback {
                    review_auto_check: Some(self.review_auto_check),
                    ..OptimisticRollback::default()
                };
                self.review_auto_check = *enabled;
                Some(rollback)
            }
            Action::SaveCostConfirmation { enabled } => {
                let rollback = OptimisticRollback {
                    cost_confirmation_enabled: Some(self.cost_confirmation_enabled),
                    ..OptimisticRollback::default()
                };
                self.cost_confirmation_enabled = *enabled;
                Some(rollback)
            }
            Action::SaveDesktopConfig { value } => {
                let rollback = OptimisticRollback {
                    desktop_config: Some(self.desktop_config.clone()),
                    layout: Some(LayoutPrefs::from_desktop_config(
                        self.desktop_config.as_ref(),
                    )),
                    layout_dirty: Some(false),
                    layout_message: Some(self.layout_message.clone()),
                    ..OptimisticRollback::default()
                };
                self.desktop_config = Some(value.clone());
                if value.get("layout").is_some() {
                    self.layout = LayoutPrefs::from_desktop_config(Some(value));
                    self.layout_dirty = false;
                    self.layout_message = Some("布局已保存".into());
                }
                Some(rollback)
            }
            Action::SaveTimeline { .. } => Some(OptimisticRollback {
                timeline_doc: Some(self.timeline_saved_doc.clone()),
                timeline_dirty: Some(false),
                timeline_message: Some(self.timeline_message.clone()),
                ..OptimisticRollback::default()
            }),
            Action::SaveBlockout { .. } => Some(OptimisticRollback {
                blockout_scene: Some(self.blockout_saved_scene.clone()),
                blockout_dirty: Some(false),
                blockout_message: Some(self.blockout_message.clone()),
                ..OptimisticRollback::default()
            }),
            Action::SendAgentMessage { .. } | Action::CreateAgentSession { .. } => {
                if matches!(action, Action::CreateAgentSession { .. }) && !self.agent_auto_send {
                    return Some(OptimisticRollback::default());
                }
                let rollback = OptimisticRollback {
                    agent_detail: Some(self.agent_detail.clone()),
                    agent_run: Some(self.agent_run.clone()),
                    agent_input: Some(self.agent_input.clone()),
                    agent_pending_user: Some(self.agent_pending_user.clone()),
                    agent_auto_send: Some(self.agent_auto_send),
                    ..OptimisticRollback::default()
                };
                match action {
                    Action::SendAgentMessage {
                        session_id,
                        content,
                    } => self.queue_agent_user_message(session_id.clone(), content.clone()),
                    Action::CreateAgentSession { .. } => {
                        let content = self.agent_pending_content.take().unwrap_or_default();
                        if !content.is_empty() {
                            self.queue_agent_user_message(String::new(), content);
                        }
                    }
                    _ => {}
                }
                self.agent_input.replace_text("");
                Some(rollback)
            }
            _ => None,
        }
    }

    fn reconcile_optimistic_result(&mut self, outcome: &ActionResult) {
        let Some(temp) = self.optimistic_temp_id.take() else {
            return;
        };
        let real = outcome
            .created_project_id
            .as_ref()
            .or(outcome.created_job_id.as_ref())
            .or(outcome.created_episode_id.as_ref())
            .or(outcome.created_character_id.as_ref())
            .or(outcome.created_style_id.as_ref())
            .or(outcome.created_effect_id.as_ref())
            .or(outcome.created_workflow_id.as_ref());
        let Some(real) = real else {
            return;
        };
        let replace = |value: &mut String| {
            if *value == temp {
                *value = real.clone();
            }
        };
        for project in &mut self.projects {
            replace(&mut project.id);
        }
        for job in &mut self.jobs {
            replace(&mut job.id);
        }
        for episode in &mut self.episodes {
            replace(&mut episode.id);
        }
        for card in self
            .characters
            .iter_mut()
            .chain(self.global_characters.iter_mut())
        {
            replace(&mut card.id);
        }
        for card in self
            .styles
            .iter_mut()
            .chain(self.global_styles.iter_mut())
            .chain(self.effects.iter_mut())
            .chain(self.global_effects.iter_mut())
        {
            if card.get("id").and_then(Value::as_str) == Some(temp.as_str())
                && let Some(object) = card.as_object_mut()
            {
                object.insert("id".into(), Value::String(real.clone()));
            }
        }
        for workflow in self
            .workflows
            .iter_mut()
            .chain(self.global_workflows.iter_mut())
        {
            replace(&mut workflow.id);
        }
        if let Some(id) = &mut self.project_id {
            replace(id);
        }
        if let Some(id) = &mut self.job_selected {
            replace(id);
        }
        if let Some(id) = &mut self.episode_selected {
            replace(id);
        }
        if let Some(id) = &mut self.character_selected {
            replace(id);
        }
        if let Some(id) = &mut self.style_selected {
            replace(id);
        }
        if let Some(id) = &mut self.effect_selected {
            replace(id);
        }
        if let Some(id) = &mut self.workflow_id {
            replace(id);
        }
        if self.workflow_loaded_id.as_deref() == Some(temp.as_str()) {
            self.workflow_loaded_id = Some(real.clone());
        }
    }

    pub fn request_action(&mut self, action: Action) {
        if matches!(action, Action::ApplyUpdate | Action::ApplyMobileUpdate) {
            self.request_update_action(action);
            return;
        }
        self.action_error = None;
        if !self.live {
            self.toast = Some("测试状态：动作未发送到服务".into());
            return;
        }
        self.optimistic_rollback = self.begin_optimistic(&action);
        self.optimistic_quiet = self.optimistic_rollback.is_some();
        self.begin_action(&action);
        let client = self.client.clone();
        self.action_loader.request(action, move |a| {
            if matches!(
                &a,
                Action::CheckUpdate | Action::ApplyUpdate | Action::ApplyMobileUpdate
            ) {
                ensure_service_connection(&client)?;
            }
            client.execute(&a)
        });
    }

    /// 一键更新所有可用目标：分别触发桌面端与移动端更新，共用各自的独立请求通道；
    /// 已经在下/安装中的目标由 request_update_action 自动跳过，不会重复提交。
    pub fn apply_all_updates(&mut self) {
        let desktop_available = self
            .update
            .as_ref()
            .and_then(|update| update.get("available"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mobile = self
            .update
            .as_ref()
            .and_then(|update| update.get("mobile"))
            .filter(|value| value.is_object());
        let mobile_version = mobile
            .and_then(|value| value.get("version"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let mobile_url = mobile
            .and_then(|value| value.get("url"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let mobile_available = self.mobile_client
            && !mobile_version.is_empty()
            && !mobile_url.is_empty()
            && self.mobile_update_available(mobile_version);
        if desktop_available {
            self.request_update_action(Action::ApplyUpdate);
        }
        if mobile_available {
            self.request_update_action(Action::ApplyMobileUpdate);
        }
    }

    /// 更新桌面端/移动端走独立后台请求，不占用全局 action_pending，也不互相阻塞。
    fn request_update_action(&mut self, action: Action) {
        self.action_error = None;
        if !self.live {
            self.toast = Some("测试状态：动作未发送到服务".into());
            return;
        }
        let target = match action {
            Action::ApplyUpdate => "desktop",
            Action::ApplyMobileUpdate => "mobile",
            _ => return,
        };
        if self.update_applying_targets.contains(target)
            || self.update_installing_targets.contains(target)
        {
            return;
        }
        self.update_applying_targets.insert(target.to_string());
        let client = self.client.clone();
        let loader = if target == "desktop" {
            &mut self.update_desktop_loader
        } else {
            &mut self.update_mobile_loader
        };
        loader.request(action, move |a| {
            ensure_service_connection(&client)?;
            client.execute(&a)
        });
    }

    fn begin_action(&mut self, action: &Action) {
        self.action_pending = true;
        self.agent_sending = matches!(action, Action::SendAgentMessage { .. });
        self.agent_code_pending = match action {
            Action::ExecuteAgentCode { key, .. } => Some(key.clone()),
            _ => None,
        };
        if self.agent_sending {
            self.agent_cancelling = false;
        }
        self.retrying_job_id = match action {
            Action::RetryJob { id, .. } => Some(id.clone()),
            _ => None,
        };
        self.update_checking = matches!(action, Action::CheckUpdate);
    }

    fn finish_action(&mut self) {
        self.action_pending = false;
        self.agent_sending = false;
        self.agent_cancelling = false;
        self.agent_code_pending = None;
        self.retrying_job_id = None;
        self.update_checking = false;
        self.optimistic_quiet = false;
        self.optimistic_rollback = None;
        self.optimistic_temp_id = None;
    }

    fn apply_update_result(&mut self, target: &str, result: Result<ActionResult, String>) {
        self.update_applying_targets.remove(target);
        match result {
            Ok(outcome) => {
                if outcome.update_install_started
                    && let Some(installed) = outcome.update_install_target
                {
                    self.update_installing_targets.insert(installed);
                }
                if let Some(message) = outcome.message {
                    self.toast = Some(message);
                }
            }
            Err(error) => {
                self.action_error = Some(error);
                self.start_refresh();
            }
        }
    }

    pub fn apply_snapshot(&mut self, snap: Snapshot) {
        let snapshot_project = snap.project_id.clone();
        let jobs_context_changed = self.jobs_context != snapshot_project;
        self.health = snap.health;
        self.projects = snap.projects;
        let prev_project = self.project_id.clone();
        self.project_id = snap.project_id;
        if prev_project.is_some() && prev_project != self.project_id {
            self.reset_project_editors();
        }
        self.assets = snap.assets;
        let is_frame_asset = |id: &str| {
            self.assets
                .iter()
                .any(|asset| asset.id == id && matches!(asset.kind.as_str(), "image" | "video"))
        };
        if self
            .job_first_frame_id
            .as_deref()
            .is_some_and(|id| !is_frame_asset(id))
        {
            self.job_first_frame_id = None;
        }
        if self
            .job_last_frame_id
            .as_deref()
            .is_some_and(|id| !is_frame_asset(id))
        {
            self.job_last_frame_id = None;
        }
        if self.job_base_asset_id.as_deref().is_some_and(|id| {
            !self
                .assets
                .iter()
                .any(|asset| asset.id == id && asset.kind == "image")
        }) {
            self.job_base_asset_id = None;
        }
        self.review_summary = snap.review_summary.unwrap_or_default();
        self.branches = snap.branches;
        self.timeline = snap.timeline;
        self.jobs = snap.jobs;
        self.jobs_context = snapshot_project;
        self.notify_job_snapshot(jobs_context_changed);
        self.episodes = snap.episodes;
        if self
            .episode_selected
            .as_ref()
            .is_some_and(|id| !self.episodes.iter().any(|episode| &episode.id == id))
        {
            self.episode_selected = None;
            self.episode_editor_open = false;
        }
        if self
            .job_selected
            .as_ref()
            .is_some_and(|id| !self.jobs.iter().any(|job| &job.id == id))
        {
            self.job_selected = None;
            self.job_retry_open = false;
            self.job_retry_original = None;
            self.job_retry_fields.clear();
        }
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
        // 诊断数据走独立 loader；快照里没有带这一页数据时不能把已加载的诊断清空。
        if let Some(diagnostics) = snap.diagnostics {
            self.diagnostics = Some(diagnostics);
            self.diagnostics_error = None;
        }
        if let Some(logs) = snap.diagnostics_logs {
            self.diagnostics_logs = Some(logs);
            self.diagnostics_logs_error = None;
        }
        if let Some(settings) = snap.log_upload_settings {
            if !self.log_upload_loaded {
                self.log_upload_url = TextEdit::new(settings.url.clone());
                self.log_upload_loaded = true;
            }
            self.log_upload_settings = Some(settings);
        }
        self.agent_tools = snap.agent_tools;
        self.agent_approval = snap.agent_approval;
        self.desktop_config = snap.desktop_config;
        self.review_auto_approve = snap.review_auto_approve;
        self.review_auto_check = snap.review_auto_check;
        if !self.layout_dirty {
            self.layout = LayoutPrefs::from_desktop_config(self.desktop_config.as_ref());
        }
        self.usage = snap.usage;
        self.budget = snap.budget;
        self.devices = snap.devices;
        self.p2p = snap.p2p;
        self.update = snap.update;
        self.styles = snap.styles;
        self.global_styles = snap.global_styles;
        self.effects = snap.effects;
        self.global_effects = snap.global_effects;
        self.workflows = snap.workflows;
        self.global_workflows = snap.global_workflows;
        self.workflow_runs = snap.workflow_runs;
        self.characters = snap.characters;
        self.global_characters = snap.global_characters;
        if let Some(id) = &self.character_selected
            && !self
                .characters
                .iter()
                .chain(self.global_characters.iter())
                .any(|card| &card.id == id)
        {
            self.character_selected = None;
        }
        if let Some(id) = &self.style_selected
            && !self
                .styles
                .iter()
                .chain(self.global_styles.iter())
                .any(|card| card.get("id").and_then(Value::as_str) == Some(id.as_str()))
        {
            self.style_selected = None;
            self.style_base = None;
            self.style_editor_open = false;
        }
        if let Some(id) = &self.effect_selected
            && !self
                .effects
                .iter()
                .chain(self.global_effects.iter())
                .any(|effect| effect.get("id").and_then(Value::as_str) == Some(id.as_str()))
        {
            self.effect_selected = None;
            self.effect_base = None;
            self.effect_editor_open = false;
        }
        self.agent_sessions = snap.agent_sessions;
        let prev_session = self.agent_session_id.clone();
        self.agent_session_id = snap.agent_session_id;
        if prev_session != self.agent_session_id && !self.agent_auto_send {
            self.agent_run = None;
            self.agent_run_expanded = false;
            self.agent_tool_expanded.clear();
            self.agent_tool_detail_expanded.clear();
            self.agent_user_ask = None;
            self.agent_ask_selected.clear();
            self.agent_ask_submitting = false;
            self.agent_cancelling = false;
            self.agent_drag_over = false;
        }
        self.agent_detail = snap.agent_detail;
        let previous_ask_id = self.agent_user_ask.as_ref().map(|ask| ask.id.clone());
        let next_ask_id = snap.agent_user_ask.as_ref().map(|ask| ask.id.clone());
        if previous_ask_id != next_ask_id {
            self.agent_ask_selected.clear();
        }
        self.agent_user_ask = snap.agent_user_ask;
        if let Some(ask) = &self.agent_user_ask {
            let values: HashSet<&str> = ask
                .options
                .iter()
                .map(|option| option.value.as_str())
                .collect();
            self.agent_ask_selected
                .retain(|value| values.contains(value.as_str()));
        } else {
            self.agent_ask_selected.clear();
            self.agent_ask_submitting = false;
        }
        self.cost_pending = snap.cost_pending;
        self.cost_confirmation_enabled = snap.cost_confirmation_enabled;
        let clear_pending = self.agent_pending_user.as_ref().is_some_and(|pending| {
            if self.agent_session_id.as_deref() != Some(pending.session_id.as_str()) {
                return false;
            }
            let persisted = self.agent_detail.as_ref().is_some_and(|detail| {
                detail.messages.iter().any(|message| {
                    message.role == "user"
                        && message.content == pending.content
                        && message.created_at >= pending.created_at
                })
            });
            persisted || !self.agent_sending
        });
        if clear_pending {
            self.agent_pending_user = None;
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
            self.timeline_autosave_at = None;
            self.timeline_save_submitted = None;
            self.timeline_last_failed_save = None;
            self.timeline_undo.clear();
            self.timeline_redo.clear();
            self.selected_clip_id = None;
            self.playhead_ms = 0;
            self.timeline_scrub_pending = None;
            self.timeline_scrub_due = None;
            self.timeline_scrub_active = false;
            self.publish_timeline_playhead_live();
            self.timeline_message = None;
            self.timeline_doc = None;
            self.timeline_saved_doc = None;
        }
        if let Some(mut raw) = snap.timeline_raw_doc
            && (!self.timeline_dirty || self.timeline_doc.is_none())
        {
            timeline::normalize(&mut raw);
            self.timeline_saved_doc = Some(raw.clone());
            self.timeline_doc = Some(raw);
            self.timeline_dirty = false;
            self.timeline_autosave_at = None;
            self.timeline_last_failed_save = None;
        }

        // 白模场景
        if let Some(mut raw) = snap.blockout_raw_scene
            && (!self.blockout_dirty || self.blockout_scene.is_none())
        {
            if !raw.is_object() {
                raw = json!({});
            }
            self.blockout_selected = self.blockout_selected.clone().filter(|id| {
                raw.get("objects")
                    .and_then(Value::as_array)
                    .is_some_and(|o| {
                        o.iter()
                            .any(|x| x.get("id").and_then(Value::as_str) == Some(id.as_str()))
                    })
            });
            self.blockout_saved_scene = Some(raw.clone());
            self.blockout_scene = Some(raw);
            self.blockout_dirty = false;
            let key_count = self
                .blockout_scene
                .as_ref()
                .map(scene3d::animation_keys)
                .map(|keys| keys.len())
                .unwrap_or(0);
            if self
                .blockout_selected_key
                .is_some_and(|index| index >= key_count)
            {
                self.blockout_selected_key = None;
            }
            if key_count == 0 {
                self.stop_blockout_playback();
            } else if self.blockout_follow_camera {
                self.blockout_preview_camera = self.blockout_scene.as_ref().and_then(|scene| {
                    scene3d::camera_at(scene, self.blockout_preview_ms as f64 / 1000.0)
                });
            }
        }

        // 工作流与运行记录
        if !self.workflow_new {
            let active_wf = snap.workflow_id.clone();
            let wf_changed = self.workflow_loaded_id != active_wf;
            self.workflow_id = active_wf.clone();
            if let Some(id) = active_wf {
                if wf_changed || self.workflow_doc.is_none() || !self.workflow_dirty {
                    let selected = self
                        .workflows
                        .iter()
                        .find(|w| w.id == id)
                        .or_else(|| self.global_workflows.iter().find(|w| w.id == id))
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
        if let Some(id) = &self.review_preview_id
            && !self.assets.iter().any(|a| &a.id == id)
        {
            self.close_review_preview();
        }
        if !self.export_picked_init {
            if let Some(pid) = &self.project_id {
                self.export_picked = vec![pid.clone()];
            }
            self.export_picked_init = true;
        }
        self.apply_pending_notification();

        // 平台发布表单：保持已选素材有效。
        let is_media = |id: &str| {
            self.assets
                .iter()
                .any(|a| a.id == id && matches!(a.kind.as_str(), "video" | "image"))
        };
        if self
            .publish_asset_id
            .as_ref()
            .is_some_and(|id| !is_media(id))
        {
            self.publish_asset_id = None;
        }
        if self.publish_asset_id.is_none() {
            self.publish_asset_id = self
                .assets
                .iter()
                .find(|a| matches!(a.kind.as_str(), "video" | "image"))
                .map(|a| a.id.clone());
        }
        let is_image = |id: &str| self.assets.iter().any(|a| a.id == id && a.kind == "image");
        if self
            .publish_cover_id
            .as_ref()
            .is_some_and(|id| !is_image(id))
        {
            self.publish_cover_id = None;
        }

        // P 图：在 P 图视图中自动加载当前选中的图片/PSD。
        if self.tab == Tab::Editor
            && self.editor_view == EditorView::Photo
            && let Some(asset) = self.selected_asset().cloned()
        {
            let is_psd = asset.rel_path.to_lowercase().ends_with(".psd");
            if asset.kind == "image" || is_psd {
                let title = asset.file_name().to_string();
                self.start_photo_load(asset.id.clone(), title, is_psd);
            }
        }

        self.loading = false;
        self.queue_next_thumbnail();
    }

    pub fn sync_agent_approval_from_value(&mut self) {
        let value = self
            .agent_approval
            .clone()
            .unwrap_or(serde_json::Value::Null);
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
        let quiet = self.optimistic_quiet;
        self.optimistic_quiet = false;
        self.optimistic_rollback = None;
        self.reconcile_optimistic_result(&outcome);
        let ActionResult {
            message,
            search,
            created_project_id,
            created_job_id,
            created_episode_id,
            deleted_episode_id,
            created_session_id,
            deleted_session_id,
            created_workflow_id,
            created_character_id,
            created_style_id,
            created_effect_id,
            created_asset_id,
            imported_assets,
            timeline: updated_timeline,
            timeline_raw_doc,
            blockout_scene,
            blockout_revision,
            pairing_code,
            adobe_document,
            adobe_import,
            export_message,
            log_upload_settings,
            desktop_config,
            review_auto_approve,
            review_auto_check,
            cancel_accepted: _,
            agent_cancelled,
            agent_code_key,
            agent_code_result,
            platform_login_platform,
            platform_login_start,
            platform_login_status,
            update_install_target,
            update_install_started,
        } = outcome;
        if update_install_started && let Some(target) = update_install_target {
            self.update_installing_targets.insert(target);
        }
        if let (Some(platform), Some(start)) = (platform_login_platform, platform_login_start)
            && !start.session_id.is_empty()
        {
            self.platform_login_watch = Some((platform, start.session_id));
            self.platform_login_polling = false;
            self.platform_login_next_at = 0.0;
            self.platform_login_retries = 0;
            self.platform_login_message = Some(start.message);
        }
        if let Some(status) = platform_login_status {
            self.apply_platform_login_status(status);
        }
        if let (Some(key), Some(result)) = (agent_code_key, agent_code_result) {
            let output = serde_json::to_string_pretty(&result.result)
                .unwrap_or_else(|_| result.result.to_string());
            self.agent_code_results.insert(
                key,
                AgentCodeResult {
                    output,
                    is_error: false,
                },
            );
        }
        if let Some(doc) = timeline_raw_doc {
            let mut raw = doc;
            timeline::normalize(&mut raw);
            self.timeline_saved_doc = Some(raw.clone());
            let submitted = self.timeline_save_submitted.take();
            let unchanged = submitted
                .as_ref()
                .is_none_or(|sent| self.timeline_doc.as_ref() == Some(sent));
            if unchanged {
                self.timeline_doc = Some(raw);
                self.timeline_dirty = false;
                self.timeline_autosave_at = None;
                self.timeline_last_failed_save = None;
                self.timeline_message = Some("已保存".into());
            } else {
                self.timeline_dirty = true;
                self.timeline_message = Some("已保存上一版本，继续保存最新修改".into());
            }
        }
        if let Some(tl) = updated_timeline {
            self.timeline = Some(tl);
        }
        if let Some(scene) = blockout_scene {
            self.blockout_saved_scene = Some(scene.clone());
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
        if let Some(code) = pairing_code {
            self.pairing_code = Some(code);
            self.pairing_message = Some("配对码已生成（10 分钟内有效）".into());
        }
        if let Some(doc) = adobe_document {
            self.adobe_document = Some(doc);
            self.adobe_error = None;
        }
        if let Some(res) = adobe_import {
            self.adobe_import_result = Some(res);
            self.adobe_error = None;
        }
        if let Some(msg) = export_message {
            self.export_message = Some(msg);
        }
        if let Some(settings) = log_upload_settings {
            self.log_upload_url = TextEdit::new(settings.url.clone());
            self.log_upload_token.replace_text("");
            self.log_upload_loaded = true;
            self.log_upload_settings = Some(settings);
        }
        if let Some(id) = deleted_session_id
            && self.agent_session_id.as_deref() == Some(id.as_str())
        {
            self.agent_session_id = None;
            self.agent_detail = None;
            self.agent_run = None;
            self.agent_run_expanded = false;
            self.agent_tool_expanded.clear();
            self.agent_tool_detail_expanded.clear();
            self.agent_pending_user = None;
        }
        if let Some(config) = desktop_config {
            if message
                .as_deref()
                .is_some_and(|message| message.contains("布局"))
            {
                self.layout = LayoutPrefs::from_desktop_config(Some(&config));
                self.layout_dirty = false;
            }
            self.desktop_config = Some(config);
        }
        if let Some(enabled) = review_auto_approve {
            self.review_auto_approve = enabled;
        }
        if let Some(enabled) = review_auto_check {
            self.review_auto_check = enabled;
        }
        if let Some(id) = created_workflow_id {
            self.workflow_new = false;
            self.workflow_id = Some(id);
            self.workflow_loaded_id = None;
            self.workflow_doc = None;
            self.workflow_dirty = false;
            self.workflow_selected_node = None;
            self.workflow_message = Some("已创建工作流".into());
            self.workflow_editor_open = true;
        }
        if let Some(id) = created_character_id {
            self.character_selected = Some(id);
            self.character_editor_open = false;
        }
        if let Some(id) = created_style_id {
            self.style_selected = Some(id);
            self.style_editor_open = false;
        }
        if let Some(id) = created_effect_id {
            self.effect_selected = Some(id);
            self.effect_editor_open = false;
        }
        if let Some(id) = created_job_id {
            self.job_selected = Some(id);
            self.job_retry_open = false;
        }
        if let Some(id) = created_episode_id {
            self.episode_selected = Some(id);
            self.episode_editor_open = false;
        }
        if let Some(id) = deleted_episode_id
            && self.episode_selected.as_deref() == Some(id.as_str())
        {
            self.episode_selected = None;
            self.episode_editor_open = false;
        }
        if let Some(id) = created_asset_id {
            self.selected_asset_id = Some(id);
            self.photo_message = Some("已保存为新素材".into());
        }
        if let Some(target) = imported_assets
            .iter()
            .rev()
            .find(|asset| asset.review_state != "approved")
        {
            if self.tab != Tab::Review {
                self.set_tab(Tab::Review);
            }
            self.review_filter = 1;
            self.review_query = TextEdit::default();
            self.review_picked = vec![target.id.clone()];
            self.review_detail_id = Some(target.id.clone());
            self.selected_asset_id = Some(target.id.clone());
        } else if let Some(asset) = imported_assets.last() {
            self.selected_asset_id = Some(asset.id.clone());
        }
        if agent_cancelled {
            self.mark_agent_run_cancelled();
        }
        if let Some(msg) = message {
            if msg == "消息已发送"
                && let Some(run) = &mut self.agent_run
                && run.active
            {
                let elapsed = run.elapsed_ms();
                run.active = false;
                run.ok = Some(true);
                run.final_elapsed_ms = Some(elapsed);
                for item in &mut run.steps {
                    if item.status == "running" {
                        item.status = "done".into();
                    }
                }
            }
            if msg.contains("时间轴") {
                self.timeline_message = Some(msg.clone());
            }
            if msg.contains("白模") {
                self.blockout_message = Some(msg.clone());
            }
            if msg.contains("工作流") {
                self.workflow_message = Some(msg.clone());
            }
            if msg.contains("项目设定") {
                self.creative_message = Some(msg.clone());
                if msg.contains("已保存") {
                    self.creative_editor_open = false;
                }
            }
            if msg.contains("集数") {
                self.episode_message = Some(msg.clone());
            }
            if msg.contains("发布") {
                self.publish_message = Some(msg.clone());
            }
            if msg.contains("日志") {
                self.log_upload_message = Some(msg.clone());
            }
            if msg.contains("布局") {
                self.layout_message = Some(msg.clone());
            }
            if msg.contains("配对码") || msg.contains("设备") {
                self.pairing_message = Some(msg.clone());
            }
            if msg.contains("角色") {
                self.character_message = Some(msg.clone());
                if msg.contains("已删除") {
                    self.character_editor_open = false;
                }
            }
            if msg.contains("风格") {
                self.style_message = Some(msg.clone());
                if msg.contains("已删除") {
                    self.style_editor_open = false;
                }
            }
            if msg.contains("特效") {
                self.effect_message = Some(msg.clone());
                if msg.contains("已删除") {
                    self.effect_editor_open = false;
                }
            }
            if msg.contains("PSD")
                || msg.contains("PSD 图")
                || msg.contains("图片")
                || msg.contains("素材")
                    && self.tab == Tab::Editor
                    && self.editor_view == EditorView::Photo
            {
                self.photo_message = Some(msg.clone());
            }
            if msg.contains("Adobe")
                || msg.contains("分支")
                || msg.contains("FLA")
                || msg.contains("Premiere")
            {
                if msg.contains("Adobe") || msg.starts_with("已打开 Adobe") {
                    self.adobe_error = None;
                } else {
                    self.publish_message = Some(msg.clone());
                }
            }
            if !quiet {
                self.toast = Some(msg);
            }
        }
        if let Some(id) = created_project_id {
            self.project_id = Some(id);
            self.reset_project_editors();
        }
        if let Some(id) = created_session_id {
            if self.agent_session_id.as_deref() != Some(id.as_str()) && !self.agent_auto_send {
                self.agent_run = None;
                self.agent_run_expanded = false;
                self.agent_tool_expanded.clear();
                self.agent_tool_detail_expanded.clear();
                self.agent_pending_user = None;
                self.agent_drag_over = false;
            }
            self.agent_session_id = Some(id);
        }
        if let Some(search) = search {
            self.source_search = Some(search);
        }
        self.finish_action();
        if self.agent_auto_send {
            self.agent_auto_send = false;
            if let (Some(session_id), Some(pending)) = (
                self.agent_session_id.clone(),
                self.agent_pending_user.clone(),
            ) {
                let content = pending.content.clone();
                self.agent_pending_user = Some(AgentPendingUser {
                    session_id: session_id.clone(),
                    content: content.clone(),
                    created_at: pending.created_at,
                });
                self.request_action(Action::SendAgentMessage {
                    session_id,
                    content,
                });
            } else {
                self.agent_pending_user = None;
            }
        }
        self.start_refresh();
        self.queue_next_thumbnail();
    }

    fn apply_platform_login_status(&mut self, status: PlatformLoginStatus) {
        self.platform_login_retries = 0;
        self.platform_login_message = Some(status.message.clone());
        match status.status.as_str() {
            "logged_in" => {
                self.platform_login_watch = None;
                self.platform_login_polling = false;
                self.platform_login_next_at = f64::INFINITY;
                let suffix = if status.cookie_count > 0 {
                    format!("（Cookie {} 条）", status.cookie_count)
                } else {
                    String::new()
                };
                let message = if status.message.trim().is_empty() {
                    format!("平台登录成功{suffix}")
                } else {
                    format!("{} {suffix}", status.message)
                };
                self.platform_login_message = Some(message.clone());
                self.toast = Some(message);
                self.start_refresh();
            }
            "failed" | "expired" => {
                self.platform_login_watch = None;
                self.platform_login_polling = false;
                self.platform_login_next_at = f64::INFINITY;
                let message = if status.message.trim().is_empty() {
                    "平台登录失败，请重新发起登录".to_string()
                } else {
                    status.message
                };
                self.platform_login_message = Some(message.clone());
                self.action_error = Some(message);
                self.start_refresh();
            }
            _ => {
                self.platform_login_polling = false;
            }
        }
    }
}

fn is_adobe_drop_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "psd" | "fla" | "xfl" | "prproj"
            )
        })
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

fn video_mime_ext(rel_path: &str) -> (String, String) {
    let ext = rel_path
        .rsplit_once('.')
        .map(|(_, ext)| ext.trim().to_ascii_lowercase())
        .filter(|ext| !ext.is_empty())
        .unwrap_or_else(|| "mp4".into());
    let mime = match ext.as_str() {
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "m4v" => "video/x-m4v",
        _ => "video/mp4",
    };
    (mime.to_string(), ext)
}

fn timeline_clock(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0) as i64
}

fn version_is_newer(latest: &str, current: &str) -> bool {
    let latest = latest.trim();
    let current = current.trim();
    if latest.is_empty() {
        return false;
    }
    match (Version::parse(latest), Version::parse(current)) {
        (Ok(latest), Ok(current)) => match latest.cmp_precedence(&current) {
            std::cmp::Ordering::Greater => true,
            std::cmp::Ordering::Less => false,
            std::cmp::Ordering::Equal => {
                let latest_build = latest.build.as_str();
                !latest_build.is_empty() && latest_build != current.build.as_str()
            }
        },
        _ => latest != current,
    }
}

fn now_stamp() -> String {
    format!("{}", epoch_ms())
}

fn json_string(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn json_string_list(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn json_string_values(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn json_nested_string(value: &Value, parent: &str, key: &str) -> String {
    value
        .get(parent)
        .and_then(|item| item.get(key))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

fn json_nested_list(value: &Value, parent: &str, key: &str) -> String {
    value
        .get(parent)
        .and_then(|item| item.get(key))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn json_u32(value: &Value, parent: Option<&str>, key: &str) -> u32 {
    let item = parent.and_then(|parent| value.get(parent)).unwrap_or(value);
    item.get(key)
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(0)
}

fn parse_u32_range(raw: &str, label: &str, min: u32, max: u32) -> Result<u32, String> {
    let value = raw
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("{label}必须是 {min}–{max} 的整数"))?;
    if !(min..=max).contains(&value) {
        return Err(format!("{label}必须在 {min}–{max} 之间"));
    }
    Ok(value)
}

fn parse_u64_range(raw: &str, label: &str, min: u64, max: u64) -> Result<u64, String> {
    let value = raw
        .trim()
        .parse::<u64>()
        .map_err(|_| format!("{label}必须是 {min}–{max} 的整数"))?;
    if !(min..=max).contains(&value) {
        return Err(format!("{label}必须在 {min}–{max} 之间"));
    }
    Ok(value)
}

fn parse_f64_range(raw: &str, label: &str, min: f64, max: f64) -> Result<f64, String> {
    let value = raw
        .trim()
        .parse::<f64>()
        .map_err(|_| format!("{label}必须是数字"))?;
    if !value.is_finite() || !(min..=max).contains(&value) {
        return Err(format!("{label}必须在 {min}–{max} 之间"));
    }
    Ok(value)
}

fn parse_json_object(raw: &str, label: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(json!({}));
    }
    let value: Value =
        serde_json::from_str(trimmed).map_err(|error| format!("{label} 不是合法 JSON：{error}"))?;
    if !value.is_object() {
        return Err(format!("{label} 必须是 JSON 对象"));
    }
    Ok(value)
}

fn is_review_auto_check_job(job: &Job) -> bool {
    job.kind == "vision"
        && job
            .input
            .get("review_auto_check")
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

fn review_check_asset_id(job: &Job) -> Option<String> {
    job.input
        .get("asset_id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn job_output_asset_ids(job: &Job) -> Vec<String> {
    let mut ids = Vec::new();
    if let Some(asset_id) = job.output.get("asset_id").and_then(Value::as_str) {
        ids.push(asset_id.to_string());
    }
    if let Some(items) = job.output.get("asset_ids").and_then(Value::as_array) {
        ids.extend(items.iter().filter_map(Value::as_str).map(str::to_string));
    }
    ids
}

/// 对比两次作业快照，得到需要提示的创建/完成/失败/自动检查结果。
///
/// 桌面端 UI 轮询和 Android 后台任务监听共用同一份判定，避免两边文案、通知 id 或
/// 自动检查延迟处理的逻辑漂移。
pub(crate) fn job_snapshot_notifications(
    seen: &HashMap<String, String>,
    jobs: &[Job],
    context_changed: bool,
) -> (HashMap<String, String>, Vec<TaskNotification>) {
    let mut next_seen = HashMap::with_capacity(jobs.len());
    if context_changed {
        for job in jobs {
            next_seen.insert(job.id.clone(), job.state.clone());
        }
        return (next_seen, Vec::new());
    }
    let auto_checked_assets: HashSet<String> = jobs
        .iter()
        .filter(|job| is_review_auto_check_job(job))
        .filter_map(review_check_asset_id)
        .collect();
    let mut notices = Vec::new();
    for job in jobs {
        next_seen.insert(job.id.clone(), job.state.clone());
        let previous = seen.get(&job.id);
        let changed = previous.is_none() || previous.is_some_and(|state| state != &job.state);
        if !changed {
            continue;
        }
        if is_review_auto_check_job(job) {
            match job.state.as_str() {
                "succeeded" => notices.push(review_check_notification(job, true)),
                "failed" => notices.push(review_check_notification(job, false)),
                _ => {}
            }
            continue;
        }
        if job.state == "succeeded" || job.state == "failed" {
            let checked_by_ai = job_output_asset_ids(job)
                .iter()
                .any(|asset_id| auto_checked_assets.contains(asset_id));
            if checked_by_ai {
                continue;
            }
            notices.push(job_finished_notification(job, job.state == "succeeded"));
        } else if previous.is_none() && job.state != "cancelled" {
            let target = NotificationTarget {
                project_id: job.project_id.clone(),
                job_id: job.id.clone(),
                ..NotificationTarget::default()
            };
            let label = job_kind_label(&job.kind);
            notices.push(TaskNotification {
                id: format!("job-created-{}", job.id),
                title: "任务已创建".into(),
                body: format!("{label}任务已加入队列"),
                tone: ToastTone::Info,
                target,
            });
        }
    }
    (next_seen, notices)
}

fn review_check_notification(job: &Job, succeeded: bool) -> TaskNotification {
    let asset_id = review_check_asset_id(job).unwrap_or_default();
    let target = NotificationTarget {
        project_id: job.project_id.clone(),
        asset_id,
        job_id: job.id.clone(),
    };
    let (title, body, tone) = if succeeded {
        let passed = job
            .output
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|status| status == "passed");
        if passed {
            (
                "自动检查完成",
                "素材自动检查通过，点击到审阅页查看".to_string(),
                ToastTone::Success,
            )
        } else {
            (
                "自动检查完成",
                "素材需要人工关注，点击到审阅页查看".to_string(),
                ToastTone::Danger,
            )
        }
    } else {
        let reason = job
            .error
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("视觉模型执行失败");
        (
            "自动检查失败",
            format!("{reason}，点击到审阅页查看"),
            ToastTone::Danger,
        )
    };
    TaskNotification {
        id: format!("review-check-{}-{}", job.id, job.state),
        title: title.into(),
        body,
        tone,
        target,
    }
}

fn job_finished_notification(job: &Job, succeeded: bool) -> TaskNotification {
    let asset_id = job
        .output
        .get("asset_id")
        .and_then(Value::as_str)
        .or_else(|| {
            job.output
                .get("asset_ids")
                .and_then(Value::as_array)
                .and_then(|items| items.first())
                .and_then(Value::as_str)
        })
        .unwrap_or_default()
        .to_string();
    let target = NotificationTarget {
        project_id: job.project_id.clone(),
        asset_id: asset_id.clone(),
        job_id: job.id.clone(),
    };
    let label = job_kind_label(&job.kind);
    let (title, body, tone) = if succeeded {
        let body = if asset_id.is_empty() {
            format!("{label}任务已完成，点击查看任务")
        } else {
            format!("{label}任务已完成，点击到审阅页查看")
        };
        ("任务完成", body, ToastTone::Success)
    } else {
        let reason = job
            .error
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("任务执行失败，点击查看详情");
        ("任务失败", reason.to_string(), ToastTone::Danger)
    };
    TaskNotification {
        id: format!("job-{}-{}", job.id, job.state),
        title: title.into(),
        body,
        tone,
        target,
    }
}

fn job_kind_label(kind: &str) -> &'static str {
    match kind {
        "text" => "文本",
        "image" => "图片",
        "video" => "视频",
        "audio" => "音频",
        "asr" => "语音识别",
        "vision" => "视觉分析",
        _ => "后台",
    }
}

pub fn setup(state: &mut State, waker: Waker) {
    let waker = state.service_waker.clone().unwrap_or(waker);
    state.refresh.set_waker(waker.clone());
    state.diagnostics_loader.set_waker(waker.clone());
    state.diagnostics_logs_loader.set_waker(waker.clone());
    state.action_loader.set_waker(waker.clone());
    state.update_desktop_loader.set_waker(waker.clone());
    state.update_mobile_loader.set_waker(waker.clone());
    state.agent_ask_loader.set_waker(waker.clone());
    state.agent_cancel_loader.set_waker(waker.clone());
    state.platform_login_loader.set_waker(waker.clone());
    state.photo_loader.set_waker(waker.clone());
    state.review_preview_loader.set_waker(waker.clone());
    state.editor_video_loader.set_waker(waker.clone());
    state.review_video_loader.set_waker(waker.clone());
    state.thumb_loader.set_waker(waker.clone());
    state.service_waker = Some(waker.clone());
    state.begin_service_boot(waker);
}

fn ensure_service_connection(client: &Client) -> Result<(), String> {
    if client.health().is_ok() {
        return Ok(());
    }
    #[cfg(target_os = "android")]
    {
        Err(format!(
            "无法连接电脑服务 {}；请返回连接页检查地址、配对码或 P2P 连接",
            client.base()
        ))
    }
    #[cfg(not(target_os = "android"))]
    {
        if std::env::var("SDW_DESKTOP_NO_SPAWN").is_ok_and(|value| value == "1") {
            return Err(format!(
                "无法连接本地服务 {}（SDW_DESKTOP_NO_SPAWN=1，未自动启动）",
                client.base()
            ));
        }
        let current =
            std::env::current_exe().map_err(|error| format!("无法取得当前程序路径：{error}"))?;
        let candidates = service_executable_candidates(&current);
        let Some(service_exe) = candidates.into_iter().find(|path| path.is_file()) else {
            return Err(format!(
                "无法连接本地服务 {}，也找不到同目录的 sdwd 可执行文件",
                client.base()
            ));
        };
        let mut command = std::process::Command::new(&service_exe);
        command
            .arg("--service")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("无法启动后台服务 {}：{error}", service_exe.display()))?;
        for _ in 0..80 {
            if client.health().is_ok() {
                return Ok(());
            }
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!(
                    "后台服务 {} 提前退出（{status}）",
                    service_exe.display()
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = child.kill();
        Err(format!(
            "后台服务 {} 在 8 秒内没有就绪",
            service_exe.display()
        ))
    }
}

#[cfg(not(target_os = "android"))]
fn service_executable_candidates(current: &Path) -> Vec<PathBuf> {
    if let Ok(path) = std::env::var("SDW_SERVICE_EXE") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return vec![PathBuf::from(trimmed)];
        }
    }
    let Some(dir) = current.parent() else {
        return Vec::new();
    };
    let names: &[&str] = if cfg!(windows) {
        &["sdwd.exe", "SDWorkflow.exe"]
    } else {
        &["sdwd", "SDWorkflow"]
    };
    names
        .iter()
        .map(|name| dir.join(name))
        .filter(|path| path != current)
        .collect()
}

pub fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    let boot_result = state
        .service_boot_rx
        .as_ref()
        .and_then(|rx| match rx.try_recv() {
            Ok(result) => Some(result),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                Some(Err("服务启动线程意外中断".into()))
            }
        });
    if let Some(result) = boot_result {
        changed |= state.finish_service_boot(result);
    }
    let live_events: Vec<AgentLiveEvent> = state
        .agent_live_rx
        .as_ref()
        .map(|rx| rx.try_iter().collect())
        .unwrap_or_default();
    for event in live_events {
        match event {
            AgentLiveEvent::Progress(event) => state.apply_agent_progress(event),
            AgentLiveEvent::UserAskChanged => state.start_refresh(),
        }
        changed = true;
    }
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
    if let Some(result) = state.review_preview_loader.take() {
        state.review_preview_loading = false;
        let current = state.review_preview_requested.clone();
        match result {
            Ok(fetch) => {
                if current.as_deref() == Some(fetch.asset_id.as_str())
                    && state.review_preview_id.as_deref() == Some(fetch.asset_id.as_str())
                {
                    state.review_preview_doc = Some(PhotoDoc::from_rgba(
                        fetch.asset_id,
                        fetch.title,
                        fetch.width,
                        fetch.height,
                        fetch.rgba,
                    ));
                    state.review_preview_error = None;
                }
            }
            Err(error) => {
                if current.is_some() && state.review_preview_id.is_some() {
                    state.review_preview_error = Some(error);
                }
            }
        }
        changed = true;
    }
    if let Some(result) = state.review_rework_loader.take() {
        match result {
            Ok(source) => state.apply_review_generation(source),
            Err(error) if !state.review_rework_ids.is_empty() => {
                state.action_error = Some(format!("读取原生成参数失败：{error}"));
            }
            Err(_) => {}
        }
        changed = true;
    }
    if let Some(result) = state.editor_video_loader.take() {
        state.editor_video_loading = false;
        let current = state.editor_video_requested.take();
        match result {
            Ok(fetch) => {
                let seek_ms = state.editor_video_seek_ms.take();
                let autoplay = state.editor_video_autoplay;
                let still_wanted = current.as_deref() == Some(fetch.asset_id.as_str())
                    && state.editor_video_asset_id.as_deref() == Some(fetch.asset_id.as_str())
                    && state.selected_asset_id.as_deref() == Some(fetch.asset_id.as_str())
                    && state.tab == Tab::Editor
                    && state.editor_view == EditorView::Timeline;
                if still_wanted {
                    let preview = state.video_preview(fetch);
                    let prepared = match seek_ms {
                        Some(ms) if autoplay => preview.seek_ms(ms).and_then(|()| preview.play()),
                        Some(ms) => preview.scrub_ms(ms),
                        None if autoplay => preview.play(),
                        None => Ok(()),
                    };
                    match prepared {
                        Ok(()) => {
                            state.editor_video = Some(preview);
                            state.editor_video_error = None;
                            state.video_tick_at = 0.0;
                            if state.timeline_playing {
                                state.timeline_play_last_tick = None;
                            }
                        }
                        Err(error) => {
                            drop(preview);
                            state.editor_video_error = Some(error);
                        }
                    }
                }
            }
            Err(error) => {
                if current.is_some() && current.as_deref() == state.editor_video_asset_id.as_deref()
                {
                    state.editor_video_error = Some(error);
                }
            }
        }
        changed = true;
    }
    if let Some(result) = state.review_video_loader.take() {
        state.review_preview_loading = false;
        let current = state.review_video_requested.take();
        match result {
            Ok(fetch) => {
                if current.as_deref() == Some(fetch.asset_id.as_str())
                    && state.review_preview_id.as_deref() == Some(fetch.asset_id.as_str())
                {
                    let preview = state.video_preview(fetch);
                    match preview.play() {
                        Ok(()) => {
                            state.review_video = Some(preview);
                            state.review_preview_error = None;
                            state.video_tick_at = 0.0;
                        }
                        Err(error) => {
                            drop(preview);
                            state.review_preview_error = Some(error);
                        }
                    }
                }
            }
            Err(error) => {
                if current.is_some() && state.review_preview_id.is_some() {
                    state.review_preview_error = Some(error);
                }
            }
        }
        changed = true;
    }
    let editor_video_stale = (state.editor_video.is_some()
        || state.editor_video_requested.is_some())
        && (state.tab != Tab::Editor
            || state.editor_view != EditorView::Timeline
            || state.editor_video_asset_id != state.selected_asset_id);
    if editor_video_stale {
        state.stop_editor_video();
        changed = true;
    }
    if state.review_preview_id.is_none() && state.review_video.is_some() {
        state.review_video = None;
        changed = true;
    }
    if !state.timeline_scrub_active
        && state
            .editor_video
            .as_ref()
            .is_some_and(VideoPreview::take_dirty)
    {
        changed = true;
    }
    if state
        .review_video
        .as_ref()
        .is_some_and(VideoPreview::take_dirty)
    {
        changed = true;
    }
    if let Some(result) = state.thumb_loader.take() {
        let requested = state.thumb_current.take();
        match result {
            Ok(fetch) => {
                state.thumb_requested.remove(&fetch.key);
                state.thumb_failed.remove(&fetch.key);
                let pixels = Pixels::from_rgba(fetch.width, fetch.height, fetch.rgba);
                state.thumbnails.insert(fetch.key, pixels);
            }
            Err(_) => {
                if let Some(key) = requested {
                    state.thumb_requested.remove(&key);
                    state.thumb_failed.insert(key);
                }
            }
        }
        state.thumb_next_at = Some(now + THUMBNAIL_STAGGER_SECS);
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
        let refresh_secs = if state.cost_pending.is_some()
            || state.agent_sending
            || state.agent_user_ask.is_some()
            || state.agent_cancelling
        {
            1.5
        } else {
            8.0
        };
        state.next_refresh_at = now + refresh_secs;
        tx.wake_after(Duration::from_secs_f64(refresh_secs));
        changed = true;
    }
    if let Some(result) = state.diagnostics_loader.take() {
        state.apply_diagnostics_result(result);
        changed = true;
    }
    if let Some(result) = state.diagnostics_logs_loader.take() {
        state.apply_diagnostics_logs_result(result);
        changed = true;
    }
    if let Some(result) = state.update_desktop_loader.take() {
        state.apply_update_result("desktop", result);
        changed = true;
    }
    if let Some(result) = state.update_mobile_loader.take() {
        state.apply_update_result("mobile", result);
        changed = true;
    }
    if let Some(result) = state.action_loader.take() {
        let pending_code_key = state.agent_code_pending.clone();
        match result {
            Ok(outcome) => state.apply_action_result(outcome),
            Err(err) => {
                let agent_action_failed = state.agent_auto_send || state.agent_sending;
                let rollback = state.optimistic_rollback.take();
                let timeline_rolled_back = rollback
                    .as_ref()
                    .is_some_and(|rollback| rollback.timeline_doc.is_some());
                let blockout_rolled_back = rollback
                    .as_ref()
                    .is_some_and(|rollback| rollback.blockout_scene.is_some());
                if let Some(rollback) = rollback {
                    state.restore_optimistic(rollback);
                }
                state.optimistic_quiet = false;
                state.optimistic_temp_id = None;
                state.finish_action();
                if let Some(key) = pending_code_key {
                    state.agent_code_results.insert(
                        key,
                        AgentCodeResult {
                            output: err.clone(),
                            is_error: true,
                        },
                    );
                }
                if agent_action_failed {
                    state.agent_auto_send = false;
                    state.agent_pending_user = None;
                }
                if let Some(failed) = state.timeline_save_submitted.take() {
                    state.timeline_last_failed_save = Some(failed);
                }
                state.timeline_autosave_at = None;
                if let Some(run) = &mut state.agent_run {
                    if run.active {
                        let elapsed = run.elapsed_ms();
                        run.active = false;
                        run.ok = Some(false);
                        run.final_elapsed_ms = Some(elapsed);
                        for item in &mut run.steps {
                            if item.status == "running" {
                                item.status = "failed".into();
                            }
                        }
                    }
                    run.error = Some(err.clone());
                }
                if state.adobe_dialog_open {
                    state.adobe_error = Some(err.clone());
                }
                if state.timeline_dirty {
                    state.timeline_message = Some(err.clone());
                }
                if timeline_rolled_back {
                    state.timeline_message = Some(format!("保存失败，已恢复上次已保存版本：{err}"));
                }
                if blockout_rolled_back {
                    state.blockout_message = Some(format!("保存失败，已恢复上次已保存版本：{err}"));
                }
                if state.workflow_dirty {
                    state.workflow_message = Some(err.clone());
                }
                if state.layout_dirty {
                    state.layout_message = Some(err.clone());
                }
                state.action_error = Some(err);
                // 动作失败前服务端可能已经落库了部分结果（例如 Agent 用户消息），
                // 重拉快照让界面与服务端一致。
                state.start_refresh();
            }
        }
        changed = true;
    }
    if let Some(result) = state.agent_ask_loader.take() {
        state.agent_ask_submitting = false;
        match result {
            Ok(outcome) => {
                state.agent_user_ask = None;
                state.agent_ask_selected.clear();
                if let Some(message) = outcome.message {
                    state.toast = Some(message);
                }
            }
            Err(error) => state.action_error = Some(error),
        }
        state.start_refresh();
        changed = true;
    }
    if let Some(result) = state.agent_cancel_loader.take() {
        match result {
            Ok(outcome) => {
                if outcome.cancel_accepted == Some(false) {
                    state.mark_agent_run_cancelled();
                }
            }
            Err(error) => {
                state.agent_cancelling = false;
                state.action_error = Some(error);
            }
        }
        changed = true;
    }
    if let Some(result) = state.platform_login_loader.take() {
        match result {
            Ok(outcome) => {
                if let Some(status) = outcome.platform_login_status {
                    state.apply_platform_login_status(status);
                } else {
                    state.apply_action_result(outcome);
                }
            }
            Err(error) => {
                state.platform_login_polling = false;
                if state.platform_login_watch.is_some() && state.platform_login_retries < 3 {
                    state.platform_login_retries += 1;
                    state.platform_login_next_at = now + 2.0;
                    state.platform_login_message =
                        Some(format!("登录状态暂时读取失败，正在重试：{error}"));
                } else {
                    state.platform_login_watch = None;
                    state.platform_login_next_at = f64::INFINITY;
                    state.platform_login_message = Some(error.clone());
                    state.action_error = Some(error);
                }
            }
        }
        changed = true;
    }
    if let Some((platform, session_id)) = state.platform_login_watch.clone() {
        if !state.platform_login_polling && now >= state.platform_login_next_at {
            state.platform_login_polling = true;
            state.platform_login_next_at = now + 1.25;
            let client = state.client.clone();
            state
                .platform_login_loader
                .request(session_id, move |session_id| {
                    client.execute(&Action::PlatformLoginStatus {
                        platform,
                        session_id,
                    })
                });
        }
        if state.platform_login_polling {
            tx.wake_after(Duration::from_millis(250));
        } else {
            let delay = (state.platform_login_next_at - now).max(0.05);
            tx.wake_after(Duration::from_secs_f64(delay));
        }
        changed = true;
    }
    if let Some(due) = state.timeline_scrub_due {
        let now_instant = Instant::now();
        if now_instant >= due {
            changed |= state.flush_timeline_scrub();
        } else {
            tx.wake_after(due.saturating_duration_since(now_instant));
        }
    }
    if state.advance_timeline_playback(now) {
        changed = true;
    }
    if state.timeline_playing
        && !state.editor_video_loading
        && state.editor_video_requested.is_none()
    {
        tx.wake_after(Duration::from_millis(33));
    }
    if state.blockout_playing {
        if state.tab != Tab::Blockout {
            state.stop_blockout_playback();
            changed = true;
        } else {
            let duration_ms = state
                .blockout_scene
                .as_ref()
                .map(scene3d::animation_duration_s)
                .map(|seconds| (seconds * 1000.0).round() as i64)
                .unwrap_or(0);
            if duration_ms <= 0 {
                state.stop_blockout_playback();
                changed = true;
            } else {
                let previous = state.blockout_last_tick.unwrap_or(now);
                let elapsed = (now - previous).clamp(0.0, 0.25);
                state.blockout_last_tick = Some(now);
                let next = (state.blockout_preview_ms as f64 + elapsed * 1000.0)
                    .rem_euclid(duration_ms as f64);
                state.blockout_preview_ms = next.round() as i64;
                if state.blockout_follow_camera {
                    state.blockout_preview_camera =
                        state.blockout_scene.as_ref().and_then(|scene| {
                            scene3d::camera_at(scene, state.blockout_preview_ms as f64 / 1000.0)
                        });
                }
                tx.wake_after(Duration::from_millis(33));
                changed = true;
            }
        }
    }
    if !state.action_pending
        && state.timeline_dirty
        && state.timeline_doc.is_some()
        && state.timeline_last_failed_save != state.timeline_doc
    {
        match state.timeline_autosave_at {
            Some(deadline) if now >= deadline => {
                state.timeline_autosave_at = None;
                state.save_timeline();
                changed = true;
            }
            Some(_) => {}
            None => {
                let deadline = now + 0.8;
                state.timeline_autosave_at = Some(deadline);
                tx.wake_after(Duration::from_secs_f64(0.8));
                changed = true;
            }
        }
    }
    if state.live && !state.loading && now >= state.next_refresh_at {
        let refresh_secs = if state.cost_pending.is_some()
            || state.agent_sending
            || state.agent_user_ask.is_some()
            || state.agent_cancelling
        {
            1.5
        } else {
            8.0
        };
        state.next_refresh_at = now + refresh_secs;
        state.start_refresh();
        changed = true;
    }
    if let Some(deadline) = state.thumb_next_at {
        if now >= deadline {
            state.thumb_next_at = None;
            state.queue_next_thumbnail();
        } else {
            tx.wake_after(Duration::from_secs_f64((deadline - now).max(0.01)));
        }
    }
    let video_playing = state
        .editor_video
        .as_ref()
        .is_some_and(VideoPreview::is_playing)
        || state
            .review_video
            .as_ref()
            .is_some_and(VideoPreview::is_playing);
    if video_playing {
        if !state.video_tick_at.is_finite() || now >= state.video_tick_at {
            state.video_tick_at = now + 0.25;
            changed = true;
        }
        tx.wake_after(Duration::from_secs_f64(
            (state.video_tick_at - now).max(0.01),
        ));
    } else {
        state.video_tick_at = f64::INFINITY;
    }
    if let Some(placement) = state.window_placement {
        match state.window_placement_flush_at {
            Some(deadline) if now >= deadline => {
                save_window_placement(placement);
                state.window_placement = None;
                state.window_placement_flush_at = None;
            }
            Some(deadline) => {
                tx.wake_after(Duration::from_secs_f64((deadline - now).max(0.01)));
            }
            None => {
                let deadline = now + WINDOW_STATE_DEBOUNCE_SECS;
                state.window_placement_flush_at = Some(deadline);
                tx.wake_after(Duration::from_secs_f64(WINDOW_STATE_DEBOUNCE_SECS));
            }
        }
    }
    let toast_count = state.global_toasts.len();
    state
        .global_toasts
        .retain(|toast| toast.created_at.elapsed() < GLOBAL_TOAST_LIFETIME);
    if state.global_toasts.len() != toast_count {
        changed = true;
    }
    if let Some(remaining) = state
        .global_toasts
        .iter()
        .map(|toast| {
            GLOBAL_TOAST_LIFETIME
                .saturating_sub(toast.created_at.elapsed())
                .max(Duration::from_millis(50))
        })
        .min()
    {
        tx.wake_after(remaining);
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
        if state.job_retry_open {
            state.job_retry_open = false;
            return true;
        }
        if state.style_editor_open
            || state.workflow_editor_open
            || state.character_editor_open
            || state.effect_editor_open
            || state.creative_editor_open
            || state.episode_editor_open
        {
            state.close_making_dialogs();
            return true;
        }
        if state.review_preview_id.is_some() {
            state.close_review_preview();
            return true;
        }
        if !state.review_rework_ids.is_empty() {
            state.close_review_rework();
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
        && letter == Some('z')
    {
        match state.editor_view {
            EditorView::Timeline => state.redo_timeline(),
            EditorView::Photo => state.photo_redo(),
        }
        return true;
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
                if let Some(letter) = letter
                    && let Some((tool, _, _)) = PHOTO_TOOLS
                        .iter()
                        .find(|(_, _, shortcut)| shortcut.eq_ignore_ascii_case(&letter.to_string()))
                {
                    state.choose_photo_tool(*tool);
                    return true;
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
                            state.set_timeline_playhead(
                                (state.playhead_ms + direction * 100).clamp(0, max),
                            );
                        }
                        return true;
                    }
                    Key::Home => {
                        state.set_timeline_playhead(0);
                        return true;
                    }
                    Key::End => {
                        let end = state
                            .timeline_doc
                            .as_ref()
                            .map(timeline::duration_ms)
                            .unwrap_or(0);
                        state.set_timeline_playhead(end);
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
    flush_window_placement(s);
    s.stop_editor_video();
    s.close_review_preview();
    if !close_to_tray(s) {
        tx.quit();
    }
    CloseResponse::Close
}

macro_rules! config_scene {
    ($name:ident, $category:expr) => {
        fn $name(state: &mut State) {
            state.tab = Tab::Config;
            state.config_cat = $category;
        }
    };
}

config_scene!(scene_config_creative, ConfigCat::Creative);
config_scene!(scene_config_workflows, ConfigCat::Workflows);
config_scene!(scene_config_characters, ConfigCat::Characters);
config_scene!(scene_config_styles, ConfigCat::Styles);
config_scene!(scene_config_effects, ConfigCat::Effects);
config_scene!(scene_config_layout, ConfigCat::Layout);
config_scene!(scene_config_models, ConfigCat::Models);
config_scene!(scene_config_providers, ConfigCat::Providers);
config_scene!(scene_config_cost, ConfigCat::Cost);
config_scene!(scene_config_devices, ConfigCat::Devices);
config_scene!(scene_config_desktop, ConfigCat::Desktop);
config_scene!(scene_config_agent, ConfigCat::Agent);
config_scene!(scene_config_update, ConfigCat::Update);
config_scene!(scene_config_diagnostics, ConfigCat::Diagnostics);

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
            ("config", scene_config_models),
            ("config-creative", scene_config_creative),
            ("config-workflows", scene_config_workflows),
            ("config-characters", scene_config_characters),
            ("config-styles", scene_config_styles),
            ("config-effects", scene_config_effects),
            ("config-layout", scene_config_layout),
            ("config-models", scene_config_models),
            ("config-providers", scene_config_providers),
            ("config-cost", scene_config_cost),
            ("config-devices", scene_config_devices),
            ("config-desktop", scene_config_desktop),
            ("config-agent", scene_config_agent),
            ("config-update", scene_config_update),
            ("config-diagnostics", scene_config_diagnostics),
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

    #[test]
    fn setup_prefers_injected_app_waker() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let injected_hits = Arc::new(AtomicUsize::new(0));
        let fallback_hits = Arc::new(AtomicUsize::new(0));
        let injected_counter = Arc::clone(&injected_hits);
        let fallback_counter = Arc::clone(&fallback_hits);
        let mut state = State::new().with_service_waker(Arc::new(move || {
            injected_counter.fetch_add(1, Ordering::Relaxed);
        }));
        state.live = false;
        setup(
            &mut state,
            Arc::new(move || {
                fallback_counter.fetch_add(1, Ordering::Relaxed);
            }),
        );
        (state.service_waker.as_ref().expect("service waker"))();
        assert_eq!(injected_hits.load(Ordering::Relaxed), 1);
        assert_eq!(fallback_hits.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn saved_window_state_roundtrips_position_size_and_maximized() {
        let placement = WindowPlacement {
            position: (120, 80),
            content_position: (128, 112),
            content_size: (1440, 900),
            scale: 1.25,
            maximized: true,
            minimized: true,
            full_screen: false,
            restore: Some(((120, 80), (1280, 800))),
            display: Some(((0, 0), (2560, 1440))),
            work_area: Some(((0, 40), (2560, 1360))),
        };
        let saved = SavedWindowState::from(placement);
        let encoded = serde_json::to_vec(&saved).unwrap();
        let decoded: SavedWindowState = serde_json::from_slice(&encoded).unwrap();
        let restored = decoded.into_placement().expect("有效窗口状态");
        assert_eq!(restored.position, placement.position);
        assert_eq!(restored.content_position, placement.content_position);
        assert_eq!(restored.content_size, placement.content_size);
        assert_eq!(restored.scale, placement.scale);
        assert!(restored.maximized);
        assert!(!restored.minimized, "重新打开时不应保持最小化");
        assert_eq!(restored.restore, placement.restore);
        assert_eq!(restored.display, placement.display);
        assert_eq!(restored.work_area, placement.work_area);

        let mut invalid = SavedWindowState::from(placement);
        invalid.content_size = (0, 0);
        invalid.restore = None;
        assert!(invalid.into_placement().is_none());
        let mut bad_scale = SavedWindowState::from(placement);
        bad_scale.scale = 0.0;
        assert_eq!(bad_scale.into_placement().unwrap().scale, 1.0);
    }

    #[test]
    fn video_mime_ext_uses_container_extension() {
        assert_eq!(
            video_mime_ext("clips/demo.mov"),
            ("video/quicktime".into(), "mov".into())
        );
        assert_eq!(
            video_mime_ext("clips/demo.webm"),
            ("video/webm".into(), "webm".into())
        );
        assert_eq!(
            video_mime_ext("clips/no-extension"),
            ("video/mp4".into(), "mp4".into())
        );
    }

    #[test]
    fn timeline_playback_advances_from_playhead_and_crosses_gaps() {
        let mut s = fixture();
        s.tab = Tab::Editor;
        s.timeline_doc = Some(json!({
            "fps": 30,
            "width": 1920,
            "height": 1080,
            "tracks": [{
                "id": "v1",
                "kind": "video",
                "clips": [
                    {
                        "id": "c1",
                        "asset_id": "a1",
                        "start_ms": 0,
                        "duration_ms": 600,
                        "enabled": true
                    },
                    {
                        "id": "c2",
                        "asset_id": "a3",
                        "start_ms": 1000,
                        "duration_ms": 600,
                        "enabled": true
                    }
                ]
            }]
        }));
        s.set_timeline_playhead(500);
        s.toggle_timeline_playback();
        assert!(s.timeline_playing);
        assert!(!s.timeline_preview_gap);
        assert_eq!(s.selected_asset_id.as_deref(), Some("a1"));

        assert!(!s.advance_timeline_playback(10.0));
        assert!(s.advance_timeline_playback(10.2));
        assert_eq!(s.playhead_ms, 700);
        assert!(s.timeline_preview_gap, "播放进入空缺时应显示空白");

        assert!(s.advance_timeline_playback(10.5));
        assert_eq!(s.playhead_ms, 1000);
        assert!(!s.timeline_preview_gap);
        assert_eq!(s.selected_asset_id.as_deref(), Some("a3"));

        assert!(s.advance_timeline_playback(11.1));
        assert_eq!(s.playhead_ms, 1600);
        assert!(!s.timeline_playing);
        assert!(s.timeline_preview_gap);
    }

    fn asset(id: &str, kind: &str, review: &str, quality: &str) -> Asset {
        Asset {
            id: id.into(),
            project_id: "p1".into(),
            slot_id: None,
            kind: kind.into(),
            rel_path: format!("clips/{id}.png"),
            review_state: review.into(),
            quality: quality.into(),
            media_state: "ready".into(),
            ai_review: None,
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

    #[test]
    fn agent_send_mode_defaults_to_ctrl_enter_and_honours_enter_mode() {
        let mut s = fixture();
        assert_eq!(s.agent_send_mode(), "ctrl_enter");
        assert!(!s.agent_enter_sends());
        s.desktop_config = Some(serde_json::json!({ "agent_send_mode": "enter" }));
        assert_eq!(s.agent_send_mode(), "enter");
        assert!(s.agent_enter_sends());
    }

    #[test]
    fn agent_send_mode_change_is_optimistic_and_rolls_back() {
        let mut s = fixture();
        let rollback = s
            .begin_optimistic(&Action::SaveAgentSendMode {
                mode: "enter".into(),
            })
            .expect("send mode should be optimistic");
        assert_eq!(s.agent_send_mode(), "enter");
        s.restore_optimistic(rollback);
        assert_eq!(s.agent_send_mode(), "ctrl_enter");
    }

    #[test]
    fn optimistic_new_session_send_clears_input_immediately() {
        let mut s = fixture();
        s.agent_input.replace_text("首次发送");
        s.agent_pending_content = Some("首次发送".into());
        s.agent_auto_send = true;
        let rollback = s
            .begin_optimistic(&Action::CreateAgentSession {
                project_id: Some("p1".into()),
            })
            .expect("new session send should be optimistic");
        assert_eq!(s.agent_input.text, "");
        assert_eq!(
            s.agent_pending_user
                .as_ref()
                .map(|pending| pending.content.as_str()),
            Some("首次发送")
        );

        s.restore_optimistic(rollback);
        assert_eq!(s.agent_input.text, "首次发送");
        assert!(s.agent_pending_user.is_none());
    }

    #[test]
    fn diagnostics_loader_keeps_loaded_data_and_survives_unrelated_snapshots() {
        let mut s = fixture();
        s.apply_diagnostics_result(Ok((
            Diagnostics {
                version: "diag-test".into(),
                ..Diagnostics::default()
            },
            None,
        )));
        assert!(!s.diagnostics_loading);
        assert_eq!(
            s.diagnostics.as_ref().map(|diag| diag.version.as_str()),
            Some("diag-test")
        );
        s.apply_snapshot(Snapshot::default());
        assert!(
            s.diagnostics.is_some(),
            "非诊断页快照不能把已加载的诊断清空"
        );
        s.apply_diagnostics_result(Err("连接超时".into()));
        assert_eq!(s.diagnostics_error.as_deref(), Some("连接超时"));
        assert!(s.diagnostics.is_some(), "重新加载失败时保留旧诊断");
        s.apply_diagnostics_logs_result(Err("日志超时".into()));
        assert_eq!(s.diagnostics_logs_error.as_deref(), Some("日志超时"));
    }

    #[test]
    fn optimistic_review_changes_immediately_and_restores_on_failure() {
        let mut s = fixture();
        let before = s.review_summary.clone();
        let rollback = s
            .begin_optimistic(&Action::ReviewAsset {
                asset_id: "a1".into(),
                action: "approve".into(),
                note: String::new(),
                parameters: None,
            })
            .expect("review should be optimistic");
        assert_eq!(
            s.assets
                .iter()
                .find(|asset| asset.id == "a1")
                .map(|asset| asset.review_state.as_str()),
            Some("approved")
        );
        assert_eq!(s.review_summary.pending, before.pending - 1);
        assert_eq!(s.review_summary.approved, before.approved + 1);

        s.restore_optimistic(rollback);
        assert_eq!(
            s.assets
                .iter()
                .find(|asset| asset.id == "a1")
                .map(|asset| asset.review_state.as_str()),
            Some("pending")
        );
        assert_eq!(s.review_summary.pending, before.pending);
        assert_eq!(s.review_summary.approved, before.approved);
        assert_eq!(s.review_summary.rework, before.rework);
        assert_eq!(s.review_summary.rejected, before.rejected);
        assert_eq!(s.review_summary.total, before.total);
    }

    #[test]
    fn optimistic_action_success_is_silent() {
        let mut s = fixture();
        s.optimistic_quiet = true;
        s.apply_action_result(ActionResult {
            message: Some("已保存".into()),
            ..ActionResult::default()
        });
        assert!(s.toast.is_none());
    }

    #[test]
    fn dropped_import_opens_review_and_selects_pending_asset() {
        let mut s = fixture();
        s.tab = Tab::Editor;
        s.review_filter = 0;
        s.review_picked.clear();
        s.review_detail_id = None;
        s.apply_action_result(ActionResult {
            imported_assets: vec![asset("imported", "image", "pending", "pass")],
            message: Some("已导入 1 个素材".into()),
            ..ActionResult::default()
        });
        assert_eq!(s.tab, Tab::Review);
        assert_eq!(s.review_filter, 1);
        assert_eq!(s.review_picked, vec!["imported".to_string()]);
        assert_eq!(s.review_detail_id.as_deref(), Some("imported"));
        assert_eq!(s.toast.as_deref(), Some("已导入 1 个素材"));
    }

    #[test]
    fn dropped_import_keeps_auto_approved_asset_in_current_tab() {
        let mut s = fixture();
        s.tab = Tab::Editor;
        s.apply_action_result(ActionResult {
            imported_assets: vec![asset("approved", "image", "approved", "pass")],
            message: Some("已导入 1 个素材".into()),
            ..ActionResult::default()
        });
        assert_eq!(s.tab, Tab::Editor);
        assert_eq!(s.selected_asset_id.as_deref(), Some("approved"));
        assert_eq!(s.review_detail_id, None);
    }

    #[test]
    fn failed_timeline_save_rolls_back_to_last_saved_document() {
        let mut s = fixture();
        let saved = json!({
            "fps": 30,
            "width": 1920,
            "height": 1080,
            "tracks": [{ "id": "v1", "kind": "video", "clips": [] }]
        });
        let edited = json!({
            "fps": 30,
            "width": 1920,
            "height": 1080,
            "tracks": [{
                "id": "v1",
                "kind": "video",
                "clips": [{
                    "id": "new",
                    "asset_id": "a1",
                    "start_ms": 0,
                    "duration_ms": 1000
                }]
            }]
        });
        s.timeline_saved_doc = Some(saved.clone());
        s.timeline_doc = Some(edited.clone());
        s.timeline_dirty = true;
        let rollback = s
            .begin_optimistic(&Action::SaveTimeline {
                project_id: "p1".into(),
                branch_id: Some("b1".into()),
                doc: edited,
                expected_revision: 2,
            })
            .expect("timeline save should be optimistic");
        s.restore_optimistic(rollback);
        assert_eq!(s.timeline_doc, Some(saved));
        assert!(!s.timeline_dirty);
    }

    #[test]
    fn review_rework_fields_default_from_generation_source() {
        let mut s = fixture();
        s.open_review_rework("a1".into());
        s.apply_review_generation(ReviewGenerationSource {
            asset_id: "a1".into(),
            input: Some(json!({
                "prompt": "雨夜天台",
                "negative": "文字水印",
                "width": 768,
                "height": 1280,
                "seed": 222
            })),
            labels: vec![AssetLabel {
                key: "model".into(),
                value: "seedream-4".into(),
                ..AssetLabel::default()
            }],
            first_seed: Some("111".into()),
        });
        let text = |path: &str| {
            s.review_rework_fields
                .get(path)
                .map(|edit| edit.text.as_str())
        };
        assert_eq!(text("prompt"), Some("雨夜天台"));
        assert_eq!(text("negative"), Some("文字水印"));
        assert_eq!(text("width"), Some("768"));
        assert_eq!(text("height"), Some("1280"));
        assert_eq!(text("model"), Some("seedream-4"));
        assert_eq!(text("seed"), Some("111"));
    }

    #[test]
    fn update_install_started_survives_action_finish_and_stays_installing() {
        let mut s = State::new();
        s.update_applying_targets.insert("mobile".into());
        s.apply_update_result(
            "mobile",
            Ok(ActionResult {
                update_install_target: Some("mobile".into()),
                update_install_started: true,
                ..Default::default()
            }),
        );
        assert!(s.update_installing_targets.contains("mobile"));
        assert!(s.update_applying_targets.is_empty());

        // 之后的检查更新/其它动作不能把安装中的目标清掉。
        s.begin_action(&Action::CheckUpdate);
        s.finish_action();
        assert!(s.update_installing_targets.contains("mobile"));

        let mut s = State::new();
        s.update_applying_targets.insert("desktop".into());
        s.apply_update_result(
            "desktop",
            Ok(ActionResult {
                update_install_target: Some("desktop".into()),
                update_install_started: false,
                ..Default::default()
            }),
        );
        assert!(s.update_installing_targets.is_empty());
        assert!(s.update_applying_targets.is_empty());
    }

    #[test]
    fn mobile_client_embeds_the_shared_build_version() {
        let s = State::new();
        assert_eq!(s.mobile_version, env!("SDW_APP_VERSION"));
    }

    #[test]
    fn mobile_update_requires_a_newer_manifest_version_than_the_installed_app() {
        let mut s = fixture();
        s.mobile_client = true;
        s.mobile_version = "2.0.0-alpha.1+sdworkflow.aaaaaaaa".into();
        assert!(s.mobile_update_available("2.0.0-alpha.2"));
        assert!(s.mobile_update_available("2.0.0"));
        assert!(s.mobile_update_available("2.0.0-alpha.1+sdworkflow.bbbbbbbb"));
        assert!(!s.mobile_update_available("2.0.0-alpha.1+sdworkflow.aaaaaaaa"));
        assert!(!s.mobile_update_available("2.0.0-alpha.1"));
        assert!(!s.mobile_update_available("2.0.0-alpha.0"));

        s.mobile_version = "2.0.0-alpha.1".into();
        assert!(s.mobile_update_available("2.0.0-alpha.1+sdworkflow.bbbbbbbb"));
        assert!(!s.mobile_update_available("2.0.0-alpha.1"));

        s.mobile_client = false;
        assert!(!s.mobile_update_available("2.1.0"));
    }

    #[test]
    fn desktop_and_mobile_updates_track_independent_applying_targets() {
        let mut s = State::new();
        s.update_applying_targets.insert("desktop".into());
        s.update_applying_targets.insert("mobile".into());
        assert_eq!(s.update_applying_targets.len(), 2);
        assert!(!s.action_pending);

        // 其它检查/动作不受两个更新下载影响，也不能清掉正在下载的目标。
        s.begin_action(&Action::CheckUpdate);
        assert!(s.action_pending);
        assert!(s.update_checking);
        assert!(!s.agent_sending);
        s.finish_action();
        assert!(!s.action_pending);
        assert_eq!(s.update_applying_targets.len(), 2);

        // 桌面端先完成时只结束桌面端下载，移动端仍然保持下载中。
        s.apply_update_result(
            "desktop",
            Ok(ActionResult {
                update_install_target: Some("desktop".into()),
                update_install_started: true,
                message: Some("正在安装桌面端".into()),
                ..Default::default()
            }),
        );
        assert!(s.update_installing_targets.contains("desktop"));
        assert!(!s.update_applying_targets.contains("desktop"));
        assert!(s.update_applying_targets.contains("mobile"));

        s.begin_action(&Action::SendAgentMessage {
            session_id: "s1".into(),
            content: "你好".into(),
        });
        assert!(s.agent_sending);
        assert!(s.update_applying_targets.contains("mobile"));
        s.finish_action();
        assert!(!s.agent_sending);
        assert!(s.update_applying_targets.contains("mobile"));
    }

    #[test]
    fn job_snapshot_notifies_create_and_finish_and_opens_review_target() {
        let mut s = fixture();
        s.project_id = Some("p1".into());
        let queued = Job {
            id: "j1".into(),
            project_id: "p1".into(),
            kind: "image".into(),
            state: "queued".into(),
            ..Job::default()
        };
        s.apply_snapshot(Snapshot {
            project_id: Some("p1".into()),
            jobs: vec![queued.clone()],
            assets: vec![asset("a1", "image", "pending", "good")],
            ..Snapshot::default()
        });
        assert!(
            s.global_toasts.is_empty(),
            "首次快照里的既有任务不应补发历史通知"
        );

        let mut done = queued;
        done.state = "succeeded".into();
        done.output = json!({ "asset_id": "a1" });
        s.apply_snapshot(Snapshot {
            project_id: Some("p1".into()),
            jobs: vec![done],
            assets: vec![asset("a1", "image", "pending", "good")],
            ..Snapshot::default()
        });
        assert_eq!(s.global_toasts.len(), 1);
        assert_eq!(s.global_toasts[0].title, "任务完成");
        let target = s.global_toasts[0]
            .target
            .clone()
            .expect("完成通知应带审阅目标");
        s.open_notification_target(target);
        assert_eq!(s.tab, Tab::Review);
        assert_eq!(s.review_filter, 0);
        assert_eq!(s.review_detail_id.as_deref(), Some("a1"));
        assert_eq!(s.selected_asset_id.as_deref(), Some("a1"));
    }

    #[test]
    fn background_watch_reuses_job_transition_rules_and_seeds_silently() {
        let image = Job {
            id: "j-bg-image".into(),
            project_id: "p1".into(),
            kind: "image".into(),
            state: "queued".into(),
            ..Job::default()
        };
        let check = Job {
            id: "j-bg-check".into(),
            project_id: "p1".into(),
            kind: "vision".into(),
            state: "queued".into(),
            input: json!({
                "asset_id": "a-bg",
                "review_auto_check": true,
                "review_session_id": "s-bg"
            }),
            ..Job::default()
        };
        let (seen, notices) =
            job_snapshot_notifications(&HashMap::new(), &[image.clone(), check.clone()], true);
        assert!(
            notices.is_empty(),
            "后台监听首次轮询只记录已有作业，不补发历史通知"
        );

        let mut image_done = image;
        image_done.state = "succeeded".into();
        image_done.output = json!({"asset_id": "a-bg"});
        let (seen, notices) =
            job_snapshot_notifications(&seen, &[image_done, check.clone()], false);
        assert!(notices.is_empty(), "素材任务完成后应等自动检查");

        let mut check_done = check;
        check_done.state = "succeeded".into();
        check_done.output = json!({"status": "passed"});
        let (_, notices) = job_snapshot_notifications(&seen, &[check_done], false);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].id, "review-check-j-bg-check-succeeded");
        assert_eq!(notices[0].title, "自动检查完成");
        assert_eq!(notices[0].target.asset_id, "a-bg");
        assert_eq!(notices[0].target.project_id, "p1");
    }

    #[test]
    fn auto_check_defers_task_notification_until_check_finishes() {
        let mut s = fixture();
        s.project_id = Some("p1".into());
        let image = Job {
            id: "j-image".into(),
            project_id: "p1".into(),
            kind: "image".into(),
            state: "queued".into(),
            ..Job::default()
        };
        let check = Job {
            id: "j-check".into(),
            project_id: "p1".into(),
            kind: "vision".into(),
            state: "queued".into(),
            input: json!({
                "asset_id": "a1",
                "review_auto_check": true,
                "review_session_id": "s-check"
            }),
            ..Job::default()
        };
        s.apply_snapshot(Snapshot {
            project_id: Some("p1".into()),
            jobs: vec![image.clone(), check.clone()],
            assets: vec![asset("a1", "image", "pending", "good")],
            ..Snapshot::default()
        });
        assert!(s.global_toasts.is_empty());

        let mut image_done = image;
        image_done.state = "succeeded".into();
        image_done.output = json!({"asset_id": "a1"});
        s.apply_snapshot(Snapshot {
            project_id: Some("p1".into()),
            jobs: vec![image_done, check.clone()],
            assets: vec![asset("a1", "image", "pending", "good")],
            ..Snapshot::default()
        });
        assert!(
            s.global_toasts.is_empty(),
            "素材任务先完成时，通知应等待自动检查"
        );

        let mut check_done = check;
        check_done.state = "succeeded".into();
        check_done.output = json!({"status": "needs_attention", "summary": "手部异常"});
        s.apply_snapshot(Snapshot {
            project_id: Some("p1".into()),
            jobs: vec![check_done],
            assets: vec![asset("a1", "image", "pending", "good")],
            ..Snapshot::default()
        });
        assert_eq!(s.global_toasts.len(), 1);
        assert_eq!(s.global_toasts[0].title, "自动检查完成");
        let target = s.global_toasts[0]
            .target
            .clone()
            .expect("自动检查通知应带素材目标");
        s.open_notification_target(target);
        assert_eq!(s.tab, Tab::Review);
        assert_eq!(s.review_detail_id.as_deref(), Some("a1"));
    }

    #[test]
    fn notification_click_payload_opens_matching_review_asset() {
        let mut s = fixture();
        s.project_id = Some("p1".into());
        s.assets = vec![asset("a1", "image", "pending", "good")];
        s.open_notification_click(&rune_notify::Click {
            id: "job-j1-succeeded".into(),
            info: vec![
                ("project_id".into(), "p1".into()),
                ("asset_id".into(), "a1".into()),
            ],
        });
        assert_eq!(s.tab, Tab::Review);
        assert_eq!(s.review_detail_id.as_deref(), Some("a1"));
    }

    #[test]
    fn platform_login_waiting_state_continues_polling_until_logged_in() {
        let mut s = fixture();
        s.apply_action_result(ActionResult {
            platform_login_platform: Some("douyin".into()),
            platform_login_start: Some(PlatformLoginStart {
                session_id: "login-1".into(),
                status: "waiting_user".into(),
                login_url: "https://creator.example/login".into(),
                message: "请在浏览器完成登录".into(),
            }),
            ..ActionResult::default()
        });
        assert_eq!(
            s.platform_login_watch,
            Some(("douyin".into(), "login-1".into()))
        );
        assert!(!s.platform_login_polling);

        s.apply_platform_login_status(PlatformLoginStatus {
            session_id: "login-1".into(),
            status: "waiting_user".into(),
            message: "还在登录页".into(),
            ..PlatformLoginStatus::default()
        });
        assert!(s.platform_login_watch.is_some());
        assert!(!s.platform_login_polling);

        s.apply_platform_login_status(PlatformLoginStatus {
            session_id: "login-1".into(),
            status: "logged_in".into(),
            message: "登录成功".into(),
            cookie_count: 4,
            ..PlatformLoginStatus::default()
        });
        assert!(s.platform_login_watch.is_none());
        assert!(s.platform_login_message.unwrap().contains("Cookie 4"));
        assert_eq!(s.toast.as_deref(), Some("登录成功 （Cookie 4 条）"));
    }

    #[test]
    fn project_creative_is_exposed_under_making_config() {
        assert!(ConfigCat::ALL.contains(&ConfigCat::Creative));
        assert_eq!(ConfigCat::Creative.label(), "项目设定");
        assert_eq!(ConfigCat::Creative.group(), "制作");
        assert_eq!(ConfigCat::Creative.id(), "creative");
        assert!(ConfigCat::Creative.needs_project());
        assert_eq!(
            ConfigCat::ALL
                .iter()
                .filter(|cat| cat.group() == "制作")
                .count(),
            5
        );
        assert_eq!(
            CREATIVE_FIELDS
                .iter()
                .filter(|(key, _, _)| *key == "logline")
                .count(),
            1
        );
    }

    #[test]
    fn creative_editor_loads_project_values_and_all_fields() {
        let mut s = fixture();
        s.projects[0].creative = json!({
            "genre": "悬疑",
            "logline": "雨夜的最后一班地铁",
            "visual_style_id": "style1",
            "character_ids": ["a1"],
            "scenes": ["雨夜天台", "旧仓库"],
            "keywords": ["霓虹", "悬疑"]
        });
        s.open_project_creative_editor();

        assert!(s.creative_editor_open);
        assert_eq!(
            s.creative_fields
                .get("genre")
                .map(|field| field.text.as_str()),
            Some("悬疑")
        );
        assert_eq!(
            s.creative_fields
                .get("logline")
                .map(|field| field.text.as_str()),
            Some("雨夜的最后一班地铁")
        );
        assert_eq!(
            s.creative_fields
                .get("aspect_ratio")
                .map(|field| field.text.as_str()),
            Some("16:9")
        );
        assert_eq!(
            s.creative_fields
                .get("language")
                .map(|field| field.text.as_str()),
            Some("中文")
        );
        for (key, _, _) in CREATIVE_FIELDS {
            assert!(s.creative_fields.contains_key(*key), "缺少字段 {key}");
        }
        assert_eq!(s.creative_style_id.as_deref(), Some("style1"));
        assert_eq!(s.creative_character_ids, vec!["a1"]);
        assert_eq!(s.creative_scenes.text, "雨夜天台\n旧仓库");
        assert_eq!(s.creative_keywords.text, "霓虹, 悬疑");
    }

    #[test]
    fn making_editors_open_as_modal_state_without_inline_selection() {
        let mut s = fixture();

        s.new_character();
        assert!(s.character_editor_open);
        assert_eq!(s.character_turnaround.len(), 3);
        assert!(s.character_selected.is_none());
        s.character_editor_open = false;

        s.edit_style("style1");
        assert!(s.style_editor_open);
        assert_eq!(s.style_name.text, "霓虹雨夜");
        assert_eq!(s.style_family, "film");
        assert_eq!(
            s.style_image_models.first().map(String::as_str),
            Some("ark:doubao-seedream-5-0-pro-260628")
        );
        assert_eq!(
            s.style_video_models.first().map(String::as_str),
            Some("ark:doubao-seedance-2-5-260628")
        );
        s.style_editor_open = false;

        s.new_effect();
        assert!(s.effect_editor_open);
        assert_eq!(s.effect_params.text, "{}");
        s.effect_editor_open = false;

        s.open_new_workflow_editor();
        assert!(s.workflow_editor_open);
        assert!(s.workflow_new);
        assert!(s.workflow_id.is_none());
        assert!(s.workflow_name.text.is_empty());
    }

    #[test]
    fn character_turnaround_and_style_thumbnail_use_real_project_images() {
        let mut s = fixture();
        s.new_character();

        s.open_resource_picker(ResourcePickerTarget::CharacterTurnaround(0));
        s.toggle_resource_picker_choice("a1".into());
        s.confirm_resource_picker();
        assert_eq!(s.character_turnaround[0], "a1");

        s.open_resource_picker(ResourcePickerTarget::CharacterTurnaround(1));
        s.toggle_resource_picker_choice("a3".into());
        s.confirm_resource_picker();
        assert_eq!(s.character_turnaround[1], "a3");
        assert_ne!(s.character_turnaround[0], s.character_turnaround[1]);

        s.open_resource_picker(ResourcePickerTarget::CharacterThumbnail);
        s.toggle_resource_picker_choice("a1".into());
        s.confirm_resource_picker();
        assert_eq!(s.character_thumbnail.as_deref(), Some("a1"));

        s.open_resource_picker(ResourcePickerTarget::StyleThumbnail);
        s.toggle_resource_picker_choice("a1".into());
        s.confirm_resource_picker();
        assert_eq!(s.style_thumbnail.as_deref(), Some("a1"));

        s.open_resource_picker(ResourcePickerTarget::CreativeCharacters);
        s.toggle_resource_picker_choice("a1".into());
        s.toggle_resource_picker_choice("a3".into());
        s.toggle_resource_picker_choice("a1".into());
        s.confirm_resource_picker();
        assert_eq!(s.creative_character_ids, vec!["a3"]);
    }

    #[test]
    fn style_picker_use_applies_the_card_and_closes_the_dialog() {
        let mut s = fixture();
        s.open_resource_picker(ResourcePickerTarget::CreativeStyle);

        s.use_style_card_from_picker("style-global".into());

        assert_eq!(s.creative_style_id.as_deref(), Some("style-global"));
        assert_eq!(s.resource_picker, None);
        assert!(s.resource_picker_selected.is_empty());
    }

    #[test]
    fn episode_workflow_creates_edits_and_deletes_in_modal_state() {
        let mut s = fixture();
        s.episodes = vec![Episode {
            id: "e1".into(),
            project_id: "p1".into(),
            number: 1,
            title: "序章".into(),
            summary: "开场".into(),
            status: "planned".into(),
            created_at: 1,
            updated_at: 1,
        }];

        s.new_episode();
        assert!(s.episode_editor_open);
        assert!(s.episode_selected.is_none());
        s.episode_number.replace_text("2");
        s.episode_title.replace_text("第二集");
        s.episode_summary.replace_text("剧情推进");
        s.save_episode();
        assert_eq!(s.episode_message.as_deref(), Some("保存中…"));

        s.edit_episode("e1");
        assert!(s.episode_editor_open);
        assert_eq!(s.episode_selected.as_deref(), Some("e1"));
        assert_eq!(s.episode_title.text, "序章");

        s.delete_episode("e1".into());
        assert_eq!(s.episode_message.as_deref(), Some("删除中…"));
    }

    #[test]
    fn failed_job_retry_editor_validates_modified_input() {
        let mut s = fixture();
        s.jobs = vec![Job {
            id: "j-failed".into(),
            project_id: "p1".into(),
            kind: "image".into(),
            state: "failed".into(),
            attempt: 1,
            error: Some("provider timeout".into()),
            created_at: 1,
            updated_at: 2,
            input: json!({"prompt": "原参数"}),
            output: json!({}),
        }];
        s.select_job("j-failed".into());
        assert_eq!(s.job_selected.as_deref(), Some("j-failed"));
        assert_eq!(
            s.job_retry_fields
                .get("prompt")
                .map(|edit| edit.text.as_str()),
            Some("原参数")
        );
        assert!(s.job_retry_fields.contains_key("width"));

        s.job_retry_open = true;
        s.job_retry_fields
            .get_mut("width")
            .unwrap()
            .replace_text("not-a-number");
        s.submit_job_retry(true);
        assert!(
            s.action_error
                .as_deref()
                .is_some_and(|error| error.contains("数字"))
        );

        s.action_error = None;
        s.job_retry_fields
            .get_mut("prompt")
            .unwrap()
            .replace_text("修改后的参数");
        s.job_retry_fields
            .get_mut("width")
            .unwrap()
            .replace_text("768");
        s.submit_job_retry(true);
        assert!(s.action_error.is_none());
        let repaired = s.job_retry_original.as_ref().unwrap();
        assert_eq!(repaired["prompt"], "修改后的参数");
        assert_eq!(repaired["width"], 768);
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
                creative: json!({}),
            },
            Project {
                id: "p2".into(),
                name: "第二工程".into(),
                root_path: "/tmp/p2".into(),
                status: "archived".into(),
                revision: 1,
                updated_at: 2,
                creative: json!({}),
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
                        effect: None,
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
            input: json!({}),
            output: json!({}),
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
            format: "mp4".into(),
            filename: "p1.mp4".into(),
            size_bytes: 10 * 1024 * 1024,
            sha256: "abc".into(),
            created_at: 1,
            file_path: Some("/tmp/exports/e1.mp4".into()),
        }];
        s.export_check = Some(ExportCheck {
            ok: true,
            ffmpeg: true,
            subtitle_font: true,
            blockers: Vec::new(),
            warnings: Vec::new(),
            export_dir: Some("/tmp/exports".into()),
            export_total_bytes: 10 * 1024 * 1024,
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
                ..Default::default()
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
                tool_call_id: None,
            }],
        });
        s.agent_tools = vec![AgentTool {
            name: "list_projects".into(),
            description: "列出工程".into(),
        }];
        s.characters = vec![CharacterCard {
            id: "a1".into(),
            scope: "project".into(),
            project_id: Some("p1".into()),
            name: "剑客".into(),
            appearance: "雨夜里的女剑客".into(),
            wardrobe: String::new(),
            consistency: String::new(),
            negative: String::new(),
            ref_asset_ids: Vec::new(),
            turnaround_asset_ids: Vec::new(),
            thumbnail_asset_id: None,
            has_thumbnail: false,
            builtin: false,
            readonly: false,
        }];
        s.styles = vec![serde_json::json!({
            "id": "style1",
            "name": "霓虹雨夜",
            "summary": "蓝紫霓虹与湿润反光",
            "family": "drama"
        })];
        let base = [24u8, 28, 40, 255].repeat(64 * 64);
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
            scope: "project".into(),
            project_id: Some("p1".into()),
            name: "演示工作流".into(),
            doc: wf_doc.clone(),
            revision: 2,
            created_at: 1,
            updated_at: 2,
            builtin: false,
            readonly: false,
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
