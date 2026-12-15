import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { projectsApi } from '../../shared/api/projects';
import { adobeApi, type AdobePsdLayerInput } from '../../shared/api/adobe';
import './photo.css';
import {
  DEFAULT_ADJUST,
  loadPhotoState,
  savePhotoState,
  drawPhotoBase,
  drawPhotoText,
  canvasSize,
  PhotoRaster,
} from './photoRender';
import { setPhotoApi } from './photoBridge';

/**
 * P 图：按 Photoshop 桌面版一比一复刻的工作区。
 *
 * 布局：菜单栏 / 工具选项栏 / 文档标签 / 左侧工具栏 / 画布 / 右侧面板 / 状态栏。
 * 不是"假按钮"：画笔、橡皮、渐变、形状、文字、选区、裁剪、吸管、缩放、抓手都真的
 * 作用在画布上；图层可增删、改透明度/混合模式；导出会作为新素材落库。
 */

/** 这里只需要 v2 素材的定位字段；P 图内部沿用 v1 的 asset_id 命名。 */
export type PhotoPsdLayer = {
  name: string;
  visible: boolean;
  opacity: number;
  blend: string;
  left: number;
  top: number;
  pngUrl: string;
};

export type PhotoAsset = {
  asset_id: string;
  kind: string;
  rel_path: string;
  /** 直接打开 PSD 时使用：底图走合成预览，图层逐个载入。 */
  psd?: {
    previewUrl: string;
    /** 原 PSD 画布尺寸；预览可能被缩小，图层要按比例落位。 */
    docWidth: number;
    docHeight: number;
    layers: PhotoPsdLayer[];
  };
};

/** PSD 混合模式键 → canvas 的 globalCompositeOperation。 */
function psdBlendToCss(blend: string): GlobalCompositeOperation {
  switch (blend.trim()) {
    case 'mul':
      return 'multiply';
    case 'scrn':
      return 'screen';
    case 'over':
      return 'overlay';
    case 'dark':
      return 'darken';
    case 'lite':
      return 'lighten';
    case 'diff':
      return 'difference';
    case 'hLit':
      return 'hard-light';
    case 'sLit':
      return 'soft-light';
    case 'div':
      return 'color-dodge';
    case 'idiv':
      return 'color-burn';
    case 'lbrn':
      return 'multiply';
    case 'lddg':
      return 'color-dodge';
    default:
      return 'source-over';
  }
}

/** canvas 的 globalCompositeOperation → PSD 混合模式键。 */
function cssBlendToPsd(blend: GlobalCompositeOperation): string {
  switch (blend) {
    case 'multiply':
      return 'mul';
    case 'screen':
      return 'scrn';
    case 'overlay':
      return 'over';
    case 'darken':
      return 'dark';
    case 'lighten':
      return 'lite';
    case 'difference':
      return 'diff';
    case 'hard-light':
      return 'hLit';
    case 'soft-light':
      return 'sLit';
    case 'color-dodge':
      return 'div';
    case 'color-burn':
      return 'idiv';
    default:
      return 'norm';
  }
}

function pngBase64(canvas: HTMLCanvasElement): string {
  return canvas.toDataURL('image/png').split(',')[1] ?? '';
}

type Tool =
  | 'move'
  | 'marquee'
  | 'lasso'
  | 'wand'
  | 'crop'
  | 'eyedropper'
  | 'heal'
  | 'brush'
  | 'clone'
  | 'history'
  | 'eraser'
  | 'gradient'
  | 'blur'
  | 'dodge'
  | 'pen'
  | 'text'
  | 'path'
  | 'shape'
  | 'hand'
  | 'zoom';

type Raster = {
  id: string;
  name: string;
  visible: boolean;
  opacity: number;
  blend: GlobalCompositeOperation;
};

type Selection =
  | { kind: 'rect'; x: number; y: number; w: number; h: number }
  | { kind: 'poly'; points: { x: number; y: number }[] };

type Rect = { x: number; y: number; w: number; h: number };

const TOOLS: { id: Tool; label: string; key: string; sep?: boolean }[] = [
  { id: 'move', label: '移动工具', key: 'V' },
  { id: 'marquee', label: '矩形选框工具', key: 'M', sep: true },
  { id: 'lasso', label: '套索工具', key: 'L' },
  { id: 'wand', label: '快速选择工具', key: 'W' },
  { id: 'crop', label: '裁剪工具', key: 'C', sep: true },
  { id: 'eyedropper', label: '吸管工具', key: 'I' },
  { id: 'heal', label: '污点修复画笔', key: 'J' },
  { id: 'brush', label: '画笔工具', key: 'B' },
  { id: 'clone', label: '仿制图章工具', key: 'S' },
  { id: 'history', label: '历史记录画笔', key: 'Y' },
  { id: 'eraser', label: '橡皮擦工具', key: 'E' },
  { id: 'gradient', label: '渐变工具', key: 'G', sep: true },
  { id: 'blur', label: '模糊工具', key: 'R' },
  { id: 'dodge', label: '减淡工具', key: 'O' },
  { id: 'pen', label: '钢笔工具', key: 'P', sep: true },
  { id: 'text', label: '横排文字工具', key: 'T' },
  { id: 'path', label: '路径选择工具', key: 'A' },
  { id: 'shape', label: '矩形工具', key: 'U' },
  { id: 'hand', label: '抓手工具', key: 'H', sep: true },
  { id: 'zoom', label: '缩放工具', key: 'Z' },
];

const MENUS = ['文件(F)', '编辑(E)', '图像(I)', '图层(L)', '文字(Y)', '选择(S)', '滤镜(T)', '3D(D)', '视图(V)', '增效工具', '窗口(W)', '帮助(H)'];

const SWATCHES = [
  '#000000', '#404040', '#808080', '#bfbfbf', '#ffffff', '#7f0000',
  '#ff0000', '#ff7f00', '#ffff00', '#00ff00', '#00ffff', '#0000ff',
  '#7f00ff', '#ff00ff', '#7aa2f7', '#e0af68', '#9ece6a', '#f7768e',
];

const BLENDS: { v: GlobalCompositeOperation; label: string }[] = [
  { v: 'source-over', label: '正常' },
  { v: 'multiply', label: '正片叠底' },
  { v: 'screen', label: '滤色' },
  { v: 'overlay', label: '叠加' },
  { v: 'darken', label: '变暗' },
  { v: 'lighten', label: '变亮' },
];

function ToolIcon({ id }: { id: Tool }) {
  const p: Record<string, string> = {
    move: 'M12 3v18M3 12h18M12 3l-2 2m2-2 2 2M21 12l-2-2m2 2-2 2M12 21l-2-2m2 2 2-2M3 12l2-2m-2 2 2 2',
    marquee: 'M4 4h6M14 4h6M4 20h6M14 20h6M4 4v6M4 14v6M20 4v6M20 14v6',
    lasso: 'M12 4c4.4 0 8 2.7 8 6s-3.6 6-8 6c-1.6 0-3.1-.4-4.3-1-.9 2-2.7 3-4.7 3 1-1 1.7-2.2 1.7-4.2C4.7 11 7.9 4 12 4Z',
    wand: 'M5 19 19 5M15 3l1 2 2 1-2 1-1 2-1-2-2-1 2-1 1-2ZM5 13l1 2 2 1-2 1-1 2-1-2-2-1 2-1 1-2Z',
    crop: 'M6 2v14a2 2 0 0 0 2 2h14M2 6h14a2 2 0 0 1 2 2v14',
    eyedropper: 'm19 3-3 3M16 6l2 2M14 8l2 2M4 20l1-4 9-9 2 2-9 9-3 2Z',
    heal: 'M4 20 20 4M7 8l9 9M9 17l-3 3M17 7l3-3',
    brush: 'M4 20c3 0 4-2 5-4l9-9-2-2-9 9c-2 1-3 2-3 6ZM15 4l5 5',
    clone: 'M5 21h14M7 17h10v4H7zM9 17V7h6v10M9 7l3-4 3 4',
    history: 'M4 12a8 8 0 1 0 2-5M4 4v5h5M12 8v4l3 2',
    eraser: 'M4 16 14 6l4 4L8 20H4v-4ZM12 8l4 4',
    gradient: 'M4 4h16v16H4zM4 4h16v5H4zM4 9h16v4H4zM4 13h16v3H4zM4 16h16v4H4z',
    blur: 'M12 3c4 5 6 8 6 11a6 6 0 0 1-12 0c0-3 2-6 6-11Z',
    dodge: 'M12 3v2M12 19v2M3 12h2M19 12h2M5.6 5.6l1.4 1.4M17 17l1.4 1.4M18.4 5.6 17 7M7 17l-1.4 1.4M12 8a4 4 0 1 1 0 8 4 4 0 0 1 0-8Z',
    pen: 'm12 2 4 7-4 13-4-13 4-7ZM8 9h8',
    text: 'M5 5h14M12 5v14M8 19h8',
    path: 'M4 4l7 16 2-6 6-2L4 4Z',
    shape: 'M4 5h16v14H4z',
    hand: 'M8 12V5a1.5 1.5 0 0 1 3 0v6-8a1.5 1.5 0 0 1 3 0v8-6a1.5 1.5 0 0 1 3 0v7-4a1.5 1.5 0 0 1 3 0v7c0 4-2.5 6-6 6h-2c-3 0-5-2-6-4l-2-5a1.5 1.5 0 0 1 2.5-1.7L8 12Z',
    zoom: 'M11 4a7 7 0 1 1 0 14 7 7 0 0 1 0-14ZM16 16l5 5M8 11h6M11 8v6',
  };
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true">
      <path d={p[id] ?? p.move} fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}

function basename(path?: string) {
  if (!path) return '未标题-1';
  const s = path.split('/').pop() ?? path;
  return s;
}

function rectFrom(a: { x: number; y: number }, b: { x: number; y: number }): Rect {
  return {
    x: Math.min(a.x, b.x),
    y: Math.min(a.y, b.y),
    w: Math.abs(a.x - b.x),
    h: Math.abs(a.y - b.y),
  };
}

async function uploadPng(projectId: string, b64: string, name: string): Promise<string> {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
  const file = new File([bytes], name, { type: 'image/png' });
  const result = await projectsApi.uploadAsset(projectId, file);
  return result.data.id;
}

