import { useEffect, useMemo, useState } from "react";
import type { ComponentMeta } from "../../app/componentPrefs";
import {
	COMPONENT_GROUPS,
	type ComponentGroup,
	type ComponentPrefs,
	LAYOUT_DENSITY_EVENT,
	type LayoutDensity,
	readLayoutDensity,
	resetAllComponentPrefs,
	resetComponentPrefs,
	sortedComponentCatalog,
	updateComponentPrefs,
	useAllComponentPrefs,
	writeComponentOrder,
	writeLayoutDensity,
} from "../../app/componentPrefs";
import { LiveLayoutEditor } from "../../app/LiveLayoutEditor";
import {
	AGENT_DEFAULT,
	AGENT_MAX,
	AGENT_MIN,
	AGENT_WIDTH_KEY,
	computeDynamicBounds,
	LAYOUT_WIDTHS_EVENT,
	readStoredWidth,
	SIDEBAR_DEFAULT,
	SIDEBAR_MAX,
	SIDEBAR_MIN,
	SIDEBAR_WIDTH_KEY,
	writeStoredWidth,
} from "../../app/Splitter";

function clampNumber(value: number, min: number, max: number): number {
	if (!Number.isFinite(value)) return min;
	return Math.max(min, Math.min(max, Math.round(value)));
}

type LayoutSettingsRowProps = {
	item: ComponentMeta;
	prefs: Record<string, ComponentPrefs>;
	onMove: (item: ComponentMeta, delta: number) => void;
};

function LayoutSettingsRow({ item, prefs, onMove }: LayoutSettingsRowProps) {
	const itemPrefs: ComponentPrefs = prefs[item.id] ?? {};
	return (
		<div
			className="layout-settings-row"
			data-testid={`config-layout-row-${item.id}`}
		>
			<label className="layout-settings-visible">
				<input
					type="checkbox"
					aria-label={`配置显示 ${item.label}`}
					disabled={item.allowHide === false}
					checked={item.allowHide === false ? true : !itemPrefs.hidden}
					onChange={(event) =>
						updateComponentPrefs(item.id, {
							hidden: !event.target.checked,
						})
					}
				/>
				<span className="layout-component-name">{item.label}</span>
			</label>
			<button
				type="button"
				className="ghost small"
				aria-label={`上移 ${item.label}`}
				disabled={item.orderable === false}
				onClick={() => onMove(item, -1)}
			>
				↑
			</button>
			<button
				type="button"
				className="ghost small"
				aria-label={`下移 ${item.label}`}
				disabled={item.orderable === false}
				onClick={() => onMove(item, 1)}
			>
				↓
			</button>
			<button
				type="button"
				className="ghost small"
				aria-label={`重置 ${item.label}`}
				onClick={() => resetComponentPrefs(item.id)}
			>
				重置
			</button>
		</div>
	);
}

