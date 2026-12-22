import { Fragment, useEffect, useMemo, useState } from "react";

import {
	COMPONENT_GROUPS,
	type ComponentGroup,
	type LayoutDensity,
	resetAllComponentPrefs,
	resetComponentPrefs,
	sortedComponentCatalog,
	updateComponentPrefs,
	useAllComponentPrefs,
	writeComponentOrder,
	writeLayoutDensity,
} from "./componentPrefs";
import { LiveLayoutEditor } from "./LiveLayoutEditor";

type Props = {
	open: boolean;
	onClose: () => void;
	sidebarValue: number;
	agentValue: number;
	onSidebarChange: (value: number) => void;
	onAgentChange: (value: number) => void;
	onResetWidths: () => void;
	density: LayoutDensity;
	onDensityChange: (density: LayoutDensity) => void;
};

/** 全局布局：分栏宽度、密度、组件显示与拖拽排序（带自动边界）。 */
export function LayoutManager({
	open,
	onClose,
	sidebarValue,
	agentValue,
	onSidebarChange,
	onAgentChange,
	onResetWidths,
	density,
	onDensityChange,
}: Props) {
	const prefs = useAllComponentPrefs();
	const [draggingId, setDraggingId] = useState<string | null>(null);
	const [dragOverId, setDragOverId] = useState<string | null>(null);
	const [previewGroup, setPreviewGroup] = useState<ComponentGroup>("工程");
	const ordered = useMemo(() => sortedComponentCatalog(prefs), [prefs]);

	useEffect(() => {
		if (!open) return;
		const onKey = (event: KeyboardEvent) => {
			if (event.key === "Escape") onClose();
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [onClose, open]);

	if (!open) return null;

	const reorder = (sourceId: string, targetId: string) => {
		if (!sourceId || sourceId === targetId) return;
		const source = ordered.find((item) => item.id === sourceId);
		const targetItem = ordered.find((item) => item.id === targetId);
		if (!source || !targetItem || source.group !== targetItem.group) return;
		const ids = ordered
			.filter((item) => item.group === source.group)
			.map((item) => item.id);
		const from = ids.indexOf(sourceId);
		const target = ids.indexOf(targetId);
		if (from < 0 || target < 0) return;
		ids.splice(from, 1);
		const insertAt = Math.max(0, Math.min(ids.length, target));
		ids.splice(insertAt, 0, sourceId);
		writeComponentOrder(ids);
		setDraggingId(null);
		setDragOverId(null);
	};

	const move = (id: string, delta: number) => {
		const meta = ordered.find((entry) => entry.id === id);
		if (!meta) return;
		const ids = ordered
			.filter((entry) => entry.group === meta.group)
			.map((entry) => entry.id);
		const index = ids.indexOf(id);
		if (index < 0) return;
		const next = Math.max(0, Math.min(ids.length - 1, index + delta));
		if (next === index) return;
		const [item] = ids.splice(index, 1);
		ids.splice(next, 0, item);
		writeComponentOrder(ids);
	};

	let lastGroup = "";

	return (
		<div
			className="layout-manager-backdrop"
			role="none"
			data-testid="layout-manager"
			onClick={onClose}
		>
			<div
				className="layout-manager"
				role="dialog"
				aria-modal="true"
				aria-label="自定义布局"
				onClick={(event) => event.stopPropagation()}
				onKeyDown={(event) => event.stopPropagation()}
			>
				<header className="layout-manager-head">
					<div>
						<strong>自定义布局</strong>
						<p className="muted">
							在实时窗口里直接拖动分栏、卡片边缘和位置；下面列表只管理显示与顺序。
						</p>
					</div>
					<button
						type="button"
						className="ghost small"
						aria-label="关闭布局设置"
						data-testid="layout-close"
						onClick={onClose}
					>
						×
					</button>
				</header>

				<section className="layout-manager-section">
					<div className="section-title">界面密度</div>
					<label className="prompt-field">
						整体密度
						<select
							aria-label="界面密度"
							value={density}
							onChange={(event) =>
								onDensityChange(event.target.value as LayoutDensity)
							}
						>
							<option value="comfortable">舒适（默认）</option>
							<option value="compact">紧凑</option>
						</select>
					</label>
				</section>

				<section className="layout-manager-section">
					<div className="section-title">
						实时布局
						<span>直接鼠标拖拽</span>
					</div>
					<div
						className="layout-preview-group-tabs"
						role="toolbar"
						aria-label="选择预览界面"
					>
						{COMPONENT_GROUPS.map((group) => (
							<button
								key={group.id}
								type="button"
								className={group.label === previewGroup ? "active" : ""}
								aria-pressed={group.label === previewGroup}
								data-testid={`layout-manager-group-${group.id}`}
								onClick={() => setPreviewGroup(group.label)}
							>
								{group.label}
							</button>
						))}
					</div>
					<LiveLayoutEditor
						sidebarValue={sidebarValue}
						agentValue={agentValue}
						onSidebarChange={onSidebarChange}
						onAgentChange={onAgentChange}
						group={previewGroup}
					/>
				</section>

				<section className="layout-manager-section layout-components">
					<div className="section-title">
						组件顺序与显示
						<span>{ordered.length} 个</span>
					</div>
					<ul className="layout-component-list">
						{ordered.map((item) => {
							const itemPrefs = prefs[item.id] ?? {};
							const showGroup = item.group !== lastGroup;
							lastGroup = item.group;
							return (
								<Fragment key={item.id}>
									{showGroup ? (
										<li className="layout-component-group">{item.group}</li>
									) : null}
									<li
										className={`layout-component-row${
											draggingId === item.id ? " dragging" : ""
										}${dragOverId === item.id ? " drag-over" : ""}`}
										data-testid={`layout-row-${item.id}`}
										draggable={item.orderable !== false}
										onDragStart={(event) => {
											if (item.orderable === false) return;
											setDraggingId(item.id);
											event.dataTransfer.effectAllowed = "move";
											event.dataTransfer.setData("text/plain", item.id);
										}}
										onDragEnd={() => {
											setDraggingId(null);
											setDragOverId(null);
										}}
										onDragOver={(event) => {
											if (item.orderable === false) return;
											event.preventDefault();
											event.dataTransfer.dropEffect = "move";
											setDragOverId(item.id);
										}}
										onDragLeave={() => {
											if (dragOverId === item.id) setDragOverId(null);
										}}
										onDrop={(event) => {
											event.preventDefault();
											const source =
												draggingId || event.dataTransfer.getData("text/plain");
											reorder(source, item.id);
										}}
									>
										{item.orderable === false ? (
											<span className="layout-fixed-mark" title="固定布局容器">
												·
											</span>
										) : (
											<span
												className="layout-drag-handle"
												title="拖动排序（自动落位到相邻边界）"
												data-testid={`layout-drag-${item.id}`}
											>
												⋮⋮
											</span>
										)}
										<input
											type="checkbox"
											aria-label={`显示 ${item.label}`}
											data-testid={`layout-visible-${item.id}`}
											disabled={item.allowHide === false}
											checked={
												item.allowHide === false ? true : !itemPrefs.hidden
											}
											onChange={(event) =>
												updateComponentPrefs(item.id, {
													hidden: !event.target.checked,
												})
											}
										/>
										<span className="layout-component-name">{item.label}</span>
										{itemPrefs.order != null ? (
											<span className="muted">{itemPrefs.order}</span>
										) : null}
										<button
											type="button"
											className="ghost small"
											aria-label={`上移 ${item.label}`}
											onClick={() => move(item.id, -1)}
											disabled={item.orderable === false}
										>
											↑
										</button>
										<button
											type="button"
											className="ghost small"
											aria-label={`下移 ${item.label}`}
											onClick={() => move(item.id, 1)}
											disabled={item.orderable === false}
										>
											↓
										</button>
										<button
											type="button"
											className="ghost small"
											title="恢复此组件默认外观与显示"
											onClick={() => resetComponentPrefs(item.id)}
										>
											重置
										</button>
									</li>
								</Fragment>
							);
						})}
					</ul>
				</section>

				<footer className="layout-manager-actions">
					<button
						type="button"
						className="ghost"
						data-testid="layout-reset"
						onClick={() => {
							resetAllComponentPrefs();
							writeLayoutDensity("comfortable");
							onDensityChange("comfortable");
							onResetWidths();
						}}
					>
						重置全部布局
					</button>
					<button type="button" className="primary" onClick={onClose}>
						完成
					</button>
				</footer>
			</div>
		</div>
	);
}
