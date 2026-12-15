import { api, queryString, type Data } from './client';
import type { Diagnostics, Health, LogUploadResponse, SyncSnapshot } from './types';

export const systemApi = {
  health: () => api.get<Data<Health>>('/api/v1/health'),
  diagnostics: () => api.get<Data<Diagnostics>>('/api/v1/diagnostics'),
  syncSnapshot: () => api.get<Data<SyncSnapshot>>('/api/v1/sync/snapshot'),
  uploadLogs: (note: string) =>
    api.post<Data<LogUploadResponse>>('/api/v1/logs/upload', { note }),
};

export function listQuery(limit = 50, cursor?: string) {
  return queryString({ limit, cursor });
}
