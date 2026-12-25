/**
 * 这里只做别名：真实类型由 `npm run gen:api` 从 Rust DTO 生成。
 * 手写字段会在这里被生成的组件类型覆盖，避免前后端漂移。
 */
import type { components } from "./generated/openapi";

type Schemas = components["schemas"];

export type Health = Schemas["HealthResponse"];
export type SyncSnapshot = Schemas["SyncSnapshotResponse"];
export type ProviderStatus = Schemas["ProviderStatus"];
export type ProviderStatusResponse = Schemas["ProviderStatusResponse"];
export type ProviderDefaultModel = Schemas["ProviderDefaultModelResponse"];
export type ProviderCatalogItem = Schemas["ProviderCatalogItem"];
export type ProviderCatalogResponse = Schemas["ProviderCatalogResponse"];
export type DiscoveredModel = Schemas["DiscoveredModelResponse"];
export type ProviderDiscovery = Schemas["ProviderDiscoveryResponse"];
export type LocalModelsResponse = Schemas["ModelsResponse"];
export type LocalModelItem = Schemas["ModelItemResponse"];
export type LocalModelInstall = Schemas["InstallModelResponse"];

export type ProjectStatus = Schemas["ProjectStatus"];
export type Project = Schemas["ProjectResponse"];
export type ProjectCreative = Schemas["ProjectCreative"];
export type Episode = Schemas["EpisodeResponse"];
export type EpisodeStatus = Schemas["EpisodeStatus"];

export type AssetKind = Schemas["AssetKind"];
export type MediaState = Schemas["MediaState"];
export type ReviewState = Schemas["ReviewState"];
export type Quality = Schemas["Quality"];
export type Asset = Schemas["AssetResponse"];
export type AssetLabel = Schemas["AssetLabelResponse"];
export type VideoShots = Schemas["VideoShotsResponse"];
export type SourcesResponse = Schemas["SourcesResponse"];
export type SourceSite = Schemas["SourceSiteResponse"];
export type SourceSearchResponse = Schemas["SourceSearchResponse"];
export type SourceSearchHit = Schemas["SourceSearchHitResponse"];
export type SourceSearchSite = Schemas["SourceSearchSiteResponse"];
export type SourceImportResponse = Schemas["SourceImportResponse"];
export type BlockoutResponse = Schemas["BlockoutResponse"];
export type BlockoutVideoResponse = Schemas["BlockoutVideoResponse"];
export type ExportCheck = Schemas["ExportCheckResponse"];
export type Branch = Schemas["BranchResponse"];
export type BranchAssets = Schemas["BranchAssetsResponse"];
export type BatchExport = Schemas["BatchExportResponse"];
export type BatchExportItem = Schemas["BatchExportItemResponse"];
export type ResourceScope = Schemas["ResourceScope"];
export type CharacterCard = Schemas["CharacterCardResponse"];
export type CharacterInput = Schemas["CharacterInput"];
export type StyleCard = Schemas["StyleCardResponse"];
export type StyleCardInput = Schemas["StyleCardInput"];
export type EffectTemplate = Omit<
	Schemas["EffectTemplateResponse"],
	"params"
> & {
	params: unknown;
};
export type EffectTemplateInput = Omit<
	Schemas["EffectTemplateInput"],
	"params"
> & {
	params?: unknown;
};
export type CopyResourceRequest = Schemas["CopyResourceRequest"];
export type StyleAssetPack = Schemas["StyleAssetPackResponse"];
export type StyleAssets = Schemas["StyleAssetsResponse"];
export type BatchCancelJobs = Schemas["BatchCancelJobsResponse"];
export type BlockoutScene = Schemas["BlockoutScene"];
export type BlockoutObject = Schemas["BlockoutObject"];
export type ClipTransform = Schemas["ClipTransform"];
export type EffectKind = Schemas["EffectKind"];
export type ClipEffect = Omit<Schemas["ClipEffect"], "params"> & {
	params?: unknown;
};

export type JobKind = Schemas["JobKind"];
export type JobState = Schemas["JobState"];
export type UsageSummary = Schemas["UsageSummaryResponse"];
export type UsageRow = Schemas["UsageRowResponse"];
export type CostBill = Schemas["CostBillResponse"];
export type BillReconcile = Schemas["BillReconcileResponse"];
export type Job = Omit<Schemas["JobResponse"], "input" | "output"> & {
	input: unknown;
	output: unknown;
};

export type ConfigScope = Schemas["ConfigScope"];
export type Device = Schemas["DeviceResponse"];
export type PairingCode = Schemas["PairingCodeResponse"];
export type PairDevice = Schemas["PairDeviceResponse"];
export type P2pStatus = Schemas["P2pStatusResponse"];
export type RelayStatus = Schemas["RelayStatusResponse"];
export type ConfigItem = Omit<Schemas["ConfigResponse"], "value"> & {
	value: unknown;
};
export type ConfigVersion = Omit<Schemas["ConfigVersionResponse"], "value"> & {
	value: unknown;
};
export type ResolvedConfig = Schemas["ResolvedConfigResponse"];

