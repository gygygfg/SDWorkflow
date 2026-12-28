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

#[derive(Debug, Clone)]
pub(crate) struct ReferenceImage {
    pub image_url: String,
}

/// 读取执行器解析好的参考图列表。`options.reference_images` 里的顺序与提示词
/// 里的“图1/图2...”编号一致；网关按自身协议决定发送方式。
pub(crate) fn reference_images(options: &serde_json::Value) -> Vec<ReferenceImage> {
    options
        .get("reference_images")
        .and_then(serde_json::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let image_url = item.get("image_url")?.as_str()?.trim().to_string();
                    if image_url.is_empty() {
                        return None;
                    }
                    Some(ReferenceImage { image_url })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn decode_data_url(raw: &str) -> Option<(Vec<u8>, String)> {
    let rest = raw.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    let mime = meta.split(';').next().unwrap_or("application/octet-stream");
    if !meta.contains(";base64") {
        return None;
    }
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(payload.trim())
        .ok()?;
    Some((bytes, mime.to_string()))
}
