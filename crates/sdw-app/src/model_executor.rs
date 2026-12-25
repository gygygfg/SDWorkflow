//! 模型执行器：按配置选择模型路由，执行 text / image / video 作业。
//!
//! 安全边界：loopback 本地调用直接执行；云端调用必须经过 `CostService` 的
//! 预算/花费确认，不会静默产生云端费用。

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine as _;
use futures_util::future::join_all;
use serde_json::{json, Value};
use url::Url;

use sdw_domain::character::CharacterInput;
use sdw_domain::ids::{AgentSessionId, CharacterId, SlotId};
use sdw_domain::job::{Job, JobKind};
use sdw_domain::project::ProjectCreative;
use sdw_domain::prompt::{compile, PromptCharacter, PromptLanguage, PromptProvider, PromptRequest};

use crate::character::CharacterService;
use crate::cost::CostService;
use crate::error::AppError;
use crate::job::REVISION_ASSET_ID_KEY;
use crate::library::ResourceCardService;
use crate::ports::{
    AgentRepo, AssetBytes, AssetFileSource, DetectedShots, ExecutorError, FrameExtractor,
    GatewayError, GeneratedAssetSink, ImageEditRequest, JobExecutor, MediaCostInput, MediaRequest,
    ModelGateway, ModelRoute, ModelRouteRequirement, ModelRouteResolver, ProjectRepo, ShotDetector,
    UsageStats,
};
use crate::prompt::{
    project_context_for_refine, select_prompt_skill, PromptRefiner, PromptTarget,
    DEFAULT_PROMPT_REFINE_ROUNDS, MAX_PROMPT_REFINE_ROUNDS, PROMPT_MIN_CHARS_EXCLUSIVE,
};
use crate::review_check::{
    is_auto_check_job, parse_asset_id, REVIEW_CHECK_PROMPT, REVIEW_SAMPLE_INTERVAL_SECS,
};
use crate::styles::{fill_style_model_orders, StyleFamily};

/// 文本作业的输出上限；与花费估价的输出上限一致。
pub const MAX_JOB_OUTPUT_TOKENS: u64 = 4096;

/// 视频逐镜头 VLM 分析默认/最多抽帧数量。
pub const DEFAULT_SHOT_FRAMES: usize = 12;
pub const MAX_SHOT_FRAMES: usize = 60;

/// 白模 JSON 生成输出上限（对象多时 4096 token 容易截断）。
pub const BLOCKOUT_OUTPUT_TOKENS: u64 = 8192;

/// 图生图底图模板的硬约束：只改要求的风格/细节，不允许替换人物或改姿势。
const IMAGE_EDIT_PRESERVE_PROMPT: &str = "严格以底图为模板进行图生图：必须完整保留底图中人物的身份、脸型、五官比例、肤色、发型、发色、服饰、体型与配饰，保持人物姿势、动作、表情、视线方向、构图、机位、景别、主体位置和背景布局不变；除了修改要求明确指定的风格、材质、色彩、光影或局部细节外，不新增、不删除、不替换任何主体，不改变人物长相和姿势，不重新构图，不把画面改写成另一张人物设定图，仅允许按要求改变画风、材质、色彩与光影，输出保持底图原有人物与姿态的完成图。";
const IMAGE_EDIT_PRESERVE_PROMPT_EXTRA: &str = "只调整画风与渲染细节：线条干净、轮廓清晰，色块与阴影层次柔和，肤色与发丝过渡自然，光影方向与底图一致，保留原背景和全部现有元素；严格禁止新增或改写服装、道具、背景、场景、人物、字幕、文字、水印、签名或边框，输出保持底图构图、比例和画面内容的完成图。";
const IMAGE_EDIT_PRESERVE_NEGATIVE: &str = "替换人物，改变人物身份，改变脸型五官，改变发型发色，改变服饰，改变姿势动作，改变表情，改变构图，改变机位景别，改变主体位置，改变背景布局，新增场景，更换背景，新增文字，字幕，水印，签名，边框";
const IMAGE_EDIT_REFINE_INSTRUCTION: &str = "这是图生图底图模板编辑任务：底图已经确定人物身份、脸型、发型、服饰、体型、姿势动作、表情、构图、机位、景别、主体位置和背景布局。只能补全与修改要求一致的画风、材质、色彩、光影、局部细节和画质描述；不得凭空新增人物特征、改变动作姿势、替换主体、改变背景布局或重新构图，并保留用户原始修改要求。";

struct NoAssetSource;

impl AssetFileSource for NoAssetSource {
    fn read(&self, _id: sdw_domain::ids::AssetId) -> Result<AssetBytes, AppError> {
        Err(AppError::unavailable("未装配素材读取，无法解析首帧"))
    }
}

struct NoShotDetector;

impl ShotDetector for NoShotDetector {
    fn detect(&self, _bytes: &[u8], _extension: &str) -> Result<DetectedShots, String> {
        Err("未装配镜头切分（需要 ffmpeg）".into())
    }
}

struct NoFrameExtractor;

impl FrameExtractor for NoFrameExtractor {
    fn extract(&self, _bytes: &[u8], _extension: &str, _at_s: f64) -> Result<AssetBytes, String> {
        Err("未装配抽帧（需要 ffmpeg）".into())
    }
}

struct ImportedMediaCall {
    index: u64,
    asset: sdw_domain::asset::Asset,
    mime: String,
    usage: UsageStats,
    options: Value,
}

struct MediaBatchResult {
    calls: Vec<ImportedMediaCall>,
    usage: UsageStats,
    edited: bool,
    invocations: u64,
}

struct RouteAttemptError {
    error: ExecutorError,
    fallback: bool,
}

impl RouteAttemptError {
    fn stop(error: ExecutorError) -> Self {
        Self {
            error,
            fallback: false,
        }
    }

    fn fallback(error: ExecutorError) -> Self {
        Self {
            error,
            fallback: true,
        }
    }
}

impl From<ExecutorError> for RouteAttemptError {
    fn from(error: ExecutorError) -> Self {
        Self::stop(error)
    }
}

pub struct ModelExecutor {
    routes: Arc<dyn ModelRouteResolver>,
    gateway: Arc<dyn ModelGateway>,
    assets: Arc<dyn GeneratedAssetSink>,
    costs: Arc<CostService>,
    refiner: PromptRefiner,
    projects: Option<Arc<dyn ProjectRepo>>,
    characters: Option<Arc<CharacterService>>,
    cards: Option<Arc<ResourceCardService>>,
    first_frames: Arc<dyn AssetFileSource>,
    shots: Arc<dyn ShotDetector>,
    frames: Arc<dyn FrameExtractor>,
    home: Option<PathBuf>,
}

impl ModelExecutor {
    pub fn new(
        routes: Arc<dyn ModelRouteResolver>,
        gateway: Arc<dyn ModelGateway>,
        assets: Arc<dyn GeneratedAssetSink>,
        costs: Arc<CostService>,
    ) -> Self {
        let refiner = PromptRefiner::new(routes.clone(), gateway.clone(), costs.clone());
        Self {
            routes,
            gateway,
            assets,
            costs,
            refiner,
            projects: None,
            characters: None,
            cards: None,
            first_frames: Arc::new(NoAssetSource),
            shots: Arc::new(NoShotDetector),
            frames: Arc::new(NoFrameExtractor),
            home: None,
        }
    }

    /// 装配工程创作设定、角色卡与风格卡，供图片/视频提示词自动引用。
    pub fn with_project_context(
        mut self,
        projects: Arc<dyn ProjectRepo>,
        characters: Arc<CharacterService>,
        cards: Arc<ResourceCardService>,
    ) -> Self {
        self.projects = Some(projects);
        self.characters = Some(characters);
        self.cards = Some(cards);
        self
    }

    /// 自动重绘卡片缩略图时，需要把真实生成结果同步成风格卡参考帧。
    pub fn with_home(mut self, home: PathBuf) -> Self {
        self.home = Some(home);
        self
    }

    /// 装配素材字节读取，用于把首帧图片转成 data URL 传给 provider。
    pub fn with_asset_source(mut self, source: Arc<dyn AssetFileSource>) -> Self {
        self.first_frames = source;
        self
    }

    /// 装配视频镜头切分/抽帧，用于逐镜头 VLM 分析。
    pub fn with_video_tools(
        mut self,
        shots: Arc<dyn ShotDetector>,
        frames: Arc<dyn FrameExtractor>,
    ) -> Self {
        self.shots = shots;
        self.frames = frames;
        self
    }

    /// 装配任务级提示词子会话。每个图片/视频任务会独立保存多轮改版上下文。
    pub fn with_prompt_sessions(mut self, sessions: Arc<dyn AgentRepo>) -> Self {
        self.refiner = self.refiner.clone().with_sessions(sessions);
        self
    }

    /// 视频逐镜头 VLM：切镜头 → 取每镜中点帧 → 逐帧描述。
    async fn run_shot_analysis(
        &self,
        job: &Job,
        route: &crate::ports::ModelRoute,
        file: &AssetBytes,
        prompt: &str,
        subject: &str,
    ) -> Result<Value, ExecutorError> {
        const MAX_VIDEO_BYTES: usize = 1024 * 1024 * 1024;
        if !file.mime.starts_with("video/") {
            return Err(ExecutorError::Failed(format!(
                "逐镜头分析需要视频素材（当前 {}）",
                file.mime
            )));
        }
        if file.bytes.len() > MAX_VIDEO_BYTES {
            return Err(ExecutorError::Failed("视频素材不能超过 1GB".into()));
        }
        let extension = video_extension_for(&file.mime);
        let detected = self
            .shots
            .detect(&file.bytes, extension)
            .map_err(ExecutorError::Failed)?;
        if detected.duration_s <= 0.0 || detected.shots.is_empty() {
            return Err(ExecutorError::Failed("没有检测到有效镜头".into()));
        }
        let max_frames = job
            .input
            .get("max_shots")
            .and_then(Value::as_u64)
            .map(|value| value as usize)
            .unwrap_or(DEFAULT_SHOT_FRAMES)
            .clamp(1, MAX_SHOT_FRAMES);
        let picked = pick_shots(&detected.shots, max_frames);

        let midpoints: Vec<f64> = picked
            .iter()
            .map(|(start_s, end_s)| (start_s + end_s) / 2.0)
            .collect();
        let extracted = self
            .frames
            .extract_many(&file.bytes, extension, &midpoints)
            .map_err(ExecutorError::Failed)?;
        if extracted.len() != picked.len() {
            return Err(ExecutorError::Failed(format!(
                "抽帧数量不匹配：需要 {}，实际 {}",
                picked.len(),
                extracted.len()
            )));
        }

        let shot_count = picked.len();
        let calls = picked.iter().copied().zip(extracted).enumerate().map(
            |(index, ((start_s, end_s), frame))| {
                let route = route.clone();
                let costs = self.costs.clone();
                let gateway = self.gateway.clone();
                let prompt = prompt.to_string();
                let subject = subject.to_string();
                let project_id = job.project_id;
                async move {
                    let ticket = costs
                        .authorize_media(
                            &route,
                            image_cost_input(),
                            format!(
                                "视频镜头分析：第 {}/{} 个镜头 {:.1}s–{:.1}s",
                                index + 1,
                                shot_count,
                                start_s,
                                end_s
                            ),
                            subject,
                            Some(project_id),
                        )
                        .await
                        .map_err(cost_error)?;
                    let result = match gateway
                        .vision(
                            &route,
                            &crate::ports::VisionRequest {
                                bytes: frame.bytes,
                                mime: frame.mime,
                                prompt,
                                max_tokens: MAX_JOB_OUTPUT_TOKENS,
                            },
                        )
                        .await
                    {
                        Ok(result) => result,
                        Err(error) => {
                            costs.release(&ticket);
                            return Err(to_executor_error(error));
                        }
                    };
                    costs.settle(&ticket, result.usage).map_err(cost_error)?;
                    Ok((
                        json!({
                            "index": index,
                            "start_s": start_s,
                            "end_s": end_s,
                            "text": result.text
                        }),
                        result.usage,
                    ))
                }
            },
        );

        let mut shot_outputs = Vec::with_capacity(shot_count);
        let mut total_usage = UsageStats::default();
        for result in join_all(calls).await {
            let (output, usage) = result?;
            merge_usage(&mut total_usage, usage);
            shot_outputs.push(output);
        }
        Ok(json!({
            "shots": shot_outputs,
            "shot_count": shot_outputs.len(),
            "duration_s": detected.duration_s,
            "model": route.model,
            "usage": usage_json(total_usage)
        }))
    }

    /// 审阅自动检查：图片单次调用，视频按 0.2 秒抽帧并在一次预算确认内逐帧检查。
    async fn run_review_auto_check(&self, job: &Job) -> Result<Value, ExecutorError> {
        let requirement = ModelRouteRequirement::for_kind(JobKind::Vision);
        let routes = self
            .routes
            .resolve_candidates_for(job.project_id, &requirement)
            .map_err(ExecutorError::Unavailable)?;
        let routes = prioritize_job_routes(routes, &job.input);
        if routes.is_empty() {
            return Err(ExecutorError::Unavailable(
                "未配置 models/vision，请先在配置页启用视觉模型".into(),
            ));
        }
        let asset_id = parse_asset_id(&job.input)
            .ok_or_else(|| ExecutorError::Failed("自动检查缺少合法 asset_id".into()))?;
        let file =
            Arc::new(self.first_frames.read(asset_id).map_err(|error| {
                ExecutorError::Failed(format!("读取自动检查素材失败: {error}"))
            })?);
        let prompt = job
            .input
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(REVIEW_CHECK_PROMPT);
        let primary_model = routes[0].model.clone();
        let mut last_error = None;
        for (index, route) in routes.iter().enumerate() {
            match self
                .run_review_check_on_route(job, route, &file, prompt, REVIEW_SAMPLE_INTERVAL_SECS)
                .await
            {
                Ok(mut value) => {
                    if index > 0 {
                        if let Some(object) = value.as_object_mut() {
                            object.insert("fallback_from".into(), json!(primary_model));
                            object.insert("fallback_used".into(), json!(route.model));
                            object.insert("fallback_index".into(), json!(index));
                        }
                    }
                    return Ok(value);
                }
                Err(attempt) if attempt.fallback && index + 1 < routes.len() => {
                    last_error = Some(attempt.error);
                }
                Err(attempt) => return Err(attempt.error),
            }
        }
        Err(last_error
            .unwrap_or_else(|| ExecutorError::Unavailable("没有可用的视觉模型路由".into())))
    }

    async fn run_review_check_on_route(
        &self,
        job: &Job,
        route: &ModelRoute,
        file: &Arc<AssetBytes>,
        prompt: &str,
        interval_s: f64,
    ) -> Result<Value, RouteAttemptError> {
        let is_image = file.mime.starts_with("image/");
        let is_video = file.mime.starts_with("video/");
        if !is_image && !is_video {
            return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                "自动检查仅支持图片或视频（当前 {}）",
                file.mime
            ))));
        }
        if is_image && file.bytes.len() > 20 * 1024 * 1024 {
            return Err(RouteAttemptError::stop(ExecutorError::Failed(
                "自动检查图片不能超过 20MB".into(),
            )));
        }
        if is_video && file.bytes.len() > 1024 * 1024 * 1024 {
            return Err(RouteAttemptError::stop(ExecutorError::Failed(
                "自动检查视频不能超过 1GB".into(),
            )));
        }

        let (extension, sample_times, calls) = if is_video {
            let extension = video_extension_for(&file.mime);
            let detected = self.shots.detect(&file.bytes, extension).map_err(|error| {
                RouteAttemptError::stop(ExecutorError::Failed(format!(
                    "视频时长/镜头检测失败: {error}"
                )))
            })?;
            if !detected.duration_s.is_finite() || detected.duration_s <= 0.0 {
                return Err(RouteAttemptError::stop(ExecutorError::Failed(
                    "视频时长无效，无法自动检查".into(),
                )));
            }
            let frame_count = (detected.duration_s / interval_s).ceil() as usize;
            let mut times: Vec<f64> = (0..frame_count.max(1))
                .map(|index| index as f64 * interval_s)
                .take_while(|time| *time < detected.duration_s)
                .collect();
            if times.is_empty() {
                times.push(0.0);
            }
            let calls = times.len();
            (extension.to_string(), times, calls)
        } else {
            (String::new(), Vec::new(), 1)
        };

        let cost_input = MediaCostInput {
            count: calls as u64,
            ..image_cost_input()
        };
        let summary = if is_video {
            format!(
                "审阅自动检查：视频按 {:.1} 秒抽帧，共 {} 帧",
                interval_s, calls
            )
        } else {
            "审阅自动检查：图片 1 张".to_string()
        };
        let subject = format!("job:{}", job.id);
        let tickets = self
            .costs
            .authorize_media_invocations(route, cost_input, summary, &subject, Some(job.project_id))
            .await
            .map_err(|error| RouteAttemptError::stop(cost_error(error)))?;
        if tickets.len() != calls {
            for ticket in &tickets {
                self.costs.release(ticket);
            }
            return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                "自动检查预算凭据数量不匹配：需要 {calls}，实际 {}",
                tickets.len()
            ))));
        }

        let mut results = Vec::with_capacity(calls);
        let mut total_usage = UsageStats::default();
        if is_image {
            let response = match self
                .gateway
                .vision(
                    route,
                    &crate::ports::VisionRequest {
                        bytes: file.bytes.clone(),
                        mime: file.mime.clone(),
                        prompt: prompt.to_string(),
                        max_tokens: MAX_JOB_OUTPUT_TOKENS,
                    },
                )
                .await
            {
                Ok(result) => result,
                Err(error) => {
                    self.costs.release(&tickets[0]);
                    return Err(RouteAttemptError::fallback(to_executor_error(error)));
                }
            };
            if response.text.trim().is_empty() {
                self.costs.release(&tickets[0]);
                return Err(RouteAttemptError::fallback(ExecutorError::Failed(
                    "视觉模型返回了空结果".into(),
                )));
            }
            self.costs
                .settle(&tickets[0], response.usage)
                .map_err(|error| RouteAttemptError::stop(cost_error(error)))?;
            merge_usage(&mut total_usage, response.usage);
            results.push(parse_review_frame(None, &response.text)?);
        } else {
            let extractor = self.frames.clone();
            let video = Arc::clone(file);
            let extension = extension.clone();
            let (sender, mut receiver) =
                tokio::sync::mpsc::channel::<Result<(f64, AssetBytes), String>>(2);
            let extraction = tokio::task::spawn_blocking(move || {
                let result = extractor.extract_many_with(
                    &video.bytes,
                    &extension,
                    &sample_times,
                    &mut |at_s, frame| {
                        sender
                            .blocking_send(Ok((at_s, frame)))
                            .map_err(|_| "自动检查已停止".to_string())
                    },
                );
                if let Err(error) = &result {
                    let _ = sender.blocking_send(Err(error.clone()));
                }
                result
            });

            let processing: Result<(), RouteAttemptError> = async {
                for index in 0..calls {
                    let (time_s, frame) = match receiver.recv().await {
                        Some(Ok(frame)) => frame,
                        Some(Err(error)) => {
                            for ticket in &tickets[index..] {
                                self.costs.release(ticket);
                            }
                            return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                                "视频按 {:.1} 秒抽帧失败: {error}",
                                interval_s
                            ))));
                        }
                        None => {
                            for ticket in &tickets[index..] {
                                self.costs.release(ticket);
                            }
                            return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                                "抽帧数量不匹配：需要 {calls}，实际只收到 {index}"
                            ))));
                        }
                    };
                    let frame_prompt = format!(
                        "{prompt}\n\n当前是视频第 {}/{} 帧，时间点 {:.1}s（每 {:.1}s 采样）。请只检查这一帧。",
                        index + 1,
                        calls,
                        time_s,
                        interval_s
                    );
                    let response = match self
                        .gateway
                        .vision(
                            route,
                            &crate::ports::VisionRequest {
                                bytes: frame.bytes,
                                mime: frame.mime,
                                prompt: frame_prompt,
                                max_tokens: MAX_JOB_OUTPUT_TOKENS,
                            },
                        )
                        .await
                    {
                        Ok(result) => result,
                        Err(error) => {
                            for ticket in &tickets[index..] {
                                self.costs.release(ticket);
                            }
                            let converted = to_executor_error(error);
                            return Err(if index == 0 {
                                RouteAttemptError::fallback(converted)
                            } else {
                                RouteAttemptError::stop(converted)
                            });
                        }
                    };
                    if response.text.trim().is_empty() {
                        for ticket in &tickets[index..] {
                            self.costs.release(ticket);
                        }
                        let error = ExecutorError::Failed(format!(
                            "视觉模型对第 {} 帧返回了空结果",
                            index + 1
                        ));
                        return Err(if index == 0 {
                            RouteAttemptError::fallback(error)
                        } else {
                            RouteAttemptError::stop(error)
                        });
                    }
                    if let Err(error) = self.costs.settle(&tickets[index], response.usage) {
                        for ticket in &tickets[index..] {
                            self.costs.release(ticket);
                        }
                        return Err(RouteAttemptError::stop(cost_error(error)));
                    }
                    merge_usage(&mut total_usage, response.usage);
                    results.push(parse_review_frame(Some(time_s), &response.text)?);
                }
                Ok(())
            }
            .await;

            drop(receiver);
            let extraction = extraction.await;
            processing?;
            match extraction {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                        "视频按 {:.1} 秒抽帧失败: {error}",
                        interval_s
                    ))));
                }
                Err(error) => {
                    return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                        "视频抽帧线程失败: {error}"
                    ))));
                }
            }
        }

        let needs_attention = results
            .iter()
            .any(|result| result["verdict"].as_str() == Some("needs_attention"));
        let issues: Vec<Value> = results
            .iter()
            .filter_map(|result| result.get("issues").and_then(Value::as_array))
            .flatten()
            .cloned()
            .collect();
        let summary = if needs_attention {
            let details: Vec<String> = results
                .iter()
                .filter(|result| result["verdict"].as_str() == Some("needs_attention"))
                .filter_map(|result| result["summary"].as_str())
                .filter(|value| !value.trim().is_empty())
                .take(3)
                .map(str::to_string)
                .collect();
            if details.is_empty() {
                "自动检查发现需要人工关注的内容".to_string()
            } else {
                format!("发现需要关注的内容：{}", details.join("；"))
            }
        } else if is_video {
            format!(
                "已按 {:.1} 秒间隔检查 {} 帧，未发现明显问题",
                interval_s, calls
            )
        } else {
            results
                .first()
                .and_then(|result| result["summary"].as_str())
                .filter(|value| !value.trim().is_empty())
                .unwrap_or("未发现明显问题")
                .to_string()
        };
        Ok(json!({
            "status": if needs_attention { "needs_attention" } else { "passed" },
            "summary": short_review_text(&summary, 400),
            "issues": issues,
            "frames_checked": calls,
            "sample_interval_s": if is_video { Some(interval_s) } else { None },
            "frames": results,
            "model": route.model,
            "usage": usage_json(total_usage)
        }))
    }
}

