import type { KeyboardEvent, PointerEvent, RefObject } from "react";

export const SIDEBAR_MIN = 180;
export const SIDEBAR_MAX = 520;
export const SIDEBAR_DEFAULT = 252;
export const AGENT_MIN = 240;
export const AGENT_MAX = 620;
export const AGENT_DEFAULT = 322;
export const SIDEBAR_WIDTH_KEY = "sdw.sidebar.w";
export const AGENT_WIDTH_KEY = "sdw.agent.w";
export const LAYOUT_WIDTHS_EVENT = "sdw:layout-widths";

export type SplitterBounds = {
	min: number;
	max: number;
};

/**
 * 根据当前窗口宽度、另一侧栏宽和主内容最小宽度计算动态边界。
 * 这样拖到边缘时不会把主内容挤到不可用，也不会让左右栏互相覆盖。
 */
export function computeDynamicBounds(
	layout: HTMLElement | null,
	side: "left" | "right",
	staticMin: number,
	staticMax: number,
): SplitterBounds {
	const fallback = {
		min: Math.min(staticMin, staticMax),
		max: Math.max(staticMin, staticMax),
	};
	if (!layout) return fallback;
	const container = layout.clientWidth || window.innerWidth;
	if (!Number.isFinite(container) || container <= 0) return fallback;
	const styles = window.getComputedStyle(layout);
	const sidebar = parseNumber(
		styles.getPropertyValue("--sidebar-w"),
		SIDEBAR_DEFAULT,
	);
	const agent = parseNumber(
		styles.getPropertyValue("--agent-w"),
		AGENT_DEFAULT,
	);
	const narrow = container <= 1180;
	if (narrow && side === "right") return fallback;
	const agentColumn = narrow
		? 0
		: layout.classList.contains("agent-collapsed")
			? 36
			: agent;
	const centerMin = Math.min(520, Math.max(300, Math.round(container * 0.34)));
	const other = side === "left" ? agentColumn : sidebar;
	const max = Math.min(staticMax, Math.max(0, container - other - centerMin));
	const min = Math.max(120, Math.min(staticMin, max));
	return {
		min,
		max: Math.max(min, Math.round(max)),
	};
}

function parseNumber(raw: string, fallback: number): number {
	const value = Number.parseFloat(raw);
	return Number.isFinite(value) && value > 0 ? value : fallback;
}

/** 读持久化宽度；越界/损坏时回落到默认值，避免布局被坏数据撑坏。 */
export function readStoredWidth(
	key: string,
	fallback: number,
	min: number,
	max: number,
): number {
	try {
		const raw = Number(window.localStorage.getItem(key));
		return Number.isFinite(raw) && raw >= min && raw <= max
			? Math.round(raw)
			: fallback;
	} catch {
		return fallback;
	}
}

export function writeStoredWidth(key: string, value: number) {
	const rounded = Math.round(value);
	try {
		window.localStorage.setItem(key, String(rounded));
	} catch {
		// 隐私模式写不进去时仍通过事件让当前窗口即时生效。
	}
	window.dispatchEvent(
		new CustomEvent(LAYOUT_WIDTHS_EVENT, {
			detail: { key, value: rounded },
		}),
	);
}

type Props = {
	side: "left" | "right";
	label: string;
	layoutRef: RefObject<HTMLDivElement | null>;
	widthRef: { current: number };
	cssVar: "--sidebar-w" | "--agent-w";
	storageKey: string;
	fallback: number;
	min: number;
	max: number;
	onCommit?: (value: number) => void;
};

/**
 * 分栏拖拽条：按住拖动改 CSS 变量，松手才写 localStorage。
 * 拖动过程直接改 DOM，不触发 React 重渲染，时间轴/预览不会被拖卡。
 */
export function Splitter({
	side,
	label,
	layoutRef,
	widthRef,
	cssVar,
	storageKey,
	fallback,
	min,
	max,
	onCommit,
}: Props) {
	const apply = (value: number) => {
		const bounds = computeDynamicBounds(layoutRef.current, side, min, max);
		const clamped = Math.max(
			bounds.min,
			Math.min(bounds.max, Math.round(value)),
		);
		widthRef.current = clamped;
		layoutRef.current?.style.setProperty(cssVar, `${clamped}px`);
		return clamped;
	};

	const persist = () => {
		try {
			window.localStorage.setItem(storageKey, String(widthRef.current));
		} catch {
			// 隐私模式写不进去就只在本次会话生效。
		}
	};

	const onPointerDown = (event: PointerEvent<HTMLElement>) => {
		if (event.button !== 0) return;
		event.preventDefault();
		const startX = event.clientX;
		const startWidth = widthRef.current;
		let current = startWidth;
		const move = (moveEvent: globalThis.PointerEvent) => {
			const delta =
				side === "left"
					? moveEvent.clientX - startX
					: startX - moveEvent.clientX;
			current = apply(startWidth + delta);
		};
		const up = () => {
			window.removeEventListener("pointermove", move);
			window.removeEventListener("pointerup", up);
			window.removeEventListener("pointercancel", up);
			document.body.classList.remove("col-resizing");
			persist();
			onCommit?.(current);
		};
		document.body.classList.add("col-resizing");
		window.addEventListener("pointermove", move);
		window.addEventListener("pointerup", up);
		window.addEventListener("pointercancel", up);
	};

	const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
		if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
		event.preventDefault();
		const step = event.shiftKey ? 48 : 16;
		const direction = event.key === "ArrowRight" ? 1 : -1;
		const next = apply(
			widthRef.current + (side === "left" ? direction : -direction) * step,
		);
		persist();
		onCommit?.(next);
	};

	return (
		<hr
			className={`splitter ${side}`}
			aria-orientation="vertical"
			aria-label={label}
			aria-valuenow={widthRef.current}
			aria-valuemin={min}
			aria-valuemax={max}
			data-testid={`splitter-${side}`}
			tabIndex={0}
			title={`${label}：拖动调整宽度，双击复位，方向键微调`}
			onPointerDown={onPointerDown}
			onKeyDown={onKeyDown}
			onDoubleClick={() => {
				const next = apply(fallback);
				persist();
				onCommit?.(next);
			}}
		/>
	);
}
