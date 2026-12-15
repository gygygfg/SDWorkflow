//! Adobe 工程：打开、PSD 图层编辑、Animate/Premiere 导出。

use std::io::{Cursor, Write};
use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;
use base64::Engine;
use image::ImageFormat;
use sdw_app::adobe::{detect_format, AdobeFormat, AdobeOpenResult, PsdDocument, PsdLayer};
use sdw_contract::dto::{
    AdobeBitmapResponse, AdobeBranchQuery, AdobeClipResponse, AdobeDownloadQuery,
    AdobeExportRequest, AdobeExportResponse, AdobeImportRequest, AdobeImportResponse,
    AdobeLayerQuery, AdobeLayerResponse, AdobeOpenQuery, AdobeOpenResponse, AdobePreviewQuery,
    AdobeSavePsdRequest, AdobeSequenceResponse,
};
use sdw_contract::envelope::Data;
use sdw_domain::ids::{AssetId, BranchId, ProjectId};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiBytes, ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

pub async fn open(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    ApiQuery(query): ApiQuery<AdobeOpenQuery>,
    req: ReqId,
    ApiBytes(bytes): ApiBytes,
) -> Result<(StatusCode, Json<Data<AdobeOpenResponse>>), HttpError> {
    let format = detect_format(&query.filename, &bytes).ok_or_else(|| {
        HttpError::validation("不是可识别的 Adobe 工程文件（支持 .psd / .fla / .prproj）")
    })?;
    let result = state
        .adobe
        .open(project_id, &query.filename, &bytes)
        .map_err(|e| from_app(e, &req.0))?;
    let response = to_open_response(&result, format);
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(response, req.0)),
    ))
}

pub async fn document(
    State(state): State<Arc<AppState>>,
    IdPath(asset_id): IdPath<AssetId>,
    req: ReqId,
) -> Result<Json<Data<AdobeOpenResponse>>, HttpError> {
    let result = state
        .adobe
        .reopen(asset_id)
        .map_err(|e| from_app(e, &req.0))?;
    let format = result.format;
    Ok(Json(Data::with_request_id(
        to_open_response(&result, format),
        req.0,
    )))
}

pub async fn psd_layer(
    State(state): State<Arc<AppState>>,
    IdPath(asset_id): IdPath<AssetId>,
    ApiQuery(query): ApiQuery<AdobeLayerQuery>,
    req: ReqId,
) -> Result<Response, HttpError> {
    let doc = state
        .adobe
        .psd_document(asset_id)
        .map_err(|e| from_app(e, &req.0))?;
    let layer = doc
        .layers
        .get(query.index)
        .ok_or_else(|| HttpError::not_found("PSD 没有这个图层"))?;
    let png = encode_png(layer.width, layer.height, &layer.rgba)?;
    let mut response = Response::new(Body::from(png));
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    Ok(response)
}

pub async fn psd_preview(
    State(state): State<Arc<AppState>>,
    IdPath(asset_id): IdPath<AssetId>,
    ApiQuery(query): ApiQuery<AdobePreviewQuery>,
    req: ReqId,
) -> Result<Response, HttpError> {
    let doc = state
        .adobe
        .psd_document(asset_id)
        .map_err(|e| from_app(e, &req.0))?;
    let rgba = sdw_adapters::adobe::flatten_psd(&doc);
    let width = query.w.unwrap_or(1024).clamp(16, 8192);
    let png = encode_preview(doc.width, doc.height, &rgba, width)?;
    let mut response = Response::new(Body::from(png));
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    Ok(response)
}

