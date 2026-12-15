//! `sdwd sources bench`：对素材源做**真实**探测，把分数写进
//! `$SDW_HOME/state/sources-score.json`。
//!
//! 只有这里能写分数；API/界面只读这个文件。缺 key、连不上、空结果都保持
//! `unverified: true`，不伪造延迟/条数。目录里 `unverified: true` 的站即使测通
//! 也不进排名，需人工核对许可后把目录改成 `unverified: false` 再跑一次。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use sdw_app::ports::SourceSearcher;
use sdw_app::sources::{SourceScore, SourceSite};

const BENCH_QUERY_LIMIT: usize = 10;

pub async fn run(query: &str, samples: usize) -> anyhow::Result<()> {
    let catalog = crate::bootstrap::load_source_catalog();
    let searchers: BTreeMap<String, Arc<dyn SourceSearcher>> =
        crate::bootstrap::build_source_searchers()
            .into_iter()
            .map(|searcher| (searcher.site_id().to_string(), searcher))
            .collect();
    println!(
        "sources bench: query={query:?} samples={} sites={}",
        samples.max(1),
        catalog.sites().len()
    );

    let mut scores = Vec::with_capacity(catalog.sites().len());
    for site in catalog.sites() {
        let score = bench_site(site, searchers.get(&site.id), query, samples.max(1)).await;
        println!(
            "  {:<12} {:<12} p95={:>5}ms items={:<3} total={:<5} {}",
            score.site,
            if score.unverified {
                "unverified"
            } else {
                "measured"
            },
            score.p95_ms,
            score.items,
            score.total,
            score.why.first().cloned().unwrap_or_default()
        );
        scores.push(score);
    }

    let path = write(&scores)?;
    println!("写入 {}", path.display());
    Ok(())
}

async fn bench_site(
    site: &SourceSite,
    searcher: Option<&Arc<dyn SourceSearcher>>,
    query: &str,
    samples: usize,
) -> SourceScore {
    let mut score = SourceScore {
        site: site.id.clone(),
        label: site.name.clone(),
        ruler: "source-search".into(),
        checked_at: now_secs().to_string(),
        ..SourceScore::default()
    };

    if let Some(env) = &site.auth_env {
        if std::env::var(env)
            .map(|value| value.trim().is_empty())
            .unwrap_or(true)
        {
            score.unverified = true;
            score
                .why
                .push(format!("缺 key：{env}（只能由用户自己粘贴）"));
            return score;
        }
    }
    let Some(searcher) = searcher else {
        score.unverified = true;
        score.why.push("v2 还没接这个站的搜索适配器".into());
        return score;
    };

    let mut latencies = Vec::with_capacity(samples);
    let mut items = 0usize;
    let mut last_error = None;
    for _ in 0..samples {
        let started = Instant::now();
        match searcher.search(query, None, BENCH_QUERY_LIMIT).await {
            Ok(hits) => {
                latencies.push(started.elapsed().as_millis() as u64);
                items = items.max(hits.len());
            }
            Err(error) => last_error = Some(error),
        }
    }

    score.samples = latencies.len();
    score.items = items;
    if latencies.is_empty() {
        score.unverified = true;
        score.why.push(format!(
            "连不上或请求失败：{}",
            last_error.unwrap_or_else(|| "未知错误".into())
        ));
        return score;
    }
    latencies.sort_unstable();
    // 样本少时 95 分位退化为最大值，避免样本 2 个却算出「0ms」。
    score.p95_ms = *latencies.last().unwrap_or(&0);

    let total = if items == 0 {
        score.why.push("搜索无结果（可能是查询词不对）".into());
        0.0
    } else {
        let speed = speed_score(score.p95_ms);
        let coverage = (40.0 + (items.min(10) as f64) * 6.0).min(100.0);
        round1(speed * 0.4 + coverage * 0.6)
    };
    score.unverified = site.unverified || items == 0;
    if site.unverified {
        score
            .why
            .push("目录标记内容未核实（人工核对许可后改 unverified: false 再跑 bench）".into());
    }
    // 未实测不参与排名，按约定 total 归 0；真实测量值仍留在 p95/items 供排查。
    score.total = if score.unverified { 0.0 } else { total };
    score.grade = if score.unverified {
        String::new()
    } else {
        grade(total).into()
    };
    score
}

fn speed_score(p95_ms: u64) -> f64 {
    if p95_ms <= 400 {
        100.0
    } else if p95_ms >= 6000 {
        0.0
    } else {
        (6000 - p95_ms) as f64 / 5600.0 * 100.0
    }
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn grade(total: f64) -> &'static str {
    if total >= 85.0 {
        "A"
    } else if total >= 70.0 {
        "B"
    } else if total >= 55.0 {
        "C"
    } else {
        "D"
    }
}

fn write(scores: &[SourceScore]) -> anyhow::Result<PathBuf> {
    let home = std::env::var("SDW_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(".sdw"));
    let dir = home.join("state");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("sources-score.json");
    let body = serde_json::json!({
        "sites": scores,
        "bench": {
            "ruler": "source-search",
            "at": now_secs(),
        }
    });
    std::fs::write(&path, serde_json::to_string_pretty(&body)?)?;
    Ok(path)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_curve_and_grades_are_monotonic() {
        assert_eq!(speed_score(100), 100.0);
        assert_eq!(speed_score(6000), 0.0);
        assert!(speed_score(800) > speed_score(2000));
        assert_eq!(grade(90.0), "A");
        assert_eq!(grade(75.0), "B");
        assert_eq!(grade(60.0), "C");
        assert_eq!(grade(10.0), "D");
    }
}