/** 配置 → 布局：在实时窗口里拖拽尺寸与位置，列表只管理显示和顺序。 */
export function LayoutSettingsPanel() {
	const prefs = useAllComponentPrefs();
	const [density, setDensity] = useState<LayoutDensity>(readLayoutDensity);
	const [sidebar, setSidebar] = useState(() =>
		readStoredWidth(
			SIDEBAR_WIDTH_KEY,
			SIDEBAR_DEFAULT,
			SIDEBAR_MIN,
			SIDEBAR_MAX,
		),
	);
	const [agent, setAgent] = useState(() =>
		readStoredWidth(AGENT_WIDTH_KEY, AGENT_DEFAULT, AGENT_MIN, AGENT_MAX),
	);
	const [previewGroup, setPreviewGroup] = useState<ComponentGroup>("工程");
	const ordered = useMemo(() => sortedComponentCatalog(prefs), [prefs]);
	const groups = useMemo(
		() =>
			COMPONENT_GROUPS.map((group) => ({
				...group,
				items: ordered.filter((item) => item.group === group.label),
			})),
		[ordered],
	);
	const activeGroup =
		groups.find((group) => group.label === previewGroup) ?? groups[0];
	const activeItems = activeGroup?.items ?? [];

	useEffect(() => {
		const syncDensity = () => setDensity(readLayoutDensity());
		const syncWidths = () => {
			setSidebar(
				readStoredWidth(
					SIDEBAR_WIDTH_KEY,
					SIDEBAR_DEFAULT,
					SIDEBAR_MIN,
					SIDEBAR_MAX,
				),
			);
			setAgent(
				readStoredWidth(AGENT_WIDTH_KEY, AGENT_DEFAULT, AGENT_MIN, AGENT_MAX),
			);
		};
		window.addEventListener(LAYOUT_DENSITY_EVENT, syncDensity);
		window.addEventListener(LAYOUT_WIDTHS_EVENT, syncWidths);
		window.addEventListener("storage", syncDensity);
		window.addEventListener("storage", syncWidths);
		return () => {
			window.removeEventListener(LAYOUT_DENSITY_EVENT, syncDensity);
			window.removeEventListener(LAYOUT_WIDTHS_EVENT, syncWidths);
			window.removeEventListener("storage", syncDensity);
			window.removeEventListener("storage", syncWidths);
		};
	}, []);

	const changeDensity = (next: LayoutDensity) => {
		setDensity(next);
		writeLayoutDensity(next);
	};

	const clampLayoutWidth = (side: "left" | "right", value: number) => {
		const layout = document.querySelector<HTMLElement>(".layout");
		const bounds = computeDynamicBounds(
			layout,
			side,
			side === "left" ? SIDEBAR_MIN : AGENT_MIN,
			side === "left" ? SIDEBAR_MAX : AGENT_MAX,
		);
		return clampNumber(value, bounds.min, bounds.max);
	};

	const changeSidebar = (value: number) => {
		const next = clampLayoutWidth("left", value);
		setSidebar(next);
		writeStoredWidth(SIDEBAR_WIDTH_KEY, next);
	};

	const changeAgent = (value: number) => {
		const next = clampLayoutWidth("right", value);
		setAgent(next);
		writeStoredWidth(AGENT_WIDTH_KEY, next);
	};

	const move = (item: ComponentMeta, delta: number) => {
		const ids = ordered
			.filter((entry) => entry.group === item.group)
			.map((entry) => entry.id);
		const index = ids.indexOf(item.id);
		if (index < 0) return;
		const target = Math.max(0, Math.min(ids.length - 1, index + delta));
		if (target === index) return;
		const [moved] = ids.splice(index, 1);
		ids.splice(target, 0, moved);
		writeComponentOrder(ids);
	};

	const resetAll = () => {
		resetAllComponentPrefs();
		changeDensity("comfortable");
		changeSidebar(SIDEBAR_DEFAULT);
		changeAgent(AGENT_DEFAULT);
	};

	return (
		<main className="main layout-settings-panel">
			<header className="project-header">
				<div>
					<h1>布局</h1>
					<p className="muted">
						直接拖动实时窗口里的分栏和组件卡片，调整尺寸与位置；列表用于显示、
						隐藏和顺序调整。
					</p>
				</div>
				<button
					type="button"
					className="ghost"
					data-testid="config-layout-reset-all"
					onClick={resetAll}
				>
					恢复默认布局
				</button>
			</header>

			<section className="panel layout-settings-section">
				<div className="section-title">整体布局</div>
				<div className="layout-settings-global">
					<div className="layout-settings-toolbar">
						<label className="prompt-field">
							界面密度
							<select
								aria-label="配置界面密度"
								value={density}
								onChange={(event) =>
									changeDensity(event.target.value as LayoutDensity)
								}
							>
								<option value="comfortable">舒适（默认）</option>
								<option value="compact">紧凑</option>
							</select>
						</label>
						<div
							className="layout-preview-group-tabs"
							role="toolbar"
							aria-label="选择预览界面"
						>
							{groups.map((group) => (
								<button
									key={group.id}
									type="button"
									className={group.label === previewGroup ? "active" : ""}
									aria-pressed={group.label === previewGroup}
									data-testid={`layout-preview-group-${group.id}`}
									onClick={() => setPreviewGroup(group.label)}
								>
									{group.label}
								</button>
							))}
						</div>
						<span className="layout-settings-hint">
							拖动分栏、卡片边缘和卡片位置即时生效
						</span>
					</div>
					<div className="layout-settings-preview">
						<LiveLayoutEditor
							sidebarValue={sidebar}
							agentValue={agent}
							onSidebarChange={changeSidebar}
							onAgentChange={changeAgent}
							group={previewGroup}
						/>
					</div>
				</div>
			</section>

			<section className="panel layout-settings-section">
				<div className="section-title">
					组件显示与顺序
					<span>
						{activeItems.length} 个{previewGroup}组件 · 在预览里拖拽调整
					</span>
				</div>
				<div className="layout-settings-list">
					{activeItems.map((item) => (
						<LayoutSettingsRow
							key={item.id}
							item={item}
							prefs={prefs}
							onMove={move}
						/>
					))}
				</div>
			</section>
		</main>
	);
}
