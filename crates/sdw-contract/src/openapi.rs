//! OpenAPI 文档：由 utoipa 生成 components，路径来自 `routes::inventory()`。
//!
//! 路由级 request/response schema 后续可以逐个补；当前保证：
//! - 所有 DTO/枚举都在 components.schemas；
//! - 所有 `/api/v1` 路由都出现在 paths；
//! - `:id` 这类参数转换成 OpenAPI 的 `{id}`。

use serde_json::{json, Map, Value};
use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(components(schemas(
    crate::dto::HealthResponse,
    crate::dto::ProviderStatus,
    crate::dto::ModelsResponse,
    crate::dto::ModelItemResponse,
    crate::dto::InstallModelRequest,
    crate::dto::InstallModelResponse,
    crate::dto::ProviderStatusResponse,
    crate::dto::ProviderDefaultModelResponse,
    crate::dto::ProviderCatalogItem,
    crate::dto::ProviderCatalogResponse,
    crate::dto::DiscoverProviderModelsRequest,
    crate::dto::DiscoveredModelResponse,
    crate::dto::ProviderDiscoveryResponse,
    crate::dto::SyncSnapshotResponse,
    crate::dto::SyncServerInfo,
    crate::dto::SyncCounts,
    crate::dto::SyncJobCounts,
    crate::dto::SyncActiveJob,
    crate::dto::CreateProjectRequest,
    crate::dto::UpdateProjectRequest,
    crate::dto::ProjectResponse,
    crate::dto::CreateEpisodeRequest,
    crate::dto::UpdateEpisodeRequest,
    crate::dto::EpisodeResponse,
    sdw_domain::project::ProjectCreative,
    crate::dto::UploadAssetQuery,
    crate::dto::SearchAssetsQuery,
    crate::dto::PurgeAssetRequest,
    crate::dto::ThumbQuery,
    crate::dto::AssetLabelResponse,
    crate::dto::AssetResponse,
    crate::dto::VideoMotionHintResponse,
    crate::dto::VideoShotEvidenceResponse,
    crate::dto::VideoShotResponse,
    crate::dto::VideoShotsResponse,
    crate::dto::SourceScoreResponse,
    crate::dto::SourceSiteResponse,
    crate::dto::SourcesResponse,
    crate::dto::BlockoutSaveRequest,
    crate::dto::BlockoutResponse,
    crate::dto::BlockoutFrameQuery,
    crate::dto::BlockoutVideoRequest,
    crate::dto::BlockoutVideoResponse,
    crate::dto::CharacterCardResponse,
    crate::dto::CharacterInput,
    crate::dto::CreateCharacterRequest,
    crate::dto::ListCharactersQuery,
    crate::dto::CopyResourceRequest,
    crate::dto::ListResourcesQuery,
    crate::dto::EffectTemplateResponse,
    crate::dto::EffectTemplateInput,
    crate::dto::CreateEffectTemplateRequest,
    crate::dto::StylePaletteResponse,
    crate::dto::StyleSourceResponse,
    crate::dto::StyleFontsResponse,
    crate::dto::StyleMotionResponse,
    crate::dto::StyleCardResponse,
    crate::dto::StyleCardInput,
    crate::dto::CreateStyleCardRequest,
    crate::dto::StyleAssetPackResponse,
    crate::dto::StyleAssetsResponse,
    crate::dto::BlockoutScene,
    crate::dto::BlockoutObject,
    crate::dto::BlockoutLight,
    crate::dto::BlockoutCamera,
    crate::dto::BlockoutShape,
    crate::dto::BlockoutAnimation,
    crate::dto::BlockoutCameraKey,
    crate::dto::SourceSearchRequest,
    crate::dto::SourceSearchHitResponse,
    crate::dto::SourceSearchSiteResponse,
    crate::dto::SourceSearchResponse,
    crate::dto::SourceImportRequest,
    crate::dto::SourceImportResponse,
    crate::dto::PlatformAccountResponse,
    crate::dto::PlatformResponse,
    crate::dto::PlatformsResponse,
    crate::dto::PlatformLoginRequest,
    crate::dto::LoginStartResponse,
    crate::dto::LoginStatusResponse,
    crate::dto::PublishRequest,
    crate::dto::PublishRecordResponse,
    crate::dto::PublishStartResponse,
    crate::dto::PlatformWorkResponse,
    crate::dto::PlatformWorksResponse,
    crate::dto::PlatformSyncResponse,
    sdw_domain::platform::AccountStatus,
    sdw_domain::platform::LoginStatus,
    sdw_domain::platform::PublishStatus,
    sdw_domain::platform::WorkMetrics,
    crate::dto::CreateJobRequest,
    crate::dto::ListJobsQuery,
    crate::dto::DeleteJobQuery,
    crate::dto::BatchCancelJobsRequest,
    crate::dto::BatchCancelJobItemResponse,
    crate::dto::BatchCancelJobsResponse,
    crate::dto::JobResponse,
    crate::dto::CompleteJobRequest,
    crate::dto::FailJobRequest,
    crate::dto::RetryJobRequest,
    crate::dto::ConfigQuery,
    crate::dto::SetConfigRequest,
    crate::dto::ConfigResponse,
    crate::dto::ConfigVersionResponse,
    crate::dto::ResolvedConfigResponse,
    crate::dto::TimelineResponse,
    crate::dto::SaveTimelineRequest,
    crate::dto::ApplyAsrRequest,
    crate::dto::BranchResponse,
    crate::dto::BranchAssetsResponse,
    crate::dto::CreateBranchRequest,
    crate::dto::SetCurrentBranchRequest,
    crate::dto::BranchQuery,
    crate::dto::PackResponse,
    crate::dto::PackImportQuery,
    crate::dto::PackImportResponse,
    crate::dto::PackVerifyResponse,
    crate::dto::ExportResponse,
    crate::dto::ExportIssueResponse,
    crate::dto::ExportUnreviewedResponse,
    crate::dto::ExportTimelineSummaryResponse,
    crate::dto::ExportCheckResponse,
    crate::dto::BatchExportRequest,
    crate::dto::BatchExportItemResponse,
    crate::dto::BatchExportResponse,
    crate::dto::JianYingExportResponse,
    crate::dto::CompilePromptRequest,
    crate::dto::RefinePromptRequest,
    crate::dto::PromptSectionResponse,
    crate::dto::PromptPlanResponse,
    crate::dto::PromptRefineRoundResponse,
    crate::dto::PromptRefineResponse,
    crate::dto::ReviewRequest,
    crate::dto::BatchReviewRequest,
    crate::dto::BatchReviewItemResponse,
    crate::dto::BatchReviewResponse,
    crate::dto::ReviewSummaryResponse,
    crate::dto::ReviewNoteResponse,
    crate::dto::CreateAgentSessionRequest,
    crate::dto::UpdateAgentSessionRequest,
    crate::dto::ListAgentSessionsQuery,
    crate::dto::ListAgentMessagesQuery,
    crate::dto::AgentSessionResponse,
    crate::dto::AgentToolCallResponse,
    crate::dto::AgentMessageResponse,
    crate::dto::AgentChatRequest,
    crate::dto::AgentSessionDetailResponse,
    crate::dto::AgentChatResponse,
    crate::dto::AgentExecuteRequest,
    crate::dto::AgentExecuteResponse,
    crate::dto::AgentToolResponse,
    crate::dto::ToolAskResponse,
    crate::dto::ToolDecisionRequest,
    crate::dto::ToolDecisionResponse,
    crate::dto::AgentUserAskOptionResponse,
    crate::dto::AgentUserAskResponse,
    crate::dto::AgentUserAskAnswerRequest,
    crate::dto::AgentUserAskAnswerResponse,
    crate::dto::AgentCancelResponse,
    sdw_domain::agent::ToolDecision,
    crate::dto::CostItemResponse,
    crate::dto::CostAskResponse,
    crate::dto::CostDecisionRequest,
    crate::dto::CostDecisionResponse,
    crate::dto::BudgetStatusResponse,
    crate::dto::UsageQuery,
    crate::dto::UsageRowResponse,
    crate::dto::UsageSummaryResponse,
    crate::dto::CreateBillRequest,
    crate::dto::CostBillResponse,
    crate::dto::BillsQuery,
    crate::dto::BillReconcileRowResponse,
    crate::dto::BillReconcileResponse,
    crate::dto::CreateWorkflowRequest,
    crate::dto::CreateLibraryWorkflowRequest,
    crate::dto::ListWorkflowsQuery,
    crate::dto::WorkflowExportBundle,
    crate::dto::WorkflowExportSource,
    crate::dto::WorkflowImportItem,
    crate::dto::WorkflowImportRequest,
    crate::dto::WorkflowImportSkipResponse,
    crate::dto::WorkflowImportResponse,
    crate::dto::ComfyWorkflowSummaryResponse,
    crate::dto::ComfyWorkflowListResponse,
    crate::dto::ComfyWorkflowResponse,
    crate::dto::UpdateWorkflowRequest,
    crate::dto::WorkflowResponse,
    crate::dto::StartWorkflowRunRequest,
    crate::dto::WorkflowRunResponse,
    sdw_domain::workflow::WorkflowDoc,
    sdw_domain::workflow::WorkflowNode,
    sdw_domain::workflow::NodePosition,
    sdw_domain::workflow::LoopSpec,
    sdw_domain::workflow::DiscussionSpec,
    sdw_domain::workflow::WorkflowRunState,
    crate::dto::AdobeOpenResponse,
    crate::dto::AdobeLayerResponse,
    crate::dto::AdobeBitmapResponse,
    crate::dto::AdobeClipResponse,
    crate::dto::AdobeSequenceResponse,
    crate::dto::AdobeSavePsdRequest,
    crate::dto::AdobeSavePsdLayer,
    crate::dto::AdobeExportRequest,
    crate::dto::AdobeExportResponse,
    crate::dto::AdobeImportRequest,
    crate::dto::AdobeImportResponse,
    crate::dto::UpdateStatusResponse,
    crate::dto::UpdateMobilePackageResponse,
    crate::dto::UpdateApplyResponse,
    crate::dto::DiagnosticsCounts,
    crate::dto::DiagnosticsCheck,
    crate::dto::DiagnosticsResponse,
    crate::dto::DiagnosticsLogCounts,
    crate::dto::DiagnosticsLogEntry,
    crate::dto::DiagnosticsLogsQuery,
    crate::dto::DiagnosticsLogsResponse,
    crate::dto::LogUploadRequest,
    crate::dto::LogUploadResponse,
    crate::dto::LogUploadSettingsResponse,
    crate::dto::UpdateLogUploadSettingsRequest,
    crate::dto::PairingCodeResponse,
    crate::dto::PairDeviceRequest,
    crate::dto::PairDeviceResponse,
    crate::dto::DeviceResponse,
    crate::dto::P2pStatusResponse,
    crate::dto::P2pInfoResponse,
    crate::dto::RelayStatusResponse,
    sdw_domain::cost::CostConfidence,
    sdw_domain::cost::CostDecision,
    sdw_domain::agent::AgentRole,
    sdw_domain::project::ProjectStatus,
    sdw_domain::episode::EpisodeStatus,
    sdw_domain::asset::AssetKind,
    sdw_domain::asset::MediaState,
    sdw_domain::asset::ReviewState,
    sdw_domain::asset::Quality,
    sdw_domain::job::JobKind,
    sdw_domain::job::JobState,
    sdw_domain::config::ConfigScope,
    sdw_domain::library::ResourceScope,
    sdw_domain::library::ResourceKind,
    sdw_domain::review::ReviewAction,
    sdw_domain::prompt::PromptProvider,
    sdw_domain::prompt::PromptLanguage,
    sdw_domain::prompt::PromptCharacter,
    sdw_domain::prompt::PromptReference,
    sdw_domain::prompt::PromptDialogue,
    sdw_domain::prompt::PromptSectionKey,
    sdw_domain::timeline::TrackKind,
    sdw_domain::timeline::TransitionKind,
    sdw_domain::timeline::Transition,
    sdw_domain::timeline::TimelineClip,
    sdw_domain::timeline::TimelineTrack,
    sdw_domain::timeline::TimelineDoc
)))]
struct Api;

