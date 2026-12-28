//! ComfyUI 本地执行器。
//!
//! 配置里给一个 workflow 模板（JSON），用 `__PROMPT__` / `__NEGATIVE__` / `__SEED__`
//! 占位；提交 `/prompt`，轮询 `/history`，再下载 `/view` 输出。

use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{json, Value};
use uuid::Uuid;

use base64::Engine;
use sdw_app::ports::{
    GatewayError, GeneratedMedia, ImageEditRequest, MediaRequest, ModelGateway, ModelRoute,
    UsageStats,
};
use sdw_domain::job::JobKind;

use crate::model_route_guard::validate_model_endpoint;

pub struct ComfyUiGateway {
    http: reqwest::Client,
}

impl Default for ComfyUiGateway {
    fn default() -> Self {
        Self::new()
    }
}

impl ComfyUiGateway {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { http }
    }
}

#[async_trait]
impl ModelGateway for ComfyUiGateway {
    async fn chat(
        &self,
        _route: &ModelRoute,
        _prompt: &str,
        _max_tokens: u64,
    ) -> Result<String, GatewayError> {
        Err(GatewayError::Unavailable("ComfyUI 不支持文本生成".into()))
    }

    async fn media(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        if !matches!(
            request.kind,
            JobKind::Image | JobKind::Video | JobKind::Audio
        ) {
            return Err(GatewayError::Unavailable(
                "ComfyUI 只支持 image/video/audio 作业".into(),
            ));
        }
        validate_model_endpoint(&route.base_url).await?;
        let mut workflow = resolve_workflow(&route.options)?;
        // 有末帧时，默认 h3_i2v 自动升级为支持首尾帧的 h3_flf2v。
        let has_last_frame = request
            .options
            .get("last_frame_image")
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty());
        if has_last_frame
            && route
                .options
                .get("workflow_ref")
                .and_then(Value::as_str)
                .is_some_and(|value| value.trim() == "h3_i2v")
        {
            if let Ok((flf, _)) = crate::comfy_workflows::get("h3_flf2v") {
                workflow = flf;
            }
        }
        // 作业输入优先于模型配置：负面词/种子是每次生成的可变参数。
        let negative = request
            .options
            .get("negative")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                route
                    .options
                    .get("negative")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
            })
            .unwrap_or("");
        let seed = request
            .options
            .get("seed")
            .and_then(Value::as_u64)
            .or_else(|| route.options.get("seed").and_then(Value::as_u64))
            .unwrap_or_else(fresh_seed);
        // 先替换请求占位（宽高/时长等以作业为准），再补 v1 的 `_defaults`，
        // 否则 `_defaults` 会抢在作业参数前面，512→1024 这类覆盖会失效。
        // 首帧是 data URL 时先上传到 ComfyUI 的 input 目录：`LoadImage` 只认文件名。
        let base = route.base_url.trim_end_matches('/');
        let first_frame = match request
            .options
            .get("first_frame_image")
            .and_then(Value::as_str)
        {
            Some(raw) if raw.starts_with("data:") => self.upload_data_url(base, raw).await?,
            Some(raw) if !raw.trim().is_empty() => raw.to_string(),
            _ => String::new(),
        };
        let last_frame = match request
            .options
            .get("last_frame_image")
            .and_then(Value::as_str)
        {
            Some(raw) if raw.starts_with("data:") => self.upload_data_url(base, raw).await?,
            Some(raw) if !raw.trim().is_empty() => raw.to_string(),
            _ => String::new(),
        };
        let workflow_options = merge_workflow_options(&request.options, &route.options);
        let workflow = prepare_workflow(
            workflow,
            request,
            negative,
            seed,
            &first_frame,
            &last_frame,
            "",
            &workflow_options,
            false,
        );
        return self.run_workflow(route, request, workflow).await;
    }

    async fn edit_image(
        &self,
        route: &ModelRoute,
        edit: &ImageEditRequest,
    ) -> Result<GeneratedMedia, GatewayError> {
        validate_model_endpoint(&route.base_url).await?;
        let mut workflow = resolve_workflow(&route.options)?;
        let base = route.base_url.trim_end_matches('/');
        let first_frame = self.upload_bytes(base, &edit.bytes, &edit.mime).await?;
        let mask = match &edit.mask {
            Some(mask) => self.upload_bytes(base, &mask.bytes, &mask.mime).await?,
            None => String::new(),
        };
        // 默认 image_edit 走 sd15_i2i/sd35_i2i；如果用户传了遮罩，必须切换到对应的
        // inpaint 工作流，否则遮罩只是上传却被 i2i 忽略，整张图会被重新生成。
        if edit.mask.is_some() {
            let workflow_ref = route
                .options
                .get("workflow_ref")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let inpaint = match workflow_ref {
                "sd15_i2i" | "sd15_t2i" => Some("sd15_inpaint"),
                "sd35_i2i" | "sd35_t2i" => Some("sd35_inpaint"),
                _ => None,
            };
            if let Some(id) = inpaint {
                workflow = crate::comfy_workflows::get(id)
                    .map(|(value, _)| value)
                    .map_err(GatewayError::Failed)?;
            }
        }
        let options = edit.options.clone();
        let request = MediaRequest {
            kind: JobKind::Image,
            prompt: edit.prompt.clone(),
            count: 1,
            width: edit.width,
            height: edit.height,
            fps: 24,
            duration_s: 0.0,
            options: options.clone(),
        };
        let negative = options
            .get("negative")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                route
                    .options
                    .get("negative")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
            })
            .unwrap_or("");
        let seed = options
            .get("seed")
            .and_then(Value::as_u64)
            .or_else(|| route.options.get("seed").and_then(Value::as_u64))
            .unwrap_or_else(fresh_seed);
        let workflow_options = merge_workflow_options(&options, &route.options);
        let primary = prepare_workflow(
            workflow.clone(),
            &request,
            negative,
            seed,
            &first_frame,
            "",
            &mask,
            &workflow_options,
            false,
        );
        match self.run_workflow(route, &request, primary).await {
            Ok(media) => Ok(media),
            Err(error) if face_lock_unavailable(&error.to_string()) => {
                // 人脸锁定需要 ComfyUI 安装 MediaPipe 检测模型；未安装时自动退回普通工作流，
                // 不阻断本地改图，也不再重复提交一次带人脸节点的工作流。
                let fallback = prepare_workflow(
                    workflow,
                    &request,
                    negative,
                    seed,
                    &first_frame,
                    "",
                    &mask,
                    &workflow_options,
                    true,
                );
                self.run_workflow(route, &request, fallback).await
            }
            Err(error) => Err(error),
        }
    }
}

