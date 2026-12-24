//! 风格卡：内置全局只读 + 自定义全局/工程 CRUD。

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;

use sdw_app::style_assets;
use sdw_app::styles::{StyleCard, StyleFonts, StyleMotion, StylePalette, StyleSource};
use sdw_contract::dto::{
    CopyResourceRequest, CreateStyleCardRequest, ListResourcesQuery, StyleAssetPackResponse,
    StyleAssetsResponse, StyleCardInput, StyleCardResponse, StyleFontsResponse,
    StyleMotionResponse, StylePaletteResponse, StyleSourceResponse,
};
use sdw_contract::envelope::{Data, List};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ApiQuery, IdPath, ReqId};
use crate::http::v1::card_redraw;
use crate::state::AppState;

pub async fn list(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ListResourcesQuery>,
    req: ReqId,
) -> Result<Json<List<StyleCardResponse>>, HttpError> {
    let items = state
        .cards
        .list_styles(query.scope, query.project_id)
        .map_err(|error| from_app(error, &req.0))?
        .into_iter()
        .map(|(card, builtin)| {
            let has_frame = has_frame(&state, &card);
            to_response(&card, builtin, has_frame)
        })
        .collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn get(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Json<Data<StyleCardResponse>>, HttpError> {
    let (card, builtin) = state
        .cards
        .get_style(&id)
        .map_err(|error| from_app(error, &req.0))?
        .ok_or_else(|| {
            HttpError::not_found(format!("风格卡 {id} 不存在")).with_request_id(&req.0)
        })?;
    Ok(Json(Data::with_request_id(
        to_response(&card, builtin, has_frame(&state, &card)),
        req.0,
    )))
}

pub async fn create(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<CreateStyleCardRequest>,
) -> Result<(StatusCode, Json<Data<StyleCardResponse>>), HttpError> {
    let card = style_from_input(body.card, None);
    let card = state
        .cards
        .create_style(body.scope, body.project_id, card)
        .map_err(|error| from_app(error, &req.0))?;
    let has_frame = has_frame(&state, &card);
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            to_response(&card, false, has_frame),
            req.0,
        )),
    ))
}

pub async fn update(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<String>,
    ApiQuery(query): ApiQuery<ListResourcesQuery>,
    req: ReqId,
    ApiJson(body): ApiJson<StyleCardInput>,
) -> Result<Json<Data<StyleCardResponse>>, HttpError> {
    let had_thumbnail = state
        .cards
        .get_style(&id)
        .map_err(|error| from_app(error, &req.0))?
        .is_some_and(|(card, _)| card_redraw::style_has_thumbnail(&state, &card));
    let card = style_from_input(body, Some(id.clone()));
    let card = state
        .cards
        .update_style(&id, card)
        .map_err(|error| from_app(error, &req.0))?;
    if had_thumbnail {
        if let Err(error) = card_redraw::request_style_redraw(&state, &card, query.project_id) {
            crate::logging::log(
                crate::logging::Level::Warn,
                "card_redraw_enqueue_failed",
                serde_json::json!({
                    "kind": "style",
                    "id": card.id,
                    "error": error.to_string(),
                }),
            );
        }
    }
    let has_frame = has_frame(&state, &card);
    Ok(Json(Data::with_request_id(
        to_response(&card, false, has_frame),
        req.0,
    )))
}

pub async fn delete(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<String>,
    req: ReqId,
) -> Result<StatusCode, HttpError> {
    let deleted = state
        .cards
        .delete_style(&id)
        .map_err(|error| from_app(error, &req.0))?;
    if !deleted {
        return Err(HttpError::not_found(format!("风格卡 {id} 不存在")).with_request_id(&req.0));
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn copy(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<String>,
    req: ReqId,
    ApiJson(body): ApiJson<CopyResourceRequest>,
) -> Result<(StatusCode, Json<Data<StyleCardResponse>>), HttpError> {
    let card = state
        .cards
        .copy_style_to_project(&id, body.project_id, body.name)
        .map_err(|error| from_app(error, &req.0))?;
    let has_frame = has_frame(&state, &card);
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            to_response(&card, false, has_frame),
            req.0,
        )),
    ))
}

fn has_frame(state: &AppState, card: &StyleCard) -> bool {
    style_assets::frame_path(state.styles.assets(), &state.home, card).is_some()
}

