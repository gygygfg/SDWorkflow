import { api, type Data, type List, queryString } from "./client";
import type {
	Asset,
	AssetLabel,
	BatchReview,
	Project,
	ProjectCreative,
	ProjectStatus,
	ReviewAction,
	ReviewNote,
	ReviewSummary,
	VideoShots,
} from "./types";

export const projectsApi = {
	list: (limit = 50, cursor?: string) =>
		api.get<List<Project>>(`/api/v1/projects${queryString({ limit, cursor })}`),
	get: (id: string) =>
		api.get<Data<Project>>(`/api/v1/projects/${encodeURIComponent(id)}`),
	create: (input: {
		name: string;
		root_path?: string;
		creative?: ProjectCreative;
	}) => api.post<Data<Project>>("/api/v1/projects", input),
	update: (
		id: string,
		input: {
			name?: string;
			status?: ProjectStatus;
			creative?: ProjectCreative;
		},
	) =>
		api.patch<Data<Project>>(
			`/api/v1/projects/${encodeURIComponent(id)}`,
			input,
		),
	remove: (id: string) =>
		api.delete(`/api/v1/projects/${encodeURIComponent(id)}`),
	assets: (id: string, limit = 50, cursor?: string) =>
		api.get<List<Asset>>(
			`/api/v1/projects/${encodeURIComponent(id)}/assets${queryString({ limit, cursor })}`,
		),
	uploadAsset: (id: string, file: File, manual = true) =>
		api.postBytes<Data<Asset>>(
			`/api/v1/projects/${encodeURIComponent(id)}/assets`,
			file,
			file.name,
			{ manual: manual ? undefined : "false" },
		),
};

export const assetsApi = {
	get: (id: string) =>
		api.get<Data<Asset>>(`/api/v1/assets/${encodeURIComponent(id)}`),
	versions: (id: string) =>
		api.get<List<Asset>>(
			`/api/v1/assets/${encodeURIComponent(id)}/versions`,
		),
	labels: (id: string) =>
		api.get<List<AssetLabel>>(
			`/api/v1/assets/${encodeURIComponent(id)}/labels`,
		),
	review: (
		id: string,
		action: ReviewAction,
		note = "",
		parameters?: Record<string, unknown>,
	) =>
		api.post<Data<Asset>>(`/api/v1/assets/${encodeURIComponent(id)}/review`, {
			action,
			note,
			...(parameters && Object.keys(parameters).length > 0
				? { parameters }
				: {}),
		}),
	reviews: (id: string) =>
		api.get<List<ReviewNote>>(
			`/api/v1/assets/${encodeURIComponent(id)}/reviews`,
		),
	search: (
		projectId: string,
		params: {
			q?: string;
			kind?: string;
			reviewState?: string;
			quality?: string;
			mediaState?: string;
			trashed?: boolean;
			limit?: number;
			cursor?: string;
		} = {},
	) =>
		api.get<List<Asset>>(
			`/api/v1/projects/${encodeURIComponent(projectId)}/assets/search${queryString(
				{
					q: params.q,
					kind: params.kind,
					review_state: params.reviewState,
					quality: params.quality,
					media_state: params.mediaState,
					trashed:
						params.trashed === undefined ? undefined : String(params.trashed),
					limit: params.limit,
					cursor: params.cursor,
				},
			)}`,
		),
	trash: (id: string) =>
		api.post<Data<Asset>>(`/api/v1/assets/${encodeURIComponent(id)}/trash`, {}),
	restore: (id: string) =>
		api.post<Data<Asset>>(
			`/api/v1/assets/${encodeURIComponent(id)}/restore`,
			{},
		),
	purge: (id: string) =>
		api.post(`/api/v1/assets/${encodeURIComponent(id)}/purge`, {
			confirm: true,
		}),
	batchReview: (input: {
		assetIds: string[];
		action: ReviewAction;
		note?: string;
		parameters?: Record<string, unknown>;
		projectId?: string;
	}) =>
		api.post<Data<BatchReview>>("/api/v1/assets/review", {
			asset_ids: input.assetIds,
			action: input.action,
			note: input.note ?? "",
			...(input.parameters && Object.keys(input.parameters).length > 0
				? { parameters: input.parameters }
				: {}),
			project_id: input.projectId,
		}),
	reviewSummary: (projectId: string) =>
		api.get<Data<ReviewSummary>>(
			`/api/v1/projects/${encodeURIComponent(projectId)}/review-summary`,
		),
	shots: (id: string) =>
		api.post<Data<VideoShots>>(
			`/api/v1/assets/${encodeURIComponent(id)}/shots`,
		),
	text: (id: string, limit = 4000) =>
		api.getText(`/api/v1/assets/${encodeURIComponent(id)}/file`, limit),
};
