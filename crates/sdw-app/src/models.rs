//! 本地模型清单：列出、体检、计划、安装（联网或离线导入）。
//!
//! 应用层只依赖端口 `ModelFetcher`，不直接发 HTTP；文件写入一律先落 `.part`，
//! 校验通过才改名。任何失败都不会覆盖已有的目标文件。

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use sdw_domain::models::{download_urls, Mirror, ModelFile, ModelManifest};

use crate::error::AppError;

/// 编译期兜底清单：安装目录里缺少 `config/models.lock.yaml` 时仍能列清单。
pub const EMBEDDED_MANIFEST: &str = include_str!("../../../config/models.lock.yaml");

/// 校验记录文件名，放在模型根目录（点开头，不会被 ComfyUI 当模型加载）。
const VERIFIED_FILE: &str = ".sdw-models-verified.json";

/// 下载端口：把 `url` 写到 `dest`（`.part`），返回实际字节数。
#[async_trait::async_trait]
pub trait ModelFetcher: Send + Sync {
    async fn fetch(&self, url: &str, dest: &Path, expected_size: u64) -> Result<u64, String>;
}

/// 清单里一项的静态信息 + 本地状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelItem {
    pub id: String,
    pub title: String,
    pub target: String,
    pub size_bytes: u64,
    pub presets: Vec<String>,
    pub license: String,
    /// 清单期望的 sha256；为空表示官方未公布。
    pub sha256: String,
    pub installed: bool,
    /// 已安装且校验通过。sha 为空时只代表体积正确。
    pub verified: bool,
    pub installed_bytes: u64,
    /// missing / partial / broken / installed / verified
    pub state: String,
}