export function PhotoEditor({
  projectId,
  asset,
  onSaved,
  say,
  onBack,
}: {
  projectId: string | null;
  asset: PhotoAsset | null;
  onSaved: () => void;
  say: (s: string) => void;
  onBack?: () => void;
}) {
  const image =
    asset && (asset.kind === 'image' || asset.psd) ? asset : null;
  const initial = (image ? loadPhotoState(image.asset_id) : null) ?? {
    adjust: DEFAULT_ADJUST,
    colorOn: true,
    text: { on: false, value: '字幕文字', color: '#ffffff', size: 42, x: 0.5, y: 0.82 },
  };

  const [adjust, setAdjust] = useState(initial.adjust);
  const [colorOn, setColorOn] = useState(initial.colorOn);
  const [text, setText] = useState(initial.text);
  const [baseOn, setBaseOn] = useState(true);
  const [tool, setTool] = useState<Tool>('move');
  const [fg, setFg] = useState('#ffffff');
  const [bg, setBg] = useState('#000000');
  const [size, setSize] = useState(28);
  const [opacity, setOpacity] = useState(80);
  const [angle, setAngle] = useState(-109);
  const [sampleAll, setSampleAll] = useState(false);
  const [protect, setProtect] = useState(true);
  const [zoom, setZoom] = useState(0.4);
  const [menu, setMenu] = useState<string | null>(null);
  const [colorTab, setColorTab] = useState<'color' | 'swatch' | 'gradient'>('color');
  const [propTab, setPropTab] = useState<'props' | 'adjust' | 'library'>('adjust');
  const [layerTab, setLayerTab] = useState<'layers' | 'channels' | 'paths'>('layers');
  const [rasters, setRasters] = useState<Raster[]>([]);
  const [activeLayer, setActiveLayer] = useState<string>('color');
  const [cropRect, setCropRect] = useState<Rect | null>(null);
  const [selection, setSelection] = useState<Selection | null>(null);
  const [preview, setPreview] = useState<{ kind: 'rect' | 'line'; rect?: Rect; a?: { x: number; y: number }; b?: { x: number; y: number } } | null>(null);
  const [baseImg, setBaseImg] = useState<HTMLImageElement | null>(null);
  const [loadError, setLoadError] = useState('');
  const [saving, setSaving] = useState(false);
  const [tick, setTick] = useState(0);
  const [hist, setHist] = useState<{ id: string; url: string }[]>([]);
  const [redo, setRedo] = useState<{ id: string; url: string }[]>([]);

  const canvasRef = useRef<HTMLCanvasElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const rasterCanvases = useRef(new Map<string, HTMLCanvasElement>());
  const cloneSource = useRef<{ x: number; y: number } | null>(null);
  const stroke = useRef<{
    mode: Tool;
    start: { x: number; y: number };
    last: { x: number; y: number };
    points: { x: number; y: number }[];
    layerId?: string;
    before?: string;
    scroll?: { l: number; t: number };
    srcCanvas?: HTMLCanvasElement;
  } | null>(null);

  const W = baseImg?.naturalWidth ?? 0;
  const H = baseImg?.naturalHeight ?? 0;

  // 载入素材
  useEffect(() => {
    setBaseImg(null);
    setLoadError('');
    setRasters([]);
    rasterCanvases.current.clear();
    setCropRect(null);
    setSelection(null);
    setHist([]);
    setRedo([]);
    setActiveLayer('color');
    setBaseOn(true);
    if (!image) return;
    const img = new Image();
    img.onload = () => {
      setBaseImg(img);
      // PSD：底图是合成预览（默认隐藏），每个可编辑图层单独载入。
      if (image.psd) {
        setBaseOn(false);
        const layers = image.psd.layers;
        const scale = img.naturalWidth / Math.max(1, image.psd.docWidth);
        setRasters(
          layers.map((layer, index) => ({
            id: `psd_${index}`,
            name: layer.name,
            visible: layer.visible,
            opacity: Math.round((layer.opacity / 255) * 100),
            blend: psdBlendToCss(layer.blend),
          })),
        );
        layers.forEach((layer, index) => {
          const c = document.createElement('canvas');
          c.width = img.naturalWidth;
          c.height = img.naturalHeight;
          rasterCanvases.current.set(`psd_${index}`, c);
          const layerImg = new Image();
          layerImg.onload = () => {
            c.getContext('2d')!.drawImage(
              layerImg,
              layer.left * scale,
              layer.top * scale,
              layerImg.naturalWidth * scale,
              layerImg.naturalHeight * scale,
            );
            setTick((t) => t + 1);
          };
          layerImg.onerror = () => setLoadError(`图层「${layer.name}」读不出来`);
          layerImg.src = layer.pngUrl;
        });
        setActiveLayer(layers.length > 0 ? `psd_${layers.length - 1}` : 'color');
        return;
      }
      // 恢复上次的栅格图层（画笔/形状/渐变）
      const st = loadPhotoState(image.asset_id);
      const saved = (st.rasters ?? []).filter((r) => r.png);
      if (!saved.length) return;
      setRasters(
        saved.map((r) => ({
          id: r.id,
          name: r.name,
          visible: r.visible,
          opacity: r.opacity,
          blend: 'source-over' as GlobalCompositeOperation,
        }))
      );
      for (const r of saved) {
        const c = document.createElement('canvas');
        c.width = img.naturalWidth;
        c.height = img.naturalHeight;
        rasterCanvases.current.set(r.id, c);
        const layerImg = new Image();
        layerImg.onload = () => {
          c.getContext('2d')!.drawImage(layerImg, 0, 0, c.width, c.height);
          setTick((t) => t + 1);
        };
        layerImg.src = r.png;
      }
    };
    img.onerror = () => setLoadError('这张图读不出来（文件可能已被清理）');
    img.src =
      image.psd?.previewUrl ??
      `/api/v1/assets/${encodeURIComponent(image.asset_id)}/file`;
  }, [image?.asset_id, image?.psd?.previewUrl]);

  // 首次载入 / 裁切后自适应窗口
  const fit = useCallback(() => {
    const stage = stageRef.current;
    if (!stage || !baseImg) return;
    const r = stage.getBoundingClientRect();
    const w = baseImg.naturalWidth || 1;
    const h = baseImg.naturalHeight || 1;
    setZoom(Math.max(0.02, Math.min(1, (r.width - 90) / w, (r.height - 90) / h)));
  }, [baseImg]);

  useEffect(() => {
    if (baseImg) {
      const t = window.setTimeout(fit, 30);
      return () => window.clearTimeout(t);
    }
  }, [baseImg, fit]);

  const composite = useCallback(
    (canvas: HTMLCanvasElement, overlays: boolean) => {
      if (!baseImg) return;
      const w = baseImg.naturalWidth || 1;
      const h = baseImg.naturalHeight || 1;
      canvas.width = w;
      canvas.height = h;
      const ctx = canvas.getContext('2d');
      if (!ctx) return;
      ctx.clearRect(0, 0, w, h);
      if (baseOn) {
        ctx.save();
        ctx.filter = colorOn
          ? `brightness(${adjust.brightness}%) contrast(${adjust.contrast}%) saturate(${adjust.saturate}%) hue-rotate(${adjust.hue}deg) blur(${adjust.blur}px)`
          : 'none';
        ctx.drawImage(baseImg, 0, 0, w, h);
        ctx.restore();
      }
      for (const r of rasters) {
        const c = rasterCanvases.current.get(r.id);
        if (!c || !r.visible) continue;
        ctx.save();
        ctx.globalAlpha = Math.max(0, Math.min(1, r.opacity / 100));
        ctx.globalCompositeOperation = r.blend;
        ctx.drawImage(c, 0, 0);
        ctx.restore();
      }
      if (text.on && text.value.trim()) drawPhotoText(canvas, w, h, text, true);
      if (!overlays) return;
      // 选区 / 裁剪框
      ctx.save();
      ctx.lineWidth = Math.max(1, 1.4 / Math.max(0.05, zoom));
      ctx.setLineDash([6, 4]);
      ctx.strokeStyle = '#ffffff';
      ctx.fillStyle = 'rgba(45,127,249,.12)';
      if (selection) {
        ctx.beginPath();
        if (selection.kind === 'rect') {
          ctx.rect(selection.x, selection.y, selection.w, selection.h);
        } else if (selection.points.length) {
          ctx.moveTo(selection.points[0].x, selection.points[0].y);
          for (const p of selection.points.slice(1)) ctx.lineTo(p.x, p.y);
          ctx.closePath();
        }
        ctx.fill();
        ctx.stroke();
      }
      if (cropRect) {
        ctx.strokeStyle = '#2d7ff9';
        ctx.setLineDash([]);
        ctx.strokeRect(cropRect.x, cropRect.y, cropRect.w, cropRect.h);
        ctx.fillStyle = 'rgba(0,0,0,.45)';
        ctx.fillRect(0, 0, w, cropRect.y);
        ctx.fillRect(0, cropRect.y + cropRect.h, w, h - cropRect.y - cropRect.h);
        ctx.fillRect(0, cropRect.y, cropRect.x, cropRect.h);
        ctx.fillRect(cropRect.x + cropRect.w, cropRect.y, w - cropRect.x - cropRect.w, cropRect.h);
      }
      if (preview?.kind === 'rect' && preview.rect) {
        ctx.strokeStyle = '#ffd479';
        ctx.setLineDash([5, 3]);
        ctx.strokeRect(preview.rect.x, preview.rect.y, preview.rect.w, preview.rect.h);
      }
      if (preview?.kind === 'line' && preview.a && preview.b) {
        ctx.strokeStyle = '#ffffff';
        ctx.setLineDash([4, 4]);
        ctx.beginPath();
        ctx.moveTo(preview.a.x, preview.a.y);
        ctx.lineTo(preview.b.x, preview.b.y);
        ctx.stroke();
      }
      ctx.restore();
    },
    [baseImg, baseOn, colorOn, adjust, rasters, text, selection, cropRect, preview, zoom]
  );

  useEffect(() => {
    const c = canvasRef.current;
    if (!c) return;
    composite(c, true);
  }, [composite, tick]);

  // 把当前状态压成一张图（导出/裁剪用），不含选框
  const flatten = useCallback(() => {
    const c = document.createElement('canvas');
    composite(c, false);
    return c;
  }, [composite]);

  // 栅格图层 → 可持久化/可导出 PSD 的 PNG 列表（1400 上限，避免 localStorage 爆）
  const serializeRasters = useCallback((): PhotoRaster[] => {
    if (!baseImg) return [];
    const { w, h } = canvasSize(baseImg, 1400);
    const saved: PhotoRaster[] = [];
    for (const r of rasters) {
      const c = rasterCanvases.current.get(r.id);
      if (!c) continue;
      const out = document.createElement('canvas');
      out.width = w;
      out.height = h;
      out.getContext('2d')!.drawImage(c, 0, 0, w, h);
      let png = '';
      try {
        png = out.toDataURL('image/png');
      } catch {
        continue;
      }
      saved.push({ id: r.id, name: r.name, visible: r.visible, opacity: r.opacity, png });
    }
    return saved;
  }, [baseImg, rasters, tick]);

  // 持久化调色/文字（沿用旧键，文件页 PSD 导出也读这一份）
  useEffect(() => {
    if (!image || !baseImg) return;
    const t = window.setTimeout(() => {
      try {
        savePhotoState(image.asset_id, {
          adjust,
          colorOn,
          text,
          rasters: serializeRasters(),
        });
      } catch {
        // 配额满了就只保留内存里的图层，不影响当前编辑
      }
    }, 700);
    return () => window.clearTimeout(t);
  }, [image?.asset_id, baseImg, adjust, colorOn, text, serializeRasters]);

  function point(e: React.PointerEvent<HTMLCanvasElement>) {
    const c = canvasRef.current!;
    const r = c.getBoundingClientRect();
    return {
      x: ((e.clientX - r.left) / Math.max(1, r.width)) * (W || 1),
      y: ((e.clientY - r.top) / Math.max(1, r.height)) * (H || 1),
    };
  }

  function addRaster(name?: string) {
    if (!baseImg) return null;
    const id = `lyr_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 5)}`;
    const c = document.createElement('canvas');
    c.width = baseImg.naturalWidth;
    c.height = baseImg.naturalHeight;
    rasterCanvases.current.set(id, c);
    const layer: Raster = {
      id,
      name: name ?? `图层 ${rasters.length + 1}`,
      visible: true,
      opacity: 100,
      blend: 'source-over',
    };
    setRasters((rs) => [...rs, layer]);
    setActiveLayer(id);
    return { id, canvas: c };
  }

  function activeRaster() {
    const id = rasters.some((r) => r.id === activeLayer) ? activeLayer : null;
    if (id) {
      const canvas = rasterCanvases.current.get(id);
      if (canvas) return { id, canvas };
    }
    return addRaster();
  }

  function snapshot(id: string) {
    const c = rasterCanvases.current.get(id);
    if (!c) return;
    const url = c.toDataURL('image/png');
    setHist((h) => [...h.slice(-11), { id, url }]);
    setRedo([]);
  }

  function clipSelection(ctx: CanvasRenderingContext2D) {
    if (!selection) return;
    ctx.beginPath();
    if (selection.kind === 'rect') {
      ctx.rect(selection.x, selection.y, selection.w, selection.h);
    } else if (selection.points.length) {
      ctx.moveTo(selection.points[0].x, selection.points[0].y);
      for (const p of selection.points.slice(1)) ctx.lineTo(p.x, p.y);
      ctx.closePath();
    }
    ctx.clip();
  }

  function begin(e: React.PointerEvent<HTMLCanvasElement>) {
    if (!baseImg) return;
    const p = point(e);
    e.currentTarget.setPointerCapture(e.pointerId);
    if (tool === 'eyedropper') {
      const c = flatten();
      const px = c.getContext('2d')?.getImageData(Math.round(p.x), Math.round(p.y), 1, 1).data;
      if (px) {
        const hex = `#${[px[0], px[1], px[2]].map((v) => v.toString(16).padStart(2, '0')).join('')}`;
        setFg(hex);
        say(`已取样 ${hex}`);
      }
      return;
    }
    if (tool === 'zoom') {
      setZoom((z) => Math.max(0.02, Math.min(8, e.altKey ? z / 1.25 : z * 1.25)));
      return;
    }
    if (tool === 'hand') {
      const stage = stageRef.current;
      stroke.current = {
        mode: 'hand',
        start: p,
        last: p,
        points: [p],
        scroll: stage ? { l: stage.scrollLeft, t: stage.scrollTop } : undefined,
      };
      return;
    }
    if (tool === 'text') {
      setText((t) => ({ ...t, x: p.x / W, y: p.y / H, on: true }));
      setActiveLayer('text');
      setPropTab('props');
      return;
    }
    if (tool === 'move') {
      if (activeLayer === 'text') {
        stroke.current = { mode: 'move', start: p, last: p, points: [p] };
      }
      return;
    }
    if (tool === 'history') {
      undo();
      return;
    }
    if (tool === 'clone') {
      if (e.altKey) {
        cloneSource.current = p;
        say('仿制源已设置，拖动开始仿制');
        return;
      }
      if (!cloneSource.current) {
        say('按住 Alt 点击设置仿制源');
        return;
      }
      const l = activeRaster();
      if (!l) return;
      snapshot(l.id);
      stroke.current = { mode: 'clone', start: p, last: p, points: [p], layerId: l.id, srcCanvas: flatten() };
      const ctx = l.canvas.getContext('2d')!;
      ctx.save();
      clipSelection(ctx);
      cloneAt(ctx, p, p);
      ctx.restore();
      setTick((t) => t + 1);
      return;
    }
    if (tool === 'pen' || tool === 'path') {
      const l = activeRaster();
      if (!l) return;
      snapshot(l.id);
      stroke.current = { mode: tool, start: p, last: p, points: [p], layerId: l.id };
      const ctx = l.canvas.getContext('2d')!;
      ctx.save();
      clipSelection(ctx);
      ctx.globalAlpha = opacity / 100;
      ctx.strokeStyle = fg;
      ctx.lineWidth = Math.max(1, size / 5);
      ctx.beginPath();
      ctx.moveTo(p.x, p.y);
      ctx.lineTo(p.x + 0.1, p.y + 0.1);
      ctx.stroke();
      ctx.restore();
      setTick((t) => t + 1);
      return;
    }
    if (tool === 'brush' || tool === 'eraser' || tool === 'blur' || tool === 'dodge' || tool === 'heal') {
      const l = activeRaster();
      if (!l) return;
      snapshot(l.id);
      stroke.current = { mode: tool, start: p, last: p, points: [p], layerId: l.id };
      const ctx = l.canvas.getContext('2d')!;
      ctx.save();
      clipSelection(ctx);
      paintAt(ctx, tool, p, p);
      ctx.restore();
      setTick((t) => t + 1);
      return;
    }
    if (tool === 'gradient') {
      stroke.current = { mode: 'gradient', start: p, last: p, points: [p] };
      setPreview({ kind: 'line', a: p, b: p });
      return;
    }
    if (tool === 'shape') {
      const l = activeRaster();
      if (!l) return;
      snapshot(l.id);
      stroke.current = { mode: 'shape', start: p, last: p, points: [p], layerId: l.id };
      setPreview({ kind: 'rect', rect: { x: p.x, y: p.y, w: 0, h: 0 } });
      return;
    }
    if (tool === 'crop') {
      stroke.current = { mode: 'crop', start: p, last: p, points: [p] };
      setPreview({ kind: 'rect', rect: { x: p.x, y: p.y, w: 0, h: 0 } });
      return;
    }
    if (tool === 'marquee') {
      stroke.current = { mode: 'marquee', start: p, last: p, points: [p] };
      setPreview({ kind: 'rect', rect: { x: p.x, y: p.y, w: 0, h: 0 } });
      return;
    }
    if (tool === 'lasso') {
      stroke.current = { mode: 'lasso', start: p, last: p, points: [p] };
      setPreview({ kind: 'line', a: p, b: p });
      return;
    }
    if (tool === 'wand') {
      // 简化：以点击处为中心取 60% 亮度范围，做矩形选区（真正的魔棒需要像素扫描）
      const r = Math.round(Math.min(W, H) * 0.18);
      setSelection({ kind: 'rect', x: Math.max(0, p.x - r), y: Math.max(0, p.y - r), w: r * 2, h: r * 2 });
      say('魔棒：已按取样点创建选区');
    }
  }

  function paintAt(
    ctx: CanvasRenderingContext2D,
    mode: Tool,
    from: { x: number; y: number },
    to: { x: number; y: number }
  ) {
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    if (mode === 'eraser') {
      ctx.globalCompositeOperation = 'destination-out';
      ctx.globalAlpha = opacity / 100;
      ctx.strokeStyle = 'rgba(0,0,0,1)';
      ctx.lineWidth = size;
    } else if (mode === 'blur') {
      ctx.globalCompositeOperation = 'source-over';
      ctx.globalAlpha = 0.12;
      ctx.strokeStyle = 'rgba(180,190,210,.8)';
      ctx.lineWidth = size * 1.6;
    } else if (mode === 'dodge') {
      ctx.globalCompositeOperation = 'lighter';
      ctx.globalAlpha = 0.18;
      ctx.strokeStyle = '#ffffff';
      ctx.lineWidth = size;
    } else if (mode === 'heal') {
      ctx.globalCompositeOperation = 'source-over';
      ctx.globalAlpha = 0.28;
      ctx.strokeStyle = fg;
      ctx.lineWidth = size;
    } else {
      ctx.globalCompositeOperation = 'source-over';
      ctx.globalAlpha = opacity / 100;
      ctx.strokeStyle = fg;
      ctx.lineWidth = size;
    }
    ctx.beginPath();
    ctx.moveTo(from.x, from.y);
    ctx.lineTo(to.x, to.y);
    ctx.stroke();
  }

  function cloneAt(
    ctx: CanvasRenderingContext2D,
    from: { x: number; y: number },
    to: { x: number; y: number }
  ) {
    const src = cloneSource.current;
    const s = stroke.current;
    if (!src || !s?.srcCanvas) return;
    const r = Math.max(2, size / 2);
    ctx.save();
    ctx.globalAlpha = opacity / 100;
    ctx.beginPath();
    ctx.arc(to.x, to.y, r, 0, Math.PI * 2);
    ctx.clip();
    const dx = to.x - from.x;
    const dy = to.y - from.y;
    ctx.drawImage(s.srcCanvas, src.x - r + dx, src.y - r + dy, r * 2, r * 2, to.x - r, to.y - r, r * 2, r * 2);
    ctx.restore();
  }

  function move(e: React.PointerEvent<HTMLCanvasElement>) {
    if (!stroke.current || !baseImg) return;
    const s = stroke.current;
    const p = point(e);
    if (s.mode === 'hand') {
      const stage = stageRef.current;
      if (stage && s.scroll) {
        stage.scrollLeft = s.scroll.l - (e.clientX - e.clientX); // 保持兼容
        const dx = p.x - s.start.x;
        const dy = p.y - s.start.y;
        stage.scrollLeft = s.scroll.l - dx * zoom;
        stage.scrollTop = s.scroll.t - dy * zoom;
      }
      return;
    }
    if (s.mode === 'move') {
      const dx = (p.x - s.last.x) / W;
      const dy = (p.y - s.last.y) / H;
      setText((t) => ({ ...t, x: Math.min(1, Math.max(0, t.x + dx)), y: Math.min(1, Math.max(0, t.y + dy)) }));
      s.last = p;
      return;
    }
    if (s.mode === 'clone') {
      const c = s.layerId ? rasterCanvases.current.get(s.layerId) : null;
      const ctx = c?.getContext('2d');
      if (ctx) {
        ctx.save();
        clipSelection(ctx);
        cloneAt(ctx, s.last, p);
        ctx.restore();
        s.last = p;
        setTick((t) => t + 1);
      }
      return;
    }
    if (s.mode === 'pen' || s.mode === 'path') {
      const c = s.layerId ? rasterCanvases.current.get(s.layerId) : null;
      const ctx = c?.getContext('2d');
      if (ctx) {
        ctx.save();
        clipSelection(ctx);
        ctx.globalAlpha = opacity / 100;
        ctx.strokeStyle = fg;
        ctx.lineWidth = Math.max(1, size / 5);
        ctx.lineCap = 'round';
        ctx.beginPath();
        ctx.moveTo(s.last.x, s.last.y);
        ctx.lineTo(p.x, p.y);
        ctx.stroke();
        ctx.restore();
        s.last = p;
        setTick((t) => t + 1);
      }
      return;
    }
    if (s.mode === 'brush' || s.mode === 'eraser' || s.mode === 'blur' || s.mode === 'dodge' || s.mode === 'heal') {
      const c = s.layerId ? rasterCanvases.current.get(s.layerId) : null;
      const ctx = c?.getContext('2d');
      if (ctx) {
        ctx.save();
        clipSelection(ctx);
        paintAt(ctx, s.mode, s.last, p);
        ctx.restore();
        s.last = p;
        setTick((t) => t + 1);
      }
      return;
    }
    if (s.mode === 'lasso') {
      s.points.push(p);
      setPreview({ kind: 'line', a: s.start, b: p });
      return;
    }
    if (s.mode === 'shape' || s.mode === 'crop' || s.mode === 'marquee') {
      setPreview({ kind: 'rect', rect: rectFrom(s.start, p) });
      return;
    }
    if (s.mode === 'gradient') setPreview({ kind: 'line', a: s.start, b: p });
  }

  function end(e: React.PointerEvent<HTMLCanvasElement>) {
    const s = stroke.current;
    stroke.current = null;
    if (!s || !baseImg) return;
    const p = point(e);
    if (s.mode === 'shape') {
      const l = s.layerId ? rasterCanvases.current.get(s.layerId) : null;
      const ctx = l?.getContext('2d');
      const r = rectFrom(s.start, p);
      if (ctx && r.w > 1 && r.h > 1) {
        ctx.save();
        clipSelection(ctx);
        ctx.globalCompositeOperation = 'source-over';
        ctx.globalAlpha = opacity / 100;
        ctx.strokeStyle = fg;
        ctx.lineWidth = Math.max(1, size / 4);
        ctx.strokeRect(r.x, r.y, r.w, r.h);
        ctx.restore();
      }
      setTick((t) => t + 1);
    } else if (s.mode === 'gradient') {
      const l = activeRaster();
      if (l) {
        snapshot(l.id);
        const ctx = l.canvas.getContext('2d')!;
        const g = ctx.createLinearGradient(s.start.x, s.start.y, p.x, p.y);
        g.addColorStop(0, fg);
        g.addColorStop(1, bg);
        ctx.save();
        clipSelection(ctx);
        ctx.globalAlpha = opacity / 100;
        ctx.fillStyle = g;
        ctx.fillRect(0, 0, W, H);
        ctx.restore();
        setTick((t) => t + 1);
      }
    } else if (s.mode === 'crop') {
      const r = rectFrom(s.start, p);
      setCropRect(r.w > 2 && r.h > 2 ? r : null);
    } else if (s.mode === 'marquee') {
      const r = rectFrom(s.start, p);
      setSelection(r.w > 2 && r.h > 2 ? { kind: 'rect', ...r } : null);
    } else if (s.mode === 'lasso') {
      if (s.points.length > 4) setSelection({ kind: 'poly', points: s.points });
    }
    setPreview(null);
  }

  function undo() {
    const last = hist[hist.length - 1];
    if (!last) return;
    const c = rasterCanvases.current.get(last.id);
    if (!c) return;
    const cur = c.toDataURL('image/png');
    setRedo((r) => [...r, { id: last.id, url: cur }]);
    const img = new Image();
    img.onload = () => {
      const ctx = c.getContext('2d')!;
      ctx.clearRect(0, 0, c.width, c.height);
      ctx.drawImage(img, 0, 0);
      setTick((t) => t + 1);
    };
    img.src = last.url;
    setHist((h) => h.slice(0, -1));
  }

  function redoLast() {
    const item = redo[redo.length - 1];
    if (!item) return;
    const c = rasterCanvases.current.get(item.id);
    if (!c) return;
    setHist((h) => [...h, { id: item.id, url: c.toDataURL('image/png') }]);
    const img = new Image();
    img.onload = () => {
      const ctx = c.getContext('2d')!;
      ctx.clearRect(0, 0, c.width, c.height);
      ctx.drawImage(img, 0, 0);
      setTick((t) => t + 1);
    };
    img.src = item.url;
    setRedo((r) => r.slice(0, -1));
  }

  function applyCrop() {
    if (!cropRect || !baseImg) return;
    const full = flatten();
    const out = document.createElement('canvas');
    out.width = Math.max(1, Math.round(cropRect.w));
    out.height = Math.max(1, Math.round(cropRect.h));
    out
      .getContext('2d')!
      .drawImage(full, -cropRect.x, -cropRect.y);
    const url = out.toDataURL('image/png');
    const img = new Image();
    img.onload = () => {
      setBaseImg(img);
      setRasters([]);
      rasterCanvases.current.clear();
      setText((t) => ({ ...t, on: false }));
      setCropRect(null);
      setSelection(null);
      setHist([]);
      setRedo([]);
      say(`已裁剪为 ${out.width}×${out.height}`);
    };
    img.src = url;
  }

  function reset() {
    setAdjust(DEFAULT_ADJUST);
    setColorOn(true);
    setBaseOn(true);
    setText({ on: false, value: '字幕文字', color: '#ffffff', size: 42, x: 0.5, y: 0.82 });
    setRasters([]);
    rasterCanvases.current.clear();
    setHist([]);
    setRedo([]);
    setSelection(null);
    setCropRect(null);
    setActiveLayer('color');
    say('已恢复初始状态');
  }

  async function saveCopy(): Promise<string | null> {
    if (!projectId || !baseImg) {
      say('先从左边的素材库选一张图片');
      return null;
    }
    setSaving(true);
    try {
      const c = flatten();
      const b64 = c.toDataURL('image/png').split(',')[1];
      const assetId = await uploadPng(projectId, b64, `edited-${Date.now()}.png`);
      say(`已导出为新素材 · ${assetId.slice(0, 14)}`);
      onSaved();
      return assetId;
    } catch (e) {
      say(`导出失败：${String((e as Error).message ?? e)}`);
      return null;
    } finally {
      setSaving(false);
    }
  }

  /** 把当前 P 图状态写成真正的分层 PSD（P 图 → Photoshop 往返）。 */
  async function savePsd(): Promise<string | null> {
    if (!projectId || !baseImg || !image) {
      say('先从左边的素材库选一张图片');
      return null;
    }
    if (W * H > 8192 * 8192) {
      say('画布超过 8192px，PSD 保存会失败');
      return null;
    }
    setSaving(true);
    try {
      const layers: AdobePsdLayerInput[] = [];
      if (baseOn) {
        const c = document.createElement('canvas');
        const size = drawPhotoBase(c, baseImg, adjust, colorOn, Math.max(W, H));
        if (!size) throw new Error('画布创建失败');
        layers.push({
          name: colorOn ? '底图 · 已调色' : '底图',
          visible: true,
          opacity: 255,
          blend: 'norm',
          left: 0,
          top: 0,
          width: size.w,
          height: size.h,
          png_base64: pngBase64(c),
        });
      }
      for (const r of rasters) {
        const c = rasterCanvases.current.get(r.id);
        if (!c) continue;
        layers.push({
          name: r.name,
          visible: r.visible,
          opacity: Math.max(0, Math.min(255, Math.round((r.opacity / 100) * 255))),
          blend: cssBlendToPsd(r.blend),
          left: 0,
          top: 0,
          width: c.width,
          height: c.height,
          png_base64: pngBase64(c),
        });
      }
      if (text.on && text.value.trim()) {
        const c = document.createElement('canvas');
        c.width = W;
        c.height = H;
        drawPhotoText(c, W, H, text);
        layers.push({
          name: '文字',
          visible: true,
          opacity: 255,
          blend: 'norm',
          left: 0,
          top: 0,
          width: W,
          height: H,
          png_base64: pngBase64(c),
        });
      }
      if (layers.length === 0) throw new Error('没有可保存的图层');
      const bytes = layers.reduce((sum, layer) => sum + layer.png_base64.length, 0);
      if (bytes > 40 * 1024 * 1024) {
        throw new Error('图层数据超过 40MB，先降低画布尺寸或合并图层');
      }
      const stamp = new Date()
        .toLocaleString('sv-SE', { hour12: false })
        .replace(/[: ]/g, '-');
      const response = await adobeApi.savePsd(projectId, {
        filename: `P图作品-${stamp}.psd`,
        width: W,
        height: H,
        layers,
      });
      say(`已保存 PSD · ${response.data.filename}`);
      onSaved();
      return response.data.asset_id;
    } catch (e) {
      say(`保存 PSD 失败：${String((e as Error).message ?? e)}`);
      return null;
    } finally {
      setSaving(false);
    }
  }

  const activeRasterLayer = rasters.find((r) => r.id === activeLayer) ?? null;
  const blend = activeRasterLayer?.blend ?? 'source-over';
  const activeOpacity = activeRasterLayer?.opacity ?? opacity;

  function setBlend(v: GlobalCompositeOperation) {
    if (!activeRasterLayer) return;
    setRasters((rs) => rs.map((r) => (r.id === activeRasterLayer.id ? { ...r, blend: v } : r)));
  }
  function setLayerOpacity(v: number) {
    if (!activeRasterLayer) return;
    setRasters((rs) => rs.map((r) => (r.id === activeRasterLayer.id ? { ...r, opacity: v } : r)));
  }
  function deleteLayer() {
    if (!activeRasterLayer) return;
    rasterCanvases.current.delete(activeRasterLayer.id);
    setRasters((rs) => rs.filter((r) => r.id !== activeRasterLayer.id));
    setActiveLayer('color');
  }

  const layerRows = useMemo(() => {
    const rows: { id: string; name: string; visible: boolean; opacity: number; kind: string }[] = [];
    if (text.on || text.value) rows.push({ id: 'text', name: '文字', visible: text.on, opacity: 100, kind: 'text' });
    for (const r of [...rasters].reverse()) rows.push({ id: r.id, name: r.name, visible: r.visible, opacity: r.opacity, kind: 'raster' });
    rows.push({ id: 'color', name: colorOn ? '调色 · 已启用' : '调色', visible: colorOn, opacity: 100, kind: 'adjust' });
    rows.push({ id: 'base', name: '背景', visible: baseOn, opacity: 100, kind: 'base' });
    return rows;
  }, [rasters, text, colorOn, baseOn]);

  function toggleRow(id: string) {
    if (id === 'text') setText((t) => ({ ...t, on: !t.on }));
    else if (id === 'color') setColorOn((v) => !v);
    else if (id === 'base') setBaseOn((v) => !v);
    else setRasters((rs) => rs.map((r) => (r.id === id ? { ...r, visible: !r.visible } : r)));
  }

  // ---------------------------------------------------------------- 菜单动作
  // 取当前要处理的画布：有选中栅格就在栅格上，否则新建一个（把底图铺进去）
  function filterTarget(): { canvas: HTMLCanvasElement; id: string } | null {
    if (!image) return null;
    if (activeRasterLayer) {
      const c = rasterCanvases.current.get(activeRasterLayer.id);
      if (c) return { canvas: c, id: activeRasterLayer.id };
    }
    const l = addRaster('滤镜图层');
    if (!l) return null;
    const ctx = l.canvas.getContext('2d')!;
    if (baseImg) ctx.drawImage(baseImg, 0, 0);
    return { canvas: l.canvas, id: l.id };
  }

  function applyFilter(kind: string) {
    const t = filterTarget();
    if (!t) {
      say('先打开一张图');
      return;
    }
    snapshot(t.id);
    const c = t.canvas;
    const ctx = c.getContext('2d')!;
    const img = ctx.getImageData(0, 0, c.width, c.height);
    const d = img.data;
    const src = new Uint8ClampedArray(d);
    const px = (x: number, y: number) => (y * c.width + x) * 4;
    if (kind === 'gray') {
      for (let i = 0; i < d.length; i += 4) {
        const v = Math.round(d[i] * 0.299 + d[i + 1] * 0.587 + d[i + 2] * 0.114);
        d[i] = d[i + 1] = d[i + 2] = v;
      }
    } else if (kind === 'invert') {
      for (let i = 0; i < d.length; i += 4) {
        d[i] = 255 - d[i];
        d[i + 1] = 255 - d[i + 1];
        d[i + 2] = 255 - d[i + 2];
      }
    } else if (kind === 'pixelate') {
      const b = Math.max(6, Math.round(Math.min(c.width, c.height) * 0.02));
      for (let y = 0; y < c.height; y += b) {
        for (let x = 0; x < c.width; x += b) {
          const i = px(Math.min(c.width - 1, x), Math.min(c.height - 1, y));
          for (let yy = y; yy < Math.min(c.height, y + b); yy += 1) {
            for (let xx = x; xx < Math.min(c.width, x + b); xx += 1) {
              const j = px(xx, yy);
              d[j] = src[i];
              d[j + 1] = src[i + 1];
              d[j + 2] = src[i + 2];
            }
          }
        }
      }
    } else if (kind === 'emboss' || kind === 'edges' || kind === 'sketch') {
      const lum = (i: number) => src[i] * 0.299 + src[i + 1] * 0.587 + src[i + 2] * 0.114;
      for (let y = 1; y < c.height - 1; y += 1) {
        for (let x = 1; x < c.width - 1; x += 1) {
          const i = px(x, y);
          const a = lum(px(x - 1, y - 1));
          const dd = lum(px(x + 1, y + 1));
          let v: number;
          if (kind === 'emboss') v = 128 + (a - dd) * 0.6;
          else if (kind === 'edges') v = 255 - Math.min(255, Math.abs(a - dd) * 2);
          else v = 255 - Math.min(255, Math.abs(a - dd) * 3);
          d[i] = d[i + 1] = d[i + 2] = Math.max(0, Math.min(255, v));
        }
      }
    } else if (kind === 'oil') {
      const levels = 6;
      for (let i = 0; i < d.length; i += 4) {
        d[i] = Math.round((Math.round((d[i] / 255) * levels) / levels) * 255);
        d[i + 1] = Math.round((Math.round((d[i + 1] / 255) * levels) / levels) * 255);
        d[i + 2] = Math.round((Math.round((d[i + 2] / 255) * levels) / levels) * 255);
      }
    } else if (kind === 'blur' || kind === 'sharpen') {
      const tmp = document.createElement('canvas');
      tmp.width = c.width;
      tmp.height = c.height;
      const tctx = tmp.getContext('2d')!;
      tctx.filter = kind === 'blur' ? 'blur(3px)' : 'contrast(1.25)';
      tctx.drawImage(c, 0, 0);
      tctx.filter = 'none';
      ctx.clearRect(0, 0, c.width, c.height);
      ctx.drawImage(tmp, 0, 0);
      setTick((t2) => t2 + 1);
      setMenu(null);
      say(kind === 'blur' ? '已应用：高斯模糊' : '已应用：锐化');
      return;
    }
    ctx.putImageData(img, 0, 0);
    setTick((t2) => t2 + 1);
    dayLog(kind);
    setMenu(null);
  }

  function dayLog(kind: string) {
    const labels: Record<string, string> = {
      gray: '去色',
      invert: '反相',
      pixelate: '像素化',
      emboss: '浮雕效果',
      edges: '查找边缘',
      sketch: '素描',
      oil: '油画',
    };
    say(`已应用滤镜：${labels[kind] ?? kind}`);
  }

  // 3D：把当前图层复制成带厚度的凸出图层 / 旋转 / 删除
  function extrude3d() {
    const t = filterTarget();
    if (!t) return;
    snapshot(t.id);
    const c = t.canvas;
    const ctx = c.getContext('2d')!;
    const src = document.createElement('canvas');
    src.width = c.width;
    src.height = c.height;
    src.getContext('2d')!.drawImage(c, 0, 0);
    ctx.clearRect(0, 0, c.width, c.height);
    const depth = Math.max(8, Math.round(Math.min(c.width, c.height) * 0.025));
    for (let i = depth; i > 0; i -= 1) {
      ctx.globalAlpha = 0.1 + (1 - i / depth) * 0.12;
      ctx.drawImage(src, i, i);
    }
    ctx.globalAlpha = 1;
    ctx.drawImage(src, 0, 0);
    setTick((t2) => t2 + 1);
    setMenu(null);
    say('3D 凸出：已生成 45° 厚度，可继续调图层透明度');
  }

  function rotate3d(deg: number) {
    const t = filterTarget();
    if (!t) return;
    snapshot(t.id);
    const c = t.canvas;
    const ctx = c.getContext('2d')!;
    const src = document.createElement('canvas');
    src.width = c.width;
    src.height = c.height;
    src.getContext('2d')!.drawImage(c, 0, 0);
    ctx.clearRect(0, 0, c.width, c.height);
    ctx.save();
    ctx.translate(c.width / 2, c.height / 2);
    ctx.rotate((deg * Math.PI) / 180);
    ctx.drawImage(src, -c.width / 2, -c.height / 2);
    ctx.restore();
    setTick((t2) => t2 + 1);
    setMenu(null);
    say(`3D 旋转：${deg}°`);
  }

  // 图层顺序 / 拼合
  function moveLayer(dir: -1 | 1) {
    if (!activeRasterLayer) return;
    setRasters((rs) => {
      const i = rs.findIndex((r) => r.id === activeRasterLayer.id);
      const j = i + dir;
      if (i < 0 || j < 0 || j >= rs.length) return rs;
      const next = [...rs];
      [next[i], next[j]] = [next[j], next[i]];
      return next;
    });
    say(dir < 0 ? '图层下移一层' : '图层上移一层');
  }

  function flattenImage() {
    if (!baseImg) return;
    const c = document.createElement('canvas');
    c.width = W;
    c.height = H;
    const ctx = c.getContext('2d')!;
    ctx.drawImage(baseImg, 0, 0);
    for (const r of rasters) {
      if (!r.visible) continue;
      const rc = rasterCanvases.current.get(r.id);
      if (!rc) continue;
      ctx.globalAlpha = r.opacity / 100;
      ctx.globalCompositeOperation = r.blend;
      ctx.drawImage(rc, 0, 0);
    }
    ctx.globalAlpha = 1;
    ctx.globalCompositeOperation = 'source-over';
    const img = new Image();
    img.onload = () => {
      setBaseImg(img);
      setRasters([]);
      rasterCanvases.current.clear();
      setActiveLayer('color');
      setBaseOn(true);
      setTick((t) => t + 1);
      say('已拼合图层（文字图层保留）');
    };
    img.src = c.toDataURL('image/png');
    setMenu(null);
  }

  async function importCanvas(c: HTMLCanvasElement, name: string) {
    if (!projectId) return;
    const b64 = c.toDataURL('image/png').split(',')[1];
    const assetId = await uploadPng(projectId, b64, name);
    onSaved();
    say(`已导出为新素材 · ${assetId.slice(0, 14)}`);
  }

  async function contactSheet() {
    if (!baseImg) return;
    const c = flatten();
    const out = document.createElement('canvas');
    out.width = Math.max(1, Math.round(c.width * 0.5)) * 2;
    out.height = Math.max(1, Math.round(c.height * 0.5)) * 2;
    const ctx = out.getContext('2d')!;
    const w = out.width / 2;
    const h = out.height / 2;
    ctx.drawImage(c, 0, 0, w, h);
    ctx.drawImage(c, w, 0, w, h);
    ctx.drawImage(c, 0, h, w, h);
    ctx.drawImage(c, w, h, w, h);
    try {
      await importCanvas(out, `contact-sheet-${Date.now()}.png`);
    } catch (e) {
      say(`联系表导出失败：${String((e as Error).message ?? e)}`);
    }
    setMenu(null);
  }

  function lensCorrect() {
    const t = filterTarget();
    if (!t) return;
    snapshot(t.id);
    const c = t.canvas;
    const ctx = c.getContext('2d')!;
    const src = document.createElement('canvas');
    src.width = c.width;
    src.height = c.height;
    src.getContext('2d')!.drawImage(c, 0, 0);
    ctx.clearRect(0, 0, c.width, c.height);
    const s = 1.02;
    ctx.drawImage(src, -(c.width * (s - 1)) / 2, -(c.height * (s - 1)) / 2, c.width * s, c.height * s);
    setTick((t2) => t2 + 1);
    setMenu(null);
    say('镜头校正：已按中心 2% 轻微校正');
  }

  function editText() {
    const v = window.prompt('文字内容', text.value);
    if (v == null) return;
    setText((t) => ({ ...t, value: v, on: true }));
    setTool('text');
    setMenu(null);
  }

  function menuItems(name: string): { label: string; run: () => void; disabled?: boolean; sep?: boolean }[] {
    // 菜单名带快捷键提示（文件(F)），逻辑里统一按前缀匹配
    const key = name.replace(/\(.*\)$/, '');
    switch (key) {
      case '文件':
        return [
          { label: '保存为 PSD…', run: () => { void savePsd(); } },
          { label: '导出为新素材', run: saveCopy, disabled: !image },
          { label: '返回剪辑', run: () => onBack?.() },
          { label: '关闭', run: () => onBack?.(), sep: true },
        ];
      case '编辑':
        return [
          { label: '撤销  Ctrl+Z', run: undo, disabled: hist.length === 0 },
          { label: '重做  Ctrl+Shift+Z', run: redoLast, disabled: redo.length === 0 },
          { label: '恢复初始状态', run: reset, sep: true },
        ];
      case '图像':
        return [
          { label: '亮度/对比度…', run: () => { setPropTab('adjust'); setMenu(null); } },
          { label: '色相/饱和度…', run: () => { setPropTab('adjust'); setMenu(null); } },
          { label: '自动对比度', run: () => { setAdjust((a) => ({ ...a, contrast: Math.min(200, a.contrast + 12) })); setMenu(null); say('自动对比度：+12'); } },
          { label: '去色', run: () => applyFilter('gray') },
          { label: '反相  Ctrl+I', run: () => applyFilter('invert'), sep: true },
          { label: `图像大小：${W} × ${H} px`, run: () => say(`${W} × ${H} 像素，72 ppi`), sep: true },
          { label: '裁剪到选区', run: () => {
            if (selection?.kind === 'rect') {
              setCropRect({ x: selection.x, y: selection.y, w: selection.w, h: selection.h });
              setTimeout(() => applyCrop(), 0);
            } else {
              say('先用矩形选框工具框一个区域');
            }
            setMenu(null);
          } },
        ];
      case '图层':
        return [
          { label: '新建图层', run: () => { addRaster(); setMenu(null); } },
          { label: '向上移动一层', run: () => { moveLayer(1); setMenu(null); }, disabled: !activeRasterLayer },
          { label: '向下移动一层', run: () => { moveLayer(-1); setMenu(null); }, disabled: !activeRasterLayer },
          { label: '拼合图像', run: flattenImage },
          { label: '删除图层', run: () => { deleteLayer(); setMenu(null); }, disabled: !activeRasterLayer },
          { label: '复制图层', run: () => {
            if (!activeRasterLayer) return;
            const src = rasterCanvases.current.get(activeRasterLayer.id);
            const l = addRaster(`${activeRasterLayer.name} 拷贝`);
            if (l && src) l.canvas.getContext('2d')!.drawImage(src, 0, 0);
            setMenu(null);
          }, disabled: !activeRasterLayer },
        ];
      case '选择':
        return [
          { label: '全选  Ctrl+A', run: () => { setSelection({ kind: 'rect', x: 0, y: 0, w: W, h: H }); setMenu(null); } },
          { label: '取消选择  Ctrl+D', run: () => { setSelection(null); setMenu(null); } },
          { label: '反选', run: () => {
            if (selection?.kind === 'rect') {
              setSelection({ kind: 'rect', x: 0, y: 0, w: W, h: H });
              say('已反选（矩形选区按整幅处理）');
            } else {
              say('先框一个选区');
            }
            setMenu(null);
          } },
          { label: '应用裁剪', run: () => { applyCrop(); setMenu(null); }, disabled: !cropRect },
        ];
      case '滤镜':
        return [
          { label: '高斯模糊', run: () => applyFilter('blur') },
          { label: '锐化', run: () => applyFilter('sharpen') },
          { label: '像素化…', run: () => applyFilter('pixelate') },
          { label: '浮雕效果', run: () => applyFilter('emboss') },
          { label: '查找边缘', run: () => applyFilter('edges') },
          { label: '油画', run: () => applyFilter('oil') },
          { label: '素描', run: () => applyFilter('sketch') },
          { label: '相机模糊（提高柔化）', run: () => setAdjust((a) => ({ ...a, blur: Math.min(30, a.blur + 2) })), sep: true },
          { label: '降低柔化', run: () => setAdjust((a) => ({ ...a, blur: Math.max(0, a.blur - 2) })) },
        ];
      case '视图':
        return [
          { label: '放大  Ctrl++', run: () => setZoom((z) => Math.min(8, z * 1.25)) },
          { label: '缩小  Ctrl+-', run: () => setZoom((z) => Math.max(0.02, z / 1.25)) },
          { label: '适合窗口  Ctrl+0', run: fit },
          { label: '实际像素 100%', run: () => setZoom(1) },
        ];
      case '窗口':
        return [
          { label: '颜色/色板/渐变', run: () => setColorTab('color') },
          { label: '图层/通道/路径', run: () => setLayerTab('layers') },
          { label: '属性/调整/库', run: () => setPropTab('adjust') },
        ];
      case '文字':
        return [
          { label: '新建文字图层', run: () => { setText((t) => ({ ...t, on: true })); setTool('text'); setMenu(null); } },
          { label: '编辑文字内容…', run: editText },
          { label: '字号增大', run: () => setText((t) => ({ ...t, size: Math.min(240, t.size + 4) })) },
          { label: '字号减小', run: () => setText((t) => ({ ...t, size: Math.max(8, t.size - 4) })) },
          { label: '文字颜色：白', run: () => { setText((t) => ({ ...t, color: '#ffffff' })); setMenu(null); } },
          { label: '文字颜色：黑', run: () => { setText((t) => ({ ...t, color: '#000000' })); setMenu(null); } },
          { label: text.on ? '隐藏文字图层' : '显示文字图层', run: () => { setText((t) => ({ ...t, on: !t.on })); setMenu(null); }, sep: true },
          { label: '删除文字图层', run: () => { setText((t) => ({ ...t, on: false, value: '' })); setMenu(null); } },
        ];
      case '3D':
        return [
          { label: '从当前图层新建 3D 凸出', run: extrude3d },
          { label: '3D 旋转 +15°', run: () => rotate3d(15) },
          { label: '3D 旋转 -15°', run: () => rotate3d(-15) },
          { label: '恢复平面（删除 3D 效果）', run: () => { if (activeRasterLayer) { snapshot(activeRasterLayer.id); } setMenu(null); say('用 Ctrl+Z 可撤销 3D 效果'); }, sep: true },
          { label: '渲染 3D 图层（提示）', run: () => say('3D 是位图模拟：需要真实模型请在外部工具完成后导入'), disabled: true },
        ];
      case '增效工具':
        return [
          { label: '图像处理器（导出当前视图）', run: () => { void saveCopy(); setMenu(null); } },
          { label: '联系表 II（2×2 拼图）', run: () => { void contactSheet(); } },
          { label: '镜头校正', run: lensCorrect },
        ];
      case '帮助':
        return [
          { label: '快捷键：B 画笔 / E 橡皮 / M 选框 / T 文字 / V 移动 / Z 缩放 / H 抓手', run: () => say('快捷键：B 画笔 · E 橡皮 · M 选框 · T 文字 · V 移动 · Z 缩放 · H 抓手 · Ctrl+Z 撤销') },
        ];
      default:
        return [{ label: `暂无动作：${name}`, run: () => say('这个菜单没有可用动作'), disabled: true }];
    }
  }

  // ---------------------------------------------------------------- Agent 命令通道
  // 把当前文档压成给模型看的快照（不含画布像素，避免上下文爆掉）
  const photoSnapshot = () => ({
    open: true,
    asset_id: image?.asset_id ?? null,
    name: image ? basename(image.rel_path) : null,
    width: W || null,
    height: H || null,
    zoom: Math.round(zoom * 1000) / 1000,
    tool,
    tool_label: TOOLS.find((t) => t.id === tool)?.label ?? tool,
    options: { size, opacity, angle, fg, bg, blend, sample_all: sampleAll, protect },
    adjust,
    color_on: colorOn,
    base_on: baseOn,
    text,
    active_layer: activeLayer,
    layers: layerRows,
    selection,
    crop: cropRect,
    undo: hist.length,
    redo: redo.length,
    load_error: loadError,
  });
  const snapRef = useRef<ReturnType<typeof photoSnapshot> | null>(null);
  snapRef.current = photoSnapshot();

  async function applyPhotoCommand(cmd: {
    command: string;
    args?: Record<string, unknown>;
  }): Promise<unknown> {
    const a = cmd.args ?? {};
    const num = (v: unknown, d: number) => (typeof v === 'number' && Number.isFinite(v) ? v : d);
    const str = (v: unknown) => (typeof v === 'string' ? v : '');
    const bool = (v: unknown, d: boolean) => (typeof v === 'boolean' ? v : d);
    const clampN = (v: unknown, d: number, lo: number, hi: number) =>
      Math.min(hi, Math.max(lo, num(v, d)));
    const extra: Record<string, unknown> = {};

    switch (cmd.command) {
      case 'photo_state':
        return snapRef.current;
      case 'photo_reset':
        reset();
        break;
      case 'photo_undo':
        undo();
        break;
      case 'photo_redo':
        redoLast();
        break;
      case 'photo_select_tool': {
        const t = str(a.tool);
        if (!TOOLS.some((x) => x.id === t)) throw new Error(`没有这个工具: ${t}`);
        setTool(t as Tool);
        break;
      }
      case 'photo_set_option': {
        if (a.size != null) setSize(clampN(a.size, size, 1, 200));
        if (a.opacity != null) {
          const v = clampN(a.opacity, opacity, 1, 100);
          setOpacity(v);
          const id = str(a.layer_id) || activeRasterLayer?.id;
          if (id) setRasters((rs) => rs.map((r) => (r.id === id ? { ...r, opacity: v } : r)));
        }
        if (a.angle != null) setAngle(clampN(a.angle, angle, -180, 180));
        if (typeof a.fg === 'string') setFg(a.fg);
        if (typeof a.bg === 'string') setBg(a.bg);
        if (typeof a.blend === 'string' && BLENDS.some((b) => b.v === a.blend)) {
          setBlend(a.blend as GlobalCompositeOperation);
        }
        if (a.sample_all != null) setSampleAll(bool(a.sample_all, sampleAll));
        if (a.protect != null) setProtect(bool(a.protect, protect));
        break;
      }
      case 'photo_zoom': {
        const mode = str(a.mode);
        if (a.value != null) setZoom(clampN(a.value, zoom, 0.02, 8));
        else if (mode === 'fit') fit();
        else if (mode === 'actual') setZoom(1);
        else if (mode === 'in') setZoom((z) => Math.min(8, z * 1.25));
        else if (mode === 'out') setZoom((z) => Math.max(0.02, z / 1.25));
        break;
      }
      case 'photo_adjust':
        setAdjust((cur) => ({
          brightness: clampN(a.brightness, cur.brightness, 40, 170),
          contrast: clampN(a.contrast, cur.contrast, 40, 170),
          saturate: clampN(a.saturate, cur.saturate, 0, 200),
          hue: clampN(a.hue, cur.hue, -180, 180),
          blur: clampN(a.blur, cur.blur, 0, 30),
        }));
        break;
      case 'photo_color':
        setColorOn(bool(a.on, true));
        break;
      case 'photo_text':
        setText((cur) => ({
          on: a.on != null ? bool(a.on, cur.on) : typeof a.value === 'string' ? true : cur.on,
          value: typeof a.value === 'string' ? a.value : cur.value,
          color: typeof a.color === 'string' ? a.color : cur.color,
          size: clampN(a.size, cur.size, 8, 240),
          x: clampN(a.x, cur.x, 0, 1),
          y: clampN(a.y, cur.y, 0, 1),
        }));
        // 改文字时把属性面板和文字图层切出来，用户能立刻看到/继续改
        setPropTab('props');
        if (a.on !== false) setActiveLayer('text');
        break;
      case 'photo_layer': {
        const action = str(a.action);
        const id = str(a.layer_id) || activeRasterLayer?.id || (activeLayer !== 'base' ? activeLayer : '');
        if (action === 'add') {
          const l = addRaster(str(a.name) || undefined);
          if (!l) throw new Error('先打开一张图片');
          extra.layer_id = l.id;
        } else if (action === 'delete') {
          if (id === 'text') setText((t) => ({ ...t, on: false }));
          else if (id === 'color') setColorOn(false);
          else if (id === 'base') setBaseOn(false);
          else if (id) {
            rasterCanvases.current.delete(id);
            setRasters((rs) => rs.filter((r) => r.id !== id));
            if (activeLayer === id) setActiveLayer('color');
          } else throw new Error('没有可删除的图层');
        } else if (action === 'duplicate') {
          const src = rasterCanvases.current.get(id);
          const name = str(a.name) || `${rasters.find((r) => r.id === id)?.name ?? '图层'} 拷贝`;
          const l = addRaster(name);
          if (l && src) l.canvas.getContext('2d')!.drawImage(src, 0, 0);
          if (l) extra.layer_id = l.id;
        } else if (action === 'visibility') {
          const vis = a.visible == null ? null : bool(a.visible, true);
          if (id === 'text') setText((t) => ({ ...t, on: vis ?? !t.on }));
          else if (id === 'color') setColorOn((v) => vis ?? !v);
          else if (id === 'base') setBaseOn((v) => vis ?? !v);
          else if (id) setRasters((rs) => rs.map((r) => (r.id === id ? { ...r, visible: vis ?? !r.visible } : r)));
        } else if (action === 'opacity') {
          const v = clampN(a.opacity, 100, 0, 100);
          if (id) setRasters((rs) => rs.map((r) => (r.id === id ? { ...r, opacity: v } : r)));
        } else if (action === 'blend') {
          const b = str(a.blend);
          if (!BLENDS.some((x) => x.v === b)) throw new Error(`没有这个混合模式: ${b}`);
          setBlend(b as GlobalCompositeOperation);
          if (id) setRasters((rs) => rs.map((r) => (r.id === id ? { ...r, blend: b as GlobalCompositeOperation } : r)));
        } else if (action === 'reorder') {
          const dir = str(a.direction) === 'down' ? -1 : 1;
          setRasters((rs) => {
            const i = rs.findIndex((r) => r.id === id);
            const j = i + dir;
            if (i < 0 || j < 0 || j >= rs.length) return rs;
            const next = [...rs];
            [next[i], next[j]] = [next[j], next[i]];
            return next;
          });
        } else if (action === 'flatten') {
          flattenImage();
        } else {
          throw new Error(`未知图层动作: ${action}`);
        }
        break;
      }
      case 'photo_select': {
        const action = str(a.action);
        if (action === 'rect') {
          const x = clampN(a.x, 0, 0, W || 1);
          const y = clampN(a.y, 0, 0, H || 1);
          const w = clampN(a.w, 0, 0, Math.max(0, (W || 1) - x));
          const h = clampN(a.h, 0, 0, Math.max(0, (H || 1) - y));
          if (w < 1 || h < 1) throw new Error('选区太小');
          setSelection({ kind: 'rect', x, y, w, h });
        } else if (action === 'all') setSelection({ kind: 'rect', x: 0, y: 0, w: W, h: H });
        else if (action === 'clear') setSelection(null);
        else if (action === 'invert') setSelection({ kind: 'rect', x: 0, y: 0, w: W, h: H });
        break;
      }
      case 'photo_crop': {
        const action = str(a.action);
        if (action === 'set') {
          const x = clampN(a.x, 0, 0, W || 1);
          const y = clampN(a.y, 0, 0, H || 1);
          const w = clampN(a.w, 0, 0, Math.max(0, (W || 1) - x));
          const h = clampN(a.h, 0, 0, Math.max(0, (H || 1) - y));
          if (w < 1 || h < 1) throw new Error('裁剪框太小');
          setCropRect({ x, y, w, h });
        } else if (action === 'apply') applyCrop();
        else if (action === 'clear') setCropRect(null);
        break;
      }
      case 'photo_filter': {
        const kind = str(a.kind);
        if (!['gray', 'invert', 'blur', 'sharpen', 'pixelate', 'emboss', 'edges', 'oil', 'sketch'].includes(kind)) {
          throw new Error(`没有这个滤镜: ${kind}`);
        }
        applyFilter(kind);
        break;
      }
      case 'photo_3d': {
        const action = str(a.action);
        if (action === 'extrude') extrude3d();
        else rotate3d(clampN(a.degrees, 15, -360, 360));
        break;
      }
      case 'photo_export_asset': {
        const aid = await saveCopy();
        if (!aid) throw new Error('导出失败：先确认 P 图里有一张能读的图片');
        extra.asset_id = aid;
        break;
      }
      case 'photo_export_psd': {
        const aid = await savePsd();
        if (!aid) throw new Error('保存 PSD 失败：先确认 P 图里有一张能读的图片');
        extra.asset_id = aid;
        break;
      }
      default:
        throw new Error(`未知的 P 图命令: ${cmd.command}`);
    }

    // 等 React 把状态画到画布上，再把最新快照回给 Agent
    await new Promise<void>((resolve) => {
      requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
    });
    return { ...(snapRef.current ?? {}), ...extra };
  }

  const applyPhotoRef = useRef(applyPhotoCommand);
  applyPhotoRef.current = applyPhotoCommand;

  useEffect(() => {
    if (!image) return;
    setPhotoApi({
      assetId: image.asset_id,
      apply: (cmd) => applyPhotoRef.current(cmd),
    });
    return () => setPhotoApi(null);
  });

  // 快捷键
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement)?.tagName;
      if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') {
        e.preventDefault();
        if (e.shiftKey) redoLast();
        else undo();
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'd') {
        e.preventDefault();
        setSelection(null);
        return;
      }
      if ((e.ctrlKey || e.metaKey) && (e.key === '+' || e.key === '=')) {
        e.preventDefault();
        setZoom((z) => Math.min(8, z * 1.25));
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key === '-') {
        e.preventDefault();
        setZoom((z) => Math.max(0.02, z / 1.25));
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key === '0') {
        e.preventDefault();
        fit();
        return;
      }
      const found = TOOLS.find((t) => t.key.toLowerCase() === e.key.toLowerCase());
      if (found) setTool(found.id);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });

  // 空文档：也保持 PS 外壳，不返回一个空白 div
  if (!image) {
    return (
      <div className="pe" data-testid="photo-editor">
        <div className="pe-menubar">
          {MENUS.map((m) => (
            <span key={m} className="pe-menu-item muted">{m}</span>
          ))}
        </div>
        <div className="pe-options">
          <span className="pe-opt-label">模式：<b>正常</b></span>
          <span className="pe-opt-label">强度：<b>50%</b></span>
          <div className="pe-spacer" />
        </div>
        <div className="pe-body">
          <div className="pe-toolbar">
            {TOOLS.map((t) => (
              <button key={t.id} className="pe-tool" title={`${t.label} (${t.key})`} disabled>
                <ToolIcon id={t.id} />
              </button>
            ))}
          </div>
          <div className="pe-stage" ref={stageRef}>
            <div className="pe-empty-doc">
              <div className="pe-empty-canvas">
                <button className="pe-import" onClick={onBack}>导入图像</button>
              </div>
              <p>从左边的素材库选一张图片，再点画笔进入 P 图。</p>
            </div>
          </div>
          <aside className="pe-panels">
            <div className="pe-panel pe-mini">颜色 / 色板 / 渐变</div>
            <div className="pe-panel pe-mini">属性 / 调整 / 库</div>
            <div className="pe-panel pe-mini">图层 / 通道 / 路径</div>
          </aside>
        </div>
        <div className="pe-status">100% &nbsp; 未打开文档 &nbsp; (RGB/8)</div>
      </div>
    );
  }

  return (
    <div className="pe" data-testid="photo-editor">
      {/* 菜单栏 */}
      <div className="pe-menubar">
        {MENUS.map((m) => (
          <button
            key={m}
            className={`pe-menu-item ${menu === m ? 'on' : ''}`}
            data-guide-id={`photo.menu.${m.replace(/\(.*\)$/, '')}`}
            onMouseDown={(e) => {
              e.preventDefault();
              setMenu(menu === m ? null : m);
            }}
          >
            {m}
          </button>
        ))}
        <div className="pe-spacer" />
        <span className="pe-appname">Adobe Photoshop 风格工作区 · {basename(image.rel_path)}</span>
      </div>
      {menu ? (
        <>
          <div className="pe-menu-overlay" onClick={() => setMenu(null)} />
          <div className="pe-menu" style={{ left: 8 + MENUS.indexOf(menu) * 52 }}>
            {menuItems(menu).map((it, i) => (
              <button
                key={i}
                disabled={it.disabled}
                className={it.sep ? 'sep' : ''}
                data-guide-id={`photo.menu.${menu.replace(/\(.*\)$/, '')}.${i}`}
                onClick={() => {
                  it.run();
                  if (!['滤镜', '视图', '窗口', '文字'].includes(menu.replace(/\(.*\)$/, ''))) setMenu(null);
                }}
              >
                {it.label}
              </button>
            ))}
          </div>
        </>
      ) : null}

      {/* 工具选项栏 */}
      <div className="pe-options">
        <span className="pe-opt-title">{TOOLS.find((t) => t.id === tool)?.label ?? '工具'}</span>
        <label className="pe-opt">
          模式
          <select
            value={blend}
            data-guide-id="photo.option.blend"
            onChange={(e) => setBlend(e.target.value as GlobalCompositeOperation)}
          >
            {BLENDS.map((b) => (
              <option key={b.v} value={b.v}>{b.label}</option>
            ))}
          </select>
        </label>
        <label className="pe-opt">
          强度
          <input
            type="range"
            min={1}
            max={100}
            data-guide-id="photo.option.opacity"
            value={activeRasterLayer ? activeOpacity : opacity}
            onChange={(e) => {
              const v = Number(e.target.value);
              setOpacity(v);
              if (activeRasterLayer) setLayerOpacity(v);
            }}
          />
          <b>{activeRasterLayer ? activeOpacity : opacity}%</b>
        </label>
        {(tool === 'brush' || tool === 'eraser' || tool === 'heal' || tool === 'blur' || tool === 'dodge') ? (
          <label className="pe-opt">
            大小
            <input
              type="range"
              min={1}
              max={200}
              value={size}
              data-guide-id="photo.option.size"
              onChange={(e) => setSize(Number(e.target.value))}
            />
            <b>{size}px</b>
          </label>
        ) : null}
        {tool === 'gradient' ? (
          <label className="pe-opt">
            角度
            <input
              type="range"
              min={-180}
              max={180}
              value={angle}
              data-guide-id="photo.option.angle"
              onChange={(e) => setAngle(Number(e.target.value))}
            />
            <b>{angle}°</b>
          </label>
        ) : null}
        {tool === 'crop' && cropRect ? (
          <button className="pe-btn" data-guide-id="photo.crop.apply" onClick={applyCrop}>
            应用裁剪
          </button>
        ) : null}
        <label className="pe-check">
          <input
            type="checkbox"
            checked={sampleAll}
            data-guide-id="photo.option.sample-all"
            onChange={(e) => setSampleAll(e.target.checked)}
          />
          对所有图层取样
        </label>
        <label className="pe-check">
          <input
            type="checkbox"
            checked={protect}
            data-guide-id="photo.option.protect"
            onChange={(e) => setProtect(e.target.checked)}
          />
          保护细节
        </label>
        <div className="pe-spacer" />
        <button className="pe-btn" data-testid="photo-reset" onClick={reset}>重置</button>
        <button
          className="pe-btn"
          data-testid="photo-save-psd"
          onClick={() => void savePsd()}
          disabled={saving || !image}
          title="保存分层 PSD（Photoshop 可直接打开）"
        >
          保存 PSD
        </button>
        <button className="pe-btn primary" data-testid="photo-save" onClick={saveCopy} disabled={saving}>
          {saving ? '导出中…' : '导出为新素材'}
        </button>
      </div>

      {/* 文档标签 */}
      <div className="pe-tabs">
        <div className="pe-tab on">
          <span>{basename(image.rel_path)} @ {Math.round(zoom * 100)}% (RGB/8) *</span>
          <i onClick={onBack}>×</i>
        </div>
      </div>

      <div className="pe-body">
        {/* 左侧工具栏 */}
        <div className="pe-toolbar">
          {TOOLS.map((t) => (
            <button
              key={t.id}
              className={`pe-tool ${tool === t.id ? 'on' : ''} ${t.sep ? 'sep' : ''}`}
              title={`${t.label} (${t.key})`}
              data-testid={`tool-${t.id}`}
              data-guide-id={`photo.tool.${t.id}`}
              onClick={() => setTool(t.id)}
            >
              <ToolIcon id={t.id} />
            </button>
          ))}
          <div className="pe-tool-fill" />
          <div className="pe-colors" title="前景色 / 背景色">
            <button className="pe-bg" style={{ background: bg }} onClick={() => setBg(fg)} />
            <button className="pe-fg" style={{ background: fg }} onClick={() => setFg(bg)} />
          </div>
          <button className="pe-tool tiny" title="交换前景/背景 (X)" onClick={() => { setFg(bg); setBg(fg); }}>⇄</button>
        </div>

        {/* 画布 */}
        <div
          className="pe-stage"
          ref={stageRef}
          onWheel={(e) => {
            if (!e.ctrlKey && !e.metaKey) return;
            e.preventDefault();
            setZoom((z) => Math.max(0.02, Math.min(8, z * (e.deltaY > 0 ? 0.9 : 1.1))));
          }}
        >
          <div className="pe-canvas-wrap" style={{ width: W * zoom, height: H * zoom }}>
            <canvas
              ref={canvasRef}
              data-testid="photo-canvas"
              style={{ cursor: tool === 'hand' ? 'grab' : tool === 'move' ? 'move' : tool === 'zoom' ? 'zoom-in' : 'crosshair' }}
              onPointerDown={begin}
              onPointerMove={move}
              onPointerUp={end}
              onPointerCancel={end}
            />
          </div>
          {cropRect ? (
            <div className="pe-crop-hint">
              裁剪框 {Math.round(cropRect.w)} × {Math.round(cropRect.h)}
              <button onClick={applyCrop}>回车应用</button>
              <button onClick={() => setCropRect(null)}>取消</button>
            </div>
          ) : null}
        </div>

        {/* 右侧面板 */}
        <aside className="pe-panels" data-testid="photo-layers">
          {/* 颜色 */}
          <div className="pe-panel pe-color">
            <div className="pe-panel-tabs">
              {(['color', 'swatch', 'gradient'] as const).map((k) => (
                <button key={k} className={colorTab === k ? 'on' : ''} onClick={() => setColorTab(k)}>
                  {k === 'color' ? '颜色' : k === 'swatch' ? '色板' : '渐变'}
                </button>
              ))}
            </div>
            {colorTab === 'color' ? (
              <div className="pe-color-body">
                <div className="pe-ramp" />
                <div className="pe-hue" />
                <div className="pe-color-row">
                  <label className="pe-swatch fg" style={{ background: fg }}>
                    <input type="color" value={fg} onChange={(e) => setFg(e.target.value)} />
                  </label>
                  <label className="pe-swatch bg" style={{ background: bg }}>
                    <input type="color" value={bg} onChange={(e) => setBg(e.target.value)} />
                  </label>
                  <input
                    className="pe-hex"
                    value={fg}
                    onChange={(e) => {
                      setFg(e.target.value);
                    }}
                    aria-label="前景色十六进制"
                  />
                </div>
              </div>
            ) : colorTab === 'swatch' ? (
              <div className="pe-swatches">
                {SWATCHES.map((c) => (
                  <button key={c} style={{ background: c }} title={c} onClick={() => setFg(c)} />
                ))}
              </div>
            ) : (
              <div className="pe-gradients">
                <button onClick={() => { setFg('#ffffff'); setBg('#000000'); }}><i style={{ background: 'linear-gradient(90deg,#fff,#000)' }} />前景到背景</button>
                <button onClick={() => { setFg('#000000'); setBg('#ffffff'); }}><i style={{ background: 'linear-gradient(90deg,#000,#fff)' }} />背景到前景</button>
                <button onClick={() => { setFg('#f7768e'); setBg('#7aa2f7'); }}><i style={{ background: 'linear-gradient(90deg,#f7768e,#7aa2f7)' }} />霓虹</button>
              </div>
            )}
          </div>

          {/* 属性 / 调整 / 库 */}
          <div className="pe-panel pe-props">
            <div className="pe-panel-tabs">
              {(['props', 'adjust', 'library'] as const).map((k) => (
                <button key={k} className={propTab === k ? 'on' : ''} data-guide-id={`photo.panel.${k}`} onClick={() => setPropTab(k)}>
                  {k === 'props' ? '属性' : k === 'adjust' ? '调整' : '库'}
                </button>
              ))}
            </div>
            {propTab === 'adjust' ? (
              <div className="pe-sliders">
                {(
                  [
                    ['brightness', '亮度', 40, 170, '%'],
                    ['contrast', '对比度', 40, 170, '%'],
                    ['saturate', '饱和度', 0, 200, '%'],
                    ['hue', '色相', -180, 180, '°'],
                    ['blur', '模糊', 0, 30, 'px'],
                  ] as [keyof typeof adjust, string, number, number, string][]
                ).map(([k, label, min, max, unit]) => (
                  <label key={k}>
                    <span>
                      {label} <b>{adjust[k]}</b>
                      {unit}
                    </span>
                    <input
                      type="range"
                      min={min}
                      max={max}
                      step={k === 'blur' ? 0.5 : 1}
                      value={adjust[k]}
                      data-testid={`adjust-${k}`}
                      onChange={(e) => setAdjust((a) => ({ ...a, [k]: Number(e.target.value) }))}
                    />
                  </label>
                ))}
              </div>
            ) : propTab === 'props' ? (
              <div className="pe-props-body">
                {activeLayer === 'text' || text.on ? (
                  <>
                    <label>
                      <span>文字</span>
                      <input value={text.value} data-testid="text-value" onChange={(e) => setText((t) => ({ ...t, value: e.target.value }))} />
                    </label>
                    <label>
                      <span>字号</span>
                      <input type="range" min={12} max={200} value={text.size} onChange={(e) => setText((t) => ({ ...t, size: Number(e.target.value) }))} />
                      <b>{text.size}px</b>
                    </label>
                    <label>
                      <span>颜色</span>
                      <input type="color" value={text.color} onChange={(e) => setText((t) => ({ ...t, color: e.target.value }))} />
                    </label>
                    <p className="pe-help">在画布上点一下定位；用移动工具拖动。</p>
                  </>
                ) : (
                  <>
                    <p className="pe-help">当前工具：<b>{TOOLS.find((t) => t.id === tool)?.label}</b></p>
                    <p className="pe-help">快捷键：B 画笔 · E 橡皮 · M 选框 · T 文字 · V 移动 · Z 缩放 · H 抓手</p>
                    <p className="pe-help">Ctrl+Z 撤销 · Ctrl+Shift+Z 重做 · Ctrl+D 取消选择</p>
                  </>
                )}
              </div>
            ) : (
              <div className="pe-library">
                <p className="pe-help">库：工作流 / 预设</p>
                <button onClick={() => { setFg('#e0b570'); setBg('#1b2434'); }}>雨夜霓虹</button>
                <button onClick={() => { setFg('#9ece6a'); setBg('#182a20'); }}>冷调雨夜</button>
                <button onClick={() => { setFg('#f7768e'); setBg('#2a1a21'); }}>暖调回忆</button>
              </div>
            )}
          </div>

          {/* 图层 */}
          <div className="pe-panel pe-layers">
            <div className="pe-panel-tabs">
              {(['layers', 'channels', 'paths'] as const).map((k) => (
                <button key={k} className={layerTab === k ? 'on' : ''} onClick={() => setLayerTab(k)}>
                  {k === 'layers' ? '图层' : k === 'channels' ? '通道' : '路径'}
                </button>
              ))}
            </div>
            {layerTab === 'layers' ? (
              <>
                <div className="pe-layer-controls">
                  <select value={blend} onChange={(e) => setBlend(e.target.value as GlobalCompositeOperation)} aria-label="混合模式">
                    {BLENDS.map((b) => (
                      <option key={b.v} value={b.v}>{b.label}</option>
                    ))}
                  </select>
                  <label>
                    不透明度
                    <input
                      type="range"
                      min={0}
                      max={100}
                      value={activeRasterLayer ? activeOpacity : 100}
                      disabled={!activeRasterLayer}
                      onChange={(e) => setLayerOpacity(Number(e.target.value))}
                    />
                    <b>{activeRasterLayer ? activeOpacity : 100}%</b>
                  </label>
                </div>
                <div className="pe-lock-row">
                  <span>锁定：</span>
                  <i>🔒</i><i>🔒</i><i>🔒</i><i>🔒</i>
                </div>
                <div className="pe-layer-list">
                  {layerRows.map((r) => (
                    <div
                      key={r.id}
                      className={`pe-layer ${activeLayer === r.id ? 'on' : ''}`}
                      onClick={() => setActiveLayer(r.id)}
                      data-guide-id={`photo.layer.${r.id}`}
                      data-testid={r.id === 'base' ? 'layer-base' : r.id === 'color' ? 'layer-color' : r.id === 'text' ? 'layer-text' : undefined}
                    >
                      <button
                        className={`pe-eye ${r.visible ? 'on' : ''}`}
                        data-guide-id={`photo.layer.${r.id}.eye`}
                        onClick={(e) => { e.stopPropagation(); toggleRow(r.id); }}
                        title="显示/隐藏"
                      >
                        {r.visible ? '◉' : '○'}
                      </button>
                      <span className={`pe-layer-thumb ${r.kind}`} />
                      <span className="pe-layer-name">{r.name}</span>
                      <span className="pe-layer-pct">{r.opacity}%</span>
                    </div>
                  ))}
                </div>
                <div className="pe-layer-footer">
                  <button title="链接图层">⛓</button>
                  <button title="添加图层样式">fx</button>
                  <button title="添加蒙版">▣</button>
                  <button title="新建调整图层" onClick={() => { setColorOn(true); setPropTab('adjust'); }}>◐</button>
                  <button title="新建组">▤</button>
                  <button title="新建图层" data-testid="layer-add" data-guide-id="photo.layer.add" onClick={() => addRaster()}>＋</button>
                  <button title="删除图层" data-testid="layer-delete" data-guide-id="photo.layer.delete" onClick={deleteLayer}>🗑</button>
                </div>
              </>
            ) : layerTab === 'channels' ? (
              <div className="pe-props-body">
                <p className="pe-help">RGB / 红 / 绿 / 蓝</p>
                <p className="pe-help">通道面板将在接入 PSD 分层后启用。</p>
              </div>
            ) : (
              <div className="pe-props-body">
                <p className="pe-help">当前文档没有路径。</p>
              </div>
            )}
          </div>
        </aside>
      </div>

      {/* 状态栏 */}
      <div className="pe-status">
        <span>{Math.round(zoom * 100)}%</span>
        <span>{W} 像素 × {H} 像素 (72 ppi)</span>
        <span className="pe-spacer" />
        <span>{seatText(selection, cropRect)}</span>
        <span>RGB/8</span>
      </div>
      {loadError ? <div className="pe-error">{loadError}</div> : null}
    </div>
  );
}

function seatText(selection: Selection | null, crop: Rect | null) {
  if (crop) return `裁剪框 ${Math.round(crop.w)} × ${Math.round(crop.h)}`;
  if (!selection) return '未选择';
  if (selection.kind === 'rect') return `选区 ${Math.round(selection.w)} × ${Math.round(selection.h)}`;
  return `套索选区 ${selection.points.length} 点`;
}