pub fn document() -> Value {
    let mut value = serde_json::to_value(Api::openapi()).unwrap_or_else(|_| json!({}));
    value["paths"] = paths_document();
    value
}

fn paths_document() -> Value {
    let mut paths = Map::new();
    for route in crate::routes::inventory() {
        let path = normalize_path(route.path);
        let method = route.method.to_ascii_lowercase();
        let operation = json!({
            "tags": [route.feature],
            "operationId": operation_id(route.method, route.path),
            "summary": format!("{} {}", route.method, route.path),
            "responses": {
                "200": { "description": "OK" },
                "400": { "description": "Bad Request" },
                "401": { "description": "Unauthorized" },
                "404": { "description": "Not Found" },
                "409": { "description": "Conflict" },
                "422": { "description": "Unprocessable Entity" },
                "500": { "description": "Internal Server Error" }
            }
        });
        let item = paths
            .entry(path)
            .or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(item) = item {
            item.insert(method, operation);
        }
    }
    Value::Object(paths)
}

fn normalize_path(path: &str) -> String {
    path.split('/')
        .map(|segment| {
            segment
                .strip_prefix(':')
                .map(|name| format!("{{{name}}}"))
                .unwrap_or_else(|| segment.to_string())
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn operation_id(method: &str, path: &str) -> String {
    let suffix: String = path
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    format!(
        "{}_{}",
        method.to_ascii_lowercase(),
        suffix.trim_matches('_')
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_has_all_contract_paths_and_schemas() {
        let doc = document();
        let paths = doc["paths"].as_object().unwrap();
        for route in crate::routes::inventory() {
            let path = normalize_path(route.path);
            let method = route.method.to_ascii_lowercase();
            assert!(
                paths
                    .get(&path)
                    .and_then(|item| item.get(&method))
                    .is_some(),
                "missing path {} {}",
                route.method,
                route.path
            );
        }
        let schemas = doc["components"]["schemas"].as_object().unwrap();
        assert!(schemas.contains_key("ProjectResponse"));
        assert!(schemas.contains_key("TimelineDoc"));
        assert!(schemas.contains_key("PromptPlanResponse"));
    }

    #[test]
    fn path_params_are_openapi_style() {
        assert_eq!(
            normalize_path("/api/v1/projects/:id/assets"),
            "/api/v1/projects/{id}/assets"
        );
    }
}
