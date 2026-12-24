use std::sync::Arc;

use sha2::{Digest, Sha256};

use sdw_domain::asset::{Asset, AssetKind, AssetLabel, Quality};
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{AssetId, ProjectId, SlotId};
use sdw_domain::media::{detect_kind, mime_for, safe_extension};

use crate::error::AppError;
use crate::page::{clamp_limit, finish, Page};
use crate::ports::{
    AssetFilter, AssetRepo, BlobError, BlobStore, MediaProbe, MediaProbeOutcome, ProjectRepo,
    QualityVerdict, ReviewAutoCheckSink, SharedEventSink, ThumbError, Thumbnail, Thumbnailer,
};

pub struct AssetService {
    assets: Arc<dyn AssetRepo>,
    projects: Arc<dyn ProjectRepo>,
    blobs: Arc<dyn BlobStore>,
    thumbnails: Arc<dyn Thumbnailer>,
    probe: Arc<dyn MediaProbe>,
    events: SharedEventSink,
    review_auto_check: Option<Arc<dyn ReviewAutoCheckSink>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportOutcome {
    pub asset: Asset,
    pub deduplicated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetFile {
    pub asset: Asset,
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

impl crate::ports::AssetFileSource for AssetService {
    fn read(&self, id: AssetId) -> Result<crate::ports::AssetBytes, AppError> {
        let file = self.file(id)?;
        Ok(crate::ports::AssetBytes {
            bytes: file.bytes,
            mime: file.mime.to_string(),
        })
    }
}

impl AssetService {
    pub fn new(
        assets: Arc<dyn AssetRepo>,
        projects: Arc<dyn ProjectRepo>,
        blobs: Arc<dyn BlobStore>,
        thumbnails: Arc<dyn Thumbnailer>,
        probe: Arc<dyn MediaProbe>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            assets,
            projects,
            blobs,
            thumbnails,
            probe,
            events,
            review_auto_check: None,
        }
    }

    /// 装配新素材入库后的自动检查调度；配置开关由调度器实时读取。
    pub fn with_review_auto_check(mut self, scheduler: Arc<dyn ReviewAutoCheckSink>) -> Self {
        self.review_auto_check = Some(scheduler);
        self
    }

    pub fn list_by_project(
        &self,
        project_id: ProjectId,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<Page<Asset>, AppError> {
        self.ensure_project(&project_id)?;
        let limit = clamp_limit(limit);
        let items = self
            .assets
            .list_by_project(&project_id, limit + 1, cursor)?;
        Ok(finish(items, limit, |a| a.id.to_string()))
    }

    /// 按名称/类型/审阅/体检/媒体状态筛选；空条件等价于列表。
    pub fn search(
        &self,
        project_id: ProjectId,
        filter: AssetFilter,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<Page<Asset>, AppError> {
        self.ensure_project(&project_id)?;
        let limit = clamp_limit(limit);
        let items = self
            .assets
            .search(&project_id, &filter, limit + 1, cursor)?;
        Ok(finish(items, limit, |a| a.id.to_string()))
    }

    /// 未进回收站的素材总数（快照用）。
    pub fn count_visible(&self) -> Result<u64, AppError> {
        Ok(self.assets.count_visible()?)
    }

    pub fn get(&self, id: AssetId) -> Result<Asset, AppError> {
        self.assets
            .get(&id)?
            .ok_or_else(|| AppError::not_found(format!("素材 {id} 不存在")))
    }

    /// 同槽历史版本，按创建顺序排列；没有槽的旧素材也作为自己的 V1。
    pub fn versions(&self, id: AssetId) -> Result<Vec<Asset>, AppError> {
        let asset = self.get(id)?;
        let mut versions = match asset.slot_id {
            Some(slot_id) => self.assets.list_by_slot(&asset.project_id, &slot_id)?,
            None => Vec::new(),
        };
        if !versions.iter().any(|item| item.id == asset.id) {
            versions.push(asset);
        }
        versions.sort_by(|left, right| {
            left.created_at
                .cmp(&right.created_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        Ok(versions)
    }

    pub fn file(&self, id: AssetId) -> Result<AssetFile, AppError> {
        let asset = self.get(id)?;
        let bytes = self.blobs.read(&asset.rel_path).map_err(|e| match e {
            BlobError::NotFound(_) => AppError::not_found(format!("素材 {id} 的文件不存在")),
            other => AppError::internal(other.to_string()),
        })?;
        let mime = mime_for(asset.kind, &asset.rel_path);
        Ok(AssetFile { asset, bytes, mime })
    }

    pub fn thumb(&self, id: AssetId, width: u32) -> Result<Thumbnail, AppError> {
        let asset = self.get(id)?;
        let bytes = self.blobs.read(&asset.rel_path).map_err(|e| match e {
            BlobError::NotFound(_) => AppError::not_found(format!("素材 {id} 的文件不存在")),
            other => AppError::internal(other.to_string()),
        })?;
        self.thumbnails
            .thumb(&asset.hash, &bytes, width.clamp(16, 1024))
            .map_err(|e| match e {
                ThumbError::Unsupported(message) => {
                    AppError::Domain(sdw_domain::DomainError::validation(message))
                }
                ThumbError::Io(message) => AppError::internal(message),
            })
    }

    pub fn labels(&self, id: AssetId) -> Result<Vec<AssetLabel>, AppError> {
        self.get(id)?;
        Ok(self
            .assets
            .labels(&id)?
            .into_iter()
            .filter(AssetLabel::is_active)
            .collect())
    }

    /// 当前自动检查状态。值来自系统标签 `ai_review`，不另建状态列。
    pub fn ai_review_status(&self, id: AssetId) -> Result<Option<String>, AppError> {
        Ok(self
            .labels(id)?
            .into_iter()
            .find(|label| label.key == crate::review_check::REVIEW_CHECK_LABEL_KEY)
            .map(|label| label.value))
    }

    pub fn add_label(
        &self,
        id: AssetId,
        key: impl Into<String>,
        value: impl Into<String>,
        source: impl Into<String>,
    ) -> Result<AssetLabel, AppError> {
        self.get(id)?;
        let label = AssetLabel::new(key, value, source)?;
        let existing = self.assets.labels(&id)?;
        if existing
            .iter()
            .any(|item| item.is_active() && item.key == label.key && item.value == label.value)
        {
            return Err(AppError::conflict(format!(
                "标签 {}={} 已存在",
                label.key, label.value
            )));
        }
        self.assets.add_label(&id, &label)?;
        let asset = self.get(id)?;
        self.events
            .publish(EventTopic::Assets, Some(asset.project_id.to_string()));
        Ok(label)
    }

    /// 系统按业务事实批量打标签：空值跳过，已有生效标签跳过，一次写入只发一次事件。
    pub fn add_system_labels(
        &self,
        id: AssetId,
        source: &str,
        labels: &[(String, String)],
    ) -> Result<usize, AppError> {
        let asset = self.get(id)?;
        let mut active: std::collections::HashSet<(String, String)> = self
            .assets
            .labels(&id)?
            .into_iter()
            .filter(AssetLabel::is_active)
            .map(|label| (label.key, label.value))
            .collect();
        let mut added = 0usize;
        for (key, value) in labels {
            let key = key.trim();
            let value = value.trim();
            if key.is_empty() || value.is_empty() {
                continue;
            }
            if !active.insert((key.to_string(), value.to_string())) {
                continue;
            }
            let label = AssetLabel::new(key, value, source)?;
            self.assets.add_label(&id, &label)?;
            added += 1;
        }
        if added > 0 {
            self.events
                .publish(EventTopic::Assets, Some(asset.project_id.to_string()));
        }
        Ok(added)
    }

    pub fn remove_label(&self, id: AssetId, key: &str, value: &str) -> Result<(), AppError> {
        let asset = self.get(id)?;
        self.assets
            .remove_label(&id, key, value, sdw_domain::time::now_ms())?;
        self.events
            .publish(EventTopic::Assets, Some(asset.project_id.to_string()));
        Ok(())
    }

    /// 移入回收站：只加 `trash=deleted` 标签，行和文件都保留。
    pub fn trash(&self, id: AssetId) -> Result<Asset, AppError> {
        let asset = self.get(id)?;
        if self.is_trashed(&id)? {
            return Err(AppError::conflict(format!("素材 {id} 已在回收站")));
        }
        let label = AssetLabel::new("trash", "deleted", "user")?;
        self.assets.add_label(&id, &label)?;
        self.events
            .publish(EventTopic::Assets, Some(asset.project_id.to_string()));
        Ok(asset)
    }

    /// 从回收站恢复：移除当前生效的 `trash` 标签。
    pub fn restore(&self, id: AssetId) -> Result<Asset, AppError> {
        let asset = self.get(id)?;
        let now = sdw_domain::time::now_ms();
        let mut removed = false;
        for label in self.assets.labels(&id)? {
            if label.is_active() && label.key == "trash" {
                self.assets
                    .remove_label(&id, &label.key, &label.value, now)?;
                removed = true;
            }
        }
        if !removed {
            return Err(AppError::conflict(format!("素材 {id} 不在回收站")));
        }
        self.events
            .publish(EventTopic::Assets, Some(asset.project_id.to_string()));
        Ok(asset)
    }

    /// 彻底删除：只允许回收站里的素材，或审阅已打回的素材；必须二次确认。
    ///
    /// 删除 asset 行（标签/审阅记录级联）和文件；Agent 没有这个入口。
    pub fn purge(&self, id: AssetId, confirm: bool) -> Result<(), AppError> {
        if !confirm {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "彻底删除需要二次确认",
            )));
        }
        let asset = self.get(id)?;
        if !self.is_trashed(&id)? && asset.review_state != sdw_domain::asset::ReviewState::Rejected
        {
            return Err(AppError::conflict("只能彻底删除回收站里或已打回的素材"));
        }
        self.blobs
            .remove(&asset.rel_path)
            .map_err(|error| AppError::internal(error.to_string()))?;
        self.assets.delete(&id)?;
        self.events
            .publish(EventTopic::Assets, Some(asset.project_id.to_string()));
        Ok(())
    }

    fn is_trashed(&self, id: &AssetId) -> Result<bool, AppError> {
        Ok(self
            .assets
            .labels(id)?
            .iter()
            .any(|label| label.is_active() && label.key == "trash"))
    }

    pub fn insert(&self, asset: &Asset) -> Result<(), AppError> {
        self.assets.insert(asset)?;
        self.events
            .publish(EventTopic::Assets, Some(asset.project_id.to_string()));
        Ok(())
    }

    /// 导入原始字节：先按内容哈希去重，再落盘、入库、发事件。
    pub fn import(
        &self,
        project_id: ProjectId,
        filename: &str,
        bytes: &[u8],
    ) -> Result<ImportOutcome, AppError> {
        self.import_in_slot(project_id, filename, bytes, None, true)
    }

    /// 导入原始字节，并允许调用方关闭自动检查调度。
    ///
    /// 手动导入在主配置为“自动审阅通过”时使用该入口，避免先创建检查任务再立即通过。
    pub fn import_with_auto_check(
        &self,
        project_id: ProjectId,
        filename: &str,
        bytes: &[u8],
        auto_check: bool,
    ) -> Result<ImportOutcome, AppError> {
        self.import_in_slot(project_id, filename, bytes, None, auto_check)
    }

    fn import_in_slot(
        &self,
        project_id: ProjectId,
        filename: &str,
        bytes: &[u8],
        slot_id: Option<SlotId>,
        auto_check: bool,
    ) -> Result<ImportOutcome, AppError> {
        self.ensure_project(&project_id)?;

        let filename = filename.trim();
        if filename.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "文件名不能为空",
            )));
        }
        if bytes.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "素材内容不能为空",
            )));
        }

        let hash = hash_hex(bytes);
        if let Some(asset) = self.assets.find_by_hash(&project_id, &hash)? {
            return Ok(ImportOutcome {
                asset,
                deduplicated: true,
            });
        }
        let previous_versions = match slot_id {
            Some(slot_id) => self.assets.list_by_slot(&project_id, &slot_id)?,
            None => Vec::new(),
        };

        let kind = detect_kind(bytes);
        let extension = safe_extension(filename, kind);
        let rel_path = self
            .blobs
            .put(&project_id, &hash, &extension, bytes)
            .map_err(|e| AppError::internal(e.to_string()))?;

        let mut asset = Asset::new(
            AssetId::new(),
            project_id,
            Some(slot_id.unwrap_or_default()),
            kind,
            hash,
            rel_path,
            bytes.len() as u64,
        )?;
        let verdict = assess_quality(kind, &self.probe.probe(bytes, kind, &extension));
        asset.quality = verdict.quality;
        self.assets.insert(&asset)?;
        // 内容寻址的 rel_path 只有哈希，原文件名单独用标签保留（搜索/展示用）。
        let name = AssetLabel::new("name", filename, "auto")?;
        self.assets.add_label(&asset.id, &name)?;
        if verdict.quality != Quality::Unchecked {
            let label = AssetLabel::new("quality", verdict.quality.as_str(), "auto")?;
            self.assets.add_label(&asset.id, &label)?;
            if let Some(reason) = verdict.reason {
                let label = AssetLabel::new("quality_reason", reason, "auto")?;
                self.assets.add_label(&asset.id, &label)?;
            }
        }
        for previous in previous_versions {
            self.add_system_labels(
                previous.id,
                "system",
                &[("superseded".to_string(), "true".to_string())],
            )?;
        }
        self.events
            .publish(EventTopic::Assets, Some(project_id.to_string()));
        if auto_check && asset.review_state == sdw_domain::asset::ReviewState::Pending {
            if let Some(scheduler) = &self.review_auto_check {
                let _ = scheduler.schedule(&asset);
            }
        }

        Ok(ImportOutcome {
            asset,
            deduplicated: false,
        })
    }

    fn ensure_project(&self, project_id: &ProjectId) -> Result<(), AppError> {
        self.projects
            .get(project_id)?
            .map(|_| ())
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))
    }
}

