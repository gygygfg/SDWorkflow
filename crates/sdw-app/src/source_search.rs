//! 素材源搜索编排：按目录选站、检查 key、并发调用适配器、汇总每站状态。
//!
//! 只做在线检索，不下载、不入库；下载/导入是单独的安全链路（SSRF/大小校验）。
//! 中文查询没有翻译链路时明确标 `unmapped`，不拿中文原样去打英文站空等超时。

use std::sync::Arc;
use std::time::Instant;

use futures_util::future::join_all;

use crate::ports::{
    SourceHit, SourceSearchQuery, SourceSearchReport, SourceSearcher, SourceSiteOutcome,
};
use crate::sources::{SourceCatalog, SourceSite};

pub const MAX_LIMIT: usize = 50;

pub struct SourceSearchService {
    catalog: SourceCatalog,
    searchers: Vec<Arc<dyn SourceSearcher>>,
}

impl SourceSearchService {
    pub fn new(catalog: SourceCatalog, searchers: Vec<Arc<dyn SourceSearcher>>) -> Self {
        Self { catalog, searchers }
    }

    pub fn has_site(&self, id: &str) -> bool {
        self.catalog.get(id).is_some()
    }

    pub fn sites(&self) -> &[SourceSite] {
        self.catalog.sites()
    }

    fn searcher(&self, site: &str) -> Option<Arc<dyn SourceSearcher>> {
        self.searchers
            .iter()
            .find(|searcher| searcher.site_id() == site)
            .cloned()
    }

    pub async fn search(&self, query: SourceSearchQuery) -> SourceSearchReport {
        let limit = query.limit.clamp(1, MAX_LIMIT);
        let q = query.q.trim().to_string();
        let selected: Vec<SourceSite> = match query.site.as_deref() {
            Some(id) => self.catalog.get(id).cloned().into_iter().collect(),
            None => self.catalog.sites().to_vec(),
        };
        if q.is_empty() || selected.is_empty() {
            return SourceSearchReport {
                results: Vec::new(),
                sites: Vec::new(),
            };
        }
        let per_site = (limit / selected.len().max(1)).max(1);
        let kind = query.kind.clone();
        let unmapped = contains_cjk(&q);

        let tasks = selected.into_iter().map(|site| {
            let q = q.clone();
            let kind = kind.clone();
            let searcher = self.searcher(&site.id);
            async move {
                let started = Instant::now();
                if unmapped {
                    return (
                        SourceSiteOutcome {
                            site: site.id.clone(),
                            status: "unmapped".into(),
                            reason: Some("中文未映射：请改用英文关键词".into()),
                            count: 0,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                        },
                        Vec::new(),
                    );
                }
                if kind
                    .as_deref()
                    .is_some_and(|wanted| !site.kinds.iter().any(|k| k == wanted))
                {
                    return (
                        SourceSiteOutcome {
                            site: site.id.clone(),
                            status: "unsupported".into(),
                            reason: Some(format!(
                                "该站不支持 {}（支持：{}）",
                                kind.as_deref().unwrap_or(""),
                                site.kinds.join("/")
                            )),
                            count: 0,
                            elapsed_ms: started.elapsed().as_millis() as u64,
                        },
                        Vec::new(),
                    );
                }
                if let Some(env) = &site.auth_env {
                    match std::env::var(env) {
                        Ok(value) if !value.trim().is_empty() => match searcher {
                            Some(searcher) => {
                                run_searcher(
                                    searcher,
                                    &site.id,
                                    &q,
                                    kind.as_deref(),
                                    per_site,
                                    started,
                                )
                                .await
                            }
                            None => unsupported(&site.id, started),
                        },
                        _ => (
                            SourceSiteOutcome {
                                site: site.id.clone(),
                                status: "missing_key".into(),
                                reason: Some(format!("缺少 {env}：只能由你自己粘贴")),
                                count: 0,
                                elapsed_ms: started.elapsed().as_millis() as u64,
                            },
                            Vec::new(),
                        ),
                    }
                } else if let Some(searcher) = searcher {
                    run_searcher(searcher, &site.id, &q, kind.as_deref(), per_site, started).await
                } else {
                    unsupported(&site.id, started)
                }
            }
        });

        let mut results = Vec::new();
        let mut sites = Vec::new();
        for (outcome, hits) in join_all(tasks).await {
            sites.push(outcome);
            results.extend(hits);
        }
        results.truncate(limit);
        SourceSearchReport { results, sites }
    }
}

async fn run_searcher(
    searcher: Arc<dyn SourceSearcher>,
    site: &str,
    q: &str,
    kind: Option<&str>,
    limit: usize,
    started: Instant,
) -> (SourceSiteOutcome, Vec<SourceHit>) {
    match searcher.search(q, kind, limit).await {
        Ok(hits) => {
            let status = if hits.is_empty() { "empty" } else { "ok" };
            (
                SourceSiteOutcome {
                    site: site.to_string(),
                    status: status.into(),
                    reason: None,
                    count: hits.len(),
                    elapsed_ms: started.elapsed().as_millis() as u64,
                },
                hits,
            )
        }
        Err(error) => (
            SourceSiteOutcome {
                site: site.to_string(),
                status: "error".into(),
                reason: Some(error),
                count: 0,
                elapsed_ms: started.elapsed().as_millis() as u64,
            },
            Vec::new(),
        ),
    }
}

