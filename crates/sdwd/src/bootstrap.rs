use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sdw_adapters::{
    load_budget, CompositeGateway, ConfigRouteResolver, ConfigToolApprovalPolicy, CostHub,
    EventBus, FfmpegComposer, LocalBlobStore, LocalPackWriter, PricingEstimator, ThumbnailCache,
    ToolApprovalHub, ZipPackReader,
};
use sdw_app::agent::AgentService;
use sdw_app::analysis::AnalysisService;
use sdw_app::asr::AsrService;
use sdw_app::asset::AssetService;
use sdw_app::billing::BillingService;
use sdw_app::blockout::BlockoutService;
use sdw_app::branch::BranchService;
use sdw_app::character::CharacterService;
use sdw_app::config::ConfigService;
use sdw_app::cost::CostService;
use sdw_app::device::DeviceService;
use sdw_app::export::ExportService;
use sdw_app::job::JobService;
use sdw_app::model_executor::ModelExecutor;
use sdw_app::models::{self, ModelService};
use sdw_app::pack::PackService;
use sdw_app::platform::{PlatformCatalog, PlatformService};
use sdw_app::ports::{
    BlobStore, DeviceEnvironment, JobExecutor, PackWriter, Thumbnailer, VideoComposer,
};
use sdw_app::project::ProjectService;
use sdw_app::prompt::PromptService;
use sdw_app::review::ReviewService;
use sdw_app::source_import::SourceImportService;
use sdw_app::source_search::SourceSearchService;
use sdw_app::sources::{SourceCatalog, SourceService};
use sdw_app::styles::StyleCatalog;
use sdw_app::timeline::TimelineService;
use sdw_app::worker::JobWorker;
use sdw_app::workflow::WorkflowService;
use sdw_store::{Db, StoreError};
use sdw_tools::ToolRegistry;
use serde_json::Value;

use crate::state::AppState;

pub const VERSION: &str = env!("SDW_VERSION");

