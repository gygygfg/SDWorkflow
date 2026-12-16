/**
 * P 图状态与画布绘制辅助。
 *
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

export type PhotoTextLayer = PhotoText & {
	id: string;
	name: string;
	visible: boolean;
	opacity: number;
	locked?: boolean;
	group?: string;
};

export type PhotoPath = {
	id: string;
	name: string;
	points: { x: number; y: number }[];
	closed: boolean;
	stroke: boolean;
	fill: boolean;
	color: string;
	width: number;
	visible: boolean;
};

export type PhotoRaster = {
	id: string;
	name: string;
	visible: boolean;
	opacity: number;
	png: string;
	blend?: string;
	locked?: boolean;
	styleFx?: "none" | "shadow" | "glow";
	maskPng?: string;
	group?: string;
};

export type PhotoState = {
	adjust: PhotoAdjust;
	colorOn: boolean;
	text: PhotoText;
	/** 画笔/形状/渐变等栅格图层（白底透明 PNG），随 P 图状态一起保存 */
	rasters?: PhotoRaster[];
	/** 多文字图层；旧状态只有 text，会自动迁移。 */
	texts?: PhotoTextLayer[];
	/** 钢笔/路径记录 */
	paths?: PhotoPath[];
	/** 裁剪/缩放/拼合后的底图（PNG data URL），没有则使用原素材。 */
	basePng?: string;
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
	value: "字幕文字",
	color: "#ffffff",
	size: 42,
	x: 0.5,
	y: 0.82,
};

export const DEFAULT_PHOTO_STATE: PhotoState = {
	adjust: DEFAULT_ADJUST,
	colorOn: true,
	text: DEFAULT_TEXT,
};

const KEY = "sdw.photo.v1.";

function mergePhotoState(v: Partial<PhotoState>): PhotoState {
	return {
		adjust: { ...DEFAULT_ADJUST, ...(v.adjust ?? {}) },
		colorOn: v.colorOn ?? true,
		text: { ...DEFAULT_TEXT, ...(v.text ?? {}) },
		rasters: Array.isArray(v.rasters) ? v.rasters : [],
		texts: Array.isArray(v.texts) ? v.texts : undefined,
		paths: Array.isArray(v.paths) ? v.paths : [],
		basePng: typeof v.basePng === "string" ? v.basePng : undefined,
	};
}

export function loadPhotoState(assetId: string): PhotoState {
	try {
		const raw = localStorage.getItem(KEY + assetId);
		if (!raw) return DEFAULT_PHOTO_STATE;
		return mergePhotoState(JSON.parse(raw) as Partial<PhotoState>);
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
	const scale = Math.min(
		1,
		max / Math.max(img.naturalWidth || 1, img.naturalHeight || 1),
	);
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
	max = 1400,
) {
	const { w, h } = canvasSize(img, max);
	canvas.width = w;
	canvas.height = h;
	const ctx = canvas.getContext("2d");
	if (!ctx) return;
	ctx.clearRect(0, 0, w, h);
	ctx.filter = colorOn
		? `brightness(${adjust.brightness}%) contrast(${adjust.contrast}%) saturate(${adjust.saturate}%) hue-rotate(${adjust.hue}deg) blur(${adjust.blur}px)`
		: "none";
	ctx.drawImage(img, 0, 0, w, h);
	ctx.filter = "none";
	return { w, h };
}

export function drawPhotoText(
	canvas: HTMLCanvasElement,
	w: number,
	h: number,
	text: PhotoText,
	overlay = false,
) {
	if (!overlay) {
		canvas.width = w;
		canvas.height = h;
	}
	const ctx = canvas.getContext("2d");
	if (!ctx) return;
	if (!overlay) ctx.clearRect(0, 0, w, h);
	if (!text.on || !text.value.trim()) return;
	const fontPx = Math.max(10, (text.size / 1000) * w);
	ctx.font = `600 ${fontPx}px "Microsoft YaHei", "Segoe UI", sans-serif`;
	ctx.textAlign = "center";
	ctx.textBaseline = "middle";
	ctx.fillStyle = text.color;
	ctx.shadowColor = "rgba(0,0,0,.7)";
	ctx.shadowBlur = fontPx * 0.22;
	ctx.shadowOffsetY = fontPx * 0.06;
	const maxW = w * 0.9;
	const lines: string[] = [];
	let cur = "";
	for (const ch of text.value) {
		if (ch === "\n") {
			lines.push(cur);
			cur = "";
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
	lines.forEach((ln, i) => {
		ctx.fillText(ln, text.x * w, top + i * lh);
	});
	ctx.shadowColor = "transparent";
}

export function drawPhotoPath(
	canvas: HTMLCanvasElement,
	path: PhotoPath,
	colorOverride?: string,
) {
	if (!path.visible || path.points.length < 2) return;
	const ctx = canvas.getContext("2d");
	if (!ctx) return;
	ctx.save();
	ctx.beginPath();
	ctx.moveTo(path.points[0].x, path.points[0].y);
	for (const point of path.points.slice(1)) ctx.lineTo(point.x, point.y);
	if (path.closed) ctx.closePath();
	if (path.fill) {
		ctx.fillStyle = colorOverride ?? path.color;
		ctx.fill();
	}
	if (path.stroke) {
		ctx.strokeStyle = colorOverride ?? path.color;
		ctx.lineWidth = Math.max(1, path.width);
		ctx.lineJoin = "round";
		ctx.lineCap = "round";
		ctx.stroke();
	}
	ctx.restore();
}
