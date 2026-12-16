import { must } from "../../shared/must";
export type Point = { x: number; y: number };
export type Rect = { x: number; y: number; w: number; h: number };
export type SelectionMode = "new" | "add" | "subtract" | "intersect";

export type Selection =
	| { kind: "rect"; x: number; y: number; w: number; h: number }
	| { kind: "poly"; points: Point[] }
	| {
			kind: "mask";
			mask: Uint8ClampedArray;
			w: number;
			h: number;
			bounds: Rect;
	  };

const maskCache = new WeakMap<object, HTMLCanvasElement>();

export function clampRect(rect: Rect, width: number, height: number): Rect {
	const x = Math.max(0, Math.min(width, Math.round(rect.x)));
	const y = Math.max(0, Math.min(height, Math.round(rect.y)));
	return {
		x,
		y,
		w: Math.max(1, Math.min(width - x, Math.round(rect.w))),
		h: Math.max(1, Math.min(height - y, Math.round(rect.h))),
	};
}

export function selectionBounds(selection: Selection): Rect {
	if (selection.kind === "rect") {
		return { x: selection.x, y: selection.y, w: selection.w, h: selection.h };
	}
	if (selection.kind === "mask") return selection.bounds;
	let minX = Number.POSITIVE_INFINITY;
	let minY = Number.POSITIVE_INFINITY;
	let maxX = Number.NEGATIVE_INFINITY;
	let maxY = Number.NEGATIVE_INFINITY;
	for (const point of selection.points) {
		minX = Math.min(minX, point.x);
		minY = Math.min(minY, point.y);
		maxX = Math.max(maxX, point.x);
		maxY = Math.max(maxY, point.y);
	}
	if (!Number.isFinite(minX)) return { x: 0, y: 0, w: 0, h: 0 };
	return {
		x: Math.max(0, Math.floor(minX)),
		y: Math.max(0, Math.floor(minY)),
		w: Math.max(1, Math.ceil(maxX - minX)),
		h: Math.max(1, Math.ceil(maxY - minY)),
	};
}

export function selectionContains(
	selection: Selection,
	x: number,
	y: number,
): boolean {
	if (selection.kind === "rect") {
		return (
			x >= selection.x &&
			x < selection.x + selection.w &&
			y >= selection.y &&
			y < selection.y + selection.h
		);
	}
	if (selection.kind === "mask") {
		const ix = Math.floor(x);
		const iy = Math.floor(y);
		if (
			ix < 0 ||
			iy < 0 ||
			ix >= selection.w ||
			iy >= selection.h ||
			ix < selection.bounds.x ||
			iy < selection.bounds.y ||
			ix >= selection.bounds.x + selection.bounds.w ||
			iy >= selection.bounds.y + selection.bounds.h
		) {
			return false;
		}
		return selection.mask[iy * selection.w + ix] > 127;
	}
	let inside = false;
	const points = selection.points;
	for (let i = 0, j = points.length - 1; i < points.length; j = i, i += 1) {
		const xi = points[i].x;
		const yi = points[i].y;
		const xj = points[j].x;
		const yj = points[j].y;
		const intersects =
			yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi || 1e-9) + xi;
		if (intersects) inside = !inside;
	}
	return inside;
}