/// 组合根：数据库、事件总线、二进制存储、各域服务在这里装配。
pub fn build_state(
    db: Arc<Db>,
    events: Arc<EventBus>,
    blobs: Arc<dyn BlobStore>,
    thumbnails: Arc<dyn Thumbnailer>,
    pack_writer: Arc<dyn PackWriter>,
    video_composer: Arc<dyn VideoComposer>,
    config_defaults: Arc<BTreeMap<String, Value>>,
    token: Option<String>,
    home: &Path,
    device_env: Arc<dyn DeviceEnvironment>,
) -> Result<Arc<AppState>, StoreError> {
    let schema_version = db.schema_version()?;

    let branches = Arc::new(BranchService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        events.clone(),
    ));
    let projects = Arc::new(ProjectService::new(db.clone(), db.clone(), events.clone()));
    let assets = Arc::new(AssetService::new(
        db.clone(),
        db.clone(),
        blobs.clone(),
        thumbnails,
        Arc::new(sdw_adapters::FfmpegMediaProbe::new()),
        events.clone(),
    ));
    let analysis = Arc::new(AnalysisService::new(
        db.clone(),
        assets.clone(),
        Arc::new(sdw_adapters::FfmpegShotDetector::new()),
    ));
    let jobs = Arc::new(JobService::new(db.clone(), events.clone()));
    let models = Arc::new(ModelService::new(load_model_manifest(), models_root(home)));
    let config = Arc::new(ConfigService::new(
        db.clone(),
        db.clone(),
        events.clone(),
        config_defaults,
    ));
    let timeline = Arc::new(TimelineService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        events.clone(),
    ));
    let asr = Arc::new(AsrService::new(db.clone(), timeline.clone()));
    let reviews = Arc::new(ReviewService::new(db.clone(), db.clone(), events.clone()));
    let packs = Arc::new(PackService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        db.clone(),
        db.clone(),
        blobs.clone(),
        pack_writer,
        Arc::new(ZipPackReader),
        assets.clone(),
        events.clone(),
    ));
    let exports = Arc::new(ExportService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        db.clone(),
        db.clone(),
        video_composer,
        assets.clone(),
        blobs.clone(),
        events.clone(),
    ));
    let adobe = Arc::new(sdw_app::adobe::AdobeService::new(
        Arc::new(sdw_adapters::adobe::NativeAdobeCodec::new()),
        assets.clone(),
        branches.clone(),
        timeline.clone(),
        db.clone(),
        Arc::new(sdw_adapters::FfmpegFrameExtractor::new()),
    ));
    let characters = Arc::new(CharacterService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        events.clone(),
    ));
    let prompts = Arc::new(PromptService::new());
    let routes = Arc::new(ConfigRouteResolver::new(config.clone()));
    let gateway = Arc::new(CompositeGateway::new());
    let tools = Arc::new(ToolRegistry::new(
        projects.clone(),
        assets.clone(),
        jobs.clone(),
        prompts.clone(),
        timeline.clone(),
        config.clone(),
    ));
    let source_catalog = load_source_catalog();
    let source_search = Arc::new(SourceSearchService::new(
        source_catalog.clone(),
        build_source_searchers(),
    ));
    let source_import = Arc::new(SourceImportService::from_asset_service(
        source_catalog.clone(),
        db.clone(),
        assets.clone(),
        Arc::new(sdw_adapters::HttpSourceDownloader::new()),
    ));
    let blockout = Arc::new(BlockoutService::new(db.clone(), db.clone(), events.clone()));
    let sources = Arc::new(SourceService::new(source_catalog, home));
    let platforms = Arc::new(PlatformService::new(
        load_platform_catalog(),
        db.clone(),
        db.clone(),
        jobs.clone(),
        Arc::new(sdw_adapters::PlatformCdp::new()),
        events.clone(),
        home,
    ));
    let styles = Arc::new(load_style_catalog());
    let billing = Arc::new(BillingService::new(db.clone(), db.clone()));
    let costs = Arc::new(CostService::new(
        Arc::new(PricingEstimator::load()),
        Arc::new(CostHub::new(events.clone())),
        db.clone(),
        load_budget(),
    ));
    let agent = Arc::new(
        AgentService::new(
            db.clone(),
            db.clone(),
            routes.clone(),
            gateway.clone(),
            tools,
            costs.clone(),
            events.clone(),
        )
        .with_tool_approval(
            Arc::new(ToolApprovalHub::new(events.clone())),
            Arc::new(ConfigToolApprovalPolicy::new(config.clone())),
        ),
    );
    let model_executor = Arc::new(
        ModelExecutor::new(routes, gateway, assets.clone(), costs.clone())
            .with_asset_source(assets.clone())
            .with_video_tools(
                Arc::new(sdw_adapters::FfmpegShotDetector::new()),
                Arc::new(sdw_adapters::FfmpegFrameExtractor::new()),
            ),
    );
    let worker = Arc::new(JobWorker::new(
        db.clone(),
        model_executor.clone(),
        events.clone(),
    ));
    let workflow_executor: Arc<dyn JobExecutor> = model_executor.clone();
    let workflows = Arc::new(WorkflowService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        workflow_executor,
        events.clone(),
    ));
    // 上次进程中途退出时，遗留的 queued/running 运行不再有人推进。
    let _ = workflows.interrupt_unfinished();
    let update = crate::update::UpdateService::from_env(home.to_path_buf(), VERSION);
    let devices = Arc::new(DeviceService::new(db.clone(), device_env));

    Ok(Arc::new(AppState {
        projects,
        branches,
        assets,
        analysis,
        jobs,
        models,
        asr,
        agent,
        costs,
        billing,
        blockout,
        characters,
        config,
        timeline,
        reviews,
        sources,
        platforms,
        styles,
        source_search,
        source_import,
        packs,
        exports,
        adobe,
        prompts,
        worker,
        workflows,
        devices,
        relay: Arc::new(crate::relay::RelayRuntime::default()),
        p2p: Arc::new(crate::p2p::P2pRuntime::default()),
        events,
        token: token.filter(|t| !t.trim().is_empty()),
        update,
        version: VERSION,
        schema_version,
        started_at_ms: sdw_domain::time::now_ms(),
        started: std::time::Instant::now(),
        db,
        home: home.to_path_buf(),
        provider_models_lock: tokio::sync::Mutex::new(()),
    }))
}

/// 测试用：内存库 + 临时素材目录 + 无鉴权。
pub fn test_state() -> Arc<AppState> {
    test_state_with_token(None)
}

pub fn test_state_with_token(token: Option<&str>) -> Arc<AppState> {
    test_state_with_device(token, None, None)
}