/// 按用户能理解的功能给本地模型分组。
///
/// 清单里的量化档和辅助权重（文本编码器、VAE、LoRA）仍归到对应主能力下，
/// 避免把同一套视频能力拆成多个零散分组。
pub fn functional_group(id: &str) -> (&'static str, &'static str) {
    if id.starts_with("unlimited-svg") {
        ("svg", "位图转矢量")
    } else if id.starts_with("clipseg") || id.starts_with("sam3") {
        ("segment", "抠图与分割")
    } else if id.starts_with("whisper") {
        ("asr", "语音识别")
    } else if id.starts_with("qwen3vl") {
        ("vlm", "本地视觉理解")
    } else if id.starts_with("face-") || id.starts_with("hand-") || id == "sd15-emaonly" {
        ("repair", "素材修复")
    } else if id.starts_with("h3-image") || id.starts_with("sd35") {
        ("image", "图像生成")
    } else if id.starts_with("h3") {
        ("video", "视频生成")
    } else {
        ("other", "其他模型")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPlan {
    pub root: String,
    pub preset: String,
    pub total_bytes: u64,
    pub download_bytes: u64,
    pub installed: Vec<ModelItem>,
    pub download: Vec<ModelItem>,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelStatusItem {
    pub id: String,
    pub title: String,
    pub target: String,
    pub size_bytes: u64,
    pub installed_bytes: u64,
    pub installed: bool,
    pub size_ok: bool,
    pub sha256: String,
    pub measured_sha256: String,
    pub sha_ok: bool,
    pub verified: bool,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelStatus {
    pub root: String,
    pub items: Vec<ModelStatusItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyItem {
    pub id: String,
    pub target: String,
    pub installed: bool,
    pub size_ok: bool,
    pub sha256: String,
    pub measured_sha256: String,
    pub sha_ok: bool,
    pub verified: bool,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerifyReport {
    pub root: String,
    pub items: Vec<VerifyItem>,
}

#[derive(Debug, Clone, Default)]
pub struct InstallRequest {
    pub preset: String,
    pub ids: Vec<String>,
    /// 离线导入：本地已有文件的路径；只能配一个模型。
    pub file: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallItem {
    pub id: String,
    pub target: String,
    /// installed / already_installed / failed
    pub status: String,
    pub source: String,
    pub bytes: u64,
    pub sha256: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallReport {
    pub root: String,
    pub items: Vec<InstallItem>,
    pub ok_count: usize,
    pub failed_count: usize,
}

impl InstallReport {
    pub fn ok(&self) -> bool {
        self.failed_count == 0
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct VerifiedCache {
    #[serde(default = "cache_version")]
    version: u32,
    #[serde(default)]
    files: BTreeMap<String, VerifiedEntry>,
}

fn cache_version() -> u32 {
    1
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct VerifiedEntry {
    target: String,
    size_bytes: u64,
    sha256: String,
    verified_at_ms: i64,
}

pub struct ModelService {
    manifest: ModelManifest,
    root: PathBuf,
    mirror: Mirror,
    fetcher: Option<Arc<dyn ModelFetcher>>,
}

impl ModelService {
    pub fn new(manifest: ModelManifest, root: PathBuf) -> Self {
        Self {
            manifest,
            root,
            mirror: Mirror::ModelScope,
            fetcher: None,
        }
    }

    pub fn with_mirror(mut self, mirror: Mirror) -> Self {
        self.mirror = mirror;
        self
    }

    pub fn with_fetcher(mut self, fetcher: Arc<dyn ModelFetcher>) -> Self {
        self.fetcher = Some(fetcher);
        self
    }

    pub fn manifest(&self) -> &ModelManifest {
        &self.manifest
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn select(&self, preset: &str) -> Result<Vec<ModelFile>, AppError> {
        let selected = self.manifest.select(preset);
        if selected.is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!("没有匹配的模型（preset={preset}）"),
            )));
        }
        Ok(selected)
    }

    fn model_by_id(&self, ids: &[String]) -> Result<Vec<ModelFile>, AppError> {
        let mut selected = Vec::with_capacity(ids.len());
        for id in ids {
            let model = self.manifest.find(id).ok_or_else(|| {
                AppError::Domain(sdw_domain::DomainError::validation(format!(
                    "未知模型 id：{id}"
                )))
            })?;
            if !selected.iter().any(|item: &ModelFile| item.id == model.id) {
                selected.push(model.clone());
            }
        }
        Ok(selected)
    }

    /// 只读清单与本地状态；`preset` 为空表示全部。
    pub fn list(&self, preset: Option<&str>) -> Result<Vec<ModelItem>, AppError> {
        let selected = match preset {
            Some(value) => self.select(value)?,
            None => self.manifest.models.clone(),
        };
        let cache = load_cache(&self.root);
        Ok(selected
            .iter()
            .map(|model| self.item(model, &cache))
            .collect())
    }

    /// 需要下载的 / 已安装的；不落盘。
    pub fn plan(&self, preset: &str) -> Result<ModelPlan, AppError> {
        let selected = self.select(preset)?;
        let cache = load_cache(&self.root);
        let items: Vec<ModelItem> = selected
            .iter()
            .map(|model| self.item(model, &cache))
            .collect();
        let installed: Vec<ModelItem> = items
            .iter()
            .filter(|item| item.installed)
            .cloned()
            .collect();
        let download: Vec<ModelItem> = items
            .iter()
            .filter(|item| !item.installed)
            .cloned()
            .collect();
        let download_bytes = download
            .iter()
            .map(|item| {
                let part = part_path(&self.root.join(&item.target));
                let have = std::fs::metadata(&part)
                    .map(|meta| meta.len())
                    .unwrap_or(0)
                    .min(item.size_bytes);
                item.size_bytes - have
            })
            .sum();
        Ok(ModelPlan {
            root: self.root.to_string_lossy().into_owned(),
            preset: preset.to_string(),
            total_bytes: items.iter().map(|item| item.size_bytes).sum(),
            download_bytes,
            installed,
            missing: download.iter().map(|item| item.id.clone()).collect(),
            download,
        })
    }

    /// 逐项体检（含实际 sha256）；只读，不写缓存。
    pub fn status(&self) -> Result<ModelStatus, AppError> {
        let mut items = Vec::with_capacity(self.manifest.models.len());
        for model in &self.manifest.models {
            let target = self.root.join(&model.target);
            let metadata = std::fs::metadata(&target).ok();
            let installed_bytes = metadata.as_ref().map(|meta| meta.len()).unwrap_or(0);
            let installed = installed_bytes == model.size_bytes && metadata.is_some();
            let size_ok = installed;
            let mut measured = String::new();
            let mut sha_ok = false;
            if installed {
                measured = sha256_file(&target)?;
                if model.sha256.trim().is_empty() {
                    sha_ok = true;
                } else {
                    sha_ok = measured.eq_ignore_ascii_case(model.sha256.trim());
                }
            }
            let verified = installed && size_ok && sha_ok;
            items.push(ModelStatusItem {
                id: model.id.clone(),
                title: model.title.clone(),
                target: model.target.clone(),
                size_bytes: model.size_bytes,
                installed_bytes,
                installed,
                size_ok,
                sha256: model.sha256.clone(),
                measured_sha256: measured,
                sha_ok,
                verified,
                state: state_name(installed, size_ok, sha_ok),
            });
        }
        Ok(ModelStatus {
            root: self.root.to_string_lossy().into_owned(),
            items,
        })
    }

    /// 只校验已安装文件；`id` 为空时校验全部。
    pub fn verify(&self, id: Option<&str>) -> Result<VerifyReport, AppError> {
        let models: Vec<ModelFile> = match id {
            Some(id) => vec![self
                .manifest
                .find(id)
                .ok_or_else(|| {
                    AppError::Domain(sdw_domain::DomainError::validation(format!(
                        "未知模型 id：{id}"
                    )))
                })?
                .clone()],
            None => self.manifest.models.clone(),
        };
        let mut items = Vec::with_capacity(models.len());
        for model in models {
            let target = self.root.join(&model.target);
            let metadata = std::fs::metadata(&target).ok();
            let installed_bytes = metadata.as_ref().map(|meta| meta.len()).unwrap_or(0);
            let size_ok = metadata.is_some() && installed_bytes == model.size_bytes;
            let installed = metadata.is_some();
            let mut measured = String::new();
            let mut sha_ok = false;
            let mut note = String::new();
            if !installed {
                note = "未安装".into();
            } else if !size_ok {
                note = format!("大小不符：{} != {}", installed_bytes, model.size_bytes);
            } else {
                measured = sha256_file(&target)?;
                if model.sha256.trim().is_empty() {
                    sha_ok = true;
                    note = "清单未提供 sha256，按体积校验；实测哈希已打印".into();
                } else {
                    sha_ok = measured.eq_ignore_ascii_case(model.sha256.trim());
                    if !sha_ok {
                        note = "sha256 不匹配".into();
                    }
                }
            }
            let verified = installed && size_ok && sha_ok;
            items.push(VerifyItem {
                id: model.id.clone(),
                target: model.target.clone(),
                installed,
                size_ok,
                sha256: model.sha256.clone(),
                measured_sha256: measured,
                sha_ok,
                verified,
                note,
            });
        }
        Ok(VerifyReport {
            root: self.root.to_string_lossy().into_owned(),
            items,
        })
    }

    /// 安装一个或多个模型；单个失败不阻断其它模型，最终汇总。
    pub async fn install(&self, request: InstallRequest) -> Result<InstallReport, AppError> {
        let selected = if !request.ids.is_empty() {
            self.model_by_id(&request.ids)?
        } else {
            self.select(if request.preset.trim().is_empty() {
                "all"
            } else {
                &request.preset
            })?
        };
        if request.file.is_some() && selected.len() != 1 {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "--file 只能配合一个模型（--id 或只命中一个的 --preset）",
            )));
        }
        std::fs::create_dir_all(&self.root).map_err(|error| {
            AppError::internal(format!(
                "创建模型目录 {} 失败：{error}",
                self.root.display()
            ))
        })?;
        let mut items = Vec::with_capacity(selected.len());
        for model in selected {
            items.push(
                match self.install_one(&model, request.file.as_deref()).await {
                    Ok(item) => item,
                    Err(error) => InstallItem {
                        id: model.id.clone(),
                        target: model.target.clone(),
                        status: "failed".into(),
                        source: String::new(),
                        bytes: 0,
                        sha256: String::new(),
                        note: error.to_string(),
                    },
                },
            );
        }
        let failed_count = items.iter().filter(|item| item.status == "failed").count();
        Ok(InstallReport {
            root: self.root.to_string_lossy().into_owned(),
            ok_count: items.len() - failed_count,
            failed_count,
            items,
        })
    }

    async fn install_one(
        &self,
        model: &ModelFile,
        file: Option<&Path>,
    ) -> Result<InstallItem, AppError> {
        let target = self.root.join(&model.target);
        let part = part_path(&target);

        // 已有目标文件：绝不覆盖。
        if target.exists() {
            let size = std::fs::metadata(&target)
                .map(|meta| meta.len())
                .unwrap_or(0);
            if size != model.size_bytes {
                return Err(AppError::conflict(format!(
                    "{} 已存在但大小不符（{} != {}），拒绝覆盖；请先手动确认/删除",
                    target.display(),
                    size,
                    model.size_bytes
                )));
            }
            if model.sha256.trim().is_empty() {
                return Ok(already_installed(model, size, "体积与清单一致"));
            }
            if let Some(entry) = load_cache(&self.root).files.get(&model.id) {
                if entry.target == model.target
                    && entry.size_bytes == size
                    && entry.sha256.eq_ignore_ascii_case(model.sha256.trim())
                {
                    return Ok(already_installed(model, size, "校验记录一致"));
                }
            }
            let measured = sha256_file(&target)?;
            if !measured.eq_ignore_ascii_case(model.sha256.trim()) {
                return Err(AppError::conflict(format!(
                    "{} 已存在但 sha256 不匹配，拒绝覆盖",
                    target.display()
                )));
            }
            remember(&self.root, model, &measured);
            return Ok(already_installed(model, size, "已重新校验通过"));
        }

        ensure_parent(&target)?;
        if let Some(source) = file {
            return self.import_file(model, source, &target, &part);
        }

        let fetcher = self
            .fetcher
            .as_ref()
            .ok_or_else(|| AppError::internal("没有配置模型下载器；离线导入请用 --file"))?;
        let urls = download_urls(model, self.mirror);
        if urls.is_empty() {
            return Err(AppError::internal(format!("{} 没有可用下载来源", model.id)));
        }
        let mut last_error = String::new();
        for url in urls {
            // 上一次尝试留下的 .part 可以续传；体积超了先清掉。
            if std::fs::metadata(&part)
                .map(|meta| meta.len() > model.size_bytes)
                .unwrap_or(false)
            {
                let _ = std::fs::remove_file(&part);
            }
            match fetcher.fetch(&url, &part, model.size_bytes).await {
                Ok(_) => {
                    let measured = match verify_part(model, &part) {
                        Ok(measured) => measured,
                        Err(error) => {
                            // 内容不对，留着 .part 续传也没意义。
                            let _ = std::fs::remove_file(&part);
                            last_error = error.to_string();
                            continue;
                        }
                    };
                    let size = std::fs::metadata(&part)
                        .map(|meta| meta.len())
                        .unwrap_or(model.size_bytes);
                    std::fs::rename(&part, &target).map_err(|error| {
                        AppError::internal(format!(
                            "改名 {} -> {} 失败：{error}",
                            part.display(),
                            target.display()
                        ))
                    })?;
                    remember(&self.root, model, &measured);
                    return Ok(InstallItem {
                        id: model.id.clone(),
                        target: model.target.clone(),
                        status: "installed".into(),
                        source: url,
                        bytes: size,
                        sha256: measured,
                        note: if model.sha256.trim().is_empty() {
                            "清单未提供 sha256，已记录实测值".into()
                        } else {
                            String::new()
                        },
                    });
                }
                Err(error) => last_error = error,
            }
        }
        Err(AppError::internal(format!(
            "{} 所有来源都失败：{last_error}",
            model.id
        )))
    }

    fn import_file(
        &self,
        model: &ModelFile,
        source: &Path,
        target: &Path,
        part: &Path,
    ) -> Result<InstallItem, AppError> {
        let metadata = std::fs::metadata(source).map_err(|error| {
            AppError::Domain(sdw_domain::DomainError::validation(format!(
                "读取离线文件 {} 失败：{error}",
                source.display()
            )))
        })?;
        if !metadata.is_file() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!("离线导入必须是文件：{}", source.display()),
            )));
        }
        if metadata.len() != model.size_bytes {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!(
                    "离线文件大小不符：{} != {}（{}）",
                    metadata.len(),
                    model.size_bytes,
                    source.display()
                ),
            )));
        }
        if source == target {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "离线文件不能就是目标文件",
            )));
        }
        let mut input = std::fs::File::open(source).map_err(|error| {
            AppError::internal(format!("打开 {} 失败：{error}", source.display()))
        })?;
        let mut output = std::fs::File::create(part).map_err(|error| {
            AppError::internal(format!("创建 {} 失败：{error}", part.display()))
        })?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 1024 * 1024];
        let mut written: u64 = 0;
        loop {
            let read = input
                .read(&mut buffer)
                .map_err(|error| AppError::internal(format!("读取离线文件失败：{error}")))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            output
                .write_all(&buffer[..read])
                .map_err(|error| AppError::internal(format!("写入 .part 失败：{error}")))?;
            written += read as u64;
        }
        output
            .flush()
            .map_err(|error| AppError::internal(format!("刷新 .part 失败：{error}")))?;
        drop(output);

        let measured = format!("{:x}", hasher.finalize());
        if written != model.size_bytes {
            let _ = std::fs::remove_file(part);
            return Err(AppError::internal(format!(
                "离线导入写入字节数不符：{written} != {}",
                model.size_bytes
            )));
        }
        if !model.sha256.trim().is_empty() && !measured.eq_ignore_ascii_case(model.sha256.trim()) {
            let _ = std::fs::remove_file(part);
            return Err(AppError::internal(format!(
                "离线文件 sha256 不匹配：{measured} != {}",
                model.sha256.trim()
            )));
        }
        std::fs::rename(part, target).map_err(|error| {
            AppError::internal(format!(
                "改名 {} -> {} 失败：{error}",
                part.display(),
                target.display()
            ))
        })?;
        remember(&self.root, model, &measured);
        Ok(InstallItem {
            id: model.id.clone(),
            target: model.target.clone(),
            status: "installed".into(),
            source: format!("file:{}", source.display()),
            bytes: written,
            sha256: measured,
            note: if model.sha256.trim().is_empty() {
                "离线导入；清单未提供 sha256，已记录实测值".into()
            } else {
                "离线导入；sha256 校验通过".into()
            },
        })
    }

    fn item(&self, model: &ModelFile, cache: &VerifiedCache) -> ModelItem {
        let target = self.root.join(&model.target);
        let metadata = std::fs::metadata(&target).ok();
        let installed_bytes = metadata.as_ref().map(|meta| meta.len()).unwrap_or(0);
        let installed = metadata.is_some() && installed_bytes == model.size_bytes;
        let part_bytes = std::fs::metadata(part_path(&target))
            .map(|meta| meta.len())
            .unwrap_or(0);
        let verified = installed && verified_cheap(model, &cache, metadata.as_ref());
        let state = if installed {
            if verified {
                "verified"
            } else {
                "installed"
            }
        } else if part_bytes > 0 {
            "partial"
        } else if metadata.is_some() {
            "broken"
        } else {
            "missing"
        };
        ModelItem {
            id: model.id.clone(),
            title: model.title.clone(),
            target: model.target.clone(),
            size_bytes: model.size_bytes,
            presets: model.presets.clone(),
            license: model.license.clone(),
            sha256: model.sha256.clone(),
            installed,
            verified,
            installed_bytes: if installed {
                installed_bytes
            } else {
                part_bytes
            },
            state: state.into(),
        }
    }
}

