/**
 * P 图渲染的共享实现。
 *
 * PhotoEditor 与「文件 → 导出 PSD」用同一套画布逻辑，避免"看到的和导出的不一样"。
 * 状态按素材 ID 存在 localStorage，切换素材/刷新后仍在。
 */

export type PhotoAdjust = {
  brightness: number;
  contrast: number;
  saturate: number;
  hue: number;
  blur: number;
};

export type PhotoText = {
  on: boolean;
  value: string;
  color: string;
  size: number;
  x: number;
  y: number;
};

export type PhotoRaster = {
  id: string;
  name: string;
  visible: boolean;
  opacity: number;
  png: string;
};

export type PhotoState = {
  adjust: PhotoAdjust;
  colorOn: boolean;
  text: PhotoText;
  /** 画笔/形状/渐变等栅格图层（白底透明 PNG），随 P 图状态一起保存 */
  rasters?: PhotoRaster[];
};

export const DEFAULT_ADJUST: PhotoAdjust = {
  brightness: 100,
  contrast: 100,
  saturate: 100,
  hue: 0,
  blur: 0,
};

export const DEFAULT_TEXT: PhotoText = {
  on: false,
  value: '字幕文字',
  color: '#ffffff',
  size: 42,
  x: 0.5,
  y: 0.82,
};

export const DEFAULT_PHOTO_STATE: PhotoState = {
  adjust: DEFAULT_ADJUST,
  colorOn: true,
  text: DEFAULT_TEXT,
};

const KEY = 'sdw.photo.v1.';

export function loadPhotoState(assetId: string): PhotoState {
  try {
    const raw = localStorage.getItem(KEY + assetId);
    if (!raw) return DEFAULT_PHOTO_STATE;
    const v = JSON.parse(raw) as Partial<PhotoState>;
    return {
      adjust: { ...DEFAULT_ADJUST, ...(v.adjust ?? {}) },
      colorOn: v.colorOn ?? true,
      text: { ...DEFAULT_TEXT, ...(v.text ?? {}) },
      rasters: Array.isArray(v.rasters) ? v.rasters : [],
    };
  } catch {
    return DEFAULT_PHOTO_STATE;
  }
}

export function savePhotoState(assetId: string, state: PhotoState) {
  try {
    localStorage.setItem(KEY + assetId, JSON.stringify(state));
  } catch {
    // 本地存储不可用就算了，不影响当前编辑
  }
}

export function canvasSize(img: HTMLImageElement, max = 1400) {
  const scale = Math.min(1, max / Math.max(img.naturalWidth || 1, img.naturalHeight || 1));
  return {
    w: Math.max(1, Math.round((img.naturalWidth || 1) * scale)),
    h: Math.max(1, Math.round((img.naturalHeight || 1) * scale)),
  };
}

export function drawPhotoBase(
  canvas: HTMLCanvasElement,
  img: HTMLImageElement,
  adjust: PhotoAdjust,
  colorOn: boolean,
  max = 1400
) {
  const { w, h } = canvasSize(img, max);
  canvas.width = w;
  canvas.height = h;
  const ctx = canvas.getContext('2d');
  if (!ctx) return;
  ctx.clearRect(0, 0, w, h);
  ctx.filter = colorOn
    ? `brightness(${adjust.brightness}%) contrast(${adjust.contrast}%) saturate(${adjust.saturate}%) hue-rotate(${adjust.hue}deg) blur(${adjust.blur}px)`
    : 'none';
  ctx.drawImage(img, 0, 0, w, h);
  ctx.filter = 'none';
  return { w, h };
}

export function drawPhotoText(
  canvas: HTMLCanvasElement,
  w: number,
  h: number,
  text: PhotoText,
  overlay = false
) {
  if (!overlay) {
    canvas.width = w;
    canvas.height = h;
  }
  const ctx = canvas.getContext('2d');
  if (!ctx) return;
  if (!overlay) ctx.clearRect(0, 0, w, h);
  if (!text.on || !text.value.trim()) return;
  const fontPx = Math.max(10, (text.size / 1000) * w);
  ctx.font = `600 ${fontPx}px "Microsoft YaHei", "Segoe UI", sans-serif`;
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.fillStyle = text.color;
  ctx.shadowColor = 'rgba(0,0,0,.7)';
  ctx.shadowBlur = fontPx * 0.22;
  ctx.shadowOffsetY = fontPx * 0.06;
  const maxW = w * 0.9;
  const lines: string[] = [];
  let cur = '';
  for (const ch of text.value) {
    if (ch === '\n') {
      lines.push(cur);
      cur = '';
      continue;
    }
    if (ctx.measureText(cur + ch).width > maxW && cur) {
      lines.push(cur);
      cur = ch;
    } else {
      cur += ch;
    }
  }
  if (cur) lines.push(cur);
  const lh = fontPx * 1.35;
  const top = text.y * h - ((lines.length - 1) * lh) / 2;
  lines.forEach((ln, i) => ctx.fillText(ln, text.x * w, top + i * lh));
  ctx.shadowColor = 'transparent';
}

export type PhotoLayer = {
  name: string;
  png: string;
  visible: boolean;
  opacity: number;
};

/**
 * 生成 PSD 图层（底 → 顶）。文字是栅格化图层，PS 里不是可编辑文本。
 */
export function renderPhotoLayers(img: HTMLImageElement, state: PhotoState, max = 1400) {
  const base = document.createElement('canvas');
  const size = drawPhotoBase(base, img, state.adjust, false, max);
  if (!size) throw new Error('画布创建失败');
  const layers: PhotoLayer[] = [];
  if (state.colorOn) {
    layers.push({ name: '原始底图', png: base.toDataURL('image/png'), visible: false, opacity: 255 });
    const colored = document.createElement('canvas');
    drawPhotoBase(colored, img, state.adjust, true, max);
    layers.push({
      name: '底图 · 已调色',
      png: colored.toDataURL('image/png'),
      visible: true,
      opacity: 255,
    });
  } else {
    layers.push({ name: '底图', png: base.toDataURL('image/png'), visible: true, opacity: 255 });
  }
  for (const r of state.rasters ?? []) {
    if (!r.visible || !r.png) continue;
    layers.push({
      name: r.name,
      png: r.png,
      visible: true,
      opacity: Math.max(0, Math.min(255, Math.round((r.opacity / 100) * 255))),
    });
  }
  if (state.text.on && state.text.value.trim()) {
    const txt = document.createElement('canvas');
    drawPhotoText(txt, size.w, size.h, state.text);
    layers.push({
      name: '文字',
      png: txt.toDataURL('image/png'),
      visible: true,
      opacity: 255,
    });
  }
  return { width: size.w, height: size.h, layers };
}