/** 把任意选区画成白色 alpha 蒙版；结果按选区对象缓存。 */
export function selectionMaskCanvas(
	selection: Selection,
	width: number,
	height: number,
): HTMLCanvasElement {
	const cached = maskCache.get(selection);
	if (cached && cached.width === width && cached.height === height)
		return cached;
	const canvas = document.createElement("canvas");
	canvas.width = width;
	canvas.height = height;
	const ctx = must(canvas.getContext("2d"));
	if (selection.kind === "mask") {
		const data = ctx.createImageData(width, height);
		const maxW = Math.min(width, selection.w);
		const maxH = Math.min(height, selection.h);
		for (let y = 0; y < maxH; y += 1) {
			for (let x = 0; x < maxW; x += 1) {
				const source = y * selection.w + x;
				const alpha = selection.mask[source];
				if (alpha <= 0) continue;
				const target = (y * width + x) * 4;
				data.data[target] = 255;
				data.data[target + 1] = 255;
				data.data[target + 2] = 255;
				data.data[target + 3] = alpha;
			}
		}
		ctx.putImageData(data, 0, 0);
	} else {
		ctx.fillStyle = "#fff";
		ctx.beginPath();
		if (selection.kind === "rect") {
			ctx.rect(selection.x, selection.y, selection.w, selection.h);
		} else if (selection.points.length) {
			ctx.moveTo(selection.points[0].x, selection.points[0].y);
			for (const point of selection.points.slice(1))
				ctx.lineTo(point.x, point.y);
			ctx.closePath();
		}
		ctx.fill();
	}
	maskCache.set(selection, canvas);
	return canvas;
}

export function strokeSelectionPath(
	ctx: CanvasRenderingContext2D,
	selection: Selection,
) {
	if (selection.kind === "rect") {
		ctx.rect(selection.x, selection.y, selection.w, selection.h);
	} else if (selection.kind === "poly" && selection.points.length) {
		ctx.moveTo(selection.points[0].x, selection.points[0].y);
		for (const point of selection.points.slice(1)) ctx.lineTo(point.x, point.y);
		ctx.closePath();
	}
}

function boundsFromMask(
	mask: Uint8ClampedArray,
	width: number,
	height: number,
): { bounds: Rect; count: number } {
	let minX = width;
	let minY = height;
	let maxX = -1;
	let maxY = -1;
	let count = 0;
	for (let y = 0; y < height; y += 1) {
		const row = y * width;
		for (let x = 0; x < width; x += 1) {
			if (mask[row + x] <= 0) continue;
			count += 1;
			if (x < minX) minX = x;
			if (y < minY) minY = y;
			if (x > maxX) maxX = x;
			if (y > maxY) maxY = y;
		}
	}
	return {
		bounds:
			count === 0
				? { x: 0, y: 0, w: 0, h: 0 }
				: { x: minX, y: minY, w: maxX - minX + 1, h: maxY - minY + 1 },
		count,
	};
}

export function invertSelection(
	selection: Selection | null,
	width: number,
	height: number,
): Selection | null {
	if (!selection) return null;
	const source = selectionAlpha(selection, width, height);
	const mask = new Uint8ClampedArray(width * height);
	for (let i = 0; i < mask.length; i += 1) mask[i] = 255 - source[i];
	const { bounds, count } = boundsFromMask(mask, width, height);
	if (count === 0) return null;
	return { kind: "mask", mask, w: width, h: height, bounds };
}

function selectionAlpha(
	selection: Selection,
	width: number,
	height: number,
): Uint8ClampedArray {
	const canvas = selectionMaskCanvas(selection, width, height);
	const data = must(canvas.getContext("2d")).getImageData(
		0,
		0,
		width,
		height,
	).data;
	const alpha = new Uint8ClampedArray(width * height);
	for (let i = 0, j = 3; i < alpha.length; i += 1, j += 4) {
		alpha[i] = data[j];
	}
	return alpha;
}

