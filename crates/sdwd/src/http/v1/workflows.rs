use std::sync::Arc;

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;

use sdw_app::workflow::ImportedWorkflow;
use sdw_contract::dto::{
    CopyResourceRequest, CreateLibraryWorkflowRequest, CreateWorkflowRequest, ListWorkflowsQuery,
    StartWorkflowRunRequest, UpdateWorkflowRequest, WorkflowExportBundle, WorkflowExportSource,
    WorkflowImportRequest, WorkflowImportResponse, WorkflowImportSkipResponse, WorkflowResponse,
    WorkflowRunResponse,
};
use sdw_contract::envelope::{Data, List};
use sdw_contract::pagination::PageQuery;
use sdw_domain::ids::{ProjectId, WorkflowId, WorkflowRunId};

use crate::http::error::{from_app, HttpError};
use crate::http::extractors::{ApiJson, ApiQuery, IdPath, ReqId};
use crate::state::AppState;

/// `.sdwflow.json` 包格式版本。
const WORKFLOW_BUNDLE_VERSION: u64 = 1;

pub async fn create(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<CreateWorkflowRequest>,
) -> Result<(StatusCode, Json<Data<WorkflowResponse>>), HttpError> {
    let workflow = state
        .workflows
        .create(sdw_app::workflow::NewWorkflow {
            project_id,
            name: body.name,
            doc: body.doc,
        })
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            WorkflowResponse::from(workflow),
            req.0,
        )),
    ))
}

pub async fn create_library(
    State(state): State<Arc<AppState>>,
    req: ReqId,
    ApiJson(body): ApiJson<CreateLibraryWorkflowRequest>,
) -> Result<(StatusCode, Json<Data<WorkflowResponse>>), HttpError> {
    let workflow = state
        .workflows
        .create_scoped(sdw_app::workflow::NewScopedWorkflow {
            scope: body.scope,
            project_id: body.project_id,
            name: body.name,
            doc: body.doc,
        })
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            WorkflowResponse::from_with_builtin(workflow, false),
            req.0,
        )),
    ))
}

/// 导出单个工作流为 `.sdwflow.json`，可直接用于导入。
pub async fn export(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<WorkflowId>,
    req: ReqId,
) -> Result<Response, HttpError> {
    let workflow = state.workflows.get(id).map_err(|e| from_app(e, &req.0))?;
    let bundle = WorkflowExportBundle {
        schema_version: WORKFLOW_BUNDLE_VERSION,
        name: workflow.name.clone(),
        doc: workflow.doc.clone(),
        source: WorkflowExportSource {
            workflow_id: workflow.id,
            project_id: workflow.project_id,
            revision: workflow.revision,
            exported_at: sdw_domain::time::now_ms(),
        },
    };
    let bytes =
        serde_json::to_vec_pretty(&bundle).map_err(|e| HttpError::internal(e.to_string()))?;
    let filename = format!("workflow-{}.sdwflow.json", workflow.id);
    let mut response = Response::new(Body::from(bytes));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    Ok(response)
}

/// 导入：支持直接发导出包（name + doc）或 `items` 批量；同名/非法定义记入 skipped。
pub async fn import(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    req: ReqId,
    ApiJson(body): ApiJson<WorkflowImportRequest>,
) -> Result<(StatusCode, Json<Data<WorkflowImportResponse>>), HttpError> {
    if let Some(version) = body.schema_version {
        if version != WORKFLOW_BUNDLE_VERSION {
            return Err(HttpError::validation(format!(
                "不支持的工作流包版本 {version}（只支持 {WORKFLOW_BUNDLE_VERSION}）"
            )));
        }
    }
    let WorkflowImportRequest {
        name,
        doc,
        items,
        source_ref,
        ..
    } = body;
    let mut imported_items: Vec<ImportedWorkflow> = Vec::with_capacity(items.len() + 1);
    if let Some(doc) = doc {
        imported_items.push(ImportedWorkflow {
            name: name.unwrap_or_default(),
            doc,
        });
    }
    imported_items.extend(items.into_iter().map(|item| ImportedWorkflow {
        name: item.name.unwrap_or_default(),
        doc: item.doc,
    }));

    let outcome = state
        .workflows
        .import(project_id, imported_items)
        .map_err(|e| from_app(e, &req.0))?;
    let imported: Vec<WorkflowResponse> = outcome
        .imported
        .into_iter()
        .map(WorkflowResponse::from)
        .collect();
    let status = if imported.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((
        status,
        Json(Data::with_request_id(
            WorkflowImportResponse {
                imported,
                skipped: outcome
                    .skipped
                    .into_iter()
                    .map(|skip| WorkflowImportSkipResponse {
                        index: skip.index,
                        name: skip.name,
                        error: skip.error,
                    })
                    .collect(),
                source_ref,
            },
            req.0,
        )),
    ))
}

pub async fn list(
    State(state): State<Arc<AppState>>,
    IdPath(project_id): IdPath<ProjectId>,
    ApiQuery(query): ApiQuery<PageQuery>,
    req: ReqId,
) -> Result<Json<List<WorkflowResponse>>, HttpError> {
    let page = state
        .workflows
        .list(project_id, query.limit() as usize, query.cursor())
        .map_err(|e| from_app(e, &req.0))?;
    let items = page.items.into_iter().map(WorkflowResponse::from).collect();
    Ok(Json(
        List::new(items, page.next_cursor).with_request_id(req.0),
    ))
}

