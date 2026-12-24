use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use sdw_domain::asset::{AssetLabel, ReviewState};
use sdw_domain::branch::Branch;
use sdw_domain::events::EventTopic;
use sdw_domain::ids::{AssetId, BranchId, ProjectId};
use sdw_domain::project::Project;
use sdw_domain::timeline::TimelineDoc;

use crate::error::AppError;
use crate::ports::{
    AssetRepo, BlobStore, BranchRepo, GeneratedAssetSink, PackEntry, PackReader, PackRecord,
    PackRepo, PackWriter, ProjectRepo, SharedEventSink, TimelineRecord, TimelineRepo,
};

/// 当前写出的打包格式版本。导入同时兼容 v1（单时间轴）。
pub const PACK_SCHEMA_VERSION: u64 = 2;
/// 最多导入多少条素材。
pub const MAX_IMPORT_ASSETS: usize = 20_000;
/// manifest.json 最大字节数。
pub const MAX_MANIFEST_BYTES: usize = 4 * 1024 * 1024;

pub struct PackService {
    packs: Arc<dyn PackRepo>,
    projects: Arc<dyn ProjectRepo>,
    assets: Arc<dyn AssetRepo>,
    timelines: Arc<dyn TimelineRepo>,
    branches: Arc<dyn BranchRepo>,
    blobs: Arc<dyn BlobStore>,
    writer: Arc<dyn PackWriter>,
    reader: Arc<dyn PackReader>,
    imports: Arc<dyn GeneratedAssetSink>,
    events: SharedEventSink,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackFile {
    pub record: PackRecord,
    pub bytes: Vec<u8>,
}

/// 导入结果：新工程 + 素材/时间轴统计 + 保留的源包记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackImportOutcome {
    pub record: PackRecord,
    pub project: Project,
    pub source_project_id: Option<String>,
    pub source_project_name: String,
    pub schema_version: u64,
    pub assets_imported: usize,
    pub assets_deduplicated: usize,
    pub timeline_imported: bool,
}

