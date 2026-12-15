//! 平台（抖音/快手/小红书/红果）账号、登录会话、发布记录与作品指标。
//!
//! 这一层只放实体、状态机和**纯解析函数**：
//! - 登录必须由真人在有头浏览器里完成，这里只描述状态（waiting_user /
//!   logged_in / failed / expired），不保存密码、不碰验证码。
//! - 作品指标来自平台页面的接口响应；字段缺失就是 `None`，**绝不用 0 顶替**。
//! - 解析器不生成假数据：拿不到 id/title 的对象直接丢弃。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::DomainError;
use crate::ids::{AssetId, PlatformAccountId, PlatformSyncRunId, PlatformWorkId, PublishRecordId};
use crate::time::now_ms;

/// 平台账号状态。一个平台只保留一条当前账号记录。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum AccountStatus {
    /// 登录窗口已打开，等用户扫码/填验证码。
    WaitingUser,
    LoggedIn,
    LoggedOut,
    Failed,
    Expired,
}

impl AccountStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WaitingUser => "waiting_user",
            Self::LoggedIn => "logged_in",
            Self::LoggedOut => "logged_out",
            Self::Failed => "failed",
            Self::Expired => "expired",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "waiting_user" => Ok(Self::WaitingUser),
            "logged_in" => Ok(Self::LoggedIn),
            "logged_out" => Ok(Self::LoggedOut),
            "failed" => Ok(Self::Failed),
            "expired" => Ok(Self::Expired),
            other => Err(DomainError::validation(format!("未知账号状态: {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PlatformAccount {
    pub id: PlatformAccountId,
    pub platform: String,
    pub display_name: String,
    /// 浏览器 user-data-dir；登录后复用它，不重新扫码。
    pub profile_dir: String,
    pub cookie_count: i64,
    pub last_login_at: Option<i64>,
    pub status: AccountStatus,
    pub created_at: i64,
    pub updated_at: i64,
}

impl PlatformAccount {
    pub fn new(
        id: PlatformAccountId,
        platform: impl Into<String>,
        display_name: impl Into<String>,
        profile_dir: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let platform = platform.into();
        let profile_dir = profile_dir.into();
        if platform.trim().is_empty() {
            return Err(DomainError::validation("平台 id 不能为空"));
        }
        if profile_dir.trim().is_empty() {
            return Err(DomainError::validation("浏览器 profile 目录不能为空"));
        }
        let now = now_ms();
        Ok(Self {
            id,
            platform,
            display_name: display_name.into(),
            profile_dir,
            cookie_count: 0,
            last_login_at: None,
            status: AccountStatus::LoggedOut,
            created_at: now,
            updated_at: now,
        })
    }

    /// 登录成功：记录 cookie 数量和登录时间。
    pub fn mark_logged_in(&mut self, cookie_count: i64, display_name: Option<&str>) {
        self.status = AccountStatus::LoggedIn;
        self.cookie_count = cookie_count.max(0);
        self.last_login_at = Some(now_ms());
        if let Some(name) = display_name {
            let name = name.trim();
            if !name.is_empty() {
                self.display_name = name.to_string();
            }
        }
        self.updated_at = now_ms();
    }

    pub fn mark_waiting_user(&mut self) {
        self.status = AccountStatus::WaitingUser;
        self.updated_at = now_ms();
    }

    pub fn mark_logged_out(&mut self) {
        self.status = AccountStatus::LoggedOut;
        self.updated_at = now_ms();
    }
}

/// 登录会话状态机：`waiting_user -> logged_in | failed | expired`，终态不再变化。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum LoginStatus {
    WaitingUser,
    LoggedIn,
    Failed,
    Expired,
}

impl LoginStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WaitingUser => "waiting_user",
            Self::LoggedIn => "logged_in",
            Self::Failed => "failed",
            Self::Expired => "expired",
        }
    }

    pub fn is_terminal(self) -> bool {
        !matches!(self, Self::WaitingUser)
    }

    pub fn can_transition_to(self, next: Self) -> bool {
        use LoginStatus::*;
        matches!(
            (self, next),
            (WaitingUser, LoggedIn) | (WaitingUser, Failed) | (WaitingUser, Expired)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginSession {
    pub id: String,
    pub platform: String,
    pub status: LoginStatus,
    pub started_at: i64,
    /// 超过这个时间还没登录成功就标 expired，避免无限轮询一个死掉的窗口。
    pub expires_at: i64,
    pub account_id: Option<PlatformAccountId>,
    pub message: String,
}

/// 登录窗口默认有效期：10 分钟足够扫码，也不至于长期占着浏览器。
pub const LOGIN_SESSION_TTL_MS: i64 = 10 * 60 * 1000;

impl LoginSession {
    pub fn new(id: impl Into<String>, platform: impl Into<String>) -> Self {
        let now = now_ms();
        Self {
            id: id.into(),
            platform: platform.into(),
            status: LoginStatus::WaitingUser,
            started_at: now,
            expires_at: now + LOGIN_SESSION_TTL_MS,
            account_id: None,
            message: "等待用户在浏览器里完成扫码/验证".into(),
        }
    }

    fn transition(&mut self, next: LoginStatus) -> Result<(), DomainError> {
        if !self.status.can_transition_to(next) {
            return Err(DomainError::Conflict(format!(
                "登录会话状态不能从 {} 变成 {}",
                self.status.as_str(),
                next.as_str()
            )));
        }
        self.status = next;
        Ok(())
    }

    /// 过期检查：只对 waiting_user 生效；终态保持原样。
    pub fn expire_if_needed(&mut self, now: i64) -> bool {
        if self.status == LoginStatus::WaitingUser && now >= self.expires_at {
            let _ = self.transition(LoginStatus::Expired);
            self.message = "登录窗口已过期，请重新发起登录".into();
            return true;
        }
        false
    }

    pub fn complete(
        &mut self,
        account_id: PlatformAccountId,
        message: impl Into<String>,
    ) -> Result<(), DomainError> {
        self.transition(LoginStatus::LoggedIn)?;
        self.account_id = Some(account_id);
        self.message = message.into();
        Ok(())
    }

    pub fn fail(&mut self, message: impl Into<String>) -> Result<(), DomainError> {
        self.transition(LoginStatus::Failed)?;
        self.message = message.into();
        Ok(())
    }
}

/// 发布状态机。`needs_user_action` 表示程序已经停下等真人处理（验证码/二次确认），
/// 不是失败，也不假装已发布。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum PublishStatus {
    Queued,
    Uploading,
    NeedsUserAction,
    Published,
    Failed,
    Cancelled,
}

impl PublishStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Uploading => "uploading",
            Self::NeedsUserAction => "needs_user_action",
            Self::Published => "published",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "queued" => Ok(Self::Queued),
            "uploading" => Ok(Self::Uploading),
            "needs_user_action" => Ok(Self::NeedsUserAction),
            "published" => Ok(Self::Published),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(DomainError::validation(format!("未知发布状态: {other}"))),
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Published | Self::Failed | Self::Cancelled)
    }

    pub fn can_transition_to(self, next: Self) -> bool {
        use PublishStatus::*;
        matches!(
            (self, next),
            (Queued, Uploading)
                | (Queued, NeedsUserAction)
                | (Queued, Failed)
                | (Queued, Cancelled)
                | (Uploading, NeedsUserAction)
                | (Uploading, Published)
                | (Uploading, Failed)
                | (Uploading, Cancelled)
                | (NeedsUserAction, Published)
                | (NeedsUserAction, Failed)
                | (NeedsUserAction, Cancelled)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PublishRecord {
    pub id: PublishRecordId,
    pub platform: String,
    pub asset_id: AssetId,
    pub title: String,
    pub desc: String,
    pub tags: Vec<String>,
    pub status: PublishStatus,
    pub remote_id: Option<String>,
    pub url: Option<String>,
    pub error: Option<String>,
    pub job_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl PublishRecord {
    pub fn new(
        id: PublishRecordId,
        platform: impl Into<String>,
        asset_id: AssetId,
        title: impl Into<String>,
        desc: impl Into<String>,
        tags: Vec<String>,
    ) -> Self {
        let now = now_ms();
        Self {
            id,
            platform: platform.into(),
            asset_id,
            title: title.into(),
            desc: desc.into(),
            tags,
            status: PublishStatus::Queued,
            remote_id: None,
            url: None,
            error: None,
            job_id: None,
            created_at: now,
            updated_at: now,
        }
    }

    fn transition(&mut self, next: PublishStatus) -> Result<(), DomainError> {
        if !self.status.can_transition_to(next) {
            return Err(DomainError::Conflict(format!(
                "发布记录状态不能从 {} 变成 {}",
                self.status.as_str(),
                next.as_str()
            )));
        }
        self.status = next;
        self.updated_at = now_ms();
        Ok(())
    }

    pub fn mark_uploading(&mut self) -> Result<(), DomainError> {
        self.transition(PublishStatus::Uploading)
    }

    /// 程序停下等真人：保留 error 作为操作提示（界面上按「需要人工」展示）。
    pub fn needs_user_action(&mut self, message: impl Into<String>) -> Result<(), DomainError> {
        self.transition(PublishStatus::NeedsUserAction)?;
        self.error = Some(message.into());
        Ok(())
    }

    pub fn mark_published(
        &mut self,
        remote_id: Option<String>,
        url: Option<String>,
    ) -> Result<(), DomainError> {
        self.transition(PublishStatus::Published)?;
        self.remote_id = remote_id.filter(|s| !s.trim().is_empty());
        self.url = url.filter(|s| !s.trim().is_empty());
        self.error = None;
        Ok(())
    }

    pub fn fail(&mut self, error: impl Into<String>) -> Result<(), DomainError> {
        self.transition(PublishStatus::Failed)?;
        self.error = Some(error.into());
        Ok(())
    }

    pub fn cancel(&mut self) -> Result<(), DomainError> {
        self.transition(PublishStatus::Cancelled)?;
        Ok(())
    }
}

/// 作品指标。缺的字段保持 `None`；平台没给就是没给。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkMetrics {
    pub views: Option<i64>,
    pub likes: Option<i64>,
    pub comments: Option<i64>,
    pub shares: Option<i64>,
    pub favorites: Option<i64>,
    pub followers: Option<i64>,
    pub completion_rate: Option<f64>,
    pub revenue: Option<f64>,
}

impl WorkMetrics {
    pub fn has_any(&self) -> bool {
        self.views.is_some()
            || self.likes.is_some()
            || self.comments.is_some()
            || self.shares.is_some()
            || self.favorites.is_some()
            || self.followers.is_some()
            || self.completion_rate.is_some()
            || self.revenue.is_some()
    }
}

/// 从平台响应里归一化出来的作品（还没有落库 id）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedWork {
    pub platform_work_id: String,
    pub title: String,
    pub cover_url: String,
    pub url: String,
    pub published_at: Option<i64>,
    pub metrics: WorkMetrics,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PlatformWork {
    pub id: PlatformWorkId,
    pub platform: String,
    pub platform_work_id: String,
    pub title: String,
    pub cover_url: String,
    pub url: String,
    pub published_at: Option<i64>,
    pub metrics: WorkMetrics,
    pub synced_at: i64,
}

impl PlatformWork {
    pub fn from_parsed(platform: &str, parsed: ParsedWork, synced_at: i64) -> Self {
        Self {
            id: PlatformWorkId::new(),
            platform: platform.to_string(),
            platform_work_id: parsed.platform_work_id,
            title: parsed.title,
            cover_url: parsed.cover_url,
            url: parsed.url,
            published_at: parsed.published_at,
            metrics: parsed.metrics,
            synced_at,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub enum SyncStatus {
    Running,
    Ok,
    Failed,
}

impl SyncStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Ok => "ok",
            Self::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s {
            "running" => Ok(Self::Running),
            "ok" => Ok(Self::Ok),
            "failed" => Ok(Self::Failed),
            other => Err(DomainError::validation(format!("未知同步状态: {other}"))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformSyncRun {
    pub id: PlatformSyncRunId,
    pub platform: String,
    pub status: SyncStatus,
    pub source: String,
    pub items: i64,
    pub note: String,
    pub error: Option<String>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
}

// ---------------------------------------------------------------- 纯解析

/// 平台字段别名表；由 `config/platforms.yaml` 传入。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkFieldMap {
    pub title_keys: Vec<String>,
    pub id_keys: Vec<String>,
    pub cover_keys: Vec<String>,
    pub metric_keys: BTreeMap<String, Vec<String>>,
    pub work_url_template: String,
}

fn norm_key(key: &str) -> String {
    key.chars()
        .filter(|c| *c != '_' && *c != '-')
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// 先按原文精确匹配，再按忽略大小写/下划线/连字符匹配。
pub fn lookup<'a>(obj: &'a Value, keys: &[String]) -> Option<&'a Value> {
    let map = obj.as_object()?;
    for key in keys {
        if let Some(value) = map.get(key) {
            return Some(value);
        }
    }
    let wanted: Vec<String> = keys.iter().map(|k| norm_key(k)).collect();
    for (key, value) in map {
        if wanted.iter().any(|w| *w == norm_key(key)) {
            return Some(value);
        }
    }
    None
}

fn deep_lookup<'a>(obj: &'a Value, keys: &[String], depth: usize) -> Option<&'a Value> {
    if let Some(value) = lookup(obj, keys) {
        return Some(value);
    }
    if depth == 0 {
        return None;
    }
    let map = obj.as_object()?;
    for value in map.values() {
        if value.is_object() {
            if let Some(found) = deep_lookup(value, keys, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

fn get_str(obj: &Value, keys: &[String]) -> String {
    match lookup(obj, keys) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn first_url(value: &Value) -> Option<String> {
    if let Some(s) = value.as_str() {
        return (!s.trim().is_empty()).then(|| s.trim().to_string());
    }
    if let Some(s) = value.get("url").and_then(Value::as_str) {
        if !s.trim().is_empty() {
            return Some(s.trim().to_string());
        }
    }
    let arr = value.get("url_list").or_else(|| value.get("urlList"))?;
    arr.as_array()?
        .iter()
        .find_map(|item| item.as_str().map(str::to_string))
        .filter(|s| !s.is_empty())
}

/// 封面：先看扁平字段，再往对象/数组里找 `cover.url_list[0]`。
fn pick_cover(obj: &Value, keys: &[String]) -> String {
    if let Some(value) = lookup(obj, keys) {
        if let Some(url) = first_url(value) {
            return url;
        }
    }
    // 只往两层对象/数组里找，避免把作者头像当封面。
    fn walk(value: &Value, keys: &[String], depth: usize) -> Option<String> {
        if depth == 0 {
            return None;
        }
        if let Some(found) = lookup(value, keys) {
            if let Some(url) = first_url(found) {
                return Some(url);
            }
        }
        match value {
            Value::Object(map) => map.values().find_map(|v| walk(v, keys, depth - 1)),
            Value::Array(items) => items.iter().find_map(|v| walk(v, keys, depth - 1)),
            _ => None,
        }
    }
    walk(obj, keys, 3).unwrap_or_default()
}

/// 平台数字可能是数字、数字字符串，或「1.2万」「3.4w」这种展示文本。
pub fn parse_count(value: Option<&Value>) -> Option<i64> {
    let value = value?;
    match value {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => {
            let s = s.trim().replace(',', "");
            if s.is_empty() {
                return None;
            }
            let (body, scale) = if let Some(v) = s.strip_suffix(['万', 'w', 'W']) {
                (v, 10_000.0)
            } else if let Some(v) = s.strip_suffix('亿') {
                (v, 100_000_000.0)
            } else if let Some(v) = s.strip_suffix(['k', 'K']) {
                (v, 1_000.0)
            } else {
                (s.as_str(), 1.0)
            };
            body.trim()
                .parse::<f64>()
                .ok()
                .map(|n| (n * scale).round() as i64)
        }
        _ => None,
    }
}

fn parse_float(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let s = s.trim();
            let percent = s.ends_with('%');
            let body = s.trim_end_matches('%').trim();
            body.parse::<f64>()
                .ok()
                .map(|n| if percent { n / 100.0 } else { n })
        }
        _ => None,
    }
}

fn read_metrics(obj: &Value, map: &WorkFieldMap) -> WorkMetrics {
    let metric = |name: &str| -> Option<i64> {
        let keys = map.metric_keys.get(name)?;
        parse_count(lookup(obj, keys)).or_else(|| parse_count(deep_lookup(obj, keys, 2)))
    };
    let float_metric = |name: &str| -> Option<f64> {
        let keys = map.metric_keys.get(name)?;
        parse_float(deep_lookup(obj, keys, 2))
    };
    WorkMetrics {
        views: metric("views"),
        likes: metric("likes"),
        comments: metric("comments"),
        shares: metric("shares"),
        favorites: metric("favorites"),
        followers: metric("followers"),
        completion_rate: float_metric("completion_rate"),
        revenue: float_metric("revenue"),
    }
}

/// 平台时间戳：秒/毫秒混用；日期字符串按平台展示的北京时间解析成 epoch 毫秒。
pub fn parse_published_at(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(n) => {
            let raw = n.as_i64().or_else(|| n.as_f64().map(|f| f as i64))?;
            Some(if raw < 100_000_000_000 {
                raw * 1000
            } else {
                raw
            })
        }
        Value::String(s) => {
            let s = s.trim();
            if let Ok(raw) = s.parse::<i64>() {
                return Some(if raw < 100_000_000_000 {
                    raw * 1000
                } else {
                    raw
                });
            }
            parse_datetime_cn(s)
        }
        _ => None,
    }
}

/// `2026-11-20 08:37[:05]` → epoch 毫秒（按 UTC+8，中国平台展示时间）。
fn parse_datetime_cn(s: &str) -> Option<i64> {
    let mut parts = s.split_whitespace();
    let date = parts.next()?;
    let time = parts.next().unwrap_or("00:00:00");
    let mut d = date.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: i64 = d.next()?.parse().ok()?;
    let day: i64 = d.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut t = time.split(':');
    let hour: i64 = t.next().unwrap_or("0").parse().ok()?;
    let minute: i64 = t.next().unwrap_or("0").parse().ok()?;
    let second: i64 = t.next().unwrap_or("0").parse().ok()?;
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0..60).contains(&second) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + hour * 3600 + minute * 60 + second - 8 * 3600;
    Some(secs * 1000)
}

/// Howard Hinnant 的公历 → 1970 起算天数算法（不引入 chrono）。
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn work_url(map: &WorkFieldMap, id: &str) -> String {
    if id.is_empty() || map.work_url_template.trim().is_empty() {
        return String::new();
    }
    map.work_url_template.replace("{id}", id)
}

/// 归一化单个作品对象；没有 id 也没有标题的对象视为解析失败。
pub fn normalize_work(value: &Value, map: &WorkFieldMap) -> Option<ParsedWork> {
    // 有的接口把作品包在 {aweme: {...}} / {note: {...}} 里。
    let obj = ["aweme", "note", "photo", "work", "item"]
        .iter()
        .find_map(|key| value.get(*key).filter(|v| v.is_object()))
        .unwrap_or(value);

    let platform_work_id = get_str(obj, &map.id_keys);
    let title = get_str(obj, &map.title_keys);
    if platform_work_id.is_empty() && title.is_empty() {
        return None;
    }
    // 没有 id 的作品按标题去重时容易误合并，保留标题作为 id，并标明来源。
    let platform_work_id = if platform_work_id.is_empty() {
        format!("title:{title}")
    } else {
        platform_work_id
    };
    let url = lookup(
        obj,
        &[
            "url".to_string(),
            "share_url".to_string(),
            "shareUrl".to_string(),
            "work_url".to_string(),
            "workUrl".to_string(),
        ],
    )
    .and_then(Value::as_str)
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(str::to_string)
    .unwrap_or_else(|| {
        if platform_work_id.starts_with("title:") {
            String::new()
        } else {
            work_url(map, &platform_work_id)
        }
    });
    let published_at = parse_published_at(lookup(
        obj,
        &[
            "create_time".into(),
            "createTime".into(),
            "publish_time".into(),
            "publishTime".into(),
            "published_at".into(),
            "publishedAt".into(),
            "online_time".into(),
            "post_time".into(),
        ],
    ));
    Some(ParsedWork {
        platform_work_id,
        title,
        cover_url: pick_cover(obj, &map.cover_keys),
        url,
        published_at,
        metrics: read_metrics(obj, map),
    })
}

/// 在响应 JSON 里找作品数组：取「能归一化出最多作品」的那个对象数组。
pub fn parse_work_list(value: &Value, map: &WorkFieldMap) -> Vec<ParsedWork> {
    let mut best: Vec<ParsedWork> = Vec::new();
    collect_arrays(value, 0, &mut |items| {
        let parsed: Vec<ParsedWork> = items
            .iter()
            .filter_map(|item| normalize_work(item, map))
            .collect();
        if parsed.len() > best.len() {
            best = parsed;
        }
    });
    best
}

fn collect_arrays(value: &Value, depth: usize, visit: &mut impl FnMut(&[Value])) {
    match value {
        Value::Array(items) => {
            if !items.is_empty() && items[0].is_object() {
                visit(items);
            }
            if depth < 4 {
                for item in items {
                    collect_arrays(item, depth + 1, visit);
                }
            }
        }
        Value::Object(map) => {
            if depth >= 5 {
                return;
            }
            for item in map.values() {
                collect_arrays(item, depth + 1, visit);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    fn map() -> WorkFieldMap {
        WorkFieldMap {
            title_keys: vec!["desc".into(), "title".into(), "caption".into()],
            id_keys: vec!["aweme_id".into(), "note_id".into(), "item_id".into()],
            cover_keys: vec!["cover".into(), "cover_url".into()],
            metric_keys: BTreeMap::from([
                (
                    "views".into(),
                    vec!["play_count".into(), "view_count".into(), "viewCount".into()],
                ),
                (
                    "likes".into(),
                    vec!["digg_count".into(), "liked_count".into()],
                ),
                ("comments".into(), vec!["comment_count".into()]),
                ("shares".into(), vec!["share_count".into()]),
                ("favorites".into(), vec!["collect_count".into()]),
            ]),
            work_url_template: "https://example.com/video/{id}".into(),
        }
    }

    fn account() -> PlatformAccount {
        PlatformAccount::new(
            PlatformAccountId::from_uuid(Uuid::nil()),
            "douyin",
            "抖音",
            "/tmp/profile",
        )
        .unwrap()
    }

    #[test]
    fn login_session_lifecycle_and_expiry() {
        let mut session = LoginSession::new("s1", "douyin");
        assert_eq!(session.status, LoginStatus::WaitingUser);
        assert!(session.expire_if_needed(session.expires_at));
        assert_eq!(session.status, LoginStatus::Expired);
        assert!(session.complete(PlatformAccountId::new(), "ok").is_err());
    }

    #[test]
    fn login_session_complete_records_account() {
        let mut session = LoginSession::new("s1", "douyin");
        let account = PlatformAccountId::new();
        session.complete(account, "已登录").unwrap();
        assert_eq!(session.status, LoginStatus::LoggedIn);
        assert_eq!(session.account_id, Some(account));
        assert!(session.fail("x").is_err(), "终态不能再变");
    }

    #[test]
    fn publish_needs_user_action_is_not_published() {
        let mut record = PublishRecord::new(
            PublishRecordId::new(),
            "douyin",
            AssetId::new(),
            "标题",
            "简介",
            vec!["话题".into()],
        );
        record.mark_uploading().unwrap();
        record.needs_user_action("请在浏览器里完成验证码").unwrap();
        assert_eq!(record.status, PublishStatus::NeedsUserAction);
        assert!(record.error.is_some());
        assert_eq!(record.remote_id, None);
        record.mark_published(None, None).unwrap();
        assert_eq!(record.status, PublishStatus::Published);
        assert!(record.mark_uploading().is_err());
    }

    #[test]
    fn account_login_updates_metadata() {
        let mut acc = account();
        acc.mark_logged_in(3, Some("作者名"));
        assert_eq!(acc.status, AccountStatus::LoggedIn);
        assert_eq!(acc.cookie_count, 3);
        assert_eq!(acc.display_name, "作者名");
        assert!(acc.last_login_at.is_some());
    }

    #[test]
    fn douyin_aweme_item_is_normalized() {
        let item = json!({
            "aweme_id": "741234567890",
            "desc": "雨夜 #短剧",
            "create_time": 1_760_000_000,
            "statistics": {
                "play_count": 12000,
                "digg_count": 345,
                "comment_count": 12,
                "share_count": 7,
                "collect_count": 9
            },
            "cover": {"url_list": ["https://cdn.example/cover.jpg"]}
        });
        let work = normalize_work(&item, &map()).unwrap();
        assert_eq!(work.platform_work_id, "741234567890");
        assert_eq!(work.title, "雨夜 #短剧");
        assert_eq!(work.cover_url, "https://cdn.example/cover.jpg");
        assert_eq!(work.published_at, Some(1_760_000_000_000));
        assert_eq!(work.url, "https://example.com/video/741234567890");
        assert_eq!(work.metrics.views, Some(12000));
        assert_eq!(work.metrics.likes, Some(345));
        assert_eq!(work.metrics.favorites, Some(9));
        assert_eq!(work.metrics.followers, None, "没有的指标保持 None");
    }

    #[test]
    fn wrapped_item_and_chinese_units_are_parsed() {
        let body = json!({
            "data": {
                "notes": [
                    {
                        "note": {
                            "note_id": "n1",
                            "title": "第一条",
                            "viewCount": "1.2万",
                            "liked_count": "3.4w",
                            "createTime": "2026-11-20 08:37"
                        }
                    },
                    {"note_id": "n2", "title": "第二条", "viewCount": 5}
                ]
            }
        });
        let works = parse_work_list(&body, &map());
        assert_eq!(works.len(), 2);
        assert_eq!(works[0].metrics.views, Some(12000));
        assert_eq!(works[0].metrics.likes, Some(34000));
        assert!(works[0].published_at.is_some());
        assert_eq!(works[1].metrics.views, Some(5));
        assert_eq!(works[1].metrics.likes, None);
    }

    #[test]
    fn missing_id_and_title_is_dropped() {
        assert!(normalize_work(&json!({"foo": 1}), &map()).is_none());
        assert!(parse_work_list(&json!({"data": []}), &map()).is_empty());
    }

    #[test]
    fn numeric_units_and_percent() {
        assert_eq!(parse_count(Some(&json!("2.5万"))), Some(25000));
        assert_eq!(parse_count(Some(&json!("1,234"))), Some(1234));
        assert_eq!(parse_count(Some(&json!(1.9))), Some(1));
        assert_eq!(parse_float(Some(&json!("0.42"))), Some(0.42));
        assert_eq!(parse_float(Some(&json!("42%"))), Some(0.42));
    }
}