#[async_trait]
impl JobExecutor for ModelExecutor {
    async fn execute(&self, job: &Job) -> Result<Value, ExecutorError> {
        if is_auto_check_job(job) {
            return self.run_review_auto_check(job).await;
        }
        if !matches!(
            job.kind,
            JobKind::Text
                | JobKind::Image
                | JobKind::Video
                | JobKind::Audio
                | JobKind::Asr
                | JobKind::Vision
        ) {
            return Err(ExecutorError::Unavailable(format!(
                "暂未接入 {} 作业执行器",
                kind_key(job.kind)
            )));
        }

        let requirement =
            model_requirement_for_job(job, self.projects.as_deref(), self.cards.as_deref())?;
        let routes = self
            .routes
            .resolve_candidates_for(job.project_id, &requirement)
            .map_err(ExecutorError::Unavailable)?;
        let routes = prioritize_job_routes(routes, &job.input);
        if routes.is_empty() {
            return Err(ExecutorError::Unavailable(format!(
                "未配置 models/{}，请先在配置页启用模型",
                kind_key(job.kind)
            )));
        }
        let has_edit_base = job.kind == JobKind::Image
            && job
                .input
                .get("asset_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|value| !value.is_empty());
        let (mut prompt, mut compiled_negative) = if job.kind == JobKind::Asr {
            (
                job.input
                    .get("prompt")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
                String::new(),
            )
        } else if matches!(job.kind, JobKind::Image | JobKind::Video) {
            prompt_from_project_job(
                job,
                self.projects.as_deref(),
                self.characters.as_deref(),
                self.cards.as_deref(),
            )
            .await?
        } else {
            (prompt_from_input(&job.input)?, String::new())
        };
        if has_edit_base {
            prompt = append_clause(&prompt, IMAGE_EDIT_PRESERVE_PROMPT);
            prompt = append_clause(&prompt, IMAGE_EDIT_PRESERVE_PROMPT_EXTRA);
        }
        let mut refine_info = has_edit_base.then(|| {
            json!({
                "auto_filled": true,
                "skipped_llm_refine": true,
                "reason": "图生图底图模板由程序自动补全保留人物/姿势/背景的安全约束，不调用看不到底图的文本模型改写，避免凭空编造服装、场景和文字",
                "prompt_chars": prompt.chars().count(),
            })
        });
        if matches!(job.kind, JobKind::Image | JobKind::Video) {
            let explicit = job.input.get("ai_refine").and_then(Value::as_bool);
            // 图生图底图模板不跑纯文本 AI 改写：文本模型看不到底图，真实回归里
            // 它会凭空编造未来感外套、霓虹街景和 ECHO-7 水印，导致原人物/姿势/背景被改掉。
            let wants_refine = if has_edit_base {
                false
            } else {
                explicit.unwrap_or(true)
            };
            let prompt_chars = prompt.chars().count();
            if !wants_refine && prompt_chars <= PROMPT_MIN_CHARS_EXCLUSIVE {
                return Err(ExecutorError::Failed(format!(
                    "提示词硬约束未满足：当前仅 {prompt_chars} 字符，必须大于 {PROMPT_MIN_CHARS_EXCLUSIVE} 字符；请开启 AI 细化或补足提示词"
                )));
            }
            if wants_refine && self.projects.is_some() {
                let requested_rounds = job
                    .input
                    .get("ai_refine_rounds")
                    .or_else(|| job.input.get("refine_rounds"))
                    .and_then(Value::as_u64)
                    .map(|value| value as u32)
                    .unwrap_or(DEFAULT_PROMPT_REFINE_ROUNDS)
                    .min(MAX_PROMPT_REFINE_ROUNDS);
                let rounds = if requested_rounds == 0 && prompt_chars <= PROMPT_MIN_CHARS_EXCLUSIVE
                {
                    1
                } else {
                    requested_rounds
                };
                if rounds > 0 {
                    let context = project_creative_for_job(job, self.projects.as_deref())?
                        .map(|creative| project_context_for_refine(&creative));
                    let target = routes.first().map(|route| PromptTarget {
                        kind: job.kind,
                        provider: route.provider.clone(),
                        model: route.model.clone(),
                    });
                    let session_id = prompt_session_id(job, true);
                    let revision = job
                        .input
                        .get("revision_request")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|text| !text.is_empty());
                    match self
                        .refiner
                        .refine_for_target_with_instruction(
                            job.project_id,
                            &prompt,
                            context.as_deref(),
                            rounds,
                            &format!("job:{}", job.id),
                            target,
                            session_id,
                            revision,
                            has_edit_base.then_some(IMAGE_EDIT_REFINE_INSTRUCTION),
                        )
                        .await
                    {
                        Ok(outcome) => {
                            prompt = outcome.prompt;
                            refine_info = Some(json!({
                                "rounds": outcome.rounds.len(),
                                "model": outcome.model,
                                "prompt_tokens": outcome.usage.prompt_tokens,
                                "completion_tokens": outcome.usage.completion_tokens,
                                "skill_id": outcome.skill_id,
                                "skill_title": outcome.skill_title,
                                "skill_source_kind": outcome.skill_source_kind,
                                "skill_source_url": outcome.skill_source_url,
                                "session_id": outcome.session_id,
                                "min_chars": outcome.min_chars,
                                "prompt_chars": prompt.chars().count(),
                                "steps": outcome.rounds.iter().map(|round| json!({
                                    "round": round.round,
                                    "focus": round.focus,
                                    "output": round.output,
                                })).collect::<Vec<_>>(),
                            }));
                        }
                        Err(error) => {
                            let current_chars = prompt.chars().count();
                            if current_chars <= PROMPT_MIN_CHARS_EXCLUSIVE {
                                return Err(ExecutorError::Failed(format!(
                                    "提示词细化失败，当前仅 {current_chars} 字符，未满足大于 {PROMPT_MIN_CHARS_EXCLUSIVE} 字符的硬约束: {error}"
                                )));
                            }
                            refine_info = Some(json!({
                                "skipped": true,
                                "reason": error.to_string(),
                                "prompt_chars": current_chars,
                            }));
                        }
                    }
                }
            }
        }
        if has_edit_base {
            if !prompt.contains(IMAGE_EDIT_PRESERVE_PROMPT) {
                prompt = append_clause(&prompt, IMAGE_EDIT_PRESERVE_PROMPT);
            }
            if !prompt.contains(IMAGE_EDIT_PRESERVE_PROMPT_EXTRA) {
                prompt = append_clause(&prompt, IMAGE_EDIT_PRESERVE_PROMPT_EXTRA);
            }
            compiled_negative = append_clause(&compiled_negative, IMAGE_EDIT_PRESERVE_NEGATIVE);
        }
        if matches!(job.kind, JobKind::Image | JobKind::Video)
            && prompt.chars().count() <= PROMPT_MIN_CHARS_EXCLUSIVE
        {
            return Err(ExecutorError::Failed(format!(
                "提示词硬约束未满足：最终仅 {} 字符，必须大于 {PROMPT_MIN_CHARS_EXCLUSIVE} 字符",
                prompt.chars().count()
            )));
        }
        let subject = format!("job:{}", job.id);
        let summary = if job.kind == JobKind::Asr {
            "语音转写作业".to_string()
        } else {
            format!("{} 作业：{}", kind_key(job.kind), short_prompt(&prompt))
        };
        let primary_model = routes[0].model.clone();
        let mut last_error = None;
        for (index, route) in routes.iter().enumerate() {
            match self
                .execute_on_route(
                    job,
                    route,
                    &prompt,
                    &compiled_negative,
                    refine_info.clone(),
                    &subject,
                    &summary,
                )
                .await
            {
                Ok(mut value) => {
                    if index > 0 {
                        if let Some(object) = value.as_object_mut() {
                            object.insert("fallback_from".into(), json!(primary_model.clone()));
                            object.insert("fallback_used".into(), json!(route.model.clone()));
                            object.insert("fallback_index".into(), json!(index));
                            if let Some(execution) =
                                object.get_mut("execution").and_then(Value::as_object_mut)
                            {
                                execution
                                    .insert("fallback_from".into(), json!(primary_model.clone()));
                                execution
                                    .insert("fallback_used".into(), json!(route.model.clone()));
                                execution.insert("fallback_index".into(), json!(index));
                            }
                        }
                    }
                    return Ok(value);
                }
                Err(attempt) if attempt.fallback && index + 1 < routes.len() => {
                    last_error = Some(attempt.error);
                }
                Err(attempt) => return Err(attempt.error),
            }
        }
        Err(last_error.unwrap_or_else(|| ExecutorError::Unavailable("没有可用的模型路由".into())))
    }
}

impl ModelExecutor {
    #[allow(clippy::too_many_arguments)]
    async fn execute_on_route(
        &self,
        job: &Job,
        route: &ModelRoute,
        prompt: &str,
        compiled_negative: &str,
        refine_info: Option<Value>,
        subject: &str,
        summary: &str,
    ) -> Result<Value, RouteAttemptError> {
        match job.kind {
            JobKind::Text => {
                if job.input.get("format").and_then(Value::as_str) == Some("blockout") {
                    return self
                        .run_blockout_plan(job, route, prompt, subject)
                        .await
                        .map_err(RouteAttemptError::stop);
                }
                let ticket = self
                    .costs
                    .authorize_text(
                        route,
                        summary,
                        prompt.chars().count(),
                        MAX_JOB_OUTPUT_TOKENS,
                        subject,
                        Some(job.project_id),
                    )
                    .await
                    .map_err(cost_error)?;
                let (text, usage) = match self
                    .gateway
                    .chat_with_usage(route, prompt, MAX_JOB_OUTPUT_TOKENS)
                    .await
                {
                    Ok(value) => value,
                    Err(error) => {
                        self.costs.release(&ticket);
                        return Err(RouteAttemptError::fallback(to_executor_error(error)));
                    }
                };
                self.costs.settle(&ticket, usage).map_err(cost_error)?;
                Ok(json!({
                    "text": text,
                    "model": route.model.clone(),
                    "usage": usage_json(usage)
                }))
            }
            JobKind::Image | JobKind::Video | JobKind::Audio => {
                let mut media_input = media_input(&job.input, job.kind);
                let mut options = self.media_options(&job.input)?;
                // ComfyUI 工作流里可以用 `{{job_id}}` 命名输出，便于追作业。
                if let Some(map) = options.as_object_mut() {
                    if !compiled_negative.trim().is_empty() {
                        map.entry("negative")
                            .or_insert_with(|| json!(compiled_negative));
                    }
                    map.entry("job_id")
                        .or_insert_with(|| json!(job.id.to_string()));
                }
                let mut edit = if job.kind == JobKind::Image {
                    self.image_edit_request(&job.input, prompt, &media_input)?
                } else {
                    None
                };
                if let Some(current) = edit.as_ref() {
                    media_input.width = current.width;
                    media_input.height = current.height;
                }
                if let Some(edit) = edit.as_mut() {
                    if let Some(map) = edit.options.as_object_mut() {
                        if !compiled_negative.trim().is_empty() {
                            map.entry("negative")
                                .or_insert_with(|| json!(compiled_negative));
                        }
                        map.entry("job_id")
                            .or_insert_with(|| json!(job.id.to_string()));
                    }
                }
                let require_confirmation = job.input.get("redraw_card").is_some();
                let slot_id = job
                    .input
                    .get(REVISION_ASSET_ID_KEY)
                    .and_then(Value::as_str)
                    .and_then(|raw| raw.parse::<sdw_domain::ids::AssetId>().ok())
                    .and_then(|asset_id| self.assets.slot_for_asset(asset_id))
                    .or_else(|| {
                        job.input
                            .get("asset_id")
                            .and_then(Value::as_str)
                            .and_then(|raw| raw.parse::<sdw_domain::ids::AssetId>().ok())
                            .and_then(|asset_id| self.assets.slot_for_asset(asset_id))
                    })
                    .unwrap_or_default();
                let batch = self
                    .run_media_calls(
                        job.project_id,
                        slot_id,
                        job.id,
                        route,
                        prompt,
                        summary,
                        subject,
                        media_input,
                        options,
                        edit,
                        require_confirmation,
                    )
                    .await?;
                let first = batch.calls.first().ok_or_else(|| {
                    RouteAttemptError::stop(ExecutorError::Failed("模型没有返回生成结果".into()))
                })?;
                let execution = media_execution_metadata(
                    job,
                    route,
                    media_input,
                    &batch,
                    refine_info.as_ref(),
                    prompt.chars().count(),
                );
                let asset_ids: Vec<_> = batch.calls.iter().map(|call| call.asset.id).collect();
                let assets: Vec<Value> = batch
                    .calls
                    .iter()
                    .map(|call| {
                        json!({
                            "index": call.index,
                            "asset_id": call.asset.id,
                            "hash": call.asset.hash,
                            "mime": call.mime,
                            "usage": usage_json(call.usage)
                        })
                    })
                    .collect();
                if let Some(target) = job.input.get("redraw_card") {
                    self.apply_card_redraw(job, target, first)?;
                }
                Ok(json!({
                    "asset_id": first.asset.id,
                    "asset_ids": asset_ids,
                    "assets": assets,
                    "count": batch.invocations,
                    "invocations": batch.invocations,
                    "hash": first.asset.hash,
                    "mime": first.mime,
                    "provider": route.provider.clone(),
                    "model": route.model.clone(),
                    "seed": execution.get("seed").cloned().unwrap_or(Value::Null),
                    "seeds": execution.get("seeds").cloned().unwrap_or_else(|| json!([])),
                    "width": media_input.width,
                    "height": media_input.height,
                    "fps": media_input.fps,
                    "duration_s": media_input.duration_s,
                    "edited": batch.edited,
                    "final_prompt": prompt,
                    "ai_refine": refine_info,
                    "execution": execution,
                    "usage": usage_json(batch.usage)
                }))
            }
            JobKind::Vision => {
                let raw = job
                    .input
                    .get("asset_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        RouteAttemptError::stop(ExecutorError::Failed(
                            "vision 作业输入缺少 asset_id".into(),
                        ))
                    })?;
                let asset_id: sdw_domain::ids::AssetId = raw.parse().map_err(|_| {
                    RouteAttemptError::stop(ExecutorError::Failed(format!("素材 id 不合法: {raw}")))
                })?;
                let file = self.first_frames.read(asset_id).map_err(|error| {
                    RouteAttemptError::stop(ExecutorError::Failed(format!("读取素材失败: {error}")))
                })?;
                let shots_mode = job
                    .input
                    .get("shots")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if shots_mode {
                    return self
                        .run_shot_analysis(job, route, &file, prompt, subject)
                        .await
                        .map_err(RouteAttemptError::stop);
                }
                if !file.mime.starts_with("image/") {
                    return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                        "vision 作业需要图片素材（当前 {}）",
                        file.mime
                    ))));
                }
                if file.bytes.len() > 20 * 1024 * 1024 {
                    return Err(RouteAttemptError::stop(ExecutorError::Failed(
                        "图片素材不能超过 20MB".into(),
                    )));
                }
                let media_input = image_cost_input();
                let ticket = self
                    .costs
                    .authorize_media(route, media_input, summary, subject, Some(job.project_id))
                    .await
                    .map_err(cost_error)?;
                let result = match self
                    .gateway
                    .vision(
                        route,
                        &crate::ports::VisionRequest {
                            bytes: file.bytes,
                            mime: file.mime,
                            prompt: prompt.to_string(),
                            max_tokens: MAX_JOB_OUTPUT_TOKENS,
                        },
                    )
                    .await
                {
                    Ok(result) => result,
                    Err(error) => {
                        self.costs.release(&ticket);
                        return Err(RouteAttemptError::fallback(to_executor_error(error)));
                    }
                };
                self.costs
                    .settle(&ticket, result.usage)
                    .map_err(cost_error)?;
                Ok(json!({
                    "text": result.text,
                    "model": route.model.clone(),
                    "usage": usage_json(result.usage)
                }))
            }
            JobKind::Asr => {
                let raw = job
                    .input
                    .get("asset_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| {
                        RouteAttemptError::stop(ExecutorError::Failed(
                            "asr 作业输入缺少 asset_id".into(),
                        ))
                    })?;
                let asset_id: sdw_domain::ids::AssetId = raw.parse().map_err(|_| {
                    RouteAttemptError::stop(ExecutorError::Failed(format!(
                        "音频素材 id 不合法: {raw}"
                    )))
                })?;
                let file = self.first_frames.read(asset_id).map_err(|error| {
                    RouteAttemptError::stop(ExecutorError::Failed(format!(
                        "读取音频素材失败: {error}"
                    )))
                })?;
                if !file.mime.starts_with("audio/") {
                    return Err(RouteAttemptError::stop(ExecutorError::Failed(format!(
                        "asr 作业需要音频素材（当前 {}）",
                        file.mime
                    ))));
                }
                if file.bytes.len() > 200 * 1024 * 1024 {
                    return Err(RouteAttemptError::stop(ExecutorError::Failed(
                        "音频素材不能超过 200MB".into(),
                    )));
                }
                let seconds = job
                    .input
                    .get("seconds")
                    .or_else(|| job.input.get("duration_s"))
                    .and_then(Value::as_f64)
                    .unwrap_or(60.0)
                    .clamp(0.1, 6.0 * 3600.0);
                let media_input = MediaCostInput {
                    kind: JobKind::Audio,
                    count: 1,
                    duration_s: seconds,
                    width: 0,
                    height: 0,
                    fps: 0,
                };
                let ticket = self
                    .costs
                    .authorize_media(route, media_input, summary, subject, Some(job.project_id))
                    .await
                    .map_err(cost_error)?;
                let transcript = match self
                    .gateway
                    .transcribe(
                        route,
                        &crate::ports::TranscriptionRequest {
                            bytes: file.bytes,
                            filename: format!("audio.{}", extension_for(&file.mime)),
                            mime: file.mime,
                            language: job
                                .input
                                .get("language")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            prompt: (!prompt.is_empty()).then(|| prompt.to_string()),
                            segments: job
                                .input
                                .get("segments")
                                .and_then(Value::as_bool)
                                .unwrap_or(true),
                        },
                    )
                    .await
                {
                    Ok(value) => value,
                    Err(error) => {
                        self.costs.release(&ticket);
                        return Err(RouteAttemptError::fallback(to_executor_error(error)));
                    }
                };
                let usage = crate::ports::UsageStats {
                    media_seconds: if transcript.seconds > 0.0 {
                        transcript.seconds
                    } else {
                        seconds
                    },
                    ..crate::ports::UsageStats::default()
                };
                self.costs.settle(&ticket, usage).map_err(cost_error)?;
                let segments: Vec<Value> = transcript
                    .segments
                    .iter()
                    .map(|segment| {
                        json!({
                            "start": segment.start,
                            "end": segment.end,
                            "text": segment.text,
                        })
                    })
                    .collect();
                Ok(json!({
                    "text": transcript.text,
                    "segments": segments,
                    "model": route.model.clone(),
                    "usage": usage_json(usage)
                }))
            }
            _ => unreachable!("job kind checked above"),
        }
    }
}

