//! 风格卡目录（只读）。

use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue};
use axum::response::Response;
use axum::Json;

use sdw_app::style_assets;
use sdw_app::styles::StyleCard;
use sdw_contract::dto::{
    StyleAssetPackResponse, StyleAssetsResponse, StyleCardResponse, StylePaletteResponse,
    StyleSourceResponse,
};
use sdw_contract::envelope::{Data, List};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::ReqId;
use crate::state::AppState;

pub async fn list(State(state): State<Arc<AppState>>, req: ReqId) -> Json<List<StyleCardResponse>> {
    let items = state
        .styles
        .styles()
        .iter()
        .map(|card| to_response(card, has_frame(&state, card)))
        .collect();
    Json(List::new(items, None).with_request_id(req.0))
}

pub async fn get(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    req: ReqId,
) -> Result<Json<Data<StyleCardResponse>>, HttpError> {
    let card = state.styles.get(&id).ok_or_else(|| {
        HttpError::not_found(format!("风格卡 {id} 不存在")).with_request_id(&req.0)
    })?;
    Ok(Json(Data::with_request_id(
        to_response(card, has_frame(&state, card)),
        req.0,
    )))
}

fn has_frame(state: &AppState, card: &StyleCard) -> bool {
    style_assets::frame_path(state.styles.assets(), &state.home, card).is_some()
}

fn to_response(card: &StyleCard, has_frame: bool) -> StyleCardResponse {
    StyleCardResponse {
        id: card.id.clone(),
        name: card.name.clone(),
        en: card.en.clone(),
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
        has_frame,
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
    let card = state.styles.get(&id).ok_or_else(|| {
        HttpError::not_found(format!("风格卡 {id} 不存在")).with_request_id(&req.0)
    })?;
    let path =
        style_assets::frame_path(state.styles.assets(), &state.home, card).ok_or_else(|| {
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
