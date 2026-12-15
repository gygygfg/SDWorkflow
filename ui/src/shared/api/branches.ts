import { api, queryString, type Data, type List } from './client';
import type { Branch, BranchAssets } from './types';

export type CreateBranchInput = {
  name: string;
  parent_branch_id?: string;
  color?: string;
  copy_timeline?: boolean;
};

export const branchesApi = {
  list: (projectId: string) =>
    api.get<List<Branch>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/branches`,
    ),
  create: (projectId: string, input: CreateBranchInput) =>
    api.post<Data<Branch>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/branches`,
      input,
    ),
  setCurrent: (projectId: string, branchId: string) =>
    api.post<Data<Branch>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/current-branch`,
      { branch_id: branchId },
    ),
  assets: (projectId: string, branchId?: string) =>
    api.get<Data<BranchAssets>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/branch-assets${queryString({
        branch_id: branchId,
      })}`,
    ),
};