fn to_response(card: &StyleCard, builtin: bool, has_frame: bool) -> StyleCardResponse {
    StyleCardResponse {
        id: card.id.clone(),
        scope: card.scope,
        project_id: card.project_id,
        name: card.name.clone(),
        en: card.en.clone(),
        hot: card.hot,
        family: card.family.clone(),
        tags: card.tags.clone(),
        summary: card.summary.clone(),
        use_for: card.use_for.clone(),
        aspect: card.aspect.clone(),
        palette: StylePaletteResponse {
            bg: card.palette.bg.clone(),
            ink: card.palette.ink.clone(),
            accent: card.palette.accent.clone(),
            extra: card.palette.extra.clone(),
            grade: card.palette.grade.clone(),
        },
        texture: card.texture.clone(),
        text_policy: card.text_policy.clone(),
        image_prompt: card.image_prompt.clone(),
        video_prompt: card.video_prompt.clone(),
        negative: card.negative.clone(),
        checks: card.checks.clone(),
        source: StyleSourceResponse {
            repo: card.source.repo.clone(),
            license: card.source.license.clone(),
            url: card.source.url.clone(),
        },
        fonts: StyleFontsResponse {
            title: card.fonts.title.clone(),
            body: card.fonts.body.clone(),
            mono: card.fonts.mono.clone(),
        },
        motion: StyleMotionResponse {
            bpm: card.motion.bpm,
            cut_frames: card.motion.cut_frames,
            easing: card.motion.easing.clone(),
            camera: card.motion.camera.clone(),
            transition: card.motion.transition.clone(),
        },
        ref_dir: card.ref_dir.clone(),
        thumbnail_asset_id: card.thumbnail_asset_id,
        image_model_order: card.image_model_order.clone(),
        video_model_order: card.video_model_order.clone(),
        created_at: card.created_at,
        updated_at: card.updated_at,
        builtin,
        readonly: builtin,
        has_frame,
    }
}

fn style_from_input(input: StyleCardInput, forced_id: Option<String>) -> StyleCard {
    StyleCard {
        id: forced_id.or(input.id).unwrap_or_default(),
        name: input.name,
        en: input.en,
        hot: input.hot,
        family: input.family,
        tags: input.tags,
        summary: input.summary,
        use_for: input.use_for,
        aspect: input.aspect,
        palette: StylePalette {
            bg: input.palette.bg,
            ink: input.palette.ink,
            accent: input.palette.accent,
            extra: input.palette.extra,
            grade: input.palette.grade,
        },
        texture: input.texture,
        text_policy: input.text_policy,
        image_prompt: input.image_prompt,
        video_prompt: input.video_prompt,
        negative: input.negative,
        checks: input.checks,
        source: StyleSource::default(),
        fonts: StyleFonts {
            title: input.fonts.title,
            body: input.fonts.body,
            mono: input.fonts.mono,
        },
        motion: StyleMotion {
            bpm: input.motion.bpm,
            cut_frames: input.motion.cut_frames,
            easing: input.motion.easing,
            camera: input.motion.camera,
            transition: input.motion.transition,
        },
        scope: sdw_domain::library::ResourceScope::Global,
        project_id: None,
        ref_dir: String::new(),
        thumbnail_asset_id: input.thumbnail_asset_id,
        image_model_order: input.image_model_order,
        video_model_order: input.video_model_order,
        created_at: 0,
        updated_at: 0,
    }
}

pub async fn assets(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Json<Data<StyleAssetsResponse>> {
    let config = state.styles.assets();
    let root = style_assets::root(&state.home);
    let packs = config
        .packs
        .iter()
        .map(|pack| pack_response(&state, pack))
        .collect();
    Json(Data::with_request_id(
        StyleAssetsResponse {
            enabled: config.enabled,
            root: root.to_string_lossy().into_owned(),
            packs,
        },
        req.0,
    ))
}

pub async fn install_asset(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Json<Data<StyleAssetPackResponse>>, HttpError> {
    let config = state.styles.assets();
    if !config.enabled {
        return Err(HttpError::validation("参考包下载已在配置里关闭").with_request_id(&req.0));
    }
    let pack = state.styles.pack(&id).ok_or_else(|| {
        HttpError::not_found(format!("参考包 {id} 不存在")).with_request_id(&req.0)
    })?;
    let root = style_assets::root(&state.home);
    sdw_adapters::style_pack::install(pack, &root)
        .await
        .map_err(|error| from_app(sdw_app::error::AppError::internal(error), &req.0))?;
    Ok(Json(Data::with_request_id(
        pack_response(&state, pack),
        req.0,
    )))
}

pub async fn frame(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Response, HttpError> {
    let (card, _) = state
        .cards
        .get_style(&id)
        .map_err(|error| from_app(error, &req.0))?
        .ok_or_else(|| {
            HttpError::not_found(format!("风格卡 {id} 不存在")).with_request_id(&req.0)
        })?;
    let path =
        style_assets::frame_path(state.styles.assets(), &state.home, &card).ok_or_else(|| {
            HttpError::not_found("参考帧还没安装（先下载参考包）").with_request_id(&req.0)
        })?;
    let bytes = std::fs::read(&path)
        .map_err(|error| HttpError::internal(format!("{}: {error}", path.display())))?;
    let mut response = Response::new(Body::from(bytes));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(style_assets::mime_for(&path)),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    Ok(response)
}

fn pack_response(
    state: &AppState,
    pack: &sdw_app::styles::StyleAssetPack,
) -> StyleAssetPackResponse {
    StyleAssetPackResponse {
        id: pack.id.clone(),
        label: pack.label.clone(),
        url: pack.url.clone(),
        mirror: pack.mirror.clone(),
        bytes: pack.bytes,
        sha256: pack.sha256.clone(),
        format: pack.format.clone(),
        install_dir: pack.install_dir.clone(),
        includes: pack.includes.clone(),
        note: pack.note.clone(),
        installed: style_assets::installed(&state.home, pack),
        ready: style_assets::ready(&state.home, pack),
        image_count: style_assets::image_count(&state.home, pack),
    }
}
