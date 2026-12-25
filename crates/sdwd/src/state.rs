use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use sdw_adapters::EventBus;
use sdw_app::adobe::AdobeService;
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
use sdw_app::episode::EpisodeService;
use sdw_app::export::ExportService;
use sdw_app::job::JobService;
use sdw_app::models::ModelService;
use sdw_app::pack::PackService;
use sdw_app::platform::PlatformService;
use sdw_app::project::ProjectService;
use sdw_app::prompt::{PromptRefiner, PromptService};
use sdw_app::review::ReviewService;
use sdw_app::source_import::SourceImportService;
use sdw_app::source_search::SourceSearchService;
use sdw_app::sources::SourceService;
use sdw_app::timeline::TimelineService;
use sdw_app::worker::JobWorker;
use sdw_app::workflow::WorkflowService;
use sdw_store::Db;

#[derive(Debug, Clone, Default)]
pub struct ModelDownloadState {
    pub downloading: bool,
    pub error: Option<String>,
}

#[derive(Debug)]
pub(crate) struct TestTempRoot(PathBuf);

impl TestTempRoot {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self(path)
    }
}

impl Drop for TestTempRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 每个请求可见的服务集合。刻意按域拆开，而不是一个几十字段的 `AppState`。
pub struct AppState {
    pub projects: Arc<ProjectService>,
    pub branches: Arc<BranchService>,
    pub assets: Arc<AssetService>,
    pub analysis: Arc<AnalysisService>,
    pub jobs: Arc<JobService>,
    pub models: Arc<ModelService>,
    pub asr: Arc<AsrService>,
    pub agent: Arc<AgentService>,
    pub costs: Arc<CostService>,
    pub billing: Arc<BillingService>,
    pub blockout: Arc<BlockoutService>,
    pub characters: Arc<CharacterService>,
    pub styles: Arc<sdw_app::styles::StyleCatalog>,
    pub cards: Arc<sdw_app::library::ResourceCardService>,
    pub config: Arc<ConfigService>,
    pub timeline: Arc<TimelineService>,
    pub reviews: Arc<ReviewService>,
    pub sources: Arc<SourceService>,
    pub platforms: Arc<PlatformService>,
    pub source_search: Arc<SourceSearchService>,
    pub source_import: Arc<SourceImportService>,
    pub packs: Arc<PackService>,
    pub exports: Arc<ExportService>,
    pub adobe: Arc<AdobeService>,
    pub prompts: Arc<PromptService>,
    pub prompt_refiner: Arc<PromptRefiner>,
    pub worker: Arc<JobWorker>,
    pub workflows: Arc<WorkflowService>,
    pub devices: Arc<sdw_app::device::DeviceService>,
    pub episodes: Arc<EpisodeService>,
    /// 公网中转运行态（链路配置、frpc、端到端自检）。
    pub relay: Arc<crate::relay::RelayRuntime>,
    /// 公网 P2P 运行态（iroh 端点、ticket）。
    pub p2p: Arc<crate::p2p::P2pRuntime>,
    pub events: Arc<EventBus>,
    pub db: Arc<Db>,
    pub home: PathBuf,
    /// 生产运行期模型判活结果；路由、Agent 与供应商目录共用。
    pub model_availability: sdw_adapters::ModelAvailabilityStore,
    /// 自签 HTTPS 模式下，非回环请求必须携带已配对设备 token；回环桌面端仍可直接访问。
    pub require_device_auth_remote: bool,
    /// 后台本地模型安装状态，按模型 id 记录下载中/最近错误。
    pub model_downloads: Arc<std::sync::Mutex<HashMap<String, ModelDownloadState>>>,
    /// 串行化模型列表缓存刷新，避免并发打开页面重复请求和覆盖缓存。
    pub provider_models_lock: tokio::sync::Mutex<()>,
    pub token: Option<String>,
    pub update: Arc<crate::update::UpdateService>,
    pub version: &'static str,
    pub schema_version: i64,
    pub started_at_ms: i64,
    pub started: Instant,
    pub(crate) test_root: Option<TestTempRoot>,
}

impl AppState {
    pub fn uptime_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
}
