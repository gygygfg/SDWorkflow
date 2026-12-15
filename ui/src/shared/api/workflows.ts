import { api, queryString, type Data, type List } from './client';
import type { Workflow, WorkflowImport, WorkflowRun } from './types';

export const workflowsApi = {
  list: (projectId: string, limit = 50, cursor?: string) =>
    api.get<List<Workflow>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/workflows${queryString({ limit, cursor })}`,
    ),
  create: (projectId: string, body: { name: string; doc: unknown }) =>
    api.post<Data<Workflow>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/workflows`,
      body,
    ),
  exportUrl: (id: string) =>
    `/api/v1/workflows/${encodeURIComponent(id)}/export`,
  importBundle: (projectId: string, body: unknown) =>
    api.post<Data<WorkflowImport>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/workflows/import`,
      body,
    ),
  get: (id: string) =>
    api.get<Data<Workflow>>(`/api/v1/workflows/${encodeURIComponent(id)}`),
  update: (
    id: string,
    body: { expected_revision: number; name?: string; doc?: unknown },
  ) =>
    api.put<Data<Workflow>>(`/api/v1/workflows/${encodeURIComponent(id)}`, body),
  remove: (id: string) =>
    api.delete<void>(`/api/v1/workflows/${encodeURIComponent(id)}`),
  startRun: (id: string, input: unknown) =>
    api.post<Data<WorkflowRun>>(
      `/api/v1/workflows/${encodeURIComponent(id)}/runs`,
      { input },
    ),
  listRuns: (id: string, limit = 20) =>
    api.get<List<WorkflowRun>>(
      `/api/v1/workflows/${encodeURIComponent(id)}/runs${queryString({ limit })}`,
    ),
  getRun: (id: string) =>
    api.get<Data<WorkflowRun>>(`/api/v1/workflow-runs/${encodeURIComponent(id)}`),
  cancelRun: (id: string) =>
    api.post<Data<WorkflowRun>>(
      `/api/v1/workflow-runs/${encodeURIComponent(id)}/cancel`,
    ),
  retryRun: (id: string) =>
    api.post<Data<WorkflowRun>>(
      `/api/v1/workflow-runs/${encodeURIComponent(id)}/retry`,
    ),
};