impl crate::ports::AssetLabelSink for AssetService {
    fn add_label(
        &self,
        asset_id: AssetId,
        key: &str,
        value: &str,
        source: &str,
    ) -> Result<(), AppError> {
        AssetService::add_label(self, asset_id, key, value, source).map(|_| ())
    }

    fn labels(&self, asset_id: AssetId) -> Result<Vec<sdw_domain::asset::AssetLabel>, AppError> {
        AssetService::labels(self, asset_id)
    }
}

impl crate::ports::GeneratedAssetSink for AssetService {
    fn import(
        &self,
        project_id: ProjectId,
        filename: &str,
        bytes: &[u8],
    ) -> Result<Asset, AppError> {
        AssetService::import(self, project_id, filename, bytes).map(|outcome| outcome.asset)
    }

    fn import_version(
        &self,
        project_id: ProjectId,
        filename: &str,
        bytes: &[u8],
        slot_id: SlotId,
    ) -> Result<Asset, AppError> {
        AssetService::import_in_slot(self, project_id, filename, bytes, Some(slot_id), true)
            .map(|outcome| outcome.asset)
    }

    fn slot_for_asset(&self, asset_id: AssetId) -> Option<SlotId> {
        self.assets
            .get(&asset_id)
            .ok()
            .flatten()
            .and_then(|asset| asset.slot_id)
    }

