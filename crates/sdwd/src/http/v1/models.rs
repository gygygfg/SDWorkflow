use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;

use sdw_app::models::{functional_group, InstallRequest};
use sdw_contract::dto::{
    InstallModelRequest, InstallModelResponse, ModelItemResponse, ModelsResponse,
};
use sdw_contract::envelope::Data;

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ReqId};
use crate::state::{AppState, ModelDownloadState};

/// 本地模型清单：合并文件状态、功能分组和当前后台下载进度。
pub async fn list(
    State(state): State<Arc<AppState>>,
    req: ReqId,
) -> Result<Json<Data<ModelsResponse>>, HttpError> {
    let items = state.models.list(None).map_err(|e| from_app(e, &req.0))?;
    let downloads = state
        .model_downloads
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let items = items
        .into_iter()
        .map(|item| {
            let (group_id, group_label) = functional_group(&item.id);
            let download = downloads.get(&item.id);
            let downloading = download.is_some_and(|entry| entry.downloading);
            let error = download.and_then(|entry| entry.error.clone());
            let model_state = if downloading {
                "downloading"
            } else if error.is_some() && !item.installed {
                "failed"
            } else {
                item.state.as_str()
            };
            ModelItemResponse {
                id: item.id,
                title: item.title,
                size_bytes: item.size_bytes,
                installed_bytes: item.installed_bytes,
                target: item.target,
                installed: item.installed,
                verified: item.verified,
                sha256: item.sha256,
                state: model_state.to_string(),
                group_id: group_id.to_string(),
                group_label: group_label.to_string(),
                downloading,
                error,
            }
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

/// 后台安装单个本地模型。接口立即返回 202，进度由后续 `GET /api/v1/models` 合并。
pub async fn install(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<InstallModelRequest>,
) -> Result<(StatusCode, Json<Data<InstallModelResponse>>), HttpError> {
    let id = body.id.trim().to_string();
    if id.is_empty() {
        return Err(HttpError::validation("模型 id 不能为空").with_request_id(req.0));
    }
    let items = state.models.list(None).map_err(|e| from_app(e, &req.0))?;
    let Some(item) = items.into_iter().find(|item| item.id == id) else {
        return Err(HttpError::not_found(format!("未知本地模型：{id}")).with_request_id(req.0));
    };
    if item.installed && item.verified {
        return Ok((
            StatusCode::OK,
            Json(Data::with_request_id(
                InstallModelResponse {
                    id,
                    status: "already_installed".into(),
                    message: "模型已安装并通过校验".into(),
                },
                req.0,
            )),
        ));
    }

    {
        let mut downloads = state
            .model_downloads
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if downloads.get(&id).is_some_and(|entry| entry.downloading) {
            return Ok((
                StatusCode::ACCEPTED,
                Json(Data::with_request_id(
                    InstallModelResponse {
                        id,
                        status: "downloading".into(),
                        message: "该模型正在下载".into(),
                    },
                    req.0,
                )),
            ));
        }
        downloads.insert(
            id.clone(),
            ModelDownloadState {
                downloading: true,
                error: None,
            },
        );
    }

    let models = state.models.clone();
    let downloads = state.model_downloads.clone();
    let install_id = id.clone();
    tokio::spawn(async move {
        let result = models
            .install(InstallRequest {
                ids: vec![install_id.clone()],
                ..InstallRequest::default()
            })
            .await;
        let error = match result {
            Ok(report) if report.ok() => None,
            Ok(report) => Some(
                report
                    .items
                    .first()
                    .map(|item| item.note.clone())
                    .filter(|note| !note.trim().is_empty())
                    .unwrap_or_else(|| "模型下载或校验失败".into()),
            ),
            Err(error) => Some(error.to_string()),
        };
        let mut downloads = downloads
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(error) = error {
            downloads.insert(
                install_id,
                ModelDownloadState {
                    downloading: false,
                    error: Some(error),
                },
            );
        } else {
            downloads.remove(&install_id);
        }
    });

    Ok((
        StatusCode::ACCEPTED,
        Json(Data::with_request_id(
            InstallModelResponse {
                id,
                status: "queued".into(),
                message: "已开始下载，可在本页查看进度".into(),
            },
            req.0,
        )),
    ))
}
