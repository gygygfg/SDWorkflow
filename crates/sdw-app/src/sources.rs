//! 素材来源目录：配置驱动，默认「未实测」。
//!
//! **分数只能来自 `SDW_HOME/state/sources-score.json`**，由 `sdwd sources bench`
//! 产出；v2 还没接真实抓取，所以这里只负责：
//! - 读 `config/sources.yaml`，校验站点清单；
//! - 读实测分数文件（有就挂上，没有就保持未实测）；
//! - 未实测站点**不进排名**，也不编造延迟/条数/结果。
//!
//! 这里不碰 key：目录里只写环境变量名，key 只能用户自己粘贴到配置页或环境变量。

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// 读取结果：站点清单 + 排名信息。`SourceSite` 已带上实测分数（若有）。
#[derive(Debug, Clone, PartialEq)]
pub struct SourceSite {
    pub id: String,
    pub name: String,
    pub kinds: Vec<String>,
    pub access: String,
    pub homepage: String,
    pub api_docs: Option<String>,
    pub apply_url: Option<String>,
    pub auth_env: Option<String>,
    pub license: String,
    pub license_url: Option<String>,
    pub commercial_ok: bool,
    pub license_risk: String,
    pub notes: String,
    /// 未实测：没测成、测了没核，或目录本身标了未核实。true 时 `rank` 一定为 None。
    pub unverified: bool,
    /// 实测排名（1 起）；未实测站点没有排名。
    pub rank: Option<usize>,
    /// bench 产出的实测分数；没有跑过 bench 就是 None。
    pub score: Option<SourceScore>,
}

/// `state/sources-score.json` 里的单站分数（只读，不在代码里算分）。
///
/// 字段名对齐 bench 的落盘格式；未知字段忽略，坏条目跳过，不让一个站拖垮整表。
#[derive(Debug, Clone, PartialEq, Default, serde::Deserialize, serde::Serialize)]
pub struct SourceScore {
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub total: f64,
    #[serde(default)]
    pub grade: String,
    #[serde(default)]
    pub unverified: bool,
    #[serde(default)]
    pub samples: usize,
    #[serde(default)]
    pub p95_ms: u64,
    #[serde(default)]
    pub items: usize,
    #[serde(default)]
    pub why: Vec<String>,
    #[serde(default)]
    pub ruler: String,
    #[serde(rename = "at", default)]
    pub checked_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceCatalog {
    sites: Vec<SourceSite>,
}

const ALLOWED_ACCESS: &[&str] = &["api", "browser", "static", "model", "catalog"];
const ALLOWED_RISK: &[&str] = &["low", "personal", "verify"];

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceSpec {
    id: String,
    name: String,
    #[serde(default)]
    kinds: Vec<String>,
    #[serde(default = "default_access")]
    access: String,
    #[serde(default)]
    homepage: String,
    #[serde(default)]
    api_docs: String,
    #[serde(default)]
    apply_url: String,
    #[serde(default)]
    auth_env: String,
    #[serde(default)]
    license: String,
    #[serde(default)]
    license_url: String,
    #[serde(default)]
    commercial_ok: bool,
    #[serde(default = "default_risk")]
    license_risk: String,
    #[serde(default)]
    notes: String,
    #[serde(default = "default_unverified")]
    unverified: bool,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    sites: Vec<SourceSpec>,
}

fn default_access() -> String {
    "api".into()
}

fn default_risk() -> String {
    "verify".into()
}

/// 新站点默认未实测：没跑过 bench 就不该出现在排名里。
fn default_unverified() -> bool {
    true
}

fn opt(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

impl SourceCatalog {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("读取素材源目录 {} 失败: {e}", path.display()))?;
        Self::from_yaml(&text)
    }