fn already_installed(model: &ModelFile, size: u64, note: &str) -> InstallItem {
    InstallItem {
        id: model.id.clone(),
        target: model.target.clone(),
        status: "already_installed".into(),
        source: String::new(),
        bytes: size,
        sha256: model.sha256.clone(),
        note: note.into(),
    }
}

fn state_name(installed: bool, size_ok: bool, sha_ok: bool) -> String {
    if !installed {
        "missing".into()
    } else if !size_ok {
        "broken".into()
    } else if !sha_ok {
        "sha_mismatch".into()
    } else {
        "verified".into()
    }
}

fn verified_cheap(
    model: &ModelFile,
    cache: &VerifiedCache,
    metadata: Option<&std::fs::Metadata>,
) -> bool {
    let Some(metadata) = metadata else {
        return false;
    };
    if metadata.len() != model.size_bytes {
        return false;
    }
    if model.sha256.trim().is_empty() {
        // 没有官方哈希时，体积一致就是当前能做的全部校验。
        return true;
    }
    cache
        .files
        .get(&model.id)
        .map(|entry| {
            entry.target == model.target
                && entry.size_bytes == model.size_bytes
                && entry.sha256.eq_ignore_ascii_case(model.sha256.trim())
        })
        .unwrap_or(false)
}