    fn add_generated_labels(
        &self,
        asset_id: AssetId,
        labels: &[(String, String)],
    ) -> Result<(), AppError> {
        AssetService::add_system_labels(self, asset_id, "generation", labels).map(|_| ())
    }
}

/// 体检策略：判定只看类型和探测事实，失败也只标标签，不阻止入库。
pub fn assess_quality(kind: AssetKind, outcome: &MediaProbeOutcome) -> QualityVerdict {
    let unchecked = || QualityVerdict {
        quality: Quality::Unchecked,
        reason: None,
    };
    let verdict = |quality: Quality, reason: Option<&str>| QualityVerdict {
        quality,
        reason: reason.map(str::to_string),
    };

    match outcome {
        MediaProbeOutcome::Unsupported | MediaProbeOutcome::Unavailable(_) => unchecked(),
        MediaProbeOutcome::Invalid(_) => verdict(Quality::Fail, Some("invalid_media")),
        MediaProbeOutcome::Facts(facts) => match kind {
            AssetKind::Image => {
                let (Some(width), Some(height)) = (facts.width, facts.height) else {
                    return verdict(Quality::Fail, Some("missing_dimensions"));
                };
                if width == 0 || height == 0 {
                    return verdict(Quality::Fail, Some("missing_dimensions"));
                }
                if width.min(height) < 64 {
                    return verdict(Quality::Fail, Some("too_small"));
                }
                if width as u64 * height as u64 > 100_000_000 {
                    return verdict(Quality::Warn, Some("very_large"));
                }
                verdict(Quality::Pass, None)
            }
            AssetKind::Video => {
                if !facts.has_video {
                    return verdict(Quality::Fail, Some("no_video_stream"));
                }
                if facts.duration_ms == Some(0) {
                    return verdict(Quality::Fail, Some("zero_duration"));
                }
                if facts
                    .width
                    .zip(facts.height)
                    .is_some_and(|(width, height)| width.min(height) < 64)
                {
                    return verdict(Quality::Fail, Some("too_small"));
                }
                if !facts.has_audio {
                    return verdict(Quality::Warn, Some("no_audio"));
                }
                verdict(Quality::Pass, None)
            }
            AssetKind::Audio => {
                if !facts.has_audio {
                    return verdict(Quality::Fail, Some("no_audio_stream"));
                }
                if facts.duration_ms.is_some_and(|duration| duration < 100) {
                    return verdict(Quality::Warn, Some("very_short"));
                }
                verdict(Quality::Pass, None)
            }
            AssetKind::Text | AssetKind::Other => unchecked(),
        },
    }
}

