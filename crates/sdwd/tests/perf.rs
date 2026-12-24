//! 大工程性能压测（手动运行，不进入默认 `cargo test`）。
//!
//! ```bash
//! cargo test --release -p sdwd --test perf -- --ignored --nocapture
//! ```
//!
//! 覆盖：
//! - 2 万素材 / 10 万标签 / 2 万作业 / 20 万事件的工程；
//! - 分页、时间轴（1000 段）、作业列表、诊断计数、标签读写；
//! - 64 路并发混合读，检查延迟和错误率；
//! - 写路径 soak（入队/领取/完成 + 标签增删），检查不会越跑越慢。
//!
//! 预算按 release 下、内存/本地盘的实际值放宽，目的不是跑分，而是抓
//! “少索引、N+1、全表扫描、写放大”这类回归；调试构建跑会慢很多。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

use sdw_adapters::{EventBus, FfmpegComposer, LocalBlobStore, LocalPackWriter, ThumbnailCache};
use sdw_store::seed::{seed_large_project, PerfSeedOptions};
use sdw_store::Db;
use sdwd::AppState;

const BIG_ASSETS: usize = 20_000;
const SMALL_PROJECTS: usize = 49;
const LABELS_PER_ASSET: usize = 5;
const JOBS: usize = 20_000;
const EVENTS: usize = 200_000;
const TIMELINE_CLIPS: usize = 1_000;

fn temp_home() -> PathBuf {
    std::env::temp_dir().join(format!("sdw-perf-{}", Uuid::now_v7()))
}

fn seeded_state() -> (Router, Arc<AppState>, PathBuf, String) {
    let home = temp_home();
    std::fs::create_dir_all(&home).unwrap();
    let db = Arc::new(Db::open(home.join("sdw.db")).expect("file db"));
    let options = PerfSeedOptions {
        assets: BIG_ASSETS,
        labels_per_asset: LABELS_PER_ASSET,
        jobs: JOBS,
        events: EVENTS,
        small_projects: SMALL_PROJECTS,
    };
    let timeline_json = serde_json::to_string(&timeline_doc()).unwrap();
    let project = seed_large_project(&db, options, &timeline_json).expect("seed");

    let state = sdwd::bootstrap::build_state(sdwd::bootstrap::BuildStateArgs {
        db,
        events: Arc::new(EventBus::default()),
        blobs: Arc::new(LocalBlobStore::new(&home)),
        thumbnails: Arc::new(ThumbnailCache::new(&home)),
        pack_writer: Arc::new(LocalPackWriter::new(&home)),
        video_composer: Arc::new(FfmpegComposer::new(&home)),
        config_defaults: Arc::new(BTreeMap::new()),
        token: None,
        home: &home,
        device_env: Arc::new(sdwd::device_env::LocalDeviceEnvironment::new(
            home.clone(),
            None,
        )),
        require_device_auth_remote: false,
    })
    .expect("state");
    (sdwd::http::router(state.clone()), state, home, project)
}

fn timeline_doc() -> Value {
    let clips: Vec<Value> = (0..TIMELINE_CLIPS)
        .map(|i| {
            json!({
                "id": Uuid::now_v7().to_string(),
                "start_ms": i as i64 * 3000,
                "duration_ms": 3000,
                "label": format!("shot {i}"),
                "asset_id": null,
                "transition": {"kind": "cut", "duration_ms": 0}
            })
        })
        .collect();
    json!({
        "fps": 30,
        "width": 1920,
        "height": 1080,
        "tracks": [{"id": "video-1", "kind": "video", "clips": clips}]
    })
}