impl ComfyUiGateway {
    /// `data:<mime>;base64,<payload>` → 上传到 ComfyUI，返回 `subfolder/name`。
    async fn upload_data_url(&self, base: &str, raw: &str) -> Result<String, GatewayError> {
        let payload = raw
            .split_once(',')
            .map(|(_, body)| body)
            .filter(|_| raw.starts_with("data:"))
            .ok_or_else(|| GatewayError::Failed("首帧不是合法的 data URL".into()))?;
        let mime = raw
            .strip_prefix("data:")
            .and_then(|rest| rest.split(';').next())
            .unwrap_or("image/png");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(payload.trim())
            .map_err(|e| GatewayError::Failed(format!("首帧 base64 解码失败: {e}")))?;
        self.upload_bytes(base, &bytes, mime).await
    }

    /// 上传图片到 ComfyUI 的 `input` 目录（`/upload/image`）。
    async fn upload_bytes(
        &self,
        base: &str,
        bytes: &[u8],
        mime: &str,
    ) -> Result<String, GatewayError> {
        let ext = match mime {
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            _ => "png",
        };
        let name = format!("sdw-{}.{}", Uuid::now_v7(), ext);
        let part = reqwest::multipart::Part::bytes(bytes.to_vec())
            .file_name(name.clone())
            .mime_str(mime)
            .map_err(|e| GatewayError::Failed(format!("上传图片失败: {e}")))?;
        let form = reqwest::multipart::Form::new()
            .part("image", part)
            .text("overwrite", "true")
            .text("type", "input");
        let response = self
            .http
            .post(format!("{base}/upload/image"))
            .multipart(form)
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("ComfyUI 上传失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取 ComfyUI 上传响应失败: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "ComfyUI 上传 HTTP {status}: {}",
                brief(&text)
            )));
        }
        let body: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("ComfyUI 上传响应不是 JSON: {e}")))?;
        let name = body
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| GatewayError::Failed("ComfyUI 上传响应缺少 name".into()))?;
        let subfolder = body
            .get("subfolder")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim_matches('/');
        Ok(if subfolder.is_empty() {
            name.to_string()
        } else {
            format!("{subfolder}/{name}")
        })
    }

    /// 提交工作流 → 轮询 `/history` → 下载 `/view`。
    async fn run_workflow(
        &self,
        route: &ModelRoute,
        request: &MediaRequest,
        workflow: Value,
    ) -> Result<GeneratedMedia, GatewayError> {
        let base = route.base_url.trim_end_matches('/');
        let client_id = Uuid::now_v7().to_string();
        let response = self
            .http
            .post(format!("{base}/prompt"))
            .timeout(Duration::from_secs(route.timeout_secs))
            .json(&json!({ "prompt": workflow, "client_id": client_id }))
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("ComfyUI 提交失败: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取 ComfyUI 响应失败: {e}")))?;
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!(
                "ComfyUI HTTP {status}: {}",
                brief(&text)
            )));
        }
        let body: Value = serde_json::from_str(&text)
            .map_err(|e| GatewayError::Failed(format!("ComfyUI /prompt 不是 JSON: {e}")))?;
        let prompt_id = body
            .get("prompt_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| GatewayError::Failed("ComfyUI 响应缺少 prompt_id".into()))?;

        let started = Instant::now();
        let timeout = Duration::from_secs(route.timeout_secs.max(1));
        let output = loop {
            if started.elapsed() > timeout {
                return Err(GatewayError::Failed("ComfyUI 生成超时".into()));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
            let response = self
                .http
                .get(format!("{base}/history/{prompt_id}"))
                .timeout(Duration::from_secs(route.timeout_secs))
                .send()
                .await
                .map_err(|e| GatewayError::Unavailable(format!("ComfyUI 轮询失败: {e}")))?;
            if !response.status().is_success() {
                continue;
            }
            let history: Value = response
                .json()
                .await
                .map_err(|e| GatewayError::Failed(format!("ComfyUI /history 不是 JSON: {e}")))?;
            if let Some(file) = find_output(&history, prompt_id) {
                break file;
            }
        };

        let response = self
            .http
            .get(format!("{base}/view"))
            .query(&[
                ("filename", output.filename.as_str()),
                ("subfolder", output.subfolder.as_str()),
                ("type", output.file_type.as_str()),
            ])
            .timeout(Duration::from_secs(route.timeout_secs))
            .send()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("ComfyUI 下载失败: {e}")))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(GatewayError::Failed(format!("ComfyUI 下载 HTTP {status}")));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|e| GatewayError::Unavailable(format!("读取 ComfyUI 输出失败: {e}")))?
            .to_vec();
        if bytes.is_empty() {
            return Err(GatewayError::Failed("ComfyUI 输出为空".into()));
        }
        let mime = mime_for(&output.filename, request.kind).to_string();
        Ok(GeneratedMedia {
            bytes,
            mime,
            usage: UsageStats {
                media_seconds: if request.kind == JobKind::Video {
                    request.duration_s.max(0.0)
                } else {
                    0.0
                },
                ..UsageStats::default()
            },
        })
    }
}

