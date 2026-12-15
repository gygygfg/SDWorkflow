import { api, type Data } from './client';
import type {
  SourceImportResponse,
  SourceSearchHit,
  SourceSearchResponse,
  SourcesResponse,
} from './types';

export const sourcesApi = {
  list: () => api.get<Data<SourcesResponse>>('/api/v1/sources'),
  importSource: (projectId: string, hit: SourceSearchHit) =>
    api.post<Data<SourceImportResponse>>('/api/v1/sources/import', {
      project_id: projectId,
      hit,
    }),
  search: (input: {
    q: string;
    kind?: string;
    site?: string;
    limit?: number;
  }) => api.post<Data<SourceSearchResponse>>('/api/v1/sources/search', input),
};