fn unsupported(site: &str, started: Instant) -> (SourceSiteOutcome, Vec<SourceHit>) {
    (
        SourceSiteOutcome {
            site: site.to_string(),
            status: "unsupported".into(),
            reason: Some("v2 还没接这个站的搜索适配器".into()),
            count: 0,
            elapsed_ms: started.elapsed().as_millis() as u64,
        },
        Vec::new(),
    )
}

fn contains_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(
            c as u32,
            0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF
        )
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn catalog() -> SourceCatalog {
        SourceCatalog::from_yaml(
            r#"
version: 1
sites:
  - id: free
    name: Free
    kinds: [image, video]
  - id: locked
    name: Locked
    kinds: [image]
    auth_env: SDW_TEST_SOURCE_KEY_UNSET
  - id: browsers
    name: Browser
    kinds: [video]
    access: browser
"#,
        )
        .unwrap()
    }

    struct Fake {
        id: &'static str,
        hits: Vec<SourceHit>,
        fail: bool,
        calls: Mutex<Vec<(String, Option<String>, usize)>>,
    }

    impl Fake {
        fn new(id: &'static str, hits: Vec<SourceHit>) -> Self {
            Self {
                id,
                hits,
                fail: false,
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait::async_trait]
    impl SourceSearcher for Fake {
        fn site_id(&self) -> &'static str {
            self.id
        }
        async fn search(
            &self,
            q: &str,
            kind: Option<&str>,
            limit: usize,
        ) -> Result<Vec<SourceHit>, String> {
            self.calls
                .lock()
                .unwrap()
                .push((q.to_string(), kind.map(str::to_string), limit));
            if self.fail {
                return Err("上游 500".into());
            }
            Ok(self.hits.clone())
        }
    }

    fn hit(site: &str, id: &str) -> SourceHit {
        SourceHit {
            site: site.into(),
            id: id.into(),
            title: id.into(),
            kind: "image".into(),
            page_url: format!("https://example.com/{id}"),
            download_url: format!("https://example.com/{id}.jpg"),
            preview_url: None,
            license: "CC0".into(),
            author: None,
            width: None,
            height: None,
            commercial_ok: true,
        }
    }

    #[tokio::test]
    async fn reports_missing_key_unsupported_and_results() {
        std::env::remove_var("SDW_TEST_SOURCE_KEY_UNSET");
        let free = Arc::new(Fake::new("free", vec![hit("free", "a"), hit("free", "b")]));
        let service = SourceSearchService::new(catalog(), vec![free.clone()]);
        let report = service
            .search(SourceSearchQuery {
                q: "nature".into(),
                kind: None,
                site: None,
                limit: 10,
            })
            .await;
        assert_eq!(report.results.len(), 2);
        let statuses: Vec<&str> = report
            .sites
            .iter()
            .map(|site| site.status.as_str())
            .collect();
        assert!(statuses.contains(&"ok"));
        assert!(statuses.contains(&"missing_key"));
        assert!(statuses.contains(&"unsupported"));
        let calls = free.calls.lock().unwrap();
        assert_eq!(calls[0].0, "nature");
        assert_eq!(calls[0].2, 3); // limit 10 / 3 站 = 3
    }

    #[tokio::test]
    async fn chinese_query_is_unmapped_without_calling_upstream() {
        let free = Arc::new(Fake::new("free", vec![hit("free", "a")]));
        let service = SourceSearchService::new(catalog(), vec![free.clone()]);
        let report = service
            .search(SourceSearchQuery {
                q: "海边日落".into(),
                kind: None,
                site: Some("free".into()),
                limit: 5,
            })
            .await;
        assert!(report.results.is_empty());
        assert_eq!(report.sites[0].status, "unmapped");
        assert!(free.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn kind_filter_and_upstream_error_are_reported() {
        let free = Arc::new(Fake::new("free", vec![hit("free", "a")]));
        let service = SourceSearchService::new(catalog(), vec![free.clone()]);
        let report = service
            .search(SourceSearchQuery {
                q: "nature".into(),
                kind: Some("audio".into()),
                site: Some("free".into()),
                limit: 5,
            })
            .await;
        assert!(report.results.is_empty());
        assert_eq!(report.sites[0].status, "unsupported");
        assert!(free.calls.lock().unwrap().is_empty());

        let mut failing = Fake::new("free", Vec::new());
        failing.fail = true;
        let service = SourceSearchService::new(catalog(), vec![Arc::new(failing)]);
        let report = service
            .search(SourceSearchQuery {
                q: "nature".into(),
                kind: None,
                site: Some("free".into()),
                limit: 5,
            })
            .await;
        assert_eq!(report.sites[0].status, "error");
        assert_eq!(report.sites[0].reason.as_deref(), Some("上游 500"));
    }

    #[test]
    fn detects_cjk_ranges() {
        assert!(contains_cjk("海边"));
        assert!(contains_cjk("こんにちは"));
        assert!(!contains_cjk("sunset beach"));
        assert!(!contains_cjk("2026"));
    }
}
