import { api, type Data, type List } from "./client";
import type { Episode, EpisodeStatus } from "./types";

export const episodesApi = {
	list: (projectId: string) =>
		api.get<List<Episode>>(
			`/api/v1/projects/${encodeURIComponent(projectId)}/episodes`,
		),
	create: (
		projectId: string,
		input: {
			number?: number;
			title: string;
			summary: string;
			status: EpisodeStatus;
		},
	) =>
		api.post<Data<Episode>>(
			`/api/v1/projects/${encodeURIComponent(projectId)}/episodes`,
			input,
		),
	update: (
		id: string,
		input: {
			number?: number;
			title?: string;
			summary?: string;
			status?: EpisodeStatus;
		},
	) =>
		api.patch<Data<Episode>>(
			`/api/v1/episodes/${encodeURIComponent(id)}`,
			input,
		),
	remove: (id: string) =>
		api.delete<void>(`/api/v1/episodes/${encodeURIComponent(id)}`),
};
