import { api, type Data } from './client';
import type {
  BlockoutResponse,
  BlockoutScene,
  BlockoutVideoResponse,
} from './types';

export const blockoutApi = {
  get: (projectId: string) =>
    api.get<Data<BlockoutResponse>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/blockout`,
    ),
  save: (projectId: string, scene: BlockoutScene, expectedRevision: number) =>
    api.put<Data<BlockoutResponse>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/blockout`,
      { scene, expected_revision: expectedRevision },
    ),
  composeVideo: (
    projectId: string,
    frameAssetIds: string[],
    options: {
      fps: number;
      width: number;
      height: number;
      channel: string;
      revision: number;
    },
  ) =>
    api.post<Data<BlockoutVideoResponse>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/blockout/video`,
      {
        frame_asset_ids: frameAssetIds,
        fps: options.fps,
        width: options.width,
        height: options.height,
        channel: options.channel,
        revision: options.revision,
      },
    ),
};
