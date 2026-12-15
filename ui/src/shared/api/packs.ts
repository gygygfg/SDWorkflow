import { api, queryString, type Data, type List } from './client';
import type { Pack, PackImport, PackVerify } from './types';

export const packsApi = {
  list: (projectId: string) =>
    api.get<List<Pack>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/packs`,
    ),
  create: (projectId: string) =>
    api.post<Data<Pack>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/packs`,
      {},
    ),
  fileUrl: (packId: string) =>
    `/api/v1/packs/${encodeURIComponent(packId)}/file`,
  verify: (packId: string) =>
    api.get<Data<PackVerify>>(
      `/api/v1/packs/${encodeURIComponent(packId)}/verify`,
    ),
  import: (file: Blob, options?: { name?: string; rootPath?: string }) =>
    api.postFile<Data<PackImport>>(
      `/api/v1/packs/import${queryString({
        name: options?.name,
        root_path: options?.rootPath,
      })}`,
      file,
    ),
};
