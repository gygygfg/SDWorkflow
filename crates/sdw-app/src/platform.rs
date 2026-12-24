//! 平台域用例：配置目录、登录会话、发布、作品同步。
//!
//! 原则：
//! - 登录只开有头浏览器让用户自己扫码/填验证码，程序只探测登录态；
//! - 发布走作业队列（`JobKind::Other` + 子类型），需要真人的步骤返回
//!   `needs_user_action`，不硬点、不假装成功；
//! - 同步只接受真实接口响应，解析不出作品就报错，不写占位作品/假指标。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sdw_domain::events::EventTopic;
use sdw_domain::ids::{
    AssetId, JobId, PlatformAccountId, PlatformSyncRunId, ProjectId, PublishRecordId,
};
use sdw_domain::job::JobKind;
use sdw_domain::platform::{
    normalize_work, parse_work_list, AccountStatus, LoginSession, LoginStatus, PlatformAccount,
    PlatformSyncRun, PlatformWork, PublishRecord, PublishStatus, SyncStatus, WorkFieldMap,
};
use sdw_domain::time::now_ms;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error::AppError;
use crate::job::{JobService, NewJob};
use crate::ports::{
    AssetRepo, BrowserError, PlatformBrowser, PlatformRepo, PlatformSyncFinish, PublishOutcome,
    PublishRequest, PublishSelectors, SharedEventSink,
};
use crate::workspace::ensure_platform_login_script;

pub const EMBEDDED_PLATFORMS: &str = include_str!("../../../config/platforms.yaml");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublishSpec {
    pub enabled: bool,
    pub file_input_selector: String,
    pub title_selector: String,
    pub desc_selector: String,
    pub submit_labels: Vec<String>,
    pub upload_entry_labels: Vec<String>,
}

