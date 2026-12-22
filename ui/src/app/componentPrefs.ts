import { useCallback, useEffect, useMemo, useState } from "react";

import { CONFIG_CATEGORIES, type ConfigCategory } from "./configCategories";

export type ComponentPrefs = {
	hidden?: boolean;
	collapsed?: boolean;
	compact?: boolean;
	title?: string;
	accent?: string;
	order?: number;
	width?: number;
	minHeight?: number;
	align?: "start" | "center" | "end";
};

export type ComponentMeta = {
	id: string;
	label: string;
	group: string;
	configCategory?: ConfigCategory;
	defaultOrder: number;
	allowHide?: boolean;
	orderable?: boolean;
};

const PANEL_COMPONENTS: ComponentMeta[] = [
	{
		id: "project-creative",
		label: "项目创作设定",
		group: "工程",
		configCategory: "creative",
		defaultOrder: 10,
	},
	{
		id: "project-timeline",
		label: "时间轴",
		group: "工程",
		configCategory: "workflows",
		defaultOrder: 20,
	},
	{
		id: "project-assets",
		label: "工程素材",
		group: "工程",
		configCategory: "creative",
		defaultOrder: 30,
	},
	{
		id: "project-characters",
		label: "角色卡",
		group: "工程",
		configCategory: "characters",
		defaultOrder: 40,
	},
	{
		id: "project-jobs",
		label: "作业面板",
		group: "工程",
		configCategory: "models",
		defaultOrder: 50,
	},
	{
		id: "project-pack",
		label: "工程打包",
		group: "工程",
		configCategory: "creative",
		defaultOrder: 60,
	},
	{
		id: "project-export",
		label: "工程导出",
		group: "工程",
		configCategory: "creative",
		defaultOrder: 70,
	},
	{
		id: "files-overview",
		label: "工程概览",
		group: "文件",
		configCategory: "creative",
		defaultOrder: 10,
	},
	{
		id: "files-recent",
		label: "最近素材",
		group: "文件",
		configCategory: "creative",
		defaultOrder: 20,
	},
	{
		id: "files-pack",
		label: "工程打包",
		group: "文件",
		configCategory: "creative",
		defaultOrder: 30,
	},
	{
		id: "files-export",
		label: "工程导出",
		group: "文件",
		configCategory: "creative",
		defaultOrder: 40,
	},
	{
		id: "files-characters",
		label: "角色卡",
		group: "文件",
		configCategory: "characters",
		defaultOrder: 50,
	},
	{
		id: "asset-sidebar",
		label: "素材侧栏",
		group: "工作台",
		configCategory: "creative",
		defaultOrder: 10,
		allowHide: false,
		orderable: false,
	},
	{
		id: "editor-workspace",
		label: "剪辑工作区",
		group: "工作台",
		configCategory: "workflows",
		defaultOrder: 20,
		allowHide: false,
		orderable: false,
	},
	{
		id: "review-desk",
		label: "审阅台",
		group: "工作台",
		configCategory: "creative",
		defaultOrder: 10,
		allowHide: false,
		orderable: false,
	},
	{
		id: "jobs-desk",
		label: "任务台",
		group: "工作台",
		configCategory: "models",
		defaultOrder: 10,
		allowHide: false,
		orderable: false,
	},
	{
		id: "blockout-desk",
		label: "3D 白模",
		group: "工作台",
		configCategory: "models",
		defaultOrder: 10,
		allowHide: false,
		orderable: false,
	},
	{
		id: "sources-desk",
		label: "素材源",
		group: "工作台",
		configCategory: "styles",
		defaultOrder: 10,
		allowHide: false,
		orderable: false,
	},
	{
		id: "platforms-desk",
		label: "发布平台",
		group: "工作台",
		configCategory: "desktop",
		defaultOrder: 10,
		allowHide: false,
		orderable: false,
	},
	{
		id: "exports-desk",
		label: "批次导出",
		group: "工作台",
		configCategory: "creative",
		defaultOrder: 10,
		allowHide: false,
		orderable: false,
	},
];

export const COMPONENT_CATALOG: ComponentMeta[] = [
	...PANEL_COMPONENTS,
	...CONFIG_CATEGORIES.map((category, index) => ({
		id: `config-${category.id}`,
		label: `配置 · ${category.label}`,
		group: "配置",
		configCategory: category.id,
		defaultOrder: 1000 + (index + 1) * 10,
	})),
];

const STORAGE_KEY = "sdw.ui.components.v1";
const DENSITY_KEY = "sdw.ui.density";
export const COMPONENT_PREFS_EVENT = "sdw:component-prefs";
export const LAYOUT_DENSITY_EVENT = "sdw:layout-density";
export const COMPONENT_GROUPS = [
	{ id: "project", label: "工程" },
	{ id: "files", label: "文件" },
	{ id: "workspace", label: "工作台" },
	{ id: "config", label: "配置" },
] as const;
export type ComponentGroup = (typeof COMPONENT_GROUPS)[number]["label"];
const GROUP_ORDER: readonly string[] = COMPONENT_GROUPS.map(
	(group) => group.label,
);

export type LayoutDensity = "comfortable" | "compact";