impl ModelExecutor {
    fn apply_card_redraw(
        &self,
        job: &Job,
        target: &Value,
        generated: &ImportedMediaCall,
    ) -> Result<(), ExecutorError> {
        let kind = target
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let id = target.get("id").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "style" => {
                let cards = self.cards.as_ref().ok_or_else(|| {
                    ExecutorError::Unavailable("未装配风格卡服务，无法写回重绘结果".into())
                })?;
                let (mut card, builtin) = cards
                    .get_style(id)
                    .map_err(|error| ExecutorError::Failed(error.to_string()))?
                    .ok_or_else(|| ExecutorError::Failed(format!("风格卡 {id} 不存在")))?;
                if builtin {
                    return Err(ExecutorError::Failed(
                        "内置风格卡只读，不能自动写回重绘结果".into(),
                    ));
                }
                let home = self.home.as_deref().ok_or_else(|| {
                    ExecutorError::Unavailable("未装配数据目录，无法保存风格参考图".into())
                })?;
                let bytes = self
                    .first_frames
                    .read(generated.asset.id)
                    .map_err(|error| ExecutorError::Failed(format!("读取重绘素材失败: {error}")))?;
                crate::style_assets::save_generated_frame(
                    home,
                    &card.id,
                    &bytes.mime,
                    &bytes.bytes,
                )
                .map_err(ExecutorError::Failed)?;
                if card.project_id == Some(job.project_id) {
                    card.thumbnail_asset_id = Some(generated.asset.id);
                    cards
                        .update_style(id, card)
                        .map_err(|error| ExecutorError::Failed(error.to_string()))?;
                }
                Ok(())
            }
            "character" => {
                let card_id: CharacterId = id
                    .parse()
                    .map_err(|_| ExecutorError::Failed(format!("角色卡 id 不合法: {id}")))?;
                let characters = self.characters.as_ref().ok_or_else(|| {
                    ExecutorError::Unavailable("未装配角色卡服务，无法写回重绘结果".into())
                })?;
                let card = characters
                    .get(card_id)
                    .map_err(|error| ExecutorError::Failed(error.to_string()))?;
                if card.project_id != Some(job.project_id) {
                    return Err(ExecutorError::Failed("角色卡不属于重绘作业所在工程".into()));
                }
                characters
                    .update(
                        card_id,
                        CharacterInput {
                            name: card.name,
                            appearance: card.appearance,
                            wardrobe: card.wardrobe,
                            consistency: card.consistency,
                            negative: card.negative,
                            ref_asset_ids: card.ref_asset_ids,
                            turnaround_asset_ids: card.turnaround_asset_ids,
                            thumbnail_asset_id: Some(generated.asset.id),
                        },
                    )
                    .map_err(|error| ExecutorError::Failed(error.to_string()))?;
                Ok(())
            }
            other => Err(ExecutorError::Failed(format!(
                "未知的卡片重绘目标: {other}"
            ))),
        }
    }

    /// 把批量生成拆成单次调用。远程路由由网关直接并发；loopback 路由由
    /// `ScheduledModelGateway` 在调用层串行。花费按整单确认、按调用记账和结算。
    #[allow(clippy::too_many_arguments)]
    async fn run_media_calls(
        &self,
        project_id: sdw_domain::ids::ProjectId,
        slot_id: SlotId,
        job_id: sdw_domain::ids::JobId,
        route: &ModelRoute,
        prompt: &str,
        summary: &str,
        subject: &str,
        media_input: MediaCostInput,
        base_options: Value,
        base_edit: Option<ImageEditRequest>,
        require_confirmation: bool,
    ) -> Result<MediaBatchResult, RouteAttemptError> {
        let invocations = media_input.count.max(1);
        let capacity = usize::try_from(invocations)
            .map_err(|_| ExecutorError::Failed("生成数量超出当前平台限制".into()))?;
        let tickets = self
            .costs
            .authorize_media_invocations_with_confirmation(
                route,
                media_input,
                summary,
                subject,
                Some(project_id),
                require_confirmation,
            )
            .await
            .map_err(cost_error)?;
        if tickets.len() != capacity {
            for ticket in &tickets {
                self.costs.release(ticket);
            }
            return Err(RouteAttemptError::stop(ExecutorError::Failed(
                "批量模型调用的花费凭证数量不匹配".into(),
            )));
        }
        let mut tickets = tickets.into_iter();
        let edited = base_edit.is_some();
        let mut calls = Vec::with_capacity(capacity);

        for index in 0..invocations {
            let ticket = tickets
                .next()
                .ok_or_else(|| ExecutorError::Failed("批量模型调用缺少花费凭证".into()))?;
            let options = media_invocation_options(
                &base_options,
                &route.options,
                &route.provider,
                index,
                invocations,
                job_id,
            );
            let recorded_options = options.clone();
            let request = MediaRequest {
                kind: media_input.kind,
                prompt: prompt.to_string(),
                count: 1,
                width: media_input.width,
                height: media_input.height,
                fps: media_input.fps,
                duration_s: media_input.duration_s,
                options: options.clone(),
            };
            let edit = base_edit.as_ref().map(|base| ImageEditRequest {
                bytes: base.bytes.clone(),
                mime: base.mime.clone(),
                mask: base.mask.clone(),
                prompt: base.prompt.clone(),
                width: base.width,
                height: base.height,
                options,
            });
            let route = route.clone();
            let costs = self.costs.clone();
            let gateway = self.gateway.clone();
            calls.push(async move {
                let media = match if let Some(edit) = edit.as_ref() {
                    gateway.edit_image(&route, edit).await
                } else {
                    gateway.media(&route, &request).await
                } {
                    Ok(media) => media,
                    Err(error) => {
                        // 失败调用不留账，也不占用作业预算。
                        costs.release(&ticket);
                        return Err(RouteAttemptError::fallback(to_executor_error(error)));
                    }
                };
                let mut usage = media.usage;
                if usage.media_seconds <= 0.0 && media_input.kind == JobKind::Video {
                    usage.media_seconds = media_input.duration_s;
                }
                costs.settle(&ticket, usage).map_err(cost_error)?;
                Ok((index, media, usage, recorded_options))
            });
        }

        let results = join_all(calls).await;
        let mut imported = Vec::with_capacity(capacity);
        let mut total_usage = UsageStats::default();
        let mut first_error = None;
        for result in results {
            match result {
                Ok((index, media, usage, options)) => {
                    let filename = generated_filename(&media.mime);
                    let asset = self
                        .assets
                        .import_version(project_id, filename, &media.bytes, slot_id)
                        .map_err(|error| {
                            ExecutorError::Failed(format!("生成结果入库失败: {error}"))
                        })?;
                    let labels = generated_asset_labels(
                        job_id,
                        route,
                        media_input,
                        edited,
                        &options,
                        &media.mime,
                    );
                    self.assets
                        .add_generated_labels(asset.id, &labels)
                        .map_err(|error| {
                            ExecutorError::Failed(format!("生成参数标签写入失败: {error}"))
                        })?;
                    merge_usage(&mut total_usage, usage);
                    imported.push(ImportedMediaCall {
                        index,
                        asset,
                        mime: media.mime,
                        usage,
                        options,
                    });
                }
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error);
                    }
                }
            }
        }
        if let Some(error) = first_error {
            // 部分调用已成功并入库时不再换模型，避免重复扣费和重复素材。
            let mut error = error;
            error.fallback &= imported.is_empty();
            return Err(error);
        }
        Ok(MediaBatchResult {
            calls: imported,
            usage: total_usage,
            edited,
            invocations,
        })
    }

    /// 解析图片局部重绘的底图/遮罩。没有 `asset_id` 时返回 `None`（普通生成）。
    fn image_edit_request(
        &self,
        input: &Value,
        prompt: &str,
        media: &MediaCostInput,
    ) -> Result<Option<ImageEditRequest>, ExecutorError> {
        let Some(raw) = input
            .get("asset_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        else {
            return Ok(None);
        };
        let base_id: sdw_domain::ids::AssetId = raw
            .parse()
            .map_err(|_| ExecutorError::Failed(format!("底图素材 id 不合法: {raw}")))?;
        let base = self
            .first_frames
            .read(base_id)
            .map_err(|error| ExecutorError::Failed(format!("读取底图素材失败: {error}")))?;
        if !base.mime.starts_with("image/") {
            return Err(ExecutorError::Failed(format!(
                "局部重绘底图必须是图片（当前 {}）",
                base.mime
            )));
        }
        if base.bytes.len() > 20 * 1024 * 1024 {
            return Err(ExecutorError::Failed("底图不能超过 20MB".into()));
        }
        let mask = match input
            .get("mask_asset_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(raw) => {
                let mask_id: sdw_domain::ids::AssetId = raw
                    .parse()
                    .map_err(|_| ExecutorError::Failed(format!("遮罩素材 id 不合法: {raw}")))?;
                let mask = self
                    .first_frames
                    .read(mask_id)
                    .map_err(|error| ExecutorError::Failed(format!("读取遮罩素材失败: {error}")))?;
                if !mask.mime.starts_with("image/") {
                    return Err(ExecutorError::Failed(format!(
                        "遮罩必须是图片（当前 {}）",
                        mask.mime
                    )));
                }
                if mask.bytes.len() > 20 * 1024 * 1024 {
                    return Err(ExecutorError::Failed("遮罩不能超过 20MB".into()));
                }
                Some(mask)
            }
            None => None,
        };
        // 图生图按底图原始比例适配输出尺寸，避免把竖图强拉成方图/横图导致
        // 人物构图被裁切或重排，破坏“保持原人物姿势和构图”。
        let (mut width, mut height) = (media.width, media.height);
        if let Ok(decoded) = image::load_from_memory(&base.bytes) {
            let (base_w, base_h) = image::GenericImageView::dimensions(&decoded);
            if base_w > 0 && base_h > 0 {
                let scale =
                    (media.width as f64 / base_w as f64).min(media.height as f64 / base_h as f64);
                let fitted_w = (base_w as f64 * scale).round().max(1.0) as u32;
                let fitted_h = (base_h as f64 * scale).round().max(1.0) as u32;
                width = fitted_w.min(media.width).max(1);
                height = fitted_h.min(media.height).max(1);
            }
        }
        Ok(Some(ImageEditRequest {
            bytes: base.bytes,
            mime: base.mime,
            mask,
            prompt: prompt.to_string(),
            width,
            height,
            options: input.clone(),
        }))
    }

    /// 文本模型生成白模：严格 JSON、校验、失败重试一次。
    async fn run_blockout_plan(
        &self,
        job: &Job,
        route: &crate::ports::ModelRoute,
        prompt: &str,
        subject: &str,
    ) -> Result<Value, ExecutorError> {
        let max_objects = job
            .input
            .get("max_objects")
            .and_then(Value::as_u64)
            .map(|value| value as usize)
            .unwrap_or(30)
            .clamp(1, 60);
        let mut last_raw = String::new();
        let mut last_error = String::new();
        let mut total_usage = crate::ports::UsageStats::default();
        for attempt in 1..=2u32 {
            let request = if attempt == 1 {
                blockout_prompt(prompt, max_objects)
            } else {
                blockout_repair_prompt(prompt, max_objects, &last_raw, &last_error)
            };
            let ticket = self
                .costs
                .authorize_text(
                    route,
                    format!("白模生成作业（第 {attempt} 次）"),
                    request.chars().count(),
                    BLOCKOUT_OUTPUT_TOKENS,
                    subject.to_string(),
                    Some(job.project_id),
                )
                .await
                .map_err(cost_error)?;
            let (raw, usage) = match self
                .gateway
                .chat_with_usage(route, &request, BLOCKOUT_OUTPUT_TOKENS)
                .await
            {
                Ok(value) => value,
                Err(error) => {
                    self.costs.release(&ticket);
                    return Err(to_executor_error(error));
                }
            };
            self.costs.settle(&ticket, usage).map_err(cost_error)?;
            total_usage.prompt_tokens += usage.prompt_tokens;
            total_usage.completion_tokens += usage.completion_tokens;
            total_usage.media_seconds += usage.media_seconds;
            total_usage.characters += usage.characters;
            match parse_blockout_scene(&raw) {
                Ok(scene) => {
                    return Ok(json!({
                        "scene": scene,
                        "attempts": attempt,
                        "model": route.model,
                        "usage": usage_json(total_usage)
                    }))
                }
                Err(error) => {
                    last_raw = raw;
                    last_error = error;
                }
            }
        }
        Err(ExecutorError::Failed(format!(
            "白模 JSON 两次都不合法：{last_error}"
        )))
    }

    /// 把 `first_frame_asset_id` / `last_frame_asset_id` 解析成 data URL。
    ///
    /// 支持图片素材和视频素材：
    /// - 首帧引用视频时取该视频的**尾帧**（继续生成下一个视频）；
    /// - 末帧引用视频时取该视频的**首帧**（向前补生成上一个视频）。
    fn media_options(&self, input: &Value) -> Result<Value, ExecutorError> {
        const MAX_FRAME_BYTES: usize = 20 * 1024 * 1024;
        const MAX_VIDEO_BYTES: usize = 1024 * 1024 * 1024;
        let mut options = input.clone();
        // 统一参数别名归一化：Agent/不同界面可能传 negative_prompt，供应商网关统一读 negative。
        if let Some(map) = options.as_object_mut() {
            if !map
                .get("negative")
                .and_then(Value::as_str)
                .is_some_and(|value| !value.trim().is_empty())
            {
                if let Some(negative) = map
                    .get("negative_prompt")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                {
                    map.insert("negative".into(), Value::String(negative));
                }
            }
        }
        for (input_key, option_key, label, video_last_frame) in [
            ("first_frame_asset_id", "first_frame_image", "首帧", true),
            ("last_frame_asset_id", "last_frame_image", "末帧", false),
        ] {
            let Some(raw) = input
                .get(input_key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let id: sdw_domain::ids::AssetId = raw
                .parse()
                .map_err(|_| ExecutorError::Failed(format!("{label}素材 id 不合法: {raw}")))?;
            let file = self
                .first_frames
                .read(id)
                .map_err(|error| ExecutorError::Failed(format!("读取{label}素材失败: {error}")))?;
            let frame = if file.mime.starts_with("image/") {
                if file.bytes.len() > MAX_FRAME_BYTES {
                    return Err(ExecutorError::Failed(format!("{label}图片不能超过 20MB")));
                }
                file
            } else if file.mime.starts_with("video/") {
                if file.bytes.len() > MAX_VIDEO_BYTES {
                    return Err(ExecutorError::Failed(format!(
                        "{label}引用的视频不能超过 1GB"
                    )));
                }
                let extension = video_extension_for_mime(&file.mime);
                let bytes = if video_last_frame {
                    self.frames.extract_last(&file.bytes, extension)
                } else {
                    self.frames.extract(&file.bytes, extension, 0.0)
                }
                .map_err(|error| {
                    ExecutorError::Failed(format!("从视频抽取{label}失败: {error}"))
                })?;
                if bytes.bytes.len() > MAX_FRAME_BYTES {
                    return Err(ExecutorError::Failed(format!(
                        "抽取的{label}帧不能超过 20MB"
                    )));
                }
                bytes
            } else {
                return Err(ExecutorError::Failed(format!(
                    "{label}素材必须是图片或视频（当前 {}）",
                    file.mime
                )));
            };
            if !frame.mime.starts_with("image/") {
                return Err(ExecutorError::Failed(format!(
                    "{label}必须是图片（当前 {}）",
                    frame.mime
                )));
            }
            let encoded = base64::engine::general_purpose::STANDARD.encode(&frame.bytes);
            options[option_key] = json!(format!("data:{};base64,{}", frame.mime, encoded));
        }
        Ok(options)
    }
}

fn video_extension_for_mime(mime: &str) -> &'static str {
    let mime = mime
        .split(';')
        .next()
        .unwrap_or(mime)
        .trim()
        .to_ascii_lowercase();
    match mime.as_str() {
        "video/webm" => "webm",
        "video/quicktime" | "video/mov" => "mov",
        "video/x-matroska" | "video/mkv" => "mkv",
        "video/x-msvideo" | "video/avi" => "avi",
        _ => "mp4",
    }
}

fn kind_key(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Text => "text",
        JobKind::Image => "image",
        JobKind::Video => "video",
        JobKind::Audio => "audio",
        JobKind::Asr => "asr",
        JobKind::Vision => "vision",
        JobKind::Other => "other",
    }
}

fn model_requirement_for_job(
    job: &Job,
    projects: Option<&dyn ProjectRepo>,
    cards: Option<&ResourceCardService>,
) -> Result<ModelRouteRequirement, ExecutorError> {
    let mut requirement = ModelRouteRequirement::for_kind(job.kind);
    requirement = match job.kind {
        JobKind::Image if has_non_empty_str(&job.input, "asset_id") => {
            requirement.with_image_input()
        }
        JobKind::Video
            if has_non_empty_str(&job.input, "first_frame_asset_id")
                || has_non_empty_str(&job.input, "last_frame_asset_id") =>
        {
            requirement.with_image_input()
        }
        _ => requirement,
    };
    if matches!(job.kind, JobKind::Image | JobKind::Video) {
        if let Some(cards) = cards {
            if let Some(style_id) = style_id_for_job(job, projects)? {
                if let Some((mut card, _)) = cards
                    .get_style(&style_id)
                    .map_err(|error| ExecutorError::Failed(format!("读取风格卡失败: {error}")))?
                {
                    fill_style_model_orders(&mut card);
                    let family = StyleFamily::from_card(&card);
                    let model_order = if job.kind == JobKind::Image {
                        card.image_model_order
                    } else {
                        card.video_model_order
                    };
                    requirement = requirement
                        .with_style_family(Some(family))
                        .with_model_order(model_order);
                }
            }
        }
    }
    Ok(prefer_job_models(requirement, &job.input))
}