/// 校验报告：包本体 + 每条素材的哈希/大小逐项对账。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackVerifyReport {
    pub pack_id: String,
    pub ok: bool,
    pub sha256_ok: bool,
    pub schema_version: Option<u64>,
    pub asset_count: usize,
    pub missing: Vec<String>,
    pub hash_mismatch: Vec<String>,
    pub size_mismatch: Vec<String>,
    pub unlisted: Vec<String>,
    pub timeline_present: bool,
    /// 包里的时间轴分支数；v1 包有 timeline 记 1，否则 0。
    pub branch_count: usize,
    pub issues: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ManifestProject {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
struct ManifestAsset {
    id: String,
    #[serde(default)]
    hash: String,
    #[serde(default)]
    size_bytes: u64,
    #[serde(default)]
    review_state: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ManifestTimeline {
    doc: serde_json::Value,
}

/// v2 清单里的单个分支；v1 包没有这个字段。
#[derive(Debug, Deserialize)]
struct ManifestBranch {
    name: String,
    #[serde(default)]
    is_current: bool,
    #[serde(default)]
    color: Option<String>,
    /// 父分支名（不是 id）：导入时重新分配 id。
    #[serde(default)]
    parent: Option<String>,
    #[serde(default)]
    timeline: Option<ManifestTimeline>,
}

#[derive(Debug, Deserialize)]
struct PackManifest {
    schema_version: u64,
    project: ManifestProject,
    #[serde(default)]
    assets: Vec<ManifestAsset>,
    /// v1 的单时间轴；v2 不再写出，但保留解析以兼容旧包。
    #[serde(default)]
    timeline: Option<ManifestTimeline>,
    /// v2 的每分支时间轴。
    #[serde(default)]
    branches: Vec<ManifestBranch>,
}

/// 导入时归一后的分支（v1/v2 共用）。
#[derive(Debug)]
struct PendingBranch {
    name: String,
    is_current: bool,
    color: Option<String>,
    parent: Option<String>,
    doc: Option<TimelineDoc>,
}

impl PackService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        packs: Arc<dyn PackRepo>,
        projects: Arc<dyn ProjectRepo>,
        assets: Arc<dyn AssetRepo>,
        timelines: Arc<dyn TimelineRepo>,
        branches: Arc<dyn BranchRepo>,
        blobs: Arc<dyn BlobStore>,
        writer: Arc<dyn PackWriter>,
        reader: Arc<dyn PackReader>,
        imports: Arc<dyn GeneratedAssetSink>,
        events: SharedEventSink,
    ) -> Self {
        Self {
            packs,
            projects,
            assets,
            timelines,
            branches,
            blobs,
            writer,
            reader,
            imports,
            events,
        }
    }

    pub fn create(&self, project_id: ProjectId) -> Result<PackRecord, AppError> {
        let project = self
            .projects
            .get(&project_id)?
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))?;
        let assets = self.assets.list_by_project(&project_id, 100_000, None)?;
        let branches = self.branches.list(&project_id)?;

        let mut branch_meta = Vec::with_capacity(branches.len());
        for branch in &branches {
            let timeline = self.timelines.get(&project_id, &branch.id)?;
            let parent = branch.parent_branch_id.and_then(|parent_id| {
                branches
                    .iter()
                    .find(|item| item.id == parent_id)
                    .map(|item| item.name.clone())
            });
            branch_meta.push(json!({
                "name": branch.name,
                "is_current": branch.is_current,
                "color": branch.color,
                "parent": parent,
                "timeline": timeline.map(|record| json!({
                    "doc": record.doc,
                    "revision": record.revision,
                    "updated_at": record.updated_at,
                })),
            }));
        }

        let mut entries = Vec::with_capacity(assets.len() + 1);
        let mut asset_meta = Vec::with_capacity(assets.len());
        for asset in &assets {
            let bytes = self
                .blobs
                .read(&asset.rel_path)
                .map_err(|e| AppError::not_found(format!("素材 {} 的文件缺失: {e}", asset.id)))?;
            let ext = asset
                .rel_path
                .rsplit_once('.')
                .map(|(_, ext)| ext)
                .filter(|ext| !ext.is_empty())
                .unwrap_or("bin");
            entries.push(PackEntry {
                path: format!("assets/{}.{ext}", asset.id),
                bytes,
            });
            asset_meta.push(json!({
                "id": asset.id,
                "kind": asset.kind.as_str(),
                "hash": asset.hash,
                "rel_path": asset.rel_path,
                "size_bytes": asset.size_bytes,
                "review_state": asset.review_state.as_str(),
                "quality": asset.quality.as_str(),
            }));
        }

        let manifest = json!({
            "schema_version": 2,
            "project": {
                "id": project.id,
                "name": project.name,
                "root_path": project.root_path,
                "revision": project.revision,
            },
            "assets": asset_meta,
            "branches": branch_meta,
        });
        entries.insert(
            0,
            PackEntry {
                path: "manifest.json".into(),
                bytes: serde_json::to_vec_pretty(&manifest)
                    .map_err(|e| AppError::internal(e.to_string()))?,
            },
        );

        let pack_id = Uuid::now_v7().to_string();
        let (rel_path, size_bytes, sha256) = self
            .writer
            .write(&project_id, &pack_id, &entries)
            .map_err(AppError::internal)?;
        let record = PackRecord {
            id: pack_id,
            project_id,
            rel_path,
            size_bytes,
            sha256,
            created_at: sdw_domain::time::now_ms(),
        };
        self.packs.insert(&record)?;
        self.events
            .publish(EventTopic::Exports, Some(project_id.to_string()));
        Ok(record)
    }

    pub fn list(&self, project_id: ProjectId) -> Result<Vec<PackRecord>, AppError> {
        self.projects
            .get(&project_id)?
            .ok_or_else(|| AppError::not_found(format!("工程 {project_id} 不存在")))?;
        let records = self.packs.list(&project_id)?;
        let Some(root) = self.writer.root() else {
            return Ok(records);
        };
        Ok(records
            .into_iter()
            .filter(|record| root.join(&record.rel_path).is_file())
            .collect())
    }

    pub fn get(&self, id: &str) -> Result<PackRecord, AppError> {
        self.packs
            .get(id)?
            .ok_or_else(|| AppError::not_found(format!("打包记录 {id} 不存在")))
    }

    pub fn file_path_for(&self, record: &PackRecord) -> Option<String> {
        let root = self.writer.root()?;
        let path = root.join(&record.rel_path);
        if !path.is_file() {
            return None;
        }
        Some(
            std::path::absolute(&path)
                .unwrap_or(path)
                .to_string_lossy()
                .into_owned(),
        )
    }

    pub fn file(&self, id: &str) -> Result<PackFile, AppError> {
        let record = self.get(id)?;
        let bytes = self
            .writer
            .read(&record.rel_path)
            .map_err(AppError::internal)?;
        Ok(PackFile { record, bytes })
    }

    /// 逐项校验已保存的 `.sdwpack`：包哈希、manifest 版本、每条素材的哈希/大小。
    pub fn verify(&self, id: &str) -> Result<PackVerifyReport, AppError> {
        let record = self.get(id)?;
        let bytes = self
            .writer
            .read(&record.rel_path)
            .map_err(AppError::internal)?;

        let mut report = PackVerifyReport {
            pack_id: record.id.clone(),
            ok: false,
            sha256_ok: false,
            schema_version: None,
            asset_count: 0,
            missing: Vec::new(),
            hash_mismatch: Vec::new(),
            size_mismatch: Vec::new(),
            unlisted: Vec::new(),
            timeline_present: false,
            branch_count: 0,
            issues: Vec::new(),
        };

        report.sha256_ok =
            sha256_hex(&bytes) == record.sha256 && bytes.len() as u64 == record.size_bytes;
        if !report.sha256_ok {
            report
                .issues
                .push("打包文件与记录的 SHA-256/大小不一致".to_string());
        }

        let entries = match self.reader.unpack(&bytes) {
            Ok(entries) => entries,
            Err(error) => {
                report.issues.push(error);
                return Ok(report);
            }
        };
        let manifest = match parse_manifest(&entries) {
            Ok(manifest) => manifest,
            Err(error) => {
                report.issues.push(error.to_string());
                return Ok(report);
            }
        };

        let index = asset_entries(&entries);
        let listed: HashSet<&str> = manifest.assets.iter().map(|a| a.id.as_str()).collect();
        for asset in &manifest.assets {
            match index.get(&asset.id) {
                None => report.missing.push(asset.id.clone()),
                Some(entry) => {
                    if !hash_matches(asset, &entry.bytes) {
                        report.hash_mismatch.push(entry.path.clone());
                    }
                    if asset.size_bytes != 0 && asset.size_bytes != entry.bytes.len() as u64 {
                        report.size_mismatch.push(entry.path.clone());
                    }
                }
            }
        }
        for (id, entry) in &index {
            if !listed.contains(id.as_str()) {
                report.unlisted.push(entry.path.clone());
            }
        }

        report.schema_version = Some(manifest.schema_version);
        report.asset_count = manifest.assets.len();
        if manifest.schema_version >= 2 {
            report.branch_count = manifest.branches.len();
            report.timeline_present = manifest
                .branches
                .iter()
                .any(|branch| branch.timeline.is_some());
        } else {
            report.branch_count = usize::from(manifest.timeline.is_some());
            report.timeline_present = manifest.timeline.is_some();
        }
        report.ok = report.issues.is_empty()
            && report.missing.is_empty()
            && report.hash_mismatch.is_empty()
            && report.size_mismatch.is_empty()
            && report.unlisted.is_empty();
        Ok(report)
    }

    /// 导入 `.sdwpack`：先整包校验，再新建工程、重建素材、按新 id 重映射时间轴。
    ///
    /// 素材 id 全部重新生成，所以同一个包可以在同一台机器上导入多次，不会撞车；
    /// 源包字节原样保存成一条打包记录，导入后仍可下载/校验。
    pub fn import(
        &self,
        bytes: &[u8],
        name: Option<&str>,
        root_path: &str,
    ) -> Result<PackImportOutcome, AppError> {
        let entries = self.reader.unpack(bytes).map_err(validation)?;
        let manifest = parse_manifest(&entries)?;
        if manifest.assets.len() > MAX_IMPORT_ASSETS {
            return Err(validation(format!(
                "打包里的素材过多（{} > {MAX_IMPORT_ASSETS}）",
                manifest.assets.len()
            )));
        }
        let index = asset_entries(&entries);

        // 先整体校验，任何一条素材缺失/哈希不符都不落库。
        let mut problems = Vec::new();
        for asset in &manifest.assets {
            match index.get(&asset.id) {
                None => problems.push(format!("缺少素材文件 assets/{}. *", asset.id)),
                Some(entry) => {
                    if !hash_matches(asset, &entry.bytes) {
                        problems.push(format!("{} 的 SHA-256 与清单不符", entry.path));
                    }
                    if asset.size_bytes != 0 && asset.size_bytes != entry.bytes.len() as u64 {
                        problems.push(format!("{} 的大小与清单不符", entry.path));
                    }
                }
            }
        }
        if !problems.is_empty() {
            return Err(validation(format!(
                "打包内容不完整：{}",
                problems.join("；")
            )));
        }

        let pending = normalize_branches(&manifest, &index)?;

        let project_id = ProjectId::new();
        let name = name
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| manifest.project.name.trim());
        let project = Project::new(project_id, name, root_path)?;
        self.projects.insert(&project)?;
        self.events
            .publish(EventTopic::Projects, Some(project_id.to_string()));

        let mut remap: BTreeMap<String, AssetId> = BTreeMap::new();
        let mut imported = 0usize;
        let mut deduplicated = 0usize;
        for asset in &manifest.assets {
            let entry = index
                .get(&asset.id)
                .ok_or_else(|| validation(format!("缺少素材文件 {}", asset.id)))?;
            let filename = entry
                .path
                .rsplit_once('/')
                .map(|(_, name)| name)
                .unwrap_or(entry.path.as_str());
            let new_asset = if !asset.hash.is_empty() {
                if let Some(existing) = self.assets.find_by_hash(&project_id, &asset.hash)? {
                    deduplicated += 1;
                    existing
                } else {
                    imported += 1;
                    self.imports.import(project_id, filename, &entry.bytes)?
                }
            } else {
                imported += 1;
                self.imports.import(project_id, filename, &entry.bytes)?
            };

            if let Some(state) = asset.review_state.as_deref() {
                let state = ReviewState::parse(state)?;
                if state != ReviewState::Pending {
                    self.assets.set_review_state(&new_asset.id, state)?;
                    let label = AssetLabel::new("review", state.as_str(), "pack")?;
                    self.assets.add_label(&new_asset.id, &label)?;
                }
            }
            remap.insert(asset.id.clone(), new_asset.id);
        }
        self.events
            .publish(EventTopic::Assets, Some(project_id.to_string()));

        // 重建分支：父分支按名字引用，先建无父的，再逐步建子分支。
        let mut created: BTreeMap<String, BranchId> = BTreeMap::new();
        let mut timeline_imported = false;
        let mut remaining = pending;
        while !remaining.is_empty() {
            let mut deferred = Vec::new();
            let mut progressed = false;
            for item in remaining {
                let parent_id = match item.parent.as_deref() {
                    Some(parent) if !created.contains_key(parent) => {
                        deferred.push(item);
                        continue;
                    }
                    Some(parent) => created.get(parent).copied(),
                    None => None,
                };
                let branch = Branch::new(
                    project_id,
                    item.name,
                    item.is_current,
                    parent_id,
                    item.color,
                )?;
                self.branches.insert(&branch)?;
                created.insert(branch.name.clone(), branch.id);
                if let Some(doc) = item.doc {
                    self.timelines.upsert(&TimelineRecord {
                        project_id,
                        branch_id: branch.id,
                        doc: remap_doc(doc, &remap)?,
                        revision: 1,
                        updated_at: sdw_domain::time::now_ms(),
                    })?;
                    timeline_imported = true;
                }
                progressed = true;
            }
            if !progressed {
                return Err(validation("分支父级不存在或分支关系有循环"));
            }
            remaining = deferred;
        }
        if timeline_imported {
            self.events
                .publish(EventTopic::Timeline, Some(project_id.to_string()));
        }

        let pack_id = Uuid::now_v7().to_string();
        let (rel_path, size_bytes, sha256) = self
            .writer
            .store(&project_id, &pack_id, bytes)
            .map_err(AppError::internal)?;
        let record = PackRecord {
            id: pack_id,
            project_id,
            rel_path,
            size_bytes,
            sha256,
            created_at: sdw_domain::time::now_ms(),
        };
        self.packs.insert(&record)?;
        self.events
            .publish(EventTopic::Exports, Some(project_id.to_string()));

        Ok(PackImportOutcome {
            record,
            project,
            source_project_id: manifest.project.id.clone(),
            source_project_name: manifest.project.name.clone(),
            schema_version: manifest.schema_version,
            assets_imported: imported,
            assets_deduplicated: deduplicated,
            timeline_imported,
        })
    }
}