    pub fn from_yaml(text: &str) -> Result<Self, String> {
        let file: CatalogFile =
            serde_yaml::from_str(text).map_err(|e| format!("素材源目录 YAML 解析失败: {e}"))?;
        if file.version != 0 && file.version != 1 {
            return Err(format!("不支持的素材源目录 version {}", file.version));
        }
        let mut seen = BTreeSet::new();
        let mut sites = Vec::with_capacity(file.sites.len());
        for spec in file.sites {
            let id = spec.id.trim().to_string();
            if id.is_empty() {
                return Err("素材源 id 不能为空".into());
            }
            if !seen.insert(id.clone()) {
                return Err(format!("素材源 id 重复: {id}"));
            }
            let name = spec.name.trim().to_string();
            if name.is_empty() {
                return Err(format!("素材源 {id} 缺少 name"));
            }
            let kinds: Vec<String> = spec
                .kinds
                .into_iter()
                .map(|kind| kind.trim().to_string())
                .filter(|kind| !kind.is_empty())
                .collect();
            if kinds.is_empty() {
                return Err(format!("素材源 {id} 缺少 kinds"));
            }
            let access = spec.access.trim().to_lowercase();
            if !ALLOWED_ACCESS.contains(&access.as_str()) {
                return Err(format!(
                    "素材源 {id} 的 access 不合法: {access}（允许 api/browser/static/model/catalog）"
                ));
            }
            let license_risk = spec.license_risk.trim().to_lowercase();
            if !ALLOWED_RISK.contains(&license_risk.as_str()) {
                return Err(format!(
                    "素材源 {id} 的 license_risk 不合法: {license_risk}（允许 low/personal/verify）"
                ));
            }
            sites.push(SourceSite {
                id,
                name,
                kinds,
                access,
                homepage: spec.homepage.trim().to_string(),
                api_docs: opt(spec.api_docs),
                apply_url: opt(spec.apply_url),
                auth_env: opt(spec.auth_env),
                license: spec.license.trim().to_string(),
                license_url: opt(spec.license_url),
                commercial_ok: spec.commercial_ok,
                license_risk,
                notes: spec.notes.trim().to_string(),
                unverified: spec.unverified,
                rank: None,
                score: None,
            });
        }
        Ok(Self { sites })
    }

    pub fn sites(&self) -> &[SourceSite] {
        &self.sites
    }

    pub fn get(&self, id: &str) -> Option<&SourceSite> {
        self.sites.iter().find(|site| site.id == id)
    }

    /// 挂上 bench 产出的实测分数并计算排名。
    ///
    /// 只要目录标了 `unverified` 或分数条目自己标了 `unverified`，就保持未实测：
    /// 不排名，避免把「没测成」当成「测得差」。
    pub fn with_scores(mut self, scores: &BTreeMap<String, SourceScore>) -> Self {
        for site in &mut self.sites {
            match scores.get(&site.id) {
                Some(score) => {
                    site.unverified = site.unverified || score.unverified;
                    site.score = Some(score.clone());
                }
                // 没有任何实测数据时不能装成「已验证」。
                None => site.unverified = true,
            }
        }
        let mut ranked: Vec<(usize, f64)> = self
            .sites
            .iter()
            .enumerate()
            .filter_map(|(index, site)| {
                (!site.unverified)
                    .then(|| site.score.as_ref().map(|score| (index, score.total)))
                    .flatten()
            })
            .collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        for (rank, (index, _)) in ranked.into_iter().enumerate() {
            self.sites[index].rank = Some(rank + 1);
        }
        self
    }
}

/// 素材源服务：目录是启动时读入的；分数文件每次查询时读，跑完 bench 不用重启。
pub struct SourceService {
    catalog: SourceCatalog,
    score_path: PathBuf,
}

impl SourceService {
    pub fn new(catalog: SourceCatalog, home: &Path) -> Self {
        Self {
            catalog,
            score_path: home.join("state").join("sources-score.json"),
        }
    }

    /// 测试/自定义部署用：显式指定分数文件。
    pub fn with_score_path(catalog: SourceCatalog, score_path: PathBuf) -> Self {
        Self {
            catalog,
            score_path,
        }
    }

    pub fn list(&self) -> Vec<SourceSite> {
        self.catalog.clone().with_scores(&self.load_scores()).sites
    }

    pub fn get(&self, id: &str) -> Option<SourceSite> {
        self.list().into_iter().find(|site| site.id == id)
    }

    fn load_scores(&self) -> BTreeMap<String, SourceScore> {
        let mut out = BTreeMap::new();
        let Ok(text) = std::fs::read_to_string(&self.score_path) else {
            return out;
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            return out;
        };
        let Some(sites) = value.get("sites").and_then(serde_json::Value::as_array) else {
            return out;
        };
        for entry in sites {
            let Ok(score) = serde_json::from_value::<SourceScore>(entry.clone()) else {
                continue;
            };
            if score.site.trim().is_empty() {
                continue;
            }
            out.insert(score.site.clone(), score);
        }
        out
    }
}