pub async fn save_psd(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<AdobeSavePsdRequest>,
) -> Result<(StatusCode, Json<Data<AdobeExportResponse>>), HttpError> {
    let mut layers = Vec::with_capacity(body.layers.len());
    for (index, layer) in body.layers.iter().enumerate() {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(layer.png_base64.trim())
            .map_err(|_| {
                HttpError::validation(format!("第 {} 层 PNG 不是合法 base64", index + 1))
            })?;
        let image = image::load_from_memory(&bytes)
            .map_err(|e| HttpError::validation(format!("第 {} 层图片解码失败: {e}", index + 1)))?;
        let image = image.to_rgba8();
        let (width, height) = image.dimensions();
        if width != layer.width || height != layer.height {
            return Err(HttpError::validation(format!(
                "第 {} 层尺寸不一致（声明 {}x{}，实际 {width}x{height}）",
                index + 1,
                layer.width,
                layer.height
            )));
        }
        layers.push(PsdLayer {
            name: layer.name.clone(),
            visible: layer.visible,
            opacity: layer.opacity,
            blend: layer.blend.clone().unwrap_or_else(|| "norm".into()),
            left: layer.left,
            top: layer.top,
            width,
            height,
            rgba: image.into_raw(),
        });
    }
    let filename = body
        .filename
        .clone()
        .unwrap_or_else(|| "P 图作品.psd".into());
    let asset = state
        .adobe
        .save_psd(
            project_id,
            &filename,
            PsdDocument {
                width: body.width,
                height: body.height,
                layers,
                warnings: Vec::new(),
            },
        )
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            AdobeExportResponse {
                asset_id: asset.id.to_string(),
                filename,
                size_bytes: asset.size_bytes,
                warnings: Vec::new(),
            },
            req.0,
        )),
    ))
}

pub async fn export_fla(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<AdobeExportRequest>,
) -> Result<(StatusCode, Json<Data<AdobeExportResponse>>), HttpError> {
    let branch_id = resolve_branch(&state, project_id, body.branch_id.as_deref(), &req.0)?;
    let outcome = state
        .adobe
        .export_fla(project_id, branch_id, body.filename.as_deref())
        .map_err(|e| from_app(e, &req.0))?;
    let filename = display_name(&state, outcome.asset.id, "分支.fla");
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            AdobeExportResponse {
                asset_id: outcome.asset.id.to_string(),
                filename,
                size_bytes: outcome.asset.size_bytes,
                warnings: outcome.warnings,
            },
            req.0,
        )),
    ))
}

pub async fn export_premiere(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<AdobeBranchQuery>,
) -> Result<(StatusCode, Json<Data<AdobeExportResponse>>), HttpError> {
    let branch_id = resolve_branch(&state, project_id, body.branch_id.as_deref(), &req.0)?;
    let bundle = state
        .adobe
        .export_premiere(project_id, branch_id)
        .map_err(|e| from_app(e, &req.0))?;
    let zip = build_bundle_zip(&bundle)?;
    let name = "Premiere 交换包.zip".to_string();
    let asset = state
        .assets
        .import(project_id, &name, &zip)
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            AdobeExportResponse {
                asset_id: asset.asset.id.to_string(),
                filename: name,
                size_bytes: asset.asset.size_bytes,
                warnings: bundle.warnings,
            },
            req.0,
        )),
    ))
}

pub async fn import_timeline(
    State(state): State<Arc<AppState>>,
    IdPath(asset_id): IdPath<AssetId>,
    req: ReqId,
    ApiJson(body): ApiJson<AdobeImportRequest>,
) -> Result<(StatusCode, Json<Data<AdobeImportResponse>>), HttpError> {
    let asset = state
        .assets
        .get(asset_id)
        .map_err(|e| from_app(e, &req.0))?;
    let imported = state
        .adobe
        .import_timeline(
            asset.project_id,
            asset_id,
            body.sequence_index.unwrap_or(0),
            body.branch_name.clone(),
        )
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            AdobeImportResponse {
                branch_id: imported.branch.id.to_string(),
                branch_name: imported.branch.name,
                revision: imported.record.revision,
                track_count: imported.record.doc.tracks.len(),
                clip_count: imported
                    .record
                    .doc
                    .tracks
                    .iter()
                    .map(|track| track.clips.len())
                    .sum(),
                warnings: imported.warnings,
            },
            req.0,
        )),
    ))
}

