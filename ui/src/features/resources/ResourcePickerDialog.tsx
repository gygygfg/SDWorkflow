import { type ReactNode, useEffect, useMemo, useState } from "react";
import { useModalEscape } from "../../shared/useModalEscape";

export type ResourcePickerItem = {
	id: string;
	name: string;
	description?: string;
	meta?: string;
	visual?: ReactNode;
	disabled?: boolean;
};

type Props = {
	open: boolean;
	title: string;
	items: ResourcePickerItem[];
	selectedIds: string[];
	multiple?: boolean;
	maxSelection?: number;
	allowClear?: boolean;
	searchPlaceholder?: string;
	emptyText?: string;
	onClose: () => void;
	onConfirm: (ids: string[]) => void;
	onUse?: (id: string) => void;
};

/** 风格卡、角色卡与工程图片共用的选择弹窗；选择动作只在这个弹窗内完成。 */
export function ResourcePickerDialog({
	open,
	title,
	items,
	selectedIds,
	multiple = false,
	maxSelection,
	allowClear = true,
	searchPlaceholder = "搜索名称或说明",
	emptyText = "没有可选择的条目",
	onClose,
	onConfirm,
	onUse,
}: Props) {
	const [query, setQuery] = useState("");
	const [draft, setDraft] = useState<string[]>(selectedIds);
	const selectedKey = selectedIds.join("\u0000");

	useEffect(() => {
		if (!open) return;
		setQuery("");
		setDraft(selectedKey ? selectedKey.split("\u0000") : []);
	}, [open, selectedKey]);

	useModalEscape(open, onClose);

	const visible = useMemo(() => {
		const needle = query.trim().toLowerCase();
		if (!needle) return items;
		return items.filter((item) =>
			`${item.name} ${item.description ?? ""} ${item.meta ?? ""}`
				.toLowerCase()
				.includes(needle),
		);
	}, [items, query]);

	if (!open) return null;

	const toggle = (item: ResourcePickerItem) => {
		if (item.disabled) return;
		setDraft((current) => {
			if (!multiple) return [item.id];
			if (
				!current.includes(item.id) &&
				maxSelection != null &&
				current.length >= maxSelection
			) {
				return current;
			}
			return current.includes(item.id)
				? current.filter((id) => id !== item.id)
				: [...current, item.id];
		});
	};

	const confirm = () => {
		const known = new Set(items.map((item) => item.id));
		const chosen = draft.filter((id) => known.has(id));
		onConfirm(chosen);
	};

	return (
		<div
			className="modal-backdrop resource-picker-backdrop"
			role="none"
			onClick={onClose}
			onKeyDown={(event) => {
				if (event.key === "Escape") onClose();
			}}
		>
			<section
				className="generate-modal resource-picker-dialog"
				role="dialog"
				aria-modal="true"
				aria-label={title}
				data-testid="resource-picker-dialog"
				onClick={(event) => event.stopPropagation()}
				onKeyDown={(event) => event.stopPropagation()}
			>
				<header className="modal-head">
					<div>
						<b>{title}</b>
						<span className="muted">
							{multiple
								? `可多选 · 已选 ${draft.length}`
								: draft.length
									? "已选 1 项"
									: "未选择"}
						</span>
					</div>
					<button
						type="button"
						className="ghost small"
						aria-label={`关闭${title}`}
						onClick={onClose}
					>
						×
					</button>
				</header>
				<div className="resource-picker-search">
					<input
						value={query}
						onChange={(event) => setQuery(event.target.value)}
						placeholder={searchPlaceholder}
						aria-label={`搜索${title}`}
					/>
				</div>
				<div className="resource-picker-grid">
					{visible.map((item) => {
						const active = draft.includes(item.id);
						return (
							<div
								key={item.id}
								className={`resource-picker-card${active ? " active" : ""}`}
							>
								<button
									type="button"
									className="resource-picker-card-main"
									aria-label={item.name}
									aria-pressed={active}
									disabled={item.disabled}
									onClick={() => toggle(item)}
								>
									<span className="resource-picker-visual">{item.visual}</span>
									<span className="resource-picker-copy">
										<strong>{item.name}</strong>
										{item.description ? (
											<small>{item.description}</small>
										) : null}
										{item.meta ? <em>{item.meta}</em> : null}
									</span>
									<span className="resource-picker-check" aria-hidden="true">
										{active ? "✓" : ""}
									</span>
								</button>
								{onUse ? (
									<button
										type="button"
										className="primary resource-picker-use"
										data-testid={`resource-picker-use-${item.id}`}
										aria-label={`使用 ${item.name}`}
										disabled={item.disabled}
										onClick={() => onUse(item.id)}
									>
										使用
									</button>
								) : null}
							</div>
						);
					})}
					{visible.length === 0 ? <p className="muted">{emptyText}</p> : null}
				</div>
				<footer className="modal-actions resource-picker-actions">
					{allowClear ? (
						<button
							type="button"
							className="ghost"
							onClick={() => {
								onConfirm([]);
							}}
						>
							清空选择
						</button>
					) : null}
					<span className="resource-picker-spacer" />
					<button type="button" className="ghost" onClick={onClose}>
						取消
					</button>
					<button
						type="button"
						className="primary"
						data-testid="resource-picker-confirm"
						onClick={confirm}
					>
						确定选择
					</button>
				</footer>
			</section>
		</div>
	);
}