#[derive(Debug, Clone)]
struct OutputFile {
    filename: String,
    subfolder: String,
    file_type: String,
}

fn find_output(history: &Value, prompt_id: &str) -> Option<OutputFile> {
    let entry = history.get(prompt_id).unwrap_or(history);
    let outputs = entry.get("outputs")?.as_object()?;
    for node in outputs.values() {
        for key in ["images", "gifs", "videos", "video", "audio", "audios"] {
            let Some(items) = node.get(key).and_then(Value::as_array) else {
                continue;
            };
            for item in items {
                let Some(filename) = item.get("filename").and_then(Value::as_str) else {
                    continue;
                };
                return Some(OutputFile {
                    filename: filename.to_string(),
                    subfolder: item
                        .get("subfolder")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    file_type: item
                        .get("type")
                        .and_then(Value::as_str)
                        .unwrap_or("output")
                        .to_string(),
                });
            }
        }
    }
    None
}

fn merge_workflow_options(request_options: &Value, route_options: &Value) -> Value {
    let mut merged = route_options.clone();
    let Some(map) = merged.as_object_mut() else {
        return request_options.clone();
    };
    if let Some(request) = request_options.as_object() {
        for (key, value) in request {
            map.insert(key.clone(), value.clone());
        }
    }
    Value::Object(map.clone())
}

fn option_bool(options: &Value, key: &str) -> Option<bool> {
    let value = options.get(key)?;
    if let Some(flag) = value.as_bool() {
        return Some(flag);
    }
    let text = value.as_str()?.trim().to_ascii_lowercase();
    match text.as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn option_f64(options: &Value, key: &str) -> Option<f64> {
    let value = options.get(key)?;
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
}

/// 调用方工作流里用 `{{lora_name}}` / `{{lora_strength}}` 标记可选 LoRA 节点：
/// - 指定 lora_name 时替换占位符并设置强度；LoraLoaderModelOnly/LoraLoader 均支持；
/// - 未指定（包括默认空值）时把节点短路掉，模型链接直接回到原输入，不要求 ComfyUI
///   一定存在该 LoRA 文件；
/// - 固定写死 LoRA 文件名的自定义工作流不会被误删。
fn apply_lora_options(mut workflow: Value, options: &Value) -> Value {
    let lora_name = options
        .get("lora_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let strength = option_f64(options, "lora_strength").unwrap_or(0.8);
    for _ in 0..8 {
        let target = workflow.as_object().and_then(|map| {
            map.iter().find_map(|(id, node)| {
                let class = node.get("class_type").and_then(Value::as_str)?;
                if !matches!(class, "LoraLoader" | "LoraLoaderModelOnly") {
                    return None;
                }
                let raw = node.pointer("/inputs/lora_name").and_then(Value::as_str)?;
                (raw.contains("{{lora_name}}") || raw.contains("__LORA_NAME__"))
                    .then(|| (id.clone(), class.to_string(), raw.to_string()))
            })
        });
        let Some((id, class, raw)) = target else {
            break;
        };
        if lora_name.is_empty() {
            let Some(node) = workflow.get(&id).cloned() else {
                break;
            };
            let inputs = node.get("inputs").cloned().unwrap_or(Value::Null);
            let model = inputs.get("model").cloned().unwrap_or(Value::Null);
            let clip = inputs.get("clip").cloned().unwrap_or(Value::Null);
            if !model.is_null() {
                workflow = replace_link_refs(workflow, &id, 0, &model);
            }
            if class == "LoraLoader" && !clip.is_null() {
                workflow = replace_link_refs(workflow, &id, 1, &clip);
            }
            if let Some(map) = workflow.as_object_mut() {
                map.remove(&id);
            }
        } else {
            if let Some(inputs) = workflow
                .get_mut(&id)
                .and_then(|node| node.get_mut("inputs"))
                .and_then(Value::as_object_mut)
            {
                inputs.insert(
                    "lora_name".into(),
                    Value::String(
                        raw.replace("{{lora_name}}", &lora_name)
                            .replace("__LORA_NAME__", &lora_name),
                    ),
                );
                inputs.insert("strength_model".into(), Value::from(strength));
                if class == "LoraLoader" {
                    inputs.insert("strength_clip".into(), Value::from(strength));
                }
            }
            break;
        }
    }
    workflow
}

fn replace_link_refs(value: Value, from_id: &str, from_slot: u64, replacement: &Value) -> Value {
    if let Some(items) = value.as_array() {
        if items.len() == 2
            && items.first().and_then(Value::as_str) == Some(from_id)
            && items.get(1).and_then(Value::as_u64) == Some(from_slot)
        {
            return replacement.clone();
        }
    }
    match value {
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| replace_link_refs(item, from_id, from_slot, replacement))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, item)| {
                    (
                        key,
                        replace_link_refs(item, from_id, from_slot, replacement),
                    )
                })
                .collect(),
        ),
        other => other,
    }
}

fn is_face_lock_node(node: &Value) -> bool {
    matches!(
        node.get("class_type").and_then(Value::as_str),
        Some("LoadMediaPipeFaceLandmarker" | "MediaPipeFaceLandmarker" | "MediaPipeFaceMask")
    )
}