pub fn hash_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use sdw_domain::project::Project;

    use super::*;
    use crate::ports::{BlobError, MediaProbe, MediaProbeOutcome, RepoError, RepoResult};

    #[derive(Default)]
    struct FakeProjects {
        rows: Mutex<BTreeMap<String, Project>>,
    }

    impl ProjectRepo for FakeProjects {
        fn insert(&self, project: &Project) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(project.id.to_string(), project.clone());
            Ok(())
        }
        fn list(&self, _limit: usize, _after: Option<&str>) -> RepoResult<Vec<Project>> {
            Ok(self.rows.lock().unwrap().values().cloned().collect())
        }
        fn get(&self, id: &ProjectId) -> RepoResult<Option<Project>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn update(&self, _project: &Project) -> RepoResult<()> {
            Ok(())
        }
        fn delete(&self, _id: &ProjectId) -> RepoResult<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeAssets {
        rows: Mutex<BTreeMap<String, Asset>>,
        labels: Mutex<BTreeMap<String, Vec<AssetLabel>>>,
    }

    impl AssetRepo for FakeAssets {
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
            let rows = self.rows.lock().unwrap();
            let trashed: std::collections::HashSet<String> = self
                .labels
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, labels)| {
                    labels
                        .iter()
                        .any(|label| label.is_active() && label.key == "trash")
                })
                .map(|(id, _)| id.clone())
                .collect();
            Ok(rows
                .values()
                .filter(|a| a.project_id == *project_id)
                .filter(|a| !trashed.contains(&a.id.to_string()))
                .filter(|a| {
                    after
                        .map(|cursor| a.id.to_string().as_str() > cursor)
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
                .find(|a| a.project_id == *project_id && a.hash == hash)
                .cloned())
        }
        fn get(&self, id: &AssetId) -> RepoResult<Option<Asset>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn list_by_slot(&self, project_id: &ProjectId, slot_id: &SlotId) -> RepoResult<Vec<Asset>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|asset| asset.project_id == *project_id && asset.slot_id == Some(*slot_id))
                .cloned()
                .collect())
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
            let mut all = self.labels.lock().unwrap();
            let labels = all.get_mut(&asset_id.to_string());
            let Some(label) = labels.and_then(|items| {
                items
                    .iter_mut()
                    .find(|label| label.key == key && label.value == value && label.is_active())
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
        fn delete(&self, asset_id: &AssetId) -> RepoResult<()> {
            self.rows.lock().unwrap().remove(&asset_id.to_string());
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeBlobs {
        writes: Mutex<Vec<(String, String, Vec<u8>)>>,
        files: Mutex<BTreeMap<String, Vec<u8>>>,
    }

    impl BlobStore for FakeBlobs {
        fn put(
            &self,
            project_id: &ProjectId,
            hash: &str,
            extension: &str,
            bytes: &[u8],
        ) -> Result<String, BlobError> {
            if extension.contains('/') {
                return Err(BlobError::Invalid("非法扩展名".into()));
            }
            let rel = format!("projects/{project_id}/assets/{hash}.{extension}");
            self.writes.lock().unwrap().push((
                hash.to_string(),
                extension.to_string(),
                bytes.to_vec(),
            ));
            self.files
                .lock()
                .unwrap()
                .insert(rel.clone(), bytes.to_vec());
            Ok(rel)
        }

        fn read(&self, rel_path: &str) -> Result<Vec<u8>, BlobError> {
            self.files
                .lock()
                .unwrap()
                .get(rel_path)
                .cloned()
                .ok_or_else(|| BlobError::NotFound(rel_path.to_string()))
        }

        fn remove(&self, rel_path: &str) -> Result<bool, BlobError> {
            Ok(self.files.lock().unwrap().remove(rel_path).is_some())
        }
    }

    #[derive(Default)]
    struct FakeEvents {
        count: Mutex<usize>,
    }

    impl crate::ports::EventSink for FakeEvents {
        fn publish(&self, _topic: EventTopic, _project_id: Option<String>) {
            *self.count.lock().unwrap() += 1;
        }
    }

    #[derive(Default)]
    struct FakeThumbs;

    impl Thumbnailer for FakeThumbs {
        fn thumb(&self, _hash: &str, bytes: &[u8], width: u32) -> Result<Thumbnail, ThumbError> {
            if bytes.starts_with(PNG) {
                Ok(Thumbnail {
                    bytes: vec![width.min(255) as u8],
                    mime: "image/jpeg",
                })
            } else {
                Err(ThumbError::Unsupported("不支持的图片格式".into()))
            }
        }
    }

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

    struct Fixture {
        svc: AssetService,
        projects: Arc<FakeProjects>,
        assets: Arc<FakeAssets>,
        blobs: Arc<FakeBlobs>,
        events: Arc<FakeEvents>,
    }

    struct NoProbe;

    impl MediaProbe for NoProbe {
        fn probe(&self, _bytes: &[u8], _kind: AssetKind, _extension: &str) -> MediaProbeOutcome {
            MediaProbeOutcome::Unsupported
        }
    }

    struct FixedProbe(MediaProbeOutcome);

    impl MediaProbe for FixedProbe {
        fn probe(&self, _bytes: &[u8], _kind: AssetKind, _extension: &str) -> MediaProbeOutcome {
            self.0.clone()
        }
    }

    fn fixture() -> Fixture {
        fixture_with_probe(Arc::new(NoProbe))
    }

    fn fixture_with_probe(probe: Arc<dyn MediaProbe>) -> Fixture {
        let projects = Arc::new(FakeProjects::default());
        let assets = Arc::new(FakeAssets::default());
        let blobs = Arc::new(FakeBlobs::default());
        let thumbs = Arc::new(FakeThumbs);
        let events = Arc::new(FakeEvents::default());
        let svc = AssetService::new(
            assets.clone(),
            projects.clone(),
            blobs.clone(),
            thumbs.clone(),
            probe,
            events.clone(),
        );
        Fixture {
            svc,
            projects,
            assets,
            blobs,
            events,
        }
    }

    fn seed_project(projects: &FakeProjects) -> ProjectId {
        let project = Project::new(ProjectId::new(), "p", "/tmp/p").unwrap();
        let id = project.id;
        ProjectRepo::insert(projects, &project).unwrap();
        id
    }

    #[test]
    fn import_new_asset_writes_blob_and_event() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let out = f.svc.import(pid, "cat.png", PNG).unwrap();
        assert!(!out.deduplicated);
        assert_eq!(out.asset.kind, sdw_domain::asset::AssetKind::Image);
        assert_eq!(out.asset.size_bytes, PNG.len() as u64);
        assert_eq!(out.asset.hash.len(), 64);
        assert!(out.asset.rel_path.ends_with(".png"));
        assert_eq!(f.blobs.writes.lock().unwrap().len(), 1);
        assert_eq!(*f.events.count.lock().unwrap(), 1);

        let file = f.svc.file(out.asset.id).unwrap();
        assert_eq!(file.bytes, PNG);
        assert_eq!(file.mime, "image/png");

        let thumb = f.svc.thumb(out.asset.id, 2).unwrap();
        assert_eq!(thumb.bytes, vec![16]);
        assert_eq!(thumb.mime, "image/jpeg");
    }

    #[test]
    fn file_for_missing_asset_or_missing_blob_is_not_found() {
        let f = fixture();
        assert!(matches!(
            f.svc.file(AssetId::new()).unwrap_err(),
            AppError::NotFound(_)
        ));

        let pid = seed_project(&f.projects);
        let out = f.svc.import(pid, "cat.png", PNG).unwrap();
        f.blobs.files.lock().unwrap().clear();
        assert!(matches!(
            f.svc.file(out.asset.id).unwrap_err(),
            AppError::NotFound(_)
        ));
    }

    #[test]
    fn trash_restore_and_purge_rules() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let out = f.svc.import(pid, "cat.png", PNG).unwrap();
        let id = out.asset.id;

        // 入库不进回收站，普通列表能看到。
        assert_eq!(f.svc.list_by_project(pid, 50, None).unwrap().items.len(), 1);

        let trashed = f.svc.trash(id).unwrap();
        assert_eq!(trashed.id, id);
        assert!(f
            .svc
            .labels(id)
            .unwrap()
            .iter()
            .any(|label| label.is_active() && label.key == "trash"));
        assert!(f
            .svc
            .list_by_project(pid, 50, None)
            .unwrap()
            .items
            .is_empty());
        assert!(f.svc.trash(id).is_err());

        // 回收站里可以彻底删除；文件一起删。
        assert!(f.svc.purge(id, false).is_err());
        let rel = out.asset.rel_path.clone();
        f.svc.purge(id, true).unwrap();
        assert!(matches!(f.svc.get(id), Err(AppError::NotFound(_))));
        assert!(f.blobs.read(&rel).is_err());

        // 恢复后可以再删。
        let out = f.svc.import(pid, "dog.png", PNG).unwrap();
        f.svc.trash(out.asset.id).unwrap();
        f.svc.restore(out.asset.id).unwrap();
        assert!(f.svc.restore(out.asset.id).is_err());
        assert_eq!(f.svc.list_by_project(pid, 50, None).unwrap().items.len(), 1);

        // 不在回收站且未打回：不能彻底删除。
        assert!(f.svc.purge(out.asset.id, true).is_err());

        // 已打回的素材可以在审阅页二次确认后彻底删除。
        let rejected = f.svc.import(pid, "bird.png", b"bird-image").unwrap();
        f.svc
            .add_label(rejected.asset.id, "review", "rejected", "user")
            .unwrap();
        f.assets
            .set_review_state(&rejected.asset.id, sdw_domain::asset::ReviewState::Rejected)
            .unwrap();
        f.svc.purge(rejected.asset.id, true).unwrap();
        assert!(matches!(
            f.svc.get(rejected.asset.id),
            Err(AppError::NotFound(_))
        ));
    }

    #[test]
    fn labels_add_list_remove_and_reject_duplicates() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let out = f.svc.import(pid, "cat.png", PNG).unwrap();

        let label = f
            .svc
            .add_label(out.asset.id, "review", "approved", "user")
            .unwrap();
        assert_eq!(label.key, "review");
        let labels = f.svc.labels(out.asset.id).unwrap();
        assert_eq!(labels.len(), 2);
        assert!(labels
            .iter()
            .any(|item| item.key == "name" && item.value == "cat.png"));

        assert!(matches!(
            f.svc
                .add_label(out.asset.id, "review", "approved", "user")
                .unwrap_err(),
            AppError::Conflict(_)
        ));

        f.svc
            .remove_label(out.asset.id, "review", "approved")
            .unwrap();
        let labels = f.svc.labels(out.asset.id).unwrap();
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].key, "name");
        assert!(f
            .svc
            .remove_label(out.asset.id, "review", "approved")
            .is_err());
    }

    #[test]
    fn system_labels_skip_empty_and_existing_values() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let out = f.svc.import(pid, "cat.png", PNG).unwrap();
        let labels = vec![
            ("origin".to_string(), "generated".to_string()),
            ("steps".to_string(), "30".to_string()),
            ("empty".to_string(), "  ".to_string()),
        ];

        assert_eq!(
            f.svc
                .add_system_labels(out.asset.id, "generation", &labels)
                .unwrap(),
            2
        );
        assert_eq!(
            f.svc
                .add_system_labels(out.asset.id, "generation", &labels)
                .unwrap(),
            0
        );
        let active = f.svc.labels(out.asset.id).unwrap();
        assert_eq!(
            active
                .iter()
                .filter(|label| label.key == "origin" && label.value == "generated")
                .count(),
            1
        );
        assert_eq!(
            active
                .iter()
                .find(|label| label.key == "steps")
                .map(|label| label.source.as_str()),
            Some("generation")
        );
        assert!(!active.iter().any(|label| label.key == "empty"));
    }

    #[test]
    fn importing_same_bytes_deduplicates() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let first = f.svc.import(pid, "cat.png", PNG).unwrap();
        let second = f.svc.import(pid, "copy.png", PNG).unwrap();
        assert!(!first.deduplicated);
        assert!(second.deduplicated);
        assert_eq!(first.asset.id, second.asset.id);
        assert_eq!(f.blobs.writes.lock().unwrap().len(), 1);
        assert_eq!(f.assets.rows.lock().unwrap().len(), 1);
        assert_eq!(*f.events.count.lock().unwrap(), 1);
    }

    #[test]
    fn versions_follow_creation_order_within_one_slot() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        let first = f.svc.import(pid, "v1.png", PNG).unwrap();
        let slot = first
            .asset
            .slot_id
            .expect("manual import starts a version slot");
        let mut second_bytes = PNG.to_vec();
        second_bytes.push(1);
        let second = f
            .svc
            .import_in_slot(pid, "v2.png", &second_bytes, Some(slot), true)
            .unwrap();

        let versions = f.svc.versions(second.asset.id).unwrap();
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[0].id, first.asset.id);
        assert_eq!(versions[1].id, second.asset.id);
        assert!(versions.iter().all(|asset| asset.slot_id == Some(slot)));
        assert!(f
            .svc
            .labels(first.asset.id)
            .unwrap()
            .iter()
            .any(|label| label.key == "superseded"
                && label.value == "true"
                && label.source == "system"));
        assert!(!f
            .svc
            .labels(second.asset.id)
            .unwrap()
            .iter()
            .any(|label| label.key == "superseded"));
    }

    #[test]
    fn same_bytes_in_different_projects_are_distinct() {
        let f = fixture();
        let p1 = seed_project(&f.projects);
        let p2 = seed_project(&f.projects);
        let a = f.svc.import(p1, "a.png", PNG).unwrap();
        let b = f.svc.import(p2, "a.png", PNG).unwrap();
        assert_ne!(a.asset.id, b.asset.id);
        assert_eq!(f.blobs.writes.lock().unwrap().len(), 2);
    }

    #[test]
    fn blank_filename_or_empty_bytes_is_rejected() {
        let f = fixture();
        let pid = seed_project(&f.projects);
        assert!(f.svc.import(pid, "  ", PNG).is_err());
        assert!(f.svc.import(pid, "a.png", b"").is_err());
        assert!(f.blobs.writes.lock().unwrap().is_empty());
    }

    #[test]
    fn missing_project_is_not_found_for_import_and_list() {
        let f = fixture();
        let pid = ProjectId::new();
        assert!(matches!(
            f.svc.import(pid, "a.png", PNG).unwrap_err(),
            AppError::NotFound(_)
        ));
        assert!(matches!(
            f.svc.list_by_project(pid, 10, None).unwrap_err(),
            AppError::NotFound(_)
        ));
    }

    #[test]
    fn hash_is_stable_and_content_addressed() {
        assert_eq!(hash_hex(b"abc"), hash_hex(b"abc"));
        assert_ne!(hash_hex(b"abc"), hash_hex(b"abd"));
        assert_eq!(hash_hex(b"abc").len(), 64);
    }

    #[test]
    fn import_records_quality_and_reason_labels() {
        let f = fixture_with_probe(Arc::new(FixedProbe(MediaProbeOutcome::Facts(
            crate::ports::MediaFacts {
                width: Some(32),
                height: Some(32),
                ..Default::default()
            },
        ))));
        let pid = seed_project(&f.projects);
        let out = f.svc.import(pid, "small.png", PNG).unwrap();
        assert_eq!(out.asset.quality, Quality::Fail);
        let labels = f.svc.labels(out.asset.id).unwrap();
        assert!(labels
            .iter()
            .any(|label| label.key == "quality" && label.value == "fail"));
        assert!(labels
            .iter()
            .any(|label| label.key == "quality_reason" && label.value == "too_small"));
    }

    #[test]
    fn import_keeps_unchecked_when_probe_unavailable() {
        let f = fixture_with_probe(Arc::new(FixedProbe(MediaProbeOutcome::Unavailable(
            "no ffprobe".into(),
        ))));
        let pid = seed_project(&f.projects);
        let out = f.svc.import(pid, "a.png", PNG).unwrap();
        assert_eq!(out.asset.quality, Quality::Unchecked);
        let labels = f.svc.labels(out.asset.id).unwrap();
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].key, "name");
    }

    #[test]
    fn quality_policy_covers_images_av_and_invalid_media() {
        let facts = |width, height, duration_ms, has_video, has_audio| {
            MediaProbeOutcome::Facts(crate::ports::MediaFacts {
                width,
                height,
                duration_ms,
                has_video,
                has_audio,
            })
        };
        // 图片：太小 fail、够大 pass、超大 warn。
        assert_eq!(
            assess_quality(
                AssetKind::Image,
                &facts(Some(16), Some(16), None, false, false)
            )
            .reason
            .as_deref(),
            Some("too_small")
        );
        assert_eq!(
            assess_quality(
                AssetKind::Image,
                &facts(Some(640), Some(360), None, false, false)
            )
            .quality,
            Quality::Pass
        );
        assert_eq!(
            assess_quality(
                AssetKind::Image,
                &facts(Some(20000), Some(20000), None, false, false)
            )
            .quality,
            Quality::Warn
        );
        // 视频：无视频流 fail、无音轨 warn、正常 pass。
        assert_eq!(
            assess_quality(
                AssetKind::Video,
                &facts(Some(640), Some(360), Some(1000), false, true)
            )
            .reason
            .as_deref(),
            Some("no_video_stream")
        );
        assert_eq!(
            assess_quality(
                AssetKind::Video,
                &facts(Some(640), Some(360), Some(1000), true, false)
            )
            .quality,
            Quality::Warn
        );
        assert_eq!(
            assess_quality(
                AssetKind::Video,
                &facts(Some(640), Some(360), Some(1000), true, true)
            )
            .quality,
            Quality::Pass
        );
        // 音频：太短 warn、正常 pass；坏文件 fail。
        assert_eq!(
            assess_quality(AssetKind::Audio, &facts(None, None, Some(50), false, true)).quality,
            Quality::Warn
        );
        assert_eq!(
            assess_quality(
                AssetKind::Audio,
                &facts(None, None, Some(5000), false, true)
            )
            .quality,
            Quality::Pass
        );
        assert_eq!(
            assess_quality(AssetKind::Audio, &MediaProbeOutcome::Invalid("bad".into())).quality,
            Quality::Fail
        );
    }
}