fn prefer_job_models(requirement: ModelRouteRequirement, input: &Value) -> ModelRouteRequirement {
    let Some(model) = input
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|model| !model.is_empty())
    else {
        return requirement;
    };
    let preferred = input
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|provider| !provider.is_empty())
        .map(|provider| format!("{provider}:{model}"))
        .unwrap_or_else(|| model.to_string());
    let mut requirement = requirement;
    let mut order = Vec::with_capacity(requirement.model_order.len() + 1);
    order.push(preferred);
    order.extend(std::mem::take(&mut requirement.model_order));
    requirement.with_model_order(order)
}

fn prioritize_job_routes(routes: Vec<ModelRoute>, input: &Value) -> Vec<ModelRoute> {
    let model = input
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|model| !model.is_empty());
    let provider = input
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|provider| !provider.is_empty());
    if model.is_none() && provider.is_none() {
        return routes;
    }
    let matched = if let Some(model) = model {
        let exact = provider.and_then(|provider| {
            routes.iter().position(|route| {
                route.provider.eq_ignore_ascii_case(provider)
                    && route.model.eq_ignore_ascii_case(model)
            })
        });
        exact.or_else(|| {
            routes
                .iter()
                .position(|route| route.model.eq_ignore_ascii_case(model))
        })
    } else {
        provider.and_then(|provider| {
            routes
                .iter()
                .position(|route| route.provider.eq_ignore_ascii_case(provider))
        })
    };
    let Some(index) = matched else {
        return routes;
    };
    let mut routes = routes;
    let preferred = routes.remove(index);
    routes.insert(0, preferred);
    routes
}

fn style_id_for_job(
    job: &Job,
    projects: Option<&dyn ProjectRepo>,
) -> Result<Option<String>, ExecutorError> {
    if let Some(target) = job.input.get("redraw_card") {
        if target.get("kind").and_then(Value::as_str) == Some("style") {
            if let Some(id) = target
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
            {
                return Ok(Some(id.to_string()));
            }
        }
    }
    let from_input = input_string(&job.input, "style_id");
    if !from_input.is_empty() {
        return Ok(Some(from_input));
    }
    Ok(project_creative_for_job(job, projects)?
        .map(|creative| creative.visual_style_id.trim().to_string())
        .filter(|id| !id.is_empty()))
}

fn has_non_empty_str(value: &Value, key: &str) -> bool {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|text| !text.is_empty())
}

fn image_cost_input() -> MediaCostInput {
    MediaCostInput {
        kind: JobKind::Image,
        count: 1,
        duration_s: 0.0,
        width: 1024,
        height: 1024,
        fps: 0,
    }
}

/// 视频 MIME → 临时文件扩展名，供 ffmpeg 识别容器。
fn video_extension_for(mime: &str) -> &'static str {
    match mime {
        "video/quicktime" => "mov",
        "video/x-matroska" => "mkv",
        "video/webm" => "webm",
        "video/x-msvideo" => "avi",
        "video/mpeg" => "mpeg",
        _ => "mp4",
    }
}

/// 镜头太多时等距抽样，保证覆盖整段视频且最多 `max` 个。
fn pick_shots(shots: &[(f64, f64)], max: usize) -> Vec<(f64, f64)> {
    if shots.len() <= max {
        return shots.to_vec();
    }
    (0..max)
        .map(|index| shots[index * shots.len() / max])
        .collect()
}

fn extension_for(mime: &str) -> &'static str {
    match mime {
        "audio/mpeg" => "mp3",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/flac" => "flac",
        "audio/mp4" | "audio/aac" => "m4a",
        _ => "wav",
    }
}

fn short_prompt(prompt: &str) -> String {
    let mut out: String = prompt.chars().take(40).collect();
    if prompt.chars().count() > 40 {
        out.push('…');
    }
    out
}

fn parse_aspect_ratio(value: &str) -> Option<f64> {
    let value = value.trim();
    if value.is_empty()
        || value.eq_ignore_ascii_case("auto")
        || value.eq_ignore_ascii_case("adaptive")
    {
        return None;
    }
    let (left, right) = value.split_once(':').or_else(|| value.split_once('/'))?;
    let width: f64 = left.trim().parse().ok()?;
    let height: f64 = right.trim().parse().ok()?;
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let ratio = width / height;
    ((0.2..=5.0).contains(&ratio)).then_some(ratio)
}

/// 统一参数里只给了 `aspect_ratio`、没给宽高时，按任务类型的默认画布换算成
/// 像素宽高；后续各供应商再各自把宽高转换成 size / ratio / resolution。
fn aspect_ratio_dimensions(kind: JobKind, ratio: f64) -> (u32, u32) {
    let round_to = |value: f64, step: f64| -> u32 {
        ((value.max(step) / step).round() * step).max(step) as u32
    };
    if kind == JobKind::Video {
        // 以短边 720 为默认档：16:9→1280x720，9:16→720x1280，1:1→720x720。
        let (width, height) = if ratio >= 1.0 {
            (720.0 * ratio, 720.0)
        } else {
            (720.0, 720.0 / ratio)
        };
        (round_to(width, 2.0), round_to(height, 2.0))
    } else {
        // 图片以约 1024×1024 面积保持画幅，例如 16:9→1360x768。
        let area = 1024.0 * 1024.0;
        let width = (area * ratio).sqrt();
        let height = (area / ratio).sqrt();
        (round_to(width, 16.0), round_to(height, 16.0))
    }
}

fn media_input(input: &Value, kind: JobKind) -> MediaCostInput {
    let count = input
        .get("n")
        .or_else(|| input.get("count"))
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1);
    let explicit_width = input.get("width").and_then(Value::as_u64);
    let explicit_height = input.get("height").and_then(Value::as_u64);
    let ratio = input
        .get("aspect_ratio")
        .and_then(Value::as_str)
        .and_then(parse_aspect_ratio);
    let (default_width, default_height) = ratio
        .map(|ratio| aspect_ratio_dimensions(kind, ratio))
        .unwrap_or_else(|| {
            if kind == JobKind::Video {
                (1280, 720)
            } else {
                (1024, 1024)
            }
        });
    let width = explicit_width
        .or_else(|| {
            explicit_height
                .zip(ratio)
                .map(|(height, ratio)| (height as f64 * ratio).round() as u64)
        })
        .unwrap_or(default_width as u64)
        .clamp(1, 8192) as u32;
    let height = explicit_height
        .or_else(|| {
            explicit_width
                .zip(ratio)
                .map(|(width, ratio)| (width as f64 / ratio).round() as u64)
        })
        .unwrap_or(default_height as u64)
        .clamp(1, 8192) as u32;
    let fps = input
        .get("fps")
        .and_then(Value::as_u64)
        .unwrap_or(24)
        .clamp(1, 120) as u32;
    let duration_s = input
        .get("seconds")
        .or_else(|| input.get("duration_s"))
        .and_then(Value::as_f64)
        .or_else(|| {
            input
                .get("frames")
                .and_then(Value::as_u64)
                .filter(|frames| *frames > 0)
                .map(|frames| frames as f64 / fps as f64)
        })
        .unwrap_or(if kind == JobKind::Video { 6.0 } else { 0.0 })
        .max(if kind == JobKind::Video { 0.1 } else { 0.0 });

    MediaCostInput {
        kind,
        count,
        duration_s,
        width,
        height,
        fps,
    }
}

fn cost_error(error: AppError) -> ExecutorError {
    match error {
        AppError::Unavailable(message) => ExecutorError::Unavailable(message),
        other => ExecutorError::Failed(other.to_string()),
    }
}

fn blockout_prompt(user: &str, max_objects: usize) -> String {
    let min = max_objects.clamp(1, 6);
    format!(
        r##"你是 3D 白模（blockout）场景生成器。只输出一个 JSON 对象，不要 markdown 代码块、不要解释、不要多余文字。

JSON 结构：
{{"version":1,"camera":{{"position":[5,4,8],"target":[0,1,0],"fov":45}},"objects":[{{"id":"hero","type":"box","position":[0,0.9,0],"rotation":[0,0,0],"size":[0.8,1.8,0.6],"color":"#d7dde5","name":"主体"}}],"lights":[{{"position":[6,10,6],"intensity":1.4,"color":"#ffffff"}}]}}

硬性约束：
- type 只能是 box / plane / cylinder；没有材质、贴图、装饰细节
- 对象 {min}–{max_objects} 个；id 唯一，只用字母/数字/下划线/短横线
- y 轴向上，单位米；地面用 plane（size 的 x/z 是长宽），人物/道具用 box 或 cylinder
- size 三个数都大于 0；position/rotation 是三个有限数字，rotation 单位是角度
- color 只能是 #rrggbb，可省略；灯光 1–3 盏，intensity 0–10
- camera.fov 10–120，position 不能和 target 重合
- 只定空间关系，不追求好看；够约束图像/视频生成即可

用户描述：{user}
"##
    )
}

fn blockout_repair_prompt(user: &str, max_objects: usize, previous: &str, error: &str) -> String {
    let previous: String = previous.chars().take(4000).collect();
    format!(
        r##"{}

上一次输出不合法：{error}
上一次输出：
{previous}

请严格按上面的 JSON 结构重新输出，只输出修正后的 JSON 对象，不要解释。"##,
        blockout_prompt(user, max_objects)
    )
}

fn parse_blockout_scene(raw: &str) -> Result<sdw_domain::blockout::BlockoutScene, String> {
    let text = strip_code_fence(raw);
    let start = text
        .find('{')
        .ok_or_else(|| "输出里没有 JSON 对象".to_string())?;
    let end = text
        .rfind('}')
        .ok_or_else(|| "输出里没有 JSON 对象".to_string())?;
    if end <= start {
        return Err("输出里没有完整的 JSON 对象".into());
    }
    let raw: Value =
        serde_json::from_str(&text[start..=end]).map_err(|e| format!("JSON 解析失败: {e}"))?;
    let normalized = normalize_blockout_scene(&raw);
    let scene: sdw_domain::blockout::BlockoutScene =
        serde_json::from_value(normalized).map_err(|e| format!("白模结构不合法: {e}"))?;
    scene.validate().map_err(|e| e.to_string())?;
    Ok(scene)
}

/// 模型常见的轻微偏差（2 元数组、cube/ground 别名、多余材质字段）在这里收敛；
/// 强校验仍在 domain。这样既不让小毛病打断生成，也不放松手写 API 的约束。
fn normalize_blockout_scene(value: &Value) -> Value {
    use serde_json::Value as Json;

    let mut scene = serde_json::Map::new();
    scene.insert("version".into(), json!(1));
    scene.insert(
        "camera".into(),
        Json::Object(normalize_camera(value.get("camera"))),
    );
    let mut ids = std::collections::BTreeSet::new();
    let objects = value
        .get("objects")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .enumerate()
                .filter_map(|(index, item)| {
                    normalize_object(item, index, &mut ids).map(Json::Object)
                })
                .collect()
        })
        .unwrap_or_default();
    scene.insert("objects".into(), Json::Array(objects));
    let lights = value
        .get("lights")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .take(8)
                .map(|item| Json::Object(normalize_light(item)))
                .collect()
        })
        .unwrap_or_default();
    scene.insert("lights".into(), Json::Array(lights));
    Json::Object(scene)
}

fn normalize_camera(value: Option<&Value>) -> serde_json::Map<String, Value> {
    let mut camera = serde_json::Map::new();
    let position = value
        .and_then(|camera| camera.get("position"))
        .map(|value| normalize_vec(value, 3, [5.0, 4.0, 8.0], false))
        .unwrap_or([5.0, 4.0, 8.0]);
    let mut target = value
        .and_then(|camera| camera.get("target"))
        .map(|value| normalize_vec(value, 3, [0.0, 1.0, 0.0], false))
        .unwrap_or([0.0, 1.0, 0.0]);
    if position == target {
        target = [position[0], position[1] + 1.0, position[2] + 1.0];
    }
    let fov = value
        .and_then(|camera| camera.get("fov"))
        .and_then(Value::as_f64)
        .filter(|fov| fov.is_finite())
        .unwrap_or(45.0)
        .clamp(10.0, 120.0);
    camera.insert("position".into(), json!(position));
    camera.insert("target".into(), json!(target));
    camera.insert("fov".into(), json!(fov));
    camera
}

fn normalize_object(
    value: &Value,
    index: usize,
    ids: &mut std::collections::BTreeSet<String>,
) -> Option<serde_json::Map<String, Value>> {
    let raw = value.as_object()?;
    let mut object = serde_json::Map::new();
    let mut id = raw
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("obj_{}", index + 1));
    while !ids.insert(id.clone()) {
        id = format!("{id}_{}", index + 1);
    }
    object.insert("id".into(), json!(id));
    let kind = raw
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("box")
        .trim()
        .to_lowercase();
    let kind = match kind.as_str() {
        "plane" | "ground" | "floor" | "quad" => "plane",
        "cylinder" | "circle" | "pillar" | "tube" => "cylinder",
        _ => "box",
    };
    object.insert("type".into(), json!(kind));
    object.insert(
        "position".into(),
        json!(raw
            .get("position")
            .map(|value| normalize_vec(value, 3, [0.0, 0.0, 0.0], false))
            .unwrap_or([0.0, 0.0, 0.0])),
    );
    object.insert(
        "rotation".into(),
        json!(raw
            .get("rotation")
            .map(|value| normalize_vec(value, 3, [0.0, 0.0, 0.0], false))
            .unwrap_or([0.0, 0.0, 0.0])),
    );
    let mut size = raw
        .get("size")
        .map(|value| normalize_vec(value, 3, [1.0, 1.0, 1.0], kind == "plane"))
        .unwrap_or([1.0, 1.0, 1.0]);
    for item in &mut size {
        if !item.is_finite() || *item <= 0.0 {
            *item = 0.1;
        }
        *item = item.min(1000.0);
    }
    object.insert("size".into(), json!(size));
    if let Some(color) = raw.get("color").and_then(Value::as_str) {
        if let Some(color) = normalize_color(color) {
            object.insert("color".into(), json!(color));
        }
    }
    if let Some(name) = raw.get("name").and_then(Value::as_str) {
        let name: String = name.trim().chars().take(60).collect();
        if !name.is_empty() {
            object.insert("name".into(), json!(name));
        }
    }
    Some(object)
}

fn normalize_light(value: &Value) -> serde_json::Map<String, Value> {
    let mut light = serde_json::Map::new();
    let position = value
        .get("position")
        .map(|value| normalize_vec(value, 3, [6.0, 10.0, 6.0], false))
        .unwrap_or([6.0, 10.0, 6.0]);
    let intensity = value
        .get("intensity")
        .and_then(Value::as_f64)
        .filter(|intensity| intensity.is_finite())
        .unwrap_or(1.2)
        .clamp(0.0, 10.0);
    light.insert("position".into(), json!(position));
    light.insert("intensity".into(), json!(intensity));
    if let Some(color) = value.get("color").and_then(Value::as_str) {
        if let Some(color) = normalize_color(color) {
            light.insert("color".into(), json!(color));
        }
    }
    light
}

fn normalize_vec(value: &Value, length: usize, default: [f64; 3], plane_size: bool) -> [f64; 3] {
    let mut out = default;
    if let Some(number) = value.as_f64() {
        return [number, number, number];
    }
    let Some(items) = value.as_array() else {
        return out;
    };
    for (index, item) in items.iter().take(length).enumerate() {
        if let Some(number) = item.as_f64() {
            if number.is_finite() {
                out[index] = number;
            }
        }
    }
    if items.len() == 2 && length == 3 {
        if plane_size {
            // plane 的 size 是 [宽, 占位, 深]。
            out[2] = out[1];
            out[1] = 1.0;
        } else {
            // 位置/旋转补 0；box 尺寸补默认深度 1。
            out[2] = if default[2] != 0.0 { default[2] } else { 0.0 };
        }
    }
    if items.len() == 1 && length == 3 {
        out = [out[0], out[0], out[0]];
    }
    out
}

fn normalize_color(raw: &str) -> Option<String> {
    let value = raw.trim().to_lowercase();
    let hex = value.strip_prefix('#').unwrap_or(&value);
    match hex.len() {
        6 if hex.chars().all(|c| c.is_ascii_hexdigit()) => Some(format!("#{hex}")),
        3 if hex.chars().all(|c| c.is_ascii_hexdigit()) => {
            let expanded: String = hex.chars().flat_map(|c| [c, c]).collect();
            Some(format!("#{expanded}"))
        }
        _ => None,
    }
}