/// 编译时嵌入的目录：配置文件缺失时兜底，保证测试/误删配置也能启动。
pub const EMBEDDED_CATALOG: &str = include_str!("../../../config/sources.yaml");

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sdw-sources-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("state")).unwrap();
        dir
    }

    #[test]
    fn embedded_catalog_is_valid() {
        let catalog = SourceCatalog::from_yaml(EMBEDDED_CATALOG).unwrap();
        assert!(catalog.sites().len() >= 10);
        assert!(catalog.sites().iter().all(|site| site.unverified));
        assert!(catalog.sites().iter().all(|site| site.rank.is_none()));
    }

    #[test]
    fn rejects_duplicates_and_bad_fields() {
        let dup = r#"
version: 1
sites:
  - id: a
    name: A
    kinds: [image]
  - id: a
    name: B
    kinds: [video]
"#;
        assert!(SourceCatalog::from_yaml(dup).unwrap_err().contains("重复"));

        let bad_access = r#"
version: 1
sites:
  - id: a
    name: A
    kinds: [image]
    access: ftp
"#;
        assert!(SourceCatalog::from_yaml(bad_access)
            .unwrap_err()
            .contains("access"));

        let no_kinds = r#"
version: 1
sites:
  - id: a
    name: A
"#;
        assert!(SourceCatalog::from_yaml(no_kinds)
            .unwrap_err()
            .contains("kinds"));

        let bad_version = r#"
version: 7
sites: []
"#;
        assert!(SourceCatalog::from_yaml(bad_version)
            .unwrap_err()
            .contains("version"));
    }

    #[test]
    fn unverified_sites_are_not_ranked() {
        let catalog = SourceCatalog::from_yaml(
            r#"
version: 1
sites:
  - id: measured
    name: Measured
    kinds: [image]
    unverified: false
  - id: flagged
    name: Flagged
    kinds: [image]
    unverified: true
  - id: missing
    name: Missing
    kinds: [video]
"#,
        )
        .unwrap();
        let mut scores = BTreeMap::new();
        scores.insert(
            "measured".to_string(),
            SourceScore {
                site: "measured".into(),
                total: 88.0,
                grade: "A".into(),
                samples: 5,
                p95_ms: 240,
                ..SourceScore::default()
            },
        );
        scores.insert(
            "flagged".to_string(),
            SourceScore {
                site: "flagged".into(),
                total: 99.0,
                grade: "A".into(),
                ..SourceScore::default()
            },
        );
        let sites = catalog.with_scores(&scores).sites;
        let measured = sites.iter().find(|site| site.id == "measured").unwrap();
        assert!(!measured.unverified);
        assert_eq!(measured.rank, Some(1));
        assert_eq!(measured.score.as_ref().unwrap().p95_ms, 240);
        let flagged = sites.iter().find(|site| site.id == "flagged").unwrap();
        assert!(flagged.unverified);
        assert_eq!(flagged.rank, None);
        let missing = sites.iter().find(|site| site.id == "missing").unwrap();
        assert!(missing.unverified);
        assert_eq!(missing.rank, None);
        assert!(missing.score.is_none());
    }

    #[test]
    fn service_reads_score_file_and_handles_missing() {
        let home = temp_home();
        let catalog = SourceCatalog::from_yaml(
            r#"
version: 1
sites:
  - id: a
    name: A
    kinds: [image]
    unverified: false
"#,
        )
        .unwrap();
        let service = SourceService::new(catalog.clone(), &home);
        assert!(service.list()[0].unverified);
        assert!(service.list()[0].score.is_none());

        std::fs::write(
            home.join("state").join("sources-score.json"),
            r#"{"sites":[{"site":"a","total":72.5,"grade":"B","p95_ms":300,"items":12,"at":"2026-12-08T00:00:00Z"}]}"#,
        )
        .unwrap();
        let site = &service.list()[0];
        assert!(!site.unverified);
        assert_eq!(site.rank, Some(1));
        assert_eq!(site.score.as_ref().unwrap().total, 72.5);
        assert_eq!(site.score.as_ref().unwrap().items, 12);
    }
}