/// 集成测试用：可以注入假的 CA 指纹 / HTTPS 地址，不依赖本机网卡。
pub fn test_state_with_device(
    token: Option<&str>,
    fingerprint: Option<&str>,
    https_base_url: Option<&str>,
) -> Arc<AppState> {
    #[derive(Default)]
    struct TestDeviceEnvironment {
        fingerprint: Option<String>,
        https_base_url: Option<String>,
    }

    impl DeviceEnvironment for TestDeviceEnvironment {
        fn ca_fingerprint(&self) -> Option<String> {
            self.fingerprint.clone()
        }

        fn https_base_url(&self) -> Option<String> {
            self.https_base_url.clone()
        }
    }

    let db = Arc::new(Db::open_in_memory().expect("memory db"));
    let events = Arc::new(EventBus::default());
    let root = std::env::temp_dir().join(format!("sdw-v2-test-{}", uuid::Uuid::new_v4()));
    let blobs = Arc::new(LocalBlobStore::new(&root));
    let thumbs = Arc::new(ThumbnailCache::new(&root));
    let pack_writer = Arc::new(LocalPackWriter::new(&root));
    let video_composer = Arc::new(FfmpegComposer::new(&root));
    build_state(
        db,
        events,
        blobs,
        thumbs,
        pack_writer,
        video_composer,
        Arc::new(BTreeMap::new()),
        token.map(str::to_string),
        &root,
        Arc::new(TestDeviceEnvironment {
            fingerprint: fingerprint.map(str::to_string),
            https_base_url: https_base_url.map(str::to_string),
        }),
    )
    .expect("test state")
}

/// 模型根目录：`SDW_MODELS_ROOT` 或 `$SDW_HOME/models`。
pub fn models_root(home: &Path) -> PathBuf {
    std::env::var_os("SDW_MODELS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("models"))
}

/// 模型清单：`SDW_MODELS_LOCK` / `config/models.lock.yaml`，没有文件时用嵌入版本。
pub fn load_model_manifest() -> sdw_domain::models::ModelManifest {
    let path = std::env::var_os("SDW_MODELS_LOCK")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("config/models.lock.yaml"));
    models::load_manifest(&path).unwrap_or_else(|_| {
        models::parse_manifest(models::EMBEDDED_MANIFEST).expect("嵌入清单必须有效")
    })
}

/// 平台目录：优先读 `SDW_PLATFORMS` / `config/platforms.yaml`，失败回退到嵌入版本。
pub fn load_platform_catalog() -> PlatformCatalog {
    let path = std::env::var_os("SDW_PLATFORMS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("config/platforms.yaml"));
    PlatformCatalog::load(&path).unwrap_or_else(|_| {
        PlatformCatalog::from_yaml(sdw_app::platform::EMBEDDED_PLATFORMS)
            .expect("嵌入的 platforms.yaml 必须能解析")
    })
}

/// 素材源目录：优先读 `SDW_SOURCES` / `config/sources.yaml`，失败回退到嵌入版本。
pub fn load_source_catalog() -> SourceCatalog {
    let path = std::env::var_os("SDW_SOURCES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("config/sources.yaml"));
    SourceCatalog::load(&path).unwrap_or_else(|_| {
        SourceCatalog::from_yaml(sdw_app::sources::EMBEDDED_CATALOG)
            .expect("嵌入的 sources.yaml 必须能解析")
    })
}

/// 免 key 的站总是装上；需要 key 的站只在环境变量有值时装上（key 不进日志/接口）。
/// 风格库：优先 `SDW_STYLES` / `config/styles.yaml`，失败回退嵌入版本。
pub fn load_style_catalog() -> StyleCatalog {
    let path = std::env::var_os("SDW_STYLES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("config/styles.yaml"));
    StyleCatalog::load(&path).unwrap_or_else(|_| {
        StyleCatalog::from_yaml(sdw_app::styles::EMBEDDED_STYLES)
            .expect("嵌入的 styles.yaml 必须能解析")
    })
}

pub fn build_source_searchers() -> Vec<Arc<dyn sdw_app::ports::SourceSearcher>> {
    use sdw_adapters::{OpenverseSearcher, PexelsSearcher, PixabaySearcher, WikimediaSearcher};
    let mut searchers: Vec<Arc<dyn sdw_app::ports::SourceSearcher>> = vec![
        Arc::new(OpenverseSearcher::new()),
        Arc::new(WikimediaSearcher::new()),
    ];
    if let Ok(key) = std::env::var("PEXELS_API_KEY") {
        if !key.trim().is_empty() {
            searchers.push(Arc::new(PexelsSearcher::new(key)));
        }
    }
    if let Ok(key) = std::env::var("PIXABAY_API_KEY") {
        if !key.trim().is_empty() {
            searchers.push(Arc::new(PixabaySearcher::new(key)));
        }
    }
    searchers
}

/// 读取 `config/defaults.yaml`：顶层 kind → 第二层 name → 值。
pub fn load_config_defaults(path: &Path) -> BTreeMap<String, Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    let Ok(Value::Object(top)) = serde_yaml::from_str::<Value>(&text) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (kind, names) in top {
        if let Value::Object(names) = names {
            for (name, value) in names {
                out.insert(format!("{kind}/{name}"), value);
            }
        }
    }
    out
}
