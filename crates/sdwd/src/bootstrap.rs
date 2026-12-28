use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sdw_adapters::{
    load_budget, CompositeGateway, ConfigRouteResolver, ConfigToolApprovalPolicy, CostHub,
    EventBus, FfmpegComposer, HttpModelFetcher, LocalBlobStore, LocalPackWriter, PricingEstimator,
    ScheduledModelGateway, ThumbnailCache, ToolApprovalHub, UserAskHub, ZipPackReader,
};
use sdw_app::agent::{AgentJobNotifier, AgentService};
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
use sdw_app::episode::EpisodeService;
use sdw_app::export::ExportService;
use sdw_app::job::JobService;
use sdw_app::library::{BuiltinLibrary, ResourceCardService};
use sdw_app::model_executor::ModelExecutor;
use sdw_app::models::{self, ModelService};
use sdw_app::pack::PackService;
use sdw_app::platform::{PlatformCatalog, PlatformService};
use sdw_app::ports::{
    AgentModel, BlobStore, DeviceEnvironment, JobExecutor, ModelGateway, PackWriter, Thumbnailer,
    VideoComposer,
};
use sdw_app::project::ProjectService;
use sdw_app::prompt::{PromptRefiner, PromptService};
use sdw_app::review::ReviewService;
use sdw_app::review_check::{ReviewAutoCheckService, ReviewAutoCheckTracker};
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

use crate::state::{AppState, ModelDownloadState, TestTempRoot};

pub const VERSION: &str = env!("SDW_VERSION");
/// 本次构建时间（UTC ISO8601），用于忽略发布时间早于当前构建的旧更新清单。
pub const BUILD_AT: &str = env!("SDW_BUILD_AT");

pub struct BuildStateArgs<'a> {
    pub db: Arc<Db>,
    pub events: Arc<EventBus>,
    pub blobs: Arc<dyn BlobStore>,
    pub thumbnails: Arc<dyn Thumbnailer>,
    pub pack_writer: Arc<dyn PackWriter>,
    pub video_composer: Arc<dyn VideoComposer>,
    pub config_defaults: Arc<BTreeMap<String, Value>>,
    pub token: Option<String>,
    pub home: &'a Path,
    pub device_env: Arc<dyn DeviceEnvironment>,
    pub require_device_auth_remote: bool,
}