function blurMaskAlpha(
	source: Uint8ClampedArray,
	width: number,
	height: number,
	radius: number,
): Uint8ClampedArray {
	const r = Math.min(120, Math.max(0, Math.round(radius)));
	if (r <= 0) return new Uint8ClampedArray(source);
	const window = r * 2 + 1;
	const horizontal = new Float32Array(width * height);
	const out = new Uint8ClampedArray(width * height);
	for (let y = 0; y < height; y += 1) {
		const row = y * width;
		let sum = 0;
		for (let x = -r; x <= r; x += 1) {
			if (x >= 0 && x < width) sum += source[row + x];
		}
		for (let x = 0; x < width; x += 1) {
			horizontal[row + x] = sum / window;
			const remove = x - r;
			const add = x + r + 1;
			if (remove >= 0) sum -= source[row + remove];
			if (add < width) sum += source[row + add];
		}
	}
	for (let x = 0; x < width; x += 1) {
		let sum = 0;
		for (let y = -r; y <= r; y += 1) {
			if (y >= 0 && y < height) sum += horizontal[y * width + x];
		}
		for (let y = 0; y < height; y += 1) {
			out[y * width + x] = Math.round(sum / window);
			const remove = y - r;
			const add = y + r + 1;
			if (remove >= 0) sum -= horizontal[remove * width + x];
			if (add < height) sum += horizontal[add * width + x];
		}
	}
	return out;
}

export function featherSelection(
	selection: Selection | null,
	width: number,
	height: number,
	radius: number,
): Selection | null {
	if (!selection) return null;
	if (radius <= 0) return selection;
	const mask = blurMaskAlpha(
		selectionAlpha(selection, width, height),
		width,
		height,
		radius,
	);
	const { bounds, count } = boundsFromMask(mask, width, height);
	if (count === 0) return null;
	return { kind: "mask", mask, w: width, h: height, bounds };
}

export function combineSelection(
	current: Selection | null,
	next: Selection | null,
	mode: SelectionMode,
	width: number,
	height: number,
	feather = 0,
): Selection | null {
	if (!next) {
		if (mode === "subtract") return current;
		return mode === "add" ? current : null;
	}
	if (!current && (mode === "subtract" || mode === "intersect")) return null;
	if (mode === "new" && !current && feather <= 0) return next;
	let operand = selectionAlpha(next, width, height);
	if (feather > 0) {
		operand = blurMaskAlpha(operand, width, height, feather);
	}
	if (mode !== "new" && current) {
		const base = selectionAlpha(current, width, height);
		const combined = new Uint8ClampedArray(width * height);
		for (let i = 0; i < combined.length; i += 1) {
			const a = base[i];
			const b = operand[i];
			if (mode === "add") combined[i] = Math.max(a, b);
			else if (mode === "subtract")
				combined[i] = Math.round((a * (255 - b)) / 255);
			else combined[i] = Math.round((a * b) / 255);
		}
		operand = combined;
	}
	const { bounds, count } = boundsFromMask(operand, width, height);
	if (count === 0) return null;
	return { kind: "mask", mask: operand, w: width, h: height, bounds };
}

/** 魔棒：按容差和连续模式做真实像素洪泛。 */
export function magicWandSelection(
	image: ImageData,
	seedX: number,
	seedY: number,
	tolerance: number,
	contiguous: boolean,
): Selection | null {
	const width = image.width;
	const height = image.height;
	const sx = Math.max(0, Math.min(width - 1, Math.round(seedX)));
	const sy = Math.max(0, Math.min(height - 1, Math.round(seedY)));
	const data = image.data;
	const seedIndex = (sy * width + sx) * 4;
	const sr = data[seedIndex];
	const sg = data[seedIndex + 1];
	const sb = data[seedIndex + 2];
	const sa = data[seedIndex + 3];
	const limit = (Math.max(0, Math.min(100, tolerance)) / 100) * 442;
	const limitSq = limit * limit;
	const matches = (x: number, y: number) => {
		const idx = (y * width + x) * 4;
		const dr = data[idx] - sr;
		const dg = data[idx + 1] - sg;
		const db = data[idx + 2] - sb;
		const da = data[idx + 3] - sa;
		return dr * dr + dg * dg + db * db + da * da <= limitSq;
	};
	const mask = new Uint8ClampedArray(width * height);
	if (contiguous) {
		const stack = new Int32Array(width * height);
		let top = 0;
		stack[top++] = sy * width + sx;
		mask[sy * width + sx] = 255;
		while (top > 0) {
			const index = stack[--top];
			const x = index % width;
			const y = (index - x) / width;
			if (x > 0 && mask[index - 1] === 0 && matches(x - 1, y)) {
				mask[index - 1] = 255;
				stack[top++] = index - 1;
			}
			if (x + 1 < width && mask[index + 1] === 0 && matches(x + 1, y)) {
				mask[index + 1] = 255;
				stack[top++] = index + 1;
			}
			if (y > 0 && mask[index - width] === 0 && matches(x, y - 1)) {
				mask[index - width] = 255;
				stack[top++] = index - width;
			}
			if (y + 1 < height && mask[index + width] === 0 && matches(x, y + 1)) {
				mask[index + width] = 255;
				stack[top++] = index + width;
			}
		}
	} else {
		for (let y = 0; y < height; y += 1) {
			for (let x = 0; x < width; x += 1) {
				if (matches(x, y)) mask[y * width + x] = 255;
			}
		}
	}
	const { bounds, count } = boundsFromMask(mask, width, height);
	if (count === 0) return null;
	return { kind: "mask", mask, w: width, h: height, bounds };
}

