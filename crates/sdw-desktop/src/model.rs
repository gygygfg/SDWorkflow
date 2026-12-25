//! `/api/v1` 响应模型（只声明原 Rune 桌面界面需要的字段，其余字段忽略）。
//!
//! 保留完整响应字段便于与 OpenAPI 契约逐项核对；当前界面未消费的字段由 serde
//! 反序列化保留，故允许该模块内的 dead_code。
#![allow(dead_code)]

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
pub struct Data<T> {
    pub data: T,
}

#[derive(Debug, Clone, Deserialize)]
pub struct List<T> {
    pub data: Vec<T>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Health {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub schema_version: i64,
    #[serde(default)]
    pub stage: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Project {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub root_path: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub creative: serde_json::Value,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Asset {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub slot_id: Option<String>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub rel_path: String,
    #[serde(default)]
    pub review_state: String,
    #[serde(default)]
    pub quality: String,
    #[serde(default)]
    pub media_state: String,
    #[serde(default)]
    pub ai_review: Option<String>,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AssetLabel {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub removed_at: Option<i64>,
}

impl Asset {
    pub fn file_name(&self) -> &str {
        self.rel_path.rsplit('/').next().unwrap_or(&self.rel_path)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ReviewSummary {
    #[serde(default)]
    pub pending: u64,
    #[serde(default)]
    pub approved: u64,
    #[serde(default)]
    pub rejected: u64,
    #[serde(default)]
    pub rework: u64,
    #[serde(default)]
    pub total: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Branch {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_current: bool,
    #[serde(default)]
    pub revision: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TimelineClip {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub asset_id: Option<String>,
    #[serde(default)]
    pub start_ms: i64,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub effect: Option<serde_json::Value>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_one")]
    pub speed: f64,
    #[serde(default = "default_one")]
    pub volume: f64,
    #[serde(default)]
    pub fade_in_ms: i64,
    #[serde(default)]
    pub fade_out_ms: i64,
    #[serde(default)]
    pub source_in_ms: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TimelineTrack {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub clips: Vec<TimelineClip>,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub hidden: bool,
}

fn default_true() -> bool {
    true
}

fn default_one() -> f64 {
    1.0
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TimelineDoc {
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps: u32,
    #[serde(default)]
    pub tracks: Vec<TimelineTrack>,
}

impl TimelineDoc {
    pub fn duration_ms(&self) -> i64 {
        self.tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .map(|c| c.start_ms + c.duration_ms)
            .max()
            .unwrap_or(0)
    }

    pub fn clip_count(&self) -> usize {
        self.tracks.iter().map(|t| t.clips.len()).sum()
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TimelineResponse {
    #[serde(default)]
    pub branch_id: String,
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub doc: TimelineDoc,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Job {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub attempt: u32,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub input: serde_json::Value,
    #[serde(default)]
    pub output: serde_json::Value,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CostItem {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub quantity: f64,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub unit_price: f64,
    #[serde(default)]
    pub subtotal: f64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CostAsk {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub total: f64,
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub confidence: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub items: Vec<CostItem>,
    #[serde(default)]
    pub local_available: bool,
    #[serde(default)]
    pub local_reason: String,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CostDecisionResponse {
    #[serde(default)]
    pub accepted: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Episode {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub number: u32,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BlockoutObject {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(rename = "type", default)]
    pub shape: String,
    #[serde(default)]
    pub position: Vec<f64>,
    #[serde(default)]
    pub rotation: Vec<f64>,
    #[serde(default)]
    pub size: Vec<f64>,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BlockoutCamera {
    #[serde(default)]
    pub fov: f64,
    #[serde(default)]
    pub position: Vec<f64>,
    #[serde(default)]
    pub target: Vec<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BlockoutLight {
    #[serde(default)]
    pub position: Vec<f64>,
    #[serde(default)]
    pub intensity: f64,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BlockoutScene {
    #[serde(default)]
    pub version: i32,
    #[serde(default)]
    pub objects: Vec<BlockoutObject>,
    #[serde(default)]
    pub lights: Vec<BlockoutLight>,
    #[serde(default)]
    pub camera: BlockoutCamera,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BlockoutResponse {
    #[serde(default)]
    pub exists: bool,
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub scene: Option<BlockoutScene>,
    #[serde(default)]
    pub template: BlockoutScene,
    #[serde(default)]
    pub updated_at: Option<i64>,
}

impl BlockoutResponse {
    pub fn display_scene(&self) -> Option<&BlockoutScene> {
        self.scene.as_ref().or(if self.template.objects.is_empty() {
            None
        } else {
            Some(&self.template)
        })
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceScore {
    #[serde(default)]
    pub total: f64,
    #[serde(default)]
    pub grade: String,
    #[serde(default)]
    pub samples: u32,
    #[serde(default)]
    pub p95_ms: i64,
    #[serde(default)]
    pub items: u32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceSite {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub unverified: bool,
    #[serde(default)]
    pub commercial_ok: bool,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub license_risk: String,
    #[serde(default)]
    pub access: String,
    #[serde(default)]
    pub auth_env: Option<String>,
    #[serde(default)]
    pub score: Option<SourceScore>,
    #[serde(default)]
    pub homepage: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourcesResponse {
    #[serde(default)]
    pub sites: Vec<SourceSite>,
    #[serde(default)]
    pub ranked_count: u32,
    #[serde(default)]
    pub unverified_count: u32,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct SourceSearchHit {
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub width: Option<i32>,
    #[serde(default)]
    pub height: Option<i32>,
    #[serde(default)]
    pub page_url: String,
    #[serde(default)]
    pub download_url: String,
    #[serde(default)]
    pub preview_url: Option<String>,
    #[serde(default)]
    pub commercial_ok: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceSearchSite {
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub elapsed_ms: i64,
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceSearchResponse {
    #[serde(default)]
    pub results: Vec<SourceSearchHit>,
    #[serde(default)]
    pub sites: Vec<SourceSearchSite>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlatformAccount {
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub profile_dir: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub cookie_count: i64,
    #[serde(default)]
    pub last_login_at: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Platform {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub unverified: bool,
    #[serde(default)]
    pub publish_enabled: bool,
    #[serde(default)]
    pub login_url: String,
    #[serde(default)]
    pub publish_url: String,
    #[serde(default)]
    pub data_url: String,
    #[serde(default)]
    pub data_source: String,
    #[serde(default)]
    pub login_methods: Vec<String>,
    #[serde(default)]
    pub account: Option<PlatformAccount>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlatformsResponse {
    #[serde(default)]
    pub platforms: Vec<Platform>,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub config_source: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlatformWork {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlatformWorks {
    #[serde(default)]
    pub works: Vec<PlatformWork>,
    #[serde(default)]
    pub last_synced_at: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlatformLoginStart {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub login_url: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlatformLoginStatus {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub cookie_count: i64,
    #[serde(default)]
    pub matched_cookies: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PublishRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub asset_id: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Export {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub branch_id: Option<String>,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub file_path: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct JianYingExport {
    #[serde(default)]
    pub export: Export,
    #[serde(default)]
    pub draft_name: String,
    #[serde(default)]
    pub draft_dir: Option<String>,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub clip_count: usize,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ExportIssue {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ExportTimelineSummary {
    #[serde(default)]
    pub fps: u32,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub video_clips: u32,
    #[serde(default)]
    pub overlay_clips: u32,
    #[serde(default)]
    pub audio_clips: u32,
    #[serde(default)]
    pub subtitles: u32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ExportCheck {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub ffmpeg: bool,
    #[serde(default)]
    pub subtitle_font: bool,
    #[serde(default)]
    pub blockers: Vec<ExportIssue>,
    #[serde(default)]
    pub warnings: Vec<ExportIssue>,
    #[serde(default)]
    pub export_dir: Option<String>,
    #[serde(default)]
    pub export_total_bytes: u64,
    #[serde(default)]
    pub timeline: Option<ExportTimelineSummary>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Pack {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub file_path: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ProviderStatus {
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub key_present: bool,
    #[serde(default)]
    pub key_env: Option<String>,
    #[serde(default)]
    pub key_hint: Option<String>,
    #[serde(default)]
    pub local: bool,
    #[serde(default)]
    pub workflow_ready: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ProviderStatusResponse {
    #[serde(default)]
    pub providers: Vec<ProviderStatus>,
    #[serde(default)]
    pub cloud_count: u32,
    #[serde(default)]
    pub local_count: u32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ProviderCatalogItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base_url: String,
    #[serde(default)]
    pub key_env: String,
    #[serde(default)]
    pub key_present: bool,
    #[serde(default)]
    pub key_hint: Option<String>,
    #[serde(default)]
    pub docs_url: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub models: Vec<DiscoveredModel>,
    #[serde(default)]
    pub models_error: Option<String>,
    #[serde(default)]
    pub models_fetched_at: Option<i64>,
    #[serde(default)]
    pub models_from_cache: bool,
    #[serde(default)]
    pub configured_roles: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ProviderCatalogResponse {
    #[serde(default)]
    pub providers: Vec<ProviderCatalogItem>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DiscoveredModel {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub model_type: String,
    #[serde(default)]
    pub call_method: String,
    #[serde(default)]
    pub confidence: u8,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub needs_review: bool,
    #[serde(default)]
    pub source: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ModelItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub verified: bool,
    #[serde(default)]
    pub installed_bytes: u64,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub group_id: String,
    #[serde(default)]
    pub group_label: String,
    #[serde(default)]
    pub downloading: bool,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ModelsResponse {
    #[serde(default)]
    pub items: Vec<ModelItem>,
    #[serde(default)]
    pub root: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DiagnosticsCheck {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DiagnosticsCounts {
    #[serde(default)]
    pub projects: u64,
    #[serde(default)]
    pub assets: u64,
    #[serde(default)]
    pub jobs: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Diagnostics {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub schema_version: i64,
    #[serde(default)]
    pub home: String,
    #[serde(default)]
    pub db_path: String,
    #[serde(default)]
    pub log_path: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub token_configured: bool,
    #[serde(default)]
    pub tls_enabled: bool,
    #[serde(default)]
    pub update_configured: bool,
    #[serde(default)]
    pub log_upload_configured: bool,
    #[serde(default)]
    pub counts: DiagnosticsCounts,
    #[serde(default)]
    pub checks: Vec<DiagnosticsCheck>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DiagnosticsLogCounts {
    #[serde(default)]
    pub error: usize,
    #[serde(default)]
    pub warn: usize,
    #[serde(default)]
    pub info: usize,
    #[serde(default)]
    pub debug: usize,
    #[serde(default)]
    pub other: usize,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DiagnosticsLogEntry {
    #[serde(default)]
    pub ts: Option<i64>,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub event: String,
    #[serde(default)]
    pub fields: serde_json::Value,
    #[serde(default)]
    pub line: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct DiagnosticsLogsResponse {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub returned: usize,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub counts: DiagnosticsLogCounts,
    #[serde(default)]
    pub entries: Vec<DiagnosticsLogEntry>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AgentSession {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AgentMessage {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub tool_calls: Vec<serde_json::Value>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AgentProgressEvent {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub step: Option<u32>,
    #[serde(default)]
    pub round: Option<u32>,
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub arguments: Option<serde_json::Value>,
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub rejected: Option<bool>,
    #[serde(default)]
    pub elapsed_ms: Option<u64>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub enum AgentLiveEvent {
    Progress(AgentProgressEvent),
    UserAskChanged,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AgentSessionDetail {
    #[serde(default)]
    pub session: AgentSession,
    #[serde(default)]
    pub messages: Vec<AgentMessage>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AgentChatResponse {
    #[serde(default)]
    pub session: AgentSession,
    #[serde(default)]
    pub messages: Vec<AgentMessage>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AgentExecuteResponse {
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub result: serde_json::Value,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AgentUserAskOption {
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub preview_url: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AgentUserAsk {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub options: Vec<AgentUserAskOption>,
    #[serde(default)]
    pub multiple: bool,
    #[serde(default)]
    pub allow_cancel: bool,
    #[serde(default)]
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AgentUserAskAnswerResponse {
    #[serde(default)]
    pub accepted: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AgentCancelResponse {
    #[serde(default)]
    pub accepted: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AgentTool {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct ConfigItem {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub value: serde_json::Value,
    #[serde(default)]
    pub revision: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WorkflowSummary {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub revision: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CharacterCard {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub appearance: String,
    #[serde(default)]
    pub wardrobe: String,
    #[serde(default)]
    pub consistency: String,
    #[serde(default)]
    pub negative: String,
    #[serde(default)]
    pub ref_asset_ids: Vec<String>,
    #[serde(default)]
    pub turnaround_asset_ids: Vec<String>,
    #[serde(default)]
    pub thumbnail_asset_id: Option<String>,
    #[serde(default)]
    pub has_thumbnail: bool,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub readonly: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PairingCode {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub expires_at: i64,
    #[serde(default)]
    pub qr_payload: String,
    #[serde(default)]
    pub public_url: Option<String>,
    #[serde(default)]
    pub qr_svg: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct LogUploadSettings {
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub token_set: bool,
    #[serde(default)]
    pub token_hint: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub editable: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UsageSummary {
    #[serde(default)]
    pub calls: u64,
    #[serde(default)]
    pub estimated_total: f64,
    #[serde(default)]
    pub actual_total: f64,
    #[serde(default)]
    pub unsettled_calls: u64,
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub media_seconds: f64,
    #[serde(default)]
    pub characters: u64,
    #[serde(default)]
    pub currency: String,
}

// ---------------------------------------------------------------- 原生编辑器扩展

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Workflow {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub doc: serde_json::Value,
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub readonly: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WorkflowRun {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub workflow_id: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub input: serde_json::Value,
    #[serde(default)]
    pub output: serde_json::Value,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub started_at: Option<i64>,
    #[serde(default)]
    pub finished_at: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AdobeDocument {
    #[serde(default)]
    pub asset_id: String,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps: f64,
    #[serde(default)]
    pub layer_count: usize,
    #[serde(default)]
    pub layers: Vec<AdobeLayer>,
    #[serde(default)]
    pub bitmaps: Vec<serde_json::Value>,
    #[serde(default)]
    pub clips: Vec<serde_json::Value>,
    #[serde(default)]
    pub sequences: Vec<AdobeSequence>,
    #[serde(default)]
    pub media_paths: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AdobeLayer {
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub visible: bool,
    #[serde(default)]
    pub opacity: u32,
    #[serde(default)]
    pub blend: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub left: i32,
    #[serde(default)]
    pub top: i32,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AdobeSequence {
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub fps: f64,
    #[serde(default)]
    pub track_count: usize,
    #[serde(default)]
    pub clip_count: usize,
    #[serde(default)]
    pub duration_ms: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AdobeExportResult {
    #[serde(default)]
    pub asset_id: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct AdobeImportResult {
    #[serde(default)]
    pub branch_id: String,
    #[serde(default)]
    pub branch_name: String,
    #[serde(default)]
    pub revision: i64,
    #[serde(default)]
    pub track_count: usize,
    #[serde(default)]
    pub clip_count: usize,
    #[serde(default)]
    pub warnings: Vec<String>,
}