fn part_path(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

fn ensure_parent(target: &Path) -> Result<(), AppError> {
    let parent = target
        .parent()
        .ok_or_else(|| AppError::internal(format!("目标路径没有父目录：{}", target.display())))?;
    std::fs::create_dir_all(parent)
        .map_err(|error| AppError::internal(format!("创建目录 {} 失败：{error}", parent.display())))
}

fn verify_part(model: &ModelFile, part: &Path) -> Result<String, AppError> {
    let size = std::fs::metadata(part)
        .map_err(|error| AppError::internal(format!("读取 .part 失败：{error}")))?
        .len();
    if size != model.size_bytes {
        return Err(AppError::internal(format!(
            "下载体积不符：{size} != {}",
            model.size_bytes
        )));
    }
    let measured = sha256_file(part)?;
    if !model.sha256.trim().is_empty() && !measured.eq_ignore_ascii_case(model.sha256.trim()) {
        return Err(AppError::internal(format!(
            "下载 sha256 不符：{measured} != {}",
            model.sha256.trim()
        )));
    }
    Ok(measured)
}

pub fn sha256_file(path: &Path) -> Result<String, AppError> {
    let mut file = std::fs::File::open(path)
        .map_err(|error| AppError::internal(format!("打开 {} 失败：{error}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| AppError::internal(format!("读取文件失败：{error}")))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn cache_path(root: &Path) -> PathBuf {
    root.join(VERIFIED_FILE)
}

fn load_cache(root: &Path) -> VerifiedCache {
    std::fs::read_to_string(cache_path(root))
        .ok()
        .and_then(|text| serde_json::from_str::<VerifiedCache>(&text).ok())
        .filter(|cache| cache.version == cache_version())
        .unwrap_or_default()
}

fn remember(root: &Path, model: &ModelFile, measured: &str) {
    let mut cache = load_cache(root);
    cache.version = cache_version();
    cache.files.insert(
        model.id.clone(),
        VerifiedEntry {
            target: model.target.clone(),
            size_bytes: model.size_bytes,
            sha256: measured.to_string(),
            verified_at_ms: sdw_domain::time::now_ms(),
        },
    );
    if let Ok(text) = serde_json::to_string_pretty(&cache) {
        let _ = std::fs::write(cache_path(root), text);
    }
}

/// 解析并校验清单文本（`config/models.lock.yaml`）。
pub fn parse_manifest(text: &str) -> Result<ModelManifest, AppError> {
    let manifest: ModelManifest = serde_yaml::from_str(text).map_err(|error| {
        AppError::Domain(sdw_domain::DomainError::validation(format!(
            "模型清单 YAML 解析失败：{error}"
        )))
    })?;
    manifest.validate()?;
    Ok(manifest)
}

/// 读取清单文件；文件不存在时用编译期兜底版本。
pub fn load_manifest(path: &Path) -> Result<ModelManifest, AppError> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_manifest(&text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            parse_manifest(EMBEDDED_MANIFEST)
        }
        Err(error) => Err(AppError::internal(format!(
            "读取模型清单 {} 失败：{error}",
            path.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL: &str = r#"
version: 1
models:
  - id: small
    title: 小模型
    target: diffusion_models/small.safetensors
    size_bytes: 4
    sha256: 88d4266fd4e6338d13b845fcf289579d209c897823b9217da3e161936f031589
    presets: [h3]
    license: MIT
    modelscope:
      repo: demo/small
      path: diffusion_models/small.safetensors
      revision: master
    huggingface:
      repo: demo/small
      path: diffusion_models/small.safetensors
      revision: main
  - id: other
    title: 另一个
    target: vae/other.bin
    size_bytes: 3
    presets: [svg]
    huggingface:
      repo: demo/other
      path: vae/other.bin
      revision: main
"#;

    struct TempRoot(PathBuf);

    impl TempRoot {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("sdw-models-test-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn service(root: &Path) -> ModelService {
        ModelService::new(parse_manifest(SMALL).unwrap(), root.to_path_buf())
    }

    struct FakeFetcher {
        body: Vec<u8>,
    }

    #[async_trait::async_trait]
    impl ModelFetcher for FakeFetcher {
        async fn fetch(&self, _url: &str, dest: &Path, _expected_size: u64) -> Result<u64, String> {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(dest, &self.body).map_err(|error| error.to_string())?;
            Ok(self.body.len() as u64)
        }
    }

    fn write_file(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn embedded_manifest_is_valid() {
        let manifest = parse_manifest(EMBEDDED_MANIFEST).unwrap();
        assert!(manifest.models.len() > 10);
        assert!(!manifest.select("h3").is_empty());
        let mut ids = std::collections::BTreeSet::new();
        for model in &manifest.models {
            assert!(ids.insert(model.id.clone()), "重复 id {}", model.id);
            assert_ne!(
                functional_group(&model.id).0,
                "other",
                "内置模型缺少功能分组：{}",
                model.id
            );
        }
    }

    #[test]
    fn rejects_duplicate_and_unsafe_manifest() {
        let duplicate = SMALL.replace("id: other", "id: small");
        assert!(parse_manifest(&duplicate).is_err());
        let absolute = SMALL.replace(
            "target: diffusion_models/small.safetensors",
            "target: /tmp/small.safetensors",
        );
        assert!(parse_manifest(&absolute).is_err());
        let parent = SMALL.replace("target: vae/other.bin", "target: ../other.bin");
        assert!(parse_manifest(&parent).is_err());
    }

    #[test]
    fn list_and_plan_reflect_installed_files() {
        let root = TempRoot::new();
        let svc = service(root.path());
        let plan = svc.plan("h3").unwrap();
        assert_eq!(plan.download.len(), 1);
        assert_eq!(plan.missing, vec!["small".to_string()]);

        write_file(
            &root.path().join("diffusion_models/small.safetensors"),
            b"abcd",
        );
        let plan = svc.plan("h3").unwrap();
        assert!(plan.download.is_empty());
        assert_eq!(plan.installed.len(), 1);
        assert!(plan.download_bytes == 0);
        let list = svc.list(Some("h3")).unwrap();
        assert!(list[0].installed);
        // 有 sha256 且没有校验记录：只算 installed，不算 verified。
        assert!(!list[0].verified);
        assert_eq!(list[0].state, "installed");
    }

    #[test]
    fn status_does_not_write_and_detects_sha() {
        let root = TempRoot::new();
        let svc = service(root.path());
        write_file(
            &root.path().join("diffusion_models/small.safetensors"),
            b"abcd",
        );
        let status = svc.status().unwrap();
        let item = status.items.iter().find(|item| item.id == "small").unwrap();
        assert!(item.installed);
        assert!(item.size_ok);
        assert!(item.sha_ok);
        assert!(item.verified);
        assert_eq!(
            item.measured_sha256,
            "88d4266fd4e6338d13b845fcf289579d209c897823b9217da3e161936f031589"
        );
        assert!(!root.path().join(VERIFIED_FILE).exists());
        assert!(!root
            .path()
            .join("diffusion_models/small.safetensors.part")
            .exists());
    }

    #[test]
    fn verify_reports_missing_and_sha_mismatch() {
        let root = TempRoot::new();
        let svc = service(root.path());
        let report = svc.verify(None).unwrap();
        let small = report.items.iter().find(|item| item.id == "small").unwrap();
        assert!(!small.installed);
        assert!(!small.verified);
        assert!(small.note.contains("未安装"));

        write_file(
            &root.path().join("diffusion_models/small.safetensors"),
            b"wxyz",
        );
        let report = svc.verify(Some("small")).unwrap();
        assert!(report.items[0].size_ok);
        assert!(!report.items[0].sha_ok);
        assert!(!report.items[0].verified);
    }

    #[test]
    fn offline_import_verifies_and_installs() {
        let root = TempRoot::new();
        let source = root.path().join("download/small.safetensors");
        write_file(&source, b"abcd");
        let svc = service(&root.path().join("models"));
        let report = block_on(svc.install(InstallRequest {
            ids: vec!["small".into()],
            file: Some(source),
            ..Default::default()
        }))
        .unwrap();
        assert!(report.ok());
        assert_eq!(report.items[0].status, "installed");
        assert!(root
            .path()
            .join("models/diffusion_models/small.safetensors")
            .is_file());
        assert!(root.path().join("models").join(VERIFIED_FILE).is_file());
        let list = svc.list(Some("h3")).unwrap();
        assert!(list[0].verified);
    }

    #[test]
    fn network_install_verifies_and_records() {
        let root = TempRoot::new();
        let svc =
            service(&root.path().join("models")).with_fetcher(std::sync::Arc::new(FakeFetcher {
                body: b"abcd".to_vec(),
            }));
        let report = block_on(svc.install(InstallRequest {
            ids: vec!["small".into()],
            ..Default::default()
        }))
        .unwrap();
        assert!(report.ok());
        assert_eq!(report.items[0].status, "installed");
        assert_eq!(report.items[0].sha256.len(), 64);
        assert!(root
            .path()
            .join("models/diffusion_models/small.safetensors")
            .is_file());
        let list = svc.list(Some("h3")).unwrap();
        assert!(list[0].verified);
    }

    #[test]
    fn network_install_wrong_sha_leaves_no_target() {
        let root = TempRoot::new();
        let svc =
            service(&root.path().join("models")).with_fetcher(std::sync::Arc::new(FakeFetcher {
                body: b"zzzz".to_vec(),
            }));
        let report = block_on(svc.install(InstallRequest {
            ids: vec!["small".into()],
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(report.failed_count, 1);
        let target = root
            .path()
            .join("models/diffusion_models/small.safetensors");
        assert!(!target.exists());
        assert!(!target.with_extension("safetensors.part").exists());
    }

    #[test]
    fn offline_import_wrong_sha_keeps_existing_target() {
        let root = TempRoot::new();
        let source = root.path().join("download/small.safetensors");
        write_file(&source, b"zzzz");
        let svc = service(&root.path().join("models"));
        let target = root
            .path()
            .join("models/diffusion_models/small.safetensors");
        write_file(&target, b"old");
        let report = block_on(svc.install(InstallRequest {
            ids: vec!["small".into()],
            file: Some(source),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(report.failed_count, 1);
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
    }

    #[test]
    fn offline_import_wrong_sha_writes_nothing() {
        let root = TempRoot::new();
        let source = root.path().join("download/small.safetensors");
        // 体积对，但内容和清单 sha256 不符（期望 abcd）。
        write_file(&source, b"zzzz");
        let svc = service(&root.path().join("models"));
        let report = block_on(svc.install(InstallRequest {
            ids: vec!["small".into()],
            file: Some(source),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(report.failed_count, 1);
        assert!(report.items[0].note.contains("sha256"));
        assert!(!root
            .path()
            .join("models/diffusion_models/small.safetensors")
            .exists());
        assert!(!root
            .path()
            .join("models/diffusion_models/small.safetensors.part")
            .exists());
    }

    #[test]
    fn offline_import_size_mismatch_writes_nothing() {
        let root = TempRoot::new();
        let source = root.path().join("download/small.safetensors");
        write_file(&source, b"abc");
        let svc = service(&root.path().join("models"));
        let report = block_on(svc.install(InstallRequest {
            ids: vec!["small".into()],
            file: Some(source),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(report.failed_count, 1);
        assert!(!root
            .path()
            .join("models/diffusion_models/small.safetensors")
            .exists());
        assert!(!root
            .path()
            .join("models/diffusion_models/small.safetensors.part")
            .exists());
    }

    #[test]
    fn unknown_preset_and_id_are_errors() {
        let root = TempRoot::new();
        let svc = service(root.path());
        assert!(svc.plan("nope").is_err());
        assert!(svc.verify(Some("nope")).is_err());
        let error = block_on(svc.install(InstallRequest {
            ids: vec!["nope".into()],
            ..Default::default()
        }))
        .unwrap_err();
        assert!(error.to_string().contains("未知模型"));
    }

    #[test]
    fn file_option_requires_single_selection() {
        let root = TempRoot::new();
        let source = root.path().join("x.bin");
        write_file(&source, b"abc");
        let svc = service(&root.path().join("models"));
        let error = block_on(svc.install(InstallRequest {
            preset: "all".into(),
            file: Some(source),
            ..Default::default()
        }))
        .unwrap_err();
        assert!(error.to_string().contains("--file"));
    }
}
