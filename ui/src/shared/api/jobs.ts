import { api, type Data, type List, queryString } from "./client";
import type { BatchCancelJobs, Job, JobKind, TimelineResponse } from "./types";

export const jobsApi = {
	list: (projectId?: string, limit = 50, cursor?: string) =>
		api.get<List<Job>>(
			`/api/v1/jobs${queryString({ project_id: projectId, limit, cursor })}`,
		),
	get: (id: string) =>
		api.get<Data<Job>>(`/api/v1/jobs/${encodeURIComponent(id)}`),
	create: (input: { project_id: string; kind: JobKind; input: unknown }) =>
		api.post<Data<Job>>("/api/v1/jobs", input),
	retry: (id: string, input?: unknown) =>
		api.post<Data<Job>>(`/api/v1/jobs/${encodeURIComponent(id)}/retry`, {
			input,
		}),
	claim: (id: string) =>
		api.post<Data<Job>>(`/api/v1/jobs/${encodeURIComponent(id)}/claim`),
	complete: (id: string, output: unknown) =>
		api.post<Data<Job>>(`/api/v1/jobs/${encodeURIComponent(id)}/complete`, {
			output,
		}),
	fail: (id: string, error: string) =>
		api.post<Data<Job>>(`/api/v1/jobs/${encodeURIComponent(id)}/fail`, {
			error,
		}),
	cancel: (id: string) =>
		api.post<Data<Job>>(`/api/v1/jobs/${encodeURIComponent(id)}/cancel`),
	remove: (id: string) =>
		api.delete(
			`/api/v1/jobs/${encodeURIComponent(id)}${queryString({ confirm: "true" })}`,
		),
	cancelMany: (jobIds: string[]) =>
		api.post<Data<BatchCancelJobs>>("/api/v1/jobs/batch/cancel", {
			job_ids: jobIds,
		}),
	applyAsr: (id: string, expectedRevision: number, mode = "replace") =>
		api.post<Data<TimelineResponse>>(
			`/api/v1/jobs/${encodeURIComponent(id)}/asr/apply`,
			{ expected_revision: expectedRevision, mode },
		),
};