async fn call(
    router: &Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Vec<u8>) {
    let mut req = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(value) => {
            req = req.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let resp = router
        .clone()
        .oneshot(req.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap()
        .to_vec();
    (status, bytes)
}

fn percentile(samples: &mut [Duration], p: f64) -> Duration {
    samples.sort();
    let index = ((samples.len() as f64 - 1.0) * p).round() as usize;
    samples[index]
}

struct Report {
    name: &'static str,
    samples: Vec<Duration>,
}

impl Report {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            samples: Vec::new(),
        }
    }

    fn push(&mut self, elapsed: Duration) {
        self.samples.push(elapsed);
    }

    fn finish(mut self, budget: Duration) {
        let max = self.samples.iter().copied().max().unwrap();
        let p50 = percentile(&mut self.samples, 0.50);
        let p95 = percentile(&mut self.samples, 0.95);
        println!(
            "{:<28} n={:<5} p50={:>7.2}ms p95={:>7.2}ms max={:>7.2}ms",
            self.name,
            self.samples.len(),
            p50.as_secs_f64() * 1000.0,
            p95.as_secs_f64() * 1000.0,
            max.as_secs_f64() * 1000.0
        );
        assert!(
            p95 <= budget,
            "{} p95 {:?} 超过预算 {:?}",
            self.name,
            p95,
            budget
        );
    }
}

async fn timed_read(router: &Router, name: &'static str, uri: &str, rounds: usize, budget_ms: u64) {
    let mut report = Report::new(name);
    for _ in 0..rounds {
        let start = Instant::now();
        let (status, _) = call(router, Method::GET, uri, None).await;
        assert_eq!(status, StatusCode::OK, "{name} {uri}");
        report.push(start.elapsed());
    }
    report.finish(Duration::from_millis(budget_ms));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "性能压测：cargo test --release -p sdwd --test perf -- --ignored --nocapture"]
