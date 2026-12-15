use std::sync::Arc;

use axum::extract::State;
use axum::Json;

use sdw_contract::dto::{ModelItemResponse, ModelsResponse};
use sdw_contract::envelope::Data;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::ReqId;
use crate::state::AppState;

/// 本地模型清单（只读）：只按文件体积和已记录的校验结果判断，不触发下载/重算大文件哈希。
pub async fn list(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Result<Json<Data<ModelsResponse>>, HttpError> {
    let items = state.models.list(None).map_err(|e| from_app(e, &req.0))?;
    let items = items
        .into_iter()
        .map(|item| ModelItemResponse {
            id: item.id,
            title: item.title,
            size_bytes: item.size_bytes,
            target: item.target,
            installed: item.installed,
            verified: item.verified,
            sha256: item.sha256,
        })
        .collect();
    Ok(Json(Data::with_request_id(
        ModelsResponse {
            root: state.models.root().to_string_lossy().into_owned(),
            items,
        },
        req.0,
    )))
}
