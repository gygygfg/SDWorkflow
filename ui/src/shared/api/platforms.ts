import { api, type Data, type List } from './client';
import type {
  Platform,
  PlatformLoginStart,
  PlatformLoginStatus,
  PlatformPublishRecord,
  PlatformPublishStart,
  PlatformsResponse,
  PlatformSync,
  PlatformWorks,
} from './types';

export const platformsApi = {
  list: () => api.get<Data<PlatformsResponse>>('/api/v1/platforms'),
  get: (id: string) =>
    api.get<Data<Platform>>(`/api/v1/platforms/${encodeURIComponent(id)}`),
  login: (id: string) =>
    api.post<Data<PlatformLoginStart>>(
      `/api/v1/platforms/${encodeURIComponent(id)}/login`,
    ),
  loginStatus: (id: string, sessionId: string) =>
    api.get<Data<PlatformLoginStatus>>(
      `/api/v1/platforms/${encodeURIComponent(id)}/login/${encodeURIComponent(sessionId)}`,
    ),
  logout: (id: string) =>
    api.delete(`/api/v1/platforms/${encodeURIComponent(id)}/session`),
  publish: (
    id: string,
    input: {
      asset_id: string;
      title: string;
      desc?: string;
      tags?: string[];
      cover_asset_id?: string | null;
    },
  ) =>
    api.post<Data<PlatformPublishStart>>(
      `/api/v1/platforms/${encodeURIComponent(id)}/publish`,
      input,
    ),
  publishes: (id: string) =>
    api.get<List<PlatformPublishRecord>>(
      `/api/v1/platforms/${encodeURIComponent(id)}/publishes`,
    ),
  sync: (id: string) =>
    api.post<Data<PlatformSync>>(
      `/api/v1/platforms/${encodeURIComponent(id)}/sync`,
    ),
  works: (id: string) =>
    api.get<Data<PlatformWorks>>(
      `/api/v1/platforms/${encodeURIComponent(id)}/works`,
    ),
};