pub async fn download(
    State(state): State<Arc<AppState>>,
    IdPath(asset_id): IdPath<AssetId>,
    ApiQuery(query): ApiQuery<AdobeDownloadQuery>,
    req: ReqId,
) -> Result<Response, HttpError> {
    let file = state
        .assets
        .file(asset_id)
        .map_err(|e| from_app(e, &req.0))?;
    let filename = query
        .filename
        .clone()
        .or_else(|| {
            state.assets.labels(asset_id).ok().and_then(|labels| {
                labels
                    .into_iter()
                    .find(|label| label.key == "name" && label.removed_at.is_none())
                    .map(|label| label.value)
            })
        })
        .unwrap_or_else(|| format!("adobe-{}", &file.asset.hash[..8]));
    let mut response = Response::new(Body::from(file.bytes));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(mime_for(&file.asset.rel_path)),
    );
    response
        .headers_mut()
        .insert(header::CONTENT_DISPOSITION, attachment_header(&filename));
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=0"),
    );
    Ok(response)
}

fn mime_for(rel_path: &str) -> &'static str {
    match rel_path
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "psd" => "image/vnd.adobe.photoshop",
        "fla" => "application/x-shockwave-flash",
        "zip" => "application/zip",
        "xml" => "application/xml",
        "edl" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn resolve_branch(
    state: &AppState,
    project_id: ProjectId,
    raw: Option<&str>,
    request_id: &str,
) -> Result<BranchId, HttpError> {
    match raw {
        Some(raw) => raw
            .parse::<BranchId>()
            .map_err(|_| HttpError::validation("分支 ID 不合法")),
        None => state
            .timeline
            .current_branch(project_id)
            .map(|branch| branch.id)
            .map_err(|e| from_app(e, request_id)),
    }
}

fn display_name(state: &AppState, asset_id: AssetId, fallback: &str) -> String {
    state
        .assets
        .labels(asset_id)
        .ok()
        .and_then(|labels| {
            labels
                .into_iter()
                .find(|label| label.key == "name" && label.removed_at.is_none())
                .map(|label| label.value)
        })
        .unwrap_or_else(|| fallback.to_string())
}

fn to_open_response(result: &AdobeOpenResult, format: AdobeFormat) -> AdobeOpenResponse {
    let mut width = 0;
    let mut height = 0;
    let mut fps = 0.0;
    let mut layers = Vec::new();
    let mut bitmaps = Vec::new();
    let mut clips = Vec::new();
    let mut sequences = Vec::new();
    let mut media_paths = Vec::new();

    if let Some(psd) = &result.psd {
        width = psd.width;
        height = psd.height;
        for (index, layer) in psd.layers.iter().enumerate() {
            layers.push(AdobeLayerResponse {
                index,
                name: layer.name.clone(),
                visible: layer.visible,
                opacity: layer.opacity,
                blend: layer.blend.clone(),
                width: layer.width,
                height: layer.height,
                left: layer.left,
                top: layer.top,
            });
        }
    }
    if let Some(xfl) = &result.xfl {
        width = xfl.width;
        height = xfl.height;
        fps = xfl.fps;
        for (index, bitmap) in xfl.bitmaps.iter().enumerate() {
            let asset = result.bitmap_assets.get(index);
            let (bw, bh) = image_size(&bitmap.bytes).unwrap_or((0, 0));
            bitmaps.push(AdobeBitmapResponse {
                index,
                asset_id: asset.map(|asset| asset.id.to_string()).unwrap_or_default(),
                name: bitmap.name.clone(),
                width: bw,
                height: bh,
            });
        }
        for clip in &xfl.clips {
            clips.push(AdobeClipResponse {
                layer: clip.layer,
                start_frame: clip.start_frame,
                duration_frames: clip.duration_frames,
                name: clip.name.clone(),
                bitmap: clip.bitmap,
                asset_id: clip
                    .bitmap
                    .and_then(|index| result.bitmap_assets.get(index))
                    .map(|asset| asset.id.to_string()),
            });
        }
    }
    if let Some(project) = &result.pr {
        if let Some(sequence) = project.sequences.first() {
            width = sequence.width;
            height = sequence.height;
            fps = sequence.fps;
        }
        for (index, sequence) in project.sequences.iter().enumerate() {
            sequences.push(AdobeSequenceResponse {
                index,
                name: sequence.name.clone(),
                width: sequence.width,
                height: sequence.height,
                fps: sequence.fps,
                track_count: sequence.tracks.len(),
                clip_count: sequence.tracks.iter().map(|track| track.clips.len()).sum(),
                duration_ms: sequence.duration_ms,
            });
        }
        media_paths = project.media_paths.clone();
    }

    AdobeOpenResponse {
        asset_id: result.asset.id.to_string(),
        project_id: result.asset.project_id.to_string(),
        format: format.as_str().into(),
        width,
        height,
        fps,
        layer_count: layers.len(),
        layers,
        bitmaps,
        clips,
        sequences,
        media_paths,
        warnings: result.warnings.clone(),
    }
}