impl PublishSpec {
    pub fn selectors(&self) -> PublishSelectors {
        PublishSelectors {
            file_input: self.file_input_selector.clone(),
            title: self.title_selector.clone(),
            desc: self.desc_selector.clone(),
            submit_labels: self.submit_labels.clone(),
            upload_entry_labels: self.upload_entry_labels.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformSpec {
    pub id: String,
    pub label: String,
    /// true = 没有对真实账号验收，接口/界面必须显示。
    pub unverified: bool,
    pub login_methods: Vec<String>,
    pub login_url: String,
    pub data_url: String,
    pub publish_url: String,
    /// 目标站 cookie 名；空表示只靠页面标记判定登录态。
    pub cookie_names: Vec<String>,
    pub content_url_markers: Vec<String>,
    pub content_text_markers: Vec<String>,
    pub exclude_text_markers: Vec<String>,
    pub data_url_patterns: Vec<String>,
    pub title_keys: Vec<String>,
    pub id_keys: Vec<String>,
    pub cover_keys: Vec<String>,
    pub metric_keys: BTreeMap<String, Vec<String>>,
    pub work_url_template: String,
    pub publish: PublishSpec,
}

impl PlatformSpec {
    pub fn work_field_map(&self) -> WorkFieldMap {
        WorkFieldMap {
            title_keys: self.title_keys.clone(),
            id_keys: self.id_keys.clone(),
            cover_keys: self.cover_keys.clone(),
            metric_keys: self.metric_keys.clone(),
            work_url_template: self.work_url_template.clone(),
        }
    }

    /// DOM 兜底：页面里抓到的节点用通用字段名，别名表里可能没有。
    fn dom_field_map(&self) -> WorkFieldMap {
        let mut map = self.work_field_map();
        for key in ["title", "desc", "text"] {
            if !map.title_keys.iter().any(|k| k == key) {
                map.title_keys.push(key.into());
            }
        }
        for key in ["platform_work_id", "id"] {
            if !map.id_keys.iter().any(|k| k == key) {
                map.id_keys.push(key.into());
            }
        }
        for key in ["cover_url", "cover", "src"] {
            if !map.cover_keys.iter().any(|k| k == key) {
                map.cover_keys.push(key.into());
            }
        }
        map
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformCatalog {
    /// 整个目录是否对真实账号验收过；当前恒为 false。
    pub verified: bool,
    platforms: Vec<PlatformSpec>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    verified: bool,
    #[serde(default)]
    platforms: Vec<PlatformEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlatformEntry {
    id: String,
    label: String,
    #[serde(default = "default_true")]
    unverified: bool,
    #[serde(default)]
    login_methods: Vec<String>,
    #[serde(default)]
    login_url: String,
    #[serde(default)]
    data_url: String,
    #[serde(default)]
    publish_url: String,
    #[serde(default)]
    cookie_names: Vec<String>,
    #[serde(default)]
    content_url_markers: Vec<String>,
    #[serde(default)]
    content_text_markers: Vec<String>,
    #[serde(default)]
    exclude_text_markers: Vec<String>,
    #[serde(default)]
    data_url_patterns: Vec<String>,
    #[serde(default)]
    title_keys: Vec<String>,
    #[serde(default)]
    id_keys: Vec<String>,
    #[serde(default)]
    cover_keys: Vec<String>,
    #[serde(default)]
    metric_keys: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    work_url_template: String,
    publish: PublishEntry,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PublishEntry {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    file_input_selector: String,
    #[serde(default)]
    title_selector: String,
    #[serde(default)]
    desc_selector: String,
    #[serde(default)]
    submit_labels: Vec<String>,
    #[serde(default)]
    upload_entry_labels: Vec<String>,
}

fn default_true() -> bool {
    true
}

fn trimmed(list: Vec<String>) -> Vec<String> {
    list.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

impl PlatformCatalog {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("读取平台配置 {} 失败: {e}", path.display()))?;
        Self::from_yaml(&text)
    }

    pub fn from_yaml(text: &str) -> Result<Self, String> {
        let file: CatalogFile =
            serde_yaml::from_str(text).map_err(|e| format!("平台配置 YAML 解析失败: {e}"))?;
        if file.version != 0 && file.version != 1 {
            return Err(format!("不支持的平台配置 version {}", file.version));
        }
        if file.platforms.is_empty() {
            return Err("平台配置里没有平台".into());
        }
        let mut seen = BTreeSet::new();
        let mut platforms = Vec::with_capacity(file.platforms.len());
        for entry in file.platforms {
            let id = entry.id.trim().to_string();
            if id.is_empty() {
                return Err("平台 id 不能为空".into());
            }
            if !seen.insert(id.clone()) {
                return Err(format!("平台 id 重复: {id}"));
            }
            let label = entry.label.trim().to_string();
            if label.is_empty() {
                return Err(format!("平台 {id} 缺少 label"));
            }
            let login_url = entry.login_url.trim().to_string();
            if !login_url.starts_with("http") {
                return Err(format!("平台 {id} 的 login_url 必须是 http(s) 地址"));
            }
            let data_url = entry.data_url.trim().to_string();
            if !data_url.starts_with("http") {
                return Err(format!("平台 {id} 的 data_url 必须是 http(s) 地址"));
            }
            let title_keys = trimmed(entry.title_keys);
            let id_keys = trimmed(entry.id_keys);
            if title_keys.is_empty() || id_keys.is_empty() {
                return Err(format!("平台 {id} 必须配置 title_keys / id_keys"));
            }
            let publish_url = entry.publish_url.trim().to_string();
            let publish = PublishSpec {
                enabled: entry.publish.enabled,
                file_input_selector: entry.publish.file_input_selector.trim().to_string(),
                title_selector: entry.publish.title_selector.trim().to_string(),
                desc_selector: entry.publish.desc_selector.trim().to_string(),
                submit_labels: trimmed(entry.publish.submit_labels),
                upload_entry_labels: trimmed(entry.publish.upload_entry_labels),
            };
            if publish.enabled {
                if !publish_url.starts_with("http") {
                    return Err(format!(
                        "平台 {id} 启用了发布，但 publish_url 不是 http(s) 地址"
                    ));
                }
                if publish.file_input_selector.is_empty() || publish.submit_labels.is_empty() {
                    return Err(format!(
                        "平台 {id} 启用了发布，但缺少 file_input_selector / submit_labels"
                    ));
                }
            }
            platforms.push(PlatformSpec {
                id,
                label,
                unverified: entry.unverified || !file.verified,
                login_methods: trimmed(entry.login_methods),
                login_url,
                data_url,
                publish_url,
                cookie_names: trimmed(entry.cookie_names),
                content_url_markers: trimmed(entry.content_url_markers),
                content_text_markers: trimmed(entry.content_text_markers),
                exclude_text_markers: trimmed(entry.exclude_text_markers),
                data_url_patterns: trimmed(entry.data_url_patterns),
                title_keys,
                id_keys,
                cover_keys: trimmed(entry.cover_keys),
                metric_keys: entry.metric_keys,
                work_url_template: entry.work_url_template.trim().to_string(),
                publish,
            });
        }
        Ok(Self {
            verified: file.verified,
            platforms,
        })
    }

    pub fn platforms(&self) -> &[PlatformSpec] {
        &self.platforms
    }

    pub fn get(&self, id: &str) -> Option<&PlatformSpec> {
        self.platforms.iter().find(|p| p.id == id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlatformView {
    pub spec: PlatformSpec,
    pub account: Option<PlatformAccount>,
}

impl PlatformView {
    pub fn connected(&self) -> bool {
        self.account
            .as_ref()
            .map(|a| a.status == AccountStatus::LoggedIn)
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginOpenView {
    pub session_id: String,
    pub platform: String,
    pub status: LoginStatus,
    pub url: String,
    pub headed: bool,
    pub reused: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginStatusView {
    pub session_id: String,
    pub platform: String,
    pub status: LoginStatus,
    pub started_at: i64,
    pub expires_at: i64,
    pub account_id: Option<PlatformAccountId>,
    pub message: String,
    pub url: String,
    pub cookie_count: i64,
    pub matched_cookies: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishInput {
    pub asset_id: AssetId,
    pub title: String,
    pub desc: String,
    pub tags: Vec<String>,
    pub cover_asset_id: Option<AssetId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishStart {
    pub job_id: JobId,
    pub record: PublishRecord,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorksView {
    pub works: Vec<PlatformWork>,
    pub last_synced_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SyncOutcome {
    pub works: Vec<PlatformWork>,
    pub last_synced_at: Option<i64>,
    pub source: String,
    pub note: String,
    pub response_count: usize,
}

struct LiveSession {
    session: LoginSession,
    profile_dir: PathBuf,
    url: String,
    cookie_count: i64,
    matched_cookies: Vec<String>,
}

pub struct PlatformService {
    catalog: PlatformCatalog,
    repo: Arc<dyn PlatformRepo>,
    assets: Arc<dyn AssetRepo>,
    jobs: Arc<JobService>,
    browser: Arc<dyn PlatformBrowser>,
    events: SharedEventSink,
    home: PathBuf,
    sessions: Mutex<HashMap<String, LiveSession>>,
}

impl PlatformService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        catalog: PlatformCatalog,
        repo: Arc<dyn PlatformRepo>,
        assets: Arc<dyn AssetRepo>,
        jobs: Arc<JobService>,
        browser: Arc<dyn PlatformBrowser>,
        events: SharedEventSink,
        home: &Path,
    ) -> Self {
        Self {
            catalog,
            repo,
            assets,
            jobs,
            browser,
            events,
            home: home.to_path_buf(),
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn catalog(&self) -> &PlatformCatalog {
        &self.catalog
    }

    pub fn list(&self) -> Result<Vec<PlatformView>, AppError> {
        let accounts = self.repo.list_accounts()?;
        Ok(self
            .catalog
            .platforms()
            .iter()
            .map(|spec| PlatformView {
                spec: spec.clone(),
                account: accounts.iter().find(|a| a.platform == spec.id).cloned(),
            })
            .collect())
    }

    pub fn get(&self, platform: &str) -> Result<PlatformView, AppError> {
        let spec = self.spec(platform)?;
        Ok(PlatformView {
            account: self.repo.get_account(platform)?,
            spec,
        })
    }

    fn spec(&self, platform: &str) -> Result<PlatformSpec, AppError> {
        self.catalog
            .get(platform)
            .cloned()
            .ok_or_else(|| AppError::not_found(format!("未知平台: {platform}")))
    }

    pub fn profile_dir(&self, platform: &str) -> PathBuf {
        self.home.join("platforms").join(platform).join("profile")
    }

    pub async fn start_login(
        &self,
        platform: &str,
        project_id: Option<ProjectId>,
    ) -> Result<LoginOpenView, AppError> {
        let spec = self.spec(platform)?;
        let profile_dir = self.profile_dir(platform);
        std::fs::create_dir_all(&profile_dir)
            .map_err(|e| AppError::internal(format!("创建平台 profile 目录失败: {}", e)))?;
        let login_script = project_id
            .map(|project_id| ensure_platform_login_script(&self.home, &project_id, platform))
            .transpose()
            .map_err(AppError::internal)?;

        let open = self
            .browser
            .open_login(&spec, &profile_dir, login_script.as_deref())
            .await
            .map_err(browser_error)?;

        let mut session = LoginSession::new(uuid::Uuid::now_v7().to_string(), platform);
        session.message = open.message.clone();
        // 同一平台只保留一个登录会话：旧的直接清掉，避免两个窗口抢 profile。
        {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            sessions.retain(|_, live| live.session.platform != platform);
            sessions.insert(
                session.id.clone(),
                LiveSession {
                    session: session.clone(),
                    profile_dir,
                    url: open.url.clone(),
                    cookie_count: 0,
                    matched_cookies: Vec::new(),
                },
            );
        }

        if let Some(mut account) = self.repo.get_account(platform)? {
            account.mark_waiting_user();
            self.repo.upsert_account(&account)?;
        }
        self.events.publish(EventTopic::Platforms, None);
        Ok(LoginOpenView {
            session_id: session.id,
            platform: platform.to_string(),
            status: LoginStatus::WaitingUser,
            url: open.url,
            headed: open.headed,
            reused: open.reused,
            message: session.message,
        })
    }

    pub async fn login_status(
        &self,
        platform: &str,
        session_id: &str,
    ) -> Result<LoginStatusView, AppError> {
        self.spec(platform)?;
        let (mut session, profile_dir) = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let live = sessions.get(session_id).ok_or_else(|| {
                AppError::not_found(format!("登录会话 {session_id} 不存在或已结束"))
            })?;
            if live.session.platform != platform {
                return Err(AppError::not_found(format!(
                    "登录会话 {session_id} 不属于平台 {platform}"
                )));
            }
            (live.session.clone(), live.profile_dir.clone())
        };

        if session.status.is_terminal() {
            let (url, cookie_count, matched) = self.stored_login_info(session_id);
            return Ok(self.status_view(session, url, cookie_count, matched));
        }
        if session.expire_if_needed(now_ms()) {
            self.persist_session(&session)?;
            let (url, cookie_count, matched) = self.stored_login_info(session_id);
            return Ok(self.status_view(session, url, cookie_count, matched));
        }

        let spec = self.spec(platform)?;
        let probe = match self.browser.probe_login(&spec).await {
            Ok(probe) => probe,
            Err(error) => {
                let message = error.to_string();
                let _ = session.fail(message);
                self.persist_session(&session)?;
                self.store_session(&session, &profile_dir, String::new(), 0, Vec::new());
                return Ok(self.status_view(session, String::new(), 0, Vec::new()));
            }
        };

        if probe.logged_in {
            let mut account = match self.repo.get_account(platform)? {
                Some(account) => account,
                None => PlatformAccount::new(
                    PlatformAccountId::new(),
                    platform,
                    spec.label.clone(),
                    profile_dir.to_string_lossy(),
                )?,
            };
            account.profile_dir = profile_dir.to_string_lossy().to_string();
            account.mark_logged_in(probe.cookie_count, None);
            self.repo.upsert_account(&account)?;
            session.complete(
                account.id,
                "登录成功，会话保存在本机 profile；可以直接同步或发布",
            )?;
            // 先保留登录窗口：同步/发布直接复用同一会话，避免立刻关闭后会话 cookie 还没落盘。
            self.store_session(
                &session,
                &profile_dir,
                probe.url.clone(),
                probe.cookie_count,
                probe.matched_cookies.clone(),
            );
            self.events.publish(EventTopic::Platforms, None);
            return Ok(self.status_view(
                session,
                probe.url,
                probe.cookie_count,
                probe.matched_cookies,
            ));
        }

        session.message = probe.message.clone();
        self.store_session(
            &session,
            &profile_dir,
            probe.url.clone(),
            probe.cookie_count,
            probe.matched_cookies.clone(),
        );
        Ok(self.status_view(
            session,
            probe.url,
            probe.cookie_count,
            probe.matched_cookies,
        ))
    }

    fn stored_login_info(&self, session_id: &str) -> (String, i64, Vec<String>) {
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions
            .get(session_id)
            .map(|live| {
                (
                    live.url.clone(),
                    live.cookie_count,
                    live.matched_cookies.clone(),
                )
            })
            .unwrap_or_default()
    }

    fn status_view(
        &self,
        session: LoginSession,
        url: String,
        cookie_count: i64,
        matched_cookies: Vec<String>,
    ) -> LoginStatusView {
        LoginStatusView {
            session_id: session.id,
            platform: session.platform,
            status: session.status,
            started_at: session.started_at,
            expires_at: session.expires_at,
            account_id: session.account_id,
            message: session.message,
            url,
            cookie_count,
            matched_cookies,
        }
    }

    fn store_session(
        &self,
        session: &LoginSession,
        profile_dir: &Path,
        url: String,
        cookie_count: i64,
        matched_cookies: Vec<String>,
    ) {
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions.insert(
            session.id.clone(),
            LiveSession {
                session: session.clone(),
                profile_dir: profile_dir.to_path_buf(),
                url,
                cookie_count,
                matched_cookies,
            },
        );
    }

    fn persist_session(&self, session: &LoginSession) -> Result<(), AppError> {
        if session.status == LoginStatus::Failed {
            if let Some(mut account) = self.repo.get_account(&session.platform)? {
                account.status = AccountStatus::Failed;
                account.updated_at = now_ms();
                self.repo.upsert_account(&account)?;
            }
        }
        Ok(())
    }

    pub async fn logout(&self, platform: &str) -> Result<(), AppError> {
        self.spec(platform)?;
        let _ = self.browser.close(platform).await;
        {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            sessions.retain(|_, live| live.session.platform != platform);
        }
        if let Some(mut account) = self.repo.get_account(platform)? {
            account.mark_logged_out();
            self.repo.upsert_account(&account)?;
        }
        self.events.publish(EventTopic::Platforms, None);
        Ok(())
    }

    /// 创建发布记录 + 排队作业。真正的浏览器操作在 `run_publish`。
    pub fn publish(&self, platform: &str, input: PublishInput) -> Result<PublishStart, AppError> {
        let spec = self.spec(platform)?;
        if !spec.publish.enabled {
            return Err(AppError::conflict(format!(
                "{} 还没有配置发布页填表规则（v1 也没有普通发布入口）",
                spec.label
            )));
        }
        let account = self
            .repo
            .get_account(platform)?
            .filter(|a| a.status == AccountStatus::LoggedIn)
            .ok_or_else(|| {
                AppError::conflict(format!("{} 未登录，先在「平台」页完成登录", spec.label))
            })?;
        let _ = account;

        let title = input.title.trim().to_string();
        if title.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "标题不能为空",
            )));
        }
        let asset = self
            .assets
            .get(&input.asset_id)?
            .ok_or_else(|| AppError::not_found(format!("素材 {} 不存在", input.asset_id)))?;
        if !matches!(
            asset.kind,
            sdw_domain::asset::AssetKind::Video | sdw_domain::asset::AssetKind::Image
        ) {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "只能发布视频或图片素材",
            )));
        }
        if asset.media_state != sdw_domain::asset::MediaState::Ready {
            return Err(AppError::conflict("素材文件缺失，不能发布"));
        }
        let file_path = self.home.join(&asset.rel_path);
        if !file_path.is_file() {
            return Err(AppError::conflict(format!(
                "素材文件不存在：{}",
                asset.rel_path
            )));
        }
        if let Some(id) = input.cover_asset_id {
            let cover = self
                .assets
                .get(&id)?
                .ok_or_else(|| AppError::not_found(format!("封面素材 {id} 不存在")))?;
            if !self.home.join(&cover.rel_path).is_file() {
                return Err(AppError::conflict("封面素材文件不存在"));
            }
        }

        let tags = normalize_tags(&input.tags);
        let mut record = PublishRecord::new(
            PublishRecordId::new(),
            platform,
            input.asset_id,
            title,
            input.desc.trim(),
            tags,
        );
        self.repo.insert_publish(&record)?;
        let job = self.jobs.create(NewJob {
            project_id: asset.project_id,
            kind: JobKind::Other,
            input: json!({
                "subtype": "platform_publish",
                "platform": platform,
                "record_id": record.id.to_string(),
                "asset_id": input.asset_id.to_string(),
                "cover_asset_id": input.cover_asset_id.map(|id| id.to_string()),
                "title": record.title,
                "desc": record.desc,
                "tags": record.tags,
            }),
        })?;
        // 先在这里 claim 成 running，避免通用 worker 把平台发布作业当模型作业领走；
        // 浏览器操作在 `run_publish` 里继续。
        let job = self.jobs.claim(job.id)?;
        record.job_id = Some(job.id.to_string());
        if !self.repo.update_publish(&record)? {
            return Err(AppError::conflict("发布记录写入冲突，请重试"));
        }
        self.events.publish(EventTopic::Platforms, None);
        Ok(PublishStart {
            job_id: job.id,
            record,
        })
    }

    /// 后台执行发布作业：领取 → 打开发布页填表 → 等结果 → 回写记录与作业。
    pub async fn run_publish(&self, platform: &str, record_id: PublishRecordId, job_id: JobId) {
        let result = self.run_publish_inner(platform, record_id, job_id).await;
        if let Err(error) = result {
            let message = error.to_string();
            if let Ok(mut record) = self.record(record_id) {
                if !record.status.is_terminal() {
                    let _ = record.fail(&message);
                    let _ = self.repo.update_publish(&record);
                }
            }
            let _ = self.jobs.fail(job_id, &message);
            self.events.publish(EventTopic::Platforms, None);
        }
    }

    async fn run_publish_inner(
        &self,
        platform: &str,
        record_id: PublishRecordId,
        job_id: JobId,
    ) -> Result<(), AppError> {
        let spec = self.spec(platform)?;
        let job = self.jobs.get(job_id)?;
        let mut record = self.record(record_id)?;
        record.mark_uploading()?;
        if !self.repo.update_publish(&record)? {
            return Err(AppError::conflict("发布记录状态已变化"));
        }

        let asset = self
            .assets
            .get(&record.asset_id)?
            .ok_or_else(|| AppError::not_found("发布素材不存在"))?;
        let cover_path = job
            .input
            .get("cover_asset_id")
            .and_then(|v| v.as_str())
            .and_then(|id| id.parse::<AssetId>().ok())
            .and_then(|id| self.assets.get(&id).ok().flatten())
            .map(|asset| self.home.join(asset.rel_path))
            .filter(|path| path.is_file());

        let request = PublishRequest {
            platform: platform.to_string(),
            publish_url: spec.publish_url.clone(),
            title: record.title.clone(),
            desc: record.desc.clone(),
            tags: record.tags.clone(),
            file_path: self.home.join(&asset.rel_path),
            cover_path,
            selectors: spec.publish.selectors(),
        };
        let profile_dir = self
            .repo
            .get_account(platform)?
            .map(|a| PathBuf::from(a.profile_dir))
            .unwrap_or_else(|| self.profile_dir(platform));

        let attempt = self
            .browser
            .publish(&spec, &profile_dir, &request)
            .await
            .map_err(browser_error)?;

        match attempt.outcome {
            PublishOutcome::Published => {
                record.mark_published(attempt.remote_id, attempt.url)?;
                self.repo.update_publish(&record)?;
                self.events.publish(EventTopic::Platforms, None);
                let _ = self.jobs.complete(
                    job_id,
                    json!({
                        "subtype": "platform_publish",
                        "status": PublishStatus::Published.as_str(),
                        "record_id": record.id.to_string(),
                        "remote_id": record.remote_id,
                        "url": record.url,
                        "message": attempt.message,
                    }),
                );
            }
            PublishOutcome::NeedsUserAction => {
                record.needs_user_action(attempt.message)?;
                self.repo.update_publish(&record)?;
                self.events.publish(EventTopic::Platforms, None);
                // 作业本身执行完了；状态在输出里如实标 needs_user_action。
                let _ = self.jobs.complete(
                    job_id,
                    json!({
                        "subtype": "platform_publish",
                        "status": PublishStatus::NeedsUserAction.as_str(),
                        "record_id": record.id.to_string(),
                        "message": record.error,
                    }),
                );
            }
            PublishOutcome::Failed => {
                record.fail(attempt.message)?;
                self.repo.update_publish(&record)?;
                self.events.publish(EventTopic::Platforms, None);
                let _ = self
                    .jobs
                    .fail(job_id, record.error.clone().unwrap_or_default());
            }
        }
        Ok(())
    }

    pub fn publishes(&self, platform: &str, limit: usize) -> Result<Vec<PublishRecord>, AppError> {
        self.spec(platform)?;
        Ok(self.repo.list_publishes(platform, limit.clamp(1, 200))?)
    }

    /// 同步作品：解析真实接口响应 → 整批替换 → 记录同步结果。
    pub async fn sync(&self, platform: &str) -> Result<SyncOutcome, AppError> {
        let spec = self.spec(platform)?;
        self.repo
            .get_account(platform)?
            .filter(|a| a.status == AccountStatus::LoggedIn)
            .ok_or_else(|| {
                AppError::conflict(format!("{} 未登录，先完成登录再同步", spec.label))
            })?;
        if spec.data_url.trim().is_empty() {
            return Err(AppError::conflict(format!(
                "{} 没有配置作品管理页地址",
                spec.label
            )));
        }

        let run_id = PlatformSyncRunId::new();
        let run = PlatformSyncRun {
            id: run_id,
            platform: platform.to_string(),
            status: SyncStatus::Running,
            source: String::new(),
            items: 0,
            note: String::new(),
            error: None,
            started_at: now_ms(),
            finished_at: None,
        };
        self.repo.insert_sync_run(&run)?;
        let profile_dir = self
            .repo
            .get_account(platform)?
            .map(|a| PathBuf::from(a.profile_dir))
            .unwrap_or_else(|| self.profile_dir(platform));

        let fetch = match self.browser.fetch_works(&spec, &profile_dir).await {
            Ok(fetch) => fetch,
            Err(error) => {
                let message = error.to_string();
                let _ = self.repo.finish_sync_run(
                    &run_id,
                    PlatformSyncFinish {
                        status: SyncStatus::Failed.as_str(),
                        source: "",
                        items: 0,
                        note: "",
                        error: Some(&message),
                        finished_at: now_ms(),
                    },
                );
                self.events.publish(EventTopic::Platforms, None);
                return Err(browser_error(error));
            }
        };

        let mut parsed = Vec::new();
        let map = spec.work_field_map();
        for body in &fetch.api_bodies {
            parsed.extend(parse_work_list(body, &map));
        }
        if parsed.is_empty() && !fetch.dom_items.is_empty() {
            let dom_map = spec.dom_field_map();
            parsed.extend(
                fetch
                    .dom_items
                    .iter()
                    .filter_map(|item| normalize_work(item, &dom_map)),
            );
        }
        if parsed.is_empty() && !fetch.api_bodies.is_empty() {
            let message = format!(
                "抓到 {} 个接口响应，但没有解析出作品（字段名可能改版，检查 platforms.yaml 别名）",
                fetch.api_bodies.len()
            );
            self.repo.finish_sync_run(
                &run_id,
                PlatformSyncFinish {
                    status: SyncStatus::Failed.as_str(),
                    source: &fetch.source,
                    items: 0,
                    note: &fetch.note,
                    error: Some(&message),
                    finished_at: now_ms(),
                },
            )?;
            self.events.publish(EventTopic::Platforms, None);
            return Err(AppError::upstream(message));
        }

        let synced_at = now_ms();
        let works: Vec<PlatformWork> = parsed
            .into_iter()
            .map(|work| PlatformWork::from_parsed(platform, work, synced_at))
            .collect();
        let items = self.repo.upsert_works(platform, &works)?;
        self.repo.finish_sync_run(
            &run_id,
            PlatformSyncFinish {
                status: SyncStatus::Ok.as_str(),
                source: &fetch.source,
                items: items as i64,
                note: &fetch.note,
                error: None,
                finished_at: synced_at,
            },
        )?;
        self.events.publish(EventTopic::Platforms, None);
        Ok(SyncOutcome {
            works: self.repo.list_works(platform, 200)?,
            last_synced_at: self.repo.last_synced_at(platform)?,
            source: fetch.source,
            note: fetch.note,
            response_count: fetch.api_bodies.len() + fetch.dom_items.len(),
        })
    }

    pub fn works(&self, platform: &str) -> Result<WorksView, AppError> {
        self.spec(platform)?;
        Ok(WorksView {
            works: self.repo.list_works(platform, 200)?,
            last_synced_at: self.repo.last_synced_at(platform)?,
        })
    }

    fn record(&self, id: PublishRecordId) -> Result<PublishRecord, AppError> {
        self.repo
            .get_publish(&id)?
            .ok_or_else(|| AppError::not_found(format!("发布记录 {id} 不存在")))
    }
}

fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut seen = BTreeSet::new();
    tags.iter()
        .map(|tag| tag.trim().trim_start_matches('#').trim().to_string())
        .filter(|tag| !tag.is_empty())
        .filter(|tag| seen.insert(tag.clone()))
        .take(20)
        .collect()
}

fn browser_error(error: BrowserError) -> AppError {
    match error {
        BrowserError::Unavailable(message) => AppError::unavailable(message),
        BrowserError::NeedsLogin(message) => AppError::conflict(message),
        BrowserError::Failed(message) => AppError::upstream(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalog_is_valid_and_every_platform_is_unverified() {
        let catalog = PlatformCatalog::from_yaml(EMBEDDED_PLATFORMS).unwrap();
        assert!(!catalog.verified);
        assert_eq!(catalog.platforms().len(), 4);
        for spec in catalog.platforms() {
            assert!(spec.unverified, "{} 必须标记未验收", spec.id);
            assert!(spec.login_url.starts_with("https://"));
            assert!(spec.data_url.starts_with("https://"));
        }
        let short = catalog.get("shortdramas").unwrap();
        assert!(!short.publish.enabled);
        let douyin = catalog.get("douyin").unwrap();
        assert!(douyin.publish.enabled);
        assert!(!douyin.publish.submit_labels.is_empty());
    }

    #[test]
    fn duplicate_platform_id_is_rejected() {
        let yaml = r#"
version: 1
platforms:
  - id: a
    label: A
    login_url: https://a.example/
    data_url: https://a.example/data
    title_keys: [title]
    id_keys: [id]
    publish: { enabled: false }
  - id: a
    label: B
    login_url: https://b.example/
    data_url: https://b.example/data
    title_keys: [title]
    id_keys: [id]
    publish: { enabled: false }
"#;
        assert!(PlatformCatalog::from_yaml(yaml).is_err());
    }

    #[test]
    fn enabled_publish_requires_selectors() {
        let yaml = r#"
version: 1
platforms:
  - id: a
    label: A
    login_url: https://a.example/
    data_url: https://a.example/data
    publish_url: https://a.example/publish
    title_keys: [title]
    id_keys: [id]
    publish:
      enabled: true
      submit_labels: [发布]
"#;
        assert!(PlatformCatalog::from_yaml(yaml).is_err());
    }

    #[test]
    fn v1_shape_fixtures_parse_with_config_aliases() {
        let catalog = PlatformCatalog::from_yaml(EMBEDDED_PLATFORMS).unwrap();

        let douyin: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/v2/platforms/douyin_work_list.json"
        ))
        .unwrap();
        let works = parse_work_list(&douyin, &catalog.get("douyin").unwrap().work_field_map());
        assert_eq!(works.len(), 2);
        assert_eq!(works[0].platform_work_id, "7412345678901234567");
        assert_eq!(works[0].metrics.views, Some(125_000));
        assert_eq!(works[0].metrics.likes, Some(3_456));
        assert_eq!(works[0].metrics.favorites, Some(901));
        assert!(works[0].url.contains("7412345678901234567"));
        // 毫秒时间戳保持毫秒，不会二次乘 1000。
        assert_eq!(works[1].published_at, Some(1_760_100_000_000));

        let kuaishou: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/v2/platforms/kuaishou_photo_list.json"
        ))
        .unwrap();
        let works = parse_work_list(
            &kuaishou,
            &catalog.get("kuaishou").unwrap().work_field_map(),
        );
        assert_eq!(works.len(), 1);
        assert_eq!(works[0].title, "快手示例作品");
        assert_eq!(works[0].metrics.views, Some(8_700));
        assert_eq!(works[0].metrics.likes, Some(12_000));
        assert_eq!(
            works[0].cover_url,
            "https://p1.example.invalid/kuaishou-cover.jpg"
        );

        let xhs: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/v2/platforms/xiaohongshu_note_list.json"
        ))
        .unwrap();
        let works = parse_work_list(&xhs, &catalog.get("xiaohongshu").unwrap().work_field_map());
        assert_eq!(works.len(), 1);
        assert_eq!(works[0].platform_work_id, "66aa11bb22cc33dd44ee55ff");
        assert_eq!(works[0].title, "小红书示例笔记");
        assert_eq!(works[0].metrics.views, Some(3_600));
        assert_eq!(works[0].metrics.comments, Some(9));
        assert_eq!(works[0].metrics.shares, Some(3));
    }

    #[test]
    fn tags_are_trimmed_deduped_and_capped() {
        let tags = vec![" #短剧 ".into(), "短剧".into(), "#".into(), "AI".into()];
        assert_eq!(normalize_tags(&tags), vec!["短剧", "AI"]);
        let many: Vec<String> = (0..30).map(|i| format!("t{i}")).collect();
        assert_eq!(normalize_tags(&many).len(), 20);
    }
}

#[cfg(test)]
mod service_tests {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use sdw_domain::asset::{Asset, AssetLabel, ReviewState};
    use sdw_domain::events::EventTopic;
    use sdw_domain::ids::{AssetId, JobId, ProjectId, PublishRecordId};
    use sdw_domain::job::Job;
    use sdw_domain::platform::PlatformAccount;

    use super::*;
    use crate::job::JobService;
    use crate::ports::{
        AssetRepo, BrowserResult, JobRepo, LoginOpen, LoginProbe, PlatformRepo, PublishAttempt,
        RepoResult, WorksFetch,
    };

    #[derive(Default)]
    struct FakeRepo {
        accounts: Mutex<BTreeMap<String, PlatformAccount>>,
    }

    impl PlatformRepo for FakeRepo {
        fn list_accounts(&self) -> RepoResult<Vec<PlatformAccount>> {
            Ok(self.accounts.lock().unwrap().values().cloned().collect())
        }
        fn get_account(&self, platform: &str) -> RepoResult<Option<PlatformAccount>> {
            Ok(self.accounts.lock().unwrap().get(platform).cloned())
        }
        fn upsert_account(&self, account: &PlatformAccount) -> RepoResult<()> {
            self.accounts
                .lock()
                .unwrap()
                .insert(account.platform.clone(), account.clone());
            Ok(())
        }
        fn insert_publish(&self, _record: &PublishRecord) -> RepoResult<()> {
            Ok(())
        }
        fn update_publish(&self, _record: &PublishRecord) -> RepoResult<bool> {
            Ok(true)
        }
        fn get_publish(&self, _id: &PublishRecordId) -> RepoResult<Option<PublishRecord>> {
            Ok(None)
        }
        fn list_publishes(&self, _platform: &str, _limit: usize) -> RepoResult<Vec<PublishRecord>> {
            Ok(Vec::new())
        }
        fn upsert_works(&self, _platform: &str, _works: &[PlatformWork]) -> RepoResult<usize> {
            Ok(0)
        }
        fn list_works(&self, _platform: &str, _limit: usize) -> RepoResult<Vec<PlatformWork>> {
            Ok(Vec::new())
        }
        fn insert_sync_run(&self, _run: &PlatformSyncRun) -> RepoResult<()> {
            Ok(())
        }
        fn finish_sync_run(
            &self,
            _id: &sdw_domain::ids::PlatformSyncRunId,
            _finish: PlatformSyncFinish<'_>,
        ) -> RepoResult<()> {
            Ok(())
        }
        fn last_synced_at(&self, _platform: &str) -> RepoResult<Option<i64>> {
            Ok(None)
        }
    }

    struct FakeAssets;

    impl AssetRepo for FakeAssets {
        fn insert(&self, _asset: &Asset) -> RepoResult<()> {
            Ok(())
        }
        fn list_by_project(
            &self,
            _project_id: &ProjectId,
            _limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<Asset>> {
            Ok(Vec::new())
        }
        fn find_by_hash(&self, _project_id: &ProjectId, _hash: &str) -> RepoResult<Option<Asset>> {
            Ok(None)
        }
        fn get(&self, _id: &AssetId) -> RepoResult<Option<Asset>> {
            Ok(None)
        }
        fn labels(&self, _asset_id: &AssetId) -> RepoResult<Vec<AssetLabel>> {
            Ok(Vec::new())
        }
        fn add_label(&self, _asset_id: &AssetId, _label: &AssetLabel) -> RepoResult<()> {
            Ok(())
        }
        fn remove_label(
            &self,
            _asset_id: &AssetId,
            _key: &str,
            _value: &str,
            _removed_at: i64,
        ) -> RepoResult<()> {
            Ok(())
        }
        fn set_review_state(&self, _asset_id: &AssetId, _state: ReviewState) -> RepoResult<()> {
            Ok(())
        }
    }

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
            self.rows
                .lock()
                .unwrap()
                .insert(job.id.to_string(), job.clone());
            Ok(true)
        }
        fn claim_next(&self) -> RepoResult<Option<Job>> {
            let mut rows = self.rows.lock().unwrap();
            let job = rows
                .values()
                .find(|job| job.state == sdw_domain::job::JobState::Queued)
                .cloned();
            if let Some(mut job) = job.clone() {
                job.claim()
                    .map_err(|error| crate::ports::RepoError::Other(error.to_string()))?;
                rows.insert(job.id.to_string(), job);
            }
            Ok(job)
        }
    }

    struct FakeEvents;

    impl crate::ports::EventSink for FakeEvents {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {}
    }

    struct FakeBrowser {
        logged_in: AtomicBool,
    }

    #[async_trait]
    impl PlatformBrowser for FakeBrowser {
        async fn open_login(
            &self,
            spec: &PlatformSpec,
            _profile_dir: &Path,
            _login_script: Option<&Path>,
        ) -> BrowserResult<LoginOpen> {
            Ok(LoginOpen {
                url: spec.login_url.clone(),
                reused: false,
                headed: true,
                message: "等待扫码".into(),
            })
        }
        async fn probe_login(&self, _spec: &PlatformSpec) -> BrowserResult<LoginProbe> {
            let logged_in = self.logged_in.load(Ordering::SeqCst);
            Ok(LoginProbe {
                logged_in,
                url: if logged_in {
                    "https://creator.example/creator-micro/content/manage".into()
                } else {
                    "https://creator.example/login".into()
                },
                cookie_count: if logged_in { 3 } else { 0 },
                matched_cookies: Vec::new(),
                message: if logged_in {
                    "已检测到登录态".into()
                } else {
                    "还在登录页".into()
                },
            })
        }
        async fn close(&self, _platform: &str) -> BrowserResult<()> {
            Ok(())
        }
        async fn fetch_works(
            &self,
            _spec: &PlatformSpec,
            _profile_dir: &Path,
        ) -> BrowserResult<WorksFetch> {
            Err(BrowserError::Failed("测试不做抓取".into()))
        }
        async fn publish(
            &self,
            _spec: &PlatformSpec,
            _profile_dir: &Path,
            _request: &PublishRequest,
        ) -> BrowserResult<PublishAttempt> {
            Err(BrowserError::Failed("测试不做发布".into()))
        }
    }

    fn service() -> (Arc<PlatformService>, Arc<FakeRepo>, Arc<FakeBrowser>) {
        let catalog = PlatformCatalog::from_yaml(EMBEDDED_PLATFORMS).unwrap();
        let repo = Arc::new(FakeRepo::default());
        let browser = Arc::new(FakeBrowser {
            logged_in: AtomicBool::new(false),
        });
        let events = Arc::new(FakeEvents);
        let jobs = Arc::new(JobService::new(
            Arc::new(FakeJobs::default()),
            events.clone(),
        ));
        let service = Arc::new(PlatformService::new(
            catalog,
            repo.clone(),
            Arc::new(FakeAssets),
            jobs,
            browser.clone(),
            events,
            Path::new("/tmp/sdw-platform-test"),
        ));
        (service, repo, browser)
    }

    #[tokio::test]
    async fn account_is_written_only_after_login_markers_match() {
        let (service, repo, browser) = service();
        let open = service.start_login("douyin", None).await.unwrap();
        assert_eq!(open.status, LoginStatus::WaitingUser);
        assert!(repo.get_account("douyin").unwrap().is_none());

        let status = service
            .login_status("douyin", &open.session_id)
            .await
            .unwrap();
        assert_eq!(status.status, LoginStatus::WaitingUser);
        assert!(
            repo.get_account("douyin").unwrap().is_none(),
            "未登录不能写账号"
        );

        browser.logged_in.store(true, Ordering::SeqCst);
        let status = service
            .login_status("douyin", &open.session_id)
            .await
            .unwrap();
        assert_eq!(status.status, LoginStatus::LoggedIn);
        assert_eq!(status.cookie_count, 3);
        let account = repo.get_account("douyin").unwrap().unwrap();
        assert_eq!(account.status, AccountStatus::LoggedIn);
        assert_eq!(account.cookie_count, 3);
        assert!(account.last_login_at.is_some());

        // 终态会话不会再探测出新状态。
        browser.logged_in.store(false, Ordering::SeqCst);
        let status = service
            .login_status("douyin", &open.session_id)
            .await
            .unwrap();
        assert_eq!(status.status, LoginStatus::LoggedIn);
    }

    #[tokio::test]
    async fn project_login_creates_an_agent_editable_script_before_opening_browser() {
        let (service, _, _) = service();
        let project_id = ProjectId::new();
        let open = service
            .start_login("douyin", Some(project_id))
            .await
            .unwrap();
        assert_eq!(open.status, LoginStatus::WaitingUser);
        let script = Path::new("/tmp/sdw-platform-test")
            .join("agent-workspaces")
            .join(project_id.as_str())
            .join("platforms")
            .join("douyin")
            .join("login.js");
        assert!(
            script.is_file(),
            "missing workspace login script: {}",
            script.display()
        );
        assert!(std::fs::read_to_string(&script)
            .unwrap()
            .contains("window.__sdwLoginHelper"));
        let _ = std::fs::remove_dir_all(
            Path::new("/tmp/sdw-platform-test")
                .join("agent-workspaces")
                .join(project_id.as_str()),
        );
    }

    #[tokio::test]
    async fn logout_marks_account_logged_out() {
        let (service, repo, browser) = service();
        let open = service.start_login("douyin", None).await.unwrap();
        browser.logged_in.store(true, Ordering::SeqCst);
        service
            .login_status("douyin", &open.session_id)
            .await
            .unwrap();
        service.logout("douyin").await.unwrap();
        assert_eq!(
            repo.get_account("douyin").unwrap().unwrap().status,
            AccountStatus::LoggedOut
        );
    }
}