fn strip_code_fence(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("```") {
        let body = rest.split_once('\n').map(|(_, body)| body).unwrap_or(rest);
        if let Some((body, _)) = body.rsplit_once("```") {
            return body.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn prompt_from_input(input: &Value) -> Result<String, ExecutorError> {
    if let Some(prompt) = input
        .get("prompt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(prompt.to_string());
    }
    if let Some(raw) = input.get("prompt_request") {
        let request: PromptRequest = serde_json::from_value(raw.clone())
            .map_err(|e| ExecutorError::Failed(format!("prompt_request 不合法: {e}")))?;
        let plan = sdw_domain::prompt::compile(&request)
            .map_err(|e| ExecutorError::Failed(e.to_string()))?;
        return Ok(plan.positive);
    }
    Err(ExecutorError::Failed(
        "作业输入缺少非空 prompt 或 prompt_request".into(),
    ))
}

fn input_string(input: &Value, key: &str) -> String {
    input
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_string()
}

fn input_string_list(input: &Value, key: &str) -> Vec<String> {
    match input.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        Some(Value::String(raw)) => raw
            .split([',', '，', '\n'])
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn input_character_ids(input: &Value) -> Vec<CharacterId> {
    input
        .get("character_ids")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|raw| raw.parse::<CharacterId>().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn project_creative_for_job(
    job: &Job,
    projects: Option<&dyn ProjectRepo>,
) -> Result<Option<ProjectCreative>, ExecutorError> {
    let Some(projects) = projects else {
        return Ok(None);
    };
    let project = projects
        .get(&job.project_id)
        .map_err(|error| ExecutorError::Failed(format!("读取工程失败: {error}")))?;
    Ok(project.map(|project| project.creative))
}

async fn prompt_from_project_job(
    job: &Job,
    projects: Option<&dyn ProjectRepo>,
    characters: Option<&CharacterService>,
    cards: Option<&ResourceCardService>,
) -> Result<(String, String), ExecutorError> {
    if job.input.get("redraw_card").is_some() {
        let prompt = input_string(&job.input, "prompt");
        if prompt.trim().is_empty() {
            return Err(ExecutorError::Failed("卡片重绘作业缺少提示词".into()));
        }
        return Ok((prompt, input_string_list(&job.input, "negative").join(", ")));
    }
    let raw_edit_prompt = if job.kind == JobKind::Image
        && job.input.get("prompt_request").is_none()
        && job
            .input
            .get("asset_id")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
    {
        job.input
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    } else {
        None
    };
    let mut request = if let Some(raw) = job.input.get("prompt_request") {
        serde_json::from_value::<PromptRequest>(raw.clone())
            .map_err(|error| ExecutorError::Failed(format!("prompt_request 不合法: {error}")))?
    } else {
        let subject = job
            .input
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                ExecutorError::Failed("作业输入缺少非空 prompt 或 prompt_request".into())
            })?;
        PromptRequest {
            provider: PromptProvider::Generic,
            language: PromptLanguage::Zh,
            subject: subject.to_string(),
            action: input_string(&job.input, "action"),
            camera: input_string(&job.input, "camera"),
            lighting: input_string(&job.input, "lighting"),
            mood: input_string(&job.input, "mood"),
            location: input_string(&job.input, "location"),
            style: input_string(&job.input, "style"),
            characters: Vec::new(),
            dialogue: Vec::new(),
            negative: input_string_list(&job.input, "negative"),
            duration_ms: job.input.get("duration_ms").and_then(Value::as_u64),
            aspect_ratio: input_string(&job.input, "aspect_ratio"),
            max_chars: job
                .input
                .get("max_chars")
                .and_then(Value::as_u64)
                .map(|value| value as usize),
            project: None,
        }
    };

    let creative = project_creative_for_job(job, projects)?;
    if let Some(creative) = creative.as_ref() {
        request.project = Some(creative.clone());
        if request.aspect_ratio.trim().is_empty() {
            request.aspect_ratio = creative.aspect_ratio.clone();
        }
        if request.negative.is_empty() && !creative.negative.trim().is_empty() {
            request.negative.push(creative.negative.clone());
        }
    }

    let style_id = {
        let from_input = input_string(&job.input, "style_id");
        if !from_input.is_empty() {
            Some(from_input)
        } else {
            creative
                .as_ref()
                .map(|creative| creative.visual_style_id.trim().to_string())
                .filter(|id| !id.is_empty())
        }
    };
    if let (Some(cards), Some(style_id)) = (cards, style_id) {
        if let Some((card, _)) = cards
            .get_style(&style_id)
            .map_err(|error| ExecutorError::Failed(format!("读取风格卡失败: {error}")))?
        {
            let card_prompt = if job.kind == JobKind::Video && !card.video_prompt.trim().is_empty()
            {
                card.video_prompt.trim()
            } else if !card.image_prompt.trim().is_empty() {
                card.image_prompt.trim()
            } else {
                card.video_prompt.trim()
            };
            if !card_prompt.is_empty() {
                request.style = append_clause(&request.style, card_prompt);
            }
            if !card.negative.trim().is_empty() {
                request.negative.push(card.negative.clone());
            }
        }
    }

    let mut ids = creative
        .as_ref()
        .map(|creative| creative.character_ids.clone())
        .unwrap_or_default();
    ids.extend(input_character_ids(&job.input));
    let mut seen = std::collections::HashSet::new();
    if let Some(characters) = characters {
        for id in ids {
            if !seen.insert(id) {
                continue;
            }
            if let Ok(card) = characters.get(id) {
                if !request.characters.iter().any(|item| item.name == card.name) {
                    request.characters.push(PromptCharacter {
                        name: card.name,
                        appearance: card.appearance,
                        wardrobe: card.wardrobe,
                        consistency: card.consistency,
                        turnaround_asset_ids: card.turnaround_asset_ids,
                    });
                }
            }
        }
    }

    if let Some(mut prompt) = raw_edit_prompt {
        if !request.style.trim().is_empty() {
            prompt = append_clause(&prompt, request.style.trim());
        }
        return Ok((prompt, request.negative.join(", ")));
    }

    let plan = compile(&request)
        .map_err(|error| ExecutorError::Failed(format!("提示词编译失败: {error}")))?;
    Ok((plan.positive, plan.negative))
}

fn append_clause(existing: &str, addition: &str) -> String {
    let existing = existing.trim();
    let addition = addition.trim();
    if existing.is_empty() {
        addition.to_string()
    } else if addition.is_empty() {
        existing.to_string()
    } else {
        format!("{existing}；{addition}")
    }
}

fn usage_json(usage: crate::ports::UsageStats) -> Value {
    json!({
        "prompt_tokens": usage.prompt_tokens,
        "completion_tokens": usage.completion_tokens,
        "media_seconds": usage.media_seconds,
        "characters": usage.characters
    })
}

fn merge_usage(total: &mut UsageStats, usage: UsageStats) {
    total.prompt_tokens += usage.prompt_tokens;
    total.completion_tokens += usage.completion_tokens;
    total.media_seconds += usage.media_seconds;
    total.characters += usage.characters;
}

fn parse_review_frame(time_s: Option<f64>, text: &str) -> Result<Value, ExecutorError> {
    let fallback_summary = format!(
        "模型未返回可解析的结构化检查结果：{}",
        short_review_text(text, 180)
    );
    let Some(payload) = extract_json_object(text) else {
        return Ok(json!({
            "time_s": time_s,
            "verdict": "needs_attention",
            "summary": fallback_summary,
            "issues": []
        }));
    };

    let mut issues = payload
        .get("issues")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(time_s) = time_s {
        for issue in &mut issues {
            if let Some(object) = issue.as_object_mut() {
                object.entry("time_s").or_insert_with(|| json!(time_s));
            }
        }
    }
    let raw_verdict = payload
        .get("verdict")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let parsed_pass = matches!(
        raw_verdict.as_str(),
        "pass" | "passed" | "ok" | "approved" | "reasonable"
    );
    let verdict = if parsed_pass && issues.is_empty() {
        "passed"
    } else {
        "needs_attention"
    };
    let default_summary = if verdict == "passed" {
        "未发现明显问题"
    } else if issues.is_empty() {
        "模型未给出明确结论，请人工确认"
    } else {
        "发现需要人工关注的内容"
    };
    let summary = payload
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| short_review_text(value, 240))
        .unwrap_or_else(|| default_summary.to_string());
    Ok(json!({
        "time_s": time_s,
        "verdict": verdict,
        "summary": summary,
        "issues": issues
    }))
}

fn extract_json_object(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end < start {
        return None;
    }
    serde_json::from_str(&text[start..=end]).ok()
}

fn short_review_text(value: &str, max_chars: usize) -> String {
    let value = value.trim();
    if value.chars().count() <= max_chars {
        return value.to_string();
    }
    let mut out: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn media_invocation_options(
    base: &Value,
    route_options: &Value,
    provider: &str,
    index: u64,
    invocations: u64,
    job_id: sdw_domain::ids::JobId,
) -> Value {
    let mut options = base.clone();
    let Some(map) = options.as_object_mut() else {
        return options;
    };
    if invocations > 1 {
        let fallback_job_id = job_id.to_string();
        let base_job_id = map
            .get("job_id")
            .and_then(Value::as_str)
            .unwrap_or(&fallback_job_id);
        map.insert(
            "job_id".into(),
            json!(format!("{base_job_id}-{}", index + 1)),
        );
    }
    let base_seed = map
        .get("seed")
        .and_then(Value::as_u64)
        .or_else(|| route_options.get("seed").and_then(Value::as_u64));
    let local_comfy =
        provider.eq_ignore_ascii_case("comfyui") || provider.eq_ignore_ascii_case("comfy_local");
    let seed = base_seed.or_else(|| local_comfy.then(fresh_media_seed));
    if let Some(seed) = seed {
        map.insert("seed".into(), json!(seed.saturating_add(index)));
    }
    options
}

/// ComfyUI 未显式传 seed 时会自行选种；执行器提前生成并写进请求，
/// 让任务详情记录的值与真正提交给工作流的值完全一致。
fn fresh_media_seed() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    nanos ^ COUNTER.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed)
}

fn prompt_session_id(job: &Job, create: bool) -> Option<AgentSessionId> {
    job.input
        .get("prompt_session_id")
        .and_then(Value::as_str)
        .and_then(|raw| raw.trim().parse().ok())
        .or_else(|| create.then(AgentSessionId::new))
}

fn media_execution_metadata(
    job: &Job,
    route: &ModelRoute,
    media: MediaCostInput,
    batch: &MediaBatchResult,
    refine_info: Option<&Value>,
    final_prompt_chars: usize,
) -> Value {
    let first_options = batch
        .calls
        .first()
        .map(|call| &call.options)
        .unwrap_or(&Value::Null);
    let seeds: Vec<u64> = batch
        .calls
        .iter()
        .filter_map(|call| call.options.get("seed").and_then(Value::as_u64))
        .collect();
    let first_seed = seeds.first().copied();

    let mut parameters = serde_json::Map::new();
    for (key, value) in route.options.as_object().into_iter().flatten() {
        if !execution_parameter_hidden(key) && safe_execution_value(value) {
            parameters.insert(key.clone(), value.clone());
        }
    }
    if let Some(input) = job.input.as_object() {
        for (key, value) in input {
            if execution_input_hidden(key) || !safe_execution_value(value) {
                continue;
            }
            parameters.insert(key.clone(), value.clone());
        }
    }
    if let Some(options) = first_options.as_object() {
        for (key, value) in options {
            if !execution_parameter_hidden(key) && safe_execution_value(value) {
                parameters.insert(key.clone(), value.clone());
            }
        }
    }
    let target = PromptTarget {
        kind: job.kind,
        provider: route.provider.clone(),
        model: route.model.clone(),
    };
    let skill = select_prompt_skill(Some(&target));
    let skill_json = json!({
        "id": refine_info
            .and_then(|info| info.get("skill_id"))
            .and_then(Value::as_str)
            .or_else(|| skill.map(|item| item.id.as_str())),
        "title": refine_info
            .and_then(|info| info.get("skill_title"))
            .and_then(Value::as_str)
            .or_else(|| skill.map(|item| item.title.as_str())),
        "source_kind": refine_info
            .and_then(|info| info.get("skill_source_kind"))
            .and_then(Value::as_str)
            .or_else(|| skill.map(|item| item.source_kind.as_str())),
        "source_url": refine_info
            .and_then(|info| info.get("skill_source_url"))
            .and_then(Value::as_str)
            .or_else(|| {
                skill
                    .and_then(|item| item.source_urls.first())
                    .map(String::as_str)
            }),
    });
    let original_prompt = job
        .input
        .get("prompt")
        .and_then(Value::as_str)
        .or_else(|| job.input.get("description").and_then(Value::as_str))
        .unwrap_or_default();
    let session_id = refine_info
        .and_then(|info| info.get("session_id"))
        .and_then(Value::as_str)
        .or_else(|| job.input.get("prompt_session_id").and_then(Value::as_str));
    let first_frame_asset_id = job
        .input
        .get("first_frame_asset_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let last_frame_asset_id = job
        .input
        .get("last_frame_asset_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let edit_asset_id = job
        .input
        .get("asset_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());
    let mask_asset_id = job
        .input
        .get("mask_asset_id")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty());

    json!({
        "provider": route.provider,
        "model": route.model,
        "operation": if batch.edited { "edit" } else { "generate" },
        "width": media.width,
        "height": media.height,
        "fps": media.fps,
        "duration_s": media.duration_s,
        "count": batch.invocations,
        "seed": first_seed,
        "seeds": seeds,
        "parameters": Value::Object(parameters),
        "references": {
            "first_frame_asset_id": first_frame_asset_id,
            "last_frame_asset_id": last_frame_asset_id,
            "base_asset_id": edit_asset_id,
            "mask_asset_id": mask_asset_id,
        },
        "prompt": {
            "session_id": session_id,
            "original_chars": original_prompt.chars().count(),
            "final_chars": final_prompt_chars,
            "skill": skill_json,
            "refine": refine_info.cloned().unwrap_or(Value::Null),
        },
    })
}

fn generated_asset_labels(
    job_id: sdw_domain::ids::JobId,
    route: &ModelRoute,
    media: MediaCostInput,
    edited: bool,
    options: &Value,
    mime: &str,
) -> Vec<(String, String)> {
    let mut labels = vec![
        ("origin".to_string(), "generated".to_string()),
        ("provider".to_string(), route.provider.clone()),
        ("model".to_string(), route.model.clone()),
        (
            "operation".to_string(),
            if edited { "edit" } else { "generate" }.to_string(),
        ),
        ("job_id".to_string(), job_id.to_string()),
        ("mime".to_string(), mime.to_string()),
    ];
    let push_number = |labels: &mut Vec<(String, String)>, key: &str, value: u64| {
        labels.push((key.to_string(), value.to_string()));
    };

    match media.kind {
        JobKind::Image => {
            push_number(&mut labels, "width", u64::from(media.width));
            push_number(&mut labels, "height", u64::from(media.height));
        }
        JobKind::Video => {
            push_number(&mut labels, "width", u64::from(media.width));
            push_number(&mut labels, "height", u64::from(media.height));
            push_number(&mut labels, "fps", u64::from(media.fps));
            labels.push(("duration_s".to_string(), media.duration_s.to_string()));
        }
        JobKind::Audio if media.duration_s > 0.0 => {
            labels.push(("duration_s".to_string(), media.duration_s.to_string()));
        }
        _ => {}
    }
    if media.count > 1 {
        push_number(&mut labels, "count", media.count);
    }

    if let Some(seed) = options
        .get("seed")
        .or_else(|| route.options.get("seed"))
        .and_then(scalar_label_value)
    {
        labels.push(("seed".to_string(), seed));
    }

    for (input_key, label_key) in [
        ("first_frame_asset_id", "reference_first_frame"),
        ("last_frame_asset_id", "reference_last_frame"),
        ("asset_id", "reference_base"),
        ("mask_asset_id", "reference_mask"),
    ] {
        if let Some(value) = options
            .get(input_key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            labels.push((label_key.to_string(), value.to_string()));
        }
    }

    let mut parameters = std::collections::BTreeMap::new();
    for source in [&route.options, options] {
        for key in [
            "steps",
            "cfg",
            "sampler",
            "sampler_name",
            "scheduler",
            "shift",
            "denoise",
            "resolution",
            "ratio",
            "duration",
            "generate_audio",
            "output_format",
            "style_id",
            "aspect_ratio",
            "voice",
            "format",
            "mode",
            "call_method",
        ] {
            if let Some(value) = source.get(key).and_then(scalar_label_value) {
                parameters.insert(key, value);
            }
        }
    }
    labels.extend(
        parameters
            .into_iter()
            .map(|(key, value)| (key.to_string(), value)),
    );
    labels.retain(|(key, value)| !key.trim().is_empty() && !value.trim().is_empty());
    labels
}

fn scalar_label_value(value: &Value) -> Option<String> {
    let raw = match value {
        Value::String(text) => {
            let text = text.trim();
            if text.is_empty() || text.starts_with("data:") {
                return None;
            }
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        }
        Value::Number(number) => number.to_string(),
        Value::Bool(value) => value.to_string(),
        _ => return None,
    };
    let mut text: String = raw.chars().take(160).collect();
    if raw.chars().count() > 160 {
        text.push_str("...");
    }
    (!text.is_empty()).then_some(text)
}

fn execution_input_hidden(key: &str) -> bool {
    matches!(
        key,
        "prompt"
            | "description"
            | "prompt_session_id"
            | "agent_session_id"
            | "revision_of"
            | "revision_asset_id"
            | "revision_request"
            | "width"
            | "height"
            | "fps"
            | "duration_s"
            | "count"
            | "n"
            | "seed"
            | "first_frame_asset_id"
            | "last_frame_asset_id"
            | "asset_id"
            | "mask_asset_id"
            | "first_frame_image"
            | "last_frame_image"
            | "mask_image"
            | "redraw_card"
            | "workflow"
    )
}

fn execution_parameter_hidden(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "api_key",
        "apikey",
        "secret",
        "token",
        "password",
        "cookie",
        "credential",
        "authorization",
        "private_key",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn safe_execution_value(value: &Value) -> bool {
    match value {
        Value::String(text) => !text.trim_start().starts_with("data:"),
        Value::Number(_) | Value::Bool(_) | Value::Null => true,
        Value::Array(items) => items.iter().all(safe_execution_value),
        Value::Object(_) => false,
    }
}

fn generated_filename(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "generated.jpg",
        "image/webp" => "generated.webp",
        "video/mp4" => "generated.mp4",
        "video/webm" => "generated.webm",
        "image/gif" => "generated.gif",
        "audio/mpeg" => "generated.mp3",
        "audio/wav" | "audio/x-wav" => "generated.wav",
        "audio/ogg" | "audio/opus" => "generated.ogg",
        "audio/flac" => "generated.flac",
        "audio/mp4" | "audio/aac" => "generated.m4a",
        _ => "generated.png",
    }
}

fn to_executor_error(error: GatewayError) -> ExecutorError {
    match error {
        GatewayError::Unavailable(message) => ExecutorError::Unavailable(message),
        GatewayError::Failed(message) => ExecutorError::Failed(message),
    }
}

pub fn is_loopback_url(raw: &str) -> bool {
    Url::parse(raw)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
        .map(|host| matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]"))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;

    use serde_json::json;

    use sdw_domain::asset::{Asset, AssetKind};
    use sdw_domain::ids::{AssetId, JobId, ProjectId};
    use sdw_domain::job::Job;

    use super::*;
    use crate::cost::BudgetPolicy;
    use crate::ports::{
        CostAsk, CostGate, CostLedger, CostUsage, GeneratedMedia, ModelRoute, RepoResult,
    };
    use sdw_domain::cost::CostDecision;

    #[derive(Clone)]
    struct Route {
        route: Option<ModelRoute>,
    }

    impl ModelRouteResolver for Route {
        fn resolve(
            &self,
            _project_id: ProjectId,
            _kind: JobKind,
        ) -> Result<Option<ModelRoute>, String> {
            Ok(self.route.clone())
        }
    }

    struct Gateway {
        chat: Result<String, GatewayError>,
        media: Result<GeneratedMedia, GatewayError>,
        transcription: Result<crate::ports::Transcription, GatewayError>,
        vision: Result<crate::ports::VisionResult, GatewayError>,
        prompts: Mutex<Vec<String>>,
        media_requests: Mutex<Vec<crate::ports::MediaRequest>>,
        transcription_requests: Mutex<Vec<crate::ports::TranscriptionRequest>>,
        vision_requests: Mutex<Vec<crate::ports::VisionRequest>>,
        usage: crate::ports::UsageStats,
    }

    impl Gateway {
        fn text(text: &str) -> Self {
            Self {
                chat: Ok(text.into()),
                media: Err(GatewayError::Failed("not used".into())),
                transcription: Err(GatewayError::Failed("not used".into())),
                vision: Err(GatewayError::Failed("not used".into())),
                prompts: Mutex::new(Vec::new()),
                media_requests: Mutex::new(Vec::new()),
                transcription_requests: Mutex::new(Vec::new()),
                vision_requests: Mutex::new(Vec::new()),
                usage: crate::ports::UsageStats::default(),
            }
        }

        fn image(bytes: &[u8]) -> Self {
            Self::media(bytes, "image/png")
        }

        fn vision(text: &str) -> Self {
            Self {
                chat: Err(GatewayError::Failed("not used".into())),
                media: Err(GatewayError::Failed("not used".into())),
                transcription: Err(GatewayError::Failed("not used".into())),
                vision: Ok(crate::ports::VisionResult {
                    text: text.into(),
                    usage: crate::ports::UsageStats {
                        prompt_tokens: 120,
                        completion_tokens: 30,
                        ..crate::ports::UsageStats::default()
                    },
                }),
                prompts: Mutex::new(Vec::new()),
                media_requests: Mutex::new(Vec::new()),
                transcription_requests: Mutex::new(Vec::new()),
                vision_requests: Mutex::new(Vec::new()),
                usage: crate::ports::UsageStats::default(),
            }
        }

        fn asr(text: &str, seconds: f64) -> Self {
            Self {
                chat: Err(GatewayError::Failed("not used".into())),
                media: Err(GatewayError::Failed("not used".into())),
                transcription: Ok(crate::ports::Transcription {
                    text: text.into(),
                    seconds,
                    segments: vec![crate::ports::TranscriptionSegment {
                        start: 0.0,
                        end: seconds.max(1.0),
                        text: text.into(),
                    }],
                }),
                vision: Err(GatewayError::Failed("not used".into())),
                prompts: Mutex::new(Vec::new()),
                media_requests: Mutex::new(Vec::new()),
                transcription_requests: Mutex::new(Vec::new()),
                vision_requests: Mutex::new(Vec::new()),
                usage: crate::ports::UsageStats::default(),
            }
        }

        fn media(bytes: &[u8], mime: &str) -> Self {
            Self {
                chat: Err(GatewayError::Failed("not used".into())),
                media: Ok(GeneratedMedia {
                    bytes: bytes.to_vec(),
                    mime: mime.into(),
                    usage: crate::ports::UsageStats::default(),
                }),
                transcription: Err(GatewayError::Failed("not used".into())),
                vision: Err(GatewayError::Failed("not used".into())),
                prompts: Mutex::new(Vec::new()),
                media_requests: Mutex::new(Vec::new()),
                transcription_requests: Mutex::new(Vec::new()),
                vision_requests: Mutex::new(Vec::new()),
                usage: crate::ports::UsageStats::default(),
            }
        }
    }

    #[async_trait]
    impl ModelGateway for Gateway {
        async fn chat(
            &self,
            _route: &ModelRoute,
            prompt: &str,
            _max_tokens: u64,
        ) -> Result<String, GatewayError> {
            self.prompts.lock().unwrap().push(prompt.to_string());
            self.chat.clone()
        }

        async fn chat_with_usage(
            &self,
            route: &ModelRoute,
            prompt: &str,
            max_tokens: u64,
        ) -> Result<(String, crate::ports::UsageStats), GatewayError> {
            let text = self.chat(route, prompt, max_tokens).await?;
            Ok((text, self.usage))
        }

        async fn media(
            &self,
            _route: &ModelRoute,
            request: &crate::ports::MediaRequest,
        ) -> Result<GeneratedMedia, GatewayError> {
            self.prompts.lock().unwrap().push(request.prompt.clone());
            self.media_requests.lock().unwrap().push(request.clone());
            self.media.clone()
        }

        async fn transcribe(
            &self,
            _route: &ModelRoute,
            request: &crate::ports::TranscriptionRequest,
        ) -> Result<crate::ports::Transcription, GatewayError> {
            self.transcription_requests
                .lock()
                .unwrap()
                .push(request.clone());
            self.transcription.clone()
        }

        async fn vision(
            &self,
            _route: &ModelRoute,
            request: &crate::ports::VisionRequest,
        ) -> Result<crate::ports::VisionResult, GatewayError> {
            self.vision_requests.lock().unwrap().push(request.clone());
            self.vision.clone()
        }
    }

    type CapturedLabels = Vec<(AssetId, Vec<(String, String)>)>;

    #[derive(Default)]
    struct Sink {
        imports: Mutex<Vec<(ProjectId, String, Vec<u8>)>>,
        labels: Mutex<CapturedLabels>,
    }

    impl GeneratedAssetSink for Sink {
        fn import(
            &self,
            project_id: ProjectId,
            filename: &str,
            bytes: &[u8],
        ) -> Result<Asset, crate::error::AppError> {
            self.imports
                .lock()
                .unwrap()
                .push((project_id, filename.to_string(), bytes.to_vec()));
            Asset::new(
                AssetId::new(),
                project_id,
                None,
                AssetKind::Image,
                "hash",
                format!("assets/{filename}"),
                bytes.len() as u64,
            )
            .map_err(crate::error::AppError::Domain)
        }

        fn add_generated_labels(
            &self,
            asset_id: AssetId,
            labels: &[(String, String)],
        ) -> Result<(), crate::error::AppError> {
            self.labels
                .lock()
                .unwrap()
                .push((asset_id, labels.to_vec()));
            Ok(())
        }
    }

    struct TestEstimator {
        total: f64,
        threshold: f64,
    }

    impl crate::ports::CostEstimator for TestEstimator {
        fn estimate_text(
            &self,
            route: &ModelRoute,
            _prompt_chars: usize,
            _max_output_tokens: u64,
        ) -> sdw_domain::cost::CostEstimate {
            estimate(route, self.total)
        }

        fn estimate_media(
            &self,
            route: &ModelRoute,
            input: crate::ports::MediaCostInput,
        ) -> sdw_domain::cost::CostEstimate {
            estimate(route, self.total * input.count as f64)
        }

        fn threshold_cny(&self) -> f64 {
            self.threshold
        }

        fn actual_text_cost(
            &self,
            _route: &ModelRoute,
            prompt_tokens: u64,
            completion_tokens: u64,
        ) -> Option<f64> {
            Some((prompt_tokens + completion_tokens) as f64 / 1000.0)
        }
    }

    fn estimate(route: &ModelRoute, total: f64) -> sdw_domain::cost::CostEstimate {
        use sdw_domain::cost::{CostConfidence, CostEstimate, CostItem};
        CostEstimate::from_items(
            "CNY",
            CostConfidence::Official,
            "test",
            None,
            vec![CostItem::new(route.model.clone(), 1.0, "次", total, total)],
        )
    }

    struct TestGate {
        decision: Mutex<CostDecision>,
        asks: Mutex<Vec<CostAsk>>,
    }

    #[async_trait]
    impl CostGate for TestGate {
        async fn ask(
            &self,
            summary: String,
            estimate: sdw_domain::cost::CostEstimate,
            local_available: bool,
            local_reason: String,
        ) -> CostDecision {
            self.asks.lock().unwrap().push(CostAsk {
                id: "cost_1".into(),
                summary,
                estimate,
                local_available,
                local_reason,
                created_at: 0,
            });
            *self.decision.lock().unwrap()
        }

        async fn pending(&self) -> Option<CostAsk> {
            self.asks.lock().unwrap().last().cloned()
        }

        async fn answer(&self, _id: &str, decision: CostDecision) -> bool {
            *self.decision.lock().unwrap() = decision;
            true
        }
    }

    #[derive(Default)]
    struct TestLedger {
        usages: Mutex<Vec<CostUsage>>,
        updates: Mutex<Vec<(String, crate::ports::UsageUpdate)>>,
    }

    impl CostLedger for TestLedger {
        fn record(&self, usage: &CostUsage) -> RepoResult<()> {
            self.usages.lock().unwrap().push(usage.clone());
            Ok(())
        }

        fn update_usage(&self, id: &str, update: &crate::ports::UsageUpdate) -> RepoResult<bool> {
            self.updates.lock().unwrap().push((id.to_string(), *update));
            Ok(true)
        }

        fn month_total(&self, _currency: &str) -> RepoResult<f64> {
            Ok(self.usages.lock().unwrap().iter().map(|u| u.total).sum())
        }

        fn void_usage(&self, id: &str) -> RepoResult<bool> {
            let mut usages = self.usages.lock().unwrap();
            let before = usages.len();
            usages.retain(|usage| usage.id != id);
            Ok(usages.len() != before)
        }
    }

    fn cost_service(
        total: f64,
        decision: CostDecision,
    ) -> (Arc<CostService>, Arc<TestGate>, Arc<TestLedger>) {
        let gate = Arc::new(TestGate {
            decision: Mutex::new(decision),
            asks: Mutex::new(Vec::new()),
        });
        let ledger = Arc::new(TestLedger::default());
        let svc = CostService::new(
            Arc::new(TestEstimator {
                total,
                threshold: 1.0,
            }),
            gate.clone(),
            ledger.clone(),
            BudgetPolicy::default(),
        );
        (Arc::new(svc), gate, ledger)
    }

    fn route(base_url: &str) -> ModelRoute {
        ModelRoute {
            provider: "openai_compatible".into(),
            base_url: base_url.into(),
            model: "local".into(),
            api_key_env: None,
            timeout_secs: 60,
            options: json!({}),
        }
    }

    fn job(kind: JobKind, input: Value) -> Job {
        Job::new(JobId::new(), ProjectId::new(), kind, input).unwrap()
    }

    fn media_prompt(lead: &str) -> String {
        format!(
            "{lead}；{}",
            "主体动作与环境层次清晰，光线、色彩、材质和镜头构图具体可观察，保持人物与场景连续，画面无多余文字、无水印、无畸形肢体。".repeat(4)
        )
    }

    fn executor(
        route: Option<ModelRoute>,
        gateway: Arc<Gateway>,
        sink: Arc<Sink>,
    ) -> ModelExecutor {
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        executor_with_cost(route, gateway, sink, costs)
    }

    fn executor_with_cost(
        route: Option<ModelRoute>,
        gateway: Arc<dyn crate::ports::ModelGateway>,
        sink: Arc<Sink>,
        costs: Arc<CostService>,
    ) -> ModelExecutor {
        ModelExecutor::new(Arc::new(Route { route }), gateway, sink, costs)
    }

    #[tokio::test]
    async fn text_job_returns_gateway_text() {
        let gateway = Arc::new(Gateway::text("hello"));
        let sink = Arc::new(Sink::default());
        let ex = executor(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            sink,
        );
        let out = ex
            .execute(&job(JobKind::Text, json!({"prompt": "say hi"})))
            .await
            .unwrap();
        assert_eq!(out["text"], "hello");
        assert_eq!(gateway.prompts.lock().unwrap()[0], "say hi");
    }

    #[tokio::test]
    async fn image_job_imports_asset() {
        let gateway = Arc::new(Gateway::image(b"png"));
        let sink = Arc::new(Sink::default());
        let ex = executor(
            Some(route("http://localhost:8080/v1")),
            gateway,
            sink.clone(),
        );
        let out = ex
            .execute(&job(JobKind::Image, json!({"prompt": media_prompt("cat")})))
            .await
            .unwrap();
        assert!(out["asset_id"].as_str().is_some());
        assert_eq!(sink.imports.lock().unwrap()[0].1, "generated.png");
    }

    #[tokio::test]
    async fn generated_assets_record_actual_generation_parameters_as_labels() {
        let gateway = Arc::new(Gateway::image(b"png"));
        let sink = Arc::new(Sink::default());
        let mut model_route = route("http://localhost:8080/v1");
        model_route.provider = "ark".into();
        model_route.model = "seedream-4".into();
        model_route.options = json!({
            "steps": 50,
            "sampler": "dpmpp",
            "workflow": {"secret": "ignored"}
        });
        let ex = executor(Some(model_route), gateway, sink.clone());
        let generated = job(
            JobKind::Image,
            json!({
                "prompt": media_prompt("雨夜街角"),
                "width": 768,
                "height": 1280,
                "seed": 42,
                "n": 2,
                "steps": 30,
                "cfg": 7.5,
                "style_id": "noir",
                "aspect_ratio": "9:16",
                "first_frame_image": "data:image/png;base64,ignored"
            }),
        );
        let expected_job_id = generated.id.to_string();
        let out = ex.execute(&generated).await.unwrap();

        assert_eq!(out["asset_ids"].as_array().unwrap().len(), 2);
        let labels = sink.labels.lock().unwrap().clone();
        assert_eq!(labels.len(), 2);
        let value = |asset_index: usize, key: &str| {
            labels[asset_index]
                .1
                .iter()
                .find(|(item, _)| item == key)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(value(0, "origin"), Some("generated"));
        assert_eq!(value(0, "provider"), Some("ark"));
        assert_eq!(value(0, "model"), Some("seedream-4"));
        assert_eq!(value(0, "operation"), Some("generate"));
        assert_eq!(value(0, "width"), Some("768"));
        assert_eq!(value(0, "height"), Some("1280"));
        assert_eq!(value(0, "count"), Some("2"));
        assert_eq!(value(0, "steps"), Some("30"));
        assert_eq!(value(0, "cfg"), Some("7.5"));
        assert_eq!(value(0, "sampler"), Some("dpmpp"));
        assert_eq!(value(0, "style_id"), Some("noir"));
        assert_eq!(value(0, "aspect_ratio"), Some("9:16"));
        assert_eq!(value(0, "seed"), Some("42"));
        assert_eq!(value(1, "seed"), Some("43"));
        assert_eq!(value(0, "mime"), Some("image/png"));
        assert_eq!(value(0, "job_id"), Some(expected_job_id.as_str()));
        assert_eq!(value(1, "job_id"), Some(expected_job_id.as_str()));
        assert!(!labels
            .iter()
            .flat_map(|(_, items)| items)
            .any(|(_, value)| value.contains("data:image") || value.contains("secret")));
    }

    #[tokio::test]
    async fn batch_image_job_splits_into_single_invocations_and_aggregates_usage() {
        let mut base = Gateway::image(b"png");
        if let Ok(media) = &mut base.media {
            media.usage = UsageStats {
                media_seconds: 1.25,
                ..UsageStats::default()
            };
        }
        let gateway = Arc::new(base);
        let sink = Arc::new(Sink::default());
        let ex = executor(
            Some(route("https://api.example.com/v1")),
            gateway.clone(),
            sink.clone(),
        );
        let batch_job = job(
            JobKind::Image,
            json!({"prompt": media_prompt("cat"), "n": 3, "seed": 9}),
        );
        let out = ex.execute(&batch_job).await.unwrap();

        assert_eq!(out["asset_id"], out["asset_ids"][0]);
        assert_eq!(out["asset_ids"].as_array().unwrap().len(), 3);
        assert_eq!(out["assets"].as_array().unwrap().len(), 3);
        assert_eq!(out["count"], 3);
        assert_eq!(out["invocations"], 3);
        assert_eq!(out["usage"]["media_seconds"], 3.75);
        assert_eq!(sink.imports.lock().unwrap().len(), 3);

        let requests = gateway.media_requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests.iter().all(|request| request.count == 1));
        assert_eq!(requests[0].options["job_id"], format!("{}-1", batch_job.id));
        assert_eq!(requests[0].options["seed"], 9);
        assert_eq!(requests[1].options["seed"], 10);
        assert_eq!(requests[2].options["seed"], 11);
    }

    #[tokio::test]
    async fn execution_metadata_records_model_seed_and_references_without_data_url() {
        struct FrameSource(AssetId);
        impl crate::ports::AssetFileSource for FrameSource {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                if id != self.0 {
                    return Err(crate::error::AppError::not_found("frame"));
                }
                Ok(crate::ports::AssetBytes {
                    bytes: b"frame-png".to_vec(),
                    mime: "image/png".into(),
                })
            }
        }

        let frame_id = AssetId::new();
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let mut media_route = route("https://api.example.com/v1");
        media_route.provider = "ark".into();
        media_route.model = "doubao-seedance-2-0-fast-260128".into();
        let ex = ModelExecutor::new(
            Arc::new(Route {
                route: Some(media_route),
            }),
            gateway,
            sink,
            costs,
        )
        .with_asset_source(Arc::new(FrameSource(frame_id)));
        let out = ex
            .execute(&job(
                JobKind::Video,
                json!({
                    "prompt": media_prompt("雨夜跟拍"),
                    "width": 1280,
                    "height": 720,
                    "duration_s": 5,
                    "count": 2,
                    "seed": 11,
                    "steps": 20,
                    "sampler": "euler",
                    "first_frame_asset_id": frame_id.to_string()
                }),
            ))
            .await
            .unwrap();

        assert_eq!(out["execution"]["provider"], "ark");
        assert_eq!(out["execution"]["model"], "doubao-seedance-2-0-fast-260128");
        assert_eq!(out["execution"]["seed"], 11);
        assert_eq!(out["execution"]["seeds"], json!([11, 12]));
        assert_eq!(out["execution"]["width"], 1280);
        assert_eq!(out["execution"]["height"], 720);
        assert_eq!(out["execution"]["duration_s"], 5.0);
        assert_eq!(out["execution"]["parameters"]["steps"], 20);
        assert_eq!(out["execution"]["parameters"]["sampler"], "euler");
        assert_eq!(
            out["execution"]["references"]["first_frame_asset_id"],
            frame_id.to_string()
        );
        let serialized = serde_json::to_string(&out["execution"]).unwrap();
        assert!(!serialized.contains("data:image"));
        assert!(!serialized.contains("frame-png"));
    }

    #[tokio::test]
    async fn comfyui_generated_seed_is_recorded_from_the_actual_request() {
        let gateway = Arc::new(Gateway::image(b"png"));
        let sink = Arc::new(Sink::default());
        let mut comfy_route = route("http://127.0.0.1:8188");
        comfy_route.provider = "comfyui".into();
        comfy_route.model = "sdxl-fp8".into();
        let ex = executor(Some(comfy_route), gateway.clone(), sink);
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": media_prompt("雨夜街角"),
                    "ai_refine": false
                }),
            ))
            .await
            .unwrap();
        let request_seed = gateway.media_requests.lock().unwrap()[0].options["seed"]
            .as_u64()
            .expect("ComfyUI 请求必须带真实 seed");
        assert_eq!(out["seed"], request_seed);
        assert_eq!(out["execution"]["seed"], request_seed);
        assert_eq!(out["execution"]["seeds"], json!([request_seed]));
    }

    #[tokio::test]
    async fn media_prompt_hard_limit_rejects_short_prompt_even_without_project_context() {
        let ex = executor(
            Some(route("http://localhost:8080/v1")),
            Arc::new(Gateway::image(b"png")),
            Arc::new(Sink::default()),
        );
        let error = ex
            .execute(&job(
                JobKind::Image,
                json!({"prompt": "太短", "ai_refine": false}),
            ))
            .await
            .unwrap_err();
        assert!(
            matches!(error, ExecutorError::Failed(message) if message.contains("大于 200 字符"))
        );
    }

    #[tokio::test]
    async fn batch_video_job_applies_duration_fallback_per_invocation() {
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let sink = Arc::new(Sink::default());
        let ex = executor(
            Some(route("http://localhost:8080/v1")),
            gateway.clone(),
            sink.clone(),
        );
        let out = ex
            .execute(&job(
                JobKind::Video,
                json!({
                    "prompt": media_prompt("推镜"),
                    "count": 2,
                    "duration_s": 2.5
                }),
            ))
            .await
            .unwrap();

        assert_eq!(out["count"], 2);
        assert_eq!(out["usage"]["media_seconds"], 5.0);
        let requests = gateway.media_requests.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests
            .iter()
            .all(|request| request.count == 1 && request.duration_s == 2.5));
    }

    #[tokio::test]
    async fn batch_invocations_are_dispatched_concurrently() {
        #[derive(Default)]
        struct ConcurrentGateway {
            active: AtomicUsize,
            max_active: AtomicUsize,
            calls: AtomicUsize,
        }

        #[async_trait]
        impl crate::ports::ModelGateway for ConcurrentGateway {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                Err(GatewayError::Failed("not used".into()))
            }

            async fn media(
                &self,
                _route: &ModelRoute,
                request: &MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_active.fetch_max(active, Ordering::SeqCst);
                self.calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(20)).await;
                self.active.fetch_sub(1, Ordering::SeqCst);
                Ok(GeneratedMedia {
                    bytes: request.prompt.as_bytes().to_vec(),
                    mime: "image/png".into(),
                    usage: UsageStats::default(),
                })
            }
        }

        let gateway = Arc::new(ConcurrentGateway::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        );
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({"prompt": media_prompt("cat"), "n": 4}),
            ))
            .await
            .unwrap();

        assert_eq!(out["asset_ids"].as_array().unwrap().len(), 4);
        assert_eq!(gateway.calls.load(Ordering::SeqCst), 4);
        assert!(gateway.max_active.load(Ordering::SeqCst) >= 2);
    }

    #[tokio::test]
    async fn failed_primary_model_uses_next_candidate() {
        struct Candidates;

        impl ModelRouteResolver for Candidates {
            fn resolve(
                &self,
                _project_id: ProjectId,
                _kind: JobKind,
            ) -> Result<Option<ModelRoute>, String> {
                Ok(None)
            }

            fn resolve_candidates_for(
                &self,
                _project_id: ProjectId,
                _requirement: &ModelRouteRequirement,
            ) -> Result<Vec<ModelRoute>, String> {
                Ok(vec![
                    ModelRoute {
                        model: "primary".into(),
                        ..route("https://api.example.com/v1")
                    },
                    ModelRoute {
                        model: "backup".into(),
                        ..route("https://api.example.com/v1")
                    },
                ])
            }
        }

        struct FailoverGateway {
            called: Mutex<Vec<String>>,
        }

        #[async_trait]
        impl ModelGateway for FailoverGateway {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                Err(GatewayError::Failed("not used".into()))
            }

            async fn media(
                &self,
                route: &ModelRoute,
                _request: &MediaRequest,
            ) -> Result<crate::ports::GeneratedMedia, GatewayError> {
                self.called.lock().unwrap().push(route.model.clone());
                if route.model == "primary" {
                    return Err(GatewayError::Failed("模型未开通".into()));
                }
                Ok(crate::ports::GeneratedMedia {
                    bytes: b"backup-image".to_vec(),
                    mime: "image/png".into(),
                    usage: UsageStats::default(),
                })
            }
        }

        let gateway = Arc::new(FailoverGateway {
            called: Mutex::new(Vec::new()),
        });
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(Arc::new(Candidates), gateway.clone(), sink.clone(), costs);
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({"prompt": media_prompt("cat"), "n": 1, "ai_refine": false}),
            ))
            .await
            .unwrap();

        assert_eq!(out["model"], "backup");
        assert_eq!(out["fallback_from"], "primary");
        assert_eq!(out["fallback_used"], "backup");
        assert_eq!(out["fallback_index"], 1);
        assert_eq!(
            gateway.called.lock().unwrap().as_slice(),
            ["primary".to_string(), "backup".to_string()]
        );
        assert_eq!(sink.imports.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn failed_batch_invocation_takes_no_charge_but_keeps_successful_assets() {
        struct PartialBatchGateway {
            calls: Mutex<Vec<String>>,
        }

        #[async_trait]
        impl crate::ports::ModelGateway for PartialBatchGateway {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                Err(GatewayError::Failed("not used".into()))
            }

            async fn media(
                &self,
                _route: &ModelRoute,
                request: &MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                let job_id = request
                    .options
                    .get("job_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                self.calls.lock().unwrap().push(job_id.clone());
                if job_id.ends_with("-2") {
                    return Err(GatewayError::Failed("第二次调用失败".into()));
                }
                Ok(GeneratedMedia {
                    bytes: format!("image-{job_id}").into_bytes(),
                    mime: "image/png".into(),
                    usage: UsageStats::default(),
                })
            }
        }

        let gateway = Arc::new(PartialBatchGateway {
            calls: Mutex::new(Vec::new()),
        });
        let sink = Arc::new(Sink::default());
        let (costs, _gate, ledger) = cost_service(1.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            gateway.clone(),
            sink.clone(),
            costs,
        );
        let error = ex
            .execute(&job(
                JobKind::Image,
                json!({"prompt": media_prompt("cat"), "n": 3}),
            ))
            .await
            .unwrap_err();

        assert!(matches!(error, ExecutorError::Failed(message) if message.contains("第二次")));
        assert_eq!(gateway.calls.lock().unwrap().len(), 3);
        assert_eq!(sink.imports.lock().unwrap().len(), 2);
        assert_eq!(ledger.usages.lock().unwrap().len(), 2);
        assert_eq!(ledger.updates.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn image_edit_job_reads_base_and_mask() {
        struct EditAssets {
            base: AssetId,
            mask: AssetId,
        }
        impl crate::ports::AssetFileSource for EditAssets {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                if id == self.base {
                    return Ok(crate::ports::AssetBytes {
                        bytes: b"base-png".to_vec(),
                        mime: "image/png".into(),
                    });
                }
                if id == self.mask {
                    return Ok(crate::ports::AssetBytes {
                        bytes: b"mask-png".to_vec(),
                        mime: "image/png".into(),
                    });
                }
                Err(crate::error::AppError::not_found("missing"))
            }
        }

        struct EditGateway {
            requests: Mutex<Vec<crate::ports::ImageEditRequest>>,
        }
        #[async_trait]
        impl crate::ports::ModelGateway for EditGateway {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                Err(GatewayError::Failed("not used".into()))
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                Err(GatewayError::Failed("not used".into()))
            }
            async fn edit_image(
                &self,
                _route: &ModelRoute,
                request: &crate::ports::ImageEditRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                self.requests.lock().unwrap().push(request.clone());
                Ok(GeneratedMedia {
                    bytes: b"edited-png".to_vec(),
                    mime: "image/png".into(),
                    usage: crate::ports::UsageStats::default(),
                })
            }
        }

        let base = AssetId::new();
        let mask = AssetId::new();
        let gateway = Arc::new(EditGateway {
            requests: Mutex::new(Vec::new()),
        });
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(
            Arc::new(Route {
                route: Some(route("http://localhost:8080/v1")),
            }),
            gateway.clone(),
            sink.clone(),
            costs,
        )
        .with_asset_source(Arc::new(EditAssets { base, mask }));
        let prompt = media_prompt("把背景换成夜空");
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": prompt.clone(),
                    "asset_id": base.to_string(),
                    "mask_asset_id": mask.to_string(),
                    "width": 768,
                    "height": 512
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["edited"], true);
        assert!(out["asset_id"].as_str().is_some());
        assert_eq!(sink.imports.lock().unwrap()[0].2, b"edited-png");
        let requests = gateway.requests.lock().unwrap();
        assert_eq!(requests[0].bytes, b"base-png");
        assert!(requests[0].prompt.starts_with(&prompt));
        assert!(requests[0].prompt.contains("保持人物姿势"));
        assert_eq!(requests[0].width, 768);
        assert_eq!(requests[0].height, 512);
        assert_eq!(requests[0].mask.as_ref().unwrap().bytes, b"mask-png");
    }

    #[tokio::test]
    async fn image_edit_preserves_subject_and_pose_without_text_refine() {
        struct OneAsset(AssetId);
        impl crate::ports::AssetFileSource for OneAsset {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                assert_eq!(id, self.0);
                Ok(crate::ports::AssetBytes {
                    bytes: b"base-png".to_vec(),
                    mime: "image/png".into(),
                })
            }
        }
        struct CaptureEdit {
            requests: Mutex<Vec<crate::ports::ImageEditRequest>>,
        }
        #[async_trait]
        impl crate::ports::ModelGateway for CaptureEdit {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                panic!("图生图底图模板不应调用文本模型改写提示词");
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                panic!("图生图应走 edit_image");
            }
            async fn edit_image(
                &self,
                _route: &ModelRoute,
                request: &crate::ports::ImageEditRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                self.requests.lock().unwrap().push(request.clone());
                Ok(GeneratedMedia {
                    bytes: b"anime-png".to_vec(),
                    mime: "image/png".into(),
                    usage: crate::ports::UsageStats::default(),
                })
            }
        }

        let base = AssetId::new();
        let gateway = Arc::new(CaptureEdit {
            requests: Mutex::new(Vec::new()),
        });
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(
            Arc::new(Route {
                route: Some(route("http://localhost:8080/v1")),
            }),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(OneAsset(base)));
        let out = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": "二次元化",
                    "asset_id": base.to_string(),
                    "ai_refine": true
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["edited"], true);
        let requests = gateway.requests.lock().unwrap();
        let prompt = &requests[0].prompt;
        assert!(prompt.contains("二次元化"));
        assert!(prompt.contains("保持人物姿势"));
        assert!(prompt.contains("不改变人物长相和姿势"));
        assert!(prompt.contains("禁止新增或改写服装、道具、背景"));
        assert!(prompt.chars().count() > PROMPT_MIN_CHARS_EXCLUSIVE);
        assert_eq!(out["ai_refine"]["skipped_llm_refine"], true);
        assert_eq!(
            requests[0].options["negative"]
                .as_str()
                .unwrap()
                .contains("水印"),
            true
        );
    }

    #[tokio::test]
    async fn image_edit_fits_requested_box_to_base_aspect_ratio() {
        struct BigPngAsset(AssetId);
        impl crate::ports::AssetFileSource for BigPngAsset {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                assert_eq!(id, self.0);
                Ok(crate::ports::AssetBytes {
                    bytes: include_bytes!("../../../fixtures/v2/big.png").to_vec(),
                    mime: "image/png".into(),
                })
            }
        }
        struct CaptureEdit {
            requests: Mutex<Vec<crate::ports::ImageEditRequest>>,
        }
        #[async_trait]
        impl crate::ports::ModelGateway for CaptureEdit {
            async fn chat(
                &self,
                _route: &ModelRoute,
                _prompt: &str,
                _max_tokens: u64,
            ) -> Result<String, GatewayError> {
                panic!("图生图不应调用文本模型");
            }
            async fn media(
                &self,
                _route: &ModelRoute,
                _request: &crate::ports::MediaRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                panic!("图生图应走 edit_image");
            }
            async fn edit_image(
                &self,
                _route: &ModelRoute,
                request: &crate::ports::ImageEditRequest,
            ) -> Result<GeneratedMedia, GatewayError> {
                self.requests.lock().unwrap().push(request.clone());
                Ok(GeneratedMedia {
                    bytes: b"edited-png".to_vec(),
                    mime: "image/png".into(),
                    usage: crate::ports::UsageStats::default(),
                })
            }
        }
        let base = AssetId::new();
        let gateway = Arc::new(CaptureEdit {
            requests: Mutex::new(Vec::new()),
        });
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = ModelExecutor::new(
            Arc::new(Route {
                route: Some(route("http://localhost:8080/v1")),
            }),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(BigPngAsset(base)));
        ex.execute(&job(
            JobKind::Image,
            json!({
                "prompt": "二次元化",
                "asset_id": base.to_string(),
                "width": 1024,
                "height": 1024
            }),
        ))
        .await
        .unwrap();
        let requests = gateway.requests.lock().unwrap();
        // fixtures/v2/big.png 是 320x180（16:9），放进 1024x1024 应得到 1024x576。
        assert_eq!(requests[0].width, 1024);
        assert_eq!(requests[0].height, 576);
    }

    #[tokio::test]
    async fn image_edit_rejects_non_image_base() {
        struct AudioAsset;
        impl crate::ports::AssetFileSource for AudioAsset {
            fn read(
                &self,
                _id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                Ok(crate::ports::AssetBytes {
                    bytes: b"wav".to_vec(),
                    mime: "audio/wav".into(),
                })
            }
        }
        let ex = executor(
            Some(route("http://localhost:8080/v1")),
            Arc::new(Gateway::image(b"png")),
            Arc::new(Sink::default()),
        )
        .with_asset_source(Arc::new(AudioAsset));
        let error = ex
            .execute(&job(
                JobKind::Image,
                json!({
                    "prompt": media_prompt("重绘"),
                    "asset_id": AssetId::new().to_string()
                }),
            ))
            .await
            .unwrap_err();
        assert!(matches!(error, ExecutorError::Failed(message) if message.contains("图片")));
    }

    struct Scripted {
        replies: Mutex<std::collections::VecDeque<String>>,
        calls: Mutex<Vec<String>>,
    }

    impl Scripted {
        fn new(replies: Vec<String>) -> Self {
            Self {
                replies: Mutex::new(replies.into()),
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl crate::ports::ModelGateway for Scripted {
        async fn chat(
            &self,
            _route: &ModelRoute,
            prompt: &str,
            max_tokens: u64,
        ) -> Result<String, GatewayError> {
            self.chat_with_usage(_route, prompt, max_tokens)
                .await
                .map(|(text, _)| text)
        }
        async fn chat_with_usage(
            &self,
            _route: &ModelRoute,
            prompt: &str,
            _max_tokens: u64,
        ) -> Result<(String, crate::ports::UsageStats), GatewayError> {
            self.calls.lock().unwrap().push(prompt.to_string());
            let reply = self
                .replies
                .lock()
                .unwrap()
                .pop_front()
                .ok_or_else(|| GatewayError::Failed("没有预设回复".into()))?;
            Ok((
                reply,
                crate::ports::UsageStats {
                    prompt_tokens: 100,
                    completion_tokens: 20,
                    ..crate::ports::UsageStats::default()
                },
            ))
        }
        async fn media(
            &self,
            _route: &ModelRoute,
            _request: &crate::ports::MediaRequest,
        ) -> Result<GeneratedMedia, GatewayError> {
            Err(GatewayError::Failed("not used".into()))
        }
    }

    fn blockout_job() -> Job {
        job(
            JobKind::Text,
            json!({"prompt": "两个人隔着桌子对峙", "format": "blockout"}),
        )
    }

    #[test]
    fn normalizes_loose_model_output() {
        let raw = r##"```json
{"version":1,
 "camera":{"position":[3,3,3],"target":[3,3,3],"fov":200},
 "objects":[
   {"id":"a","type":"cube","position":[0,1],"size":[2,3],"material":"wood"},
   {"id":"a","type":"ground","position":[0,0],"size":[10,10]},
   {"type":"circle","position":[1,1,1],"size":2,"color":"#abc"}
 ],
 "lights":[{"position":[1,2],"intensity":50}]}
```"##;
        let scene = parse_blockout_scene(raw).unwrap();
        assert_eq!(scene.objects.len(), 3);
        assert_eq!(scene.objects[0].kind.as_str(), "box");
        assert_eq!(scene.objects[0].position, [0.0, 1.0, 0.0]);
        assert_eq!(scene.objects[0].size, [2.0, 3.0, 1.0]);
        assert_eq!(scene.objects[1].id, "a_2");
        assert_eq!(scene.objects[1].kind.as_str(), "plane");
        assert_eq!(scene.objects[1].size, [10.0, 1.0, 10.0]);
        assert_eq!(scene.objects[2].id, "obj_3");
        assert_eq!(scene.objects[2].kind.as_str(), "cylinder");
        assert_eq!(scene.objects[2].size, [2.0, 2.0, 2.0]);
        assert_eq!(scene.objects[2].color.as_deref(), Some("#aabbcc"));
        assert_eq!(scene.camera.fov, 120.0);
        assert_ne!(scene.camera.position, scene.camera.target);
        assert_eq!(scene.lights[0].intensity, 10.0);
    }

    #[tokio::test]
    async fn blockout_plan_parses_fenced_json() {
        let scene = sdw_domain::blockout::BlockoutScene::template();
        let reply = format!("```json\n{}\n```", serde_json::to_string(&scene).unwrap());
        let gateway = Arc::new(Scripted::new(vec![reply]));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        );
        let out = ex.execute(&blockout_job()).await.unwrap();
        assert_eq!(out["attempts"], 1);
        assert_eq!(
            out["scene"]["objects"].as_array().unwrap().len(),
            scene.objects.len()
        );
        assert_eq!(out["usage"]["prompt_tokens"], 100);
        let calls = gateway.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].contains("两个人隔着桌子对峙"));
        assert!(calls[0].contains("3D 白模"));
    }

    #[tokio::test]
    async fn blockout_plan_repairs_once() {
        let scene = sdw_domain::blockout::BlockoutScene::template();
        let good = serde_json::to_string(&scene).unwrap();
        let gateway = Arc::new(Scripted::new(vec!["这不是 JSON".to_string(), good]));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        );
        let out = ex.execute(&blockout_job()).await.unwrap();
        assert_eq!(out["attempts"], 2);
        assert_eq!(out["usage"]["prompt_tokens"], 200);
        assert_eq!(gateway.calls.lock().unwrap().len(), 2);
        assert!(gateway.calls.lock().unwrap()[1].contains("上一次输出不合法"));
    }

    #[tokio::test]
    async fn blockout_plan_rejects_two_bad_outputs() {
        let gateway = Arc::new(Scripted::new(vec![
            "nope".to_string(),
            "still nope".to_string(),
        ]));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway,
            Arc::new(Sink::default()),
            costs,
        );
        let error = ex.execute(&blockout_job()).await.unwrap_err();
        assert!(matches!(error, ExecutorError::Failed(message) if message.contains("两次")));
    }

    #[tokio::test]
    async fn audio_job_imports_asset() {
        let gateway = Arc::new(Gateway::media(b"mp3", "audio/mpeg"));
        let sink = Arc::new(Sink::default());
        let ex = executor(
            Some(route("http://localhost:8080/v1")),
            gateway,
            sink.clone(),
        );
        let out = ex
            .execute(&job(
                JobKind::Audio,
                json!({"prompt": "读这句话", "voice": "alloy"}),
            ))
            .await
            .unwrap();
        assert!(out["asset_id"].as_str().is_some());
        assert_eq!(sink.imports.lock().unwrap()[0].1, "generated.mp3");
    }

    #[tokio::test]
    async fn unconfigured_and_unsupported_are_unavailable() {
        let gateway = Arc::new(Gateway::text("x"));
        let sink = Arc::new(Sink::default());
        let text_job = job(JobKind::Text, json!({"prompt": "x"}));

        let ex = executor(None, gateway.clone(), sink.clone());
        assert!(matches!(
            ex.execute(&text_job).await.unwrap_err(),
            ExecutorError::Unavailable(_)
        ));

        let ex = executor(Some(route("http://127.0.0.1:8080/v1")), gateway, sink);
        assert!(matches!(
            ex.execute(&job(JobKind::Other, json!({"prompt": "x"})))
                .await
                .unwrap_err(),
            ExecutorError::Unavailable(_)
        ));
    }

    struct Frames {
        bytes: Vec<u8>,
        mime: &'static str,
    }

    impl crate::ports::AssetFileSource for Frames {
        fn read(&self, _id: AssetId) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
            Ok(crate::ports::AssetBytes {
                bytes: self.bytes.clone(),
                mime: self.mime.to_string(),
            })
        }
    }

    #[tokio::test]
    async fn vision_job_reads_image_and_returns_analysis() {
        let gateway = Arc::new(Gateway::vision("一只猫在窗边"));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let frames = Arc::new(Frames {
            bytes: b"png-bytes".to_vec(),
            mime: "image/png",
        });
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(frames);
        let out = ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": "描述画面"
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["text"], "一只猫在窗边");
        let requests = gateway.vision_requests.lock().unwrap();
        assert_eq!(requests[0].bytes, b"png-bytes");
        assert_eq!(requests[0].mime, "image/png");
        assert_eq!(requests[0].prompt, "描述画面");
    }

    #[tokio::test]
    async fn vision_shot_job_describes_each_shot_at_midpoint() {
        struct Shots(Vec<(f64, f64)>);
        impl crate::ports::ShotDetector for Shots {
            fn detect(
                &self,
                _bytes: &[u8],
                extension: &str,
            ) -> Result<crate::ports::DetectedShots, String> {
                assert_eq!(extension, "mp4");
                Ok(crate::ports::DetectedShots {
                    duration_s: 10.0,
                    shots: self.0.clone(),
                })
            }
        }
        #[derive(Default)]
        struct Extractor {
            at: Mutex<Vec<f64>>,
        }
        impl crate::ports::FrameExtractor for Extractor {
            fn extract(
                &self,
                _bytes: &[u8],
                extension: &str,
                at_s: f64,
            ) -> Result<crate::ports::AssetBytes, String> {
                assert_eq!(extension, "mp4");
                self.at.lock().unwrap().push(at_s);
                Ok(crate::ports::AssetBytes {
                    bytes: b"jpeg".to_vec(),
                    mime: "image/jpeg".into(),
                })
            }
        }

        let gateway = Arc::new(Gateway::vision("镜头描述"));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let extractor = Arc::new(Extractor::default());
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(Frames {
            bytes: b"mp4-bytes".to_vec(),
            mime: "video/mp4",
        }))
        .with_video_tools(
            Arc::new(Shots(vec![(0.0, 4.0), (4.0, 7.0), (7.0, 10.0)])),
            extractor.clone(),
        );

        let out = ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": "描述画面",
                    "shots": true
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["shot_count"], 3);
        assert_eq!(out["shots"][1]["start_s"], 4.0);
        assert_eq!(out["shots"][1]["text"], "镜头描述");
        assert_eq!(out["usage"]["prompt_tokens"], 360);
        assert_eq!(*extractor.at.lock().unwrap(), vec![2.0, 5.5, 8.5]);
        assert_eq!(gateway.vision_requests.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn vision_shot_job_samples_and_rejects_non_video() {
        struct Shots(Vec<(f64, f64)>);
        impl crate::ports::ShotDetector for Shots {
            fn detect(
                &self,
                _bytes: &[u8],
                _extension: &str,
            ) -> Result<crate::ports::DetectedShots, String> {
                Ok(crate::ports::DetectedShots {
                    duration_s: 50.0,
                    shots: self.0.clone(),
                })
            }
        }
        struct Extractor;
        impl crate::ports::FrameExtractor for Extractor {
            fn extract(
                &self,
                _bytes: &[u8],
                _extension: &str,
                _at_s: f64,
            ) -> Result<crate::ports::AssetBytes, String> {
                Ok(crate::ports::AssetBytes {
                    bytes: b"jpeg".to_vec(),
                    mime: "image/jpeg".into(),
                })
            }
        }

        let gateway = Arc::new(Gateway::vision("描述"));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let sink = Arc::new(Sink::default());
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            sink,
            costs,
        )
        .with_asset_source(Arc::new(Frames {
            bytes: b"mp4-bytes".to_vec(),
            mime: "video/mp4",
        }))
        .with_video_tools(
            Arc::new(Shots((0..10).map(|i| (i as f64, i as f64 + 1.0)).collect())),
            Arc::new(Extractor),
        );
        let out = ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": "描述画面",
                    "shots": true,
                    "max_shots": 3
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["shot_count"], 3);
        assert_eq!(gateway.vision_requests.lock().unwrap().len(), 3);

        let image_ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            Arc::new(Gateway::vision("x")),
            Arc::new(Sink::default()),
            cost_service(0.0, CostDecision::Approve).0,
        )
        .with_asset_source(Arc::new(Frames {
            bytes: b"png".to_vec(),
            mime: "image/png",
        }))
        .with_video_tools(Arc::new(Shots(vec![(0.0, 1.0)])), Arc::new(Extractor));
        let error = image_ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": "描述画面",
                    "shots": true
                }),
            ))
            .await
            .unwrap_err();
        assert!(matches!(error, ExecutorError::Failed(message) if message.contains("视频")));
    }

    #[tokio::test]
    async fn review_auto_check_image_returns_structured_status() {
        let gateway = Arc::new(Gateway::vision(
            r#"{"verdict":"pass","summary":"画面合理","issues":[]}"#,
        ));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(Frames {
            bytes: b"png-bytes".to_vec(),
            mime: "image/png",
        }));

        let output = ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": REVIEW_CHECK_PROMPT,
                    "review_auto_check": true,
                    "review_session_id": AgentSessionId::new().to_string()
                }),
            ))
            .await
            .unwrap();

        assert_eq!(output["status"], "passed");
        assert_eq!(output["frames_checked"], 1);
        assert_eq!(output["summary"], "画面合理");
        assert_eq!(gateway.vision_requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn review_auto_check_video_samples_every_point_two_seconds() {
        struct Shots;
        impl crate::ports::ShotDetector for Shots {
            fn detect(
                &self,
                _bytes: &[u8],
                _extension: &str,
            ) -> Result<crate::ports::DetectedShots, String> {
                Ok(crate::ports::DetectedShots {
                    duration_s: 0.55,
                    shots: vec![(0.0, 0.55)],
                })
            }
        }
        #[derive(Default)]
        struct Extractor {
            times: Mutex<Vec<f64>>,
        }
        impl crate::ports::FrameExtractor for Extractor {
            fn extract(
                &self,
                _bytes: &[u8],
                _extension: &str,
                at_s: f64,
            ) -> Result<crate::ports::AssetBytes, String> {
                self.times.lock().unwrap().push(at_s);
                Ok(crate::ports::AssetBytes {
                    bytes: format!("frame-{at_s:.1}").into_bytes(),
                    mime: "image/jpeg".into(),
                })
            }
        }
        let gateway = Arc::new(Gateway::vision(
            r#"{"verdict":"pass","summary":"帧正常","issues":[]}"#,
        ));
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let extractor = Arc::new(Extractor::default());
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(Arc::new(Frames {
            bytes: b"mp4-bytes".to_vec(),
            mime: "video/mp4",
        }))
        .with_video_tools(Arc::new(Shots), extractor.clone());

        let output = ex
            .execute(&job(
                JobKind::Vision,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "prompt": REVIEW_CHECK_PROMPT,
                    "review_auto_check": true,
                    "review_session_id": AgentSessionId::new().to_string()
                }),
            ))
            .await
            .unwrap();

        assert_eq!(output["status"], "passed");
        assert_eq!(output["frames_checked"], 3);
        assert_eq!(output["sample_interval_s"], 0.2);
        assert_eq!(*extractor.times.lock().unwrap(), vec![0.0, 0.2, 0.4]);
        let requests = gateway.vision_requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[2].prompt.contains("0.4s"));
    }

    #[test]
    fn review_check_parser_preserves_issue_coordinates_and_time() {
        let parsed = parse_review_frame(
            Some(1.2),
            "```json\n{\"verdict\":\"needs_attention\",\"summary\":\"手部异常\",\
             \"issues\":[{\"severity\":\"high\",\"bbox\":[0.1,0.2,0.3,0.4],\
             \"problem\":\"六指\",\"suggestion\":\"重画手部\"}]}\n```",
        )
        .unwrap();
        assert_eq!(parsed["verdict"], "needs_attention");
        assert_eq!(parsed["issues"][0]["time_s"], 1.2);
        assert_eq!(parsed["issues"][0]["bbox"][0], 0.1);

        let invalid = parse_review_frame(None, "看起来还可以").unwrap();
        assert_eq!(invalid["verdict"], "needs_attention");
        assert!(invalid["summary"].as_str().unwrap().contains("可解析"));
    }

    #[tokio::test]
    async fn asr_job_uploads_audio_and_returns_transcript() {
        let gateway = Arc::new(Gateway::asr("第一句台词", 12.5));
        let (costs, _gate, ledger) = cost_service(0.0, CostDecision::Approve);
        let frames = Arc::new(Frames {
            bytes: b"wav-bytes".to_vec(),
            mime: "audio/wav",
        });
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        )
        .with_asset_source(frames);
        let out = ex
            .execute(&job(
                JobKind::Asr,
                json!({
                    "asset_id": AssetId::new().to_string(),
                    "language": "zh",
                    "prompt": "短剧"
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["text"], "第一句台词");
        assert_eq!(out["segments"][0]["text"], "第一句台词");
        assert_eq!(out["usage"]["media_seconds"], 12.5);
        let requests = gateway.transcription_requests.lock().unwrap();
        assert_eq!(requests[0].bytes, b"wav-bytes");
        assert_eq!(requests[0].filename, "audio.wav");
        assert_eq!(requests[0].language.as_deref(), Some("zh"));
        assert!(ledger.usages.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn video_first_frame_is_encoded_into_media_options() {
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let frames = Arc::new(Frames {
            bytes: b"png-bytes".to_vec(),
            mime: "image/png",
        });
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            sink.clone(),
            costs,
        )
        .with_asset_source(frames);
        let out = ex
            .execute(&job(
                JobKind::Video,
                json!({
                    "prompt": media_prompt("推镜"),
                    "first_frame_asset_id": AssetId::new().to_string()
                }),
            ))
            .await
            .unwrap();
        assert!(out["asset_id"].as_str().is_some());
        let requests = gateway.media_requests.lock().unwrap();
        let encoded = requests[0].options["first_frame_image"].as_str().unwrap();
        let expected = base64::engine::general_purpose::STANDARD.encode(b"png-bytes");
        assert_eq!(encoded, format!("data:image/png;base64,{expected}"));
    }

    #[tokio::test]
    async fn non_image_first_frame_is_rejected() {
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let frames = Arc::new(Frames {
            bytes: b"wav".to_vec(),
            mime: "audio/wav",
        });
        let ex = executor(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway,
            Arc::new(Sink::default()),
        )
        .with_asset_source(frames);
        let error = ex
            .execute(&job(
                JobKind::Video,
                json!({
                    "prompt": media_prompt("推镜"),
                    "first_frame_asset_id": AssetId::new().to_string()
                }),
            ))
            .await
            .unwrap_err();
        assert!(matches!(error, ExecutorError::Failed(message) if message.contains("图片")));
    }

    #[tokio::test]
    async fn video_last_frame_is_encoded_into_media_options() {
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let frames = Arc::new(Frames {
            bytes: b"last-png".to_vec(),
            mime: "image/png",
        });
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            sink.clone(),
            costs,
        )
        .with_asset_source(frames);
        let out = ex
            .execute(&job(
                JobKind::Video,
                json!({
                    "prompt": media_prompt("定格"),
                    "last_frame_asset_id": AssetId::new().to_string()
                }),
            ))
            .await
            .unwrap();
        assert!(out["asset_id"].as_str().is_some());
        let requests = gateway.media_requests.lock().unwrap();
        let encoded = requests[0].options["last_frame_image"].as_str().unwrap();
        let expected = base64::engine::general_purpose::STANDARD.encode(b"last-png");
        assert_eq!(encoded, format!("data:image/png;base64,{expected}"));
        assert!(out["execution"]["references"]["last_frame_asset_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty()));
    }

    #[tokio::test]
    async fn video_asset_reference_extracts_last_or_first_frame() {
        struct VideoAssets(AssetId);
        impl crate::ports::AssetFileSource for VideoAssets {
            fn read(
                &self,
                id: AssetId,
            ) -> Result<crate::ports::AssetBytes, crate::error::AppError> {
                assert_eq!(id, self.0);
                Ok(crate::ports::AssetBytes {
                    bytes: b"video-bytes".to_vec(),
                    mime: "video/mp4".into(),
                })
            }
        }
        #[derive(Default)]
        struct VideoFrames {
            calls: Mutex<Vec<String>>,
        }
        impl crate::ports::FrameExtractor for VideoFrames {
            fn extract(
                &self,
                _bytes: &[u8],
                extension: &str,
                at_s: f64,
            ) -> Result<crate::ports::AssetBytes, String> {
                self.calls
                    .lock()
                    .unwrap()
                    .push(format!("{extension}@{at_s}"));
                Ok(crate::ports::AssetBytes {
                    bytes: b"first-frame".to_vec(),
                    mime: "image/jpeg".into(),
                })
            }
            fn extract_last(
                &self,
                _bytes: &[u8],
                extension: &str,
            ) -> Result<crate::ports::AssetBytes, String> {
                self.calls.lock().unwrap().push(format!("{extension}@last"));
                Ok(crate::ports::AssetBytes {
                    bytes: b"last-frame".to_vec(),
                    mime: "image/jpeg".into(),
                })
            }
        }

        let asset_id = AssetId::new();
        let frames = Arc::new(VideoFrames::default());
        let gateway = Arc::new(Gateway::media(b"mp4", "video/mp4"));
        let sink = Arc::new(Sink::default());
        let (costs, _gate, _ledger) = cost_service(0.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            sink,
            costs,
        )
        .with_asset_source(Arc::new(VideoAssets(asset_id)))
        .with_video_tools(Arc::new(NoShotDetector), frames.clone());

        ex.execute(&job(
            JobKind::Video,
            json!({
                "prompt": media_prompt("下一个视频"),
                "first_frame_asset_id": asset_id.to_string()
            }),
        ))
        .await
        .unwrap();
        ex.execute(&job(
            JobKind::Video,
            json!({
                "prompt": media_prompt("上一个视频"),
                "last_frame_asset_id": asset_id.to_string()
            }),
        ))
        .await
        .unwrap();

        assert_eq!(
            *frames.calls.lock().unwrap(),
            vec!["mp4@last".to_string(), "mp4@0".to_string()]
        );
        let requests = gateway.media_requests.lock().unwrap();
        let expected_last = base64::engine::general_purpose::STANDARD.encode(b"last-frame");
        let expected_first = base64::engine::general_purpose::STANDARD.encode(b"first-frame");
        assert_eq!(
            requests[0].options["first_frame_image"],
            format!("data:image/jpeg;base64,{expected_last}")
        );
        assert_eq!(
            requests[1].options["last_frame_image"],
            format!("data:image/jpeg;base64,{expected_first}")
        );
    }

    #[tokio::test]
    async fn cloud_job_goes_through_cost_gate_and_records_usage() {
        let gateway = Arc::new(Gateway::text("cloud-text"));
        let sink = Arc::new(Sink::default());
        let (costs, gate, ledger) = cost_service(2.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            gateway.clone(),
            sink,
            costs,
        );
        let cloud_job = job(JobKind::Text, json!({"prompt": "云端"}));
        let job_id = cloud_job.id;
        let out = ex.execute(&cloud_job).await.unwrap();
        assert_eq!(out["text"], "cloud-text");
        assert_eq!(gate.asks.lock().unwrap().len(), 1);
        assert!(gate.asks.lock().unwrap()[0].summary.contains("text 作业"));
        {
            let usages = ledger.usages.lock().unwrap();
            assert_eq!(usages[0].subject, format!("job:{job_id}"));
            assert_eq!(usages[0].total, 2.0);
            assert_eq!(gateway.prompts.lock().unwrap().len(), 1);
        }
        // 真实用量回写到同一条记录（id 来自放行时创建的 usage）。
        {
            let updates = ledger.updates.lock().unwrap();
            assert_eq!(updates.len(), 1);
            assert_eq!(updates[0].0, ledger.usages.lock().unwrap()[0].id);
        }

        let (costs, gate, ledger) = cost_service(2.0, CostDecision::Cancel);
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            Arc::new(Gateway::text("should-not-run")),
            Arc::new(Sink::default()),
            costs,
        );
        assert!(matches!(
            ex.execute(&job(JobKind::Text, json!({"prompt": "取消"})))
                .await
                .unwrap_err(),
            ExecutorError::Unavailable(_)
        ));
        assert_eq!(gate.asks.lock().unwrap().len(), 1);
        assert!(ledger.usages.lock().unwrap().is_empty());
    }

    /// 云端调用失败（生产机实测 MiniMax 401）不能留下账：预记账必须作废。
    #[tokio::test]
    async fn failed_cloud_call_releases_the_charge() {
        let mut gateway = Gateway::text("x");
        gateway.chat = Err(GatewayError::Failed("invalid api key".into()));
        let (costs, _gate, ledger) = cost_service(3.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            Arc::new(gateway),
            Arc::new(Sink::default()),
            costs,
        );
        let error = ex
            .execute(&job(JobKind::Text, json!({"prompt": "云端失败"})))
            .await
            .unwrap_err();
        assert!(matches!(error, ExecutorError::Failed(_)));
        assert!(
            ledger.usages.lock().unwrap().is_empty(),
            "失败的调用不该记账"
        );
        assert!(ledger.updates.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn real_token_usage_is_settled_after_text_generation() {
        let mut gateway = Gateway::text("cloud-text");
        gateway.usage = crate::ports::UsageStats {
            prompt_tokens: 1200,
            completion_tokens: 300,
            ..crate::ports::UsageStats::default()
        };
        let (costs, _gate, ledger) = cost_service(2.0, CostDecision::Approve);
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            Arc::new(gateway),
            Arc::new(Sink::default()),
            costs,
        );
        let out = ex
            .execute(&job(JobKind::Text, json!({"prompt": "云端"})))
            .await
            .unwrap();
        assert_eq!(out["usage"]["prompt_tokens"], 1200);
        assert_eq!(out["usage"]["completion_tokens"], 300);
        let updates = ledger.updates.lock().unwrap();
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].1.prompt_tokens, 1200);
        assert_eq!(updates[0].1.completion_tokens, 300);
        // TestEstimator 按 (1200+300)/1000 重算真实金额。
        assert_eq!(updates[0].1.actual_total, Some(1.5));
    }

    #[tokio::test]
    async fn cloud_job_over_budget_fails_before_gateway() {
        let (_, gate, ledger) = cost_service(60.0, CostDecision::Approve);
        let costs = Arc::new(CostService::new(
            Arc::new(TestEstimator {
                total: 60.0,
                threshold: 1.0,
            }),
            gate.clone(),
            ledger.clone(),
            BudgetPolicy::new(200.0, 20.0),
        ));
        let gateway = Arc::new(Gateway::text("should-not-run"));
        let ex = executor_with_cost(
            Some(route("https://api.example.com/v1")),
            gateway.clone(),
            Arc::new(Sink::default()),
            costs,
        );
        assert!(matches!(
            ex.execute(&job(JobKind::Text, json!({"prompt": "太贵"})))
                .await
                .unwrap_err(),
            ExecutorError::Failed(_)
        ));
        assert!(gate.asks.lock().unwrap().is_empty());
        assert!(gateway.prompts.lock().unwrap().is_empty());
        assert!(ledger.usages.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn missing_prompt_is_failed() {
        let gateway = Arc::new(Gateway::text("x"));
        let sink = Arc::new(Sink::default());
        let ex = executor(Some(route("http://127.0.0.1:8080/v1")), gateway, sink);
        assert!(matches!(
            ex.execute(&job(JobKind::Text, json!({})))
                .await
                .unwrap_err(),
            ExecutorError::Failed(_)
        ));
    }

    #[tokio::test]
    async fn prompt_request_is_compiled() {
        let gateway = Arc::new(Gateway::text("x"));
        let sink = Arc::new(Sink::default());
        let ex = executor(
            Some(route("http://127.0.0.1:8080/v1")),
            gateway.clone(),
            sink,
        );
        let out = ex
            .execute(&job(
                JobKind::Text,
                json!({
                    "prompt_request": {
                        "provider": "generic",
                        "language": "en",
                        "subject": "a cat"
                    }
                }),
            ))
            .await
            .unwrap();
        assert_eq!(out["text"], "x");
        assert!(gateway.prompts.lock().unwrap()[0].contains("subject: a cat"));
    }

    #[test]
    fn rework_job_prioritizes_the_original_provider_and_model() {
        let input = json!({
            "provider": "ark",
            "model": "original-image-model"
        });
        let requirement = prefer_job_models(
            ModelRouteRequirement::for_kind(JobKind::Image)
                .with_model_order(vec!["fallback".into()]),
            &input,
        );
        assert_eq!(
            requirement.model_order,
            vec!["ark:original-image-model", "fallback"]
        );

        let mut fallback = route("https://api.example.com/v1");
        fallback.provider = "ark".into();
        fallback.model = "fallback".into();
        let mut original = route("https://api.example.com/v1");
        original.provider = "ark".into();
        original.model = "original-image-model".into();
        let ordered = prioritize_job_routes(vec![fallback.clone(), original], &input);
        assert_eq!(ordered[0].model, "original-image-model");

        // 只指定 provider 时优先该渠道；完全不指定时保持自动路由顺序。
        let mut minimax = fallback.clone();
        minimax.provider = "minimax".into();
        minimax.model = "MiniMax-H3".into();
        let ordered = prioritize_job_routes(
            vec![fallback.clone(), minimax.clone()],
            &json!({"provider": "minimax"}),
        );
        assert_eq!(ordered[0].provider, "minimax");
        let ordered = prioritize_job_routes(vec![fallback, minimax], &json!({}));
        assert_eq!(ordered[0].provider, "ark");
    }

    #[test]
    fn loopback_url_check() {
        assert!(is_loopback_url("http://127.0.0.1:8080/v1"));
        assert!(is_loopback_url("http://localhost:8080/v1"));
        assert!(is_loopback_url("http://[::1]:8080/v1"));
        assert!(!is_loopback_url("https://api.example.com/v1"));
        assert!(!is_loopback_url("not a url"));
    }
    #[test]
    fn media_input_converts_canonical_aspect_ratio_to_dimensions() {
        let video = media_input(&json!({"aspect_ratio": "9:16"}), JobKind::Video);
        assert_eq!((video.width, video.height), (720, 1280));
        let landscape = media_input(&json!({"aspect_ratio": "16:9"}), JobKind::Video);
        assert_eq!((landscape.width, landscape.height), (1280, 720));
        let square = media_input(&json!({"aspect_ratio": "1:1"}), JobKind::Video);
        assert_eq!((square.width, square.height), (720, 720));

        let image = media_input(&json!({"aspect_ratio": "16:9"}), JobKind::Image);
        assert_eq!((image.width, image.height), (1360, 768));
        let portrait = media_input(&json!({"aspect_ratio": "9:16"}), JobKind::Image);
        assert_eq!((portrait.width, portrait.height), (768, 1360));

        // 显式宽高优先；只给一边时按画幅推导另一边。
        let explicit = media_input(
            &json!({"width": 1024, "height": 1024, "aspect_ratio": "9:16"}),
            JobKind::Image,
        );
        assert_eq!((explicit.width, explicit.height), (1024, 1024));
        let derived = media_input(
            &json!({"width": 1280, "aspect_ratio": "9:16"}),
            JobKind::Video,
        );
        assert_eq!(derived.width, 1280);
        assert_eq!(derived.height, 2276);
    }
}
