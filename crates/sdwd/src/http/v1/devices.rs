//! 设备与手机配对接口。
//!
//! - `POST /api/v1/devices/pairing-codes`：桌面端（需鉴权）生成一次性码；
//!   没有 CA 指纹时 409，提示先启用 HTTPS/自签 CA。
//! - `POST /api/v1/devices/pair`：手机（公开）用码兑换设备 token，明文只返回一次。
//! - `GET /api/v1/devices`：列表，token 只回显打码前缀。
//! - `POST /api/v1/devices/:id/revoke`：撤销（写 revoked_at）。

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;

use sdw_contract::dto::{
    DeviceResponse, PairDeviceRequest, PairDeviceResponse, PairingCodeResponse,
};
use sdw_contract::envelope::{Data, List};
use sdw_domain::ids::DeviceId;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, IdPath, ReqId};
use crate::state::AppState;

pub async fn create_pairing_code(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Result<(StatusCode, Json<Data<PairingCodeResponse>>), HttpError> {
    let grant = state
        .devices
        .issue_pairing_code()
        .map_err(|error| from_app(error, &req.0))?;
    // 把 ticket 发布到协调服务：手机在外面用同一个码就能走 P2P。
    // 失败不影响配对码本身（局域网/中转仍然可用）。
    {
        let state = state.clone();
        let code = grant.code.clone();
        let expires_at = grant.expires_at;
        tokio::spawn(async move {
            crate::p2p::publish_pairing_code(&state, &code, expires_at).await;
        });
    }
    let response = PairingCodeResponse {
        qr_svg: qr_svg(&grant.qr_payload),
        code: grant.code,
        expires_at: grant.expires_at,
        qr_payload: grant.qr_payload,
        public_url: crate::relay::ready_public_url(&state).await,
    };
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(response, req.0)),
    ))
}

pub async fn pair(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<PairDeviceRequest>,
) -> Result<(StatusCode, Json<Data<PairDeviceResponse>>), HttpError> {
    let paired = state
        .devices
        .pair(&body.code, &body.name, &body.platform)
        .map_err(|error| from_app(error, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            PairDeviceResponse {
                device_id: paired.device_id,
                token: paired.token,
                https_url: paired.https_url,
                ca_fingerprint: paired.ca_fingerprint,
            },
            req.0,
        )),
    ))
}

pub async fn list(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Result<Json<List<DeviceResponse>>, HttpError> {
    let devices = state
        .devices
        .list()
        .map_err(|error| from_app(error, &req.0))?;
    let items = devices
        .devices
        .into_iter()
        .map(DeviceResponse::from)
        .collect();
    Ok(Json(List::new(items, None).with_request_id(req.0)))
}

pub async fn revoke(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<DeviceId>,
    req: ReqId,
) -> Result<Json<Data<DeviceResponse>>, HttpError> {
    let device = state
        .devices
        .revoke(id)
        .map_err(|error| from_app(error, &req.0))?;
    Ok(Json(Data::with_request_id(
        DeviceResponse::from(device),
        req.0,
    )))
}

/// 二维码内容用同一套深色配色渲染成 SVG；前端转 data URL 显示。
fn qr_svg(text: &str) -> String {
    match qrcode::QrCode::new(text.as_bytes()) {
        Ok(code) => code
            .render::<qrcode::render::svg::Color>()
            .min_dimensions(240, 240)
            .dark_color(qrcode::render::svg::Color("#0f1117"))
            .light_color(qrcode::render::svg::Color("#ffffff"))
            .build(),
        // 内容理论上总能编码；失败时返回空串，接口其它字段仍然可用。
        Err(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_svg_contains_vector_markup() {
        let svg = qr_svg("https://192.168.1.8:8443/pair?code=123456&fp=abc");
        assert!(svg.contains("<svg"));
        assert!(svg.contains("</svg>"));
    }
}