function normalizePrefs(raw: unknown): ComponentPrefs {
	if (!raw || typeof raw !== "object") return {};
	const value = raw as Record<string, unknown>;
	const prefs: ComponentPrefs = {};
	if (typeof value.hidden === "boolean") prefs.hidden = value.hidden;
	if (typeof value.collapsed === "boolean") prefs.collapsed = value.collapsed;
	if (typeof value.compact === "boolean") prefs.compact = value.compact;
	if (typeof value.title === "string") prefs.title = value.title;
	if (typeof value.accent === "string") prefs.accent = value.accent;
	if (typeof value.order === "number" && Number.isFinite(value.order)) {
		prefs.order = value.order;
	}
	if (typeof value.width === "number" && Number.isFinite(value.width)) {
		prefs.width = Math.max(20, Math.min(100, Math.round(value.width)));
	}
	if (typeof value.minHeight === "number" && Number.isFinite(value.minHeight)) {
		prefs.minHeight = Math.max(40, Math.min(2400, Math.round(value.minHeight)));
	}
	if (
		value.align === "start" ||
		value.align === "center" ||
		value.align === "end"
	) {
		prefs.align = value.align;
	}
	return prefs;
}

export function readAllComponentPrefs(): Record<string, ComponentPrefs> {
	try {
		const parsed = JSON.parse(
			window.localStorage.getItem(STORAGE_KEY) ?? "{}",
		) as unknown;
		if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
			return {};
		}
		const result: Record<string, ComponentPrefs> = {};
		for (const [id, raw] of Object.entries(parsed as Record<string, unknown>)) {
			const prefs = normalizePrefs(raw);
			if (Object.keys(prefs).length > 0) result[id] = prefs;
		}
		return result;
	} catch {
		return {};
	}
}

function writeAll(prefs: Record<string, ComponentPrefs>) {
	try {
		window.localStorage.setItem(STORAGE_KEY, JSON.stringify(prefs));
	} catch {
		// 隐私模式下只保留内存态，界面仍能继续操作。
	}
	window.dispatchEvent(new CustomEvent(COMPONENT_PREFS_EVENT));
}

export function updateComponentPrefs(
	id: string,
	patch: Partial<ComponentPrefs>,
) {
	const all = readAllComponentPrefs();
	all[id] = normalizePrefs({ ...(all[id] ?? {}), ...patch });
	writeAll(all);
}

export function resetComponentPrefs(id: string) {
	const all = readAllComponentPrefs();
	delete all[id];
	writeAll(all);
}

export function resetAllComponentPrefs() {
	writeAll({});
}

export function writeComponentOrder(orderedIds: string[]) {
	const all = readAllComponentPrefs();
	orderedIds.forEach((id, index) => {
		all[id] = { ...(all[id] ?? {}), order: (index + 1) * 10 };
	});
	writeAll(all);
}

export function getComponentMeta(id: string): ComponentMeta | null {
	return COMPONENT_CATALOG.find((item) => item.id === id) ?? null;
}

export function effectiveOrder(
	meta: ComponentMeta,
	prefs: ComponentPrefs | undefined,
): number {
	return prefs?.order ?? meta.defaultOrder;
}

export function sortedComponentCatalog(
	prefs: Record<string, ComponentPrefs>,
): ComponentMeta[] {
	const rank = (group: string) => {
		const index = GROUP_ORDER.indexOf(group);
		return index < 0 ? GROUP_ORDER.length : index;
	};
	return [...COMPONENT_CATALOG].sort(
		(left, right) =>
			rank(left.group) - rank(right.group) ||
			effectiveOrder(left, prefs[left.id]) -
				effectiveOrder(right, prefs[right.id]) ||
			left.defaultOrder - right.defaultOrder,
	);
}

export function useAllComponentPrefs() {
	const [prefs, setPrefs] = useState(readAllComponentPrefs);
	useEffect(() => {
		const sync = () => setPrefs(readAllComponentPrefs());
		window.addEventListener(COMPONENT_PREFS_EVENT, sync);
		window.addEventListener("storage", sync);
		return () => {
			window.removeEventListener(COMPONENT_PREFS_EVENT, sync);
			window.removeEventListener("storage", sync);
		};
	}, []);
	return prefs;
}

export function useComponentPrefs(id: string) {
	const [prefs, setPrefs] = useState<ComponentPrefs>(
		() => readAllComponentPrefs()[id] ?? {},
	);
	useEffect(() => {
		const sync = () => setPrefs(readAllComponentPrefs()[id] ?? {});
		sync();
		window.addEventListener(COMPONENT_PREFS_EVENT, sync);
		window.addEventListener("storage", sync);
		return () => {
			window.removeEventListener(COMPONENT_PREFS_EVENT, sync);
			window.removeEventListener("storage", sync);
		};
	}, [id]);
	const update = useCallback(
		(patch: Partial<ComponentPrefs>) => updateComponentPrefs(id, patch),
		[id],
	);
	const reset = useCallback(() => resetComponentPrefs(id), [id]);
	const meta = useMemo(() => getComponentMeta(id), [id]);
	return { prefs, meta, update, reset };
}

export function openConfigCategory(category: ConfigCategory) {
	window.dispatchEvent(
		new CustomEvent("sdw:open-config", { detail: { category } }),
	);
}

export function readLayoutDensity(): LayoutDensity {
	try {
		return window.localStorage.getItem(DENSITY_KEY) === "compact"
			? "compact"
			: "comfortable";
	} catch {
		return "comfortable";
	}
}

export function writeLayoutDensity(density: LayoutDensity) {
	try {
		window.localStorage.setItem(DENSITY_KEY, density);
	} catch {
		// 忽略隐私模式写入失败。
	}
	window.dispatchEvent(
		new CustomEvent(LAYOUT_DENSITY_EVENT, { detail: { density } }),
	);
}
