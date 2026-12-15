import { api, queryString, type Data } from './client';

export type AdobeLayer = {
  index: number;
  name: string;
  visible: boolean;
  opacity: number;
  blend: string;
  width: number;
  height: number;
  left: number;
  top: number;
};

export type AdobeBitmap = {
  index: number;
  asset_id: string;
  name: string;
  width: number;
  height: number;
};

export type AdobeClip = {
  layer: number;
  start_frame: number;
  duration_frames: number;
  name: string;
  bitmap: number | null;
  asset_id: string | null;
};

export type AdobeSequence = {
  index: number;
  name: string;
  width: number;
  height: number;
  fps: number;
  track_count: number;
  clip_count: number;
  duration_ms: number;
};

export type AdobeDocument = {
  asset_id: string;
  project_id: string;
  format: 'psd' | 'fla' | 'prproj';
  width: number;
  height: number;
  fps: number;
  layer_count: number;
  layers: AdobeLayer[];
  bitmaps: AdobeBitmap[];
  clips: AdobeClip[];
  sequences: AdobeSequence[];
  media_paths: string[];
  warnings: string[];
};

export type AdobeExportResult = {
  asset_id: string;
  filename: string;
  size_bytes: number;
  warnings: string[];
};

export type AdobeImportResult = {
  branch_id: string;
  branch_name: string;
  revision: number;
  track_count: number;
  clip_count: number;
  warnings: string[];
};

export type AdobePsdLayerInput = {
  name: string;
  visible: boolean;
  opacity: number;
  blend: string;
  left: number;
  top: number;
  width: number;
  height: number;
  png_base64: string;
};

const base = '/api/v1';

export const adobeApi = {
  open: (projectId: string, file: File) =>
    api.postBytes<Data<AdobeDocument>>(
      `${base}/projects/${encodeURIComponent(projectId)}/adobe/open`,
      file,
      file.name,
    ),
  document: (assetId: string) =>
    api.get<Data<AdobeDocument>>(
      `${base}/adobe/assets/${encodeURIComponent(assetId)}/document`,
    ),
  savePsd: (
    projectId: string,
    body: {
      filename: string;
      width: number;
      height: number;
      layers: AdobePsdLayerInput[];
    },
  ) =>
    api.post<Data<AdobeExportResult>>(
      `${base}/projects/${encodeURIComponent(projectId)}/adobe/psd`,
      body,
    ),
  exportFla: (
    projectId: string,
    body: { branch_id?: string | null; filename?: string | null },
  ) =>
    api.post<Data<AdobeExportResult>>(
      `${base}/projects/${encodeURIComponent(projectId)}/adobe/fla`,
      body,
    ),
  exportPremiere: (
    projectId: string,
    body: { branch_id?: string | null },
  ) =>
    api.post<Data<AdobeExportResult>>(
      `${base}/projects/${encodeURIComponent(projectId)}/adobe/premiere`,
      body,
    ),
  importTimeline: (
    assetId: string,
    body: { sequence_index?: number; branch_name?: string | null },
  ) =>
    api.post<Data<AdobeImportResult>>(
      `${base}/adobe/assets/${encodeURIComponent(assetId)}/import`,
      body,
    ),
  layerUrl: (assetId: string, index: number) =>
    `${base}/adobe/assets/${encodeURIComponent(assetId)}/psd/layer${queryString({ index })}`,
  previewUrl: (assetId: string, width = 8192) =>
    `${base}/adobe/assets/${encodeURIComponent(assetId)}/psd/preview${queryString({ w: width })}`,
  downloadUrl: (assetId: string, filename?: string) =>
    `${base}/adobe/assets/${encodeURIComponent(assetId)}/download${queryString({ filename })}`,
};

/** 这些扩展名交给「打开 Adobe 工程」，而不是当普通素材入库。 */
export function isAdobeProjectFile(file: File): boolean {
  return /\.(psd|fla|xfl|prproj)$/i.test(file.name);
}

/** 任意位置（素材栏/工程页）都能把 Adobe 工程交给壳层的打开对话框。 */
export function dispatchAdobeFile(file: File) {
  window.dispatchEvent(new CustomEvent<File>('sdw:adobe-file', { detail: file }));
}

export function adobeFormatLabel(format: string): string {
  switch (format) {
    case 'psd':
      return 'Photoshop (.psd)';
    case 'fla':
      return 'Animate (.fla)';
    case 'prproj':
      return 'Premiere (.prproj)';
    default:
      return format;
  }
}