pub async fn list_library(
    State(state): State<Arc<AppState>>,
    ApiQuery(query): ApiQuery<ListWorkflowsQuery>,
    req: ReqId,
) -> Result<Json<List<WorkflowResponse>>, HttpError> {
    let page_query = query.page();
    let page = state
        .workflows
        .list_library(
            query.scope,
            query.project_id,
            page_query.limit() as usize,
            page_query.cursor(),
        )
        .map_err(|e| from_app(e, &req.0))?;
    let items = page
        .items
        .into_iter()
        .map(|workflow| {
            let builtin = state.workflows.is_builtin(workflow.id);
            WorkflowResponse::from_with_builtin(workflow, builtin)
        })
        .collect();
    Ok(Json(
        List::new(items, page.next_cursor).with_request_id(req.0),
    ))
}

pub async fn get(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<WorkflowId>,
    req: ReqId,
) -> Result<Json<Data<WorkflowResponse>>, HttpError> {
    let workflow = state.workflows.get(id).map_err(|e| from_app(e, &req.0))?;
    let builtin = state.workflows.is_builtin(workflow.id);
    Ok(Json(Data::with_request_id(
        WorkflowResponse::from_with_builtin(workflow, builtin),
        req.0,
    )))
}

pub async fn update(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<WorkflowId>,
    req: ReqId,
    ApiJson(body): ApiJson<UpdateWorkflowRequest>,
) -> Result<Json<Data<WorkflowResponse>>, HttpError> {
    let workflow = state
        .workflows
        .update(id, body.expected_revision, body.name, body.doc)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        WorkflowResponse::from(workflow),
        req.0,
    )))
}

pub async fn copy(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<WorkflowId>,
    req: ReqId,
    ApiJson(body): ApiJson<CopyResourceRequest>,
) -> Result<(StatusCode, Json<Data<WorkflowResponse>>), HttpError> {
    let workflow = state
        .workflows
        .copy_to_project(id, body.project_id, body.name)
        .map_err(|e| from_app(e, &req.0))?;
    Ok((
        StatusCode::CREATED,
        Json(Data::with_request_id(
            WorkflowResponse::from_with_builtin(workflow, false),
            req.0,
        )),
    ))
}

pub async fn delete(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<WorkflowId>,
    req: ReqId,
) -> Result<StatusCode, HttpError> {
    state
        .workflows
        .delete(id)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn start_run(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<WorkflowId>,
    req: ReqId,
    ApiJson(body): ApiJson<StartWorkflowRunRequest>,
) -> Result<(StatusCode, Json<Data<WorkflowRunResponse>>), HttpError> {
    let run = state
        .workflows
        .start_run_in_project(id, body.project_id, body.input())
        .map_err(|e| from_app(e, &req.0))?;
    let service = state.workflows.clone();
    let run_id = run.id;
    tokio::spawn(async move {
        let _ = service.run(run_id).await;
    });
    Ok((
        StatusCode::ACCEPTED,
        Json(Data::with_request_id(WorkflowRunResponse::from(run), req.0)),
    ))
}

pub async fn list_runs(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<WorkflowId>,
    ApiQuery(query): ApiQuery<PageQuery>,
    req: ReqId,
) -> Result<Json<List<WorkflowRunResponse>>, HttpError> {
    let page = state
        .workflows
        .list_runs(id, query.limit() as usize, query.cursor())
        .map_err(|e| from_app(e, &req.0))?;
    let items = page
        .items
        .into_iter()
        .map(WorkflowRunResponse::from)
        .collect();
    Ok(Json(
        List::new(items, page.next_cursor).with_request_id(req.0),
    ))
}

pub async fn cancel_run(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<WorkflowRunId>,
    req: ReqId,
) -> Result<Json<Data<WorkflowRunResponse>>, HttpError> {
    let run = state
        .workflows
        .request_cancel(id)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        WorkflowRunResponse::from(run),
        req.0,
    )))
}

pub async fn retry_run(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<WorkflowRunId>,
    req: ReqId,
) -> Result<(StatusCode, Json<Data<WorkflowRunResponse>>), HttpError> {
    let run = state.workflows.retry(id).map_err(|e| from_app(e, &req.0))?;
    let service = state.workflows.clone();
    let run_id = run.id;
    tokio::spawn(async move {
        let _ = service.run(run_id).await;
    });
    Ok((
        StatusCode::ACCEPTED,
        Json(Data::with_request_id(WorkflowRunResponse::from(run), req.0)),
    ))
}

pub async fn get_run(
    State(state): State<Arc<AppState>>,
    IdPath(id): IdPath<WorkflowRunId>,
    req: ReqId,
) -> Result<Json<Data<WorkflowRunResponse>>, HttpError> {
    let run = state
        .workflows
        .get_run(id)
        .map_err(|e| from_app(e, &req.0))?;
    Ok(Json(Data::with_request_id(
        WorkflowRunResponse::from(run),
        req.0,
    )))
}