/** 真实像素模糊笔触：从源画布取样，做局部高斯模糊再按圆形笔刷落回目标。 */
export function blurStamp(
	target: CanvasRenderingContext2D,
	source: HTMLCanvasElement,
	x: number,
	y: number,
	radius: number,
	strength: number,
) {
	const width = target.canvas.width;
	const height = target.canvas.height;
	const r = Math.max(2, radius);
	const x0 = Math.max(0, Math.floor(x - r));
	const y0 = Math.max(0, Math.floor(y - r));
	const x1 = Math.min(width, Math.ceil(x + r));
	const y1 = Math.min(height, Math.ceil(y + r));
	const bw = x1 - x0;
	const bh = y1 - y0;
	if (bw <= 0 || bh <= 0) return;
	const patch = document.createElement("canvas");
	patch.width = bw;
	patch.height = bh;
	const pctx = must(patch.getContext("2d"));
	pctx.filter = `blur(${Math.max(1, r * 0.16)}px)`;
	pctx.drawImage(source, -x0, -y0, source.width, source.height);
	pctx.filter = "none";
	target.save();
	target.beginPath();
	target.arc(x, y, r, 0, Math.PI * 2);
	target.clip();
	target.globalAlpha = Math.max(0.05, Math.min(1, strength));
	target.drawImage(patch, x0, y0);
	target.restore();
}

