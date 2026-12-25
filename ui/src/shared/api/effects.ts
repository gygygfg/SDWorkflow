import { api, type Data, type List, queryString } from "./client";
import type {
	EffectTemplate,
	EffectTemplateInput,
	ResourceScope,
} from "./types";

export function effectsQueryKey(
	projectId?: string | null,
	scope?: ResourceScope,
) {
	return [
		"effects",
		"library",
		scope ?? "all",
		scope === "global" ? null : (projectId ?? null),
	] as const;
}

export const effectsApi = {
	list: (params: { scope?: ResourceScope; project_id?: string | null } = {}) =>
		api.get<List<EffectTemplate>>(`/api/v1/effects${queryString(params)}`),
	create: (body: {
		scope?: ResourceScope;
		project_id?: string | null;
		card: EffectTemplateInput;
	}) => api.post<Data<EffectTemplate>>("/api/v1/effects", body),
	update: (id: string, card: EffectTemplateInput) =>
		api.put<Data<EffectTemplate>>(
			`/api/v1/effects/${encodeURIComponent(id)}`,
			card,
		),
	remove: (id: string) =>
		api.delete<void>(`/api/v1/effects/${encodeURIComponent(id)}`),
	copy: (id: string, body: { project_id: string; name?: string }) =>
		api.post<Data<EffectTemplate>>(
			`/api/v1/effects/${encodeURIComponent(id)}/copy`,
			body,
		),
};