/// 组合根：数据库、事件总线、二进制存储、各域服务在这里装配。
pub fn build_state(args: BuildStateArgs<'_>) -> Result<Arc<AppState>, StoreError> {
    let BuildStateArgs {
        db,
        events,
        blobs,
        thumbnails,
        pack_writer,
        video_composer,
        config_defaults,
        token,
        home,
        device_env,
        require_device_auth_remote,
    } = args;
    let schema_version = db.schema_version()?;
    let builtins = Arc::new(BuiltinLibrary::load().map_err(StoreError::Data)?);

    let branches = Arc::new(BranchService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        events.clone(),
    ));
    let projects = Arc::new(
        ProjectService::new(db.clone(), db.clone(), db.clone(), events.clone())
            .with_default_root(home.join("projects"))
            .with_storage_root(home.to_path_buf()),
    );
    let review_check_tracker = Arc::new(ReviewAutoCheckTracker::new(
        db.clone(),
        db.clone(),
        events.clone(),
    ));
    let agent_job_notifier = Arc::new(AgentJobNotifier::new(db.clone(), events.clone()));
    let jobs = Arc::new(
        JobService::new(db.clone(), events.clone())
            .with_terminal_hook(review_check_tracker.clone())
            .with_terminal_hook(agent_job_notifier.clone()),
    );
    let episodes = Arc::new(EpisodeService::new(db.clone(), db.clone(), events.clone()));
    let model_mirror = std::env::var("SDW_MODEL_MIRROR")
        .ok()
        .and_then(|value| sdw_domain::models::Mirror::parse(&value))
        .unwrap_or_default();
    let models = Arc::new(
        ModelService::new(load_model_manifest(), models_root(home))
            .with_mirror(model_mirror)
            .with_fetcher(Arc::new(HttpModelFetcher::new())),
    );
    sdw_store::seed_model_config_defaults(&db, &config_defaults)?;
    sdw_store::backfill_model_config(&db)?;
    let config = Arc::new(ConfigService::new(
        db.clone(),
        db.clone(),
        events.clone(),
        config_defaults,
    ));
    let review_auto_check = Arc::new(ReviewAutoCheckService::new(
        config.clone(),
        jobs.clone(),
        db.clone(),
        db.clone(),
        events.clone(),
    ));
    let assets = Arc::new(
        AssetService::new(
            db.clone(),
            db.clone(),
            blobs.clone(),
            thumbnails,
            Arc::new(sdw_adapters::FfmpegMediaProbe::new()),
            events.clone(),
        )
        .with_review_auto_check(review_auto_check.clone()),
    );
    let analysis = Arc::new(AnalysisService::new(
        db.clone(),
        assets.clone(),
        Arc::new(sdw_adapters::FfmpegShotDetector::new()),
    ));
    let timeline = Arc::new(TimelineService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        events.clone(),
    ));
    let asr = Arc::new(AsrService::new(db.clone(), timeline.clone()));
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
    let characters = Arc::new(
        CharacterService::new(db.clone(), db.clone(), db.clone(), events.clone())
            .with_builtins(builtins.clone()),
    );
    let prompts = Arc::new(PromptService::new());
    let model_availability = sdw_adapters::ModelAvailabilityStore::new(home);
    let routes = Arc::new(
        ConfigRouteResolver::new(config.clone())
            .with_home(home)
            .with_availability(model_availability.clone()),
    );
    let gateway = Arc::new(
        ScheduledModelGateway::new(Arc::new(CompositeGateway::new()))
            .with_availability(model_availability.clone()),
    );
    let model_gateway: Arc<dyn ModelGateway> = gateway.clone();
    let agent_model: Arc<dyn AgentModel> = gateway;
    let tools = Arc::new(
        ToolRegistry::new(
            projects.clone(),
            jobs.clone(),
            prompts.clone(),
            config.clone(),
            db.clone(),
            home,
        )
        .with_model_availability(model_availability.clone()),
    );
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
    let cards = Arc::new(ResourceCardService::new(
        db.clone(),
        db.clone(),
        db.clone(),
        styles.clone(),
        builtins.clone(),
        events.clone(),
    ));
    let billing = Arc::new(BillingService::new(db.clone(), db.clone()));
    let costs = Arc::new(
        CostService::new(
            Arc::new(PricingEstimator::load()),
            Arc::new(CostHub::new(events.clone())),
            db.clone(),
            load_budget(),
        )
        .with_config(config.clone()),
    );
    let user_asks: Arc<dyn sdw_app::ports::UserAskGate> = Arc::new(UserAskHub::new(events.clone()));
    let prompt_refiner = Arc::new(
        PromptRefiner::new(routes.clone(), model_gateway.clone(), costs.clone())
            .with_user_asks(user_asks.clone()),
    );
    let reviews = Arc::new(
        ReviewService::new(db.clone(), db.clone(), events.clone())
            .with_rework_parameters(db.clone(), prompt_refiner.clone())
            .with_job_service(jobs.clone()),
    );
    let agent = Arc::new(
        AgentService::new(
            db.clone(),
            db.clone(),
            routes.clone(),
            agent_model,
            tools,
            costs.clone(),
            events.clone(),
        )
        .with_tool_approval(
            Arc::new(ToolApprovalHub::new(events.clone())),
            Arc::new(ConfigToolApprovalPolicy::new(config.clone())),
        )
        .with_user_asks(user_asks.clone(), cards.clone())
        .with_error_logger(|event, fields| {
            crate::logging::log(crate::logging::Level::Error, event, fields);
        }),
    );
    let model_executor = Arc::new(
        ModelExecutor::new(routes.clone(), model_gateway, assets.clone(), costs.clone())
            .with_project_context(db.clone(), characters.clone(), cards.clone())
            .with_prompt_sessions(db.clone())
            .with_prompt_user_asks(user_asks.clone())
            .with_asset_source(assets.clone())
            .with_home(home.to_path_buf())
            .with_video_tools(
                Arc::new(sdw_adapters::FfmpegShotDetector::new()),
                Arc::new(sdw_adapters::FfmpegFrameExtractor::new()),
            ),
    );
    let worker = Arc::new(
        JobWorker::new(db.clone(), model_executor.clone(), events.clone())
            .with_terminal_hook(review_check_tracker)
            .with_terminal_hook(agent_job_notifier),
    );
    let workflow_executor: Arc<dyn JobExecutor> = model_executor.clone();
    let workflows = Arc::new(
        WorkflowService::new(
            db.clone(),
            db.clone(),
            db.clone(),
            workflow_executor,
            events.clone(),
        )
        .with_builtins(builtins),
    );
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
        cards,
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
        prompt_refiner,
        worker,
        workflows,
        devices,
        episodes,
        relay: Arc::new(crate::relay::RelayRuntime::default()),
        p2p: Arc::new(crate::p2p::P2pRuntime::default()),
        events,
        token: token.filter(|t| !t.trim().is_empty()),
        update,
        version: VERSION,
        schema_version,
        started_at_ms: sdw_domain::time::now_ms(),
        started: std::time::Instant::now(),
        test_root: None,
        db,
        home: home.to_path_buf(),
        model_availability,
        require_device_auth_remote,
        model_downloads: Arc::new(std::sync::Mutex::new(std::collections::HashMap::<
            String,
            ModelDownloadState,
        >::new())),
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
    let mut state = build_state(BuildStateArgs {
        db,
        events,
        blobs,
        thumbnails: thumbs,
        pack_writer,
        video_composer,
        config_defaults: Arc::new(BTreeMap::new()),
        token: token.map(str::to_string),
        home: &root,
        device_env: Arc::new(TestDeviceEnvironment {
            fingerprint: fingerprint.map(str::to_string),
            https_base_url: https_base_url.map(str::to_string),
        }),
        require_device_auth_remote: false,
    })
    .expect("test state");
    let state_mut = Arc::get_mut(&mut state).expect("new test state is uniquely owned");
    // 集成测试不使用外部文本模型；生产状态仍在 build_state 中装配审阅返工 AI。
    state_mut.reviews = Arc::new(
        ReviewService::new(
            state_mut.db.clone(),
            state_mut.db.clone(),
            state_mut.events.clone(),
        )
        .with_job_service(state_mut.jobs.clone()),
    );
    state_mut.test_root = Some(TestTempRoot::new(root));
    state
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
