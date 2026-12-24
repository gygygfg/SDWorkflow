import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type AdobePsdLayerInput, adobeApi } from "../../shared/api/adobe";
import { projectsApi } from "../../shared/api/projects";
import { must } from "../../shared/must";
import "./photo.css";
import { setPhotoApi } from "./photoBridge";
import {
	canvasSize,
	DEFAULT_ADJUST,
	DEFAULT_TEXT,
	drawPhotoBase,
	drawPhotoPath,
	drawPhotoText,
	loadPhotoState,
	type PhotoPath,
	type PhotoRaster,
	type PhotoText,
	type PhotoTextLayer,
	savePhotoState,
} from "./photoRender";
import {
	blurStamp,
	clampRect,
	combineSelection,
	dodgeStamp,
	featherSelection,
	healStamp,
	invertSelection,
	magicWandSelection,
	type Point,
	type Rect,
	type Selection,
	type SelectionMode,
	selectionBounds,
	selectionMaskCanvas,
	strokeSelectionPath,
} from "./photoTools";

/**
 * P 图：按 Photoshop 桌面版风格组织的工作区。
 *
 * 顶层包含菜单栏 / 工具选项栏 / 文档标签 / 工具栏 / 画布 / 面板 / 状态栏。
 * 画笔、橡皮、渐变、形状、文字、选区、魔棒、裁剪、吸管、缩放、抓手、仿制、修复、
 * 模糊、减淡加深、钢笔路径、通道预览与图层管理都作用在真实像素或矢量数据上。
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

function psdBlendToCss(blend: string): GlobalCompositeOperation {
	switch (blend.trim()) {
		case "mul":
			return "multiply";
		case "scrn":
			return "screen";
		case "over":
			return "overlay";
		case "dark":
			return "darken";
		case "lite":
			return "lighten";
		case "diff":
			return "difference";
		case "hLit":
			return "hard-light";
		case "sLit":
			return "soft-light";
		case "div":
			return "color-dodge";
		case "idiv":
			return "color-burn";
		case "lbrn":
			return "multiply";
		case "lddg":
			return "color-dodge";
		default:
			return "source-over";
	}
}

function cssBlendToPsd(blend: GlobalCompositeOperation): string {
	switch (blend) {
		case "multiply":
			return "mul";
		case "screen":
			return "scrn";
		case "overlay":
			return "over";
		case "darken":
			return "dark";
		case "lighten":
			return "lite";
		case "difference":
			return "diff";
		case "hard-light":
			return "hLit";
		case "soft-light":
			return "sLit";
		case "color-dodge":
			return "div";
		case "color-burn":
			return "idiv";
		default:
			return "norm";
	}
}

function pngBase64(canvas: HTMLCanvasElement): string {
	return canvas.toDataURL("image/png").split(",")[1] ?? "";
}

type Tool =
	| "move"
	| "marquee"
	| "lasso"
	| "wand"
	| "crop"
	| "eyedropper"
	| "heal"
	| "brush"
	| "clone"
	| "history"
	| "eraser"
	| "gradient"
	| "blur"
	| "dodge"
	| "pen"
	| "text"
	| "path"
	| "shape"
	| "hand"
	| "zoom";

type PhotoSay = (message: string) => void;

type Raster = {
	id: string;
	name: string;
	visible: boolean;
	opacity: number;
	blend: GlobalCompositeOperation;
	locked?: boolean;
	styleFx?: "none" | "shadow" | "glow";
	group?: string;
	hasMask?: boolean;
};

type HistorySnapshot = {
	adjust: typeof DEFAULT_ADJUST;
	colorOn: boolean;
	baseOn: boolean;
	textLayers: PhotoTextLayer[];
	paths: PhotoPath[];
	rasters: Raster[];
	rasterPngs: Record<string, string>;
	maskPngs: Record<string, string>;
	baseSrc: string;
	selection: Selection | null;
	activeLayer: string;
	activeTextId: string;
	activePathId: string | null;
	channelView: "rgb" | "r" | "g" | "b";
};

type PreviewState = {
	kind: "rect" | "line";
	rect?: Rect;
	a?: Point;
	b?: Point;
	shape?: "rect" | "round" | "ellipse";
	points?: Point[];
};

type StrokeState = {
	mode: Tool;
	start: Point;
	last: Point;
	points: Point[];
	layerId?: string;
	maskEdit?: boolean;
	selectionMode?: SelectionMode;
	scroll?: { l: number; t: number };
	srcCanvas?: HTMLCanvasElement;
	original?: HTMLCanvasElement;
	originalText?: { id: string; x: number; y: number };
	originalPath?: { id: string; points: Point[] };
	burn?: boolean;
	eraseWithBg?: boolean;
};

const TOOLS: { id: Tool; label: string; key: string; sep?: boolean }[] = [
	{ id: "move", label: "移动工具", key: "V" },
	{ id: "marquee", label: "矩形选框工具", key: "M", sep: true },
	{ id: "lasso", label: "套索工具", key: "L" },
	{ id: "wand", label: "快速选择工具", key: "W" },
	{ id: "crop", label: "裁剪工具", key: "C", sep: true },
	{ id: "eyedropper", label: "吸管工具", key: "I" },
	{ id: "heal", label: "污点修复画笔", key: "J" },
	{ id: "brush", label: "画笔工具", key: "B" },
	{ id: "clone", label: "仿制图章工具", key: "S" },
	{ id: "history", label: "历史记录画笔", key: "Y" },
	{ id: "eraser", label: "橡皮擦工具", key: "E" },
	{ id: "gradient", label: "渐变工具", key: "G", sep: true },
	{ id: "blur", label: "模糊工具", key: "R" },
	{ id: "dodge", label: "减淡工具", key: "O" },
	{ id: "pen", label: "钢笔工具", key: "P", sep: true },
	{ id: "text", label: "横排文字工具", key: "T" },
	{ id: "path", label: "路径选择工具", key: "A" },
	{ id: "shape", label: "形状工具", key: "U" },
	{ id: "hand", label: "抓手工具", key: "H", sep: true },
	{ id: "zoom", label: "缩放工具", key: "Z" },
];

const MENUS = [
	"文件(F)",
	"编辑(E)",
	"图像(I)",
	"图层(L)",
	"文字(Y)",
	"选择(S)",
	"滤镜(T)",
	"3D(D)",
	"视图(V)",
	"增效工具",
	"窗口(W)",
	"帮助(H)",
];

const SWATCHES = [
	"#000000",
	"#404040",
	"#808080",
	"#bfbfbf",
	"#ffffff",
	"#7f0000",
	"#ff0000",
	"#ff7f00",
	"#ffff00",
	"#00ff00",
	"#00ffff",
	"#0000ff",
	"#7f00ff",
	"#ff00ff",
	"#7aa2f7",
	"#e0af68",
	"#9ece6a",
	"#f7768e",
];

const BLENDS: { v: GlobalCompositeOperation; label: string }[] = [
	{ v: "source-over", label: "正常" },
	{ v: "multiply", label: "正片叠底" },
	{ v: "screen", label: "滤色" },
	{ v: "overlay", label: "叠加" },
	{ v: "darken", label: "变暗" },
	{ v: "lighten", label: "变亮" },
	{ v: "difference", label: "差值" },
	{ v: "hard-light", label: "强光" },
	{ v: "soft-light", label: "柔光" },
	{ v: "color-dodge", label: "颜色减淡" },
	{ v: "color-burn", label: "颜色加深" },
];

function ToolIcon({ id }: { id: Tool }) {
	const p: Record<string, string> = {
		move: "M12 3v18M3 12h18M12 3l-2 2m2-2 2 2M21 12l-2-2m2 2-2 2M12 21l-2-2m2 2 2-2M3 12l2-2m-2 2 2 2",
		marquee: "M4 4h6M14 4h6M4 20h6M14 20h6M4 4v6M4 14v6M20 4v6M20 14v6",
		lasso:
			"M12 4c4.4 0 8 2.7 8 6s-3.6 6-8 6c-1.6 0-3.1-.4-4.3-1-.9 2-2.7 3-4.7 3 1-1 1.7-2.2 1.7-4.2C4.7 11 7.9 4 12 4Z",
		wand: "M5 19 19 5M15 3l1 2 2 1-2 1-1 2-1-2-2-1 2-1 1-2ZM5 13l1 2 2 1-2 1-1 2-1-2-2-1 2-1 1-2Z",
		crop: "M6 2v14a2 2 0 0 0 2 2h14M2 6h14a2 2 0 0 1 2 2v14",
		eyedropper: "m19 3-3 3M16 6l2 2M14 8l2 2M4 20l1-4 9-9 2 2-9 9-3 2Z",
		heal: "M4 20 20 4M7 8l9 9M9 17l-3 3M17 7l3-3",
		brush: "M4 20c3 0 4-2 5-4l9-9-2-2-9 9c-2 1-3 2-3 6ZM15 4l5 5",
		clone: "M5 21h14M7 17h10v4H7zM9 17V7h6v10M9 7l3-4 3 4",
		history: "M4 12a8 8 0 1 0 2-5M4 4v5h5M12 8v4l3 2",
		eraser: "M4 16 14 6l4 4L8 20H4v-4ZM12 8l4 4",
		gradient: "M4 4h16v16H4zM4 4h16v5H4zM4 9h16v4H4zM4 13h16v3H4zM4 16h16v4H4z",
		blur: "M12 3c4 5 6 8 6 11a6 6 0 0 1-12 0c0-3 2-6 6-11Z",
		dodge:
			"M12 3v2M12 19v2M3 12h2M19 12h2M5.6 5.6l1.4 1.4M17 17l1.4 1.4M18.4 5.6 17 7M7 17l-1.4 1.4M12 8a4 4 0 1 1 0 8 4 4 0 0 1 0-8Z",
		pen: "m12 2 4 7-4 13-4-13 4-7ZM8 9h8",
		text: "M5 5h14M12 5v14M8 19h8",
		path: "M4 4l7 16 2-6 6-2L4 4Z",
		shape: "M4 5h16v14H4z",
		hand: "M8 12V5a1.5 1.5 0 0 1 3 0v6-8a1.5 1.5 0 0 1 3 0v8-6a1.5 1.5 0 0 1 3 0v7-4a1.5 1.5 0 0 1 3 0v7c0 4-2.5 6-6 6h-2c-3 0-5-2-6-4l-2-5a1.5 1.5 0 0 1 2.5-1.7L8 12Z",
		zoom: "M11 4a7 7 0 1 1 0 14 7 7 0 0 1 0-14ZM16 16l5 5M8 11h6M11 8v6",
	};
	return (
		<svg viewBox="0 0 24 24" aria-hidden="true">
			<path
				d={p[id] ?? p.move}
				fill="none"
				stroke="currentColor"
				strokeWidth="1.4"
				strokeLinecap="round"
				strokeLinejoin="round"
			/>
		</svg>
	);
}

function basename(path?: string) {
	if (!path) return "未标题-1";
	const s = path.split("/").pop() ?? path;
	return s;
}

function rectFrom(a: Point, b: Point): Rect {
	return {
		x: Math.min(a.x, b.x),
		y: Math.min(a.y, b.y),
		w: Math.abs(a.x - b.x),
		h: Math.abs(a.y - b.y),
	};
}

function clamp01(v: number) {
	return Math.max(0, Math.min(1, v));
}

function hexLuminance(color: string): number {
	const value = color.trim().replace(/^#/, "");
	const expanded =
		value.length === 3
			? value
					.split("")
					.map((ch) => ch + ch)
					.join("")
			: value;
	if (!/^[0-9a-f]{6}$/i.test(expanded)) return 255;
	const r = parseInt(expanded.slice(0, 2), 16);
	const g = parseInt(expanded.slice(2, 4), 16);
	const b = parseInt(expanded.slice(4, 6), 16);
	return 0.299 * r + 0.587 * g + 0.114 * b;
}

function toTextLayer(
	text: PhotoText,
	id = "text",
	name = "文字",
): PhotoTextLayer {
	return {
		...text,
		id,
		name,
		visible: text.on,
		opacity: 1,
	};
}

function cloneSelection(selection: Selection | null): Selection | null {
	if (!selection) return null;
	if (selection.kind === "rect") return { ...selection };
	if (selection.kind === "poly") {
		return {
			kind: "poly",
			points: selection.points.map((point) => ({ ...point })),
		};
	}
	return {
		kind: "mask",
		mask: new Uint8ClampedArray(selection.mask),
		w: selection.w,
		h: selection.h,
		bounds: { ...selection.bounds },
	};
}

function loadImageElement(src: string): Promise<HTMLImageElement> {
	return new Promise((resolve, reject) => {
		const img = new Image();
		img.onload = () => resolve(img);
		img.onerror = () => reject(new Error("图片解码失败"));
		img.src = src;
	});
}

function cloneCanvas(source: HTMLCanvasElement): HTMLCanvasElement {
	const canvas = document.createElement("canvas");
	canvas.width = source.width;
	canvas.height = source.height;
	canvas.getContext("2d")?.drawImage(source, 0, 0);
	return canvas;
}

function fullMaskCanvas(width: number, height: number): HTMLCanvasElement {
	const canvas = document.createElement("canvas");
	canvas.width = width;
	canvas.height = height;
	const ctx = must(canvas.getContext("2d"));
	ctx.fillStyle = "#fff";
	ctx.fillRect(0, 0, width, height);
	return canvas;
}

function cloneMaskOfSelection(
	selection: Selection,
	width: number,
	height: number,
): HTMLCanvasElement {
	return cloneCanvas(selectionMaskCanvas(selection, width, height));
}

function buildSelectionOverlay(
	selection: Selection,
	width: number,
	height: number,
): HTMLCanvasElement {
	const mask = selectionMaskCanvas(selection, width, height);
	const overlay = document.createElement("canvas");
	overlay.width = width;
	overlay.height = height;
	const ctx = must(overlay.getContext("2d"));
	const tinted = document.createElement("canvas");
	tinted.width = width;
	tinted.height = height;
	const tctx = must(tinted.getContext("2d"));
	tctx.drawImage(mask, 0, 0);
	tctx.globalCompositeOperation = "source-in";
	tctx.fillStyle = "rgba(45,127,249,.18)";
	tctx.fillRect(0, 0, width, height);
	ctx.drawImage(tinted, 0, 0);
	const source = must(mask.getContext("2d")).getImageData(
		0,
		0,
		width,
		height,
	).data;
	const out = ctx.getImageData(0, 0, width, height);
	for (let y = 0; y < height; y += 1) {
		for (let x = 0; x < width; x += 1) {
			const index = (y * width + x) * 4;
			if (source[index + 3] < 128) continue;
			const edge =
				x === 0 ||
				y === 0 ||
				x === width - 1 ||
				y === height - 1 ||
				source[(y * width + x - 1) * 4 + 3] < 128 ||
				source[(y * width + x + 1) * 4 + 3] < 128 ||
				source[((y - 1) * width + x) * 4 + 3] < 128 ||
				source[((y + 1) * width + x) * 4 + 3] < 128;
			if (!edge) continue;
			out.data[index] = 255;
			out.data[index + 1] = 255;
			out.data[index + 2] = 255;
			out.data[index + 3] = 245;
		}
	}
	ctx.putImageData(out, 0, 0);
	return overlay;
}

function selectionSummary(selection: Selection | null) {
	if (!selection) return null;
	if (selection.kind === "mask") {
		return {
			kind: "mask",
			...selection.bounds,
			pixels: selection.mask.reduce(
				(count, value) => count + (value > 127 ? 1 : 0),
				0,
			),
		};
	}
	if (selection.kind === "rect") return { ...selection };
	return { kind: "poly", points: selection.points.map((p) => ({ ...p })) };
}

function distanceToSegment(p: Point, a: Point, b: Point): number {
	const dx = b.x - a.x;
	const dy = b.y - a.y;
	const lenSq = dx * dx + dy * dy;
	if (lenSq <= 1e-6) return Math.hypot(p.x - a.x, p.y - a.y);
	const t = Math.max(
		0,
		Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / lenSq),
	);
	return Math.hypot(p.x - (a.x + dx * t), p.y - (a.y + dy * t));
}

function traceShapePath(
	ctx: CanvasRenderingContext2D,
	rect: Rect,
	shape: "rect" | "round" | "ellipse",
) {
	ctx.beginPath();
	if (shape === "ellipse") {
		ctx.ellipse(
			rect.x + rect.w / 2,
			rect.y + rect.h / 2,
			Math.max(0.5, rect.w / 2),
			Math.max(0.5, rect.h / 2),
			0,
			0,
			Math.PI * 2,
		);
		return;
	}
	if (shape === "round") {
		const r = Math.min(rect.w, rect.h) * 0.18;
		ctx.moveTo(rect.x + r, rect.y);
		ctx.lineTo(rect.x + rect.w - r, rect.y);
		ctx.quadraticCurveTo(rect.x + rect.w, rect.y, rect.x + rect.w, rect.y + r);
		ctx.lineTo(rect.x + rect.w, rect.y + rect.h - r);
		ctx.quadraticCurveTo(
			rect.x + rect.w,
			rect.y + rect.h,
			rect.x + rect.w - r,
			rect.y + rect.h,
		);
		ctx.lineTo(rect.x + r, rect.y + rect.h);
		ctx.quadraticCurveTo(rect.x, rect.y + rect.h, rect.x, rect.y + rect.h - r);
		ctx.lineTo(rect.x, rect.y + r);
		ctx.quadraticCurveTo(rect.x, rect.y, rect.x + r, rect.y);
		ctx.closePath();
		return;
	}
	ctx.rect(rect.x, rect.y, rect.w, rect.h);
}

function maskedRasterSource(
	source: HTMLCanvasElement,
	mask: HTMLCanvasElement | null,
): HTMLCanvasElement {
	if (!mask) return source;
	const out = cloneCanvas(source);
	const ctx = must(out.getContext("2d"));
	ctx.globalCompositeOperation = "destination-in";
	ctx.drawImage(mask, 0, 0, out.width, out.height);
	return out;
}

function drawRasterLayer(
	ctx: CanvasRenderingContext2D,
	layer: Raster,
	source: HTMLCanvasElement,
	mask: HTMLCanvasElement | null,
) {
	const drawSource = maskedRasterSource(source, mask);
	ctx.save();
	ctx.globalAlpha = Math.max(0, Math.min(1, layer.opacity / 100));
	ctx.globalCompositeOperation = layer.blend;
	if (layer.styleFx === "shadow") {
		ctx.shadowColor = "rgba(0,0,0,.72)";
		ctx.shadowBlur = Math.max(6, Math.min(source.width, source.height) * 0.018);
		ctx.shadowOffsetX = Math.max(2, source.width * 0.006);
		ctx.shadowOffsetY = Math.max(3, source.height * 0.008);
	} else if (layer.styleFx === "glow") {
		ctx.shadowColor = "rgba(122,162,247,.9)";
		ctx.shadowBlur = Math.max(8, Math.min(source.width, source.height) * 0.025);
	}
	ctx.drawImage(drawSource, 0, 0, ctx.canvas.width, ctx.canvas.height);
	ctx.restore();
}

function bakeRasterLayer(
	layer: Raster,
	source: HTMLCanvasElement,
	mask: HTMLCanvasElement | null,
): HTMLCanvasElement {
	const out = document.createElement("canvas");
	out.width = source.width;
	out.height = source.height;
	const ctx = must(out.getContext("2d"));
	ctx.save();
	ctx.globalAlpha = 1;
	ctx.globalCompositeOperation = "source-over";
	if (layer.styleFx === "shadow") {
		ctx.shadowColor = "rgba(0,0,0,.72)";
		ctx.shadowBlur = Math.max(6, Math.min(source.width, source.height) * 0.018);
		ctx.shadowOffsetX = Math.max(2, source.width * 0.006);
		ctx.shadowOffsetY = Math.max(3, source.height * 0.008);
	} else if (layer.styleFx === "glow") {
		ctx.shadowColor = "rgba(122,162,247,.9)";
		ctx.shadowBlur = Math.max(8, Math.min(source.width, source.height) * 0.025);
	}
	ctx.drawImage(maskedRasterSource(source, mask), 0, 0);
	ctx.restore();
	return out;
}

function applyChannelIsolation(
	ctx: CanvasRenderingContext2D,
	width: number,
	height: number,
	channel: "r" | "g" | "b",
) {
	const image = ctx.getImageData(0, 0, width, height);
	const data = image.data;
	for (let i = 0; i < data.length; i += 4) {
		if (channel === "r") {
			data[i + 1] = 0;
			data[i + 2] = 0;
		} else if (channel === "g") {
			data[i] = 0;
			data[i + 2] = 0;
		} else {
			data[i] = 0;
			data[i + 1] = 0;
		}
	}
	ctx.putImageData(image, 0, 0);
}

function lensRemap(
	source: HTMLCanvasElement,
	strength: number,
): HTMLCanvasElement {
	const width = source.width;
	const height = source.height;
	const src = must(source.getContext("2d")).getImageData(
		0,
		0,
		width,
		height,
	).data;
	const outCanvas = document.createElement("canvas");
	outCanvas.width = width;
	outCanvas.height = height;
	const outCtx = must(outCanvas.getContext("2d"));
	const outImage = outCtx.createImageData(width, height);
	const out = outImage.data;
	const cx = (width - 1) / 2;
	const cy = (height - 1) / 2;
	const norm = Math.hypot(cx, cy) || 1;
	const k = (Math.max(-100, Math.min(100, strength)) / 100) * 0.45;
	for (let y = 0; y < height; y += 1) {
		for (let x = 0; x < width; x += 1) {
			const nx = (x - cx) / norm;
			const ny = (y - cy) / norm;
			const scale = 1 + k * (nx * nx + ny * ny);
			const sx = Math.max(0, Math.min(width - 1, cx + (x - cx) * scale));
			const sy = Math.max(0, Math.min(height - 1, cy + (y - cy) * scale));
			const x0 = Math.floor(sx);
			const y0 = Math.floor(sy);
			const x1 = Math.min(width - 1, x0 + 1);
			const y1 = Math.min(height - 1, y0 + 1);
			const fx = sx - x0;
			const fy = sy - y0;
			const i00 = (y0 * width + x0) * 4;
			const i10 = (y0 * width + x1) * 4;
			const i01 = (y1 * width + x0) * 4;
			const i11 = (y1 * width + x1) * 4;
			const dst = (y * width + x) * 4;
			for (let c = 0; c < 4; c += 1) {
				const top = src[i00 + c] * (1 - fx) + src[i10 + c] * fx;
				const bottom = src[i01 + c] * (1 - fx) + src[i11 + c] * fx;
				out[dst + c] = Math.round(top * (1 - fy) + bottom * fy);
			}
		}
	}
	outCtx.putImageData(outImage, 0, 0);
	return outCanvas;
}

async function renderSnapshotToCanvas(
	snap: HistorySnapshot,
): Promise<HTMLCanvasElement> {
	const img = await loadImageElement(snap.baseSrc);
	const width = img.naturalWidth || 1;
	const height = img.naturalHeight || 1;
	const out = document.createElement("canvas");
	out.width = width;
	out.height = height;
	const ctx = must(out.getContext("2d"));
	if (snap.baseOn) {
		ctx.save();
		ctx.filter = snap.colorOn
			? `brightness(${snap.adjust.brightness}%) contrast(${snap.adjust.contrast}%) saturate(${snap.adjust.saturate}%) hue-rotate(${snap.adjust.hue}deg) blur(${snap.adjust.blur}px)`
			: "none";
		ctx.drawImage(img, 0, 0, width, height);
		ctx.restore();
	}
	const canvases = new Map<string, HTMLCanvasElement>();
	const masks = new Map<string, HTMLCanvasElement>();
	await Promise.all(
		snap.rasters.map(async (raster) => {
			const canvas = document.createElement("canvas");
			canvas.width = width;
			canvas.height = height;
			const png = snap.rasterPngs[raster.id];
			if (png) {
				try {
					const layerImg = await loadImageElement(png);
					must(canvas.getContext("2d")).drawImage(
						layerImg,
						0,
						0,
						width,
						height,
					);
				} catch {
					// 损坏图层按空层处理
				}
			}
			canvases.set(raster.id, canvas);
			const maskPng = snap.maskPngs[raster.id];
			if (maskPng) {
				try {
					const maskImg = await loadImageElement(maskPng);
					const mask = document.createElement("canvas");
					mask.width = width;
					mask.height = height;
					must(mask.getContext("2d")).drawImage(maskImg, 0, 0, width, height);
					masks.set(raster.id, mask);
				} catch {
					// 损坏蒙版忽略
				}
			}
		}),
	);
	for (const raster of snap.rasters) {
		if (!raster.visible) continue;
		const layerCanvas = canvases.get(raster.id);
		if (layerCanvas) {
			drawRasterLayer(ctx, raster, layerCanvas, masks.get(raster.id) ?? null);
		}
	}
	for (const path of snap.paths) {
		if (path.visible) drawPhotoPath(out, path);
	}
	for (const layer of snap.textLayers) {
		if (!layer.visible || !layer.on || !layer.value.trim()) continue;
		ctx.save();
		ctx.globalAlpha = Math.max(0, Math.min(1, layer.opacity ?? 1));
		drawPhotoText(out, width, height, layer, true);
		ctx.restore();
	}
	return out;
}

async function uploadPng(
	projectId: string,
	b64: string,
	name: string,
): Promise<string> {
	const bin = atob(b64);
	const bytes = new Uint8Array(bin.length);
	for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
	const file = new File([bytes], name, { type: "image/png" });
	const result = await projectsApi.uploadAsset(projectId, file, false);
	return result.data.id;
}

type SavedPhotoState = NonNullable<ReturnType<typeof loadPhotoState>>;

function parseBlendValue(value: unknown): GlobalCompositeOperation {
	if (typeof value === "string" && BLENDS.some((b) => b.v === value)) {
		return value as GlobalCompositeOperation;
	}
	return "source-over";
}

async function loadPsdLayerCanvas(
	layer: PhotoPsdLayer,
	index: number,
	width: number,
	height: number,
	scale: number,
	isCancelled: () => boolean,
	onError: (name: string) => void,
): Promise<{ id: string; canvas: HTMLCanvasElement; raster: Raster }> {
	const canvas = document.createElement("canvas");
	canvas.width = width;
	canvas.height = height;
	try {
		const layerImg = await loadImageElement(layer.pngUrl);
		must(canvas.getContext("2d")).drawImage(
			layerImg,
			layer.left * scale,
			layer.top * scale,
			layerImg.naturalWidth * scale,
			layerImg.naturalHeight * scale,
		);
	} catch {
		if (!isCancelled()) onError(layer.name);
	}
	const id = `psd_${index}`;
	return {
		id,
		canvas,
		raster: {
			id,
			name: layer.name,
			visible: layer.visible,
			opacity: Math.round((layer.opacity / 255) * 100),
			blend: psdBlendToCss(layer.blend),
			styleFx: "none",
		},
	};
}

async function loadPsdRasters(
	psd: NonNullable<PhotoAsset["psd"]>,
	width: number,
	height: number,
	isCancelled: () => boolean,
	onError: (name: string) => void,
): Promise<{ map: Map<string, HTMLCanvasElement>; metas: Raster[] }> {
	const scale = width / Math.max(1, psd.docWidth);
	const map = new Map<string, HTMLCanvasElement>();
	const metas: Raster[] = [];
	const items = await Promise.all(
		psd.layers.map((layer, index) =>
			loadPsdLayerCanvas(
				layer,
				index,
				width,
				height,
				scale,
				isCancelled,
				onError,
			),
		),
	);
	for (const item of items) {
		map.set(item.id, item.canvas);
		metas.push(item.raster);
	}
	return { map, metas };
}

function rasterPngMap(
	map: Map<string, HTMLCanvasElement>,
): Record<string, string> {
	const rasterPngs: Record<string, string> = {};
	for (const [id, layerCanvas] of map) {
		try {
			rasterPngs[id] = layerCanvas.toDataURL("image/png");
		} catch {
			// 空图层或过大的 PSD 图层不参与恢复快照
		}
	}
	return rasterPngs;
}

async function loadSavedRasterLayer(
	savedRaster: PhotoRaster,
	width: number,
	height: number,
): Promise<{
	canvas: HTMLCanvasElement;
	mask: HTMLCanvasElement | null;
	meta: Raster;
}> {
	const canvas = document.createElement("canvas");
	canvas.width = width;
	canvas.height = height;
	if (savedRaster.png) {
		try {
			const layerImg = await loadImageElement(savedRaster.png);
			must(canvas.getContext("2d")).drawImage(layerImg, 0, 0, width, height);
		} catch {
			// 单层 PNG 损坏时保留空层，不阻塞整张文档
		}
	}
	let mask: HTMLCanvasElement | null = null;
	if (savedRaster.maskPng) {
		const candidate = document.createElement("canvas");
		candidate.width = width;
		candidate.height = height;
		try {
			const maskImg = await loadImageElement(savedRaster.maskPng);
			must(candidate.getContext("2d")).drawImage(maskImg, 0, 0, width, height);
			mask = candidate;
		} catch {
			// 损坏的蒙版忽略
		}
	}
	return {
		canvas,
		mask,
		meta: {
			id: savedRaster.id,
			name: savedRaster.name,
			visible: savedRaster.visible,
			opacity: savedRaster.opacity,
			blend: parseBlendValue(savedRaster.blend),
			locked: savedRaster.locked,
			styleFx: savedRaster.styleFx ?? "none",
			group: savedRaster.group,
			hasMask: mask !== null,
		},
	};
}

async function loadSavedRasters(
	saved: SavedPhotoState,
	width: number,
	height: number,
): Promise<{
	map: Map<string, HTMLCanvasElement>;
	masks: Map<string, HTMLCanvasElement>;
	metas: Raster[];
}> {
	const map = new Map<string, HTMLCanvasElement>();
	const masks = new Map<string, HTMLCanvasElement>();
	const metas: Raster[] = [];
	for (const savedRaster of saved.rasters ?? []) {
		const loaded = await loadSavedRasterLayer(savedRaster, width, height);
		map.set(savedRaster.id, loaded.canvas);
		if (loaded.mask) masks.set(savedRaster.id, loaded.mask);
		metas.push(loaded.meta);
	}
	return { map, masks, metas };
}

function quantize(value: number, levels: number): number {
	return Math.round((Math.round((value / 255) * levels) / levels) * 255);
}

function moveTextStroke(p: Point, layer: PhotoTextLayer) {
	return {
		mode: "move" as const,
		start: p,
		last: p,
		points: [p],
		originalText: { id: layer.id, x: layer.x, y: layer.y },
	};
}

function movePathStroke(p: Point, path: PhotoPath) {
	return {
		mode: "move" as const,
		start: p,
		last: p,
		points: [p],
		originalPath: {
			id: path.id,
			points: path.points.map((pt) => ({ ...pt })),
		},
	};
}

function buildPenPath(
	points: Point[],
	index: number,
	fg: string,
	size: number,
): PhotoPath {
	return {
		id: `path_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 5)}`,
		name: `路径 ${index}`,
		points: points.map((pt) => ({ ...pt })),
		closed: false,
		stroke: true,
		fill: false,
		color: fg,
		width: Math.max(1, size / 5),
		visible: true,
	};
}

async function restoreRasterLayer(
	snap: HistorySnapshot,
	raster: Raster,
	width: number,
	height: number,
) {
	const canvas = document.createElement("canvas");
	canvas.width = width;
	canvas.height = height;
	const png = snap.rasterPngs[raster.id];
	if (png) {
		try {
			const img = await loadImageElement(png);
			must(canvas.getContext("2d")).drawImage(img, 0, 0, width, height);
		} catch {
			// 损坏图层按空层恢复
		}
	}
	let mask: HTMLCanvasElement | null = null;
	const maskPng = snap.maskPngs[raster.id];
	if (maskPng) {
		const candidate = document.createElement("canvas");
		candidate.width = width;
		candidate.height = height;
		try {
			const maskImg = await loadImageElement(maskPng);
			must(candidate.getContext("2d")).drawImage(maskImg, 0, 0, width, height);
			mask = candidate;
		} catch {
			// 损坏蒙版忽略
		}
	}
	return { canvas, mask };
}

function pixelateBlock(
	d: Uint8ClampedArray,
	src: Uint8ClampedArray,
	width: number,
	height: number,
	x: number,
	y: number,
	block: number,
) {
	const cx = Math.min(width - 1, x + Math.floor(block / 2));
	const cy = Math.min(height - 1, y + Math.floor(block / 2));
	const i = (cy * width + cx) * 4;
	for (let yy = y; yy < Math.min(height, y + block); yy += 1) {
		for (let xx = x; xx < Math.min(width, x + block); xx += 1) {
			const j = (yy * width + xx) * 4;
			d[j] = src[i];
			d[j + 1] = src[i + 1];
			d[j + 2] = src[i + 2];
			d[j + 3] = src[i + 3];
		}
	}
}

function pixelateData(
	d: Uint8ClampedArray,
	src: Uint8ClampedArray,
	width: number,
	height: number,
) {
	const block = Math.max(6, Math.round(Math.min(width, height) * 0.02));
	for (let y = 0; y < height; y += block) {
		for (let x = 0; x < width; x += block) {
			pixelateBlock(d, src, width, height, x, y, block);
		}
	}
}

function applyKernelData(
	d: Uint8ClampedArray,
	src: Uint8ClampedArray,
	width: number,
	height: number,
	kind: string,
) {
	const px = (x: number, y: number) => (y * width + x) * 4;
	const lum = (i: number) =>
		src[i] * 0.299 + src[i + 1] * 0.587 + src[i + 2] * 0.114;
	for (let y = 1; y < height - 1; y += 1) {
		for (let x = 1; x < width - 1; x += 1) {
			const i = px(x, y);
			const a = lum(px(x - 1, y - 1));
			const dd = lum(px(x + 1, y + 1));
			let v = 255 - Math.min(255, Math.abs(a - dd) * 3);
			if (kind === "emboss") v = 128 + (a - dd) * 0.6;
			else if (kind === "edges") {
				v = 255 - Math.min(255, Math.abs(a - dd) * 2);
			}
			d[i] = d[i + 1] = d[i + 2] = Math.max(0, Math.min(255, v));
		}
	}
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
	say: PhotoSay;
	onBack?: () => void;
}) {
	const image = asset && (asset.kind === "image" || asset.psd) ? asset : null;
	const initial = (image ? loadPhotoState(image.asset_id) : null) ?? {
		adjust: DEFAULT_ADJUST,
		colorOn: true,
		text: DEFAULT_TEXT,
		texts: [toTextLayer(DEFAULT_TEXT)],
		paths: [],
		rasters: [],
	};

	const [adjust, setAdjust] = useState(initial.adjust);
	const [colorOn, setColorOn] = useState(initial.colorOn);
	const [textLayers, setTextLayers] = useState<PhotoTextLayer[]>(() =>
		initial.texts?.length
			? initial.texts.map((layer) => ({ ...layer }))
			: [toTextLayer(initial.text)],
	);
	const [activeTextId, setActiveTextId] = useState<string>(
		() => initial.texts?.[0]?.id ?? "text",
	);
	const text =
		textLayers.find((layer) => layer.id === activeTextId) ??
		textLayers[0] ??
		toTextLayer(DEFAULT_TEXT);
	const [paths, setPaths] = useState<PhotoPath[]>(() =>
		(initial.paths ?? []).map((path) => ({
			...path,
			points: path.points.map((point) => ({ ...point })),
		})),
	);
	const [activePathId, setActivePathId] = useState<string | null>(
		initial.paths?.[0]?.id ?? null,
	);
	const [channelView, setChannelView] = useState<"rgb" | "r" | "g" | "b">(
		"rgb",
	);
	const [baseOn, setBaseOn] = useState(true);
	const [tool, setTool] = useState<Tool>("move");
	const [fg, setFg] = useState("#ffffff");
	const [bg, setBg] = useState("#000000");
	const [size, setSize] = useState(28);
	const [opacity, setOpacity] = useState(80);
	const [angle, setAngle] = useState(-109);
	const [sampleAll, setSampleAll] = useState(false);
	const [protect, setProtect] = useState(true);
	const [wandTolerance, setWandTolerance] = useState(20);
	const [wandContiguous, setWandContiguous] = useState(true);
	const [shapeKind, setShapeKind] = useState<"rect" | "round" | "ellipse">(
		"rect",
	);
	const [shapeFill, setShapeFill] = useState(false);
	const [dodgeBurn, setDodgeBurn] = useState(false);
	const [zoom, setZoom] = useState(0.4);
	const [menu, setMenu] = useState<string | null>(null);
	const [colorTab, setColorTab] = useState<"color" | "swatch" | "gradient">(
		"color",
	);
	const [propTab, setPropTab] = useState<"props" | "adjust" | "library">(
		"adjust",
	);
	const [layerTab, setLayerTab] = useState<"layers" | "channels" | "paths">(
		"layers",
	);
	const [rasters, setRasters] = useState<Raster[]>([]);
	const [activeLayer, setActiveLayer] = useState<string>("color");
	const [cropRect, setCropRect] = useState<Rect | null>(null);
	const [selection, setSelection] = useState<Selection | null>(null);
	const [selectionMode, setSelectionMode] = useState<SelectionMode>("new");
	const [selectionFeather, setSelectionFeather] = useState(0);
	const [maskEditId, setMaskEditId] = useState<string | null>(null);
	const [historySourceKey, setHistorySourceKey] = useState("latest");
	const [historyBrushReady, setHistoryBrushReady] = useState(false);
	const [preview, setPreview] = useState<PreviewState | null>(null);
	const [baseImg, setBaseImg] = useState<HTMLImageElement | null>(null);
	const [loadError, setLoadError] = useState("");
	const [saving, setSaving] = useState(false);
	const [persistReady, setPersistReady] = useState(false);
	const [tick, setTick] = useState(0);
	const [hist, setHist] = useState<HistorySnapshot[]>([]);
	const [redo, setRedo] = useState<HistorySnapshot[]>([]);

	const canvasRef = useRef<HTMLCanvasElement>(null);
	const stageRef = useRef<HTMLDivElement>(null);
	const rasterCanvases = useRef(new Map<string, HTMLCanvasElement>());
	const rasterMasks = useRef(new Map<string, HTMLCanvasElement>());
	const maskOverlayCache = useRef<{
		selection: Selection;
		canvas: HTMLCanvasElement;
	} | null>(null);
	const initialSnapRef = useRef<HistorySnapshot | null>(null);
	const historyToken = useRef(0);
	const historyBrushCanvas = useRef<HTMLCanvasElement | null>(null);
	const historyBrushToken = useRef(0);
	const cloneSource = useRef<Point | null>(null);
	const stroke = useRef<StrokeState | null>(null);

	const W = baseImg?.naturalWidth ?? 0;
	const H = baseImg?.naturalHeight ?? 0;
	const activeRasterLayer = rasters.find((r) => r.id === activeLayer) ?? null;
	const activePath = paths.find((p) => p.id === activePathId) ?? null;
	const activeTextIsSelected = textLayers.some(
		(layer) => layer.id === activeLayer,
	);
	const activePathIsSelected =
		activePath !== null && activeLayer === activePath.id;
	const blend = activeRasterLayer?.blend ?? "source-over";
	const activeOpacity = activeRasterLayer?.opacity ?? opacity;
	const historySourceValue =
		historySourceKey === "latest" || historySourceKey === "initial"
			? historySourceKey
			: Number.isInteger(Number(historySourceKey)) &&
					Number(historySourceKey) >= 0 &&
					Number(historySourceKey) < hist.length
				? historySourceKey
				: "latest";

	const hydratePsd = useCallback(
		async (
			photo: PhotoAsset,
			img: HTMLImageElement,
			width: number,
			height: number,
			isCancelled: () => boolean,
		) => {
			if (!photo.psd) return;
			const { map, metas } = await loadPsdRasters(
				photo.psd,
				width,
				height,
				isCancelled,
				(name) => setLoadError(`图层「${name}」读不出来`),
			);
			if (isCancelled()) return;
			rasterCanvases.current = map;
			setRasters(metas);
			const activeId = metas.length ? metas[metas.length - 1].id : "color";
			setActiveLayer(activeId);
			initialSnapRef.current = {
				adjust: { ...DEFAULT_ADJUST },
				colorOn: true,
				baseOn: false,
				textLayers: [toTextLayer(DEFAULT_TEXT)],
				paths: [],
				rasters: metas.map((layer) => ({ ...layer })),
				rasterPngs: rasterPngMap(map),
				maskPngs: {},
				baseSrc: img.src,
				selection: null,
				activeLayer: activeId,
				activeTextId: "text",
				activePathId: null,
				channelView: "rgb",
			};
			setPersistReady(true);
			setTick((t) => t + 1);
		},
		[],
	);

	const hydrateSaved = useCallback(
		async (
			saved: SavedPhotoState,
			width: number,
			height: number,
			assetSrc: string,
			isCancelled: () => boolean,
		) => {
			setAdjust({ ...DEFAULT_ADJUST, ...saved.adjust });
			setColorOn(saved.colorOn ?? true);
			const layers = saved.texts?.length
				? saved.texts.map((layer) => ({ ...layer }))
				: [toTextLayer(saved.text ?? DEFAULT_TEXT)];
			setTextLayers(layers);
			setActiveTextId(
				layers.find((layer) => layer.on || layer.visible)?.id ??
					layers[0]?.id ??
					"text",
			);
			const savedPaths = (saved.paths ?? []).map((path) => ({
				...path,
				points: path.points.map((point) => ({ ...point })),
			}));
			setPaths(savedPaths);
			setActivePathId(savedPaths[0]?.id ?? null);
			const loaded = await loadSavedRasters(saved, width, height);
			if (isCancelled()) return;
			rasterCanvases.current = loaded.map;
			rasterMasks.current = loaded.masks;
			setRasters(loaded.metas);
			const activeId = loaded.metas.length
				? loaded.metas[loaded.metas.length - 1].id
				: "color";
			setActiveLayer(activeId);
			initialSnapRef.current = {
				adjust: { ...DEFAULT_ADJUST },
				colorOn: true,
				baseOn: true,
				textLayers: [toTextLayer(DEFAULT_TEXT)],
				paths: [],
				rasters: [],
				rasterPngs: {},
				maskPngs: {},
				baseSrc: assetSrc,
				selection: null,
				activeLayer: "color",
				activeTextId: "text",
				activePathId: null,
				channelView: "rgb",
			};
			setPersistReady(true);
			setTick((t) => t + 1);
		},
		[],
	);

	const setBlankSnapshot = useCallback((assetSrc: string) => {
		initialSnapRef.current = {
			adjust: { ...DEFAULT_ADJUST },
			colorOn: true,
			baseOn: true,
			textLayers: [toTextLayer(DEFAULT_TEXT)],
			paths: [],
			rasters: [],
			rasterPngs: {},
			maskPngs: {},
			baseSrc: assetSrc,
			selection: null,
			activeLayer: "color",
			activeTextId: "text",
			activePathId: null,
			channelView: "rgb",
		};
	}, []);

	useEffect(() => {
		let cancelled = false;
		historyToken.current += 1;
		initialSnapRef.current = null;
		setBaseImg(null);
		setLoadError("");
		setPersistReady(false);
		setRasters([]);
		rasterCanvases.current = new Map();
		rasterMasks.current = new Map();
		setPaths([]);
		setActivePathId(null);
		setTextLayers([toTextLayer(DEFAULT_TEXT)]);
		setActiveTextId("text");
		setAdjust({ ...DEFAULT_ADJUST });
		setColorOn(true);
		setChannelView("rgb");
		setCropRect(null);
		setSelection(null);
		setSelectionMode("new");
		setSelectionFeather(0);
		setMaskEditId(null);
		setHistorySourceKey("latest");
		setHistoryBrushReady(false);
		historyBrushCanvas.current = null;
		setPreview(null);
		setHist([]);
		setRedo([]);
		setActiveLayer("color");
		setBaseOn(true);
		if (!image) return;
		const assetSrc =
			image.psd?.previewUrl ??
			`/api/v1/assets/${encodeURIComponent(image.asset_id)}/file`;
		const saved = image.psd ? null : loadPhotoState(image.asset_id);
		const isCancelled = () => cancelled;
		const load = async () => {
			try {
				const img = await loadImageElement(saved?.basePng || assetSrc);
				if (isCancelled()) return;
				setBaseImg(img);
				const width = img.naturalWidth || 1;
				const height = img.naturalHeight || 1;
				if (image.psd) {
					setBaseOn(false);
					await hydratePsd(image, img, width, height, isCancelled);
					return;
				}
				if (saved) {
					await hydrateSaved(saved, width, height, assetSrc, isCancelled);
					return;
				}
				setBlankSnapshot(assetSrc);
				setPersistReady(true);
			} catch {
				if (!isCancelled()) {
					setLoadError("这张图读不出来（文件可能已被清理）");
				}
			}
		};
		void load();
		return () => {
			cancelled = true;
		};
	}, [image, hydratePsd, hydrateSaved, setBlankSnapshot]);

	useEffect(() => {
		if (!maskEditId) return;
		const layer = rasters.find((item) => item.id === maskEditId);
		if (!layer?.hasMask || activeLayer !== maskEditId) {
			setMaskEditId(null);
		}
	}, [maskEditId, rasters, activeLayer]);

	useEffect(() => {
		const token = ++historyBrushToken.current;
		historyBrushCanvas.current = null;
		setHistoryBrushReady(false);
		if (!baseImg || tool !== "history") return;
		let source: HistorySnapshot | null = null;
		if (historySourceValue === "initial") {
			source = initialSnapRef.current;
		} else if (historySourceValue === "latest") {
			source = hist[hist.length - 1] ?? initialSnapRef.current;
		} else {
			source = hist[Number(historySourceValue)] ?? null;
		}
		if (!source) return;
		void renderSnapshotToCanvas(source)
			.then((canvas) => {
				if (token !== historyBrushToken.current) return;
				historyBrushCanvas.current = canvas;
				setHistoryBrushReady(true);
			})
			.catch(() => {
				if (token === historyBrushToken.current) setHistoryBrushReady(false);
			});
		return () => {
			historyBrushToken.current += 1;
		};
	}, [baseImg, tool, hist, historySourceValue]);

	const fit = useCallback(() => {
		const stage = stageRef.current;
		if (!stage || !baseImg) return;
		const r = stage.getBoundingClientRect();
		const w = baseImg.naturalWidth || 1;
		const h = baseImg.naturalHeight || 1;
		setZoom(
			Math.max(0.02, Math.min(1, (r.width - 90) / w, (r.height - 90) / h)),
		);
	}, [baseImg]);

	useEffect(() => {
		if (!baseImg) return;
		const t = window.setTimeout(fit, 30);
		return () => window.clearTimeout(t);
	}, [baseImg, fit]);

	const composite = useCallback(
		(canvas: HTMLCanvasElement, overlays: boolean) => {
			if (!baseImg) return;
			const w = baseImg.naturalWidth || 1;
			const h = baseImg.naturalHeight || 1;
			canvas.width = w;
			canvas.height = h;
			const ctx = canvas.getContext("2d");
			if (!ctx) return;
			ctx.clearRect(0, 0, w, h);
			if (baseOn) {
				ctx.save();
				ctx.filter = colorOn
					? `brightness(${adjust.brightness}%) contrast(${adjust.contrast}%) saturate(${adjust.saturate}%) hue-rotate(${adjust.hue}deg) blur(${adjust.blur}px)`
					: "none";
				ctx.drawImage(baseImg, 0, 0, w, h);
				ctx.restore();
			}
			for (const r of rasters) {
				const c = rasterCanvases.current.get(r.id);
				if (!c || !r.visible) continue;
				drawRasterLayer(ctx, r, c, rasterMasks.current.get(r.id) ?? null);
			}
			for (const path of paths) {
				if (path.visible) drawPhotoPath(canvas, path);
			}
			for (const layer of textLayers) {
				if (!layer.visible || !layer.on || !layer.value.trim()) continue;
				ctx.save();
				ctx.globalAlpha = Math.max(0, Math.min(1, layer.opacity ?? 1));
				drawPhotoText(canvas, w, h, layer, true);
				ctx.restore();
			}
			if (!overlays) return;
			if (channelView !== "rgb") {
				applyChannelIsolation(ctx, w, h, channelView);
			}
			ctx.save();
			ctx.lineWidth = Math.max(1, 1.4 / Math.max(0.05, zoom));
			ctx.setLineDash([6, 4]);
			ctx.strokeStyle = "#ffffff";
			ctx.fillStyle = "rgba(45,127,249,.12)";
			if (selection) {
				if (selection.kind === "mask") {
					if (
						!maskOverlayCache.current ||
						maskOverlayCache.current.selection !== selection
					) {
						maskOverlayCache.current = {
							selection,
							canvas: buildSelectionOverlay(selection, w, h),
						};
					}
					ctx.setLineDash([]);
					ctx.drawImage(maskOverlayCache.current.canvas, 0, 0);
				} else {
					ctx.beginPath();
					try {
						strokeSelectionPath(ctx, selection);
					} catch {
						// 选区退化时忽略轮廓
					}
					ctx.fill();
					if (selection.kind === "poly") ctx.closePath();
					ctx.stroke();
				}
			}
			if (activePath?.visible && activePath.points.length) {
				ctx.setLineDash([]);
				ctx.strokeStyle = "#ffd479";
				ctx.lineWidth = Math.max(1, 1.2 / Math.max(0.05, zoom));
				ctx.beginPath();
				ctx.moveTo(activePath.points[0].x, activePath.points[0].y);
				for (const pt of activePath.points.slice(1)) ctx.lineTo(pt.x, pt.y);
				if (activePath.closed) ctx.closePath();
				ctx.stroke();
				ctx.fillStyle = "#ffd479";
				for (const pt of activePath.points) {
					ctx.fillRect(pt.x - 3 / zoom, pt.y - 3 / zoom, 6 / zoom, 6 / zoom);
				}
			}
			if (cropRect) {
				ctx.strokeStyle = "#2d7ff9";
				ctx.setLineDash([]);
				ctx.strokeRect(cropRect.x, cropRect.y, cropRect.w, cropRect.h);
				ctx.fillStyle = "rgba(0,0,0,.45)";
				ctx.fillRect(0, 0, w, cropRect.y);
				ctx.fillRect(
					0,
					cropRect.y + cropRect.h,
					w,
					h - cropRect.y - cropRect.h,
				);
				ctx.fillRect(0, cropRect.y, cropRect.x, cropRect.h);
				ctx.fillRect(
					cropRect.x + cropRect.w,
					cropRect.y,
					w - cropRect.x - cropRect.w,
					cropRect.h,
				);
			}
			if (preview?.kind === "rect" && preview.rect) {
				ctx.strokeStyle = "#ffd479";
				ctx.fillStyle = "rgba(255,212,121,.12)";
				ctx.setLineDash([5, 3]);
				traceShapePath(ctx, preview.rect, preview.shape ?? "rect");
				ctx.fill();
				ctx.stroke();
			}
			if (preview?.kind === "line") {
				const pts = preview.points?.length
					? preview.points
					: preview.a && preview.b
						? [preview.a, preview.b]
						: [];
				if (pts.length) {
					ctx.strokeStyle = "#ffffff";
					ctx.setLineDash([4, 4]);
					ctx.beginPath();
					ctx.moveTo(pts[0].x, pts[0].y);
					for (const pt of pts.slice(1)) ctx.lineTo(pt.x, pt.y);
					ctx.stroke();
				}
			}
			ctx.restore();
		},
		[
			baseImg,
			baseOn,
			colorOn,
			adjust,
			rasters,
			paths,
			textLayers,
			selection,
			activePath,
			cropRect,
			preview,
			zoom,
			channelView,
		],
	);

	useEffect(() => {
		void tick;
		const c = canvasRef.current;
		if (!c) return;
		composite(c, true);
	}, [composite, tick]);

	const flatten = useCallback(() => {
		const c = document.createElement("canvas");
		composite(c, false);
		return c;
	}, [composite]);

	const serializeRasters = useCallback((): PhotoRaster[] => {
		void tick;
		if (!baseImg) return [];
		const { w, h } = canvasSize(baseImg, 1400);
		const saved: PhotoRaster[] = [];
		for (const r of rasters) {
			const c = rasterCanvases.current.get(r.id);
			if (!c) continue;
			const out = document.createElement("canvas");
			out.width = w;
			out.height = h;
			must(out.getContext("2d")).drawImage(c, 0, 0, w, h);
			let png = "";
			try {
				png = out.toDataURL("image/png");
			} catch {
				continue;
			}
			let maskPng: string | undefined;
			const mask = rasterMasks.current.get(r.id);
			if (mask) {
				const maskOut = document.createElement("canvas");
				maskOut.width = w;
				maskOut.height = h;
				must(maskOut.getContext("2d")).drawImage(mask, 0, 0, w, h);
				try {
					maskPng = maskOut.toDataURL("image/png");
				} catch {
					maskPng = undefined;
				}
			}
			saved.push({
				id: r.id,
				name: r.name,
				visible: r.visible,
				opacity: r.opacity,
				png,
				blend: r.blend,
				locked: r.locked,
				styleFx: r.styleFx,
				maskPng,
				group: r.group,
			});
		}
		return saved;
	}, [baseImg, rasters, tick]);

	useEffect(() => {
		if (!image || !baseImg || !persistReady) return;
		const t = window.setTimeout(() => {
			try {
				savePhotoState(image.asset_id, {
					adjust,
					colorOn,
					text,
					texts: textLayers,
					paths,
					rasters: serializeRasters(),
					basePng: baseImg.src.startsWith("data:image/")
						? baseImg.src
						: undefined,
				});
			} catch {
				// 本地存储配额不足时只保留内存里的编辑
			}
		}, 700);
		return () => window.clearTimeout(t);
	}, [
		image,
		baseImg,
		persistReady,
		adjust,
		colorOn,
		text,
		textLayers,
		paths,
		serializeRasters,
	]);

	function point(e: React.PointerEvent<HTMLCanvasElement>): Point {
		const c = must(canvasRef.current);
		const r = c.getBoundingClientRect();
		return {
			x: ((e.clientX - r.left) / Math.max(1, r.width)) * (W || 1),
			y: ((e.clientY - r.top) / Math.max(1, r.height)) * (H || 1),
		};
	}

	function setText(
		updater:
			| PhotoText
			| ((current: PhotoTextLayer) => PhotoText | PhotoTextLayer),
	) {
		setTextLayers((layers) => {
			const current =
				layers.find((layer) => layer.id === activeTextId) ??
				layers[0] ??
				toTextLayer(DEFAULT_TEXT);
			const next = typeof updater === "function" ? updater(current) : updater;
			if (layers.length === 0) {
				return [
					{
						...toTextLayer(DEFAULT_TEXT),
						...next,
						id: activeTextId,
						visible: next.on ?? true,
						opacity: 1,
					},
				];
			}
			return layers.map((layer) =>
				layer.id === current.id
					? {
							...current,
							...next,
							id: current.id,
							name: current.name,
							visible: next.on ?? current.visible,
							opacity: current.opacity,
						}
					: layer,
			);
		});
	}

	function updateTextLayer(id: string, patch: Partial<PhotoTextLayer>) {
		setTextLayers((layers) =>
			layers.map((layer) =>
				layer.id === id ? { ...layer, ...patch, id } : layer,
			),
		);
	}

	function makeTextId() {
		if (!textLayers.some((layer) => layer.id === "text")) return "text";
		return `text_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 5)}`;
	}

	function appendTextLayer(patch: Partial<PhotoTextLayer> = {}): string {
		const id = patch.id || makeTextId();
		const layer: PhotoTextLayer = {
			...DEFAULT_TEXT,
			...patch,
			id,
			name: patch.name || `文字 ${textLayers.length + 1}`,
			on: patch.on ?? true,
			visible: patch.visible ?? patch.on ?? true,
			opacity: patch.opacity ?? 1,
		};
		setTextLayers((layers) => [...layers, layer]);
		setActiveTextId(id);
		setActiveLayer(id);
		return id;
	}

	function addRaster(name?: string, options?: Partial<Raster>) {
		if (!baseImg) return null;
		const id = `lyr_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 5)}`;
		const canvas = document.createElement("canvas");
		canvas.width = W;
		canvas.height = H;
		rasterCanvases.current.set(id, canvas);
		const layer: Raster = {
			visible: true,
			opacity: 100,
			blend: "source-over",
			styleFx: "none",
			...options,
			id,
			name: name ?? options?.name ?? `图层 ${rasters.length + 1}`,
		};
		setRasters((rs) => [...rs, layer]);
		setActiveLayer(id);
		return { id, canvas, layer };
	}

	function beginRasterEdit(name?: string) {
		if (!baseImg) return null;
		const existing = rasters.find((r) => r.id === activeLayer) ?? null;
		if (existing) {
			if (existing.locked) {
				say("图层已锁定，先解锁再编辑");
				return null;
			}
			const canvas = rasterCanvases.current.get(existing.id);
			if (canvas) {
				snapshot();
				return { id: existing.id, canvas, layer: existing, created: false };
			}
		}
		snapshot();
		const added = addRaster(name);
		if (!added) return null;
		return { ...added, created: true };
	}

	function captureSnapshot(): HistorySnapshot {
		const rasterPngs: Record<string, string> = {};
		const maskPngs: Record<string, string> = {};
		for (const r of rasters) {
			const c = rasterCanvases.current.get(r.id);
			if (c) {
				try {
					rasterPngs[r.id] = c.toDataURL("image/png");
				} catch {
					// 忽略无法序列化的空层
				}
			}
			const m = rasterMasks.current.get(r.id);
			if (m) {
				try {
					maskPngs[r.id] = m.toDataURL("image/png");
				} catch {
					// 忽略无法序列化的蒙版
				}
			}
		}
		return {
			adjust: { ...adjust },
			colorOn,
			baseOn,
			textLayers: textLayers.map((layer) => ({ ...layer })),
			paths: paths.map((path) => ({
				...path,
				points: path.points.map((point) => ({ ...point })),
			})),
			rasters: rasters.map((r) => ({ ...r })),
			rasterPngs,
			maskPngs,
			baseSrc: baseImg?.src ?? "",
			selection: cloneSelection(selection),
			activeLayer,
			activeTextId,
			activePathId,
			channelView,
		};
	}

	function snapshot() {
		if (!baseImg) return;
		const snap = captureSnapshot();
		setHist((h) => [...h.slice(-19), snap]);
		setRedo([]);
	}

	async function restoreSnapshot(snap: HistorySnapshot) {
		const token = ++historyToken.current;
		try {
			const img = await loadImageElement(snap.baseSrc);
			const width = img.naturalWidth || 1;
			const height = img.naturalHeight || 1;
			const canvases = new Map<string, HTMLCanvasElement>();
			const masks = new Map<string, HTMLCanvasElement>();
			const layers = await Promise.all(
				snap.rasters.map(async (raster) => ({
					raster,
					...(await restoreRasterLayer(snap, raster, width, height)),
				})),
			);
			for (const layer of layers) {
				canvases.set(layer.raster.id, layer.canvas);
				if (layer.mask) masks.set(layer.raster.id, layer.mask);
			}
			if (token !== historyToken.current) return;
			rasterCanvases.current = canvases;
			rasterMasks.current = masks;
			setBaseImg(img);
			setRasters(snap.rasters.map((r) => ({ ...r })));
			setTextLayers(snap.textLayers.map((layer) => ({ ...layer })));
			setPaths(
				snap.paths.map((path) => ({
					...path,
					points: path.points.map((point) => ({ ...point })),
				})),
			);
			setAdjust({ ...DEFAULT_ADJUST, ...snap.adjust });
			setColorOn(snap.colorOn);
			setBaseOn(snap.baseOn);
			setSelection(cloneSelection(snap.selection));
			setActiveLayer(snap.activeLayer);
			setActiveTextId(snap.activeTextId);
			setActivePathId(snap.activePathId);
			setChannelView(snap.channelView);
			setTick((t) => t + 1);
		} catch {
			say("历史快照恢复失败");
		}
	}

	function undo() {
		const last = hist[hist.length - 1];
		if (!last || !baseImg) return;
		const current = captureSnapshot();
		setHist((h) => h.slice(0, -1));
		setRedo((r) => [...r, current]);
		void restoreSnapshot(last);
	}

	function redoLast() {
		const item = redo[redo.length - 1];
		if (!item || !baseImg) return;
		const current = captureSnapshot();
		setRedo((r) => r.slice(0, -1));
		setHist((h) => [...h.slice(-19), current]);
		void restoreSnapshot(item);
	}

	function withSelection(
		ctx: CanvasRenderingContext2D,
		compositeMode: GlobalCompositeOperation,
		draw: (target: CanvasRenderingContext2D) => void,
	) {
		if (!selection) {
			ctx.save();
			ctx.globalCompositeOperation = compositeMode;
			draw(ctx);
			ctx.restore();
			return;
		}
		if (selection.kind !== "mask") {
			ctx.save();
			ctx.globalCompositeOperation = compositeMode;
			ctx.beginPath();
			strokeSelectionPath(ctx, selection);
			if (selection.kind === "poly") ctx.closePath();
			ctx.clip();
			draw(ctx);
			ctx.restore();
			return;
		}
		const scratch = document.createElement("canvas");
		scratch.width = ctx.canvas.width;
		scratch.height = ctx.canvas.height;
		const sctx = must(scratch.getContext("2d"));
		draw(sctx);
		sctx.save();
		sctx.globalCompositeOperation = "destination-in";
		sctx.drawImage(
			selectionMaskCanvas(selection, scratch.width, scratch.height),
			0,
			0,
		);
		sctx.restore();
		ctx.save();
		ctx.globalCompositeOperation = compositeMode;
		ctx.drawImage(scratch, 0, 0);
		ctx.restore();
	}

	function selectedPixelsForSource(canvas: HTMLCanvasElement) {
		if (!selection) return canvas;
		const out = cloneCanvas(canvas);
		const ctx = must(out.getContext("2d"));
		ctx.globalCompositeOperation = "destination-in";
		ctx.drawImage(
			selectionMaskCanvas(selection, canvas.width, canvas.height),
			0,
			0,
		);
		return out;
	}

	function removeSelectionMask(canvas: HTMLCanvasElement) {
		if (!selection) return;
		const ctx = must(canvas.getContext("2d"));
		ctx.save();
		ctx.globalCompositeOperation = "destination-out";
		ctx.drawImage(
			selectionMaskCanvas(selection, canvas.width, canvas.height),
			0,
			0,
		);
		ctx.restore();
	}

	function selectionModeForEvent(
		event: React.PointerEvent<HTMLCanvasElement>,
	): SelectionMode {
		if (event.shiftKey && event.altKey) return "intersect";
		if (event.shiftKey) return "add";
		if (event.altKey) return "subtract";
		return selectionMode;
	}

	function commitSelection(
		next: Selection | null,
		mode: SelectionMode,
	): Selection | null {
		const combined = combineSelection(
			selection,
			next,
			mode,
			W,
			H,
			selectionFeather,
		);
		if (combined === selection) return combined;
		snapshot();
		setSelection(combined);
		return combined;
	}

	function paintMaskAt(
		ctx: CanvasRenderingContext2D,
		mode: Tool,
		from: Point,
		to: Point,
	) {
		const strength = Math.max(0.02, opacity / 100);
		const reveal = mode !== "eraser" && hexLuminance(fg) >= 128;
		withSelection(ctx, reveal ? "source-over" : "destination-out", (target) => {
			target.save();
			target.lineCap = "round";
			target.lineJoin = "round";
			target.globalAlpha = strength;
			target.strokeStyle = "#ffffff";
			target.fillStyle = "#ffffff";
			target.lineWidth = Math.max(1, size);
			const distance = Math.hypot(to.x - from.x, to.y - from.y);
			if (distance < 0.01) {
				target.beginPath();
				target.arc(to.x, to.y, Math.max(0.5, size / 2), 0, Math.PI * 2);
				target.fill();
			} else {
				target.beginPath();
				target.moveTo(from.x, from.y);
				target.lineTo(to.x, to.y);
				target.stroke();
			}
			target.restore();
		});
	}

	function historyStampAt(
		ctx: CanvasRenderingContext2D,
		from: Point,
		to: Point,
	) {
		const source = stroke.current?.srcCanvas;
		if (!source) return;
		const radius = Math.max(2, size / 2);
		const strength = Math.max(0.02, opacity / 100);
		const distance = Math.hypot(to.x - from.x, to.y - from.y);
		const steps = Math.max(1, Math.ceil(distance / Math.max(1, radius * 0.45)));
		for (let step = 1; step <= steps; step += 1) {
			const t = step / steps;
			const x = from.x + (to.x - from.x) * t;
			const y = from.y + (to.y - from.y) * t;
			withSelection(ctx, "source-over", (target) => {
				target.save();
				target.beginPath();
				target.arc(x, y, radius, 0, Math.PI * 2);
				target.clip();
				target.globalAlpha = strength;
				const sx = Math.max(0, Math.floor(x - radius));
				const sy = Math.max(0, Math.floor(y - radius));
				const sw = Math.min(source.width - sx, Math.ceil(radius * 2));
				const sh = Math.min(source.height - sy, Math.ceil(radius * 2));
				if (sw > 0 && sh > 0) {
					target.drawImage(source, sx, sy, sw, sh, sx, sy, sw, sh);
				}
				target.restore();
			});
		}
	}

	function paintAt(
		ctx: CanvasRenderingContext2D,
		mode: Tool,
		from: Point,
		to: Point,
	) {
		const strength = Math.max(0.05, opacity / 100) * (protect ? 0.88 : 1);
		if (mode === "blur" || mode === "heal") {
			const source = stroke.current?.srcCanvas;
			if (!source) return;
			withSelection(ctx, "source-over", (target) => {
				if (mode === "blur") {
					blurStamp(
						target,
						source,
						to.x,
						to.y,
						Math.max(2, size / 2),
						strength,
					);
				} else {
					healStamp(
						target,
						source,
						to.x,
						to.y,
						Math.max(2, size / 2),
						strength,
					);
				}
			});
			return;
		}
		if (mode === "dodge") {
			dodgeStamp(
				ctx,
				to.x,
				to.y,
				Math.max(2, size / 2),
				strength,
				Boolean(stroke.current?.burn),
				selection,
			);
			return;
		}
		if (mode === "brush" || mode === "eraser") {
			const eraseWithBg =
				mode === "eraser" && Boolean(stroke.current?.eraseWithBg);
			withSelection(
				ctx,
				mode === "eraser" && !eraseWithBg ? "destination-out" : "source-over",
				(target) => {
					target.save();
					target.lineCap = "round";
					target.lineJoin = "round";
					const paintColor = eraseWithBg
						? bg
						: mode === "eraser"
							? "#000000"
							: fg;
					target.strokeStyle = paintColor;
					target.fillStyle = paintColor;
					target.globalAlpha = eraseWithBg ? 1 : Math.max(0.02, opacity / 100);
					target.lineWidth = Math.max(1, size);
					const distance = Math.hypot(to.x - from.x, to.y - from.y);
					if (distance < 0.01) {
						target.beginPath();
						target.arc(to.x, to.y, Math.max(0.5, size / 2), 0, Math.PI * 2);
						target.fill();
					} else {
						target.beginPath();
						target.moveTo(from.x, from.y);
						target.lineTo(to.x, to.y);
						target.stroke();
					}
					target.restore();
				},
			);
		}
	}

	function cloneAt(ctx: CanvasRenderingContext2D, from: Point, to: Point) {
		const src = cloneSource.current;
		const s = stroke.current;
		if (!src || !s?.srcCanvas) return;
		const r = Math.max(2, size / 2);
		const dx = to.x - from.x;
		const dy = to.y - from.y;
		ctx.save();
		ctx.globalAlpha = opacity / 100;
		ctx.beginPath();
		ctx.arc(to.x, to.y, r, 0, Math.PI * 2);
		ctx.clip();
		ctx.drawImage(
			s.srcCanvas,
			src.x - r + dx,
			src.y - r + dy,
			r * 2,
			r * 2,
			to.x - r,
			to.y - r,
			r * 2,
			r * 2,
		);
		ctx.restore();
	}

	function gradientEnd(start: Point, p: Point): Point {
		const rad = (angle * Math.PI) / 180;
		const distance = Math.max(
			1,
			Math.hypot(p.x - start.x, p.y - start.y) || Math.min(W, H) * 0.45,
		);
		return {
			x: start.x + Math.cos(rad) * distance,
			y: start.y + Math.sin(rad) * distance,
		};
	}

	function findPathAt(p: Point): PhotoPath | null {
		const threshold = Math.max(6, 10 / Math.max(0.05, zoom));
		for (const path of [...paths].reverse()) {
			if (!path.visible || path.points.length < 2) continue;
			for (let i = 0; i < path.points.length - 1; i += 1) {
				if (
					distanceToSegment(p, path.points[i], path.points[i + 1]) <= threshold
				) {
					return path;
				}
			}
			if (
				path.closed &&
				distanceToSegment(
					p,
					path.points[path.points.length - 1],
					path.points[0],
				) <= threshold
			) {
				return path;
			}
		}
		return null;
	}

	function beginEyedropper(p: Point) {
		const c = flatten();
		const ix = Math.max(0, Math.min(W - 1, Math.round(p.x)));
		const iy = Math.max(0, Math.min(H - 1, Math.round(p.y)));
		const px = c.getContext("2d")?.getImageData(ix, iy, 1, 1).data;
		if (!px) return;
		const hex = `#${[px[0], px[1], px[2]]
			.map((v) => v.toString(16).padStart(2, "0"))
			.join("")}`;
		setFg(hex);
		say(`已取样 ${hex}`);
	}

	function beginHand(p: Point) {
		const stage = stageRef.current;
		stroke.current = {
			mode: "hand",
			start: p,
			last: p,
			points: [p],
			scroll: stage ? { l: stage.scrollLeft, t: stage.scrollTop } : undefined,
		};
	}

	function beginText(p: Point) {
		const selected = textLayers.find((layer) => layer.id === activeLayer);
		if (selected?.locked) {
			say("文字图层已锁定，先解锁");
			return;
		}
		snapshot();
		if (selected) {
			updateTextLayer(selected.id, {
				x: p.x / W,
				y: p.y / H,
				on: true,
				visible: true,
			});
			setActiveTextId(selected.id);
		} else {
			const id = appendTextLayer({
				x: p.x / W,
				y: p.y / H,
				value: "输入文字",
				on: true,
				visible: true,
			});
			setActiveTextId(id);
		}
		setPropTab("props");
		setLayerTab("layers");
	}

	function beginMoveRaster(p: Point) {
		if (!activeRasterLayer) {
			say("先选中要移动的图层、路径或文字");
			return;
		}
		if (activeRasterLayer.locked) {
			say("图层已锁定，先解锁再移动");
			return;
		}
		const canvas = rasterCanvases.current.get(activeRasterLayer.id);
		if (!canvas) return;
		snapshot();
		stroke.current = {
			mode: "move",
			start: p,
			last: p,
			points: [p],
			layerId: activeRasterLayer.id,
			original: cloneCanvas(canvas),
		};
	}

	function beginMove(p: Point) {
		const textLayer = textLayers.find((layer) => layer.id === activeLayer);
		if (textLayer) {
			snapshot();
			stroke.current = moveTextStroke(p, textLayer);
			return;
		}
		const path = paths.find((item) => item.id === activeLayer);
		if (path) {
			snapshot();
			setActivePathId(path.id);
			stroke.current = movePathStroke(p, path);
			return;
		}
		beginMoveRaster(p);
	}

	function beginHistory(p: Point) {
		if (!historyBrushReady || !historyBrushCanvas.current) {
			say("历史记录源正在准备，请稍候再落笔");
			return;
		}
		const handle = beginRasterEdit("历史记录画笔");
		if (!handle) return;
		if (handle.created) {
			must(handle.canvas.getContext("2d")).drawImage(flatten(), 0, 0);
		}
		stroke.current = {
			mode: "history",
			start: p,
			last: p,
			points: [p],
			layerId: handle.id,
			srcCanvas: historyBrushCanvas.current,
		};
		historyStampAt(must(handle.canvas.getContext("2d")), p, p);
		setTick((t) => t + 1);
	}

	function beginClone(e: React.PointerEvent<HTMLCanvasElement>, p: Point) {
		if (e.altKey) {
			cloneSource.current = p;
			say("仿制源已设置，拖动开始仿制");
			return;
		}
		if (!cloneSource.current) {
			say("按住 Alt 点击设置仿制源");
			return;
		}
		const handle = beginRasterEdit();
		if (!handle) return;
		stroke.current = {
			mode: "clone",
			start: p,
			last: p,
			points: [p],
			layerId: handle.id,
			srcCanvas:
				sampleAll || !activeRasterLayer
					? flatten()
					: cloneCanvas(handle.canvas),
		};
		const ctx = must(handle.canvas.getContext("2d"));
		withSelection(ctx, "source-over", (target) => cloneAt(target, p, p));
		setTick((t) => t + 1);
	}

	function beginPath(p: Point) {
		const hit = findPathAt(p);
		if (!hit) {
			say("点击路径线段选中它");
			return;
		}
		snapshot();
		setActivePathId(hit.id);
		setActiveLayer(hit.id);
		setLayerTab("paths");
		stroke.current = {
			mode: "move",
			start: p,
			last: p,
			points: [p],
			originalPath: {
				id: hit.id,
				points: hit.points.map((pt) => ({ ...pt })),
			},
		};
	}

	function beginPaint(e: React.PointerEvent<HTMLCanvasElement>, p: Point) {
		if (
			maskEditId &&
			activeRasterLayer &&
			maskEditId === activeRasterLayer.id &&
			(tool === "brush" || tool === "eraser")
		) {
			const mask = rasterMasks.current.get(maskEditId);
			if (!mask) {
				setMaskEditId(null);
			} else if (activeRasterLayer.locked) {
				say("图层已锁定，先解锁再编辑蒙版");
				return;
			} else {
				snapshot();
				stroke.current = {
					mode: tool,
					start: p,
					last: p,
					points: [p],
					layerId: maskEditId,
					maskEdit: true,
				};
				paintMaskAt(must(mask.getContext("2d")), tool, p, p);
				setTick((t) => t + 1);
				return;
			}
		}
		const handle = beginRasterEdit();
		if (!handle) return;
		const needsSource = tool === "blur" || tool === "heal";
		const srcCanvas = needsSource
			? sampleAll || handle.created
				? flatten()
				: cloneCanvas(handle.canvas)
			: undefined;
		if (tool === "dodge" && handle.created) {
			must(handle.canvas.getContext("2d")).drawImage(flatten(), 0, 0);
		}
		stroke.current = {
			mode: tool,
			start: p,
			last: p,
			points: [p],
			layerId: handle.id,
			srcCanvas,
			burn: tool === "dodge" ? dodgeBurn || e.altKey : undefined,
			eraseWithBg: tool === "eraser" && handle.created,
		};
		const ctx = must(handle.canvas.getContext("2d"));
		paintAt(ctx, tool, p, p);
		setTick((t) => t + 1);
	}

	function beginWand(e: React.PointerEvent<HTMLCanvasElement>, p: Point) {
		const sourceCanvas =
			sampleAll || !activeRasterLayer
				? flatten()
				: (rasterCanvases.current.get(activeRasterLayer.id) ?? flatten());
		const imageData = must(sourceCanvas.getContext("2d")).getImageData(
			0,
			0,
			sourceCanvas.width,
			sourceCanvas.height,
		);
		const found = magicWandSelection(
			imageData,
			p.x,
			p.y,
			wandTolerance,
			wandContiguous,
		);
		const mode = selectionModeForEvent(e);
		const combined = combineSelection(
			selection,
			found,
			mode,
			W,
			H,
			selectionFeather,
		);
		if (combined !== selection) {
			snapshot();
			setSelection(combined);
		}
		if (!combined) {
			say("魔棒：没有匹配到像素");
			return;
		}
		say(
			`魔棒选区 ${combined.kind === "mask" ? `${combined.bounds.w}×${combined.bounds.h}` : "已创建"}`,
		);
	}

	function begin(e: React.PointerEvent<HTMLCanvasElement>) {
		if (!baseImg) return;
		const p = point(e);
		e.currentTarget.setPointerCapture(e.pointerId);
		if (tool === "eyedropper") return beginEyedropper(p);
		if (tool === "zoom") {
			setZoom((z) =>
				Math.max(0.02, Math.min(8, e.altKey ? z / 1.25 : z * 1.25)),
			);
			return;
		}
		if (tool === "hand") return beginHand(p);
		if (tool === "text") return beginText(p);
		if (tool === "move") return beginMove(p);
		if (tool === "history") return beginHistory(p);
		if (tool === "clone") return beginClone(e, p);
		if (tool === "pen") {
			stroke.current = { mode: "pen", start: p, last: p, points: [p] };
			setPreview({ kind: "line", points: [p] });
			return;
		}
		if (tool === "path") return beginPath(p);
		if (
			tool === "brush" ||
			tool === "eraser" ||
			tool === "blur" ||
			tool === "dodge" ||
			tool === "heal"
		) {
			return beginPaint(e, p);
		}
		if (tool === "gradient") {
			stroke.current = { mode: "gradient", start: p, last: p, points: [p] };
			setPreview({ kind: "line", a: p, b: gradientEnd(p, p) });
			return;
		}
		if (tool === "shape") {
			stroke.current = { mode: "shape", start: p, last: p, points: [p] };
			setPreview({
				kind: "rect",
				rect: { x: p.x, y: p.y, w: 0, h: 0 },
				shape: shapeKind,
			});
			return;
		}
		if (tool === "crop") {
			stroke.current = { mode: "crop", start: p, last: p, points: [p] };
			setPreview({ kind: "rect", rect: { x: p.x, y: p.y, w: 0, h: 0 } });
			return;
		}
		if (tool === "marquee" || tool === "lasso") {
			stroke.current = {
				mode: tool,
				start: p,
				last: p,
				points: [p],
				selectionMode: selectionModeForEvent(e),
			};
			if (tool === "lasso") setPreview({ kind: "line", points: [p] });
			else setPreview({ kind: "rect", rect: { x: p.x, y: p.y, w: 0, h: 0 } });
			return;
		}
		if (tool === "wand") beginWand(e, p);
	}

	function moveHand(s: StrokeState, p: Point) {
		const stage = stageRef.current;
		if (!stage || !s.scroll) return;
		stage.scrollLeft = s.scroll.l - (p.x - s.start.x) * zoom;
		stage.scrollTop = s.scroll.t - (p.y - s.start.y) * zoom;
	}

	function moveOriginalText(s: StrokeState, p: Point): boolean {
		if (!s.originalText) return false;
		const dx = (p.x - s.start.x) / W;
		const dy = (p.y - s.start.y) / H;
		updateTextLayer(s.originalText.id, {
			x: clamp01(s.originalText.x + dx),
			y: clamp01(s.originalText.y + dy),
		});
		return true;
	}

	function moveOriginalPath(s: StrokeState, p: Point): boolean {
		if (!s.originalPath) return false;
		const original = s.originalPath;
		const dx = p.x - s.start.x;
		const dy = p.y - s.start.y;
		setPaths((items) =>
			items.map((path) =>
				path.id === original.id
					? {
							...path,
							points: original.points.map((pt) => ({
								x: pt.x + dx,
								y: pt.y + dy,
							})),
						}
					: path,
			),
		);
		return true;
	}

	function moveOriginalRaster(s: StrokeState, p: Point): boolean {
		if (!s.layerId || !s.original) return false;
		const canvas = rasterCanvases.current.get(s.layerId);
		if (!canvas) return true;
		const ctx = must(canvas.getContext("2d"));
		const dx = p.x - s.start.x;
		const dy = p.y - s.start.y;
		ctx.clearRect(0, 0, canvas.width, canvas.height);
		if (selection) {
			const moved = selectedPixelsForSource(s.original);
			const base = cloneCanvas(s.original);
			removeSelectionMask(base);
			ctx.drawImage(base, 0, 0);
			ctx.drawImage(moved, dx, dy);
		} else {
			ctx.drawImage(s.original, dx, dy);
		}
		setTick((t) => t + 1);
		return true;
	}

	function moveMove(s: StrokeState, p: Point) {
		if (moveOriginalText(s, p)) return;
		if (moveOriginalPath(s, p)) return;
		moveOriginalRaster(s, p);
	}

	function moveHistoryStroke(s: StrokeState, p: Point) {
		const c = s.layerId ? rasterCanvases.current.get(s.layerId) : null;
		const ctx = c?.getContext("2d");
		if (!ctx) return;
		historyStampAt(ctx, s.last, p);
		s.last = p;
		setTick((t) => t + 1);
	}

	function moveMaskStroke(s: StrokeState, p: Point) {
		const mask = s.layerId ? rasterMasks.current.get(s.layerId) : null;
		const ctx = mask?.getContext("2d");
		if (!ctx) return;
		paintMaskAt(ctx, s.mode, s.last, p);
		s.last = p;
		setTick((t) => t + 1);
	}

	function moveCloneStroke(s: StrokeState, p: Point) {
		const c = s.layerId ? rasterCanvases.current.get(s.layerId) : null;
		const ctx = c?.getContext("2d");
		if (!ctx) return;
		withSelection(ctx, "source-over", (target) => cloneAt(target, s.last, p));
		s.last = p;
		setTick((t) => t + 1);
	}

	function moveFreehand(s: StrokeState, p: Point, updateLast: boolean) {
		const last = s.points[s.points.length - 1];
		if (Math.hypot(p.x - last.x, p.y - last.y) >= 1.2) {
			s.points.push(p);
			setPreview({ kind: "line", points: [...s.points] });
		}
		if (updateLast) s.last = p;
	}

	function movePaintStroke(s: StrokeState, p: Point) {
		const c = s.layerId ? rasterCanvases.current.get(s.layerId) : null;
		const ctx = c?.getContext("2d");
		if (!ctx) return;
		paintAt(ctx, s.mode, s.last, p);
		s.last = p;
		setTick((t) => t + 1);
	}

	function moveRectPreview(s: StrokeState, p: Point) {
		setPreview({
			kind: "rect",
			rect: rectFrom(s.start, p),
			shape: s.mode === "shape" ? shapeKind : "rect",
		});
	}

	function move(e: React.PointerEvent<HTMLCanvasElement>) {
		if (!stroke.current || !baseImg) return;
		const s = stroke.current;
		const p = point(e);
		if (s.mode === "hand") return moveHand(s, p);
		if (s.mode === "move") return moveMove(s, p);
		if (s.mode === "history") return moveHistoryStroke(s, p);
		if (s.maskEdit) return moveMaskStroke(s, p);
		if (s.mode === "clone") return moveCloneStroke(s, p);
		if (s.mode === "pen") return moveFreehand(s, p, true);
		if (
			s.mode === "brush" ||
			s.mode === "eraser" ||
			s.mode === "blur" ||
			s.mode === "dodge" ||
			s.mode === "heal"
		) {
			return movePaintStroke(s, p);
		}
		if (s.mode === "lasso") return moveFreehand(s, p, false);
		if (s.mode === "shape" || s.mode === "crop" || s.mode === "marquee") {
			return moveRectPreview(s, p);
		}
		if (s.mode === "gradient") {
			setPreview({ kind: "line", a: s.start, b: gradientEnd(s.start, p) });
		}
	}
	function endShape(s: StrokeState, p: Point) {
		const rect = rectFrom(s.start, p);
		if (rect.w <= 1 || rect.h <= 1) return;
		const handle = beginRasterEdit("形状");
		if (!handle) return;
		const ctx = must(handle.canvas.getContext("2d"));
		withSelection(ctx, "source-over", (target) => {
			target.save();
			target.globalAlpha = Math.max(0.02, opacity / 100);
			traceShapePath(target, rect, shapeKind);
			if (shapeFill) {
				target.fillStyle = fg;
				target.fill();
				target.strokeStyle = bg;
				target.lineWidth = Math.max(1, size / 7);
				target.stroke();
			} else {
				target.strokeStyle = fg;
				target.lineWidth = Math.max(1, size / 3);
				target.lineJoin = "round";
				target.stroke();
			}
			target.restore();
		});
		setTick((t) => t + 1);
	}

	function endGradient(s: StrokeState, p: Point) {
		const handle = beginRasterEdit("渐变");
		if (!handle) return;
		const endpoint = gradientEnd(s.start, p);
		const ctx = must(handle.canvas.getContext("2d"));
		const g = ctx.createLinearGradient(
			s.start.x,
			s.start.y,
			endpoint.x,
			endpoint.y,
		);
		g.addColorStop(0, fg);
		g.addColorStop(1, bg);
		withSelection(ctx, "source-over", (target) => {
			target.save();
			target.globalAlpha = Math.max(0.02, opacity / 100);
			target.fillStyle = g;
			target.fillRect(0, 0, W, H);
			target.restore();
		});
		setTick((t) => t + 1);
	}

	function endPen(s: StrokeState) {
		if (s.points.length < 2) return;
		snapshot();
		const newPath = buildPenPath(s.points, paths.length + 1, fg, size);
		setPaths((items) => [...items, newPath]);
		setActivePathId(newPath.id);
		setActiveLayer(newPath.id);
		setLayerTab("paths");
		setPropTab("props");
		say(`已创建${newPath.name}`);
	}

	function end(e: React.PointerEvent<HTMLCanvasElement>) {
		const s = stroke.current;
		stroke.current = null;
		if (!s || !baseImg) return;
		const p = point(e);
		if (s.mode === "shape") endShape(s, p);
		else if (s.mode === "gradient") endGradient(s, p);
		else if (s.mode === "pen") endPen(s);
		else if (s.mode === "crop") {
			const rect = rectFrom(s.start, p);
			setCropRect(rect.w > 2 && rect.h > 2 ? clampRect(rect, W, H) : null);
		} else if (s.mode === "marquee") {
			const rect = rectFrom(s.start, p);
			const mode = s.selectionMode ?? selectionMode;
			if (rect.w > 2 && rect.h > 2)
				commitSelection({ kind: "rect", ...rect }, mode);
			else if (mode === "new") commitSelection(null, mode);
		} else if (s.mode === "lasso" && s.points.length > 4) {
			commitSelection(
				{ kind: "poly", points: s.points },
				s.selectionMode ?? selectionMode,
			);
		} else if (s.mode === "move") {
			setTick((t) => t + 1);
		}
		setPreview(null);
	}

	async function applyCrop(rectOverride?: Rect | null) {
		const sourceRect = rectOverride ?? cropRect;
		if (!sourceRect || !baseImg) return;
		const rect = clampRect(sourceRect, W, H);
		const newW = Math.max(1, Math.round(rect.w));
		const newH = Math.max(1, Math.round(rect.h));
		snapshot();
		const oldW = W;
		const oldH = H;
		const baseCanvas = document.createElement("canvas");
		baseCanvas.width = newW;
		baseCanvas.height = newH;
		must(baseCanvas.getContext("2d")).drawImage(
			baseImg,
			-rect.x,
			-rect.y,
			oldW,
			oldH,
		);
		const nextCanvases = new Map<string, HTMLCanvasElement>();
		for (const [id, canvas] of rasterCanvases.current) {
			const out = document.createElement("canvas");
			out.width = newW;
			out.height = newH;
			must(out.getContext("2d")).drawImage(
				canvas,
				-rect.x,
				-rect.y,
				oldW,
				oldH,
			);
			nextCanvases.set(id, out);
		}
		const nextMasks = new Map<string, HTMLCanvasElement>();
		for (const [id, mask] of rasterMasks.current) {
			const out = document.createElement("canvas");
			out.width = newW;
			out.height = newH;
			must(out.getContext("2d")).drawImage(mask, -rect.x, -rect.y, oldW, oldH);
			nextMasks.set(id, out);
		}
		try {
			const img = await loadImageElement(baseCanvas.toDataURL("image/png"));
			rasterCanvases.current = nextCanvases;
			rasterMasks.current = nextMasks;
			setBaseImg(img);
			setTextLayers((layers) =>
				layers.map((layer) => ({
					...layer,
					x: clamp01((layer.x * oldW - rect.x) / newW),
					y: clamp01((layer.y * oldH - rect.y) / newH),
				})),
			);
			setPaths((items) =>
				items.map((path) => ({
					...path,
					points: path.points.map((pt) => ({
						x: pt.x - rect.x,
						y: pt.y - rect.y,
					})),
				})),
			);
			setCropRect(null);
			setSelection(null);
			setPreview(null);
			maskOverlayCache.current = null;
			setTick((t) => t + 1);
			say(`已裁剪为 ${newW}×${newH}`);
		} catch (e) {
			say(`裁剪失败：${String((e as Error).message ?? e)}`);
		}
	}

	async function resizeImageTo(widthInput: number): Promise<boolean> {
		if (!baseImg) return false;
		const newW = Math.max(8, Math.min(8192, Math.round(widthInput)));
		if (!Number.isFinite(newW) || newW < 8) {
			say("请输入有效的宽度（8–8192 像素）");
			return false;
		}
		const newH = Math.max(4, Math.round((H * newW) / Math.max(1, W)));
		if (newW === W && newH === H) return true;
		snapshot();
		const sx = newW / Math.max(1, W);
		const sy = newH / Math.max(1, H);
		const baseCanvas = document.createElement("canvas");
		baseCanvas.width = newW;
		baseCanvas.height = newH;
		must(baseCanvas.getContext("2d")).drawImage(baseImg, 0, 0, newW, newH);
		const nextCanvases = new Map<string, HTMLCanvasElement>();
		for (const [id, canvas] of rasterCanvases.current) {
			const out = document.createElement("canvas");
			out.width = newW;
			out.height = newH;
			must(out.getContext("2d")).drawImage(canvas, 0, 0, newW, newH);
			nextCanvases.set(id, out);
		}
		const nextMasks = new Map<string, HTMLCanvasElement>();
		for (const [id, mask] of rasterMasks.current) {
			const out = document.createElement("canvas");
			out.width = newW;
			out.height = newH;
			must(out.getContext("2d")).drawImage(mask, 0, 0, newW, newH);
			nextMasks.set(id, out);
		}
		try {
			const img = await loadImageElement(baseCanvas.toDataURL("image/png"));
			rasterCanvases.current = nextCanvases;
			rasterMasks.current = nextMasks;
			setBaseImg(img);
			setPaths((items) =>
				items.map((path) => ({
					...path,
					points: path.points.map((pt) => ({ x: pt.x * sx, y: pt.y * sy })),
				})),
			);
			setSelection(null);
			setCropRect(null);
			setPreview(null);
			maskOverlayCache.current = null;
			setTick((t) => t + 1);
			say(`图像已缩放为 ${newW}×${newH}`);
			return true;
		} catch (e) {
			say(`缩放失败：${String((e as Error).message ?? e)}`);
			return false;
		}
	}

	function resizeImage() {
		if (!baseImg) return;
		const raw = window.prompt("输入新的宽度（像素，高度按比例）", String(W));
		if (raw == null || !raw.trim()) return;
		void resizeImageTo(Number(raw));
	}

	function reset() {
		if (!baseImg) return;
		historyToken.current += 1;
		historyBrushToken.current += 1;
		historyBrushCanvas.current = null;
		setHistoryBrushReady(false);
		setMaskEditId(null);
		setHist([]);
		setRedo([]);
		const initial = initialSnapRef.current;
		if (initial) {
			void restoreSnapshot(initial);
			say("已恢复初始状态");
			return;
		}
		setAdjust({ ...DEFAULT_ADJUST });
		setColorOn(true);
		setBaseOn(true);
		setTextLayers([toTextLayer(DEFAULT_TEXT)]);
		setActiveTextId("text");
		setPaths([]);
		setActivePathId(null);
		setRasters([]);
		rasterCanvases.current = new Map();
		rasterMasks.current = new Map();
		setSelection(null);
		setCropRect(null);
		setPreview(null);
		setChannelView("rgb");
		setActiveLayer("color");
		maskOverlayCache.current = null;
		setTick((t) => t + 1);
		say("已恢复初始状态");
	}

	async function saveCopy(): Promise<string | null> {
		if (!projectId || !baseImg) {
			say("先从左边的素材库选一张图片");
			return null;
		}
		setSaving(true);
		try {
			const c = flatten();
			const b64 = c.toDataURL("image/png").split(",")[1];
			const assetId = await uploadPng(
				projectId,
				b64,
				`edited-${Date.now()}.png`,
			);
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

	async function savePsd(): Promise<string | null> {
		if (!projectId || !baseImg || !image) {
			say("先从左边的素材库选一张图片");
			return null;
		}
		if (W * H > 8192 * 8192) {
			say("画布超过 8192px，PSD 保存会失败");
			return null;
		}
		setSaving(true);
		try {
			const layers: AdobePsdLayerInput[] = [];
			const baseCanvas = document.createElement("canvas");
			const baseSize = drawPhotoBase(
				baseCanvas,
				baseImg,
				adjust,
				colorOn,
				Math.max(W, H),
			);
			if (!baseSize) throw new Error("画布创建失败");
			layers.push({
				name: colorOn ? "底图 · 已调色" : "底图",
				visible: baseOn,
				opacity: 255,
				blend: "norm",
				left: 0,
				top: 0,
				width: baseSize.w,
				height: baseSize.h,
				png_base64: pngBase64(baseCanvas),
			});
			for (const r of rasters) {
				const c = rasterCanvases.current.get(r.id);
				if (!c) continue;
				const baked = bakeRasterLayer(
					r,
					c,
					rasterMasks.current.get(r.id) ?? null,
				);
				layers.push({
					name: r.name,
					visible: r.visible,
					opacity: Math.max(
						0,
						Math.min(255, Math.round((r.opacity / 100) * 255)),
					),
					blend: cssBlendToPsd(r.blend),
					left: 0,
					top: 0,
					width: baked.width,
					height: baked.height,
					png_base64: pngBase64(baked),
				});
			}
			for (const path of paths) {
				if (
					!path.visible ||
					path.points.length < 2 ||
					(!path.stroke && !path.fill)
				)
					continue;
				const c = document.createElement("canvas");
				c.width = W;
				c.height = H;
				drawPhotoPath(c, path);
				layers.push({
					name: path.name,
					visible: true,
					opacity: 255,
					blend: "norm",
					left: 0,
					top: 0,
					width: W,
					height: H,
					png_base64: pngBase64(c),
				});
			}
			for (const layer of textLayers) {
				if (!layer.value.trim()) continue;
				const c = document.createElement("canvas");
				c.width = W;
				c.height = H;
				const ctx = must(c.getContext("2d"));
				ctx.save();
				ctx.globalAlpha = Math.max(0, Math.min(1, layer.opacity ?? 1));
				drawPhotoText(c, W, H, { ...layer, on: true }, true);
				ctx.restore();
				layers.push({
					name: layer.name || "文字",
					visible: layer.visible && layer.on,
					opacity: 255,
					blend: "norm",
					left: 0,
					top: 0,
					width: W,
					height: H,
					png_base64: pngBase64(c),
				});
			}
			if (layers.length === 0) throw new Error("没有可保存的图层");
			const bytes = layers.reduce(
				(sum, layer) => sum + layer.png_base64.length,
				0,
			);
			if (bytes > 40 * 1024 * 1024) {
				throw new Error("图层数据超过 40MB，先降低画布尺寸或合并图层");
			}
			const stamp = new Date()
				.toLocaleString("sv-SE", { hour12: false })
				.replace(/[: ]/g, "-");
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

	function setBlend(v: GlobalCompositeOperation) {
		if (!activeRasterLayer || activeRasterLayer.locked) return;
		snapshot();
		setRasters((rs) =>
			rs.map((r) => (r.id === activeRasterLayer.id ? { ...r, blend: v } : r)),
		);
	}

	function setLayerOpacity(v: number) {
		if (!activeRasterLayer || activeRasterLayer.locked) return;
		setRasters((rs) =>
			rs.map((r) =>
				r.id === activeRasterLayer.id
					? { ...r, opacity: Math.max(0, Math.min(100, v)) }
					: r,
			),
		);
	}

	function addLayerAction(name?: string) {
		if (!baseImg) return null;
		snapshot();
		return addRaster(name);
	}

	function selectLayerRow(row: { id: string; kind: string }) {
		setMaskEditId(null);
		setActiveLayer(row.id);
		if (row.kind === "text") {
			setActiveTextId(row.id);
			setPropTab("props");
		} else if (row.kind === "adjust") {
			setPropTab("adjust");
		}
	}

	function toggleRow(id: string) {
		const textLayer = textLayers.find((layer) => layer.id === id);
		if (textLayer) {
			snapshot();
			const next = !(textLayer.visible && textLayer.on);
			updateTextLayer(id, { on: next, visible: next });
			return;
		}
		if (id === "color") {
			snapshot();
			setColorOn((v) => !v);
			return;
		}
		if (id === "base") {
			snapshot();
			setBaseOn((v) => !v);
			return;
		}
		snapshot();
		setRasters((rs) =>
			rs.map((r) => (r.id === id ? { ...r, visible: !r.visible } : r)),
		);
	}

	function deleteActiveText() {
		const target =
			textLayers.find((layer) => layer.id === activeLayer) ??
			textLayers.find((layer) => layer.id === activeTextId);
		if (!target) {
			say("当前没有文字图层");
			return;
		}
		if (target.locked) {
			say("文字图层已锁定，先解锁");
			return;
		}
		snapshot();
		setTextLayers((layers) => layers.filter((layer) => layer.id !== target.id));
		if (activeLayer === target.id) setActiveLayer("color");
		const rest = textLayers.filter((layer) => layer.id !== target.id);
		setActiveTextId(rest[0]?.id ?? "text");
		say("已删除文字图层");
	}

	function deleteLayer() {
		const textLayer = textLayers.find((layer) => layer.id === activeLayer);
		if (textLayer) {
			deleteActiveText();
			return;
		}
		if (activeRasterLayer) {
			if (activeRasterLayer.locked) {
				say("图层已锁定，先解锁再删除");
				return;
			}
			snapshot();
			rasterCanvases.current.delete(activeRasterLayer.id);
			rasterMasks.current.delete(activeRasterLayer.id);
			if (maskEditId === activeRasterLayer.id) setMaskEditId(null);
			setRasters((rs) => rs.filter((r) => r.id !== activeRasterLayer.id));
			setActiveLayer("color");
			say(`已删除图层「${activeRasterLayer.name}」`);
			return;
		}
		if (activeLayer === "color") {
			snapshot();
			setColorOn(false);
			say("已关闭调色图层");
			return;
		}
		if (activeLayer === "base") {
			snapshot();
			setBaseOn(false);
			say("已隐藏背景图层");
			return;
		}
		say("没有可删除的图层");
	}

	function toggleLock(id = activeRasterLayer?.id) {
		if (!id) {
			say("先选中栅格图层");
			return;
		}
		const layer = rasters.find((r) => r.id === id);
		if (!layer) return;
		snapshot();
		setRasters((rs) =>
			rs.map((r) => (r.id === id ? { ...r, locked: !r.locked } : r)),
		);
		say(layer.locked ? "已解锁图层" : "已锁定图层");
	}

	function cycleLayerFx(id = activeRasterLayer?.id) {
		if (!id) {
			say("先选中栅格图层");
			return;
		}
		const layer = rasters.find((r) => r.id === id);
		if (!layer) return;
		const order: ("none" | "shadow" | "glow")[] = ["none", "shadow", "glow"];
		const next =
			order[(order.indexOf(layer.styleFx ?? "none") + 1) % order.length];
		snapshot();
		setRasters((rs) =>
			rs.map((r) => (r.id === id ? { ...r, styleFx: next } : r)),
		);
		say(
			next === "none"
				? "已关闭图层样式"
				: next === "shadow"
					? "已添加投影"
					: "已添加外发光",
		);
	}

	function setLayerMask(id: string, enable: boolean) {
		const layer = rasters.find((r) => r.id === id);
		if (!layer) return;
		if (layer.locked) {
			say("图层已锁定，先解锁");
			return;
		}
		const existing = rasterMasks.current.has(id);
		if (enable === existing) return;
		snapshot();
		if (enable) {
			const mask = selection
				? cloneMaskOfSelection(selection, W, H)
				: fullMaskCanvas(W, H);
			rasterMasks.current.set(id, mask);
			setRasters((rs) =>
				rs.map((r) => (r.id === id ? { ...r, hasMask: true } : r)),
			);
			say(selection ? "已用当前选区创建蒙版" : "已添加白色蒙版");
		} else {
			rasterMasks.current.delete(id);
			if (maskEditId === id) setMaskEditId(null);
			setRasters((rs) =>
				rs.map((r) => (r.id === id ? { ...r, hasMask: false } : r)),
			);
			say("已移除蒙版");
		}
	}

	function toggleLayerMask(id = activeRasterLayer?.id) {
		if (!id) {
			say("先选中栅格图层");
			return;
		}
		const existing = rasterMasks.current.has(id);
		setLayerMask(id, !existing);
	}

	function setLayerGroup(id: string, group: string) {
		const layer = rasters.find((r) => r.id === id);
		if (!layer) return;
		snapshot();
		const clean = group.trim();
		setRasters((rs) =>
			rs.map((r) => (r.id === id ? { ...r, group: clean || undefined } : r)),
		);
		say(clean ? `已归入组「${clean}」` : "已移出组");
	}

	function promptLayerGroup() {
		if (!activeRasterLayer) return;
		const next = window.prompt(
			"组名（留空移出组）",
			activeRasterLayer.group ?? "",
		);
		if (next == null) return;
		setLayerGroup(activeRasterLayer.id, next);
	}

	function renameLayerById(id: string, nextName: string) {
		const clean = nextName.trim();
		if (!clean) return false;
		const textLayer = textLayers.find((layer) => layer.id === id);
		if (textLayer) {
			if (textLayer.locked) {
				say("文字图层已锁定，先解锁");
				return false;
			}
			snapshot();
			updateTextLayer(id, { name: clean });
			return true;
		}
		const raster = rasters.find((layer) => layer.id === id);
		if (!raster) return false;
		snapshot();
		setRasters((rs) =>
			rs.map((r) => (r.id === id ? { ...r, name: clean } : r)),
		);
		return true;
	}

	function renameLayer(id: string, current: string) {
		const next = window.prompt("图层名称", current);
		if (next == null) return;
		renameLayerById(id, next);
	}

	function duplicateLayer(layerId?: string, explicitName?: string) {
		const id = layerId ?? activeLayer;
		const textLayer = textLayers.find((layer) => layer.id === id);
		if (textLayer) {
			snapshot();
			const newId = appendTextLayer({
				...textLayer,
				id: undefined,
				name: explicitName || `${textLayer.name} 拷贝`,
				x: clamp01(textLayer.x + 0.02),
				y: clamp01(textLayer.y + 0.02),
				visible: true,
				on: true,
			});
			say("已复制文字图层");
			return newId;
		}
		const raster = rasters.find((layer) => layer.id === id);
		if (!raster) return null;
		const source = rasterCanvases.current.get(raster.id);
		if (!source) return null;
		snapshot();
		const added = addRaster(explicitName || `${raster.name} 拷贝`, {
			visible: raster.visible,
			opacity: raster.opacity,
			blend: raster.blend,
			styleFx: raster.styleFx,
			group: raster.group,
			hasMask: raster.hasMask,
		});
		if (!added) return null;
		must(added.canvas.getContext("2d")).drawImage(source, 0, 0);
		const mask = rasterMasks.current.get(raster.id);
		if (mask) rasterMasks.current.set(added.id, cloneCanvas(mask));
		setTick((t) => t + 1);
		say("已复制图层");
		return added.id;
	}

	function moveLayer(dir: -1 | 1) {
		if (!activeRasterLayer) return;
		const i = rasters.findIndex((r) => r.id === activeRasterLayer.id);
		const j = i + dir;
		if (i < 0 || j < 0 || j >= rasters.length) return;
		snapshot();
		setRasters((rs) => {
			const next = [...rs];
			[next[i], next[j]] = [next[j], next[i]];
			return next;
		});
		say(dir < 0 ? "图层下移一层" : "图层上移一层");
	}

	const layerRows = useMemo(() => {
		const rows: {
			id: string;
			name: string;
			visible: boolean;
			opacity: number;
			kind: string;
			locked?: boolean;
			mask?: boolean;
			styleFx?: string;
			group?: string;
		}[] = [];
		for (const layer of [...textLayers].reverse()) {
			if (
				layer.value ||
				layer.on ||
				layer.visible ||
				textLayers.length <= 1 ||
				activeLayer === layer.id
			) {
				rows.push({
					id: layer.id,
					name: layer.name,
					visible: layer.visible && layer.on,
					opacity: Math.round((layer.opacity ?? 1) * 100),
					kind: "text",
					locked: layer.locked,
					group: layer.group,
				});
			}
		}
		for (const r of [...rasters].reverse()) {
			rows.push({
				id: r.id,
				name: r.name,
				visible: r.visible,
				opacity: r.opacity,
				kind: "raster",
				locked: r.locked,
				mask: r.hasMask,
				styleFx: r.styleFx,
				group: r.group,
			});
		}
		rows.push({
			id: "color",
			name: colorOn ? "调色 · 已启用" : "调色",
			visible: colorOn,
			opacity: 100,
			kind: "adjust",
		});
		rows.push({
			id: "base",
			name: "背景",
			visible: baseOn,
			opacity: 100,
			kind: "base",
		});
		return rows;
	}, [rasters, textLayers, activeLayer, colorOn, baseOn]);

	function replaceCanvasRegion(
		target: HTMLCanvasElement,
		filtered: HTMLCanvasElement,
	) {
		const ctx = must(target.getContext("2d"));
		const original = cloneCanvas(target);
		ctx.clearRect(0, 0, target.width, target.height);
		ctx.drawImage(original, 0, 0);
		if (selection) {
			const masked = cloneCanvas(filtered);
			const mctx = must(masked.getContext("2d"));
			mctx.globalCompositeOperation = "destination-in";
			mctx.drawImage(
				selectionMaskCanvas(selection, target.width, target.height),
				0,
				0,
			);
			ctx.drawImage(masked, 0, 0);
		} else {
			ctx.clearRect(0, 0, target.width, target.height);
			ctx.drawImage(filtered, 0, 0);
		}
	}

	function filterTarget(): { canvas: HTMLCanvasElement; id: string } | null {
		if (!image) return null;
		const handle = beginRasterEdit("滤镜图层");
		if (!handle) return null;
		if (handle.created) {
			// 未选中栅格图层时，新滤镜图层从当前可见合成开始，避免只复制未调色底图。
			must(handle.canvas.getContext("2d")).drawImage(flatten(), 0, 0);
		}
		return { canvas: handle.canvas, id: handle.id };
	}

	function applyFilter(kind: string) {
		const target = filterTarget();
		if (!target) return;
		const c = target.canvas;
		const ctx = must(c.getContext("2d"));
		const img = ctx.getImageData(0, 0, c.width, c.height);
		if (kind === "blur" || kind === "sharpen") {
			applyBlurFilter(kind, c);
			return;
		}
		applyPixelFilter(kind, img.data, c.width, c.height);
		const filtered = document.createElement("canvas");
		filtered.width = c.width;
		filtered.height = c.height;
		must(filtered.getContext("2d")).putImageData(img, 0, 0);
		replaceCanvasRegion(c, filtered);
		setTick((t2) => t2 + 1);
		dayLog(kind);
		setMenu(null);
	}

	function applyBlurFilter(kind: string, c: HTMLCanvasElement) {
		const filtered = document.createElement("canvas");
		filtered.width = c.width;
		filtered.height = c.height;
		const fctx = must(filtered.getContext("2d"));
		fctx.filter = kind === "blur" ? "blur(3px)" : "contrast(1.25)";
		fctx.drawImage(c, 0, 0);
		fctx.filter = "none";
		replaceCanvasRegion(c, filtered);
		setTick((t2) => t2 + 1);
		setMenu(null);
		say(kind === "blur" ? "已应用：高斯模糊" : "已应用：锐化");
	}

	function applyPixelFilter(
		kind: string,
		d: Uint8ClampedArray,
		width: number,
		height: number,
	) {
		const src = new Uint8ClampedArray(d);
		if (kind === "gray") {
			for (let i = 0; i < d.length; i += 4) {
				const v = Math.round(
					d[i] * 0.299 + d[i + 1] * 0.587 + d[i + 2] * 0.114,
				);
				d[i] = d[i + 1] = d[i + 2] = v;
			}
		} else if (kind === "invert") {
			for (let i = 0; i < d.length; i += 4) {
				d[i] = 255 - d[i];
				d[i + 1] = 255 - d[i + 1];
				d[i + 2] = 255 - d[i + 2];
			}
		} else if (kind === "pixelate") {
			pixelateData(d, src, width, height);
		} else if (kind === "emboss" || kind === "edges" || kind === "sketch") {
			applyKernelData(d, src, width, height, kind);
		} else if (kind === "oil") {
			const levels = 6;
			for (let i = 0; i < d.length; i += 4) {
				d[i] = quantize(d[i], levels);
				d[i + 1] = quantize(d[i + 1], levels);
				d[i + 2] = quantize(d[i + 2], levels);
			}
		}
	}

	function dayLog(kind: string) {
		const labels: Record<string, string> = {
			gray: "去色",
			invert: "反相",
			pixelate: "像素化",
			emboss: "浮雕效果",
			edges: "查找边缘",
			sketch: "素描",
			oil: "油画",
		};
		say(`已应用滤镜：${labels[kind] ?? kind}`);
	}

	function extrude3d() {
		const t = filterTarget();
		if (!t) return;
		const filtered = document.createElement("canvas");
		filtered.width = t.canvas.width;
		filtered.height = t.canvas.height;
		const ctx = must(filtered.getContext("2d"));
		const depth = Math.max(
			8,
			Math.round(Math.min(t.canvas.width, t.canvas.height) * 0.025),
		);
		for (let i = depth; i > 0; i -= 1) {
			ctx.globalAlpha = 0.1 + (1 - i / depth) * 0.12;
			ctx.drawImage(t.canvas, i, i);
		}
		ctx.globalAlpha = 1;
		ctx.drawImage(t.canvas, 0, 0);
		replaceCanvasRegion(t.canvas, filtered);
		setTick((t2) => t2 + 1);
		setMenu(null);
		say("3D 凸出：已生成厚度，可继续调图层透明度");
	}

	function rotate3d(deg: number) {
		const t = filterTarget();
		if (!t) return;
		const filtered = document.createElement("canvas");
		filtered.width = t.canvas.width;
		filtered.height = t.canvas.height;
		const ctx = must(filtered.getContext("2d"));
		ctx.save();
		ctx.translate(filtered.width / 2, filtered.height / 2);
		ctx.rotate((deg * Math.PI) / 180);
		ctx.drawImage(t.canvas, -t.canvas.width / 2, -t.canvas.height / 2);
		ctx.restore();
		replaceCanvasRegion(t.canvas, filtered);
		setTick((t2) => t2 + 1);
		setMenu(null);
		say(`3D 旋转：${deg}°`);
	}

	async function flattenImage() {
		if (!baseImg) return;
		snapshot();
		const c = document.createElement("canvas");
		c.width = W;
		c.height = H;
		const ctx = must(c.getContext("2d"));
		if (baseOn) {
			ctx.save();
			ctx.filter = colorOn
				? `brightness(${adjust.brightness}%) contrast(${adjust.contrast}%) saturate(${adjust.saturate}%) hue-rotate(${adjust.hue}deg) blur(${adjust.blur}px)`
				: "none";
			ctx.drawImage(baseImg, 0, 0);
			ctx.restore();
		}
		for (const r of rasters) {
			const rc = rasterCanvases.current.get(r.id);
			if (!rc || !r.visible) continue;
			drawRasterLayer(ctx, r, rc, rasterMasks.current.get(r.id) ?? null);
		}
		for (const path of paths) {
			if (path.visible) drawPhotoPath(c, path);
		}
		try {
			const img = await loadImageElement(c.toDataURL("image/png"));
			setBaseImg(img);
			setRasters([]);
			rasterCanvases.current = new Map();
			rasterMasks.current = new Map();
			setPaths([]);
			setActivePathId(null);
			setAdjust({ ...DEFAULT_ADJUST });
			setColorOn(true);
			setBaseOn(true);
			setActiveLayer("color");
			setTick((t) => t + 1);
			say("已拼合图层（文字图层保留）");
		} catch (e) {
			say(`拼合失败：${String((e as Error).message ?? e)}`);
		}
		setMenu(null);
	}

	async function importCanvas(c: HTMLCanvasElement, name: string) {
		if (!projectId) return;
		const b64 = c.toDataURL("image/png").split(",")[1];
		const assetId = await uploadPng(projectId, b64, name);
		onSaved();
		say(`已导出为新素材 · ${assetId.slice(0, 14)}`);
	}

	async function contactSheet() {
		if (!baseImg) return;
		const c = flatten();
		const out = document.createElement("canvas");
		out.width = Math.max(1, Math.round(c.width * 0.5)) * 2;
		out.height = Math.max(1, Math.round(c.height * 0.5)) * 2;
		const ctx = must(out.getContext("2d"));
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
		if (!image) return;
		const raw = window.prompt(
			"镜头校正强度（-100 枕形 … +100 桶形，0 取消）",
			"25",
		);
		if (raw == null) return;
		const strength = Number(raw);
		if (!Number.isFinite(strength) || Math.abs(strength) < 0.01) {
			setMenu(null);
			return;
		}
		const t = filterTarget();
		if (!t) return;
		const value = Math.max(-100, Math.min(100, strength));
		const filtered = lensRemap(t.canvas, value);
		replaceCanvasRegion(t.canvas, filtered);
		setTick((t2) => t2 + 1);
		setMenu(null);
		say(`镜头校正：${value > 0 ? "桶形" : "枕形"} ${Math.abs(value)}%`);
	}

	function editText() {
		const v = window.prompt("文字内容", text.value);
		if (v == null) return;
		snapshot();
		setText((t) => ({ ...t, value: v, on: true }));
		setTool("text");
		setMenu(null);
	}

	function selectAll() {
		snapshot();
		setSelection({ kind: "rect", x: 0, y: 0, w: W, h: H });
	}

	function clearSelection() {
		if (!selection) return;
		snapshot();
		setSelection(null);
		setCropRect(null);
	}

	function invertCurrentSelection() {
		if (!selection) {
			say("先框一个选区");
			return;
		}
		const next = invertSelection(selection, W, H);
		snapshot();
		setSelection(next);
		say(next ? "已反选" : "反选后为空");
	}

	function updatePath(id: string, patch: Partial<PhotoPath>) {
		if (!paths.some((p) => p.id === id)) return;
		snapshot();
		setPaths((items) =>
			items.map((path) => (path.id === id ? { ...path, ...patch, id } : path)),
		);
	}

	function deletePath(id = activePathId) {
		if (!id) return;
		const target = paths.find((path) => path.id === id);
		if (!target) return;
		snapshot();
		setPaths((items) => items.filter((path) => path.id !== id));
		if (activePathId === id) setActivePathId(null);
		if (activeLayer === id) setActiveLayer("color");
		say(`已删除${target.name}`);
	}

	function menuItems(
		name: string,
	): { label: string; run: () => void; disabled?: boolean; sep?: boolean }[] {
		const key = name.replace(/\(.*\)$/, "");
		switch (key) {
			case "文件":
				return [
					{
						label: "保存为 PSD…",
						run: () => {
							void savePsd();
						},
					},
					{
						label: "导出为新素材",
						run: () => void saveCopy(),
						disabled: !image,
					},
					{ label: "返回剪辑", run: () => onBack?.() },
					{ label: "关闭", run: () => onBack?.(), sep: true },
				];
			case "编辑":
				return [
					{ label: "撤销  Ctrl+Z", run: undo, disabled: hist.length === 0 },
					{
						label: "重做  Ctrl+Shift+Z",
						run: redoLast,
						disabled: redo.length === 0,
					},
					{ label: "恢复初始状态", run: reset, sep: true },
				];
			case "图像":
				return [
					{
						label: "亮度/对比度…",
						run: () => {
							setPropTab("adjust");
							setMenu(null);
						},
					},
					{
						label: "色相/饱和度…",
						run: () => {
							setPropTab("adjust");
							setMenu(null);
						},
					},
					{
						label: "自动对比度",
						run: () => {
							snapshot();
							setAdjust((a) => ({
								...a,
								contrast: Math.min(200, a.contrast + 12),
							}));
							setMenu(null);
							say("自动对比度：+12");
						},
					},
					{ label: "去色", run: () => applyFilter("gray") },
					{
						label: "反相  Ctrl+I",
						run: () => applyFilter("invert"),
						sep: true,
					},
					{
						label: `图像大小：${W} × ${H} px`,
						run: resizeImage,
						sep: true,
					},
					{
						label: "裁剪到选区",
						run: () => {
							if (!selection) {
								say("先框一个选区");
							} else {
								const bounds = clampRect(selectionBounds(selection), W, H);
								void applyCrop(bounds);
							}
							setMenu(null);
						},
						disabled: !selection,
					},
				];
			case "图层":
				return [
					{
						label: "新建图层",
						run: () => {
							addLayerAction();
							setMenu(null);
						},
					},
					{
						label: "复制图层",
						run: () => {
							duplicateLayer();
							setMenu(null);
						},
						disabled: !activeRasterLayer && !activeTextIsSelected,
					},
					{
						label: "向上移动一层",
						run: () => {
							moveLayer(1);
							setMenu(null);
						},
						disabled: !activeRasterLayer,
					},
					{
						label: "向下移动一层",
						run: () => {
							moveLayer(-1);
							setMenu(null);
						},
						disabled: !activeRasterLayer,
					},
					{
						label: activeRasterLayer?.locked ? "解锁图层" : "锁定图层",
						run: () => {
							toggleLock();
							setMenu(null);
						},
						disabled: !activeRasterLayer,
					},
					{
						label: activeRasterLayer?.hasMask ? "移除图层蒙版" : "添加图层蒙版",
						run: () => {
							toggleLayerMask();
							setMenu(null);
						},
						disabled: !activeRasterLayer,
					},
					{
						label: maskEditId ? "退出蒙版编辑" : "编辑图层蒙版",
						run: () => {
							if (!activeRasterLayer?.hasMask) {
								say("先给当前图层添加蒙版");
							} else {
								setMaskEditId(maskEditId ? null : activeRasterLayer.id);
								setTool("brush");
								say(
									maskEditId
										? "已退出蒙版编辑"
										: "蒙版编辑：白色显示 / 黑色隐藏",
								);
							}
							setMenu(null);
						},
						disabled: !activeRasterLayer?.hasMask,
					},
					{ label: "拼合图像", run: () => void flattenImage() },
					{
						label: "删除图层",
						run: () => {
							deleteLayer();
							setMenu(null);
						},
						disabled: !activeRasterLayer && !activeTextIsSelected,
					},
				];
			case "选择":
				return [
					{
						label: "全选  Ctrl+A",
						run: () => {
							selectAll();
							setMenu(null);
						},
					},
					{
						label: "取消选择  Ctrl+D",
						run: () => {
							clearSelection();
							setMenu(null);
						},
					},
					{
						label: "反选",
						run: () => {
							invertCurrentSelection();
							setMenu(null);
						},
						disabled: !selection,
					},
					{
						label: `羽化选区${selectionFeather > 0 ? ` (${selectionFeather}px)` : "…"}`,
						run: () => {
							if (!selection) {
								say("先框一个选区");
							} else {
								const raw = window.prompt(
									"羽化半径（像素）",
									String(selectionFeather || 8),
								);
								if (raw != null) {
									const radius = Math.max(
										0,
										Math.min(120, Math.round(Number(raw) || 0)),
									);
									const next = featherSelection(selection, W, H, radius);
									snapshot();
									setSelection(next);
									setSelectionFeather(radius);
									say(radius > 0 ? `选区已羽化 ${radius}px` : "已取消羽化");
								}
							}
							setMenu(null);
						},
						disabled: !selection,
					},
					{
						label: "应用裁剪",
						run: () => {
							void applyCrop();
							setMenu(null);
						},
						disabled: !cropRect,
					},
				];
			case "滤镜":
				return [
					{ label: "高斯模糊", run: () => applyFilter("blur") },
					{ label: "锐化", run: () => applyFilter("sharpen") },
					{ label: "像素化…", run: () => applyFilter("pixelate") },
					{ label: "浮雕效果", run: () => applyFilter("emboss") },
					{ label: "查找边缘", run: () => applyFilter("edges") },
					{ label: "油画", run: () => applyFilter("oil") },
					{ label: "素描", run: () => applyFilter("sketch") },
					{
						label: "相机模糊（提高柔化）",
						run: () => {
							snapshot();
							setAdjust((a) => ({ ...a, blur: Math.min(30, a.blur + 2) }));
							setMenu(null);
						},
						sep: true,
					},
					{
						label: "降低柔化",
						run: () => {
							snapshot();
							setAdjust((a) => ({ ...a, blur: Math.max(0, a.blur - 2) }));
							setMenu(null);
						},
					},
				];
			case "视图":
				return [
					{
						label: "放大  Ctrl++",
						run: () => setZoom((z) => Math.min(8, z * 1.25)),
					},
					{
						label: "缩小  Ctrl+-",
						run: () => setZoom((z) => Math.max(0.02, z / 1.25)),
					},
					{ label: "适合窗口  Ctrl+0", run: fit },
					{ label: "实际像素 100%", run: () => setZoom(1) },
				];
			case "窗口":
				return [
					{
						label: "颜色/色板/渐变",
						run: () => {
							setColorTab("color");
							setMenu(null);
						},
					},
					{
						label: "图层/通道/路径",
						run: () => {
							setLayerTab("layers");
							setMenu(null);
						},
					},
					{
						label: "属性/调整/库",
						run: () => {
							setPropTab("adjust");
							setMenu(null);
						},
					},
				];
			case "文字":
				return [
					{
						label: "新建文字图层",
						run: () => {
							snapshot();
							const id = appendTextLayer({
								x: 0.5,
								y: 0.5,
								value: "输入文字",
								on: true,
								visible: true,
							});
							setActiveTextId(id);
							setTool("text");
							setLayerTab("layers");
							setPropTab("props");
							setMenu(null);
						},
					},
					{ label: "编辑文字内容…", run: editText },
					{
						label: "字号增大",
						run: () =>
							setText((t) => ({ ...t, size: Math.min(240, t.size + 4) })),
					},
					{
						label: "字号减小",
						run: () =>
							setText((t) => ({ ...t, size: Math.max(8, t.size - 4) })),
					},
					{
						label: "文字颜色：白",
						run: () => {
							setText((t) => ({ ...t, color: "#ffffff" }));
							setMenu(null);
						},
					},
					{
						label: "文字颜色：黑",
						run: () => {
							setText((t) => ({ ...t, color: "#000000" }));
							setMenu(null);
						},
					},
					{
						label: text.visible && text.on ? "隐藏文字图层" : "显示文字图层",
						run: () => {
							snapshot();
							setText((t) => ({
								...t,
								on: !(t.visible && t.on),
								visible: !(t.visible && t.on),
							}));
							setMenu(null);
						},
						sep: true,
					},
					{
						label: "删除文字图层",
						run: () => {
							deleteActiveText();
							setMenu(null);
						},
					},
				];
			case "3D":
				return [
					{ label: "从当前图层新建 3D 凸出", run: extrude3d },
					{ label: "3D 旋转 +15°", run: () => rotate3d(15) },
					{ label: "3D 旋转 -15°", run: () => rotate3d(-15) },
					{
						label: "撤销上一步（恢复平面）",
						run: () => {
							undo();
							setMenu(null);
						},
						sep: true,
					},
					{
						label: "渲染 3D 图层（需外部 3D 工具）",
						run: () => say("3D 为位图模拟，复杂模型请外部完成后导入"),
						disabled: true,
					},
				];
			case "增效工具":
				return [
					{
						label: "图像处理器（导出当前视图）",
						run: () => {
							void saveCopy();
							setMenu(null);
						},
					},
					{ label: "联系表 II（2×2 拼图）", run: () => void contactSheet() },
					{ label: "镜头校正", run: lensCorrect },
				];
			case "帮助":
				return [
					{
						label:
							"快捷键：V 移动 / M 选框 / L 套索 / W 魔棒 / B 画笔 / E 橡皮 / T 文字 / P 钢笔 / U 形状",
						run: () =>
							say(
								"快捷键：V 移动 · M 选框 · L 套索 · W 魔棒 · B 画笔 · E 橡皮 · T 文字 · P 钢笔 · U 形状 · Ctrl+Z 撤销 · Ctrl+D 取消选择",
							),
					},
				];
			default:
				return [
					{
						label: `暂无动作：${name}`,
						run: () => say("这个菜单没有可用动作"),
						disabled: true,
					},
				];
		}
	}

	const photoSnapshot = () => ({
		open: true,
		asset_id: image?.asset_id ?? null,
		name: image ? basename(image.rel_path) : null,
		width: W || null,
		height: H || null,
		zoom: Math.round(zoom * 1000) / 1000,
		tool,
		tool_label: TOOLS.find((t) => t.id === tool)?.label ?? tool,
		options: {
			size,
			opacity,
			angle,
			fg,
			bg,
			blend,
			sample_all: sampleAll,
			protect,
			wand_tolerance: wandTolerance,
			wand_contiguous: wandContiguous,
			shape_kind: shapeKind,
			shape_fill: shapeFill,
			dodge_burn: dodgeBurn,
			selection_mode: selectionMode,
			selection_feather: selectionFeather,
			mask_edit_layer: maskEditId,
			history_source: historySourceValue,
			history_ready: historyBrushReady,
		},
		adjust,
		color_on: colorOn,
		base_on: baseOn,
		channel: channelView,
		text,
		active_text_id: activeTextId,
		texts: textLayers.map((layer) => ({
			id: layer.id,
			name: layer.name,
			value: layer.value,
			color: layer.color,
			size: layer.size,
			x: layer.x,
			y: layer.y,
			on: layer.on,
			visible: layer.visible,
			opacity: layer.opacity,
			locked: layer.locked ?? false,
			group: layer.group ?? null,
		})),
		paths: paths.map((path) => ({
			id: path.id,
			name: path.name,
			points: path.points.length,
			closed: path.closed,
			stroke: path.stroke,
			fill: path.fill,
			color: path.color,
			width: path.width,
			visible: path.visible,
		})),
		active_path_id: activePathId,
		active_layer: activeLayer,
		layers: layerRows,
		selection: selectionSummary(selection),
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
		const num = (v: unknown, d: number) =>
			typeof v === "number" && Number.isFinite(v) ? v : d;
		const str = (v: unknown) => (typeof v === "string" ? v : "");
		const bool = (v: unknown, d: boolean) => (typeof v === "boolean" ? v : d);
		const clampN = (v: unknown, d: number, lo: number, hi: number) =>
			Math.min(hi, Math.max(lo, num(v, d)));
		const extra: Record<string, unknown> = {};

		switch (cmd.command) {
			case "photo_state":
				return snapRef.current;
			case "photo_reset":
				reset();
				break;
			case "photo_undo":
				undo();
				break;
			case "photo_redo":
				redoLast();
				break;
			case "photo_select_tool": {
				const t = str(a.tool);
				if (!TOOLS.some((x) => x.id === t))
					throw new Error(`没有这个工具: ${t}`);
				setTool(t as Tool);
				break;
			}
			case "photo_set_option": {
				if (a.size != null) setSize(clampN(a.size, size, 1, 200));
				if (a.opacity != null) {
					const v = clampN(a.opacity, opacity, 1, 100);
					setOpacity(v);
					if (activeRasterLayer) {
						snapshot();
						setLayerOpacity(v);
					}
				}
				if (a.angle != null) setAngle(clampN(a.angle, angle, -180, 180));
				if (typeof a.fg === "string") setFg(a.fg);
				if (typeof a.bg === "string") setBg(a.bg);
				if (
					typeof a.blend === "string" &&
					BLENDS.some((b) => b.v === a.blend)
				) {
					setBlend(a.blend as GlobalCompositeOperation);
				}
				if (a.sample_all != null) setSampleAll(bool(a.sample_all, sampleAll));
				if (a.protect != null) setProtect(bool(a.protect, protect));
				if (a.wand_tolerance != null)
					setWandTolerance(clampN(a.wand_tolerance, wandTolerance, 0, 100));
				if (a.wand_contiguous != null)
					setWandContiguous(bool(a.wand_contiguous, wandContiguous));
				if (
					a.shape_kind === "rect" ||
					a.shape_kind === "round" ||
					a.shape_kind === "ellipse"
				) {
					setShapeKind(a.shape_kind);
				}
				if (a.shape_fill != null) setShapeFill(bool(a.shape_fill, shapeFill));
				if (a.dodge_burn != null) setDodgeBurn(bool(a.dodge_burn, dodgeBurn));
				if (
					a.selection_mode === "new" ||
					a.selection_mode === "add" ||
					a.selection_mode === "subtract" ||
					a.selection_mode === "intersect"
				) {
					setSelectionMode(a.selection_mode);
				}
				if (a.selection_feather != null) {
					setSelectionFeather(
						clampN(a.selection_feather, selectionFeather, 0, 120),
					);
				}
				if (typeof a.history_source === "string") {
					setHistorySourceKey(a.history_source);
				}
				break;
			}
			case "photo_zoom": {
				const mode = str(a.mode);
				if (a.value != null) setZoom(clampN(a.value, zoom, 0.02, 8));
				else if (mode === "fit") fit();
				else if (mode === "actual") setZoom(1);
				else if (mode === "in") setZoom((z) => Math.min(8, z * 1.25));
				else if (mode === "out") setZoom((z) => Math.max(0.02, z / 1.25));
				break;
			}
			case "photo_adjust":
				snapshot();
				setAdjust((cur) => ({
					brightness: clampN(a.brightness, cur.brightness, 40, 170),
					contrast: clampN(a.contrast, cur.contrast, 40, 170),
					saturate: clampN(a.saturate, cur.saturate, 0, 200),
					hue: clampN(a.hue, cur.hue, -180, 180),
					blur: clampN(a.blur, cur.blur, 0, 30),
				}));
				break;
			case "photo_color":
				snapshot();
				setColorOn(bool(a.on, true));
				break;
			case "photo_text": {
				const action = str(a.action) || "update";
				const requestedId = str(a.text_id) || activeTextId;
				if (action === "add") {
					snapshot();
					const id = appendTextLayer({
						x: clampN(a.x, 0.5, 0, 1),
						y: clampN(a.y, 0.5, 0, 1),
						value: str(a.value) || "输入文字",
						color: str(a.color) || fg,
						size: clampN(a.size, 42, 8, 240),
						name: str(a.name) || undefined,
						on: a.on == null ? true : bool(a.on, true),
						visible: a.visible == null ? true : bool(a.visible, true),
					});
					extra.text_id = id;
				} else if (action === "delete") {
					const target = textLayers.find((layer) => layer.id === requestedId);
					if (!target) throw new Error("没有这个文字图层");
					if (target.locked) throw new Error("文字图层已锁定");
					snapshot();
					setTextLayers((layers) =>
						layers.filter((layer) => layer.id !== target.id),
					);
					if (activeLayer === target.id) setActiveLayer("color");
					extra.deleted = target.id;
				} else {
					snapshot();
					const exists = textLayers.some((layer) => layer.id === requestedId);
					const rawOpacity = typeof a.opacity === "number" ? a.opacity : null;
					const opacityValue =
						rawOpacity == null
							? null
							: rawOpacity > 1
								? rawOpacity / 100
								: rawOpacity;
					if (!exists) {
						const id = appendTextLayer({
							id: requestedId || undefined,
							value: str(a.value) || "输入文字",
							color: str(a.color) || fg,
							size: clampN(a.size, 42, 8, 240),
							x: clampN(a.x, 0.5, 0, 1),
							y: clampN(a.y, 0.5, 0, 1),
							on: a.on == null ? true : bool(a.on, true),
							visible: a.visible == null ? true : bool(a.visible, true),
						});
						extra.text_id = id;
					} else {
						const current =
							textLayers.find((layer) => layer.id === requestedId) ?? text;
						if (current.locked) throw new Error("文字图层已锁定");
						const nextOn = a.on != null ? bool(a.on, current.on) : current.on;
						const nextVisible =
							a.visible != null ? bool(a.visible, current.visible) : nextOn;
						setTextLayers((layers) =>
							layers.map((layer) =>
								layer.id === requestedId
									? {
											...layer,
											on: nextOn,
											visible: nextVisible,
											value:
												typeof a.value === "string" ? a.value : layer.value,
											color:
												typeof a.color === "string" ? a.color : layer.color,
											size: clampN(a.size, layer.size, 8, 240),
											x: clampN(a.x, layer.x, 0, 1),
											y: clampN(a.y, layer.y, 0, 1),
											opacity: opacityValue ?? layer.opacity,
											name: str(a.name) || layer.name,
										}
									: layer,
							),
						);
						extra.text_id = requestedId;
					}
				}
				setPropTab("props");
				if (action !== "delete") {
					const id = str(extra.text_id) || requestedId;
					setActiveTextId(id);
					setActiveLayer(id);
				}
				break;
			}
			case "photo_layer": {
				const action = str(a.action);
				const id = str(a.layer_id) || activeLayer;
				if (action === "add") {
					const added = addLayerAction(str(a.name) || undefined);
					if (!added) throw new Error("先打开一张图片");
					extra.layer_id = added.id;
				} else if (action === "delete") {
					const textLayer = textLayers.find((layer) => layer.id === id);
					if (textLayer) {
						if (textLayer.locked) throw new Error("文字图层已锁定");
						snapshot();
						setTextLayers((layers) =>
							layers.filter((layer) => layer.id !== id),
						);
						if (activeLayer === id) setActiveLayer("color");
						extra.deleted = id;
					} else if (rasters.some((r) => r.id === id)) {
						const layer = must(rasters.find((r) => r.id === id));
						if (layer.locked) throw new Error("图层已锁定");
						snapshot();
						rasterCanvases.current.delete(id);
						rasterMasks.current.delete(id);
						setRasters((rs) => rs.filter((r) => r.id !== id));
						if (activeLayer === id) setActiveLayer("color");
						extra.deleted = id;
					} else {
						throw new Error(`没有可删除的图层: ${id}`);
					}
				} else if (action === "duplicate") {
					const newId = duplicateLayer(id, str(a.name) || undefined);
					if (!newId) throw new Error("没有可复制的图层");
					extra.layer_id = newId;
				} else if (action === "rename") {
					const name = str(a.name);
					if (!name) throw new Error("新名称为空");
					if (!renameLayerById(id, name)) throw new Error("图层不存在或已锁定");
				} else if (action === "lock") {
					const target = rasters.find((r) => r.id === id);
					if (!target) throw new Error("只有栅格图层支持锁定");
					snapshot();
					const locked =
						a.locked == null ? !target.locked : bool(a.locked, true);
					setRasters((rs) =>
						rs.map((r) => (r.id === id ? { ...r, locked } : r)),
					);
				} else if (action === "style") {
					const style = str(a.style) || str(a.fx);
					if (!["none", "shadow", "glow"].includes(style))
						throw new Error(`未知图层样式: ${style}`);
					const target = rasters.find((r) => r.id === id);
					if (!target) throw new Error("只有栅格图层支持图层样式");
					snapshot();
					setRasters((rs) =>
						rs.map((r) =>
							r.id === id
								? { ...r, styleFx: style as "none" | "shadow" | "glow" }
								: r,
						),
					);
				} else if (action === "mask") {
					const target = rasters.find((r) => r.id === id);
					if (!target) throw new Error("只有栅格图层支持蒙版");
					if (a.edit != null) {
						if (!target.hasMask) throw new Error("当前图层没有蒙版");
						const edit = bool(a.edit, true);
						setMaskEditId(edit ? id : null);
						if (edit) setTool("brush");
						break;
					}
					const enable =
						a.enabled == null ? !target.hasMask : bool(a.enabled, true);
					setLayerMask(id, enable);
				} else if (action === "group") {
					const target = rasters.find((r) => r.id === id);
					if (!target) throw new Error("只有栅格图层支持分组");
					setLayerGroup(id, str(a.group));
				} else if (action === "visibility") {
					const vis = a.visible == null ? null : bool(a.visible, true);
					const textLayer = textLayers.find((layer) => layer.id === id);
					if (textLayer) {
						snapshot();
						const next = vis ?? !(textLayer.visible && textLayer.on);
						updateTextLayer(id, { on: next, visible: next });
					} else if (id === "color") {
						snapshot();
						setColorOn((v) => vis ?? !v);
					} else if (id === "base") {
						snapshot();
						setBaseOn((v) => vis ?? !v);
					} else if (rasters.some((r) => r.id === id)) {
						snapshot();
						setRasters((rs) =>
							rs.map((r) =>
								r.id === id ? { ...r, visible: vis ?? !r.visible } : r,
							),
						);
					} else {
						throw new Error(`图层不存在: ${id}`);
					}
				} else if (action === "opacity") {
					const v = clampN(a.opacity, 100, 0, 100);
					const textLayer = textLayers.find((layer) => layer.id === id);
					if (textLayer) {
						snapshot();
						updateTextLayer(id, { opacity: v / 100 });
					} else if (rasters.some((r) => r.id === id)) {
						snapshot();
						setRasters((rs) =>
							rs.map((r) => (r.id === id ? { ...r, opacity: v } : r)),
						);
					} else {
						throw new Error(`不能设置图层透明度: ${id}`);
					}
				} else if (action === "blend") {
					const b = str(a.blend);
					if (!BLENDS.some((x) => x.v === b))
						throw new Error(`没有这个混合模式: ${b}`);
					if (!rasters.some((r) => r.id === id))
						throw new Error("只有栅格图层支持混合模式");
					snapshot();
					setRasters((rs) =>
						rs.map((r) =>
							r.id === id ? { ...r, blend: b as GlobalCompositeOperation } : r,
						),
					);
				} else if (action === "reorder") {
					const dir = str(a.direction) === "down" ? -1 : 1;
					const i = rasters.findIndex((r) => r.id === id);
					const j = i + dir;
					if (i < 0 || j < 0 || j >= rasters.length) break;
					snapshot();
					setRasters((rs) => {
						const next = [...rs];
						[next[i], next[j]] = [next[j], next[i]];
						return next;
					});
				} else if (action === "flatten") {
					await flattenImage();
				} else {
					throw new Error(`未知图层动作: ${action}`);
				}
				break;
			}
			case "photo_select": {
				const action = str(a.action);
				if (action === "rect") {
					const x = clampN(a.x, 0, 0, W || 1);
					const y = clampN(a.y, 0, 0, H || 1);
					const w = clampN(a.w, 0, 0, Math.max(0, (W || 1) - x));
					const h = clampN(a.h, 0, 0, Math.max(0, (H || 1) - y));
					if (w < 1 || h < 1) throw new Error("选区太小");
					const mode = (
						["new", "add", "subtract", "intersect"].includes(str(a.mode))
							? str(a.mode)
							: selectionMode
					) as SelectionMode;
					const feather = clampN(a.feather, selectionFeather, 0, 120);
					const combined = combineSelection(
						selection,
						{ kind: "rect", x, y, w, h },
						mode,
						W,
						H,
						feather,
					);
					snapshot();
					setSelection(combined);
				} else if (action === "feather") {
					if (!selection) throw new Error("先框一个选区");
					const radius = clampN(a.radius, selectionFeather, 0, 120);
					snapshot();
					setSelection(featherSelection(selection, W, H, radius));
					setSelectionFeather(radius);
				} else if (action === "all") {
					selectAll();
				} else if (action === "clear") {
					clearSelection();
				} else if (action === "invert") {
					invertCurrentSelection();
				} else {
					throw new Error(`未知选区动作: ${action}`);
				}
				break;
			}
			case "photo_crop": {
				const action = str(a.action);
				if (action === "set") {
					const x = clampN(a.x, 0, 0, W || 1);
					const y = clampN(a.y, 0, 0, H || 1);
					const w = clampN(a.w, 0, 0, Math.max(0, (W || 1) - x));
					const h = clampN(a.h, 0, 0, Math.max(0, (H || 1) - y));
					if (w < 1 || h < 1) throw new Error("裁剪框太小");
					snapshot();
					setCropRect({ x, y, w, h });
				} else if (action === "apply") {
					if (!cropRect) throw new Error("先设置裁剪框");
					await applyCrop();
				} else if (action === "clear") {
					snapshot();
					setCropRect(null);
				} else {
					throw new Error(`未知裁剪动作: ${action}`);
				}
				break;
			}
			case "photo_resize": {
				const width = Number(a.width);
				if (!Number.isFinite(width)) throw new Error("缺少 width");
				const ok = await resizeImageTo(width);
				if (!ok) throw new Error("缩放失败");
				break;
			}
			case "photo_filter": {
				const kind = str(a.kind);
				if (
					![
						"gray",
						"invert",
						"blur",
						"sharpen",
						"pixelate",
						"emboss",
						"edges",
						"oil",
						"sketch",
					].includes(kind)
				) {
					throw new Error(`没有这个滤镜: ${kind}`);
				}
				applyFilter(kind);
				break;
			}
			case "photo_path": {
				const action = str(a.action);
				const id = str(a.path_id) || activePathId || "";
				if (action === "add") {
					const raw = Array.isArray(a.points) ? a.points : [];
					const points: Point[] = [];
					for (const item of raw) {
						if (Array.isArray(item) && item.length >= 2) {
							const x = Number(item[0]);
							const y = Number(item[1]);
							if (Number.isFinite(x) && Number.isFinite(y))
								points.push({ x, y });
						} else if (item && typeof item === "object") {
							const obj = item as Record<string, unknown>;
							const x = Number(obj.x);
							const y = Number(obj.y);
							if (Number.isFinite(x) && Number.isFinite(y))
								points.push({ x, y });
						}
					}
					if (points.length < 2) throw new Error("路径至少需要两个点");
					snapshot();
					const newId = `path_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 5)}`;
					const path: PhotoPath = {
						id: newId,
						name: str(a.name) || `路径 ${paths.length + 1}`,
						points,
						closed: bool(a.closed, false),
						stroke: bool(a.stroke, true),
						fill: bool(a.fill, false),
						color: str(a.color) || fg,
						width: clampN(a.width, Math.max(1, size / 5), 1, 100),
						visible: true,
					};
					setPaths((items) => [...items, path]);
					setActivePathId(newId);
					setActiveLayer(newId);
					extra.path_id = newId;
				} else if (action === "delete") {
					if (!id) throw new Error("没有选中的路径");
					deletePath(id);
				} else if (action === "select") {
					if (!paths.some((p) => p.id === id)) throw new Error("没有这个路径");
					setActivePathId(id);
					setActiveLayer(id);
				} else if (action === "visibility") {
					const target = paths.find((p) => p.id === id);
					if (!target) throw new Error("没有这个路径");
					updatePath(id, {
						visible:
							a.visible == null
								? !target.visible
								: bool(a.visible, !!target.visible),
					});
				} else if (action === "stroke") {
					updatePath(id, { stroke: bool(a.enabled, true) });
				} else if (action === "fill") {
					updatePath(id, { fill: bool(a.enabled, true) });
				} else if (action === "closed") {
					updatePath(id, { closed: bool(a.closed, true) });
				} else {
					throw new Error(`未知路径动作: ${action}`);
				}
				break;
			}
			case "photo_channel": {
				const ch = str(a.channel);
				if (!["rgb", "r", "g", "b"].includes(ch))
					throw new Error(`未知通道: ${ch}`);
				setChannelView(ch as "rgb" | "r" | "g" | "b");
				break;
			}
			case "photo_3d": {
				const action = str(a.action);
				if (action === "extrude") extrude3d();
				else rotate3d(clampN(a.degrees, 15, -360, 360));
				break;
			}
			case "photo_export_asset": {
				const aid = await saveCopy();
				if (!aid) throw new Error("导出失败：先确认 P 图里有一张能读的图片");
				extra.asset_id = aid;
				break;
			}
			case "photo_export_psd": {
				const aid = await savePsd();
				if (!aid)
					throw new Error("保存 PSD 失败：先确认 P 图里有一张能读的图片");
				extra.asset_id = aid;
				break;
			}
			default:
				throw new Error(`未知的 P 图命令: ${cmd.command}`);
		}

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

	function handlePhotoModKey(e: KeyboardEvent): boolean {
		if (!(e.ctrlKey || e.metaKey)) return false;
		const key = e.key.toLowerCase();
		if (key === "z") {
			e.preventDefault();
			if (e.shiftKey) redoLast();
			else undo();
			return true;
		}
		if (key === "y") {
			e.preventDefault();
			redoLast();
			return true;
		}
		if (key === "a") {
			e.preventDefault();
			selectAll();
			return true;
		}
		if (key === "d") {
			e.preventDefault();
			clearSelection();
			return true;
		}
		if (key === "i") {
			e.preventDefault();
			invertCurrentSelection();
			return true;
		}
		if (e.key === "+" || e.key === "=") {
			e.preventDefault();
			setZoom((z) => Math.min(8, z * 1.25));
			return true;
		}
		if (e.key === "-") {
			e.preventDefault();
			setZoom((z) => Math.max(0.02, z / 1.25));
			return true;
		}
		if (e.key === "0") {
			e.preventDefault();
			fit();
			return true;
		}
		return false;
	}

	function handlePhotoPlainKey(e: KeyboardEvent): boolean {
		if (e.ctrlKey || e.metaKey || e.altKey) return false;
		if (e.key.toLowerCase() === "x") {
			setFg(bg);
			setBg(fg);
			return true;
		}
		if (e.key === "[") {
			setSize((value) => Math.max(1, value - 2));
			return true;
		}
		if (e.key === "]") {
			setSize((value) => Math.min(200, value + 2));
			return true;
		}
		if (e.key === "Enter" && cropRect) {
			e.preventDefault();
			void applyCrop();
			return true;
		}
		if (e.key === "Escape") {
			stroke.current = null;
			setPreview(null);
			setCropRect(null);
			setMenu(null);
			return true;
		}
		return false;
	}

	useEffect(() => {
		const onKey = (e: KeyboardEvent) => {
			const target = e.target as HTMLElement | null;
			const tag = target?.tagName;
			if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
			if (target?.isContentEditable) return;
			if (handlePhotoModKey(e)) return;
			if (handlePhotoPlainKey(e)) return;
			if (e.ctrlKey || e.metaKey || e.altKey) return;
			const found = TOOLS.find(
				(t) => t.key.toLowerCase() === e.key.toLowerCase(),
			);
			if (found) setTool(found.id);
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	});

	if (!image) {
		return (
			<div className="pe" data-testid="photo-editor">
				<div className="pe-menubar">
					{MENUS.map((m) => (
						<span key={m} className="pe-menu-item muted">
							{m}
						</span>
					))}
				</div>
				<div className="pe-options">
					<span className="pe-opt-label">
						模式：<b>正常</b>
					</span>
					<span className="pe-opt-label">
						强度：<b>50%</b>
					</span>
					<div className="pe-spacer" />
				</div>
				<div className="pe-body">
					<div className="pe-toolbar">
						{TOOLS.map((t) => (
							<button
								type="button"
								key={t.id}
								className="pe-tool"
								title={`${t.label} (${t.key})`}
								disabled
							>
								<ToolIcon id={t.id} />
							</button>
						))}
					</div>
					<div className="pe-stage" ref={stageRef}>
						<div className="pe-empty-doc">
							<div className="pe-empty-canvas">
								<button type="button" className="pe-import" onClick={onBack}>
									导入图像
								</button>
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

	const channelLabel =
		channelView === "rgb"
			? "RGB/8"
			: channelView === "r"
				? "红通道/8"
				: channelView === "g"
					? "绿通道/8"
					: "蓝通道/8";
	const historyChoices = hist.map((_, index) => ({
		value: String(index),
		label: `快照 ${index + 1}`,
	}));

	return (
		<div className="pe" data-testid="photo-editor">
			<div className="pe-menubar">
				{MENUS.map((m) => (
					<button
						type="button"
						key={m}
						className={`pe-menu-item ${menu === m ? "on" : ""}`}
						data-guide-id={`photo.menu.${m.replace(/\(.*\)$/, "")}`}
						onMouseDown={(e) => {
							e.preventDefault();
							setMenu(menu === m ? null : m);
						}}
					>
						{m}
					</button>
				))}
				<div className="pe-spacer" />
				<span className="pe-appname">
					Adobe Photoshop 风格工作区 · {basename(image.rel_path)}
				</span>
			</div>
			{menu ? (
				<>
					<div
						role="none"
						className="pe-menu-overlay"
						onClick={() => setMenu(null)}
					/>
					<div
						className="pe-menu"
						style={{ left: 8 + MENUS.indexOf(menu) * 52 }}
					>
						{menuItems(menu).map((it, i) => (
							<button
								type="button"
								key={it.label}
								disabled={it.disabled}
								className={it.sep ? "sep" : ""}
								data-guide-id={`photo.menu.${menu.replace(/\(.*\)$/, "")}.${i}`}
								onClick={() => {
									it.run();
									if (
										!["滤镜", "视图", "窗口", "文字"].includes(
											menu.replace(/\(.*\)$/, ""),
										)
									)
										setMenu(null);
								}}
							>
								{it.label}
							</button>
						))}
					</div>
				</>
			) : null}

			<div className="pe-options">
				<span className="pe-opt-title">
					{TOOLS.find((t) => t.id === tool)?.label ?? "工具"}
				</span>
				<label className="pe-opt">
					模式
					<select
						value={blend}
						data-guide-id="photo.option.blend"
						disabled={!activeRasterLayer}
						onChange={(e) =>
							setBlend(e.target.value as GlobalCompositeOperation)
						}
					>
						{BLENDS.map((b) => (
							<option key={b.v} value={b.v}>
								{b.label}
							</option>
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
						onPointerDown={() => {
							if (activeRasterLayer && !activeRasterLayer.locked) snapshot();
						}}
						onChange={(e) => {
							const v = Number(e.target.value);
							setOpacity(v);
							if (activeRasterLayer) setLayerOpacity(v);
						}}
					/>
					<b>{activeRasterLayer ? activeOpacity : opacity}%</b>
				</label>
				{tool === "brush" ||
				tool === "eraser" ||
				tool === "heal" ||
				tool === "blur" ||
				tool === "dodge" ||
				tool === "clone" ||
				tool === "history" ||
				tool === "shape" ||
				tool === "pen" ? (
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
				{tool === "marquee" || tool === "lasso" || tool === "wand" ? (
					<>
						<label className="pe-opt">
							选区
							<select
								value={selectionMode}
								data-testid="selection-mode"
								data-guide-id="photo.option.selection-mode"
								onChange={(e) =>
									setSelectionMode(e.target.value as SelectionMode)
								}
							>
								<option value="new">新建</option>
								<option value="add">加选</option>
								<option value="subtract">减选</option>
								<option value="intersect">交集</option>
							</select>
						</label>
						<label className="pe-opt">
							羽化
							<input
								type="range"
								min={0}
								max={80}
								value={selectionFeather}
								data-testid="selection-feather"
								data-guide-id="photo.option.feather"
								onChange={(e) => setSelectionFeather(Number(e.target.value))}
							/>
							<b>{selectionFeather}px</b>
						</label>
					</>
				) : null}
				{tool === "history" ? (
					<>
						<label className="pe-opt">
							历史源
							<select
								value={historySourceValue}
								data-testid="history-source"
								onChange={(e) => setHistorySourceKey(e.target.value)}
							>
								<option value="latest">上一步</option>
								<option value="initial">初始状态</option>
								{historyChoices.map((choice) => (
									<option key={choice.value} value={choice.value}>
										{choice.label}
									</option>
								))}
							</select>
						</label>
						<span className="pe-opt-label" data-testid="history-ready">
							{historyBrushReady ? "历史源已就绪" : "准备历史源…"}
						</span>
					</>
				) : null}
				{tool === "wand" ? (
					<>
						<label className="pe-opt">
							容差
							<input
								type="range"
								min={0}
								max={100}
								value={wandTolerance}
								data-guide-id="photo.option.tolerance"
								onChange={(e) => setWandTolerance(Number(e.target.value))}
							/>
							<b>{wandTolerance}</b>
						</label>
						<label className="pe-check">
							<input
								type="checkbox"
								checked={wandContiguous}
								data-guide-id="photo.option.contiguous"
								onChange={(e) => setWandContiguous(e.target.checked)}
							/>
							连续
						</label>
					</>
				) : null}
				{tool === "shape" ? (
					<>
						<label className="pe-opt">
							形状
							<select
								value={shapeKind}
								data-guide-id="photo.option.shape"
								onChange={(e) =>
									setShapeKind(e.target.value as "rect" | "round" | "ellipse")
								}
							>
								<option value="rect">矩形</option>
								<option value="round">圆角矩形</option>
								<option value="ellipse">椭圆</option>
							</select>
						</label>
						<label className="pe-check">
							<input
								type="checkbox"
								checked={shapeFill}
								data-guide-id="photo.option.fill"
								onChange={(e) => setShapeFill(e.target.checked)}
							/>
							填充
						</label>
					</>
				) : null}
				{tool === "dodge" ? (
					<label className="pe-opt">
						模式
						<select
							value={dodgeBurn ? "burn" : "dodge"}
							onChange={(e) => setDodgeBurn(e.target.value === "burn")}
						>
							<option value="dodge">减淡</option>
							<option value="burn">加深</option>
						</select>
					</label>
				) : null}
				{tool === "gradient" ? (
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
				{tool === "crop" && cropRect ? (
					<button
						type="button"
						className="pe-btn"
						data-guide-id="photo.crop.apply"
						onClick={() => void applyCrop()}
					>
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
				<button
					type="button"
					className="pe-btn"
					data-testid="photo-reset"
					onClick={reset}
				>
					重置
				</button>
				<button
					type="button"
					className="pe-btn"
					data-testid="photo-save-psd"
					onClick={() => void savePsd()}
					disabled={saving || !image}
					title="保存分层 PSD（Photoshop 可直接打开）"
				>
					保存 PSD
				</button>
				<button
					type="button"
					className="pe-btn primary"
					data-testid="photo-save"
					onClick={() => void saveCopy()}
					disabled={saving}
				>
					{saving ? "导出中…" : "导出为新素材"}
				</button>
			</div>

			<div className="pe-tabs">
				<div className="pe-tab on">
					<span>
						{basename(image.rel_path)} @ {Math.round(zoom * 100)}% (
						{channelLabel}) *
					</span>
					<button type="button" className="pe-close" onClick={onBack}>
						×
					</button>
				</div>
			</div>

			<div className="pe-body">
				<div className="pe-toolbar">
					{TOOLS.map((t) => (
						<button
							type="button"
							key={t.id}
							className={`pe-tool ${tool === t.id ? "on" : ""} ${t.sep ? "sep" : ""}`}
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
						<button
							type="button"
							className="pe-bg"
							style={{ background: bg }}
							onClick={() => setBg(fg)}
						/>
						<button
							type="button"
							className="pe-fg"
							style={{ background: fg }}
							onClick={() => setFg(bg)}
						/>
					</div>
					<button
						type="button"
						className="pe-tool tiny"
						title="交换前景/背景 (X)"
						onClick={() => {
							setFg(bg);
							setBg(fg);
						}}
					>
						⇄
					</button>
				</div>

				<div
					className="pe-stage"
					ref={stageRef}
					onWheel={(e) => {
						if (!e.ctrlKey && !e.metaKey) return;
						e.preventDefault();
						setZoom((z) =>
							Math.max(0.02, Math.min(8, z * (e.deltaY > 0 ? 0.9 : 1.1))),
						);
					}}
				>
					<div
						className="pe-canvas-wrap"
						style={{ width: W * zoom, height: H * zoom }}
					>
						<canvas
							ref={canvasRef}
							data-testid="photo-canvas"
							style={{
								cursor:
									tool === "hand"
										? "grab"
										: tool === "move"
											? "move"
											: tool === "zoom"
												? "zoom-in"
												: "crosshair",
							}}
							onPointerDown={begin}
							onPointerMove={move}
							onPointerUp={end}
							onPointerCancel={end}
						/>
					</div>
					{cropRect ? (
						<div className="pe-crop-hint">
							裁剪框 {Math.round(cropRect.w)} × {Math.round(cropRect.h)}
							<button type="button" onClick={() => void applyCrop()}>
								回车应用
							</button>
							<button type="button" onClick={() => setCropRect(null)}>
								取消
							</button>
						</div>
					) : null}
					{maskEditId ? (
						<div className="pe-mask-hint" data-testid="mask-edit-hint">
							正在编辑蒙版：白色显示 / 黑色隐藏
							<button
								type="button"
								onClick={() => {
									setFg(bg);
									setBg(fg);
								}}
							>
								切换黑白
							</button>
							<button type="button" onClick={() => setMaskEditId(null)}>
								退出
							</button>
						</div>
					) : null}
				</div>

				<aside className="pe-panels" data-testid="photo-layers">
					<div className="pe-panel pe-color">
						<div className="pe-panel-tabs">
							{(["color", "swatch", "gradient"] as const).map((k) => (
								<button
									type="button"
									key={k}
									className={colorTab === k ? "on" : ""}
									onClick={() => setColorTab(k)}
								>
									{k === "color" ? "颜色" : k === "swatch" ? "色板" : "渐变"}
								</button>
							))}
						</div>
						{colorTab === "color" ? (
							<div className="pe-color-body">
								<div className="pe-ramp" />
								<div className="pe-hue" />
								<div className="pe-color-row">
									<label className="pe-swatch fg" style={{ background: fg }}>
										<input
											type="color"
											value={fg}
											onChange={(e) => setFg(e.target.value)}
										/>
									</label>
									<label className="pe-swatch bg" style={{ background: bg }}>
										<input
											type="color"
											value={bg}
											onChange={(e) => setBg(e.target.value)}
										/>
									</label>
									<input
										className="pe-hex"
										value={fg}
										onChange={(e) => setFg(e.target.value)}
										aria-label="前景色十六进制"
									/>
								</div>
							</div>
						) : colorTab === "swatch" ? (
							<div className="pe-swatches">
								{SWATCHES.map((c) => (
									<button
										type="button"
										key={c}
										style={{ background: c }}
										title={c}
										onClick={() => setFg(c)}
									/>
								))}
							</div>
						) : (
							<div className="pe-gradients">
								<button
									type="button"
									onClick={() => {
										setFg("#ffffff");
										setBg("#000000");
									}}
								>
									<i
										style={{ background: "linear-gradient(90deg,#fff,#000)" }}
									/>
									前景到背景
								</button>
								<button
									type="button"
									onClick={() => {
										setFg("#000000");
										setBg("#ffffff");
									}}
								>
									<i
										style={{ background: "linear-gradient(90deg,#000,#fff)" }}
									/>
									背景到前景
								</button>
								<button
									type="button"
									onClick={() => {
										setFg("#f7768e");
										setBg("#7aa2f7");
									}}
								>
									<i
										style={{
											background: "linear-gradient(90deg,#f7768e,#7aa2f7)",
										}}
									/>
									霓虹
								</button>
							</div>
						)}
					</div>

					<div className="pe-panel pe-props">
						<div className="pe-panel-tabs">
							{(["props", "adjust", "library"] as const).map((k) => (
								<button
									type="button"
									key={k}
									className={propTab === k ? "on" : ""}
									data-guide-id={`photo.panel.${k}`}
									onClick={() => setPropTab(k)}
								>
									{k === "props" ? "属性" : k === "adjust" ? "调整" : "库"}
								</button>
							))}
						</div>
						{propTab === "adjust" ? (
							<div className="pe-sliders">
								{(
									[
										["brightness", "亮度", 40, 170, "%"],
										["contrast", "对比度", 40, 170, "%"],
										["saturate", "饱和度", 0, 200, "%"],
										["hue", "色相", -180, 180, "°"],
										["blur", "模糊", 0, 30, "px"],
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
											step={k === "blur" ? 0.5 : 1}
											value={adjust[k]}
											data-testid={`adjust-${k}`}
											onPointerDown={() => snapshot()}
											onChange={(e) =>
												setAdjust((a) => ({
													...a,
													[k]: Number(e.target.value),
												}))
											}
										/>
									</label>
								))}
							</div>
						) : propTab === "props" ? (
							<div className="pe-props-body">
								{activeTextIsSelected || activeLayer === "text" || text.on ? (
									<>
										<label>
											<span>文字</span>
											<input
												value={text.value}
												data-testid="text-value"
												onChange={(e) =>
													setText((t) => ({ ...t, value: e.target.value }))
												}
											/>
										</label>
										<label>
											<span>
												字号 <b>{text.size}px</b>
											</span>
											<input
												type="range"
												min={12}
												max={200}
												value={text.size}
												onChange={(e) =>
													setText((t) => ({
														...t,
														size: Number(e.target.value),
													}))
												}
											/>
										</label>
										<label>
											<span>颜色</span>
											<input
												type="color"
												value={text.color}
												onChange={(e) =>
													setText((t) => ({ ...t, color: e.target.value }))
												}
											/>
										</label>
										<label>
											<span>
												不透明度 <b>{Math.round((text.opacity ?? 1) * 100)}%</b>
											</span>
											<input
												type="range"
												min={0}
												max={100}
												value={Math.round((text.opacity ?? 1) * 100)}
												onChange={(e) =>
													updateTextLayer(text.id, {
														opacity: Number(e.target.value) / 100,
													})
												}
											/>
										</label>
										<button
											type="button"
											className="pe-btn"
											onClick={deleteActiveText}
										>
											删除文字图层
										</button>
										<p className="pe-help">
											在画布上点一下定位；用移动工具拖动。
										</p>
									</>
								) : activePathIsSelected && activePath ? (
									<>
										<label>
											<span>路径名称</span>
											<input
												value={activePath.name}
												onChange={(e) =>
													updatePath(activePath.id, { name: e.target.value })
												}
											/>
										</label>
										<label>
											<span>描边颜色</span>
											<input
												type="color"
												value={activePath.color}
												onChange={(e) =>
													updatePath(activePath.id, { color: e.target.value })
												}
											/>
										</label>
										<label>
											<span>
												线宽 <b>{activePath.width}px</b>
											</span>
											<input
												type="range"
												min={1}
												max={60}
												value={activePath.width}
												onChange={(e) =>
													updatePath(activePath.id, {
														width: Number(e.target.value),
													})
												}
											/>
										</label>
										<label className="pe-check">
											<input
												type="checkbox"
												checked={activePath.stroke}
												onChange={(e) =>
													updatePath(activePath.id, {
														stroke: e.target.checked,
													})
												}
											/>
											描边
										</label>
										<label className="pe-check">
											<input
												type="checkbox"
												checked={activePath.fill}
												onChange={(e) =>
													updatePath(activePath.id, { fill: e.target.checked })
												}
											/>
											填充
										</label>
										<label className="pe-check">
											<input
												type="checkbox"
												checked={activePath.closed}
												onChange={(e) =>
													updatePath(activePath.id, {
														closed: e.target.checked,
													})
												}
											/>
											闭合路径
										</label>
										<button
											type="button"
											className="pe-btn"
											onClick={() => deletePath(activePath.id)}
										>
											删除路径
										</button>
									</>
								) : (
									<>
										<p className="pe-help">
											当前工具：<b>{TOOLS.find((t) => t.id === tool)?.label}</b>
										</p>
										<p className="pe-help">
											快捷键：V 移动 · M 选框 · L 套索 · W 魔棒 · B 画笔 · E
											橡皮 · T 文字
										</p>
										<p className="pe-help">
											Ctrl+Z 撤销 · Ctrl+Shift+Z 重做 · Ctrl+A 全选 · Ctrl+D
											取消选择
										</p>
									</>
								)}
							</div>
						) : (
							<div className="pe-library">
								<p className="pe-help">库：工作流 / 预设</p>
								<button
									type="button"
									onClick={() => {
										setFg("#e0b570");
										setBg("#1b2434");
									}}
								>
									雨夜霓虹
								</button>
								<button
									type="button"
									onClick={() => {
										setFg("#9ece6a");
										setBg("#182a20");
									}}
								>
									冷调雨夜
								</button>
								<button
									type="button"
									onClick={() => {
										setFg("#f7768e");
										setBg("#2a1a21");
									}}
								>
									暖调回忆
								</button>
							</div>
						)}
					</div>

					<div className="pe-panel pe-layers">
						<div className="pe-panel-tabs">
							{(["layers", "channels", "paths"] as const).map((k) => (
								<button
									type="button"
									key={k}
									className={layerTab === k ? "on" : ""}
									onClick={() => setLayerTab(k)}
								>
									{k === "layers" ? "图层" : k === "channels" ? "通道" : "路径"}
								</button>
							))}
						</div>
						{layerTab === "layers" ? (
							<>
								<div className="pe-layer-controls">
									<select
										value={blend}
										onChange={(e) =>
											setBlend(e.target.value as GlobalCompositeOperation)
										}
										aria-label="混合模式"
										disabled={!activeRasterLayer || activeRasterLayer.locked}
									>
										{BLENDS.map((b) => (
											<option key={b.v} value={b.v}>
												{b.label}
											</option>
										))}
									</select>
									<label>
										不透明度
										<input
											type="range"
											min={0}
											max={100}
											value={activeRasterLayer ? activeOpacity : 100}
											disabled={!activeRasterLayer || activeRasterLayer.locked}
											onPointerDown={() => {
												if (activeRasterLayer) snapshot();
											}}
											onChange={(e) => setLayerOpacity(Number(e.target.value))}
										/>
										<b>{activeRasterLayer ? activeOpacity : 100}%</b>
									</label>
								</div>
								<div className="pe-lock-row">
									<span>锁定：</span>
									<button
										type="button"
										className={`pe-lock-toggle ${activeRasterLayer?.locked ? "on" : ""}`}
										disabled={!activeRasterLayer}
										onClick={() => toggleLock()}
										title="锁定/解锁当前栅格图层"
									>
										{activeRasterLayer?.locked ? "🔒 已锁定" : "🔓 未锁定"}
									</button>
									{activeRasterLayer?.hasMask ? <span>蒙版</span> : null}
									{activeRasterLayer?.hasMask ? (
										<button
											type="button"
											className={`pe-lock-toggle ${
												maskEditId === activeRasterLayer.id ? "on" : ""
											}`}
											disabled={activeRasterLayer.locked}
											data-testid="layer-mask-edit"
											onClick={() => {
												const next =
													maskEditId === activeRasterLayer.id
														? null
														: activeRasterLayer.id;
												setMaskEditId(next);
												if (next) {
													if (tool !== "brush" && tool !== "eraser")
														setTool("brush");
													say("蒙版编辑：白色显示 / 黑色隐藏");
												}
											}}
											title="编辑图层蒙版（画笔白色显示，黑色隐藏）"
										>
											{maskEditId === activeRasterLayer.id
												? "✎ 正在编辑蒙版"
												: "✎ 编辑蒙版"}
										</button>
									) : null}
									{activeRasterLayer?.styleFx &&
									activeRasterLayer.styleFx !== "none" ? (
										<span>fx:{activeRasterLayer.styleFx}</span>
									) : null}
									{activeRasterLayer?.group ? (
										<span>组:{activeRasterLayer.group}</span>
									) : null}
								</div>
								<div className="pe-layer-list">
									{layerRows.map((r) => (
										<div
											key={r.id}
											role="none"
											className={`pe-layer ${activeLayer === r.id ? "on" : ""}`}
											onClick={() => selectLayerRow(r)}
											onDoubleClick={() => {
												if (r.kind === "raster" || r.kind === "text")
													renameLayer(r.id, r.name);
											}}
											data-guide-id={`photo.layer.${r.id}`}
											data-testid={
												r.id === "base"
													? "layer-base"
													: r.id === "color"
														? "layer-color"
														: r.kind === "text" && r.id === textLayers[0]?.id
															? "layer-text"
															: undefined
											}
										>
											<button
												type="button"
												className={`pe-eye ${r.visible ? "on" : ""}`}
												data-guide-id={`photo.layer.${r.id}.eye`}
												onClick={(e) => {
													e.stopPropagation();
													toggleRow(r.id);
												}}
												title="显示/隐藏"
											>
												{r.visible ? "◉" : "○"}
											</button>
											<span className={`pe-layer-thumb ${r.kind}`} />
											<span className="pe-layer-name">{r.name}</span>
											{r.group ? (
												<span className="pe-layer-tag">组</span>
											) : null}
											{r.locked ? (
												<span className="pe-layer-tag">锁</span>
											) : null}
											{r.mask ? <span className="pe-layer-tag">蒙</span> : null}
											{r.styleFx && r.styleFx !== "none" ? (
												<span className="pe-layer-tag">fx</span>
											) : null}
											<span className="pe-layer-pct">{r.opacity}%</span>
										</div>
									))}
								</div>
								<div className="pe-layer-footer">
									<button
										type="button"
										title="重命名图层"
										disabled={!activeRasterLayer && !activeTextIsSelected}
										onClick={() => {
											const row = layerRows.find((r) => r.id === activeLayer);
											if (row) renameLayer(row.id, row.name);
										}}
									>
										✎
									</button>
									<button
										type="button"
										title="复制图层"
										disabled={!activeRasterLayer && !activeTextIsSelected}
										onClick={() => duplicateLayer()}
									>
										⧉
									</button>
									<button
										type="button"
										title="切换图层样式（投影/外发光）"
										disabled={!activeRasterLayer}
										onClick={() => cycleLayerFx()}
									>
										fx
									</button>
									<button
										type="button"
										title="添加/移除图层蒙版"
										data-testid="layer-mask-toggle"
										disabled={!activeRasterLayer}
										onClick={() => toggleLayerMask()}
									>
										▣
									</button>
									<button
										type="button"
										title="新建调整图层"
										onClick={() => {
											setColorOn(true);
											setPropTab("adjust");
										}}
									>
										◐
									</button>
									<button
										type="button"
										title="设置图层组"
										disabled={!activeRasterLayer}
										onClick={promptLayerGroup}
									>
										▤
									</button>
									<button
										type="button"
										title="新建图层"
										data-testid="layer-add"
										data-guide-id="photo.layer.add"
										onClick={() => addLayerAction()}
									>
										＋
									</button>
									<button
										type="button"
										title="删除图层"
										data-testid="layer-delete"
										data-guide-id="photo.layer.delete"
										onClick={deleteLayer}
									>
										🗑
									</button>
								</div>
							</>
						) : layerTab === "channels" ? (
							<div className="pe-props-body">
								<div className="pe-channel-list">
									{(["rgb", "r", "g", "b"] as const).map((ch) => (
										<button
											type="button"
											key={ch}
											className={`pe-channel ${channelView === ch ? "on" : ""}`}
											onClick={() => setChannelView(ch)}
										>
											<span className={`pe-channel-thumb ${ch}`} />
											{ch === "rgb"
												? "RGB"
												: ch === "r"
													? "红"
													: ch === "g"
														? "绿"
														: "蓝"}
										</button>
									))}
								</div>
								<p className="pe-help">
									点击通道可隔离预览红/绿/蓝像素；导出始终使用完整 RGB。
								</p>
							</div>
						) : (
							<div className="pe-props-body">
								<div className="pe-path-actions">
									<button
										type="button"
										className="pe-btn"
										onClick={() => setTool("pen")}
									>
										钢笔绘制
									</button>
									<button
										type="button"
										className="pe-btn"
										disabled={!activePath}
										onClick={() =>
											activePath && updatePath(activePath.id, { stroke: true })
										}
									>
										描边
									</button>
									<button
										type="button"
										className="pe-btn"
										disabled={!activePath}
										onClick={() =>
											activePath &&
											updatePath(activePath.id, { fill: !activePath.fill })
										}
									>
										填充
									</button>
									<button
										type="button"
										className="pe-btn"
										disabled={!activePath}
										onClick={() =>
											activePath &&
											updatePath(activePath.id, { closed: !activePath.closed })
										}
									>
										闭合
									</button>
									<button
										type="button"
										className="pe-btn"
										disabled={!activePath}
										onClick={() => deletePath()}
									>
										删除
									</button>
								</div>
								{paths.length === 0 ? (
									<p className="pe-help">
										当前文档没有路径。选择钢笔工具在画布上绘制。
									</p>
								) : (
									<div className="pe-path-list">
										{paths.map((path) => (
											<div
												key={path.id}
												role="none"
												className={`pe-path-row ${activePathId === path.id ? "on" : ""}`}
												onClick={() => {
													setActivePathId(path.id);
													setActiveLayer(path.id);
													setTool("path");
												}}
											>
												<button
													type="button"
													className={`pe-eye ${path.visible ? "on" : ""}`}
													onClick={(e) => {
														e.stopPropagation();
														updatePath(path.id, { visible: !path.visible });
													}}
												>
													{path.visible ? "◉" : "○"}
												</button>
												<span className="pe-layer-name">{path.name}</span>
												<span className="pe-layer-pct">
													{path.points.length} 点
												</span>
											</div>
										))}
									</div>
								)}
							</div>
						)}
					</div>
				</aside>
			</div>

			<div className="pe-status">
				<span>{Math.round(zoom * 100)}%</span>
				<span>
					{W} 像素 × {H} 像素 (72 ppi)
				</span>
				<span className="pe-spacer" />
				<span>{seatText(selection, cropRect)}</span>
				{maskEditId ? <span>蒙版编辑</span> : null}
				<span>{channelLabel}</span>
			</div>
			{loadError ? <div className="pe-error">{loadError}</div> : null}
		</div>
	);
}

function seatText(selection: Selection | null, crop: Rect | null) {
	if (crop) return `裁剪框 ${Math.round(crop.w)} × ${Math.round(crop.h)}`;
	if (!selection) return "未选择";
	if (selection.kind === "rect")
		return `选区 ${Math.round(selection.w)} × ${Math.round(selection.h)}`;
	if (selection.kind === "mask")
		return `魔棒选区 ${Math.round(selection.bounds.w)} × ${Math.round(selection.bounds.h)}`;
	return `套索选区 ${selection.points.length} 点`;
}