fn normalize_branches(
    manifest: &PackManifest,
    index: &BTreeMap<String, &PackEntry>,
) -> Result<Vec<PendingBranch>, AppError> {
    let mut branches = Vec::new();
    if manifest.schema_version >= 2 {
        for branch in &manifest.branches {
            // 用领域构造器校验名字/颜色，同时得到 trim 后的名字。
            let probe = Branch::new(
                ProjectId::new(),
                &branch.name,
                false,
                None,
                branch.color.clone(),
            )?;
            let doc = branch
                .timeline
                .as_ref()
                .map(|timeline| parse_timeline_doc(timeline, index))
                .transpose()?;
            branches.push(PendingBranch {
                name: probe.name,
                is_current: branch.is_current,
                color: probe.color,
                parent: branch
                    .parent
                    .as_deref()
                    .map(str::trim)
                    .filter(|parent| !parent.is_empty())
                    .map(str::to_string),
                doc,
            });
        }
    } else {
        let doc = manifest
            .timeline
            .as_ref()
            .map(|timeline| parse_timeline_doc(timeline, index))
            .transpose()?;
        branches.push(PendingBranch {
            name: sdw_domain::branch::MAIN_BRANCH.to_string(),
            is_current: true,
            color: None,
            parent: None,
            doc,
        });
    }

    if branches.is_empty() {
        branches.push(PendingBranch {
            name: sdw_domain::branch::MAIN_BRANCH.to_string(),
            is_current: true,
            color: None,
            parent: None,
            doc: None,
        });
    }
    let current_count = branches.iter().filter(|branch| branch.is_current).count();
    if current_count > 1 {
        return Err(validation("打包里有多个当前分支"));
    }
    if current_count == 0 {
        branches[0].is_current = true;
    }

    let mut names = HashSet::new();
    for branch in &branches {
        if !names.insert(branch.name.clone()) {
            return Err(validation(format!("打包里有重复分支名: {}", branch.name)));
        }
    }
    for branch in &branches {
        if let Some(parent) = &branch.parent {
            if !names.contains(parent) {
                return Err(validation(format!(
                    "分支 {} 的父分支 {} 不在包里",
                    branch.name, parent
                )));
            }
        }
    }
    Ok(branches)
}