export type TrackKind = Schemas["TrackKind"];
export type TransitionKind = Schemas["TransitionKind"];
export type TimelineClip = Omit<
	Schemas["TimelineClip"],
	"asset_id" | "label" | "effect"
> & {
	asset_id: string | null;
	label: string;
	effect?: ClipEffect | null;
};
export type TimelineTrack = Omit<Schemas["TimelineTrack"], "clips"> & {
	clips: TimelineClip[];
};
export type TimelineDoc = Omit<Schemas["TimelineDoc"], "tracks"> & {
	tracks: TimelineTrack[];
};
export type TimelineResponse = Omit<Schemas["TimelineResponse"], "doc"> & {
	doc: TimelineDoc;
};

export type Pack = Schemas["PackResponse"];
export type PackImport = Schemas["PackImportResponse"];
export type PackVerify = Schemas["PackVerifyResponse"];
export type BatchReview = Schemas["BatchReviewResponse"];
export type ReviewSummary = Schemas["ReviewSummaryResponse"];
export type Export = Schemas["ExportResponse"];
export type JianYingExport = Schemas["JianYingExportResponse"];

export type AgentRole = Schemas["AgentRole"];
export type AgentToolCall = Schemas["AgentToolCallResponse"];
export type AgentMessage = Schemas["AgentMessageResponse"];
export type AgentSession = Schemas["AgentSessionResponse"];
export type AgentSessionDetail = Schemas["AgentSessionDetailResponse"];
export type AgentChatResponse = Schemas["AgentChatResponse"];
export type AgentExecuteResponse = Schemas["AgentExecuteResponse"];
export type AgentTool = Schemas["AgentToolResponse"];
export type ToolAsk = Schemas["ToolAskResponse"];
export type ToolDecision = Schemas["ToolDecision"];
export type ToolDecisionResponse = Schemas["ToolDecisionResponse"];
export type AgentUserAsk = Schemas["AgentUserAskResponse"];
export type AgentUserAskOption = Schemas["AgentUserAskOptionResponse"];
export type AgentUserAskAnswerResponse = Schemas["AgentUserAskAnswerResponse"];

export type CostConfidence = Schemas["CostConfidence"];
export type CostDecision = Schemas["CostDecision"];
export type CostItem = Schemas["CostItemResponse"];
export type CostAsk = Schemas["CostAskResponse"];
export type CostDecisionResponse = Schemas["CostDecisionResponse"];
export type BudgetStatus = Schemas["BudgetStatusResponse"];

export type Workflow = Schemas["WorkflowResponse"];
export type WorkflowRun = Schemas["WorkflowRunResponse"];
export type WorkflowImport = Schemas["WorkflowImportResponse"];
export type WorkflowRunState = Schemas["WorkflowRunState"];

export type ReviewAction = Schemas["ReviewAction"];
export type ReviewNote = Schemas["ReviewNoteResponse"];

export type PromptProvider = Schemas["PromptProvider"];
export type PromptLanguage = Schemas["PromptLanguage"];
export type PromptCharacter = Schemas["PromptCharacter"];
export type PromptDialogue = Schemas["PromptDialogue"];
export type CompilePromptRequest = Schemas["CompilePromptRequest"];
export type PromptSection = Schemas["PromptSectionResponse"];
export type PromptPlan = Schemas["PromptPlanResponse"];
export type PromptRefine = Schemas["PromptRefineResponse"];
export type PromptRefineRound = Schemas["PromptRefineRoundResponse"];

export type UpdateStatus = Schemas["UpdateStatusResponse"];
export type UpdateApply = Schemas["UpdateApplyResponse"];

export type DiagnosticsCounts = Schemas["DiagnosticsCounts"];
export type DiagnosticsCheck = Schemas["DiagnosticsCheck"];
export type Diagnostics = Schemas["DiagnosticsResponse"];
export type DiagnosticsLogEntry = Schemas["DiagnosticsLogEntry"];
export type DiagnosticsLogs = Schemas["DiagnosticsLogsResponse"];
export type LogUploadResponse = Schemas["LogUploadResponse"];
export type LogUploadSettings = Schemas["LogUploadSettingsResponse"];
export type UpdateLogUploadSettingsRequest =
	Schemas["UpdateLogUploadSettingsRequest"];

export type Platform = Schemas["PlatformResponse"];
export type PlatformAccount = Schemas["PlatformAccountResponse"];
export type PlatformsResponse = Schemas["PlatformsResponse"];
export type PlatformLoginStart = Schemas["LoginStartResponse"];
export type PlatformLoginStatus = Schemas["LoginStatusResponse"];
export type PlatformPublishRecord = Schemas["PublishRecordResponse"];
export type PlatformPublishStart = Schemas["PublishStartResponse"];
export type PlatformWork = Schemas["PlatformWorkResponse"];
export type PlatformWorks = Schemas["PlatformWorksResponse"];
export type PlatformSync = Schemas["PlatformSyncResponse"];
