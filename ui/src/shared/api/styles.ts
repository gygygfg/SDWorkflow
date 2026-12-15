import { api, type Data, type List } from './client';
import type { StyleAssetPack, StyleAssets, StyleCard } from './types';

export const stylesApi = {
  list: () => api.get<List<StyleCard>>('/api/v1/styles'),
  assets: () => api.get<Data<StyleAssets>>('/api/v1/style-assets'),
  installAsset: (id: string) =>
    api.post<Data<StyleAssetPack>>(
      `/api/v1/style-assets/${encodeURIComponent(id)}/install`,
      {},
    ),
  frameUrl: (id: string) =>
    `/api/v1/styles/${encodeURIComponent(id)}/frame`,
};
