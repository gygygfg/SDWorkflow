import { api, type Data, type List, queryString } from "./client";
import type { CharacterCard, CharacterInput, ResourceScope } from "./types";

export function charactersQueryKey(
	projectId?: string | null,
	scope?: ResourceScope,
) {
	return [
		"characters",
		"library",
		scope ?? "all",
		scope === "global" ? null : (projectId ?? null),
	] as const;
}

export const charactersApi = {
	list: (projectId: string) =>
		api.get<List<CharacterCard>>(
			`/api/v1/projects/${encodeURIComponent(projectId)}/characters`,
		),
	listLibrary: (params: {
		scope?: ResourceScope;
		project_id?: string | null;
	}) =>
		api.get<List<CharacterCard>>(`/api/v1/characters${queryString(params)}`),
	create: (projectId: string, input: CharacterInput) =>
		api.post<Data<CharacterCard>>(
			`/api/v1/projects/${encodeURIComponent(projectId)}/characters`,
			input,
		),
	createLibrary: (body: {
		scope?: ResourceScope;
		project_id?: string | null;
		card: CharacterInput;
	}) => api.post<Data<CharacterCard>>("/api/v1/characters", body),
	copy: (id: string, body: { project_id: string; name?: string }) =>
		api.post<Data<CharacterCard>>(
			`/api/v1/characters/${encodeURIComponent(id)}/copy`,
			body,
		),
	update: (id: string, input: CharacterInput) =>
		api.put<Data<CharacterCard>>(
			`/api/v1/characters/${encodeURIComponent(id)}`,
			input,
		),
	remove: (id: string) =>
		api.delete<void>(`/api/v1/characters/${encodeURIComponent(id)}`),
	thumbnailUrl: (id: string) =>
		`/api/v1/characters/${encodeURIComponent(id)}/thumbnail`,
};
