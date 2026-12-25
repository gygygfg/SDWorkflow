//! SDWorkflow v2 基础设施适配器。

/// 创建子进程命令；Windows 上统一加 `CREATE_NO_WINDOW`，避免 GUI 子系统进程
/// 调用 ffmpeg/ffprobe 等控制台程序时反复闪出黑色命令行窗口。
pub fn hidden_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let command = std::process::Command::new(program);
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut command = command;
        command.creation_flags(CREATE_NO_WINDOW);
        command
    };
    command
}

pub mod adobe;
pub mod ark;
pub mod bailian;
pub mod blobs;
pub mod budget;
pub mod comfy_workflows;
pub mod comfyui;
pub mod composite;
pub mod cost_hub;
pub mod events;
pub mod executor;
pub mod ffmpeg;
pub mod frames;
pub mod media_probe;
pub mod minimax;
pub mod model_availability;
pub mod model_download;
mod model_route_guard;
pub mod model_routes;
pub mod model_scheduler;
pub mod openai;
pub mod pack;
pub mod platform_cdp;
pub mod pricing;
pub mod provider_catalog;
pub mod shots;
pub mod source_download;
pub mod source_search;
pub mod style_pack;
pub mod thumbs;
pub mod tool_approval;
pub mod update;
pub mod user_ask;

pub use bailian::BailianGateway;
pub use blobs::LocalBlobStore;
pub use budget::load_budget;
pub use comfyui::ComfyUiGateway;
pub use composite::CompositeGateway;
pub use cost_hub::CostHub;
pub use events::{BusEvent, EventBus};
pub use executor::UnavailableExecutor;
pub use ffmpeg::FfmpegComposer;
pub use frames::FfmpegFrameExtractor;
pub use media_probe::FfmpegMediaProbe;
pub use minimax::MiniMaxGateway;
pub use model_availability::{
    model_availability_path, ModelAvailabilitySnapshot, ModelAvailabilityStore,
};
pub use model_download::HttpModelFetcher;
pub use model_routes::ConfigRouteResolver;
pub use model_scheduler::ScheduledModelGateway;
pub use openai::OpenAiGateway;
pub use pack::{LocalPackWriter, ZipPackReader};
pub use platform_cdp::PlatformCdp;
pub use pricing::PricingEstimator;
pub use shots::FfmpegShotDetector;
pub use source_download::HttpSourceDownloader;
pub use source_search::{OpenverseSearcher, PexelsSearcher, PixabaySearcher, WikimediaSearcher};
pub use thumbs::ThumbnailCache;
pub use tool_approval::{ConfigToolApprovalPolicy, ToolApprovalHub};
pub use update::{
    resolve_update_settings, MobileUpdatePackage, UpdateClient, UpdateError, UpdateInfo,
    UpdateManifest,
};
pub use user_ask::UserAskHub;
