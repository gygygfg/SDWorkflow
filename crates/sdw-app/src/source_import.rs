//! 素材源下载入库：搜索命中 → 下载 → 类型校验 → 入库 → 打来源标签。
//!
//! 安全边界：只有公网 http/https、大小上限由下载器执行；这里再做一次协议校验和
//! 「下载内容与站点标注类型一致」的校验，防止把错误页 HTML 当图片入库。

use std::sync::Arc;

use sdw_domain::asset::{Asset, AssetKind, AssetLabel};
use sdw_domain::ids::ProjectId;
use sdw_domain::media::detect_kind;

use crate::asset::AssetService;
use crate::error::AppError;
use crate::ports::{AssetLabelSink, GeneratedAssetSink, ProjectRepo, SourceDownloader, SourceHit};
use crate::sources::SourceCatalog;

/// 单个素材下载上限：512MB。
pub const MAX_SOURCE_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct SourceImportRequest {
    pub project_id: ProjectId,
    pub hit: SourceHit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceImportOutcome {
    pub asset: Asset,
    pub labels: Vec<AssetLabel>,
}

pub struct SourceImportService {
    catalog: SourceCatalog,
    projects: Arc<dyn ProjectRepo>,
    assets: Arc<dyn GeneratedAssetSink>,
    labels: Arc<dyn AssetLabelSink>,
    downloader: Arc<dyn SourceDownloader>,
}

impl SourceImportService {
    pub fn new(
        catalog: SourceCatalog,
        projects: Arc<dyn ProjectRepo>,
        assets: Arc<dyn GeneratedAssetSink>,
        labels: Arc<dyn AssetLabelSink>,
        downloader: Arc<dyn SourceDownloader>,
    ) -> Self {
        Self {
            catalog,
            projects,
            assets,
            labels,
            downloader,
        }
    }

    /// 方便组合根用一个 AssetService 同时满足「入库」和「打标签」。
    pub fn from_asset_service(
        catalog: SourceCatalog,
        projects: Arc<dyn ProjectRepo>,
        assets: Arc<AssetService>,
        downloader: Arc<dyn SourceDownloader>,
    ) -> Self {
        Self::new(catalog, projects, assets.clone(), assets, downloader)
    }

    pub async fn import(
        &self,
        request: SourceImportRequest,
    ) -> Result<SourceImportOutcome, AppError> {
        let site = self.catalog.get(&request.hit.site).ok_or_else(|| {
            AppError::Domain(sdw_domain::DomainError::validation(format!(
                "未知素材源: {}",
                request.hit.site
            )))
        })?;
        let expected = match request.hit.kind.as_str() {
            "image" => AssetKind::Image,
            "video" => AssetKind::Video,
            "audio" => AssetKind::Audio,
            other => {
                return Err(AppError::Domain(sdw_domain::DomainError::validation(
                    format!("只支持导入图片/视频/音频（收到 {other}）"),
                )))
            }
        };
        if !site.kinds.iter().any(|kind| kind == &request.hit.kind) {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!(
                    "{} 不支持导入 {}（支持：{}）",
                    site.name,
                    request.hit.kind,
                    site.kinds.join("/")
                ),
            )));
        }
        let url = url::Url::parse(&request.hit.download_url).map_err(|e| {
            AppError::Domain(sdw_domain::DomainError::validation(format!(
                "下载地址不合法: {e}"
            )))
        })?;
        if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                "下载地址只允许公网 http/https",
            )));
        }
        if self.projects.get(&request.project_id)?.is_none() {
            return Err(AppError::not_found(format!(
                "工程 {} 不存在",
                request.project_id
            )));
        }

        let file = self
            .downloader
            .download(&request.hit.download_url, MAX_SOURCE_BYTES)
            .await
            .map_err(|e| AppError::unavailable(format!("素材下载失败: {e}")))?;
        if file.bytes.is_empty() {
            return Err(AppError::unavailable("下载内容为空"));
        }
        let detected = detect_kind(&file.bytes);
        if detected != expected {
            return Err(AppError::Domain(sdw_domain::DomainError::validation(
                format!(
                    "下载内容实际是 {}，与站点标注的 {} 不一致（可能拿到了错误页）",
                    detected.as_str(),
                    request.hit.kind
                ),
            )));
        }

        let asset = self
            .assets
            .import(request.project_id, &file.filename, &file.bytes)?;
        let tags = build_tags(site.id.as_str(), &request.hit);
        let existing: Vec<AssetLabel> = self.labels.labels(asset.id).unwrap_or_default();
        for (key, value) in tags {
            if value.trim().is_empty() {
                continue;
            }
            let already = existing
                .iter()
                .any(|label| label.is_active() && label.key == key && label.value == value);
            if already {
                continue;
            }
            // 并发/重复导入时标签可能已存在，冲突不算失败。
            if let Err(error) = self.labels.add_label(asset.id, key, &value, "source") {
                if !matches!(error, AppError::Conflict(_)) {
                    return Err(error);
                }
            }
        }
        let labels = self
            .labels
            .labels(asset.id)?
            .into_iter()
            .filter(AssetLabel::is_active)
            .collect();
        Ok(SourceImportOutcome { asset, labels })
    }
}

