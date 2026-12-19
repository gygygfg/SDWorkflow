//! `/api/v1` 原生客户端。
//!
//! 复用 `sdwd --service` 的 rest / SSE 约定，不引入 WebView：
//! 所有请求在 Rune 的 `Latest` 后台线程池里阻塞执行，完成后由 `poll` 回到 UI 线程。

use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::model::*;

/// Agent 一轮对话会在服务端同步等待模型/工具结果，耗时可能远超普通接口的 15 秒。
const AGENT_CHAT_TIMEOUT: Duration = Duration::from_secs(3600);

#[derive(Clone)]
pub struct Client {
    base: String,
    token: Option<String>,
    http: reqwest::blocking::Client,
}

#[derive(Clone, Debug, Default)]
pub struct FetchRequest {
    pub tab: String,
    pub project_id: Option<String>,
    pub platform_id: Option<String>,
    pub agent_session_id: Option<String>,
    pub config_cat: String,
    pub workflow_id: Option<String>,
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
    pub workflow_id: Option<String>,
    pub workflow_runs: Vec<WorkflowRun>,
    pub characters: Vec<CharacterCard>,
    pub agent_identities: Vec<AgentIdentity>,
    pub agent_sessions: Vec<AgentSession>,
    pub agent_session_id: Option<String>,
    pub agent_detail: Option<AgentSessionDetail>,
    pub errors: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ActionResult {
    pub message: Option<String>,
    pub search: Option<SourceSearchResponse>,
    pub created_project_id: Option<String>,
    pub created_session_id: Option<String>,
    pub created_workflow_id: Option<String>,
    pub created_asset_id: Option<String>,
    pub timeline: Option<TimelineResponse>,
    pub timeline_raw_doc: Option<serde_json::Value>,
    pub blockout_scene: Option<serde_json::Value>,
    pub blockout_revision: Option<i64>,
    pub prompt_plan: Option<PromptPlan>,
    pub adobe_document: Option<AdobeDocument>,
    pub adobe_import: Option<AdobeImportResult>,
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
    DeleteProject {
        id: String,
    },
    ReviewAsset {
        asset_id: String,
        action: String,
        note: String,
    },
    BatchReview {
        asset_ids: Vec<String>,
        action: String,
        note: String,
        project_id: Option<String>,
    },
    CreateJob {
        project_id: String,
        kind: String,
        prompt: String,
    },
    CancelJob {
        id: String,
    },
    CreateExport {
        project_id: String,
        branch_id: Option<String>,
    },
    BatchExport {
        project_ids: Vec<String>,
    },
    CreatePack {
        project_id: String,
    },
    CreateAgentSession {
        project_id: Option<String>,
        identity: Option<String>,
    },
    UpdateAgentSession {
        session_id: String,
        identity: String,
    },
    SendAgentMessage {
        session_id: String,
        content: String,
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
    },
    PlatformLogout {
        id: String,
    },
    PlatformSync {
        id: String,
    },
    SaveCloseBehavior {
        tray: bool,
    },
    SaveAgentApproval {
        mode: String,
        picked: Vec<String>,
    },
    CheckUpdate,
    ApplyUpdate,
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
    CreateWorkflow {
        project_id: String,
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
        input: serde_json::Value,
    },
    CancelWorkflowRun {
        id: String,
    },
    RetryWorkflowRun {
        id: String,
    },
    CompilePrompt {
        body: serde_json::Value,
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

fn hint(value: &serde_json::Value) -> Option<String> {
    value
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .map(str::to_owned)
}

impl Client {
    pub fn from_env() -> Self {
        let addr = std::env::var("SDW_DESKTOP_API")
            .or_else(|_| std::env::var("SDW_ADDR"))
            .unwrap_or_else(|_| "127.0.0.1:18765".into());
        let base = if addr.starts_with("http://") || addr.starts_with("https://") {
            addr
        } else {
            format!("http://{addr}")
        };
        Self::new(base.trim_end_matches('/').to_owned(), std::env::var("SDW_TOKEN").ok())
    }

    pub fn new(base: String, token: Option<String>) -> Self {
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(15))
            .connect_timeout(Duration::from_secs(4))
            .build()
            .unwrap_or_else(|_| reqwest::blocking::Client::new());
        Self {
            base,
            token,
            http,
        }
    }

    pub fn base(&self) -> &str {
        &self.base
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
        let url = format!("{}{}", self.base, path);
        let mut req = self
            .http
            .request(method, url)
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .body(body.to_vec());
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
        let url = format!("{}{}", self.base, path);
        let mut req = self.http.get(url);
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
            return Err(hint(&payload).unwrap_or_else(|| format!("资源读取失败：HTTP {}", status.as_u16())));
        }
        res.bytes()
            .map(|b| b.to_vec())
            .map_err(|e| format!("读取资源失败：{e}"))
    }

    /// 读取图片素材原始字节；PSD 素材走合成预览 PNG。
    pub fn fetch_image_bytes(&self, asset_id: &str, psd_preview: bool) -> Result<Vec<u8>, String> {
        if psd_preview {
            self.get_bytes(&format!("/api/v1/adobe/assets/{asset_id}/psd/preview?w=2048"))
        } else {
            self.get_bytes(&format!("/api/v1/assets/{asset_id}/file"))
        }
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

    fn get_tab<T: DeserializeOwned>(&self, path: &str) -> Result<Vec<T>, String> {
        let payload = self.get_value(path)?;
        let env: List<T> =
            serde_json::from_value(payload).map_err(|e| format!("响应解析失败：{e}"))?;
        Ok(env.data)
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

    pub fn health(&self) -> Result<Health, String> {
        self.get_data("/api/v1/health")
    }

    pub fn load_snapshot(&self, req: &FetchRequest) -> Result<Snapshot, String> {
        let mut snap = Snapshot::default();
        let health = self.health()?;
        snap.health = Some(health);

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

        // 请求里记的工程已不存在时回落到第一个工程。
        let effective_project = req
            .project_id
            .as_ref()
            .filter(|id| snap.projects.iter().any(|p| &p.id == *id))
            .cloned()
            .or_else(|| snap.projects.first().map(|p| p.id.clone()));
        snap.project_id = effective_project.clone();

        if let Some(pid) = &effective_project {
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
            if let Ok(payload) = self.get_value(&format!(
                "/api/v1/projects/{pid}/timeline{branch_query}"
            )) {
                if let Some(data) = payload.get("data") {
                    snap.timeline_raw_doc = data.get("doc").cloned();
                    if let Ok(tl) = serde_json::from_value::<TimelineResponse>(data.clone()) {
                        snap.timeline = Some(tl);
                    }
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
            if let Ok(payload) =
                self.get_value(&format!("/api/v1/projects/{pid}/blockout"))
            {
                if let Some(data) = payload.get("data") {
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
        }

        match req.tab.as_str() {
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
                    if let Ok(data) = self.get_data::<PlatformWorks>(&format!(
                        "/api/v1/platforms/{id}/works"
                    )) {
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
                match req.config_cat.as_str() {
                    "models" => {
                        if let Ok(data) = self.get_data::<ModelsResponse>("/api/v1/models") {
                            snap.models = Some(data);
                        }
                        if let Ok(data) =
                            self.get_data::<ProviderCatalogResponse>("/api/v1/providers/catalog")
                        {
                            snap.provider_catalog = Some(data);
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
                        if let Ok(data) = self.get_data::<Diagnostics>("/api/v1/diagnostics") {
                            snap.diagnostics = Some(data);
                        }
                    }
                    "agent" => {
                        if let Ok(list) = self.get_tab::<AgentTool>("/api/v1/agent/tools") {
                            snap.agent_tools = list;
                        }
                        if let Ok(payload) =
                            self.get_value("/api/v1/config/agent/approval/resolve?scope=global")
                        {
                            snap.agent_approval = payload
                                .get("data")
                                .and_then(|d| d.get("value"))
                                .cloned();
                        }
                    }
                    "desktop" => {
                        if let Ok(payload) =
                            self.get_value("/api/v1/config/desktop/default/resolve?scope=global")
                        {
                            snap.desktop_config = payload
                                .get("data")
                                .and_then(|d| d.get("value"))
                                .cloned();
                        }
                    }
                    "prompts" => {
                        if let Ok(list) = self.get_tab::<serde_json::Value>("/api/v1/styles") {
                            snap.styles = list;
                        }
                        if let Some(pid) = &effective_project
                            && let Ok(list) = self.get_tab::<CharacterCard>(&format!(
                                "/api/v1/projects/{pid}/characters"
                            ))
                        {
                            snap.characters = list;
                        }
                    }
                    "workflows" => {
                        if let Some(pid) = &effective_project {
                            if let Ok(list) = self.get_tab::<Workflow>(&format!(
                                "/api/v1/projects/{pid}/workflows?limit=50"
                            )) {
                                snap.workflow_id = req
                                    .workflow_id
                                    .as_ref()
                                    .filter(|id| list.iter().any(|w| &w.id == *id))
                                    .cloned()
                                    .or_else(|| list.first().map(|w| w.id.clone()));
                                snap.workflows = list;
                            }
                            if let Some(wid) = &snap.workflow_id
                                && let Ok(runs) = self.get_tab::<WorkflowRun>(&format!(
                                    "/api/v1/workflows/{wid}/runs?limit=20"
                                ))
                            {
                                snap.workflow_runs = runs;
                            }
                        }
                    }
                    "characters" => {
                        if let Some(pid) = &effective_project
                            && let Ok(list) = self.get_tab::<CharacterCard>(&format!(
                                "/api/v1/projects/{pid}/characters"
                            ))
                        {
                            snap.characters = list;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }

        if let Ok(list) = self.get_tab::<AgentIdentity>("/api/v1/agent/identities") {
            snap.agent_identities = list;
        }
        if let Ok(sessions) = self.get_tab::<AgentSession>("/api/v1/agent/sessions?limit=50") {
            snap.agent_session_id = req
                .agent_session_id
                .as_ref()
                .filter(|id| sessions.iter().any(|s| &s.id == *id))
                .cloned()
                .or_else(|| sessions.first().map(|s| s.id.clone()));
            snap.agent_sessions = sessions;
            if let Some(id) = &snap.agent_session_id
                && let Ok(detail) = self.get_data::<AgentSessionDetail>(&format!(
                    "/api/v1/agent/sessions/{id}"
                ))
            {
                snap.agent_detail = Some(detail);
            }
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
            } => {
                self.request(
                    reqwest::Method::POST,
                    &format!("/api/v1/assets/{asset_id}/review"),
                    Some(&serde_json::json!({ "action": action, "note": note })),
                )?;
                out.message = Some(format!("审阅已提交：{action}"));
            }
            Action::BatchReview {
                asset_ids,
                action,
                note,
                project_id,
            } => {
                let mut body = serde_json::json!({
                    "asset_ids": asset_ids,
                    "action": action,
                    "note": note,
                });
                if let Some(pid) = project_id {
                    body["project_id"] = serde_json::Value::String(pid.clone());
                }
                self.request(
                    reqwest::Method::POST,
                    "/api/v1/assets/review",
                    Some(&body),
                )?;
                out.message = Some(format!("已批量提交 {} 条审阅", asset_ids.len()));
            }
            Action::CreateJob {
                project_id,
                kind,
                prompt,
            } => {
                let job: Job = self.post_data(
                    "/api/v1/jobs",
                    serde_json::json!({
                        "project_id": project_id,
                        "kind": kind,
                        "input": { "prompt": prompt, "description": prompt }
                    }),
                )?;
                out.message = Some(format!("作业已创建：{}", job.id));
            }
            Action::CancelJob { id } => {
                self.post_data::<serde_json::Value>(
                    &format!("/api/v1/jobs/{id}/cancel"),
                    serde_json::json!({}),
                )?;
                out.message = Some("已请求取消作业".into());
            }
            Action::CreateExport {
                project_id,
                branch_id,
            } => {
                let query = branch_id
                    .as_ref()
                    .map(|b| format!("?branch_id={}", q(b)))
                    .unwrap_or_default();
                self.post_data::<Export>(
                    &format!("/api/v1/projects/{project_id}/exports{query}"),
                    serde_json::json!({}),
                )?;
                out.message = Some("导出任务已提交".into());
            }
            Action::BatchExport { project_ids } => {
                self.post_data::<serde_json::Value>(
                    "/api/v1/exports/batch",
                    serde_json::json!({ "project_ids": project_ids }),
                )?;
                out.message = Some(format!("已提交 {} 个工程的批量导出", project_ids.len()));
            }
            Action::CreatePack { project_id } => {
                self.post_data::<Pack>(
                    &format!("/api/v1/projects/{project_id}/packs"),
                    serde_json::json!({}),
                )?;
                out.message = Some("工程包已生成".into());
            }
            Action::CreateAgentSession {
                project_id,
                identity,
            } => {
                let mut body = serde_json::Map::new();
                if let Some(pid) = project_id {
                    body.insert("project_id".into(), serde_json::Value::String(pid.clone()));
                }
                if let Some(identity) = identity {
                    body.insert(
                        "identity".into(),
                        serde_json::Value::String(identity.clone()),
                    );
                }
                let session: AgentSession = self.post_data(
                    "/api/v1/agent/sessions",
                    serde_json::Value::Object(body),
                )?;
                out.created_session_id = Some(session.id);
                out.message = Some("已新建 Agent 会话".into());
            }
            Action::UpdateAgentSession {
                session_id,
                identity,
            } => {
                self.request(
                    reqwest::Method::PATCH,
                    &format!("/api/v1/agent/sessions/{session_id}"),
                    Some(&serde_json::json!({ "identity": identity })),
                )?;
                out.message = Some("已切换 Agent 身份".into());
            }
            Action::SendAgentMessage {
                session_id,
                content,
            } => {
                // 同步等待模型回复，不能用普通接口的 15 秒超时，否则连接被掐断、
                // 服务端也会随之中止本轮生成，界面看起来就是“发消息没有回应”。
                self.request_with_timeout(
                    reqwest::Method::POST,
                    &format!("/api/v1/agent/sessions/{session_id}/messages"),
                    Some(&serde_json::json!({ "content": content })),
                    Some(AGENT_CHAT_TIMEOUT),
                )?;
                out.message = Some("消息已发送".into());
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
                let data: SourceSearchResponse = self.post_data(
                    "/api/v1/sources/search",
                    serde_json::Value::Object(body),
                )?;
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
            Action::PlatformLogin { id } => {
                let data: serde_json::Value = self.post_data(
                    &format!("/api/v1/platforms/{id}/login"),
                    serde_json::json!({}),
                )?;
                let link = data
                    .get("login_url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("本机浏览器");
                out.message = Some(format!("已打开登录：{link}"));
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
            Action::SaveCloseBehavior { tray } => {
                let value = if *tray { "tray" } else { "exit" };
                self.request(
                    reqwest::Method::PUT,
                    "/api/v1/config/desktop/default?scope=global",
                    Some(&serde_json::json!({ "value": { "close_behavior": value } })),
                )?;
                out.message = Some("关窗行为已保存".into());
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
                self.post_data::<serde_json::Value>(
                    "/api/v1/update/check",
                    serde_json::json!({}),
                )?;
                out.message = Some("已检查更新".into());
            }
            Action::ApplyUpdate => {
                let payload = self.request(
                    reqwest::Method::POST,
                    "/api/v1/update/apply",
                    Some(&serde_json::json!({})),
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
                        "安装程序已启动，应用即将退出并安装".into()
                    } else {
                        format!("已启动 v{version} 安装程序，应用即将退出并安装")
                    }
                } else {
                    "更新包已下载并校验".into()
                });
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
            Action::CreateWorkflow {
                project_id,
                name,
                doc,
            } => {
                let wf: Workflow = self.post_data(
                    &format!("/api/v1/projects/{project_id}/workflows"),
                    serde_json::json!({ "name": name, "doc": doc }),
                )?;
                out.created_workflow_id = Some(wf.id);
                out.message = Some("已创建工作流".into());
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
            Action::StartWorkflowRun { id, input } => {
                self.post_data::<serde_json::Value>(
                    &format!("/api/v1/workflows/{id}/runs"),
                    serde_json::json!({ "input": input }),
                )?;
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
            Action::CompilePrompt { body } => {
                let plan: PromptPlan = self.post_data("/api/v1/prompts/compile", body.clone())?;
                out.prompt_plan = Some(plan);
                out.message = Some("提示词已编译".into());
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
                let bytes = std::fs::read(file_path)
                    .map_err(|e| format!("读取文件失败：{e}"))?;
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
                out.message = Some(format!("已导出 FLA：{}（{}）", res.filename, res.size_bytes));
            }
            Action::AdobeExportPremiere {
                project_id,
                branch_id,
            } => {
                let res: AdobeExportResult = self.post_data(
                    &format!("/api/v1/projects/{project_id}/adobe/premiere"),
                    serde_json::json!({ "branch_id": branch_id }),
                )?;
                out.message = Some(format!(
                    "已导出 Premiere 交换包：{}（{}）",
                    res.filename, res.size_bytes
                ));
            }
            Action::SavePhotoAsset {
                project_id,
                filename,
                png,
            } => {
                let payload = self.request_bytes(
                    reqwest::Method::POST,
                    &format!("/api/v1/projects/{project_id}/assets?filename={}", q(filename)),
                    "application/octet-stream",
                    png,
                )?;
                if let Ok(asset) = serde_json::from_value::<Asset>(
                    payload.get("data").cloned().unwrap_or_default(),
                ) {
                    out.created_asset_id = Some(asset.id);
                }
                out.message = Some("已导出为新素材".into());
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
                out.message = Some(format!("已保存 PSD：{}", res.filename));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn apply_update_reports_started_installer() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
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
        let client = Client::new(format!("http://{addr}"), None);
        let out = client
            .execute(&Action::ApplyUpdate)
            .expect("apply update");
        assert!(
            out.message
                .as_deref()
                .is_some_and(|msg| msg.contains("2.1.0") && msg.contains("安装程序"))
        );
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
        for tab in ["files", "editor", "review", "jobs", "blockout", "sources", "platforms", "exports", "config"] {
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
            };
            let snap = client.load_snapshot(&req).unwrap_or_else(|e| panic!("{tab}: {e}"));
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
        for cat in ["models", "diagnostics", "agent", "desktop", "cost", "devices", "update", "prompts", "workflows", "characters"] {
            let req = FetchRequest {
                tab: "config".into(),
                project_id: project_id.clone(),
                platform_id: None,
                agent_session_id: None,
                config_cat: cat.into(),
                workflow_id: None,
            };
            let snap = client.load_snapshot(&req).unwrap_or_else(|e| panic!("{cat}: {e}"));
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
                identity: Some("screenwriter".into()),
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
                prompt: "冒烟作业".into(),
            })
            .expect("create job");
        assert!(job.message.is_some());
        client
            .execute(&Action::DeleteProject {
                id: project_id,
            })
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
            .execute(&Action::CreateWorkflow {
                project_id: pid.clone(),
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
                input: serde_json::json!({"topic": "猫"}),
            })
            .expect("start workflow run");
        client
            .execute(&Action::DeleteWorkflow { id: wf_id })
            .expect("delete workflow");

        // 提示词编译
        let plan = client
            .execute(&Action::CompilePrompt {
                body: serde_json::json!({
                    "provider": "generic",
                    "language": "zh",
                    "subject": "雨夜里的女剑客",
                    "action": "拔剑",
                    "aspect_ratio": "16:9"
                }),
            })
            .expect("compile prompt")
            .prompt_plan
            .expect("plan");
        assert!(plan.positive.contains("雨夜里的女剑客"));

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
        assert!(err.contains("Adobe") || err.contains("PSD") || err.contains("识别"), "{err}");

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
