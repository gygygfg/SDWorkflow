import { api, type Data, type List, queryString } from "./client";
import type {
	ResourceScope,
	StyleAssetPack,
	StyleAssets,
	StyleCard,
	StyleCardInput,
} from "./types";

export function stylesQueryKey(
	projectId?: string | null,
	scope?: ResourceScope,
) {
	return ["styles", scope ?? "all", projectId ?? null] as const;
}

export const stylesApi = {
	list: (projectId?: string | null, scope?: ResourceScope) =>
		api.get<List<StyleCard>>(
			`/api/v1/styles${queryString({
				project_id: projectId ?? undefined,
				scope,
			})}`,
		),
	create: (body: {
		scope?: ResourceScope;
		project_id?: string | null;
		card: StyleCardInput;
	}) => api.post<Data<StyleCard>>("/api/v1/styles", body),
	update: (id: string, card: StyleCardInput) =>
		api.put<Data<StyleCard>>(`/api/v1/styles/${encodeURIComponent(id)}`, card),
	remove: (id: string) =>
		api.delete<void>(`/api/v1/styles/${encodeURIComponent(id)}`),
	copy: (id: string, body: { project_id: string; name?: string }) =>
		api.post<Data<StyleCard>>(
			`/api/v1/styles/${encodeURIComponent(id)}/copy`,
			body,
		),
	assets: () => api.get<Data<StyleAssets>>("/api/v1/style-assets"),
	installAsset: (id: string) =>
		api.post<Data<StyleAssetPack>>(
			`/api/v1/style-assets/${encodeURIComponent(id)}/install`,
			{},
		),
	frameUrl: (id: string) => `/api/v1/styles/${encodeURIComponent(id)}/frame`,
};