fn build_tags(site: &str, hit: &SourceHit) -> Vec<(&'static str, String)> {
    let mut tags = vec![
        ("origin", "source".to_string()),
        ("source_site", site.to_string()),
        ("source_id", hit.id.clone()),
        ("license", hit.license.clone()),
        ("source_url", hit.page_url.clone()),
        (
            "commercial",
            if hit.commercial_ok { "yes" } else { "no" }.to_string(),
        ),
    ];
    if let Some(author) = &hit.author {
        tags.push(("author", author.clone()));
    }
    tags
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use sdw_domain::asset::{Asset, AssetLabel};
    use sdw_domain::ids::AssetId;
    use sdw_domain::project::Project;

    use super::*;
    use crate::ports::{DownloadedSource, RepoResult};

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];

    fn catalog() -> SourceCatalog {
        SourceCatalog::from_yaml(
            r#"
version: 1
sites:
  - id: demo
    name: Demo
    kinds: [image, video]
"#,
        )
        .unwrap()
    }

    struct Projects {
        project: Project,
    }

    impl ProjectRepo for Projects {
        fn insert(&self, _project: &Project) -> RepoResult<()> {
            Ok(())
        }
        fn list(&self, _limit: usize, _after: Option<&str>) -> RepoResult<Vec<Project>> {
            Ok(vec![self.project.clone()])
        }
        fn get(&self, id: &ProjectId) -> RepoResult<Option<Project>> {
            Ok((self.project.id == *id).then(|| self.project.clone()))
        }
        fn update(&self, _project: &Project) -> RepoResult<()> {
            Ok(())
        }
        fn delete(&self, _id: &ProjectId) -> RepoResult<()> {
            Ok(())
        }
    }

    #[derive(Default)]
    struct Sink {
        imports: Mutex<Vec<(ProjectId, String, Vec<u8>)>>,
    }

    impl GeneratedAssetSink for Sink {
        fn import(
            &self,
            project_id: ProjectId,
            filename: &str,
            bytes: &[u8],
        ) -> Result<Asset, AppError> {
            self.imports
                .lock()
                .unwrap()
                .push((project_id, filename.to_string(), bytes.to_vec()));
            Asset::new(
                AssetId::new(),
                project_id,
                None,
                detect_kind(bytes),
                "hash",
                format!("assets/{filename}"),
                bytes.len() as u64,
            )
            .map_err(AppError::Domain)
        }
    }

    #[derive(Default)]
    struct Labels {
        rows: Mutex<BTreeMap<AssetId, Vec<AssetLabel>>>,
    }

    impl AssetLabelSink for Labels {
        fn add_label(
            &self,
            asset_id: AssetId,
            key: &str,
            value: &str,
            source: &str,
        ) -> Result<(), AppError> {
            let mut rows = self.rows.lock().unwrap();
            let labels = rows.entry(asset_id).or_default();
            if labels
                .iter()
                .any(|label| label.is_active() && label.key == key && label.value == value)
            {
                return Err(AppError::conflict("重复标签"));
            }
            labels.push(AssetLabel::new(key, value, source).map_err(AppError::Domain)?);
            Ok(())
        }
        fn labels(&self, asset_id: AssetId) -> Result<Vec<AssetLabel>, AppError> {
            Ok(self
                .rows
                .lock()
                .unwrap()
                .get(&asset_id)
                .cloned()
                .unwrap_or_default())
        }
    }

    struct Downloader {
        bytes: Vec<u8>,
        calls: Mutex<Vec<String>>,
        fail: bool,
    }

    #[async_trait::async_trait]
    impl SourceDownloader for Downloader {
        async fn download(&self, url: &str, _max_bytes: u64) -> Result<DownloadedSource, String> {
            self.calls.lock().unwrap().push(url.to_string());
            if self.fail {
                return Err("连接被拒绝".into());
            }
            Ok(DownloadedSource {
                bytes: self.bytes.clone(),
                mime: "image/png".into(),
                filename: "photo.png".into(),
            })
        }
    }

    fn project() -> Project {
        Project::new(ProjectId::new(), "demo", "/tmp/demo").unwrap()
    }

    fn hit(kind: &str) -> SourceHit {
        SourceHit {
            site: "demo".into(),
            id: "42".into(),
            title: "Sunset".into(),
            kind: kind.into(),
            page_url: "https://example.com/p/42".into(),
            download_url: "https://cdn.example.com/42.png".into(),
            preview_url: None,
            license: "CC0".into(),
            author: Some("Jane".into()),
            width: Some(640),
            height: Some(480),
            commercial_ok: true,
        }
    }

    fn service<'a>(
        downloader: Arc<Downloader>,
        sink: Arc<Sink>,
        labels: Arc<Labels>,
        project: Project,
    ) -> SourceImportService {
        SourceImportService::new(
            catalog(),
            Arc::new(Projects { project }),
            sink,
            labels,
            downloader,
        )
    }

    #[tokio::test]
    async fn downloads_imports_and_labels() {
        let downloader = Arc::new(Downloader {
            bytes: PNG.to_vec(),
            calls: Mutex::new(Vec::new()),
            fail: false,
        });
        let sink = Arc::new(Sink::default());
        let labels = Arc::new(Labels::default());
        let project = project();
        let svc = service(
            downloader.clone(),
            sink.clone(),
            labels.clone(),
            project.clone(),
        );
        let out = svc
            .import(SourceImportRequest {
                project_id: project.id,
                hit: hit("image"),
            })
            .await
            .unwrap();
        assert_eq!(out.asset.kind, AssetKind::Image);
        assert_eq!(sink.imports.lock().unwrap()[0].2, PNG);
        let tags: BTreeMap<String, String> = out
            .labels
            .iter()
            .map(|label| (label.key.clone(), label.value.clone()))
            .collect();
        let tag = |key: &str| tags.get(key).map(String::as_str);
        assert_eq!(tag("origin"), Some("source"));
        assert_eq!(tag("source_site"), Some("demo"));
        assert_eq!(tag("source_id"), Some("42"));
        assert_eq!(tag("license"), Some("CC0"));
        assert_eq!(tag("commercial"), Some("yes"));
        assert_eq!(tag("author"), Some("Jane"));
        assert_eq!(
            downloader.calls.lock().unwrap()[0],
            "https://cdn.example.com/42.png"
        );
    }

    #[tokio::test]
    async fn rejects_bad_site_kind_type_and_missing_project() {
        let downloader = Arc::new(Downloader {
            bytes: PNG.to_vec(),
            calls: Mutex::new(Vec::new()),
            fail: false,
        });
        let sink = Arc::new(Sink::default());
        let labels = Arc::new(Labels::default());
        let project = project();
        let svc = service(
            downloader.clone(),
            sink.clone(),
            labels.clone(),
            project.clone(),
        );

        let mut bad = hit("image");
        bad.site = "nope".into();
        assert!(svc
            .import(SourceImportRequest {
                project_id: project.id,
                hit: bad,
            })
            .await
            .is_err());

        let mut audio = hit("audio");
        audio.kind = "audio".into();
        assert!(svc
            .import(SourceImportRequest {
                project_id: project.id,
                hit: audio,
            })
            .await
            .is_err());

        // 下载内容不是 PNG/JPEG 等，会被类型校验拒绝。
        let html = Arc::new(Downloader {
            bytes: b"<html>forbidden</html>".to_vec(),
            calls: Mutex::new(Vec::new()),
            fail: false,
        });
        let svc = service(html, sink, labels, project.clone());
        assert!(svc
            .import(SourceImportRequest {
                project_id: project.id,
                hit: hit("image"),
            })
            .await
            .is_err());

        // 工程不存在：在下载前就拒绝。
        let missing = ProjectId::new();
        let downloader = Arc::new(Downloader {
            bytes: PNG.to_vec(),
            calls: Mutex::new(Vec::new()),
            fail: false,
        });
        let svc = service(
            downloader.clone(),
            Arc::new(Sink::default()),
            Arc::new(Labels::default()),
            project,
        );
        assert!(svc
            .import(SourceImportRequest {
                project_id: missing,
                hit: hit("image"),
            })
            .await
            .is_err());
        assert!(downloader.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn download_errors_are_reported() {
        let downloader = Arc::new(Downloader {
            bytes: Vec::new(),
            calls: Mutex::new(Vec::new()),
            fail: true,
        });
        let project = project();
        let svc = service(
            downloader,
            Arc::new(Sink::default()),
            Arc::new(Labels::default()),
            project.clone(),
        );
        let error = svc
            .import(SourceImportRequest {
                project_id: project.id,
                hit: hit("image"),
            })
            .await
            .unwrap_err();
        assert!(error.to_string().contains("素材下载失败"));
    }
}
