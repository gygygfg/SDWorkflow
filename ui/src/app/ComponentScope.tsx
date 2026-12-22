import {
	type CSSProperties,
	type DragEventHandler,
	type ReactNode,
	useState,
} from "react";
import {
	effectiveOrder,
	openConfigCategory,
	useComponentPrefs,
} from "./componentPrefs";
import type { ConfigCategory } from "./configCategories";

type ScopeTag = "main" | "section" | "div" | "aside";

type Props = {
	componentId: string;
	label?: string;
	configCategory?: ConfigCategory;
	as?: ScopeTag;
	className?: string;
	guideId?: string;
	allowHide?: boolean;
	orderable?: boolean;
	onDragOver?: DragEventHandler<HTMLElement>;
	onDragLeave?: DragEventHandler<HTMLElement>;
	onDrop?: DragEventHandler<HTMLElement>;
	children: ReactNode;
};

/**
 * 组件级界面自定义：不改组件根节点（保留既有布局选择器），
 * 仅在根节点上挂绝对定位的设置入口和自定义样式。
 */
export function ComponentScope({
	componentId,
	label: labelProp,
	configCategory: categoryProp,
	as = "section",
	className = "",
	guideId,
	allowHide = true,
	orderable = true,
	onDragOver,
	onDragLeave,
	onDrop,
	children,
}: Props) {
	const [open, setOpen] = useState(false);
	const { prefs, meta, update, reset } = useComponentPrefs(componentId);
	const canHide = allowHide && meta?.allowHide !== false;
	const canOrder = orderable && meta?.orderable !== false;
	if (canHide && prefs.hidden) return null;

	const Tag = as;
	const label = labelProp ?? meta?.label ?? componentId;
	const configCategory = categoryProp ?? meta?.configCategory;
	const title = prefs.title?.trim();
	const style: CSSProperties & Record<string, string | number | undefined> = {};
	if (canOrder) {
		style.order = meta ? effectiveOrder(meta, prefs) : (prefs.order ?? 0);
	}
	if (prefs.width != null) style.width = `${prefs.width}%`;
	if (prefs.minHeight != null) style.minHeight = `${prefs.minHeight}px`;
	if (prefs.align) {
		style.alignSelf = prefs.align;
		style.justifySelf = prefs.align;
	}
	if (prefs.accent) style["--component-accent"] = prefs.accent;

	const classes = [
		className,
		"component-scope",
		prefs.compact ? "component-compact" : "",
		prefs.accent ? "component-accented" : "",
		prefs.collapsed ? "component-is-collapsed" : "",
		open ? "component-settings-open" : "",
	]
		.filter(Boolean)
		.join(" ");

	return (
		<Tag
			className={classes}
			style={style}
			data-component-id={componentId}
			data-custom-title={title || undefined}
			data-guide-id={guideId}
			onDragOver={onDragOver}
			onDragLeave={onDragLeave}
			onDrop={onDrop}
		>
			<div
				className="component-scope-tools"
				role="toolbar"
				aria-label="组件操作"
				onClick={(event) => event.stopPropagation()}
				onKeyDown={(event) => event.stopPropagation()}
			>
				<button
					type="button"
					className="component-scope-btn"
					aria-label={`自定义${label}`}
					aria-expanded={open}
					title="自定义这个组件的界面"
					data-testid={`component-customize-${componentId}`}
					onClick={() => setOpen((value) => !value)}
				>
					⚙
				</button>
				{configCategory ? (
					<button
						type="button"
						className="component-scope-btn"
						aria-label={`${label}详细配置`}
						title={`跳到配置 → ${configCategory}`}
						data-testid={`component-config-${componentId}`}
						onClick={() => openConfigCategory(configCategory)}
					>
						配置
					</button>
				) : null}
			</div>

			{open ? (
				<div
					className="component-settings"
					role="dialog"
					aria-label={`自定义${label}`}
					data-testid={`component-settings-${componentId}`}
					onClick={(event) => event.stopPropagation()}
					onKeyDown={(event) => event.stopPropagation()}
				>
					<div className="component-settings-head">
						<strong>自定义界面</strong>
						<button
							type="button"
							className="ghost small"
							onClick={() => setOpen(false)}
						>
							完成
						</button>
					</div>
					<label className="prompt-field">
						自定义标题
						<input
							aria-label={`${label}自定义标题`}
							value={prefs.title ?? ""}
							onChange={(event) => update({ title: event.target.value })}
							placeholder="留空则使用默认标题"
						/>
					</label>
					<div className="component-settings-checks">
						{canHide ? (
							<label>
								<input
									type="checkbox"
									aria-label={`隐藏${label}`}
									checked={Boolean(prefs.hidden)}
									onChange={(event) => update({ hidden: event.target.checked })}
								/>
								隐藏此组件（可在「布局」里恢复）
							</label>
						) : null}
						<label>
							<input
								type="checkbox"
								aria-label={`折叠${label}`}
								checked={Boolean(prefs.collapsed)}
								onChange={(event) =>
									update({ collapsed: event.target.checked })
								}
							/>
							折叠内容
						</label>
						<label>
							<input
								type="checkbox"
								aria-label={`紧凑${label}`}
								checked={Boolean(prefs.compact)}
								onChange={(event) => update({ compact: event.target.checked })}
							/>
							紧凑密度
						</label>
					</div>
					<label className="component-color-row">
						<span>强调色</span>
						<input
							type="color"
							aria-label={`${label}强调色`}
							value={prefs.accent || "#6ea8fe"}
							onChange={(event) => update({ accent: event.target.value })}
						/>
						<button
							type="button"
							className="ghost small"
							onClick={() => update({ accent: "" })}
						>
							默认
						</button>
					</label>
					<p className="muted component-layout-hint">
						尺寸与水平位置请在实时布局预览窗口里拖拽调整。
					</p>
					<div className="component-settings-actions">
						<button
							type="button"
							className="ghost small"
							onClick={() => {
								setOpen(false);
								openConfigCategory("layout");
							}}
						>
							打开实时布局 →
						</button>
						{configCategory ? (
							<button
								type="button"
								className="ghost small"
								onClick={() => {
									setOpen(false);
									openConfigCategory(configCategory);
								}}
							>
								详细配置 →
							</button>
						) : null}
						<button
							type="button"
							className="ghost small"
							onClick={() => reset()}
						>
							恢复默认
						</button>
					</div>
				</div>
			) : null}

			{prefs.collapsed ? (
				<div className="component-collapsed-body">
					<span>{title || label}</span>
					<button
						type="button"
						className="ghost small"
						onClick={() => update({ collapsed: false })}
					>
						展开
					</button>
				</div>
			) : (
				<>
					{title ? <div className="component-custom-title">{title}</div> : null}
					{children}
				</>
			)}
		</Tag>
	);
}
