//! `/api/v1` 原生客户端。
//!
//! 复用 `sdwd --service` 的 rest / SSE 约定，不引入 WebView：
//! 所有请求在 Rune 的 `Latest` 后台线程池里阻塞执行，完成后由 `poll` 回到 UI 线程。

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::model::*;

/// Agent 一轮对话会在服务端同步等待模型/工具结果，耗时可能远超普通接口的 15 秒。
const AGENT_CHAT_TIMEOUT: Duration = Duration::from_secs(3600);
const AGENT_EXECUTE_TIMEOUT: Duration = Duration::from_secs(30);
/// 平台登录要先启动有头浏览器、等待 CDP 端口并导航登录页，正常也可能超过 15 秒。
const PLATFORM_LOGIN_TIMEOUT: Duration = Duration::from_secs(90);
/// 视频导出、剪映草稿打包和工程打包会同步合成大文件，不能套用普通接口的 15 秒超时。
const EXPORT_TIMEOUT: Duration = Duration::from_secs(3600);
/// 桌面更新要下载并校验完整安装包，不能沿用普通接口的 15 秒超时。
const UPDATE_APPLY_TIMEOUT: Duration = Duration::from_secs(1800);

#[derive(Clone)]
pub struct Client {
    base: String,
    token: Option<String>,
    http: reqwest::blocking::Client,
}

#[derive(Debug)]
enum MobileUpdateDownloadError {
    Fallback(String),
    Rejected(String),
}

#[derive(Clone, Debug, Default)]
pub struct FetchRequest {
    pub tab: String,
    pub project_id: Option<String>,
    pub platform_id: Option<String>,
    pub agent_session_id: Option<String>,
    pub config_cat: String,
    pub workflow_id: Option<String>,
    pub library_global: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub health: Option<Health>,
    pub projects: Vec<Project>,
    pub project_id: Option<String>,
    pub branch_id: Option<String>,
    pub assets: Vec<Asset>,
    pub review_summary: Option<ReviewSummary>,
    pub branches: Vec<Branch>,
    pub timeline: Option<TimelineResponse>,
    pub timeline_raw_doc: Option<serde_json::Value>,
    pub jobs: Vec<Job>,
    pub episodes: Vec<Episode>,
    pub blockout: Option<BlockoutResponse>,
    pub blockout_raw_scene: Option<serde_json::Value>,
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
    pub models: Option<ModelsResponse>,
    pub diagnostics: Option<Diagnostics>,
    pub diagnostics_logs: Option<DiagnosticsLogsResponse>,
    pub log_upload_settings: Option<LogUploadSettings>,
    pub agent_tools: Vec<AgentTool>,
    pub agent_approval: Option<serde_json::Value>,
    pub desktop_config: Option<serde_json::Value>,
    pub review_auto_approve: bool,
    pub review_auto_check: bool,
    pub usage: Option<UsageSummary>,
    pub budget: Option<serde_json::Value>,
    pub devices: Vec<serde_json::Value>,
    pub p2p: Option<serde_json::Value>,
    pub update: Option<serde_json::Value>,
    pub styles: Vec<serde_json::Value>,
    pub global_styles: Vec<serde_json::Value>,
    pub effects: Vec<serde_json::Value>,
    pub global_effects: Vec<serde_json::Value>,
    pub workflows: Vec<Workflow>,
    pub global_workflows: Vec<Workflow>,
    pub workflow_id: Option<String>,
    pub workflow_runs: Vec<WorkflowRun>,
    pub characters: Vec<CharacterCard>,
    pub global_characters: Vec<CharacterCard>,
    pub agent_sessions: Vec<AgentSession>,
    pub agent_session_id: Option<String>,
    pub agent_detail: Option<AgentSessionDetail>,
    pub agent_user_ask: Option<AgentUserAsk>,
    pub cost_pending: Option<CostAsk>,
    pub cost_confirmation_enabled: bool,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ActionResult {
    pub message: Option<String>,
    pub search: Option<SourceSearchResponse>,
    pub created_project_id: Option<String>,
    pub created_job_id: Option<String>,
    pub created_episode_id: Option<String>,
    pub deleted_episode_id: Option<String>,
    pub created_session_id: Option<String>,
    pub deleted_session_id: Option<String>,
    pub created_workflow_id: Option<String>,
    pub created_character_id: Option<String>,
    pub created_style_id: Option<String>,
    pub created_effect_id: Option<String>,
    pub created_asset_id: Option<String>,
    pub imported_assets: Vec<Asset>,
    pub timeline: Option<TimelineResponse>,
    pub timeline_raw_doc: Option<serde_json::Value>,
    pub blockout_scene: Option<serde_json::Value>,
    pub blockout_revision: Option<i64>,
    pub pairing_code: Option<PairingCode>,
    pub adobe_document: Option<AdobeDocument>,
    pub adobe_import: Option<AdobeImportResult>,
    pub export_message: Option<String>,
    pub log_upload_settings: Option<LogUploadSettings>,
    pub desktop_config: Option<serde_json::Value>,
    pub review_auto_approve: Option<bool>,
    pub review_auto_check: Option<bool>,
    pub cancel_accepted: Option<bool>,
    pub agent_cancelled: bool,
    pub agent_code_key: Option<String>,
    pub agent_code_result: Option<AgentExecuteResponse>,
    pub platform_login_platform: Option<String>,
    pub platform_login_start: Option<PlatformLoginStart>,
    pub platform_login_status: Option<PlatformLoginStatus>,
    /// 更新安装器已经启动的目标（desktop / mobile）；界面据此保持「安装中…」。
    pub update_install_target: Option<String>,
    pub update_install_started: bool,
}

#[derive(Clone, Debug)]
pub enum Action {
    CreateProject {
        name: String,
        root_path: String,
    },
    UpdateProjectStatus {
        id: String,
        status: String,
    },
    UpdateProjectCreative {
        id: String,
        creative: serde_json::Value,
    },
    ImportAssets {
        project_id: String,
        paths: Vec<PathBuf>,
    },
    DeleteProject {
        id: String,
    },
    ReviewAsset {
        asset_id: String,
        action: String,
        note: String,
        parameters: Option<serde_json::Value>,
    },
    BatchReview {
        asset_ids: Vec<String>,
        action: String,
        note: String,
        parameters: Option<serde_json::Value>,
        project_id: Option<String>,
    },
    CreateJob {
        project_id: String,
        kind: String,
        input: serde_json::Value,
    },
    DecideCost {
        id: String,
        decision: String,
    },
    SaveCostConfirmation {
        enabled: bool,
    },
    CancelJob {
        id: String,
    },
    RetryJob {
        id: String,
        input: Option<serde_json::Value>,
    },
    CreateEpisode {
        project_id: String,
        number: Option<u32>,
        title: String,
        summary: String,
        status: String,
    },
    UpdateEpisode {
        id: String,
        number: Option<u32>,
        title: String,
        summary: String,
        status: String,
    },
    DeleteEpisode {
        id: String,
    },
    CreateExport {
        project_id: String,
        branch_id: Option<String>,
    },
    CreateJianYingExport {
        project_id: String,
        branch_id: Option<String>,
    },
    BatchExport {
        project_ids: Vec<String>,
    },
    OpenExportDirectory {
        path: String,
    },
    RevealExportFile {
        path: String,
    },
    DownloadAsset {
        asset_id: String,
        filename: String,
        kind: String,
    },
    DownloadExport {
        export_id: String,
        filename: String,
    },
    CreatePack {
        project_id: String,
    },
    CreateAgentSession {
        project_id: Option<String>,
    },
    SendAgentMessage {
        session_id: String,
        content: String,
    },
    ExecuteAgentCode {
        session_id: String,
        language: String,
        code: String,
        key: String,
    },
    AnswerAgentUserAsk {
        id: String,
        selected: Vec<String>,
        cancelled: bool,
    },
    CancelAgentChat {
        session_id: String,
    },
    DeleteAgentSession {
        id: String,
    },
    SearchSources {
        q: String,
        kind: Option<String>,
        site: Option<String>,
    },
    ImportSource {
        project_id: String,
        hit: SourceSearchHit,
    },
    PlatformLogin {
        id: String,
        project_id: Option<String>,
    },
    PlatformLoginStatus {
        platform: String,
        session_id: String,
    },
    PlatformLogout {
        id: String,
    },
    PlatformSync {
        id: String,
    },
    SaveAgentSendMode {
        mode: String,
    },
    SaveCloseBehavior {
        tray: bool,
    },
    SaveReviewConfig {
        auto_approve: bool,
    },
    SaveReviewAutoCheck {
        enabled: bool,
    },
    SaveDesktopConfig {
        value: serde_json::Value,
    },
    SaveLogUploadSettings {
        url: String,
        token: String,
    },
    ClearLogUploadSettings,
    UploadLogs {
        note: String,
    },
    SaveAgentApproval {
        mode: String,
        picked: Vec<String>,
    },
    CheckUpdate,
    ApplyUpdate,
    ApplyMobileUpdate,
    SaveTimeline {
        project_id: String,
        branch_id: Option<String>,
        doc: serde_json::Value,
        expected_revision: i64,
    },
    SaveBlockout {
        project_id: String,
        scene: serde_json::Value,
        expected_revision: i64,
    },
    CreatePairingCode,
    InstallModel {
        id: String,
    },
    RevokeDevice {
        id: String,
    },
    CreateLibraryWorkflow {
        scope: String,
        project_id: Option<String>,
        name: String,
        doc: serde_json::Value,
    },
    UpdateWorkflow {
        id: String,
        expected_revision: i64,
        name: String,
        doc: serde_json::Value,
    },
    DeleteWorkflow {
        id: String,
    },
    StartWorkflowRun {
        id: String,
        project_id: Option<String>,
        input: serde_json::Value,
    },
    CancelWorkflowRun {
        id: String,
    },
    RetryWorkflowRun {
        id: String,
    },
    CreateCharacter {
        scope: String,
        project_id: Option<String>,
        card: serde_json::Value,
    },
    UpdateCharacter {
        id: String,
        card: serde_json::Value,
    },
    DeleteCharacter {
        id: String,
    },
    CreateStyle {
        scope: String,
        project_id: Option<String>,
        card: serde_json::Value,
    },
    UpdateStyle {
        id: String,
        card: serde_json::Value,
    },
    DeleteStyle {
        id: String,
    },
    CreateEffect {
        scope: String,
        project_id: Option<String>,
        card: serde_json::Value,
    },
    UpdateEffect {
        id: String,
        card: serde_json::Value,
    },
    DeleteEffect {
        id: String,
    },
    PlatformPublish {
        platform_id: String,
        asset_id: String,
        title: String,
        desc: String,
        tags: Vec<String>,
        cover_asset_id: Option<String>,
    },
    AdobeOpen {
        project_id: String,
        path: String,
    },
    AdobeImportTimeline {
        asset_id: String,
        sequence_index: usize,
        branch_name: Option<String>,
    },
    AdobeExportFla {
        project_id: String,
        branch_id: Option<String>,
        filename: Option<String>,
    },
    AdobeExportPremiere {
        project_id: String,
        branch_id: Option<String>,
    },
    SavePhotoAsset {
        project_id: String,
        filename: String,
        png: Vec<u8>,
    },
    SavePhotoPsd {
        project_id: String,
        filename: String,
        width: u32,
        height: u32,
        layers: Vec<serde_json::Value>,
    },
}

fn q(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn scope_path(base: &str, scope: &str, project_id: Option<&str>) -> String {
    match (scope, project_id) {
        ("project", Some(pid)) => format!("{base}?scope=project&project_id={}", q(pid)),
        ("global", _) => format!("{base}?scope=global"),
        _ => base.to_string(),
    }
}

fn hint(value: &serde_json::Value) -> Option<String> {
    value
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .map(str::to_owned)
}

impl Client {
    pub fn from_env() -> Self {
        #[cfg(target_os = "android")]
        if let Some((base, token)) = android_runtime_config() {
            return Self::new(base, token);
        }
        let addr = std::env::var("SDW_DESKTOP_API")
            .or_else(|_| std::env::var("SDW_ADDR"))
            .unwrap_or_else(|_| "127.0.0.1:18765".into());
        let base = if addr.starts_with("http://") || addr.starts_with("https://") {
            addr
        } else {
            format!("http://{addr}")
        };
        Self::new(
            base.trim_end_matches('/').to_owned(),
            std::env::var("SDW_TOKEN").ok(),
        )
    }

    pub fn new(base: String, token: Option<String>) -> Self {
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(4))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());
        Self { base, token, http }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// 读取全应用 SSE，只把 Agent 运行进度回传给 UI 线程；返回 `false` 表示接收端已关闭。
    pub fn stream_agent_events<F: Fn()>(&self, tx: &Sender<AgentLiveEvent>, wake: &F) -> bool {
        let Ok(http) = reqwest::blocking::Client::builder()
            .timeout(None)
            .connect_timeout(Duration::from_secs(4))
            .build()
        else {
            return true;
        };
        let mut req = http.get(format!("{}/api/v1/events", self.base));
        if let Some(token) = &self.token {
            req = req.bearer_auth(token);
        }
        let Ok(res) = req.send() else {
            return true;
        };
        if !res.status().is_success() {
            return true;
        }
        for line in BufReader::new(res).lines() {
            let Ok(line) = line else {
                return true;
            };
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<serde_json::Value>(data.trim()) else {
                continue;
            };
            if value.get("type").and_then(serde_json::Value::as_str) != Some("invalidate")
                || value.get("topic").and_then(serde_json::Value::as_str) != Some("agent")
            {
                continue;
            }
            let Some(progress) = value.get("data") else {
                continue;
            };
            let event = match progress.get("kind").and_then(serde_json::Value::as_str) {
                Some("agent_progress") => {
                    let Ok(event) = serde_json::from_value::<AgentProgressEvent>(progress.clone())
                    else {
                        continue;
                    };
                    AgentLiveEvent::Progress(event)
                }
                Some("agent_user_ask") => AgentLiveEvent::UserAskChanged,
                _ => continue,
            };
            if tx.send(event).is_err() {
                return false;
            }
            wake();
        }
        true
    }

    fn request(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, String> {
        self.request_with_timeout(method, path, body, None)
    }

    fn request_with_timeout(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&serde_json::Value>,
        timeout: Option<Duration>,
    ) -> Result<serde_json::Value, String> {
        let url = format!("{}{}", self.base, path);
        let mut req = self.http.request(method, url);
        if let Some(timeout) = timeout {
            req = req.timeout(timeout);
        }
        if let Some(token) = &self.token {
            req = req.bearer_auth(token);
        }
        if let Some(body) = body {
            req = req.json(body);
        }
        let res = req
            .send()
            .map_err(|e| format!("无法连接服务 {}：{e}", self.base))?;
        let status = res.status();
        let text = res.text().unwrap_or_default();
        let payload: serde_json::Value = if text.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(serde_json::Value::Null)
        };
        if !status.is_success() {
            return Err(hint(&payload).unwrap_or_else(|| format!("HTTP {}", status.as_u16())));
        }
        Ok(payload)
    }

    fn request_bytes(
        &self,
        method: reqwest::Method,
        path: &str,
        content_type: &str,
        body: &[u8],
    ) -> Result<serde_json::Value, String> {
        self.request_bytes_with_timeout(method, path, content_type, body, None)
    }

    fn request_bytes_with_timeout(
        &self,
        method: reqwest::Method,
        path: &str,
        content_type: &str,
        body: &[u8],
        timeout: Option<Duration>,
    ) -> Result<serde_json::Value, String> {
        let url = format!("{}{}", self.base, path);
        let mut req = self
            .http
            .request(method, url)
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .body(body.to_vec());
        if let Some(timeout) = timeout {
            req = req.timeout(timeout);
        }
        if let Some(token) = &self.token {
            req = req.bearer_auth(token);
        }
        let res = req
            .send()
            .map_err(|e| format!("无法连接服务 {}：{e}", self.base))?;
        let status = res.status();
        let text = res.text().unwrap_or_default();
        let payload: serde_json::Value = if text.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(serde_json::Value::Null)
        };
        if !status.is_success() {
            return Err(hint(&payload).unwrap_or_else(|| format!("HTTP {}", status.as_u16())));
        }
        Ok(payload)
    }

