import { api, queryString, type Data } from './client';
import type { TimelineDoc, TimelineResponse } from './types';

export const timelineApi = {
  get: (projectId: string, branchId?: string) =>
    api.get<Data<TimelineResponse>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/timeline${queryString({
        branch_id: branchId,
      })}`,
    ),
  save: (
    projectId: string,
    branchId: string | undefined,
    doc: TimelineDoc,
    expectedRevision: number,
  ) =>
    api.put<Data<TimelineResponse>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/timeline${queryString({
        branch_id: branchId,
      })}`,
      { doc, expected_revision: expectedRevision },
    ),
};