async fn large_project_requests_stay_within_budget() {
    let (router, state, home, project) = seeded_state();

    // 基本正确性：分页、标签、时间轴、作业、诊断。
    let (status, body) = call(
        &router,
        Method::GET,
        &format!("/api/v1/projects/{project}/assets?limit=200"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let page: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(page["data"].as_array().unwrap().len(), 200);
    let cursor = page["meta"]["next_cursor"].as_str().expect("next cursor");

    let (status, body) = call(&router, Method::GET, "/api/v1/diagnostics", None).await;
    assert_eq!(status, StatusCode::OK);
    let diag: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(diag["data"]["counts"]["assets"], BIG_ASSETS as i64);
    assert_eq!(diag["data"]["counts"]["jobs_queued"], (JOBS / 5) as i64);
    assert!(diag["data"]["db_size_bytes"].as_u64().unwrap() > 0);

    timed_read(
        &router,
        "projects.list",
        "/api/v1/projects?limit=200",
        20,
        50,
    )
    .await;
    timed_read(
        &router,
        "assets.list.first",
        &format!("/api/v1/projects/{project}/assets?limit=200"),
        20,
        80,
    )
    .await;
    timed_read(
        &router,
        "assets.list.cursor",
        &format!("/api/v1/projects/{project}/assets?limit=200&cursor={cursor}"),
        20,
        80,
    )
    .await;
    timed_read(
        &router,
        "timeline.get.1000clips",
        &format!("/api/v1/projects/{project}/timeline"),
        20,
        150,
    )
    .await;
    timed_read(
        &router,
        "jobs.list.200",
        &format!("/api/v1/jobs?project_id={project}&limit=200"),
        20,
        120,
    )
    .await;
    timed_read(
        &router,
        "diagnostics.counts",
        "/api/v1/diagnostics",
        10,
        300,
    )
    .await;

    // 标签读写：确认有索引、没有每次全表扫。
    let (status, body) = call(
        &router,
        Method::GET,
        &format!("/api/v1/projects/{project}/assets?limit=1"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let body: Value = serde_json::from_slice(&body).unwrap();
    let asset_id = body["data"][0]["id"].as_str().unwrap().to_string();

    timed_read(
        &router,
        "asset.labels.get",
        &format!("/api/v1/assets/{asset_id}/labels"),
        50,
        30,
    )
    .await;

    let mut label_write = Report::new("asset.labels.system_write");
    for _ in 0..100 {
        let start = Instant::now();
        let (status, _) = call(
            &router,
            Method::POST,
            &format!("/api/v1/assets/{asset_id}/trash"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = call(
            &router,
            Method::POST,
            &format!("/api/v1/assets/{asset_id}/restore"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        label_write.push(start.elapsed());
    }
    label_write.finish(Duration::from_millis(40));

    // 并发混合读：64 路 × 20 次，覆盖列表/时间轴/诊断/标签。
    let uris = vec![
        format!("/api/v1/projects/{project}/assets?limit=50"),
        format!("/api/v1/projects/{project}/timeline"),
        format!("/api/v1/assets/{asset_id}/labels"),
        "/api/v1/diagnostics".to_string(),
        "/api/v1/projects?limit=50".to_string(),
    ];
    let started = Instant::now();
    let mut tasks = Vec::new();
    for worker in 0..64 {
        let router = router.clone();
        let uris = uris.clone();
        tasks.push(tokio::spawn(async move {
            let mut latencies = Vec::with_capacity(20);
            for round in 0..20 {
                let uri = &uris[(worker + round) % uris.len()];
                let start = Instant::now();
                let (status, _) = call(&router, Method::GET, uri, None).await;
                latencies.push(start.elapsed());
                assert_eq!(status, StatusCode::OK, "concurrent GET {uri}");
            }
            latencies
        }));
    }
    let mut all = Vec::new();
    for task in tasks {
        all.extend(task.await.unwrap());
    }
    let mut report = Report::new("concurrency.64x20");
    for sample in all {
        report.push(sample);
    }
    report.finish(Duration::from_millis(400));
    println!("concurrency total: {:.2}s", started.elapsed().as_secs_f64());

    // 写 soak：2000 次作业入队 → 领取 → 完成，确认不会越写越慢/写放大。
    let mut soak = Report::new("soak.job.cycle");
    for i in 0..2000 {
        let start = Instant::now();
        let (status, body) = call(
            &router,
            Method::POST,
            "/api/v1/jobs",
            Some(json!({"project_id": project, "kind": "image", "input": {"prompt": format!("soak {i}")}})),
        )
        .await;
        assert!(status.is_success(), "create job: {status}");
        let job_id = serde_json::from_slice::<Value>(&body).unwrap()["data"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (status, _) = call(
            &router,
            Method::POST,
            &format!("/api/v1/jobs/{job_id}/claim"),
            None,
        )
        .await;
        assert!(status.is_success(), "claim job: {status}");
        let (status, _) = call(
            &router,
            Method::POST,
            &format!("/api/v1/jobs/{job_id}/complete"),
            Some(json!({"output": {"ok": true}})),
        )
        .await;
        assert!(status.is_success(), "complete job: {status}");
        soak.push(start.elapsed());
    }
    soak.finish(Duration::from_millis(120));

    // 长稳压测：默认 15 秒混合读写，SDW_PERF_SOAK_SECS 可调（0 = 跳过）。
    let soak_secs: u64 = std::env::var("SDW_PERF_SOAK_SECS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(15);
    let mut soak_jobs = 0u64;
    if soak_secs > 0 {
        soak_jobs = soak_long(&router, &project, &asset_id, soak_secs).await;
    }

    // 收尾：数据库文件大小和一致性。
    let size = std::fs::metadata(home.join("sdw.db")).unwrap().len()
        + std::fs::metadata(home.join("sdw.db-wal"))
            .map(|m| m.len())
            .unwrap_or(0);
    let counts = state
        .db
        .with_conn(|conn| {
            let assets: i64 = conn.query_row("SELECT COUNT(*) FROM asset", [], |r| r.get(0))?;
            let labels: i64 = conn.query_row(
                "SELECT COUNT(*) FROM asset_label WHERE removed_at IS NULL",
                [],
                |r| r.get(0),
            )?;
            let jobs: i64 = conn.query_row("SELECT COUNT(*) FROM job", [], |r| r.get(0))?;
            Ok((assets, labels, jobs))
        })
        .unwrap();
    println!(
        "db={}MB assets={} active_labels={} jobs={}",
        size / 1024 / 1024,
        counts.0,
        counts.1,
        counts.2
    );
    assert_eq!(counts.0, BIG_ASSETS as i64);
    assert_eq!(counts.2, (JOBS + 2000) as i64 + soak_jobs as i64);

    let wal = std::fs::metadata(home.join("sdw.db-wal"))
        .map(|meta| meta.len())
        .unwrap_or(0);
    assert!(
        wal < 32 * 1024 * 1024,
        "WAL 超过 32MB：{wal}，说明 checkpoint 没有生效"
    );
    std::fs::remove_dir_all(&home).ok();
}

fn rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("VmRSS:"))
                .and_then(|line| line.split_whitespace().nth(1)?.parse().ok())
        })
        .unwrap_or(0)
}

async fn soak_long(router: &Router, project: &str, asset_id: &str, seconds: u64) -> u64 {
    let started = Instant::now();
    let deadline = started + Duration::from_secs(seconds);
    let rss_start = rss_kb();
    let mut samples = Vec::new();
    let mut requests = 0u64;
    let mut round = 0usize;

    while Instant::now() < deadline {
        let start = Instant::now();
        let (status, body) = call(
            router,
            Method::POST,
            "/api/v1/jobs",
            Some(json!({
                "project_id": project,
                "kind": "image",
                "input": {"prompt": format!("soak-long {round}")}
            })),
        )
        .await;
        assert!(status.is_success(), "soak create: {status}");
        requests += 1;
        let job_id = serde_json::from_slice::<Value>(&body).unwrap()["data"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (status, _) = call(
            router,
            Method::POST,
            &format!("/api/v1/jobs/{job_id}/claim"),
            None,
        )
        .await;
        assert!(status.is_success(), "soak claim: {status}");
        let (status, _) = call(
            router,
            Method::POST,
            &format!("/api/v1/jobs/{job_id}/complete"),
            Some(json!({"output": {"ok": true}})),
        )
        .await;
        assert!(status.is_success(), "soak complete: {status}");
        requests += 2;

        // 系统标签写入/移除（回收站与恢复走真实业务入口）。
        let (status, _) = call(
            router,
            Method::POST,
            &format!("/api/v1/assets/{asset_id}/trash"),
            None,
        )
        .await;
        assert!(status.is_success(), "soak label add: {status}");
        let (status, _) = call(
            router,
            Method::POST,
            &format!("/api/v1/assets/{asset_id}/restore"),
            None,
        )
        .await;
        assert!(status.is_success(), "soak label remove: {status}");
        requests += 2;

        if round.is_multiple_of(10) {
            let (status, _) = call(
                router,
                Method::GET,
                &format!("/api/v1/projects/{project}/timeline"),
                None,
            )
            .await;
            assert!(status.is_success(), "soak timeline: {status}");
            let (status, _) = call(router, Method::GET, "/api/v1/diagnostics", None).await;
            assert!(status.is_success(), "soak diagnostics: {status}");
            requests += 2;
        }
        samples.push(start.elapsed());
        round += 1;
    }

    let elapsed = started.elapsed();
    let rss_end = rss_kb();
    let growth = rss_end.saturating_sub(rss_start);
    let mut report = Report::new("soak.mixed.long");
    for sample in samples {
        report.push(sample);
    }
    report.finish(Duration::from_millis(250));
    println!(
        "soak: {:.0}s requests={} {:.1} req/s rss {}MB -> {}MB (+{}MB)",
        elapsed.as_secs_f64(),
        requests,
        requests as f64 / elapsed.as_secs_f64(),
        rss_start / 1024,
        rss_end / 1024,
        growth / 1024
    );
    assert!(
        growth < 256 * 1024,
        "长稳 RSS 增长 {}MB，疑似泄漏",
        growth / 1024
    );
    round as u64
}