    fn get_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        self.get_bytes_with_timeout(path, None)
    }

    fn get_bytes_with_timeout(
        &self,
        path: &str,
        timeout: Option<Duration>,
    ) -> Result<Vec<u8>, String> {
        let url = format!("{}{}", self.base, path);
        let mut req = self.http.get(url);
        if let Some(timeout) = timeout {
            req = req.timeout(timeout);
        }
        if let Some(token) = &self.token {
            req = req.bearer_auth(token);
        }
        let res = req
            .send()
            .map_err(|e| format!("无法连接服务 {}：{e}", self.base))?;
        let status = res.status();
        if !status.is_success() {
            let text = res.text().unwrap_or_default();
            let payload: serde_json::Value =
                serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
            return Err(
                hint(&payload).unwrap_or_else(|| format!("资源读取失败：HTTP {}", status.as_u16()))
            );
        }
        res.bytes()
            .map(|b| b.to_vec())
            .map_err(|e| format!("读取资源失败：{e}"))
    }

    /// 手机端导出 FLA / Premiere 交换包 / PSD 后，把服务端生成的文件直接下载到手机。
    fn append_android_export_download(
        &self,
        message: String,
        asset_id: &str,
        filename: &str,
    ) -> Result<String, String> {
        #[cfg(target_os = "android")]
        if !asset_id.is_empty() {
            let name = safe_download_filename(filename, asset_id);
            let bytes = self.get_bytes_with_timeout(
                &format!("/api/v1/assets/{}/file", q(asset_id)),
                Some(EXPORT_TIMEOUT),
            )?;
            let saved = save_download_bytes(&name, &bytes, download_mime(&name, ""))?;
            return Ok(format!("{message}，{saved}"));
        }
        #[cfg(not(target_os = "android"))]
        let _ = (asset_id, filename);
        Ok(message)
    }

    fn download_mobile_update(
        &self,
        version: &str,
        expected_sha256: &str,
        expected_size: u64,
    ) -> Result<PathBuf, MobileUpdateDownloadError> {
        crate::system_files::validate_apk_update_metadata(expected_sha256, expected_size)
            .map_err(MobileUpdateDownloadError::Rejected)?;
        let url = format!("{}/api/v1/update/mobile.apk", self.base);
        let mut request = self.http.get(url).timeout(Duration::from_secs(600)).header(
            reqwest::header::ACCEPT,
            "application/vnd.android.package-archive",
        );
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let mut response = request
            .send()
            .map_err(|error| MobileUpdateDownloadError::Fallback(error.to_string()))?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().unwrap_or_default();
            let payload: serde_json::Value =
                serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
            return Err(MobileUpdateDownloadError::Fallback(
                hint(&payload).unwrap_or_else(|| format!("HTTP {}", status.as_u16())),
            ));
        }
        if response
            .content_length()
            .is_some_and(|length| length != expected_size)
        {
            return Err(MobileUpdateDownloadError::Rejected(
                "移动端安装包响应大小与桌面端验签清单不一致".into(),
            ));
        }

        let destination =
            mobile_update_cache_path(version).map_err(MobileUpdateDownloadError::Fallback)?;
        let directory = destination
            .parent()
            .ok_or_else(|| MobileUpdateDownloadError::Fallback("移动端更新目录不存在".into()))?;
        std::fs::create_dir_all(directory)
            .map_err(|error| MobileUpdateDownloadError::Fallback(error.to_string()))?;
        let part = destination.with_extension("apk.part");
        let _ = std::fs::remove_file(&part);
        let result = (|| {
            let mut file = File::create(&part)
                .map_err(|error| MobileUpdateDownloadError::Fallback(error.to_string()))?;
            let mut total = 0u64;
            let mut buffer = [0u8; 64 * 1024];
            loop {
                let read = response
                    .read(&mut buffer)
                    .map_err(|error| MobileUpdateDownloadError::Fallback(error.to_string()))?;
                if read == 0 {
                    break;
                }
                total += read as u64;
                if total > expected_size {
                    return Err(MobileUpdateDownloadError::Rejected(
                        "移动端安装包大小超过桌面端验签清单".into(),
                    ));
                }
                file.write_all(&buffer[..read])
                    .map_err(|error| MobileUpdateDownloadError::Fallback(error.to_string()))?;
            }
            file.sync_all()
                .map_err(|error| MobileUpdateDownloadError::Fallback(error.to_string()))?;
            drop(file);
            crate::system_files::verify_apk_update(&part, expected_sha256, expected_size)
                .map_err(MobileUpdateDownloadError::Rejected)?;
            if destination.exists() {
                std::fs::remove_file(&destination)
                    .map_err(|error| MobileUpdateDownloadError::Fallback(error.to_string()))?;
            }
            std::fs::rename(&part, &destination)
                .map_err(|error| MobileUpdateDownloadError::Fallback(error.to_string()))?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        result.map(|()| destination)
    }

    /// 读取视频源文件供原生预览播放器使用；大文件允许更长的下载时间。
    pub fn fetch_asset_file_bytes(&self, asset_id: &str) -> Result<Vec<u8>, String> {
        self.get_bytes_with_timeout(
            &format!("/api/v1/assets/{}/file", q(asset_id)),
            Some(Duration::from_secs(300)),
        )
    }

    /// 读取图片素材原始字节；PSD 素材走合成预览 PNG。
    pub fn fetch_image_bytes(&self, asset_id: &str, psd_preview: bool) -> Result<Vec<u8>, String> {
        if psd_preview {
            self.get_bytes(&format!(
                "/api/v1/adobe/assets/{asset_id}/psd/preview?w=2048"
            ))
        } else {
            self.get_bytes(&format!("/api/v1/assets/{asset_id}/file"))
        }
    }

    pub fn fetch_thumbnail_bytes(&self, asset_id: &str) -> Result<Vec<u8>, String> {
        self.get_bytes(&format!("/api/v1/assets/{}/thumb?w=320", q(asset_id)))
    }

    pub fn fetch_style_frame_bytes(&self, style_id: &str) -> Result<Vec<u8>, String> {
        self.get_bytes(&format!("/api/v1/styles/{}/frame", q(style_id)))
    }

    /// 读取系统生成的素材标签；修改弹窗用这些标签还原实际生成参数。
    pub fn fetch_asset_labels(&self, asset_id: &str) -> Result<Vec<AssetLabel>, String> {
        self.get_tab(&format!("/api/v1/assets/{}/labels", q(asset_id)))
    }

    /// 读取生成该素材的原作业输入，补充 prompt 等未写成标签的参数。
    pub fn fetch_job(&self, job_id: &str) -> Result<Job, String> {
        self.get_data(&format!("/api/v1/jobs/{}", q(job_id)))
    }

    pub fn fetch_character_thumbnail_bytes(&self, character_id: &str) -> Result<Vec<u8>, String> {
        self.get_bytes(&format!("/api/v1/characters/{}/thumbnail", q(character_id)))
    }

    fn get_value(&self, path: &str) -> Result<serde_json::Value, String> {
        self.request(reqwest::Method::GET, path, None)
    }

    fn get_data<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        let payload = self.get_value(path)?;
        let env: Data<T> =
            serde_json::from_value(payload).map_err(|e| format!("响应解析失败：{e}"))?;
        Ok(env.data)
    }

    fn get_data_with_timeout<T: DeserializeOwned>(
        &self,
        path: &str,
        timeout: Duration,
    ) -> Result<T, String> {
        let payload = self.request_with_timeout(reqwest::Method::GET, path, None, Some(timeout))?;
        let env: Data<T> =
            serde_json::from_value(payload).map_err(|e| format!("响应解析失败：{e}"))?;
        Ok(env.data)
    }

    fn get_tab<T: DeserializeOwned>(&self, path: &str) -> Result<Vec<T>, String> {
        let payload = self.get_value(path)?;
        let env: List<T> =
            serde_json::from_value(payload).map_err(|e| format!("响应解析失败：{e}"))?;
        Ok(env.data)
    }

    fn get_scope<T: DeserializeOwned>(
        &self,
        base: &str,
        scope: &str,
        project_id: Option<&str>,
    ) -> Vec<T> {
        self.get_tab::<T>(&scope_path(base, scope, project_id))
            .unwrap_or_default()
    }

    fn post_data<T: DeserializeOwned>(
        &self,
        path: &str,
        body: serde_json::Value,
    ) -> Result<T, String> {
        let payload = self.request(reqwest::Method::POST, path, Some(&body))?;
        let env: Data<T> =
            serde_json::from_value(payload).map_err(|e| format!("响应解析失败：{e}"))?;
        Ok(env.data)
    }

    fn patch_data<T: DeserializeOwned>(
        &self,
        path: &str,
        body: serde_json::Value,
    ) -> Result<T, String> {
        let payload = self.request(reqwest::Method::PATCH, path, Some(&body))?;
        let env: Data<T> =
            serde_json::from_value(payload).map_err(|e| format!("响应解析失败：{e}"))?;
        Ok(env.data)
    }

    fn post_data_with_timeout<T: DeserializeOwned>(
        &self,
        path: &str,
        body: serde_json::Value,
        timeout: Duration,
    ) -> Result<T, String> {
        let payload =
            self.request_with_timeout(reqwest::Method::POST, path, Some(&body), Some(timeout))?;
        let env: Data<T> =
            serde_json::from_value(payload).map_err(|e| format!("响应解析失败：{e}"))?;
        Ok(env.data)
    }

    pub fn health(&self) -> Result<Health, String> {
        self.get_data("/api/v1/health")
    }

    /// 诊断页独立加载：只取小体积诊断快照和日志上传设置，不等待整份页面快照，
    /// 这样移动端/P2P 慢链路不会因为日志或其它配置请求而一直停在“尚未加载”。
    pub fn load_diagnostics(&self) -> Result<(Diagnostics, Option<LogUploadSettings>), String> {
        let diagnostics = self
            .get_data_with_timeout::<Diagnostics>("/api/v1/diagnostics", Duration::from_secs(30))?;
        let settings = self
            .get_data::<LogUploadSettings>("/api/v1/diagnostics/log-upload")
            .ok();
        Ok((diagnostics, settings))
    }

    /// 运行日志独立加载，允许比普通接口更长的超时，避免日志较多时卡住诊断页。
    pub fn load_diagnostics_logs(&self) -> Result<DiagnosticsLogsResponse, String> {
        self.get_data_with_timeout::<DiagnosticsLogsResponse>(
            "/api/v1/diagnostics/logs?level=all&limit=200",
            Duration::from_secs(30),
        )
    }

    /// Android 后台任务监听只需要作业列表，不加载整份界面快照。
    #[cfg(target_os = "android")]
    pub fn fetch_jobs(&self) -> Result<Vec<Job>, String> {
        self.get_tab::<Job>("/api/v1/jobs?limit=100")
    }

    fn load_provider_catalog(&self, snap: &mut Snapshot) {
        if let Ok(data) = self.get_data::<ProviderCatalogResponse>("/api/v1/providers/catalog") {
            snap.provider_catalog = Some(data);
        }
    }

    pub fn load_snapshot(&self, req: &FetchRequest) -> Result<Snapshot, String> {
        let mut snap = Snapshot::default();
        let health = self.health()?;
        snap.health = Some(health);
        if let Ok(payload) = self.get_value("/api/v1/config/desktop/default/resolve?scope=global") {
            snap.desktop_config = payload
                .get("data")
                .and_then(|data| data.get("value"))
                .cloned();
        }
        snap.review_auto_approve = self
            .get_value("/api/v1/config/review/manual_import/resolve?scope=global")
            .ok()
            .and_then(|payload| {
                payload
                    .get("data")?
                    .get("value")?
                    .get("auto_approve")?
                    .as_bool()
            })
            .unwrap_or(false);
        snap.review_auto_check = self
            .get_value("/api/v1/config/review/auto_check/resolve?scope=global")
            .ok()
            .and_then(|payload| payload.get("data")?.get("value")?.get("enabled")?.as_bool())
            .unwrap_or(false);
        snap.cost_confirmation_enabled = self
            .get_value("/api/v1/config/cost/confirmation/resolve?scope=global")
            .ok()
            .and_then(|payload| payload.get("data")?.get("value")?.get("enabled")?.as_bool())
            .unwrap_or(true);

        let note_err = |snap: &mut Snapshot, what: &str, err: String| {
            if snap.errors.len() < 6 {
                snap.errors.push(format!("{what}：{err}"));
            }
        };

        match self.get_tab::<Project>("/api/v1/projects?limit=100") {
            Ok(list) => snap.projects = list,
            Err(e) => note_err(&mut snap, "工程列表", e),
        }
        match self.get_tab::<Job>("/api/v1/jobs?limit=100") {
            Ok(list) => snap.jobs = list,
            Err(e) => note_err(&mut snap, "作业列表", e),
        }
        match self.get_tab::<CostAsk>("/api/v1/cost/pending") {
            Ok(list) => snap.cost_pending = list.into_iter().next(),
            Err(e) => note_err(&mut snap, "云端花费确认", e),
        }

        // 请求里记的工程已不存在时回落到第一个工程。
        let effective_project = req
            .project_id
            .as_ref()
            .filter(|id| snap.projects.iter().any(|p| &p.id == *id))
            .cloned()
            .or_else(|| snap.projects.first().map(|p| p.id.clone()));
        snap.project_id = effective_project.clone();

        // 资源库是工程级共享数据，所有工作台都从同一 API 读取，避免切换页签后
        // 出现编辑页看不到配置页资源或被空快照覆盖的问题。
        snap.global_styles = self.get_scope::<serde_json::Value>("/api/v1/styles", "global", None);
        snap.styles = effective_project
            .as_deref()
            .map(|pid| self.get_scope::<serde_json::Value>("/api/v1/styles", "project", Some(pid)))
            .unwrap_or_else(|| snap.global_styles.clone());

        snap.global_characters =
            self.get_scope::<CharacterCard>("/api/v1/characters", "global", None);
        snap.characters = effective_project
            .as_deref()
            .map(|pid| self.get_scope::<CharacterCard>("/api/v1/characters", "project", Some(pid)))
            .unwrap_or_else(|| snap.global_characters.clone());

        snap.global_effects =
            self.get_scope::<serde_json::Value>("/api/v1/effects", "global", None);
        snap.effects = effective_project
            .as_deref()
            .map(|pid| self.get_scope::<serde_json::Value>("/api/v1/effects", "project", Some(pid)))
            .unwrap_or_else(|| snap.global_effects.clone());

        let global_workflows = self.get_scope::<Workflow>("/api/v1/workflows", "global", None);
        let project_workflows = effective_project
            .as_deref()
            .map(|pid| self.get_scope::<Workflow>("/api/v1/workflows", "project", Some(pid)))
            .unwrap_or_else(|| global_workflows.clone());
        let active_workflows = if req.library_global || effective_project.is_none() {
            &global_workflows
        } else {
            &project_workflows
        };
        let selected_workflow = req
            .workflow_id
            .as_ref()
            .filter(|id| {
                project_workflows
                    .iter()
                    .chain(global_workflows.iter())
                    .any(|workflow| &workflow.id == *id)
            })
            .cloned()
            .or_else(|| active_workflows.first().map(|workflow| workflow.id.clone()));
        snap.global_workflows = global_workflows;
        snap.workflows = project_workflows;
        snap.workflow_id = selected_workflow.clone();
        if let Some(wid) = selected_workflow
            && let Ok(runs) =
                self.get_tab::<WorkflowRun>(&format!("/api/v1/workflows/{wid}/runs?limit=20"))
        {
            snap.workflow_runs = runs;
        }

        if let Some(pid) = &effective_project {
            if let Ok(episodes) =
                self.get_tab::<Episode>(&format!("/api/v1/projects/{pid}/episodes"))
            {
                snap.episodes = episodes;
            }
            match self.get_tab::<Asset>(&format!("/api/v1/projects/{pid}/assets?limit=300")) {
                Ok(list) => snap.assets = list,
                Err(e) => note_err(&mut snap, "素材", e),
            }
            if let Ok(summary) =
                self.get_data::<ReviewSummary>(&format!("/api/v1/projects/{pid}/review-summary"))
            {
                snap.review_summary = Some(summary);
            }
            match self.get_tab::<Branch>(&format!("/api/v1/projects/{pid}/branches")) {
                Ok(list) => {
                    snap.branch_id = list
                        .iter()
                        .find(|b| b.is_current)
                        .or_else(|| list.first())
                        .map(|b| b.id.clone());
                    snap.branches = list;
                }
                Err(e) => note_err(&mut snap, "分支", e),
            }
            let branch_query = snap
                .branch_id
                .as_ref()
                .map(|b| format!("?branch_id={}", q(b)))
                .unwrap_or_default();
            if let Ok(payload) =
                self.get_value(&format!("/api/v1/projects/{pid}/timeline{branch_query}"))
                && let Some(data) = payload.get("data")
            {
                snap.timeline_raw_doc = data.get("doc").cloned();
                if let Ok(tl) = serde_json::from_value::<TimelineResponse>(data.clone()) {
                    snap.timeline = Some(tl);
                }
            }
            match self.get_tab::<Export>(&format!("/api/v1/projects/{pid}/exports")) {
                Ok(list) => snap.exports = list,
                Err(e) => note_err(&mut snap, "导出记录", e),
            }
            if let Ok(check) = self.get_data::<ExportCheck>(&format!(
                "/api/v1/projects/{pid}/export-check{branch_query}"
            )) {
                snap.export_check = Some(check);
            }
            match self.get_tab::<Pack>(&format!("/api/v1/projects/{pid}/packs")) {
                Ok(list) => snap.packs = list,
                Err(e) => note_err(&mut snap, "工程包", e),
            }
            if let Ok(payload) = self.get_value(&format!("/api/v1/projects/{pid}/blockout"))
                && let Some(data) = payload.get("data")
            {
                let raw = data
                    .get("scene")
                    .filter(|v| !v.is_null())
                    .or_else(|| data.get("template"))
                    .cloned();
                snap.blockout_raw_scene = raw;
                if let Ok(scene) = serde_json::from_value::<BlockoutResponse>(data.clone()) {
                    snap.blockout = Some(scene);
                }
            }
        }

        match req.tab.as_str() {
            // 审阅修改 / 失败作业重做都提供供应商与模型下拉，不能只在配置页加载目录。
            "review" | "jobs" => {
                self.load_provider_catalog(&mut snap);
            }
            "sources" => {
                if let Ok(data) = self.get_data::<SourcesResponse>("/api/v1/sources") {
                    snap.sources = Some(data);
                }
            }
            "platforms" => {
                if let Ok(data) = self.get_data::<PlatformsResponse>("/api/v1/platforms") {
                    snap.platform_verified = data.verified;
                    snap.platform_config_source = data.config_source;
                    snap.platforms = data.platforms;
                }
                let active = req
                    .platform_id
                    .as_ref()
                    .filter(|id| snap.platforms.iter().any(|p| &p.id == *id))
                    .cloned()
                    .or_else(|| snap.platforms.first().map(|p| p.id.clone()));
                snap.platform_id = active.clone();
                if let Some(id) = active {
                    if let Ok(data) =
                        self.get_data::<PlatformWorks>(&format!("/api/v1/platforms/{id}/works"))
                    {
                        snap.platform_works = Some(data);
                    }
                    if let Ok(list) =
                        self.get_tab::<PublishRecord>(&format!("/api/v1/platforms/{id}/publishes"))
                    {
                        snap.platform_publishes = list;
                    }
                }
            }
            "config" => {
                if let Ok(data) =
                    self.get_data::<ProviderStatusResponse>("/api/v1/providers/status")
                {
                    snap.providers = Some(data);
                }
                self.load_provider_catalog(&mut snap);
                match req.config_cat.as_str() {
                    "models" => {
                        if let Ok(data) = self.get_data::<ModelsResponse>("/api/v1/models") {
                            snap.models = Some(data);
                        }
                    }
                    "cost" => {
                        if let Ok(payload) = self.get_value("/api/v1/cost/usage?days=30") {
                            snap.usage = serde_json::from_value(
                                payload.get("data").cloned().unwrap_or_default(),
                            )
                            .ok();
                        }
                        if let Ok(payload) = self.get_value("/api/v1/cost/budget") {
                            snap.budget = payload.get("data").cloned();
                        }
                    }
                    "devices" => {
                        if let Ok(devices) = self.get_tab::<serde_json::Value>("/api/v1/devices") {
                            snap.devices = devices;
                        }
                        if let Ok(payload) = self.get_value("/api/v1/p2p/status") {
                            snap.p2p = payload.get("data").cloned();
                        }
                    }
                    "update" => {
                        if let Ok(payload) = self.get_value("/api/v1/update/status") {
                            snap.update = payload.get("data").cloned();
                        }
                    }
                    "diagnostics" => {
                        // 日志与诊断主体在诊断页通过独立 loader 加载，避免大响应拖慢整份快照；
                        // 这里只做轻量兼容填充，不请求 /diagnostics/logs。
                        if let Ok(data) = self.get_data::<Diagnostics>("/api/v1/diagnostics") {
                            snap.diagnostics = Some(data);
                        }
                        if let Ok(settings) =
                            self.get_data::<LogUploadSettings>("/api/v1/diagnostics/log-upload")
                        {
                            snap.log_upload_settings = Some(settings);
                        }
                    }
                    "agent" => {
                        if let Ok(list) = self.get_tab::<AgentTool>("/api/v1/agent/tools") {
                            snap.agent_tools = list;
                        }
                        if let Ok(payload) =
                            self.get_value("/api/v1/config/agent/approval/resolve?scope=global")
                        {
                            snap.agent_approval =
                                payload.get("data").and_then(|d| d.get("value")).cloned();
                        }
                    }
                    "desktop" => {}
                    _ => {}
                }
            }
            _ => {}
        }

        if let Some(pid) = &effective_project
            && let Ok(sessions) = self.get_tab::<AgentSession>(&format!(
                "/api/v1/agent/sessions?project_id={}&limit=50",
                q(pid)
            ))
        {
            snap.agent_session_id = req
                .agent_session_id
                .as_ref()
                .filter(|id| sessions.iter().any(|s| &s.id == *id))
                .cloned()
                .or_else(|| sessions.first().map(|s| s.id.clone()));
            snap.agent_sessions = sessions;
            if let Some(id) = &snap.agent_session_id
                && let Ok(detail) =
                    self.get_data::<AgentSessionDetail>(&format!("/api/v1/agent/sessions/{id}"))
            {
                snap.agent_detail = Some(detail);
            }
        }
        if let Ok(asks) = self.get_tab::<AgentUserAsk>("/api/v1/agent/user-asks/pending") {
            let mut fallback_refine = None;
            let mut selected = None;
            for ask in asks {
                if ask.project_id.is_some() && ask.project_id != effective_project {
                    continue;
                }
                if snap.agent_session_id.as_deref() == Some(ask.session_id.as_str()) {
                    selected = Some(ask);
                    break;
                }
                // 提示词优化器在作业执行中发起的澄清提问没有对应普通 Agent 会话，
                // 也要弹到当前工程界面上，避免后台任务一直等待。
                if ask.kind == "prompt_refine" && fallback_refine.is_none() {
                    fallback_refine = Some(ask);
                }
            }
            snap.agent_user_ask = selected.or(fallback_refine);
        }
        Ok(snap)
    }

    pub fn execute(&self, action: &Action) -> Result<ActionResult, String> {
        let mut out = ActionResult::default();
        match action {
            Action::CreateProject { name, root_path } => {
                let project: Project = self.post_data(
                    "/api/v1/projects",
                    serde_json::json!({ "name": name, "root_path": root_path }),
                )?;
                out.created_project_id = Some(project.id);
                out.message = Some(format!("已创建工程：{}", project.name));
            }
            Action::UpdateProjectStatus { id, status } => {
                self.request(
                    reqwest::Method::PATCH,
                    &format!("/api/v1/projects/{id}"),
                    Some(&serde_json::json!({ "status": status })),
                )?;
                out.message = Some(if status == "archived" {
                    "工程已归档".into()
                } else {
                    "已取消归档".into()
                });
            }
            Action::UpdateProjectCreative { id, creative } => {
                self.request(
                    reqwest::Method::PATCH,
                    &format!("/api/v1/projects/{id}"),
                    Some(&serde_json::json!({ "creative": creative })),
                )?;
                out.message = Some("项目设定已保存，后续生成会自动引用".into());
            }
            Action::ImportAssets { project_id, paths } => {
                let mut imported = Vec::with_capacity(paths.len());
                let mut failures = Vec::new();
                for path in paths {
                    let filename = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .filter(|name| !name.trim().is_empty())
                        .unwrap_or_else(|| "dropped-asset".into());
                    let bytes = match std::fs::read(path) {
                        Ok(bytes) => bytes,
                        Err(error) => {
                            failures.push(format!("{filename}: 读取失败（{error}）"));
                            continue;
                        }
                    };
                    let endpoint = format!(
                        "/api/v1/projects/{}/assets?filename={}&manual=true",
                        q(project_id),
                        q(&filename)
                    );
                    let result = self
                        .request_bytes_with_timeout(
                            reqwest::Method::POST,
                            &endpoint,
                            "application/octet-stream",
                            &bytes,
                            Some(Duration::from_secs(300)),
                        )
                        .and_then(|payload| {
                            let envelope: Data<Asset> = serde_json::from_value(payload)
                                .map_err(|error| format!("响应解析失败：{error}"))?;
                            Ok(envelope.data)
                        });
                    match result {
                        Ok(asset) => imported.push(asset),
                        Err(error) => failures.push(format!("{filename}: {error}")),
                    }
                }
                if imported.is_empty() && !failures.is_empty() {
                    return Err(failures.join("；"));
                }
                out.message = Some(if failures.is_empty() {
                    format!("已导入 {} 个素材", imported.len())
                } else {
                    format!(
                        "已导入 {} 个素材，{} 个失败：{}",
                        imported.len(),
                        failures.len(),
                        failures.join("；")
                    )
                });
                out.imported_assets = imported;
            }
            Action::DeleteProject { id } => {
                self.request(
                    reqwest::Method::DELETE,
                    &format!("/api/v1/projects/{id}"),
                    None,
                )?;
                out.message = Some("工程已删除".into());
            }
            Action::ReviewAsset {
                asset_id,
                action,
                note,
                parameters,
            } => {
                let mut body = serde_json::json!({ "action": action, "note": note });
                if let Some(parameters) = parameters {
                    body["parameters"] = parameters.clone();
                }
                self.request(
                    reqwest::Method::POST,
                    &format!("/api/v1/assets/{asset_id}/review"),
                    Some(&body),
                )?;
                out.message = Some(format!("审阅已提交：{action}"));
            }
            Action::BatchReview {
                asset_ids,
                action,
                note,
                parameters,
                project_id,
            } => {
                let mut body = serde_json::json!({
                    "asset_ids": asset_ids,
                    "action": action,
                    "note": note,
                });
                if let Some(parameters) = parameters {
                    body["parameters"] = parameters.clone();
                }
                if let Some(pid) = project_id {
                    body["project_id"] = serde_json::Value::String(pid.clone());
                }
                self.request(reqwest::Method::POST, "/api/v1/assets/review", Some(&body))?;
                out.message = Some(format!("已批量提交 {} 条审阅", asset_ids.len()));
            }
            Action::CreateJob {
                project_id,
                kind,
                input,
            } => {
                let job: Job = self.post_data(
                    "/api/v1/jobs",
                    serde_json::json!({
                        "project_id": project_id,
                        "kind": kind,
                        "input": input
                    }),
                )?;
                out.created_job_id = Some(job.id.clone());
                out.message = Some(format!("作业已创建：{}", job.id));
            }
            Action::DecideCost { id, decision } => {
                let result: CostDecisionResponse = self.post_data(
                    &format!("/api/v1/cost/{id}/decision"),
                    serde_json::json!({ "decision": decision }),
                )?;
                out.message = Some(if result.accepted {
                    match decision.as_str() {
                        "approve" => "已确认云端花费，继续生成".into(),
                        "use_local" => "已选择改用本地模型".into(),
                        _ => "已取消云端花费".into(),
                    }
                } else {
                    "花费请求已失效或已被处理".into()
                });
            }
            Action::SaveCostConfirmation { enabled } => {
                self.request(
                    reqwest::Method::PUT,
                    "/api/v1/config/cost/confirmation?scope=global",
                    Some(&serde_json::json!({
                        "value": { "enabled": enabled }
                    })),
                )?;
                out.message = Some(if *enabled {
                    "云端花费确认弹窗已启用".into()
                } else {
                    "云端花费确认弹窗已关闭，预算限制仍然生效".into()
                });
            }
            Action::CancelJob { id } => {
                self.post_data::<serde_json::Value>(
                    &format!("/api/v1/jobs/{id}/cancel"),
                    serde_json::json!({}),
                )?;
                out.message = Some("已请求取消作业".into());
            }
            Action::RetryJob { id, input } => {
                let mut body = serde_json::Map::new();
                if let Some(input) = input {
                    body.insert("input".into(), input.clone());
                }
                let job: Job = self.post_data(
                    &format!("/api/v1/jobs/{id}/retry"),
                    serde_json::Value::Object(body),
                )?;
                out.created_job_id = Some(job.id.clone());
                out.message = Some(format!(
                    "已保留失败记录，并创建重做作业 {}",
                    &job.id[..job.id.len().min(8)]
                ));
            }
            Action::CreateEpisode {
                project_id,
                number,
                title,
                summary,
                status,
            } => {
                let mut body = serde_json::json!({
                    "title": title,
                    "summary": summary,
                    "status": status,
                });
                if let Some(number) = number {
                    body["number"] = serde_json::Value::from(*number);
                }
                let episode: Episode =
                    self.post_data(&format!("/api/v1/projects/{project_id}/episodes"), body)?;
                out.created_episode_id = Some(episode.id);
                out.message = Some("已添加集数".into());
            }
            Action::UpdateEpisode {
                id,
                number,
                title,
                summary,
                status,
            } => {
                let mut body = serde_json::json!({
                    "title": title,
                    "summary": summary,
                    "status": status,
                });
                if let Some(number) = number {
                    body["number"] = serde_json::Value::from(*number);
                }
                let episode: Episode = self.patch_data(&format!("/api/v1/episodes/{id}"), body)?;
                out.created_episode_id = Some(episode.id);
                out.message = Some("已更新集数".into());
            }
            Action::DeleteEpisode { id } => {
                self.request(
                    reqwest::Method::DELETE,
                    &format!("/api/v1/episodes/{id}"),
                    None,
                )?;
                out.deleted_episode_id = Some(id.clone());
                out.message = Some("已删除集数".into());
            }
            Action::CreateExport {
                project_id,
                branch_id,
            } => {
                let query = branch_id
                    .as_ref()
                    .map(|b| format!("?branch_id={}", q(b)))
                    .unwrap_or_default();
                let result: Export = self.post_data_with_timeout(
                    &format!("/api/v1/projects/{project_id}/exports{query}"),
                    serde_json::json!({}),
                    EXPORT_TIMEOUT,
                )?;
                #[cfg(target_os = "android")]
                {
                    let name = safe_download_filename(&result.filename, &result.id);
                    let bytes = self.get_bytes_with_timeout(
                        &format!("/api/v1/exports/{}/file", q(&result.id)),
                        Some(EXPORT_TIMEOUT),
                    )?;
                    let saved = save_download_bytes(&name, &bytes, download_mime(&name, ""))?;
                    out.export_message = Some(format!("导出完成：{}\n{saved}", result.filename));
                    out.message = Some(format!("导出完成，{saved}"));
                }
                #[cfg(not(target_os = "android"))]
                {
                    let _ = result;
                    out.message = Some("导出任务已提交".into());
                }
            }
            Action::CreateJianYingExport {
                project_id,
                branch_id,
            } => {
                let query = branch_id
                    .as_ref()
                    .map(|b| format!("?branch_id={}", q(b)))
                    .unwrap_or_default();
                let result: JianYingExport = self.post_data_with_timeout(
                    &format!("/api/v1/projects/{project_id}/exports/jianying{query}"),
                    serde_json::json!({}),
                    EXPORT_TIMEOUT,
                )?;
                let bytes = self.get_bytes_with_timeout(
                    &format!("/api/v1/exports/{}/file", q(&result.export.id)),
                    Some(EXPORT_TIMEOUT),
                )?;
                #[cfg(target_os = "android")]
                {
                    let filename =
                        safe_download_filename(&result.export.filename, &result.export.id);
                    let saved =
                        save_download_bytes(&filename, &bytes, download_mime(&filename, ""))?;
                    let mut message = format!(
                        "剪映草稿「{}」已生成（{} 段 / {:.1}s），{saved}",
                        result.draft_name,
                        result.clip_count,
                        result.duration_ms as f64 / 1000.0
                    );
                    if !result.warnings.is_empty() {
                        message.push('；');
                        message.push_str(&result.warnings.join("；"));
                    }
                    out.export_message = Some(format!(
                        "剪映草稿「{}」\n{}\n{saved}",
                        result.draft_name, result.export.filename
                    ));
                    out.message = Some(message);
                }
                #[cfg(not(target_os = "android"))]
                {
                    let folder = download_dir();
                    std::fs::create_dir_all(&folder)
                        .map_err(|error| format!("创建下载目录失败：{error}"))?;
                    let filename =
                        safe_download_filename(&result.export.filename, &result.export.id);
                    let target = folder.join(filename);
                    std::fs::write(&target, &bytes)
                        .map_err(|error| format!("保存剪映草稿包失败：{error}"))?;
                    let install_result = if let Some(draft_dir) = result
                        .draft_dir
                        .as_deref()
                        .map(std::path::Path::new)
                        .filter(|path| path.is_dir())
                    {
                        crate::jianying_launcher::install_and_launch(draft_dir, &result.draft_name)
                    } else {
                        match crate::jianying_launcher::extract_draft_zip(&bytes, &result.export.id)
                        {
                            Ok(extracted) => crate::jianying_launcher::install_and_launch(
                                extracted.draft_dir(),
                                &result.draft_name,
                            ),
                            Err(error) => Err(error),
                        }
                    };
                    let install_message = match install_result {
                        Ok(message) => message,
                        Err(error) => format!("未自动装入剪映：{error}"),
                    };
                    let mut message = format!(
                        "剪映草稿「{}」已保存到 {}（{} 段 / {:.1}s）",
                        result.draft_name,
                        target.display(),
                        result.clip_count,
                        result.duration_ms as f64 / 1000.0
                    );
                    message.push('；');
                    message.push_str(&install_message);
                    if !result.warnings.is_empty() {
                        message.push('；');
                        message.push_str(&result.warnings.join("；"));
                    }
                    out.message = Some(message);
                    out.export_message = Some(format!(
                        "已生成剪映草稿「{}」\n{}\n{}",
                        result.draft_name,
                        target.display(),
                        install_message
                    ));
                }
            }
            Action::BatchExport { project_ids } => {
                self.post_data_with_timeout::<serde_json::Value>(
                    "/api/v1/exports/batch",
                    serde_json::json!({ "project_ids": project_ids }),
                    EXPORT_TIMEOUT,
                )?;
                out.message = Some(format!("已提交 {} 个工程的批量导出", project_ids.len()));
            }
            Action::OpenExportDirectory { path } => {
                crate::system_files::open_directory(std::path::Path::new(path))?;
                out.message = Some("已打开导出目录".into());
            }
            Action::RevealExportFile { path } => {
                crate::system_files::reveal_file(std::path::Path::new(path))?;
                out.message = Some("已在文件管理器中定位文件".into());
            }
            Action::DownloadAsset {
                asset_id,
                filename,
                kind,
            } => {
                let name = safe_download_filename(&filename, &asset_id);
                let bytes = self.get_bytes_with_timeout(
                    &format!("/api/v1/assets/{}/file", q(&asset_id)),
                    Some(EXPORT_TIMEOUT),
                )?;
                let saved = save_download_bytes(&name, &bytes, download_mime(&name, &kind))?;
                out.message = Some(saved);
            }
            Action::DownloadExport {
                export_id,
                filename,
            } => {
                let name = safe_download_filename(&filename, &export_id);
                let bytes = self.get_bytes_with_timeout(
                    &format!("/api/v1/exports/{}/file", q(&export_id)),
                    Some(EXPORT_TIMEOUT),
                )?;
                let saved = save_download_bytes(&name, &bytes, download_mime(&name, ""))?;
                out.message = Some(saved);
            }
            Action::CreatePack { project_id } => {
                self.post_data_with_timeout::<Pack>(
                    &format!("/api/v1/projects/{project_id}/packs"),
                    serde_json::json!({}),
                    EXPORT_TIMEOUT,
                )?;
                out.message = Some("工程包已生成".into());
            }
            Action::CreateAgentSession { project_id } => {
                let Some(pid) = project_id else {
                    return Err("请先选择一个工程".into());
                };
                let mut body = serde_json::Map::new();
                body.insert("project_id".into(), serde_json::Value::String(pid.clone()));
                let session: AgentSession =
                    self.post_data("/api/v1/agent/sessions", serde_json::Value::Object(body))?;
                out.created_session_id = Some(session.id);
                out.message = Some("已新建 Agent 会话".into());
            }
            Action::SendAgentMessage {
                session_id,
                content,
            } => {
                // 同步等待模型回复，不能用普通接口的 15 秒超时，否则连接被掐断、
                // 服务端也会随之中止本轮生成，界面看起来就是“发消息没有回应”。
                let response: AgentChatResponse = self.post_data_with_timeout(
                    &format!("/api/v1/agent/sessions/{session_id}/messages"),
                    serde_json::json!({ "content": content }),
                    AGENT_CHAT_TIMEOUT,
                )?;
                out.agent_cancelled = response.messages.iter().any(|message| {
                    message.role == "assistant" && message.content == "已暂停本次运行。"
                });
                out.message = Some(if out.agent_cancelled {
                    "Agent 已暂停".into()
                } else {
                    "消息已发送".into()
                });
            }
            Action::ExecuteAgentCode {
                session_id,
                language,
                code,
                key,
            } => {
                let response: AgentExecuteResponse = self.post_data_with_timeout(
                    &format!("/api/v1/agent/sessions/{session_id}/execute"),
                    serde_json::json!({
                        "language": language,
                        "code": code,
                    }),
                    AGENT_EXECUTE_TIMEOUT,
                )?;
                out.agent_code_key = Some(key.clone());
                out.agent_code_result = Some(response);
            }
            Action::AnswerAgentUserAsk {
                id,
                selected,
                cancelled,
            } => {
                let response: AgentUserAskAnswerResponse = self.post_data(
                    &format!("/api/v1/agent/user-asks/{id}/answer"),
                    serde_json::json!({
                        "selected": selected.clone(),
                        "cancelled": *cancelled,
                    }),
                )?;
                if !response.accepted {
                    return Err("该提问已失效，请刷新后重试".into());
                }
                out.message = Some(if *cancelled {
                    "已取消本次提问".into()
                } else {
                    "已提交选择".into()
                });
            }
            Action::CancelAgentChat { session_id } => {
                let payload = self.request(
                    reqwest::Method::POST,
                    &format!("/api/v1/agent/sessions/{session_id}/cancel"),
                    None,
                )?;
                let data = payload.get("data").cloned().unwrap_or_default();
                let response: AgentCancelResponse = serde_json::from_value(data)
                    .map_err(|error| format!("取消响应解析失败：{error}"))?;
                out.cancel_accepted = Some(response.accepted);
            }
            Action::DeleteAgentSession { id } => {
                self.request(
                    reqwest::Method::DELETE,
                    &format!("/api/v1/agent/sessions/{id}"),
                    None,
                )?;
                out.deleted_session_id = Some(id.clone());
                out.message = Some("已删除 Agent 会话".into());
            }
            Action::SearchSources { q, kind, site } => {
                let mut body = serde_json::Map::new();
                body.insert("q".into(), serde_json::Value::String(q.clone()));
                body.insert("limit".into(), serde_json::Value::from(24));
                if let Some(kind) = kind {
                    body.insert("kind".into(), serde_json::Value::String(kind.clone()));
                }
                if let Some(site) = site {
                    body.insert("site".into(), serde_json::Value::String(site.clone()));
                }
                let data: SourceSearchResponse =
                    self.post_data("/api/v1/sources/search", serde_json::Value::Object(body))?;
                out.search = Some(data);
            }
            Action::ImportSource { project_id, hit } => {
                let hit_value =
                    serde_json::to_value(hit).map_err(|e| format!("素材参数错误：{e}"))?;
                self.post_data::<serde_json::Value>(
                    "/api/v1/sources/import",
                    serde_json::json!({ "project_id": project_id, "hit": hit_value }),
                )?;
                out.message = Some("素材已导入当前工程".into());
            }
            Action::PlatformLogin { id, project_id } => {
                let mut body = serde_json::Map::new();
                if let Some(project_id) = project_id {
                    body.insert(
                        "project_id".into(),
                        serde_json::Value::String(project_id.clone()),
                    );
                }
                let data: PlatformLoginStart = self.post_data_with_timeout(
                    &format!("/api/v1/platforms/{id}/login"),
                    serde_json::Value::Object(body),
                    PLATFORM_LOGIN_TIMEOUT,
                )?;
                let link = if data.login_url.is_empty() {
                    "本机浏览器"
                } else {
                    data.login_url.as_str()
                };
                out.message = Some(format!("已打开登录：{link}"));
                out.platform_login_platform = Some(id.clone());
                out.platform_login_start = Some(data);
            }
            Action::PlatformLoginStatus {
                platform,
                session_id,
            } => {
                let payload = self
                    .request(
                        reqwest::Method::GET,
                        &format!("/api/v1/platforms/{platform}/login/{session_id}"),
                        None,
                    )
                    .map_err(|error| format!("读取平台登录状态失败：{error}"))?;
                let data = payload.get("data").cloned().unwrap_or_default();
                let status: PlatformLoginStatus = serde_json::from_value(data)
                    .map_err(|error| format!("登录状态响应解析失败：{error}"))?;
                out.platform_login_status = Some(status);
            }
            Action::PlatformLogout { id } => {
                self.request(
                    reqwest::Method::DELETE,
                    &format!("/api/v1/platforms/{id}/session"),
                    None,
                )?;
                out.message = Some("平台会话已退出".into());
            }
            Action::PlatformSync { id } => {
                self.post_data::<serde_json::Value>(
                    &format!("/api/v1/platforms/{id}/sync"),
                    serde_json::json!({}),
                )?;
                out.message = Some("平台数据已同步".into());
            }
            Action::SaveAgentSendMode { mode } => {
                let mut value = self
                    .get_value("/api/v1/config/desktop/default/resolve?scope=global")
                    .ok()
                    .and_then(|payload| payload.get("data")?.get("value").cloned())
                    .and_then(|value| value.as_object().cloned())
                    .unwrap_or_default();
                value.insert(
                    "agent_send_mode".into(),
                    serde_json::Value::String(mode.clone()),
                );
                let payload = self.request(
                    reqwest::Method::PUT,
                    "/api/v1/config/desktop/default?scope=global",
                    Some(&serde_json::json!({ "value": value })),
                )?;
                out.desktop_config = payload
                    .get("data")
                    .and_then(|data| data.get("value"))
                    .cloned();
                out.message = Some(if mode == "enter" {
                    "Agent 输入框改为 Enter 发送".into()
                } else {
                    "Agent 输入框改为 Ctrl+Enter 发送".into()
                });
            }
            Action::SaveCloseBehavior { tray } => {
                let mut value = self
                    .get_value("/api/v1/config/desktop/default/resolve?scope=global")
                    .ok()
                    .and_then(|payload| payload.get("data")?.get("value").cloned())
                    .and_then(|value| value.as_object().cloned())
                    .unwrap_or_default();
                value.insert(
                    "close_behavior".into(),
                    serde_json::Value::String(if *tray { "tray" } else { "exit" }.into()),
                );
                let payload = self.request(
                    reqwest::Method::PUT,
                    "/api/v1/config/desktop/default?scope=global",
                    Some(&serde_json::json!({ "value": value })),
                )?;
                out.desktop_config = payload
                    .get("data")
                    .and_then(|data| data.get("value"))
                    .cloned();
                out.message = Some("关窗行为已保存".into());
            }
            Action::SaveReviewConfig { auto_approve } => {
                self.request(
                    reqwest::Method::PUT,
                    "/api/v1/config/review/manual_import?scope=global",
                    Some(&serde_json::json!({
                        "value": { "auto_approve": auto_approve }
                    })),
                )?;
                out.review_auto_approve = Some(*auto_approve);
                out.message = Some(if *auto_approve {
                    "手动导入后自动审阅通过".into()
                } else {
                    "手动导入后跳到审阅页".into()
                });
            }
            Action::SaveReviewAutoCheck { enabled } => {
                self.request(
                    reqwest::Method::PUT,
                    "/api/v1/config/review/auto_check?scope=global",
                    Some(&serde_json::json!({
                        "value": { "enabled": enabled }
                    })),
                )?;
                out.review_auto_check = Some(*enabled);
                out.message = Some(if *enabled {
                    "已启用大模型自动检查（会消耗 Token）".into()
                } else {
                    "已关闭大模型自动检查".into()
                });
            }
            Action::SaveDesktopConfig { value } => {
                let payload = self.request(
                    reqwest::Method::PUT,
                    "/api/v1/config/desktop/default?scope=global",
                    Some(&serde_json::json!({ "value": value })),
                )?;
                out.desktop_config = payload
                    .get("data")
                    .and_then(|data| data.get("value"))
                    .cloned();
                out.message = Some(if value.get("layout").is_some() {
                    "布局已保存".into()
                } else {
                    "桌面配置已保存".into()
                });
            }
            Action::SaveLogUploadSettings { url, token } => {
                let payload = self.request(
                    reqwest::Method::PUT,
                    "/api/v1/diagnostics/log-upload",
                    Some(&serde_json::json!({ "url": url, "token": token })),
                )?;
                let env: Data<LogUploadSettings> =
                    serde_json::from_value(payload).map_err(|e| format!("响应解析失败：{e}"))?;
                out.log_upload_settings = Some(env.data);
                out.message = Some("日志上传设置已保存".into());
            }
            Action::ClearLogUploadSettings => {
                let payload = self.request(
                    reqwest::Method::DELETE,
                    "/api/v1/diagnostics/log-upload",
                    None,
                )?;
                let env: Data<LogUploadSettings> =
                    serde_json::from_value(payload).map_err(|e| format!("响应解析失败：{e}"))?;
                out.log_upload_settings = Some(env.data);
                out.message = Some("本机日志上传设置已清除".into());
            }
            Action::UploadLogs { note } => {
                let res: serde_json::Value =
                    self.post_data("/api/v1/logs/upload", serde_json::json!({ "note": note }))?;
                let id = res
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("—");
                let bytes = res
                    .get("bytes")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                out.message = Some(format!("日志已上传：{}（{}）", id, fmt_upload_bytes(bytes)));
            }
            Action::SaveAgentApproval { mode, picked } => {
                let value = serde_json::json!({
                    "all": mode == "all",
                    "tools": if mode == "tools" { picked.clone() } else { Vec::<String>::new() },
                });
                self.request(
                    reqwest::Method::PUT,
                    "/api/v1/config/agent/approval?scope=global",
                    Some(&serde_json::json!({ "value": value })),
                )?;
                out.message = Some("Agent 审批范围已保存".into());
            }
            Action::CheckUpdate => {
                self.post_data::<serde_json::Value>("/api/v1/update/check", serde_json::json!({}))?;
                out.message = Some("已检查更新".into());
            }
            Action::ApplyUpdate => {
                let payload = self.request_with_timeout(
                    reqwest::Method::POST,
                    "/api/v1/update/apply",
                    Some(&serde_json::json!({})),
                    Some(UPDATE_APPLY_TIMEOUT),
                )?;
                let data = payload.get("data").cloned().unwrap_or_default();
                let started = data
                    .get("started")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let version = data
                    .get("version")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                out.message = Some(if started {
                    if version.is_empty() {
                        "正在安装：安装程序已启动，应用即将退出".into()
                    } else {
                        format!("正在安装 v{version}：安装程序已启动，应用即将退出")
                    }
                } else {
                    "更新包已下载并校验".into()
                });
                out.update_install_target = Some("desktop".into());
                out.update_install_started = started;
            }
            Action::ApplyMobileUpdate => {
                let payload = self.request_with_timeout(
                    reqwest::Method::POST,
                    "/api/v1/update/apply?target=mobile",
                    Some(&serde_json::json!({})),
                    Some(UPDATE_APPLY_TIMEOUT),
                )?;
                let data = payload.get("data").cloned().unwrap_or_default();
                let verified = data.get("signature").and_then(serde_json::Value::as_str)
                    == Some("manifest_verified");
                if !verified {
                    return Err("桌面端尚未确认更新清单签名，已拒绝下载安装".into());
                }
                let version = data
                    .get("version")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let status = self
                    .request(reqwest::Method::GET, "/api/v1/update/status", None)
                    .map_err(|error| format!("读取移动端更新地址失败：{error}"))?;
                let mobile = status
                    .get("data")
                    .and_then(|value| value.get("mobile"))
                    .filter(|value| value.is_object())
                    .ok_or_else(|| "更新清单里没有移动端安装包".to_string())?;
                let mobile_version = mobile
                    .get("version")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let url = mobile
                    .get("url")
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| "更新清单里没有移动端安装包地址".to_string())?;
                let sha256 = mobile
                    .get("sha256")
                    .and_then(serde_json::Value::as_str)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| "更新清单缺少移动端安装包 SHA-256".to_string())?;
                let size = mobile
                    .get("size")
                    .and_then(serde_json::Value::as_u64)
                    .filter(|value| *value > 0)
                    .ok_or_else(|| "更新清单缺少移动端安装包大小".to_string())?;
                if !version.is_empty() && mobile_version != version {
                    return Err(format!(
                        "移动端安装包版本变化：{version} → {mobile_version}，请重新检查更新"
                    ));
                }
                let display_version = if version.is_empty() {
                    mobile_version.clone()
                } else {
                    version
                };
                match self.download_mobile_update(&mobile_version, sha256, size) {
                    Ok(path) => {
                        crate::system_files::verify_apk_update(&path, sha256, size)
                            .map_err(|error| format!("移动端安装包校验失败：{error}"))?;
                        match crate::system_files::install_verified_apk(&path) {
                            Ok(()) => {
                                out.message = Some(format!(
                                    "正在安装移动端 v{display_version}：已通过桌面端证书校验"
                                ));
                                out.update_install_target = Some("mobile".into());
                                out.update_install_started = true;
                            }
                            Err(error) => {
                                out.message = Some(mobile_update_browser_fallback(
                                    url,
                                    &error,
                                    &display_version,
                                )?);
                            }
                        }
                    }
                    Err(MobileUpdateDownloadError::Rejected(error)) => {
                        return Err(format!("移动端安装包校验失败，已拒绝安装：{error}"));
                    }
                    Err(MobileUpdateDownloadError::Fallback(error)) => {
                        out.message = Some(mobile_update_browser_fallback(
                            url,
                            &error,
                            &display_version,
                        )?);
                    }
                }
            }
            Action::CreatePairingCode => {
                let code: PairingCode =
                    self.post_data("/api/v1/devices/pairing-codes", serde_json::json!({}))?;
                out.pairing_code = Some(code);
                out.message = Some("已生成配对码（10 分钟内有效）".into());
            }
            Action::InstallModel { id } => {
                let response: serde_json::Value =
                    self.post_data("/api/v1/models/install", serde_json::json!({ "id": id }))?;
                let message = response
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("已开始下载本地模型");
                out.message = Some(message.to_string());
            }
            Action::RevokeDevice { id } => {
                self.post_data::<serde_json::Value>(
                    &format!("/api/v1/devices/{}/revoke", q(id)),
                    serde_json::json!({}),
                )?;
                out.message = Some("已撤销该设备".into());
            }
            Action::SaveTimeline {
                project_id,
                branch_id,
                doc,
                expected_revision,
            } => {
                let query = branch_id
                    .as_ref()
                    .map(|b| format!("?branch_id={}", q(b)))
                    .unwrap_or_default();
                let payload = self.request(
                    reqwest::Method::PUT,
                    &format!("/api/v1/projects/{project_id}/timeline{query}"),
                    Some(&serde_json::json!({
                        "doc": doc,
                        "expected_revision": expected_revision,
                    })),
                )?;
                if let Some(data) = payload.get("data") {
                    out.timeline_raw_doc = data.get("doc").cloned();
                    if let Ok(tl) = serde_json::from_value::<TimelineResponse>(data.clone()) {
                        out.timeline = Some(tl);
                    }
                }
                out.message = Some("时间轴已保存".into());
            }
            Action::SaveBlockout {
                project_id,
                scene,
                expected_revision,
            } => {
                let payload = self.request(
                    reqwest::Method::PUT,
                    &format!("/api/v1/projects/{project_id}/blockout"),
                    Some(&serde_json::json!({
                        "scene": scene,
                        "expected_revision": expected_revision,
                    })),
                )?;
                if let Some(data) = payload.get("data") {
                    out.blockout_scene = data.get("scene").cloned();
                    out.blockout_revision = data.get("revision").and_then(|v| v.as_i64());
                }
                out.message = Some("白模已保存".into());
            }
            Action::CreateLibraryWorkflow {
                scope,
                project_id,
                name,
                doc,
            } => {
                let wf: Workflow = self.post_data(
                    "/api/v1/workflows",
                    serde_json::json!({
                        "scope": scope,
                        "project_id": project_id,
                        "name": name,
                        "doc": doc,
                    }),
                )?;
                out.created_workflow_id = Some(wf.id);
                out.message = Some(format!(
                    "已保存工作流到{}",
                    if scope == "global" {
                        "全局"
                    } else {
                        "项目"
                    }
                ));
            }
            Action::UpdateWorkflow {
                id,
                expected_revision,
                name,
                doc,
            } => {
                self.request(
                    reqwest::Method::PUT,
                    &format!("/api/v1/workflows/{id}"),
                    Some(&serde_json::json!({
                        "expected_revision": expected_revision,
                        "name": name,
                        "doc": doc,
                    })),
                )?;
                out.message = Some("工作流已保存".into());
            }
            Action::DeleteWorkflow { id } => {
                self.request(
                    reqwest::Method::DELETE,
                    &format!("/api/v1/workflows/{id}"),
                    None,
                )?;
                out.message = Some("工作流已删除".into());
            }
            Action::StartWorkflowRun {
                id,
                project_id,
                input,
            } => {
                let mut body = serde_json::json!({ "input": input });
                if let Some(pid) = project_id {
                    body["project_id"] = serde_json::Value::String(pid.clone());
                }
                self.post_data::<serde_json::Value>(&format!("/api/v1/workflows/{id}/runs"), body)?;
                out.message = Some("工作流已排队运行".into());
            }
            Action::CancelWorkflowRun { id } => {
                self.post_data::<serde_json::Value>(
                    &format!("/api/v1/workflow-runs/{id}/cancel"),
                    serde_json::json!({}),
                )?;
                out.message = Some("已请求取消工作流运行".into());
            }
            Action::RetryWorkflowRun { id } => {
                self.post_data::<serde_json::Value>(
                    &format!("/api/v1/workflow-runs/{id}/retry"),
                    serde_json::json!({}),
                )?;
                out.message = Some("工作流运行已重新排队".into());
            }
            Action::CreateCharacter {
                scope,
                project_id,
                card,
            } => {
                let created: CharacterCard = self.post_data(
                    "/api/v1/characters",
                    serde_json::json!({
                        "scope": scope,
                        "project_id": project_id,
                        "card": card,
                    }),
                )?;
                out.created_character_id = Some(created.id);
                out.message = Some(format!(
                    "已保存角色卡到{}",
                    if scope == "global" {
                        "全局"
                    } else {
                        "项目"
                    }
                ));
            }
            Action::UpdateCharacter { id, card } => {
                self.request(
                    reqwest::Method::PUT,
                    &format!("/api/v1/characters/{id}"),
                    Some(card),
                )?;
                out.created_character_id = Some(id.clone());
                out.message = Some("角色卡已保存".into());
            }
            Action::DeleteCharacter { id } => {
                self.request(
                    reqwest::Method::DELETE,
                    &format!("/api/v1/characters/{id}"),
                    None,
                )?;
                out.message = Some("角色卡已删除".into());
            }
            Action::CreateStyle {
                scope,
                project_id,
                card,
            } => {
                let created: serde_json::Value = self.post_data(
                    "/api/v1/styles",
                    serde_json::json!({
                        "scope": scope,
                        "project_id": project_id,
                        "card": card,
                    }),
                )?;
                out.created_style_id = created
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned);
                out.message = Some(format!(
                    "已保存风格卡到{}",
                    if scope == "global" {
                        "全局"
                    } else {
                        "项目"
                    }
                ));
            }
            Action::UpdateStyle { id, card } => {
                self.request(
                    reqwest::Method::PUT,
                    &format!("/api/v1/styles/{}", q(id)),
                    Some(card),
                )?;
                out.created_style_id = Some(id.clone());
                out.message = Some("风格卡已保存".into());
            }
            Action::DeleteStyle { id } => {
                self.request(
                    reqwest::Method::DELETE,
                    &format!("/api/v1/styles/{}", q(id)),
                    None,
                )?;
                out.message = Some("风格卡已删除".into());
            }
            Action::CreateEffect {
                scope,
                project_id,
                card,
            } => {
                let created: serde_json::Value = self.post_data(
                    "/api/v1/effects",
                    serde_json::json!({
                        "scope": scope,
                        "project_id": project_id,
                        "card": card,
                    }),
                )?;
                out.created_effect_id = created
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned);
                out.message = Some(format!(
                    "已保存特效模板到{}",
                    if scope == "global" {
                        "全局"
                    } else {
                        "项目"
                    }
                ));
            }
            Action::UpdateEffect { id, card } => {
                self.request(
                    reqwest::Method::PUT,
                    &format!("/api/v1/effects/{}", q(id)),
                    Some(card),
                )?;
                out.created_effect_id = Some(id.clone());
                out.message = Some("特效模板已保存".into());
            }
            Action::DeleteEffect { id } => {
                self.request(
                    reqwest::Method::DELETE,
                    &format!("/api/v1/effects/{}", q(id)),
                    None,
                )?;
                out.message = Some("特效模板已删除".into());
            }
            Action::PlatformPublish {
                platform_id,
                asset_id,
                title,
                desc,
                tags,
                cover_asset_id,
            } => {
                self.post_data::<serde_json::Value>(
                    &format!("/api/v1/platforms/{platform_id}/publish"),
                    serde_json::json!({
                        "asset_id": asset_id,
                        "title": title,
                        "desc": desc,
                        "tags": tags,
                        "cover_asset_id": cover_asset_id,
                    }),
                )?;
                out.message = Some("已提交发布任务".into());
            }
            Action::AdobeOpen { project_id, path } => {
                let file_path = std::path::Path::new(path);
                let filename = file_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("adobe-project")
                    .to_string();
                let bytes = std::fs::read(file_path).map_err(|e| format!("读取文件失败：{e}"))?;
                let payload = self.request_bytes(
                    reqwest::Method::POST,
                    &format!(
                        "/api/v1/projects/{project_id}/adobe/open?filename={}",
                        q(&filename)
                    ),
                    "application/octet-stream",
                    &bytes,
                )?;
                let data = payload.get("data").cloned().unwrap_or_default();
                let doc: AdobeDocument =
                    serde_json::from_value(data).map_err(|e| format!("Adobe 文档解析失败：{e}"))?;
                out.adobe_document = Some(doc);
                out.message = Some(format!("已打开 Adobe 工程：{filename}"));
            }
            Action::AdobeImportTimeline {
                asset_id,
                sequence_index,
                branch_name,
            } => {
                let res: AdobeImportResult = self.post_data(
                    &format!("/api/v1/adobe/assets/{asset_id}/import"),
                    serde_json::json!({
                        "sequence_index": sequence_index,
                        "branch_name": branch_name,
                    }),
                )?;
                out.message = Some(format!(
                    "已导入分支：{}（{} 轨 / {} 片段）",
                    res.branch_name, res.track_count, res.clip_count
                ));
                out.adobe_import = Some(res);
            }
            Action::AdobeExportFla {
                project_id,
                branch_id,
                filename,
            } => {
                let res: AdobeExportResult = self.post_data(
                    &format!("/api/v1/projects/{project_id}/adobe/fla"),
                    serde_json::json!({ "branch_id": branch_id, "filename": filename }),
                )?;
                let message = self.append_android_export_download(
                    format!("已导出 FLA：{}（{}）", res.filename, res.size_bytes),
                    &res.asset_id,
                    &res.filename,
                )?;
                out.message = Some(message);
            }
            Action::AdobeExportPremiere {
                project_id,
                branch_id,
            } => {
                let res: AdobeExportResult = self.post_data(
                    &format!("/api/v1/projects/{project_id}/adobe/premiere"),
                    serde_json::json!({ "branch_id": branch_id }),
                )?;
                let message = self.append_android_export_download(
                    format!(
                        "已导出 Premiere 交换包：{}（{}）",
                        res.filename, res.size_bytes
                    ),
                    &res.asset_id,
                    &res.filename,
                )?;
                out.message = Some(message);
            }
            Action::SavePhotoAsset {
                project_id,
                filename,
                png,
            } => {
                let payload = self.request_bytes(
                    reqwest::Method::POST,
                    &format!(
                        "/api/v1/projects/{project_id}/assets?filename={}",
                        q(filename)
                    ),
                    "application/octet-stream",
                    png,
                )?;
                if let Ok(asset) = serde_json::from_value::<Asset>(
                    payload.get("data").cloned().unwrap_or_default(),
                ) {
                    out.created_asset_id = Some(asset.id);
                }
                #[cfg(target_os = "android")]
                {
                    let name = safe_download_filename(&filename, "photo");
                    let saved = save_download_bytes(&name, &png, "image/png")?;
                    out.message = Some(format!("已导出为新素材，{saved}"));
                }
                #[cfg(not(target_os = "android"))]
                {
                    out.message = Some("已导出为新素材".into());
                }
            }
            Action::SavePhotoPsd {
                project_id,
                filename,
                width,
                height,
                layers,
            } => {
                let res: AdobeExportResult = self.post_data(
                    &format!("/api/v1/projects/{project_id}/adobe/psd"),
                    serde_json::json!({
                        "filename": filename,
                        "width": width,
                        "height": height,
                        "layers": layers,
                    }),
                )?;
                let message = self.append_android_export_download(
                    format!("已保存 PSD：{}", res.filename),
                    &res.asset_id,
                    &res.filename,
                )?;
                out.message = Some(message);
            }
        }
        Ok(out)
    }
}