/// 本地改图的人脸锁定：用 ComfyUI 内置 MediaPipe 在底图上框出人脸区域，
/// 再把底图的人脸像素贴回生成结果；只有 `preserve_face` 为真时保留这些节点，
/// 否则短路合成节点并删掉 MediaPipe 节点，兼容没有安装人脸检测模型的机器。
fn apply_face_lock(mut workflow: Value, options: &Value, force_disable: bool) -> Value {
    let Some(map) = workflow.as_object() else {
        return workflow;
    };
    let marker = map.values().any(|node| {
        matches!(
            node.get("class_type").and_then(Value::as_str),
            Some("LoadMediaPipeFaceLandmarker" | "MediaPipeFaceLandmarker" | "MediaPipeFaceMask")
        )
    });
    if !marker {
        return workflow;
    }
    let enabled = !force_disable && option_bool(options, "preserve_face").unwrap_or(false);
    if enabled {
        let model = options
            .get("face_model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("mediapipe_face_fp32.safetensors")
            .to_string();
        if let Some(map) = workflow.as_object_mut() {
            for node in map.values_mut() {
                if node.get("class_type").and_then(Value::as_str)
                    == Some("LoadMediaPipeFaceLandmarker")
                {
                    if let Some(inputs) = node.get_mut("inputs").and_then(Value::as_object_mut) {
                        inputs.insert("model_name".into(), Value::String(model.clone()));
                    }
                }
            }
        }
        return workflow;
    }
    loop {
        let Some(map) = workflow.as_object() else {
            break;
        };
        let face_ids: Vec<String> = map
            .iter()
            .filter(|(_, node)| {
                matches!(
                    node.get("class_type").and_then(Value::as_str),
                    Some(
                        "LoadMediaPipeFaceLandmarker"
                            | "MediaPipeFaceLandmarker"
                            | "MediaPipeFaceMask"
                    )
                )
            })
            .map(|(id, _)| id.clone())
            .collect();
        let composite = map.iter().find_map(|(id, node)| {
            if node.get("class_type").and_then(Value::as_str) != Some("ImageCompositeMasked") {
                return None;
            }
            let mask = node.pointer("/inputs/mask")?.as_array()?;
            let source_id = mask.first()?.as_str()?;
            if !face_ids.iter().any(|face| face == source_id) {
                return None;
            }
            let destination = node.pointer("/inputs/destination").cloned()?;
            Some((id.clone(), destination))
        });
        let Some((composite_id, destination)) = composite else {
            break;
        };
        workflow = replace_link_refs(workflow, &composite_id, 0, &destination);
        if let Some(map) = workflow.as_object_mut() {
            map.remove(&composite_id);
        }
    }
    if let Some(map) = workflow.as_object_mut() {
        let remove: Vec<String> = map
            .iter()
            .filter(|(_, node)| is_face_lock_node(node))
            .map(|(id, _)| id.clone())
            .collect();
        for id in remove {
            map.remove(&id);
        }
    }
    workflow
}

fn face_lock_unavailable(error: &str) -> bool {
    let lower = error.to_lowercase();
    lower.contains("mediapipe_face")
        || lower.contains("loadmediapipefacelandmarker")
        || lower.contains("mediapipefacelandmarker")
        || lower.contains("mediapipefacemask")
        || lower.contains("mediapipe_face_fp32")
}

#[allow(clippy::too_many_arguments)]
fn prepare_workflow(
    template: Value,
    request: &MediaRequest,
    negative: &str,
    seed: u64,
    first_frame: &str,
    last_frame: &str,
    mask: &str,
    options: &Value,
    disable_face_lock: bool,
) -> Value {
    let workflow = substitute(
        template,
        request,
        negative,
        seed,
        first_frame,
        last_frame,
        mask,
    );
    let workflow = apply_lora_options(workflow, options);
    let workflow = with_defaults(workflow, options);
    apply_face_lock(workflow, options, disable_face_lock)
}

/// 取工作流：内联 `workflow` 优先；为空时按 `workflow_ref` 读内置目录。
///
/// 内置目录默认 `config/comfy-workflows/<id>.json`，可用 `SDW_COMFY_WORKFLOWS` 覆盖。
fn resolve_workflow(options: &Value) -> Result<Value, GatewayError> {
    if let Some(workflow) = options.get("workflow") {
        if workflow.is_object() && !workflow.as_object().is_some_and(|map| map.is_empty()) {
            return Ok(workflow.clone());
        }
    }
    let Some(id) = options
        .get("workflow_ref")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
    else {
        return Err(GatewayError::Failed(
            "ComfyUI 配置缺少 workflow / workflow_ref".into(),
        ));
    };
    crate::comfy_workflows::get(id)
        .map(|(value, _)| value)
        .map_err(GatewayError::Failed)
}

/// 每次作业换一个种子；显式给了 `seed` 时才固定（复现/测试用）。
fn fresh_seed() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    nanos ^ COUNTER.fetch_add(0x9e37_79b9_7f4a_7c15, Ordering::Relaxed)
}