fn image_size(bytes: &[u8]) -> Option<(u32, u32)> {
    image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, HttpError> {
    let image = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| HttpError::internal("图层像素尺寸不匹配"))?;
    let mut out = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .map_err(|e| HttpError::internal(format!("PNG 编码失败: {e}")))?;
    Ok(out)
}

fn encode_preview(width: u32, height: u32, rgba: &[u8], target: u32) -> Result<Vec<u8>, HttpError> {
    let image = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| HttpError::internal("PSD 合成图尺寸不匹配"))?;
    let mut out = Vec::new();
    if width > target {
        let scale = target as f64 / width as f64;
        let height = (height as f64 * scale).round().max(1.0) as u32;
        let resized = image::imageops::thumbnail(&image, target, height);
        image::DynamicImage::ImageRgba8(resized)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .map_err(|e| HttpError::internal(format!("PNG 编码失败: {e}")))?;
    } else {
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .map_err(|e| HttpError::internal(format!("PNG 编码失败: {e}")))?;
    }
    Ok(out)
}

fn build_bundle_zip(bundle: &sdw_app::adobe::PremiereBundle) -> Result<Vec<u8>, HttpError> {
    let mut out = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(Cursor::new(&mut out));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("premiere.xml", options)
            .map_err(|e| HttpError::internal(format!("打包失败: {e}")))?;
        zip.write_all(bundle.xml.as_bytes())
            .map_err(|e| HttpError::internal(format!("打包失败: {e}")))?;
        zip.start_file("premiere.edl", options)
            .map_err(|e| HttpError::internal(format!("打包失败: {e}")))?;
        zip.write_all(bundle.edl.as_bytes())
            .map_err(|e| HttpError::internal(format!("打包失败: {e}")))?;
        zip.start_file("README.txt", options)
            .map_err(|e| HttpError::internal(format!("打包失败: {e}")))?;
        zip.write_all(README.as_bytes())
            .map_err(|e| HttpError::internal(format!("打包失败: {e}")))?;
        for (path, _name, bytes) in &bundle.media {
            zip.start_file(path, options)
                .map_err(|e| HttpError::internal(format!("打包 {path} 失败: {e}")))?;
            zip.write_all(bytes)
                .map_err(|e| HttpError::internal(format!("打包 {path} 失败: {e}")))?;
        }
        zip.finish()
            .map_err(|e| HttpError::internal(format!("打包失败: {e}")))?;
    }
    Ok(out)
}

const README: &str = "SDWorkflow → Premiere / DaVinci 交换包\n\n\
1. 解压整个文件夹（保持 media/ 与 premiere.xml 的相对位置）。\n\
2. Premiere Pro：文件 → 导入 → 选择 premiere.xml；或直接把 premiere.xml 拖进项目面板。\n\
   导入后如果素材显示离线，右键「链接媒体」，指向解压出来的 media/ 文件夹。\n\
3. DaVinci Resolve：文件 → 导入 → 时间线 → 选择 premiere.xml。\n\
4. premiere.edl 是通用 CMX3600 备份，所有转场按切点处理，适合做套底参考。\n\
5. 字幕轨、复杂转场、调色没有写进 XML；剪辑结构、轨道和时长是完整的。\n\n\
这是兼容导出，不是原生 .prproj。原生 Premiere 工程没有公开格式规范，\n\
SDWorkflow 只读取 .prproj 做导入，保存时输出上面两个 Premiere 官方支持的格式。\n";

fn attachment_header(filename: &str) -> HeaderValue {
    let ascii: String = filename
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_' | ' ') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for byte in filename.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(*byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    HeaderValue::from_str(&format!(
        "attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}"
    ))
    .unwrap_or_else(|_| HeaderValue::from_static("attachment"))
}