#[cfg(not(target_os = "android"))]
fn download_dir() -> std::path::PathBuf {
    if let Ok(dir) = std::env::var("SDW_DOWNLOAD_DIR")
        && !dir.trim().is_empty()
    {
        return std::path::PathBuf::from(dir);
    }
    #[cfg(windows)]
    if let Ok(profile) = std::env::var("USERPROFILE") {
        return std::path::PathBuf::from(profile).join("Downloads");
    }
    #[cfg(not(windows))]
    if let Ok(home) = std::env::var("HOME") {
        return std::path::PathBuf::from(home).join("Downloads");
    }
    std::env::temp_dir().join("SDWorkflow-downloads")
}

#[cfg(target_os = "android")]
fn save_download_bytes(name: &str, bytes: &[u8], mime: &str) -> Result<String, String> {
    let root = rune::android::cache_dir()
        .ok_or_else(|| "Android 缓存目录尚未就绪".to_string())?
        .join("download-cache");
    std::fs::create_dir_all(&root).map_err(|error| format!("创建下载缓存目录失败：{error}"))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    let temporary = root.join(format!("{stamp}-{name}"));
    std::fs::write(&temporary, bytes).map_err(|error| format!("写入下载缓存失败：{error}"))?;
    let result = rune::android::save_download(&temporary.to_string_lossy(), name, mime);
    let _ = std::fs::remove_file(&temporary);
    result.map_err(|error| format!("保存到手机失败：{error}"))?;
    Ok(format!("已下载到手机：Download/SDWorkflow/{name}"))
}