fn substitute(
    value: Value,
    request: &MediaRequest,
    negative: &str,
    seed: u64,
    first_frame: &str,
    last_frame: &str,
    mask: &str,
) -> Value {
    let seconds = if request.duration_s.fract() == 0.0 {
        format!("{}", request.duration_s as u64)
    } else {
        format!("{}", request.duration_s)
    };
    let job_id = request
        .options
        .get("job_id")
        .and_then(Value::as_str)
        .unwrap_or("job");
    match value {
        Value::String(text) => Value::String(
            text.replace("__PROMPT__", &request.prompt)
                .replace("__NEGATIVE__", negative)
                .replace("__SEED__", &seed.to_string())
                .replace("__WIDTH__", &request.width.to_string())
                .replace("__HEIGHT__", &request.height.to_string())
                .replace("__FPS__", &request.fps.to_string())
                .replace("__SECONDS__", &seconds)
                .replace("__COUNT__", &request.count.to_string())
                .replace("__FIRST_FRAME__", first_frame)
                .replace("__LAST_FRAME__", last_frame)
                .replace("__MASK__", mask)
                .replace("__JOB_ID__", job_id)
                // v1 迁移过来的 workflow 用 {{key}} 占位。
                .replace("{{prompt}}", &request.prompt)
                .replace("{{negative}}", negative)
                .replace("{{seed}}", &seed.to_string())
                .replace("{{width}}", &request.width.to_string())
                .replace("{{height}}", &request.height.to_string())
                .replace("{{fps}}", &request.fps.to_string())
                .replace("{{seconds}}", &seconds)
                .replace("{{count}}", &request.count.to_string())
                .replace("{{first_frame}}", first_frame)
                .replace("{{last_frame}}", last_frame)
                .replace("{{mask}}", mask)
                .replace("{{job_id}}", job_id),
        ),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| {
                    substitute(item, request, negative, seed, first_frame, last_frame, mask)
                })
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| {
                    (
                        key,
                        substitute(
                            value,
                            request,
                            negative,
                            seed,
                            first_frame,
                            last_frame,
                            mask,
                        ),
                    )
                })
                .collect(),
        ),
        other => other,
    }
}

/// 合并 v1 workflow 的 `_defaults`，并去掉 `_` 开头/非节点键。
///
/// ComfyUI 的 prompt 只接受节点 id → 节点对象；`_defaults`/`_meta` 这类键不能提交。
/// `overrides` 是作业输入，其中的采样参数（阶段/CFG/采样器/shift/denoise）优先于
/// 工作流默认值；宽高/时长已经由 `substitute` 直接替换，这里不再处理。
fn with_defaults(workflow: Value, overrides: &Value) -> Value {
    let Some(map) = workflow.as_object() else {
        return workflow;
    };
    let mut defaults = map
        .get("_defaults")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for key in [
        "steps",
        "cfg",
        "sampler",
        "scheduler",
        "shift",
        "denoise",
        "lora_name",
        "lora_strength",
        "face_model",
    ] {
        if let Some(value) = overrides.get(key) {
            if value.is_number() || value.is_string() {
                defaults.insert(key.to_string(), value.clone());
            }
        }
    }
    let mut out = serde_json::Map::new();
    for (key, value) in map {
        if key.starts_with('_') {
            continue;
        }
        out.insert(key.clone(), fill_defaults(value.clone(), &defaults));
    }
    Value::Object(out)
}

fn fill_defaults(value: Value, defaults: &serde_json::Map<String, Value>) -> Value {
    match value {
        Value::String(text) => {
            let mut text = text;
            for (key, default) in defaults {
                let placeholder = format!("{{{{{key}}}}}");
                if !text.contains(&placeholder) {
                    continue;
                }
                let replacement = match default {
                    Value::String(value) => value.clone(),
                    other => other.to_string(),
                };
                text = text.replace(&placeholder, &replacement);
            }
            Value::String(text)
        }
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| fill_defaults(item, defaults))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| (key, fill_defaults(value, defaults)))
                .collect(),
        ),
        other => other,
    }
}

fn mime_for(filename: &str, kind: JobKind) -> &'static str {
    let ext = filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" | "oga" => "audio/ogg",
        "m4a" => "audio/mp4",
        _ => match kind {
            JobKind::Video => "video/mp4",
            JobKind::Audio => "audio/wav",
            _ => "image/png",
        },
    }
}

