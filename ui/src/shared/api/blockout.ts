import { api, type Data } from "./client";
import type {
	Asset,
	BlockoutResponse,
	BlockoutScene,
	BlockoutVideoResponse,
} from "./types";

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
	uploadFrame: (
		projectId: string,
		file: File,
		meta: {
			mode: "current" | "keys" | "sequence";
			channel: string;
			revision: number;
			index?: number;
			timeMs?: number;
		},
	) =>
		api.postBytes<Data<Asset>>(
			`/api/v1/projects/${encodeURIComponent(projectId)}/blockout/frames`,
			file,
			file.name,
			{
				mode: meta.mode,
				channel: meta.channel,
				revision: meta.revision > 0 ? meta.revision : undefined,
				index: meta.index,
				time_ms: meta.timeMs,
			},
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