#[cfg(not(target_os = "android"))]
fn save_download_bytes(name: &str, bytes: &[u8], _mime: &str) -> Result<String, String> {
    let folder = download_dir();
    std::fs::create_dir_all(&folder).map_err(|error| format!("创建下载目录失败：{error}"))?;
    let target = unique_download_target(&folder, name);
    std::fs::write(&target, bytes).map_err(|error| format!("保存下载文件失败：{error}"))?;
    Ok(format!("已下载到：{}", target.display()))
}

#[cfg(not(target_os = "android"))]
fn unique_download_target(folder: &std::path::Path, name: &str) -> PathBuf {
    let initial = folder.join(name);
    if !initial.exists() {
        return initial;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    let mut index = 1;
    loop {
        let candidate = folder.join(format!("{stem} ({index}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
        index += 1;
    }
}

fn download_mime(filename: &str, kind: &str) -> &'static str {
    let ext = filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" | "aac" => "audio/mp4",
        "flac" => "audio/flac",
        "zip" => "application/zip",
        "psd" => "image/vnd.adobe.photoshop",
        "json" => "application/json",
        "txt" => "text/plain",
        _ => match kind {
            "image" => "image/*",
            "video" => "video/*",
            "audio" => "audio/*",
            _ => "application/octet-stream",
        },
    }
}

fn mobile_update_cache_path(version: &str) -> Result<PathBuf, String> {
    let safe: String = version
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        .collect();
    let safe = safe.trim_matches('.').trim();
    let safe = if safe.is_empty() { "latest" } else { safe };
    #[cfg(target_os = "android")]
    let root = rune::android::cache_dir()
        .ok_or_else(|| "Android 缓存目录尚未就绪".to_string())?
        .join("updates");
    #[cfg(not(target_os = "android"))]
    let root = std::env::temp_dir().join("SDWorkflow-mobile-updates");
    Ok(root.join(format!("SDWorkflow-{safe}.apk")))
}

fn mobile_update_browser_fallback(
    url: &str,
    direct_error: &str,
    version: &str,
) -> Result<String, String> {
    crate::system_files::open_url(url).map_err(|browser_error| {
        format!("直接下载安装失败（{direct_error}），回退浏览器也失败：{browser_error}")
    })?;
    Ok(format!(
        "直接下载安装失败（{direct_error}），已改用浏览器下载移动端 v{version}"
    ))
}

fn safe_download_filename(filename: &str, fallback_id: &str) -> String {
    let base = filename
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(filename)
        .trim();
    let cleaned: String = base
        .chars()
        .filter(|ch| {
            !ch.is_control() && !matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        format!("{fallback_id}.bin")
    } else {
        trimmed.chars().take(140).collect()
    }
}

fn fmt_upload_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(target_os = "android")]
fn android_runtime_config() -> Option<(String, Option<String>)> {
    let files = rune::android::files_dir()?;
    let raw = std::fs::read_to_string(files.join("rune-runtime.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let base = value
        .get("api_base")
        .and_then(serde_json::Value::as_str)?
        .trim()
        .trim_end_matches('/')
        .to_owned();
    if !base.starts_with("http://") && !base.starts_with("https://") {
        return None;
    }
    let token = value
        .get("token")
        .and_then(serde_json::Value::as_str)
        .filter(|token| !token.is_empty())
        .map(str::to_owned);
    Some((base, token))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_update_cache_path_cannot_escape_updates_directory() {
        let path = mobile_update_cache_path("../../2.0.0-alpha.1+build").unwrap();
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("SDWorkflow-2.0.0-alpha.1build.apk")
        );
        assert_eq!(
            mobile_update_cache_path("../../")
                .unwrap()
                .file_name()
                .and_then(|name| name.to_str()),
            Some("SDWorkflow-latest.apk")
        );
    }

    #[test]
    fn send_agent_message_survives_slow_model_reply() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            // 超过普通接口的 15 秒超时在测试里按 120ms 模拟。
            std::thread::sleep(Duration::from_millis(120));
            let body = r#"{"data":{"session":{},"messages":[]}}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .expect("write");
            let _ = stream.flush();
        });
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_millis(30))
            .build()
            .expect("client");
        let client = Client {
            base: format!("http://{addr}"),
            token: None,
            http,
        };
        let out = client
            .execute(&Action::SendAgentMessage {
                session_id: "s1".into(),
                content: "你好".into(),
            })
            .expect("slow agent reply should not be cut off");
        assert_eq!(out.message.as_deref(), Some("消息已发送"));
        server.join().expect("server");
    }

    #[test]
    fn export_survives_slow_render_request() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            // 普通接口的 15 秒超时在测试里按 30ms 模拟；真实日志里导出耗时约 36 秒。
            std::thread::sleep(Duration::from_millis(120));
            let body = r#"{"data":{}}"#;
            write!(
                stream,
                "HTTP/1.1 201 Created\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .expect("write");
            let _ = stream.flush();
        });
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_millis(30))
            .build()
            .expect("client");
        let client = Client {
            base: format!("http://{addr}"),
            token: None,
            http,
        };
        let out = client
            .execute(&Action::CreateExport {
                project_id: "p1".into(),
                branch_id: None,
            })
            .expect("slow export should not be cut off");
        assert_eq!(out.message.as_deref(), Some("导出任务已提交"));
        server.join().expect("server");
    }

    #[test]
    fn import_assets_posts_raw_file_bytes_and_returns_imported_assets() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (request_tx, request_rx) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut raw = Vec::new();
            let mut chunk = [0u8; 1024];
            let (header_end, content_length) = loop {
                let read = stream.read(&mut chunk).expect("read request");
                assert!(read > 0, "request ended before body");
                raw.extend_from_slice(&chunk[..read]);
                let Some(end) = raw.windows(4).position(|part| part == b"\r\n\r\n") else {
                    continue;
                };
                let end = end + 4;
                let headers = String::from_utf8_lossy(&raw[..end]);
                let content_length = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                break (end, content_length);
            };
            while raw.len() < header_end + content_length {
                let read = stream.read(&mut chunk).expect("read body");
                assert!(read > 0, "request ended before declared body");
                raw.extend_from_slice(&chunk[..read]);
            }
            request_tx.send(raw).expect("send observed request");
            let body = r#"{"data":{"id":"a1","project_id":"p1","kind":"image","rel_path":"clips/dropped.png","review_state":"pending","quality":"unchecked","media_state":"ready","size_bytes":4,"created_at":1}}"#;
            write!(
                stream,
                "HTTP/1.1 201 Created\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .expect("write response");
            let _ = stream.flush();
        });

        let file =
            std::env::temp_dir().join(format!("sdw-desktop-drop-{}.png", std::process::id()));
        let bytes = [0x89, b'P', b'N', b'G'];
        std::fs::write(&file, bytes).expect("write dropped file");
        let client = Client::new(format!("http://{addr}"), None);
        let out = client
            .execute(&Action::ImportAssets {
                project_id: "p1".into(),
                paths: vec![file.clone()],
            })
            .expect("asset import should succeed");
        let _ = std::fs::remove_file(&file);

        assert_eq!(out.imported_assets.len(), 1);
        assert_eq!(out.imported_assets[0].id, "a1");
        assert_eq!(out.message.as_deref(), Some("已导入 1 个素材"));
        let raw = request_rx.recv().expect("observed request");
        let header_end = raw
            .windows(4)
            .position(|part| part == b"\r\n\r\n")
            .expect("header terminator")
            + 4;
        let first_line = String::from_utf8_lossy(&raw[..header_end])
            .lines()
            .next()
            .unwrap_or_default()
            .to_string();
        assert!(
            first_line.starts_with("POST /api/v1/projects/p1/assets?filename=sdw-desktop-drop-"),
            "unexpected request line: {first_line}"
        );
        assert!(first_line.contains("manual=true"), "{first_line}");
        assert_eq!(&raw[header_end..header_end + bytes.len()], bytes);
        server.join().expect("server");
    }

    #[test]
    fn platform_login_survives_browser_startup_time() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            // 普通接口在测试里按 30ms 超时，用 120ms 模拟启动浏览器超过 15 秒。
            std::thread::sleep(Duration::from_millis(120));
            let body =
                r#"{"data":{"login_url":"https://creator.example/login","status":"waiting_user"}}"#;
            write!(
                stream,
                "HTTP/1.1 202 Accepted\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .expect("write");
            let _ = stream.flush();
        });
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_millis(30))
            .build()
            .expect("client");
        let client = Client {
            base: format!("http://{addr}"),
            token: None,
            http,
        };
        let out = client
            .execute(&Action::PlatformLogin {
                id: "kuaishou".into(),
                project_id: None,
            })
            .expect("slow browser startup should not be cut off");
        assert_eq!(
            out.message.as_deref(),
            Some("已打开登录：https://creator.example/login")
        );
        server.join().expect("server");
    }

    #[test]
    fn apply_update_reports_started_installer() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            // 安装包下载可能远超普通接口的超时；用 30ms 默认超时 + 120ms 延迟验证
            // ApplyUpdate 会主动覆盖为长超时。
            std::thread::sleep(Duration::from_millis(120));
            let body = r#"{"data":{"started":true,"dry_run":false,"version":"2.1.0","signature":"valid"}}"#;
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .expect("write");
            let _ = stream.flush();
        });
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_millis(30))
            .build()
            .expect("client");
        let client = Client {
            base: format!("http://{addr}"),
            token: None,
            http,
        };
        let out = client.execute(&Action::ApplyUpdate).expect("apply update");
        assert!(
            out.message
                .as_deref()
                .is_some_and(|msg| msg.contains("2.1.0") && msg.contains("安装程序"))
        );
        assert!(out.update_install_started);
        assert_eq!(out.update_install_target.as_deref(), Some("desktop"));
        server.join().expect("server");
    }

    #[test]
    fn snapshot_loads_provider_catalog_for_review_and_jobs_tabs() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let stop = Arc::new(AtomicBool::new(false));
        let catalog_hits = Arc::new(AtomicUsize::new(0));
        let stop_server = Arc::clone(&stop);
        let hits = Arc::clone(&catalog_hits);
        let server = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_server.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 4096];
                let read = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..read]);
                let body = if request.starts_with("GET /api/v1/health ") {
                    r#"{"data":{"status":"ok","version":"2.0.0","schema_version":27,"stage":"idle"}}"#
                        .to_string()
                } else if request.starts_with("GET /api/v1/providers/catalog ") {
                    hits.fetch_add(1, Ordering::SeqCst);
                    r#"{"data":{"providers":[{"id":"ark","name":"火山方舟","models":[{"id":"doubao-seedream-5-0-pro-260628","model_type":"image"}]}]}}"#
                        .to_string()
                } else {
                    r#"{"data":[]}"#.to_string()
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.flush();
            }
        });

        let client = Client::new(format!("http://{addr}"), None);
        for tab in ["review", "jobs"] {
            let req = FetchRequest {
                tab: tab.into(),
                project_id: None,
                platform_id: None,
                agent_session_id: None,
                config_cat: "models".into(),
                workflow_id: None,
                library_global: false,
            };
            let snap = client.load_snapshot(&req).expect("snapshot");
            let catalog = snap
                .provider_catalog
                .unwrap_or_else(|| panic!("{tab} 快照应包含供应商模型目录"));
            let model = &catalog.providers[0].models[0];
            assert_eq!(model.id, "doubao-seedream-5-0-pro-260628");
            assert_eq!(model.model_type, "image");
        }
        assert_eq!(catalog_hits.load(Ordering::SeqCst), 2);

        stop.store(true, Ordering::SeqCst);
        let _ = std::net::TcpStream::connect(addr);
        server.join().expect("server");
    }

    #[test]
    fn parses_health_and_list_envelopes() {
        let health: Health = parse_live_json(
            r#"{"data":{"status":"ok","version":"2.0.0","schema_version":19,"stage":"idle"}}"#,
        )
        .unwrap();
        assert_eq!(health.status, "ok");
        assert_eq!(health.schema_version, 19);
        let projects: Vec<Project> =
            parse_list(r#"{"data":[{"id":"p1","name":"演示","status":"active","root_path":"/tmp","revision":1,"created_at":1,"updated_at":2}]}"#)
                .unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].name, "演示");
    }

    fn parse_live_json<T: DeserializeOwned>(raw: &str) -> Result<T, String> {
        let env: Data<T> = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        Ok(env.data)
    }

    fn parse_list<T: DeserializeOwned>(raw: &str) -> Result<Vec<T>, String> {
        let env: List<T> = serde_json::from_str(raw).map_err(|e| e.to_string())?;
        Ok(env.data)
    }

    #[test]
    #[ignore = "需要先启动 sdwd 服务（SDW_TEST_API 指向它）"]
    fn live_snapshot_all_tabs() {
        let base = std::env::var("SDW_TEST_API").unwrap_or_else(|_| "http://127.0.0.1:8899".into());
        let client = Client::new(base, std::env::var("SDW_TOKEN").ok());
        let mut project_id = None;
        for tab in [
            "files",
            "editor",
            "review",
            "jobs",
            "blockout",
            "sources",
            "platforms",
            "exports",
            "config",
        ] {
            let config_cat = match tab {
                "config" => "models",
                _ => "",
            };
            let req = FetchRequest {
                tab: tab.into(),
                project_id: project_id.clone(),
                platform_id: None,
                agent_session_id: None,
                config_cat: config_cat.into(),
                workflow_id: None,
                library_global: false,
            };
            let snap = client
                .load_snapshot(&req)
                .unwrap_or_else(|e| panic!("{tab}: {e}"));
            assert!(snap.health.is_some(), "{tab}");
            if let Some(pid) = &snap.project_id {
                project_id = Some(pid.clone());
            }
            eprintln!(
                "tab={tab} projects={} assets={} jobs={} platforms={} exports={} packs={} sources={} errors={:?}",
                snap.projects.len(),
                snap.assets.len(),
                snap.jobs.len(),
                snap.platforms.len(),
                snap.exports.len(),
                snap.packs.len(),
                snap.sources.as_ref().map(|s| s.sites.len()).unwrap_or(0),
                snap.errors
            );
        }
        for cat in [
            "models",
            "providers",
            "diagnostics",
            "agent",
            "desktop",
            "cost",
            "devices",
            "update",
            "prompts",
            "workflows",
            "characters",
            "styles",
            "effects",
        ] {
            let req = FetchRequest {
                tab: "config".into(),
                project_id: project_id.clone(),
                platform_id: None,
                agent_session_id: None,
                config_cat: cat.into(),
                workflow_id: None,
                library_global: false,
            };
            let snap = client
                .load_snapshot(&req)
                .unwrap_or_else(|e| panic!("{cat}: {e}"));
            eprintln!("config={cat} errors={:?}", snap.errors);
        }
    }
    #[test]
    #[ignore = "需要一个空的临时 sdwd 服务（SDW_TEST_API 指向它）"]
    fn live_mutations_on_fresh_service() {
        let base = std::env::var("SDW_TEST_API").expect("SDW_TEST_API");
        let client = Client::new(base, std::env::var("SDW_TOKEN").ok());
        let created = client
            .execute(&Action::CreateProject {
                name: "Rune 原生冒烟工程".into(),
                root_path: "/tmp/opencode/rune-action-project".into(),
            })
            .expect("create project");
        let project_id = created.created_project_id.expect("project id");
        client
            .execute(&Action::UpdateProjectStatus {
                id: project_id.clone(),
                status: "archived".into(),
            })
            .expect("archive project");
        let session = client
            .execute(&Action::CreateAgentSession {
                project_id: Some(project_id.clone()),
            })
            .expect("create agent session");
        assert!(session.created_session_id.is_some());
        client
            .execute(&Action::SaveCloseBehavior { tray: true })
            .expect("save close behavior");
        client
            .execute(&Action::SaveAgentApproval {
                mode: "tools".into(),
                picked: vec!["list_projects".into()],
            })
            .expect("save agent approval");
        let job = client
            .execute(&Action::CreateJob {
                project_id: project_id.clone(),
                kind: "text".into(),
                input: serde_json::json!({ "prompt": "冒烟作业" }),
            })
            .expect("create job");
        assert!(job.message.is_some());
        client
            .execute(&Action::DeleteProject { id: project_id })
            .expect("delete project");
    }

    #[test]
    #[ignore = "需要一个空的临时 sdwd 服务（SDW_TEST_API 指向它）"]
    fn live_editor_actions_on_fresh_service() {
        use base64::Engine;
        let base = std::env::var("SDW_TEST_API").expect("SDW_TEST_API");
        let client = Client::new(base, std::env::var("SDW_TOKEN").ok());
        let created = client
            .execute(&Action::CreateProject {
                name: "原生编辑器联调".into(),
                root_path: "/tmp/opencode/native-editor-project".into(),
            })
            .expect("create project");
        let pid = created.created_project_id.expect("project id");

        // 时间轴保存
        let timeline_doc = serde_json::json!({
            "fps": 30, "width": 1920, "height": 1080,
            "tracks": [
                { "id": "v1", "kind": "video", "clips": [] },
                { "id": "t1", "kind": "text", "clips": [
                    { "id": "clip_text_1", "start_ms": 0, "duration_ms": 1500, "label": "字幕", "text": "字幕" }
                ]}
            ]
        });
        let saved = client
            .execute(&Action::SaveTimeline {
                project_id: pid.clone(),
                branch_id: None,
                doc: timeline_doc,
                expected_revision: 0,
            })
            .expect("save timeline");
        assert!(saved.timeline.is_some());
        assert!(saved.timeline_raw_doc.is_some());

        // 白模保存
        let scene = serde_json::json!({
            "version": 1,
            "camera": { "position": [5.0, 4.0, 8.0], "target": [0.0, 1.0, 0.0], "fov": 45.0 },
            "objects": [
                { "id": "box1", "type": "box", "position": [0.0, 1.0, 0.0], "rotation": [0.0, 0.0, 0.0], "size": [1.0, 1.0, 1.0] }
            ],
            "lights": []
        });
        let saved = client
            .execute(&Action::SaveBlockout {
                project_id: pid.clone(),
                scene,
                expected_revision: 0,
            })
            .expect("save blockout");
        assert!(saved.blockout_scene.is_some());
        assert!(saved.blockout_revision.unwrap_or(0) >= 1);

        // 工作流创建 / 更新 / 运行
        let wf = client
            .execute(&Action::CreateLibraryWorkflow {
                scope: "project".into(),
                project_id: Some(pid.clone()),
                name: "联调工作流".into(),
                doc: serde_json::json!({
                    "nodes": [{ "id": "n1", "kind": "text", "prompt": "写一句 {{input.topic}}" }]
                }),
            })
            .expect("create workflow");
        let wf_id = wf.created_workflow_id.expect("workflow id");
        client
            .execute(&Action::UpdateWorkflow {
                id: wf_id.clone(),
                expected_revision: 1,
                name: "联调工作流2".into(),
                doc: serde_json::json!({
                    "nodes": [
                        { "id": "n1", "kind": "text", "prompt": "写一句 {{input.topic}}" },
                        { "id": "n2", "kind": "image", "prompt": "画出来", "depends_on": ["n1"] }
                    ]
                }),
            })
            .expect("update workflow");
        client
            .execute(&Action::StartWorkflowRun {
                id: wf_id.clone(),
                project_id: Some(pid.clone()),
                input: serde_json::json!({"topic": "猫"}),
            })
            .expect("start workflow run");
        client
            .execute(&Action::DeleteWorkflow { id: wf_id })
            .expect("delete workflow");

        // P 图导出新素材
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([122, 162, 247, 255]));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("encode png");
        let exported = client
            .execute(&Action::SavePhotoAsset {
                project_id: pid.clone(),
                filename: "native-photo.png".into(),
                png: png.clone(),
            })
            .expect("save photo asset");
        let asset_id = exported.created_asset_id.expect("asset id");

        // 把导出的图片放进时间轴，供 Adobe FLA / Premiere 导出
        let timeline_with_clip = serde_json::json!({
            "fps": 30, "width": 1920, "height": 1080,
            "tracks": [
                { "id": "v1", "kind": "video", "clips": [
                    { "id": "clip_img_1", "asset_id": asset_id, "start_ms": 0, "duration_ms": 1000, "label": "native-photo.png" }
                ]},
                { "id": "t1", "kind": "text", "clips": [
                    { "id": "clip_text_1", "start_ms": 1000, "duration_ms": 1500, "label": "字幕", "text": "字幕" }
                ]}
            ]
        });
        // 时间轴已有 revision 1（上一次保存）
        let saved2 = client
            .execute(&Action::SaveTimeline {
                project_id: pid.clone(),
                branch_id: None,
                doc: timeline_with_clip,
                expected_revision: 1,
            })
            .expect("save timeline with asset clip");
        assert!(saved2.timeline.is_some());

        // 分层 PSD + Adobe 打开
        let layers = vec![serde_json::json!({
            "name": "底图",
            "visible": true,
            "opacity": 255,
            "blend": "norm",
            "left": 0,
            "top": 0,
            "width": 8,
            "height": 8,
            "png_base64": base64::engine::general_purpose::STANDARD.encode(&png),
        })];
        let psd = client
            .execute(&Action::SavePhotoPsd {
                project_id: pid.clone(),
                filename: "native-photo.psd".into(),
                width: 8,
                height: 8,
                layers,
            })
            .expect("save psd");
        assert!(psd.message.unwrap_or_default().contains("PSD"));
        let path = "/tmp/opencode/native-editor-open.png";
        std::fs::write(path, &png).expect("write temp png");
        // ADOBE open 拒绝非 Adobe 格式，正好验证错误路径
        let err = client
            .execute(&Action::AdobeOpen {
                project_id: pid.clone(),
                path: path.into(),
            })
            .expect_err("png should be rejected by adobe open");
        assert!(
            err.contains("Adobe") || err.contains("PSD") || err.contains("识别"),
            "{err}"
        );

        // Adobe 导出 FLA / Premiere（时间轴有字幕）
        client
            .execute(&Action::AdobeExportFla {
                project_id: pid.clone(),
                branch_id: None,
                filename: None,
            })
            .expect("export fla");
        client
            .execute(&Action::AdobeExportPremiere {
                project_id: pid.clone(),
                branch_id: None,
            })
            .expect("export premiere");

        let _ = asset_id;
        let _ = std::fs::remove_file(path);
        client
            .execute(&Action::DeleteProject { id: pid })
            .expect("delete project");
    }
}