fn brief(text: &str) -> String {
    text.chars()
        .take(300)
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::extract::{Query, State};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::json;

    use super::*;

    #[derive(Clone, Default)]
    struct Mock {
        submitted: Arc<Mutex<Vec<Value>>>,
        views: Arc<Mutex<Vec<std::collections::HashMap<String, String>>>>,
        uploads: Arc<Mutex<Vec<(String, usize)>>>,
    }

    async fn submit(State(mock): State<Mock>, Json(body): Json<Value>) -> Json<Value> {
        mock.submitted.lock().unwrap().push(body);
        Json(json!({"prompt_id": "p1"}))
    }

    async fn history(State(_mock): State<Mock>) -> Json<Value> {
        Json(json!({
            "p1": {
                "outputs": {
                    "9": {
                        "images": [{"filename": "out.png", "subfolder": "", "type": "output"}]
                    }
                }
            }
        }))
    }

    async fn upload(
        State(mock): State<Mock>,
        headers: axum::http::HeaderMap,
        body: axum::body::Bytes,
    ) -> Json<Value> {
        // 不引入 axum 的 multipart feature，只校验确实是 multipart 且带图片字节。
        let content_type = headers
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string();
        assert!(content_type.starts_with("multipart/form-data"));
        assert!(String::from_utf8_lossy(&body).contains("filename=\"sdw-"));
        let payload = body.len();
        mock.uploads.lock().unwrap().push((content_type, payload));
        Json(json!({"name": "uploaded.png", "subfolder": "", "type": "input"}))
    }

    async fn view(
        State(mock): State<Mock>,
        Query(query): Query<std::collections::HashMap<String, String>>,
    ) -> Vec<u8> {
        mock.views.lock().unwrap().push(query);
        b"png-bytes".to_vec()
    }

    async fn server() -> (String, Arc<Mock>) {
        let mock = Arc::new(Mock::default());
        let app = Router::new()
            .route("/prompt", post(submit))
            .route("/history/:id", get(history))
            .route("/view", get(view))
            .route("/upload/image", post(upload))
            .with_state((*mock).clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), mock)
    }

    fn route(base_url: &str) -> ModelRoute {
        ModelRoute {
            provider: "comfyui".into(),
            base_url: base_url.into(),
            model: "local".into(),
            api_key_env: None,
            timeout_secs: 5,
            options: json!({
                "workflow": {
                    "3": {"inputs": {"text": "__PROMPT__", "seed": "__SEED__"}},
                    "4": {"inputs": {"text": "__NEGATIVE__"}},
                    "5": {"inputs": {"width": "__WIDTH__", "height": "__HEIGHT__", "seconds": "__SECONDS__"}}
                }
            }),
        }
    }

    fn request(prompt: &str, kind: JobKind) -> MediaRequest {
        MediaRequest {
            kind,
            prompt: prompt.into(),
            count: 1,
            width: 1024,
            height: 768,
            fps: 24,
            duration_s: 6.0,
            options: json!({}),
        }
    }

    #[tokio::test]
    async fn submits_substituted_workflow_and_downloads_output() {
        let (base, mock) = server().await;
        let gateway = ComfyUiGateway::new();
        let mut req = request("a cat", JobKind::Image);
        req.options = json!({"seed": 0});
        let media = gateway.media(&route(&base), &req).await.unwrap();
        assert_eq!(media.bytes, b"png-bytes");
        assert_eq!(media.mime, "image/png");
        let submitted = mock.submitted.lock().unwrap();
        assert_eq!(submitted[0]["prompt"]["3"]["inputs"]["text"], "a cat");
        assert_eq!(submitted[0]["prompt"]["3"]["inputs"]["seed"], "0");
        assert_eq!(submitted[0]["prompt"]["5"]["inputs"]["width"], "1024");
        assert_eq!(submitted[0]["prompt"]["5"]["inputs"]["height"], "768");
        assert_eq!(submitted[0]["prompt"]["5"]["inputs"]["seconds"], "6");
        assert_eq!(mock.views.lock().unwrap()[0]["filename"], "out.png");
    }

    /// 生产机实测发现：作业里的负面词/宽高/步数被模型配置和 v1 `_defaults` 吃掉。
    #[tokio::test]
    async fn job_input_wins_over_v1_defaults() {
        let (base, mock) = server().await;
        let gateway = ComfyUiGateway::new();
        let mut route = route(&base);
        route.options = json!({ "workflow_ref": "sd15_t2i" });
        let mut req = request("一只猫", JobKind::Image);
        req.width = 640;
        req.height = 384;
        req.options = json!({
            "negative": "blurry, watermark",
            "steps": 12,
            "cfg": 5.5,
            "seed": 42,
            "job_id": "01a2-job"
        });
        gateway.media(&route, &req).await.unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let wf = &submitted[0]["prompt"];
        assert_eq!(wf["5"]["inputs"]["width"], "640");
        assert_eq!(wf["5"]["inputs"]["height"], "384");
        assert_eq!(wf["3"]["inputs"]["steps"], "12");
        assert_eq!(wf["3"]["inputs"]["cfg"], "5.5");
        assert_eq!(wf["3"]["inputs"]["seed"], "42");
        assert_eq!(wf["6"]["inputs"]["text"], "一只猫");
        assert_eq!(wf["7"]["inputs"]["text"], "blurry, watermark");
        assert_eq!(wf["9"]["inputs"]["filename_prefix"], "sdw/01a2-job");
        // v1 默认值仍然补齐没被作业覆盖的字段。
        assert_eq!(wf["3"]["inputs"]["scheduler"], "normal");
        assert_eq!(wf["3"]["inputs"]["sampler_name"], "euler");
    }

    /// 首帧/遮罩是 data URL：ComfyUI 的 `LoadImage` 只认文件名，必须先上传。
    #[tokio::test]
    async fn uploads_first_frame_and_mask_for_edit() {
        let (base, mock) = server().await;
        let gateway = ComfyUiGateway::new();
        let mut route = route(&base);
        route.options = json!({ "workflow_ref": "sd15_inpaint" });
        let edit = ImageEditRequest {
            bytes: b"base-png".to_vec(),
            mime: "image/png".into(),
            mask: Some(sdw_app::ports::AssetBytes {
                bytes: b"mask-png".to_vec(),
                mime: "image/png".into(),
            }),
            prompt: "换成夜空".into(),
            width: 512,
            height: 512,
            options: json!({"negative": "blurry", "seed": 9, "job_id": "01job"}),
        };
        gateway.edit_image(&route, &edit).await.unwrap();
        let uploads = mock.uploads.lock().unwrap();
        assert_eq!(uploads.len(), 2);
        assert!(uploads[0].1 > 0 && uploads[1].1 > 0);
        drop(uploads);
        let submitted = mock.submitted.lock().unwrap();
        let wf = &submitted[0]["prompt"];
        assert_eq!(wf["5"]["inputs"]["image"], "uploaded.png");
        assert_eq!(wf["6"]["inputs"]["image"], "uploaded.png");
        assert_eq!(wf["8"]["inputs"]["text"], "换成夜空");
        assert_eq!(wf["9"]["inputs"]["text"], "blurry");
    }

    #[tokio::test]
    async fn i2i_scales_base_to_target_and_uses_conservative_denoise() {
        let (base, mock) = server().await;
        let gateway = ComfyUiGateway::new();
        let mut route = route(&base);
        route.options = json!({ "workflow_ref": "sd15_i2i" });
        let edit = ImageEditRequest {
            bytes: b"base-png".to_vec(),
            mime: "image/png".into(),
            mask: None,
            prompt: "oil painting".into(),
            width: 640,
            height: 360,
            options: json!({"seed": 7, "job_id": "i2i-job"}),
        };
        gateway.edit_image(&route, &edit).await.unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let wf = &submitted[0]["prompt"];
        assert_eq!(wf["5"]["class_type"], "LoadImage");
        assert_eq!(wf["11"]["class_type"], "ImageScale");
        assert_eq!(wf["11"]["inputs"]["width"], "640");
        assert_eq!(wf["11"]["inputs"]["height"], "360");
        assert_eq!(wf["10"]["inputs"]["pixels"][0], "11");
        assert_eq!(wf["3"]["inputs"]["denoise"], "0.35");
        assert_eq!(wf["3"]["inputs"]["seed"], "7");
    }

    #[tokio::test]
    async fn edit_with_mask_auto_switches_i2i_to_inpaint_workflow() {
        let (base, mock) = server().await;
        let gateway = ComfyUiGateway::new();
        let mut route = route(&base);
        // 默认 image_edit 配置是 sd15_i2i；带遮罩时必须自动切到 sd15_inpaint。
        route.options = json!({ "workflow_ref": "sd15_i2i" });
        let edit = ImageEditRequest {
            bytes: b"base-png".to_vec(),
            mime: "image/png".into(),
            mask: Some(sdw_app::ports::AssetBytes {
                bytes: b"mask-png".to_vec(),
                mime: "image/png".into(),
            }),
            prompt: "换成夜空".into(),
            width: 512,
            height: 512,
            options: json!({"negative": "blurry", "seed": 9, "steps": 12, "denoise": 0.9, "job_id": "inpaint-job"}),
        };
        gateway.edit_image(&route, &edit).await.unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let wf = &submitted[0]["prompt"];
        assert_eq!(wf["6"]["class_type"], "LoadImageMask");
        assert_eq!(wf["6"]["inputs"]["channel"], "red");
        assert_eq!(wf["7"]["class_type"], "VAEEncodeForInpaint");
        assert_eq!(wf["7"]["inputs"]["mask"][0], "6");
        assert_eq!(wf["3"]["inputs"]["seed"], "9");
        assert_eq!(wf["3"]["inputs"]["steps"], "12");
        assert_eq!(wf["3"]["inputs"]["denoise"], "0.9");
        assert_eq!(wf["11"]["inputs"]["filename_prefix"], "sdw/inpaint-job");
        assert!(wf.get("12").is_none());
        assert!(wf.get("20").is_none());
        assert_eq!(wf["11"]["inputs"]["images"], json!(["10", 0]));
    }

    #[tokio::test]
    async fn sd35_edit_with_mask_switches_to_sd35_inpaint() {
        let (base, mock) = server().await;
        let gateway = ComfyUiGateway::new();
        let mut route = route(&base);
        route.options = json!({ "workflow_ref": "sd35_i2i" });
        let edit = ImageEditRequest {
            bytes: b"base-png".to_vec(),
            mime: "image/png".into(),
            mask: Some(sdw_app::ports::AssetBytes {
                bytes: b"mask-png".to_vec(),
                mime: "image/png".into(),
            }),
            prompt: "换成夜空".into(),
            width: 512,
            height: 512,
            options: json!({"seed": 1}),
        };
        gateway.edit_image(&route, &edit).await.unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let wf = &submitted[0]["prompt"];
        assert_eq!(wf["4"]["class_type"], "LoadImageMask");
        assert_eq!(wf["11"]["class_type"], "SetLatentNoiseMask");
        assert_eq!(wf["11"]["inputs"]["mask"][0], "4");
        assert!(wf.get("12").is_none());
        assert!(wf.get("20").is_none());
        assert_eq!(wf["10"]["inputs"]["images"], json!(["9", 0]));
    }

    /// 视频末帧走 `MediaRequest.options.last_frame_image` 也要上传并替换占位。
    #[tokio::test]
    async fn uploads_video_last_frame_and_upgrades_h3_i2v() {
        let (base, mock) = server().await;
        let mut route = route(&base);
        route.options = json!({ "workflow_ref": "h3_i2v" });
        let mut request = request("转身", JobKind::Video);
        request.options = json!({
            "first_frame_image": "data:image/png;base64,cG5n",
            "last_frame_image": "data:image/png;base64,bGFzdA=="
        });
        ComfyUiGateway::new().media(&route, &request).await.unwrap();
        assert_eq!(mock.uploads.lock().unwrap().len(), 2);
        let submitted = mock.submitted.lock().unwrap();
        let wf = &submitted[0]["prompt"];
        assert_eq!(wf["7"]["inputs"]["image"], "uploaded.png");
        assert_eq!(wf["17"]["inputs"]["image"], "uploaded.png");
    }

    /// 视频首帧走 `MediaRequest.options.first_frame_image`（data URL）也要上传。
    #[tokio::test]
    async fn uploads_video_first_frame() {
        let (base, mock) = server().await;
        let gateway = ComfyUiGateway::new();
        let mut route = route(&base);
        route.options = json!({
            "workflow": {"7": {"inputs": {"image": "{{first_frame}}"}}},
            "seed": 3
        });
        let mut req = request("推镜", JobKind::Video);
        req.options = json!({
            "first_frame_image": "data:image/png;base64,cG5nLWJ5dGVz"
        });
        gateway.media(&route, &req).await.unwrap();
        assert_eq!(mock.uploads.lock().unwrap().len(), 1);
        let submitted = mock.submitted.lock().unwrap();
        assert_eq!(
            submitted[0]["prompt"]["7"]["inputs"]["image"],
            "uploaded.png"
        );
    }

    #[test]
    fn fresh_seed_changes_per_job() {
        let a = fresh_seed();
        let b = fresh_seed();
        assert_ne!(a, b);
        // 显式 seed 时不走随机，保证可复现。
        let mut req = request("x", JobKind::Image);
        req.options = json!({"seed": 7});
        let wf = substitute(
            json!({"3": {"inputs": {"seed": "{{seed}}"}}}),
            &req,
            "",
            7,
            "",
            "",
            "",
        );
        assert_eq!(wf["3"]["inputs"]["seed"], "7");
    }

    #[test]
    fn fills_v1_defaults_and_reads_embedded_catalog() {
        let workflow: Value = serde_json::from_str(
            r#"{"_defaults":{"steps":8,"sampler":"euler"},"3":{"inputs":{"text":"{{prompt}}","steps":"{{steps}}","sampler_name":"{{sampler}}","seed":"{{seed}}"}}}"#,
        )
        .unwrap();
        let workflow = with_defaults(workflow, &json!({}));
        assert!(workflow.get("_defaults").is_none());
        assert_eq!(workflow["3"]["inputs"]["steps"], "8");
        assert_eq!(workflow["3"]["inputs"]["sampler_name"], "euler");

        let (embedded, _) = crate::comfy_workflows::get("sd15_t2i").unwrap();
        assert!(embedded.is_object());
        assert!(crate::comfy_workflows::get("../etc/passwd").is_err());
    }

    #[tokio::test]
    async fn local_i2i_without_options_bypasses_optional_lora_and_face_lock() {
        let (base, mock) = server().await;
        let gateway = ComfyUiGateway::new();
        let mut route = route(&base);
        route.options = json!({"workflow_ref": "sd15_i2i"});
        let edit = ImageEditRequest {
            bytes: b"base-png".to_vec(),
            mime: "image/png".into(),
            mask: None,
            prompt: "red jacket".into(),
            width: 512,
            height: 512,
            options: json!({"seed": 7, "job_id": "bypass-job"}),
        };
        gateway.edit_image(&route, &edit).await.unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let wf = &submitted[0]["prompt"];
        assert!(wf.get("12").is_none(), "未指定 LoRA 时不应提交 LoRA 节点");
        assert!(
            wf.get("20").is_none(),
            "未开启人脸锁定时不应提交 MediaPipe 节点"
        );
        assert_eq!(wf["3"]["inputs"]["model"], json!(["4", 0]));
        assert_eq!(wf["9"]["inputs"]["images"], json!(["8", 0]));
    }

    #[tokio::test]
    async fn local_i2i_applies_face_lora_and_composites_original_face() {
        let (base, mock) = server().await;
        let gateway = ComfyUiGateway::new();
        let mut route = route(&base);
        route.options = json!({"workflow_ref": "sd15_i2i"});
        let edit = ImageEditRequest {
            bytes: b"base-png".to_vec(),
            mime: "image/png".into(),
            mask: None,
            prompt: "red jacket".into(),
            width: 512,
            height: 512,
            options: json!({
                "seed": 7,
                "job_id": "face-lock-job",
                "lora_name": "face_identity.safetensors",
                "lora_strength": 0.75,
                "preserve_face": true
            }),
        };
        gateway.edit_image(&route, &edit).await.unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let wf = &submitted[0]["prompt"];
        assert_eq!(wf["12"]["class_type"], "LoraLoaderModelOnly");
        assert_eq!(wf["12"]["inputs"]["lora_name"], "face_identity.safetensors");
        assert_eq!(wf["12"]["inputs"]["strength_model"], 0.75);
        assert_eq!(wf["3"]["inputs"]["model"], json!(["12", 0]));
        assert_eq!(
            wf["20"]["inputs"]["model_name"],
            "mediapipe_face_fp32.safetensors"
        );
        assert_eq!(wf["21"]["inputs"]["image"], json!(["11", 0]));
        assert_eq!(wf["23"]["inputs"]["destination"], json!(["8", 0]));
        assert_eq!(wf["23"]["inputs"]["source"], json!(["11", 0]));
        assert_eq!(wf["23"]["inputs"]["mask"], json!(["22", 0]));
        assert_eq!(wf["9"]["inputs"]["images"], json!(["23", 0]));
    }

    #[tokio::test]
    async fn route_configured_lora_is_used_when_job_does_not_override_it() {
        let (base, mock) = server().await;
        let gateway = ComfyUiGateway::new();
        let mut route = route(&base);
        route.options = json!({
            "workflow_ref": "sd15_i2i",
            "lora_name": "character_face.safetensors",
            "lora_strength": 0.6
        });
        let edit = ImageEditRequest {
            bytes: b"base-png".to_vec(),
            mime: "image/png".into(),
            mask: None,
            prompt: "red jacket".into(),
            width: 512,
            height: 512,
            options: json!({"seed": 7}),
        };
        gateway.edit_image(&route, &edit).await.unwrap();
        let submitted = mock.submitted.lock().unwrap();
        let wf = &submitted[0]["prompt"];
        assert_eq!(
            wf["12"]["inputs"]["lora_name"],
            "character_face.safetensors"
        );
        assert_eq!(wf["12"]["inputs"]["strength_model"], 0.6);
        assert_eq!(wf["3"]["inputs"]["model"], json!(["12", 0]));
    }

    #[test]
    fn face_lock_missing_model_error_is_recognized() {
        assert!(face_lock_unavailable(
            "ComfyUI HTTP 400: value not in list model_name mediapipe_face_fp32.safetensors"
        ));
        assert!(face_lock_unavailable(
            "ComfyUI HTTP 400: LoadMediaPipeFaceLandmarker missing"
        ));
        assert!(!face_lock_unavailable(
            "ComfyUI HTTP 500: CUDA out of memory"
        ));
    }

    #[tokio::test]
    async fn missing_workflow_and_text_are_errors() {
        let gateway = ComfyUiGateway::new();
        let mut r = route("http://127.0.0.1:1");
        r.options = json!({});
        assert!(matches!(
            gateway
                .media(&r, &request("x", JobKind::Image))
                .await
                .unwrap_err(),
            GatewayError::Failed(_)
        ));
        assert!(matches!(
            gateway.chat(&r, "x", 1000).await.unwrap_err(),
            GatewayError::Unavailable(_)
        ));
    }
}