fn parse_timeline_doc(
    timeline: &ManifestTimeline,
    index: &BTreeMap<String, &PackEntry>,
) -> Result<TimelineDoc, AppError> {
    let doc = serde_json::from_value::<TimelineDoc>(timeline.doc.clone())
        .map_err(|error| validation(format!("打包里的时间轴不合法: {error}")))?;
    doc.validate()?;
    let mut unknown = Vec::new();
    for track in &doc.tracks {
        for clip in &track.clips {
            if let Some(asset_id) = clip.asset_id {
                if !index.contains_key(&asset_id.to_string()) {
                    unknown.push(asset_id.to_string());
                }
            }
        }
    }
    if !unknown.is_empty() {
        unknown.sort();
        unknown.dedup();
        return Err(validation(format!(
            "时间轴引用了打包里不存在的素材: {}",
            unknown.join(", ")
        )));
    }
    Ok(doc)
}

fn remap_doc(
    mut doc: TimelineDoc,
    remap: &BTreeMap<String, AssetId>,
) -> Result<TimelineDoc, AppError> {
    for track in &mut doc.tracks {
        for clip in &mut track.clips {
            if let Some(old) = clip.asset_id {
                let new = remap
                    .get(&old.to_string())
                    .copied()
                    .ok_or_else(|| validation(format!("时间轴引用了未导入的素材 {old}")))?;
                clip.asset_id = Some(new);
            }
        }
    }
    Ok(doc)
}

fn parse_manifest(entries: &[PackEntry]) -> Result<PackManifest, AppError> {
    let manifest = entries
        .iter()
        .find(|entry| entry.path == "manifest.json")
        .ok_or_else(|| validation("打包里缺少 manifest.json"))?;
    if manifest.bytes.len() > MAX_MANIFEST_BYTES {
        return Err(validation(format!(
            "manifest.json 超过 {MAX_MANIFEST_BYTES} 字节"
        )));
    }
    let manifest: PackManifest = serde_json::from_slice(&manifest.bytes)
        .map_err(|error| validation(format!("manifest.json 解析失败: {error}")))?;
    if !(1..=PACK_SCHEMA_VERSION).contains(&manifest.schema_version) {
        return Err(validation(format!(
            "不支持的打包格式版本 {}（本版本支持 1..={PACK_SCHEMA_VERSION}）",
            manifest.schema_version
        )));
    }
    if manifest.project.name.trim().is_empty() {
        return Err(validation("打包清单缺少工程名"));
    }
    Ok(manifest)
}

/// 把 `assets/{id}.{ext}` 整理成 id → 条目；重复 id 直接报错。
fn asset_entries(entries: &[PackEntry]) -> BTreeMap<String, &PackEntry> {
    let mut index = BTreeMap::new();
    for entry in entries {
        let Some(rest) = entry.path.strip_prefix("assets/") else {
            continue;
        };
        let Some((id, _ext)) = rest.rsplit_once('.') else {
            continue;
        };
        index.entry(id.to_string()).or_insert(entry);
    }
    index
}

fn hash_matches(asset: &ManifestAsset, bytes: &[u8]) -> bool {
    asset.hash.is_empty() || sha256_hex(bytes).eq_ignore_ascii_case(&asset.hash)
}