/** 污点修复：取笔刷外圈邻域平均色，羽化替换笔刷内部像素。 */
export function healStamp(
	target: CanvasRenderingContext2D,
	source: HTMLCanvasElement,
	x: number,
	y: number,
	radius: number,
	strength: number,
) {
	const width = source.width;
	const height = source.height;
	if (width !== target.canvas.width || height !== target.canvas.height) return;
	const r = Math.max(2, radius);
	const x0 = Math.max(0, Math.floor(x - r));
	const y0 = Math.max(0, Math.floor(y - r));
	const x1 = Math.min(width, Math.ceil(x + r));
	const y1 = Math.min(height, Math.ceil(y + r));
	const bw = x1 - x0;
	const bh = y1 - y0;
	if (bw <= 0 || bh <= 0) return;
	const srcData = must(source.getContext("2d")).getImageData(
		0,
		0,
		width,
		height,
	).data;
	let sr = 0;
	let sg = 0;
	let sb = 0;
	let sa = 0;
	let samples = 0;
	const ring0 = r * 0.95;
	const ring1 = r * 1.55;
	for (
		let yy = Math.max(0, Math.floor(y - ring1));
		yy <= Math.min(height - 1, Math.ceil(y + ring1));
		yy += 1
	) {
		for (
			let xx = Math.max(0, Math.floor(x - ring1));
			xx <= Math.min(width - 1, Math.ceil(x + ring1));
			xx += 1
		) {
			const dx = xx + 0.5 - x;
			const dy = yy + 0.5 - y;
			const dist = Math.sqrt(dx * dx + dy * dy);
			if (dist < ring0 || dist > ring1) continue;
			const idx = (yy * width + xx) * 4;
			if (srcData[idx + 3] < 16) continue;
			sr += srcData[idx];
			sg += srcData[idx + 1];
			sb += srcData[idx + 2];
			sa += srcData[idx + 3];
			samples += 1;
		}
	}
	if (samples === 0) {
		const center = (Math.round(y) * width + Math.round(x)) * 4;
		sr = srcData[center];
		sg = srcData[center + 1];
		sb = srcData[center + 2];
		sa = srcData[center + 3];
		samples = 1;
	}
	const avg = [sr / samples, sg / samples, sb / samples, sa / samples];
	const patch = document.createElement("canvas");
	patch.width = bw;
	patch.height = bh;
	const pctx = must(patch.getContext("2d"));
	const image = pctx.createImageData(bw, bh);
	for (let py = 0; py < bh; py += 1) {
		for (let px = 0; px < bw; px += 1) {
			const dx = x0 + px + 0.5 - x;
			const dy = y0 + py + 0.5 - y;
			const dist = Math.sqrt(dx * dx + dy * dy);
			if (dist > r) continue;
			const feather = Math.max(0, Math.min(1, (r - dist) / (r * 0.35)));
			const idx = (py * bw + px) * 4;
			image.data[idx] = avg[0];
			image.data[idx + 1] = avg[1];
			image.data[idx + 2] = avg[2];
			image.data[idx + 3] =
				avg[3] * feather * Math.max(0.05, Math.min(1, strength));
		}
	}
	pctx.putImageData(image, 0, 0);
	target.save();
	target.drawImage(patch, x0, y0);
	target.restore();
}

/** 减淡 / 加深：逐像素调整笔刷圆内亮度，支持选区遮罩。 */
export function dodgeStamp(
	ctx: CanvasRenderingContext2D,
	x: number,
	y: number,
	radius: number,
	strength: number,
	burn: boolean,
	selection: Selection | null,
) {
	const width = ctx.canvas.width;
	const height = ctx.canvas.height;
	const r = Math.max(2, radius);
	const x0 = Math.max(0, Math.floor(x - r));
	const y0 = Math.max(0, Math.floor(y - r));
	const x1 = Math.min(width, Math.ceil(x + r));
	const y1 = Math.min(height, Math.ceil(y + r));
	const bw = x1 - x0;
	const bh = y1 - y0;
	if (bw <= 0 || bh <= 0) return;
	const image = ctx.getImageData(x0, y0, bw, bh);
	const data = image.data;
	const amount = Math.max(0.02, Math.min(1, strength)) * 0.65;
	for (let py = 0; py < bh; py += 1) {
		for (let px = 0; px < bw; px += 1) {
			const gx = x0 + px;
			const gy = y0 + py;
			const dx = gx + 0.5 - x;
			const dy = gy + 0.5 - y;
			const dist = Math.sqrt(dx * dx + dy * dy);
			if (dist > r) continue;
			if (selection && !selectionContains(selection, gx, gy)) continue;
			const falloff = Math.max(0, 1 - dist / r);
			const factor = 1 + (burn ? -1 : 1) * amount * falloff;
			const idx = (py * bw + px) * 4;
			if (data[idx + 3] === 0) continue;
			data[idx] = Math.max(0, Math.min(255, data[idx] * factor));
			data[idx + 1] = Math.max(0, Math.min(255, data[idx + 1] * factor));
			data[idx + 2] = Math.max(0, Math.min(255, data[idx + 2] * factor));
		}
	}
	ctx.putImageData(image, x0, y0);
}