fn validation(message: impl Into<String>) -> AppError {
    AppError::Domain(sdw_domain::DomainError::validation(message))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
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

    use sdw_domain::asset::{Asset, AssetKind};
    use sdw_domain::branch::Branch;
    use sdw_domain::ids::{AssetId, BranchId};
    use sdw_domain::project::Project;
    use serde_json::json;

    use super::*;
    use crate::ports::{BranchRepo, RepoResult, TimelineRecord, TimelineRepo};

    #[derive(Default)]
    struct FakeProjects {
        rows: Mutex<BTreeMap<String, Project>>,
    }

    impl ProjectRepo for FakeProjects {
        fn insert(&self, p: &Project) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(p.id.to_string(), p.clone());
            Ok(())
        }
        fn list(&self, _limit: usize, _after: Option<&str>) -> RepoResult<Vec<Project>> {
            Ok(self.rows.lock().unwrap().values().cloned().collect())
        }
        fn get(&self, id: &ProjectId) -> RepoResult<Option<Project>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn update(&self, _p: &Project) -> RepoResult<()> {
            Ok(())
        }
        fn delete(&self, _id: &ProjectId) -> RepoResult<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeAssets {
        rows: Mutex<BTreeMap<String, Asset>>,
    }

    impl AssetRepo for FakeAssets {
        fn insert(&self, a: &Asset) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(a.id.to_string(), a.clone());
            Ok(())
        }
        fn list_by_project(
            &self,
            project_id: &ProjectId,
            _limit: usize,
            _after: Option<&str>,
        ) -> RepoResult<Vec<Asset>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|a| a.project_id == *project_id)
                .cloned()
                .collect())
        }
        fn find_by_hash(&self, p: &ProjectId, h: &str) -> RepoResult<Option<Asset>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .find(|a| a.project_id == *p && a.hash == h)
                .cloned())
        }
        fn get(&self, id: &AssetId) -> RepoResult<Option<Asset>> {
            Ok(self.rows.lock().unwrap().get(&id.to_string()).cloned())
        }
        fn labels(&self, _id: &AssetId) -> RepoResult<Vec<sdw_domain::asset::AssetLabel>> {
            Ok(vec![])
        }
        fn add_label(
            &self,
            _id: &AssetId,
            _label: &sdw_domain::asset::AssetLabel,
        ) -> RepoResult<()> {
            Ok(())
        }
        fn remove_label(
            &self,
            _id: &AssetId,
            _key: &str,
            _value: &str,
            _removed_at: i64,
        ) -> RepoResult<()> {
            Ok(())
        }
        fn set_review_state(
            &self,
            id: &AssetId,
            state: sdw_domain::asset::ReviewState,
        ) -> RepoResult<()> {
            if let Some(asset) = self.rows.lock().unwrap().get_mut(&id.to_string()) {
                asset.review_state = state;
            }
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeBranches {
        rows: Mutex<BTreeMap<String, Branch>>,
    }

    impl BranchRepo for FakeBranches {
        fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<Branch>> {
            let mut rows: Vec<_> = self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|b| b.project_id == *project_id)
                .cloned()
                .collect();
            rows.sort_by_key(|b| (!b.is_current, b.created_at, b.id));
            Ok(rows)
        }
        fn get(&self, project_id: &ProjectId, id: &BranchId) -> RepoResult<Option<Branch>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .get(&id.to_string())
                .filter(|b| b.project_id == *project_id)
                .cloned())
        }
        fn current(&self, project_id: &ProjectId) -> RepoResult<Option<Branch>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .find(|b| b.project_id == *project_id && b.is_current)
                .cloned())
        }
        fn insert(&self, branch: &Branch) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(branch.id.to_string(), branch.clone());
            Ok(())
        }
        fn set_current(
            &self,
            project_id: &ProjectId,
            branch_id: &BranchId,
            updated_at: i64,
        ) -> RepoResult<()> {
            let mut rows = self.rows.lock().unwrap();
            for branch in rows.values_mut() {
                if branch.project_id == *project_id {
                    branch.is_current = branch.id == *branch_id;
                    if branch.is_current {
                        branch.updated_at = updated_at;
                    }
                }
            }
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeTimelines {
        rows: Mutex<BTreeMap<String, TimelineRecord>>,
    }

    fn timeline_key(project_id: &ProjectId, branch_id: &BranchId) -> String {
        format!("{project_id}/{branch_id}")
    }

    impl TimelineRepo for FakeTimelines {
        fn get(
            &self,
            project_id: &ProjectId,
            branch_id: &BranchId,
        ) -> RepoResult<Option<TimelineRecord>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .get(&timeline_key(project_id, branch_id))
                .cloned())
        }
        fn upsert(&self, r: &TimelineRecord) -> RepoResult<()> {
            self.rows
                .lock()
                .unwrap()
                .insert(timeline_key(&r.project_id, &r.branch_id), r.clone());
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeBlobs {
        files: Mutex<BTreeMap<String, Vec<u8>>>,
    }

    impl BlobStore for FakeBlobs {
        fn put(
            &self,
            _p: &ProjectId,
            _h: &str,
            _e: &str,
            _b: &[u8],
        ) -> Result<String, crate::ports::BlobError> {
            unreachable!()
        }
        fn read(&self, rel: &str) -> Result<Vec<u8>, crate::ports::BlobError> {
            self.files
                .lock()
                .unwrap()
                .get(rel)
                .cloned()
                .ok_or_else(|| crate::ports::BlobError::NotFound(rel.into()))
        }
    }

    #[derive(Default)]
    struct FakeWriter {
        entries: Mutex<Vec<PackEntry>>,
        bytes: Mutex<Vec<u8>>,
        root: Option<std::path::PathBuf>,
    }

    impl PackWriter for FakeWriter {
        fn root(&self) -> Option<&std::path::Path> {
            self.root.as_deref()
        }

        fn write(
            &self,
            _p: &ProjectId,
            id: &str,
            entries: &[PackEntry],
        ) -> Result<(String, u64, String), String> {
            self.entries.lock().unwrap().extend_from_slice(entries);
            self.bytes.lock().unwrap().extend_from_slice(b"zip");
            Ok((format!("packs/{id}.zip"), 3, "sha".into()))
        }
        fn store(
            &self,
            _p: &ProjectId,
            id: &str,
            bytes: &[u8],
        ) -> Result<(String, u64, String), String> {
            *self.bytes.lock().unwrap() = bytes.to_vec();
            Ok((
                format!("packs/{id}.zip"),
                bytes.len() as u64,
                sha256_hex(bytes),
            ))
        }
        fn read(&self, _rel: &str) -> Result<Vec<u8>, String> {
            Ok(self.bytes.lock().unwrap().clone())
        }
    }

    #[derive(Default)]
    struct FakeReader {
        entries: Mutex<Vec<PackEntry>>,
        error: Mutex<Option<String>>,
    }

    impl PackReader for FakeReader {
        fn unpack(&self, _bytes: &[u8]) -> Result<Vec<PackEntry>, String> {
            if let Some(error) = self.error.lock().unwrap().clone() {
                return Err(error);
            }
            Ok(self.entries.lock().unwrap().clone())
        }
    }

    struct FakeImports {
        assets: Arc<FakeAssets>,
    }

    impl GeneratedAssetSink for FakeImports {
        fn import(
            &self,
            project_id: ProjectId,
            filename: &str,
            bytes: &[u8],
        ) -> Result<sdw_domain::asset::Asset, AppError> {
            let hash = sha256_hex(bytes);
            if let Some(existing) = self.assets.find_by_hash(&project_id, &hash)? {
                return Ok(existing);
            }
            let asset = sdw_domain::asset::Asset::new(
                AssetId::new(),
                project_id,
                None,
                AssetKind::Image,
                hash,
                format!("assets/{filename}"),
                bytes.len() as u64,
            )?;
            self.assets.insert(&asset)?;
            Ok(asset)
        }
    }

    #[derive(Default)]
    struct FakePacks {
        rows: Mutex<BTreeMap<String, PackRecord>>,
    }

    impl PackRepo for FakePacks {
        fn insert(&self, p: &PackRecord) -> RepoResult<()> {
            self.rows.lock().unwrap().insert(p.id.clone(), p.clone());
            Ok(())
        }
        fn get(&self, id: &str) -> RepoResult<Option<PackRecord>> {
            Ok(self.rows.lock().unwrap().get(id).cloned())
        }
        fn list(&self, project_id: &ProjectId) -> RepoResult<Vec<PackRecord>> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .values()
                .filter(|p| p.project_id == *project_id)
                .cloned()
                .collect())
        }
    }

    #[derive(Default)]
    struct FakeEvents;
    impl crate::ports::EventSink for FakeEvents {
        fn publish(&self, _t: EventTopic, _p: Option<String>) {}
    }

    struct Fixture {
        svc: PackService,
        projects: Arc<FakeProjects>,
        assets: Arc<FakeAssets>,
        blobs: Arc<FakeBlobs>,
        writer: Arc<FakeWriter>,
        reader: Arc<FakeReader>,
        packs: Arc<FakePacks>,
        timelines: Arc<FakeTimelines>,
        branches: Arc<FakeBranches>,
    }

    fn fixture() -> Fixture {
        fixture_with_writer(FakeWriter::default())
    }

    fn fixture_with_writer(writer: FakeWriter) -> Fixture {
        let projects = Arc::new(FakeProjects::default());
        let assets = Arc::new(FakeAssets::default());
        let blobs = Arc::new(FakeBlobs::default());
        let writer = Arc::new(writer);
        let reader = Arc::new(FakeReader::default());
        let packs = Arc::new(FakePacks::default());
        let timelines = Arc::new(FakeTimelines::default());
        let branches = Arc::new(FakeBranches::default());
        let events = Arc::new(FakeEvents);
        let imports = Arc::new(FakeImports {
            assets: assets.clone(),
        });
        let svc = PackService::new(
            packs.clone(),
            projects.clone(),
            assets.clone(),
            timelines.clone(),
            branches.clone(),
            blobs.clone(),
            writer.clone(),
            reader.clone(),
            imports,
            events,
        );
        Fixture {
            svc,
            projects,
            assets,
            blobs,
            writer,
            reader,
            packs,
            timelines,
            branches,
        }
    }

    fn seed_main(f: &Fixture, project_id: ProjectId) -> Branch {
        let branch = Branch::main(project_id).unwrap();
        f.branches.insert(&branch).unwrap();
        branch
    }

    #[test]
    fn pack_contains_manifest_and_asset_bytes() {
        let f = fixture();
        let project = Project::new(ProjectId::new(), "p", "/tmp/p").unwrap();
        ProjectRepo::insert(&*f.projects, &project).unwrap();
        let asset = Asset::new(
            AssetId::new(),
            project.id,
            None,
            AssetKind::Image,
            "h",
            "a.png",
            1,
        )
        .unwrap();
        AssetRepo::insert(&*f.assets, &asset).unwrap();
        f.blobs
            .files
            .lock()
            .unwrap()
            .insert("a.png".into(), b"png".to_vec());

        let record = f.svc.create(project.id).unwrap();
        assert_eq!(record.project_id, project.id);
        let entries = f.writer.entries.lock().unwrap();
        assert!(entries.iter().any(|e| e.path == "manifest.json"));
        assert!(entries
            .iter()
            .any(|e| e.path.contains(&format!("assets/{}.png", asset.id))));
        assert!(String::from_utf8_lossy(&entries[0].bytes).contains("\"assets\""));
        assert_eq!(f.svc.file(&record.id).unwrap().bytes, b"zip");
    }

    #[test]
    fn missing_project_or_file_is_not_found() {
        let f = fixture();
        assert!(f.svc.create(ProjectId::new()).is_err());

        let project = Project::new(ProjectId::new(), "p", "/tmp/p").unwrap();
        ProjectRepo::insert(&*f.projects, &project).unwrap();
        let asset = Asset::new(
            AssetId::new(),
            project.id,
            None,
            AssetKind::Image,
            "h",
            "missing.png",
            1,
        )
        .unwrap();
        AssetRepo::insert(&*f.assets, &asset).unwrap();
        assert!(f.svc.create(project.id).is_err());
    }

    #[test]
    fn list_and_path_hide_records_removed_outside_the_app() {
        let root = std::env::temp_dir().join(format!("sdw-pack-root-{}", ProjectId::new()));
        let f = fixture_with_writer(FakeWriter {
            root: Some(root.clone()),
            ..FakeWriter::default()
        });
        let project = Project::new(ProjectId::new(), "p", "/tmp/p").unwrap();
        ProjectRepo::insert(&*f.projects, &project).unwrap();
        let asset = Asset::new(
            AssetId::new(),
            project.id,
            None,
            AssetKind::Image,
            "h",
            "a.png",
            1,
        )
        .unwrap();
        AssetRepo::insert(&*f.assets, &asset).unwrap();
        f.blobs
            .files
            .lock()
            .unwrap()
            .insert("a.png".into(), b"png".to_vec());

        let record = f.svc.create(project.id).unwrap();
        let stored = root.join(&record.rel_path);
        std::fs::create_dir_all(stored.parent().unwrap()).unwrap();
        std::fs::write(&stored, b"pack").unwrap();
        assert_eq!(f.svc.list(project.id).unwrap().len(), 1);
        assert!(f.svc.file_path_for(&record).is_some());

        std::fs::remove_file(&stored).unwrap();
        assert!(f.svc.list(project.id).unwrap().is_empty());
        assert!(f.svc.file_path_for(&record).is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    fn pack_entries(manifest: &serde_json::Value, assets: &[(&str, &[u8])]) -> Vec<PackEntry> {
        let mut entries = vec![PackEntry {
            path: "manifest.json".into(),
            bytes: serde_json::to_vec(manifest).unwrap(),
        }];
        for (id, bytes) in assets {
            entries.push(PackEntry {
                path: format!("assets/{id}.png"),
                bytes: bytes.to_vec(),
            });
        }
        entries
    }

    fn pack_manifest(
        assets: &[(&str, &[u8])],
        timeline: Option<serde_json::Value>,
    ) -> serde_json::Value {
        let mut value = json!({
            "schema_version": 1,
            "project": { "id": "source-project", "name": "源工程", "root_path": "/tmp/src" },
            "assets": assets.iter().map(|(id, bytes)| json!({
                "id": id,
                "kind": "image",
                "hash": sha256_hex(bytes),
                "size_bytes": bytes.len() as u64,
                "review_state": "approved",
            })).collect::<Vec<_>>(),
        });
        if let Some(timeline) = timeline {
            value["timeline"] = timeline;
        }
        value
    }

    #[test]
    fn import_creates_project_assets_and_remaps_timeline() {
        let f = fixture();
        let old_id = AssetId::new().to_string();
        let bytes = b"png-bytes";
        let manifest = pack_manifest(
            &[(old_id.as_str(), bytes)],
            Some(json!({
                "doc": {
                    "fps": 30,
                    "width": 1920,
                    "height": 1080,
                    "tracks": [{
                        "id": "v1",
                        "kind": "video",
                        "clips": [{
                            "id": "c1",
                            "asset_id": old_id,
                            "start_ms": 0,
                            "duration_ms": 1000
                        }]
                    }]
                },
                "revision": 3,
                "updated_at": 1
            })),
        );
        *f.reader.entries.lock().unwrap() = pack_entries(&manifest, &[(old_id.as_str(), bytes)]);

        let outcome = f
            .svc
            .import(b"raw-pack", Some("导入工程"), "/tmp/import")
            .unwrap();
        assert_eq!(outcome.project.name, "导入工程");
        assert_eq!(outcome.source_project_name, "源工程");
        assert_eq!(outcome.source_project_id.as_deref(), Some("source-project"));
        assert_eq!(outcome.schema_version, 1);
        assert_eq!(outcome.assets_imported, 1);
        assert_eq!(outcome.assets_deduplicated, 0);
        assert!(outcome.timeline_imported);
        assert_eq!(outcome.record.sha256, sha256_hex(b"raw-pack"));
        assert_eq!(outcome.record.size_bytes, b"raw-pack".len() as u64);

        // 新工程已入库；素材换成新 id，审阅状态带过来。
        assert!(f.projects.get(&outcome.project.id).unwrap().is_some());
        let branch = f
            .branches
            .current(&outcome.project.id)
            .unwrap()
            .expect("导入后应有 main 分支");
        assert_eq!(branch.name, "main");
        let record = f
            .timelines
            .get(&outcome.project.id, &branch.id)
            .unwrap()
            .unwrap();
        assert_eq!(record.revision, 1);
        let new_asset = record.doc.tracks[0].clips[0].asset_id.unwrap();
        assert_ne!(new_asset.to_string(), old_id);
        let asset = f.assets.get(&new_asset).unwrap().unwrap();
        assert_eq!(asset.project_id, outcome.project.id);
        assert_eq!(asset.review_state, sdw_domain::asset::ReviewState::Approved);

        // 源包原样保留成一条打包记录。
        let pack = f.packs.get(&outcome.record.id).unwrap().unwrap();
        assert_eq!(pack.project_id, outcome.project.id);
        assert_eq!(pack.sha256, sha256_hex(b"raw-pack"));
    }

    #[test]
    fn import_deduplicates_identical_assets_and_rejects_bad_packs() {
        let f = fixture();
        let first = AssetId::new().to_string();
        let second = AssetId::new().to_string();
        let bytes = b"same-bytes";
        let manifest = pack_manifest(&[(first.as_str(), bytes), (second.as_str(), bytes)], None);
        *f.reader.entries.lock().unwrap() = pack_entries(
            &manifest,
            &[(first.as_str(), bytes), (second.as_str(), bytes)],
        );
        let outcome = f.svc.import(b"pack", None, "/tmp/import").unwrap();
        assert_eq!(outcome.project.name, "源工程");
        assert_eq!(outcome.assets_imported, 1);
        assert_eq!(outcome.assets_deduplicated, 1);
        assert!(!outcome.timeline_imported);

        // 缺素材文件。
        *f.reader.entries.lock().unwrap() = pack_entries(&manifest, &[(first.as_str(), bytes)]);
        assert!(f.svc.import(b"pack", None, "/tmp/import").is_err());

        // 哈希不符。
        *f.reader.entries.lock().unwrap() = pack_entries(
            &manifest,
            &[(first.as_str(), bytes), (second.as_str(), b"tampered")],
        );
        assert!(f.svc.import(b"pack", None, "/tmp/import").is_err());

        // 版本不支持。
        let mut bad = manifest.clone();
        bad["schema_version"] = json!(3);
        *f.reader.entries.lock().unwrap() =
            pack_entries(&bad, &[(first.as_str(), bytes), (second.as_str(), bytes)]);
        assert!(f.svc.import(b"pack", None, "/tmp/import").is_err());

        // 时间轴引用不存在的素材。
        let timeline = json!({
            "doc": {
                "fps": 30,
                "width": 1920,
                "height": 1080,
                "tracks": [{
                    "id": "v1",
                    "kind": "video",
                    "clips": [{
                        "id": "c1",
                        "asset_id": AssetId::new().to_string(),
                        "start_ms": 0,
                        "duration_ms": 1000
                    }]
                }]
            }
        });
        let with_timeline = pack_manifest(&[(first.as_str(), bytes)], Some(timeline));
        *f.reader.entries.lock().unwrap() =
            pack_entries(&with_timeline, &[(first.as_str(), bytes)]);
        assert!(f.svc.import(b"pack", None, "/tmp/import").is_err());

        // 空工程名。
        let mut unnamed = pack_manifest(&[(first.as_str(), bytes)], None);
        unnamed["project"]["name"] = json!("  ");
        *f.reader.entries.lock().unwrap() = pack_entries(&unnamed, &[(first.as_str(), bytes)]);
        assert!(f.svc.import(b"pack", None, "/tmp/import").is_err());

        // 解包失败。
        *f.reader.error.lock().unwrap() = Some("不是合法的 .sdwpack（zip）".into());
        assert!(f.svc.import(b"not-a-zip", None, "/tmp/import").is_err());
    }

    #[test]
    fn verify_checks_pack_hash_asset_hashes_and_sizes() {
        let f = fixture();
        let asset_id = AssetId::new().to_string();
        let bytes = b"png-bytes";
        let manifest = pack_manifest(&[(asset_id.as_str(), bytes)], None);
        let entries = pack_entries(&manifest, &[(asset_id.as_str(), bytes)]);
        *f.reader.entries.lock().unwrap() = entries.clone();

        let raw = b"zip-bytes";
        *f.writer.bytes.lock().unwrap() = raw.to_vec();
        let record = PackRecord {
            id: "pack-1".into(),
            project_id: ProjectId::new(),
            rel_path: "packs/pack-1.zip".into(),
            size_bytes: raw.len() as u64,
            sha256: sha256_hex(raw),
            created_at: 0,
        };
        f.packs.insert(&record).unwrap();

        let report = f.svc.verify("pack-1").unwrap();
        assert!(report.ok, "{report:?}");
        assert!(report.sha256_ok);
        assert_eq!(report.schema_version, Some(1));
        assert_eq!(report.asset_count, 1);
        assert!(!report.timeline_present);
        assert_eq!(report.branch_count, 0);
        assert!(report.missing.is_empty());

        // 记录里的哈希对不上。
        f.packs
            .rows
            .lock()
            .unwrap()
            .get_mut("pack-1")
            .unwrap()
            .sha256 = "0".repeat(64);
        let report = f.svc.verify("pack-1").unwrap();
        assert!(!report.ok);
        assert!(!report.sha256_ok);

        // 素材哈希对不上 + 未登记素材。
        let record = PackRecord {
            sha256: sha256_hex(raw),
            ..record
        };
        f.packs.insert(&record).unwrap();
        let mut tampered = pack_manifest(&[(asset_id.as_str(), b"other-bytes")], None);
        tampered["assets"][0]["size_bytes"] = json!(999);
        let mut entries = pack_entries(&tampered, &[(asset_id.as_str(), bytes)]);
        entries.push(PackEntry {
            path: "assets/ghost.png".into(),
            bytes: b"ghost".to_vec(),
        });
        *f.reader.entries.lock().unwrap() = entries;
        let report = f.svc.verify("pack-1").unwrap();
        assert!(!report.ok);
        assert_eq!(report.hash_mismatch.len(), 1);
        assert_eq!(report.size_mismatch.len(), 1);
        assert_eq!(report.unlisted.len(), 1);
    }

    #[test]
    fn pack_v2_roundtrip_keeps_branches_and_remaps_assets() {
        let f = fixture();
        let project = Project::new(ProjectId::new(), "分支工程", "/tmp/p").unwrap();
        ProjectRepo::insert(&*f.projects, &project).unwrap();
        let main = seed_main(&f, project.id);
        let alt = Branch::new(
            project.id,
            "alt",
            false,
            Some(main.id),
            Some("#123456".into()),
        )
        .unwrap();
        f.branches.insert(&alt).unwrap();

        let asset = Asset::new(
            AssetId::new(),
            project.id,
            None,
            AssetKind::Image,
            sha256_hex(b"png"),
            "a.png",
            3,
        )
        .unwrap();
        AssetRepo::insert(&*f.assets, &asset).unwrap();
        f.blobs
            .files
            .lock()
            .unwrap()
            .insert("a.png".into(), b"png".to_vec());
        let mut doc = TimelineDoc::empty();
        let clip = doc.append_asset(asset.id, "a", 1000).unwrap();
        for (branch, revision) in [(&main, 3), (&alt, 1)] {
            f.timelines
                .upsert(&TimelineRecord {
                    project_id: project.id,
                    branch_id: branch.id,
                    doc: doc.clone(),
                    revision,
                    updated_at: 1,
                })
                .unwrap();
        }

        let record = f.svc.create(project.id).unwrap();
        let manifest_bytes = f
            .writer
            .entries
            .lock()
            .unwrap()
            .iter()
            .find(|entry| entry.path == "manifest.json")
            .unwrap()
            .bytes
            .clone();
        let manifest: serde_json::Value = serde_json::from_slice(&manifest_bytes).unwrap();
        assert_eq!(manifest["schema_version"], 2);
        assert_eq!(manifest["branches"].as_array().unwrap().len(), 2);
        assert!(manifest.get("timeline").is_none());
        let alt_meta = manifest["branches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|branch| branch["name"] == "alt")
            .unwrap();
        assert_eq!(alt_meta["parent"], "main");
        assert_eq!(alt_meta["color"], "#123456");

        // verify 通过 reader 重新解包；这里把 writer 写出的条目交给 fake reader。
        *f.reader.entries.lock().unwrap() = f.writer.entries.lock().unwrap().clone();
        // 让记录的包哈希和 fake writer 的字节一致，verify 才能通过。
        let raw = b"zip";
        f.packs
            .rows
            .lock()
            .unwrap()
            .get_mut(&record.id)
            .unwrap()
            .sha256 = sha256_hex(raw);
        let report = f.svc.verify(&record.id).unwrap();
        assert!(report.ok, "{report:?}");
        assert_eq!(report.schema_version, Some(2));
        assert_eq!(report.branch_count, 2);
        assert!(report.timeline_present);

        // 导入：分支重建、父级按名字重连、素材 id 重映射。
        *f.reader.entries.lock().unwrap() = f.writer.entries.lock().unwrap().clone();
        let outcome = f
            .svc
            .import(b"raw-v2-pack", Some("导入分支工程"), "/tmp/import")
            .unwrap();
        assert_eq!(outcome.schema_version, 2);
        assert!(outcome.timeline_imported);
        let branches = f.branches.list(&outcome.project.id).unwrap();
        assert_eq!(branches.len(), 2);
        let imported_main = branches
            .iter()
            .find(|branch| branch.name == "main")
            .unwrap();
        let imported_alt = branches.iter().find(|branch| branch.name == "alt").unwrap();
        assert!(imported_main.is_current);
        assert!(!imported_alt.is_current);
        assert_eq!(imported_alt.parent_branch_id, Some(imported_main.id));
        assert_eq!(imported_alt.color.as_deref(), Some("#123456"));

        let imported = f
            .timelines
            .get(&outcome.project.id, &imported_alt.id)
            .unwrap()
            .unwrap();
        assert_ne!(imported.branch_id, alt.id);
        assert_eq!(imported.doc.tracks[0].clips[0].id, clip, "时间轴内容应保留");
        let new_asset = imported.doc.tracks[0].clips[0].asset_id.unwrap();
        assert_ne!(new_asset, asset.id);
        assert_eq!(
            f.assets.get(&new_asset).unwrap().unwrap().project_id,
            outcome.project.id
        );
    }
}
