import { type QueryClient, useMutation, useQuery } from "@tanstack/react-query";
import type { Dispatch, SetStateAction } from "react";

import { projectsApi } from "../../shared/api/projects";
import type { Asset, ResourceScope } from "../../shared/api/types";
import type { ResourcePickerItem } from "./ResourcePickerDialog";

type SaveMutation = {
	isPending: boolean;
	error: unknown;
	mutate: (scope: ResourceScope) => void;
};

type RemoveMutation = {
	isPending: boolean;
	error: unknown;
	mutate: (id: string) => void;
};

type EditableResource = {
	id: string;
	builtin?: boolean;
	readonly?: boolean;
} | null;

export function invalidateResourceQueries(
	queryClient: QueryClient,
	keys: readonly unknown[][],
) {
	for (const queryKey of keys) {
		void queryClient.invalidateQueries({ queryKey });
	}
}

export function applySavedScope({
	targetScope,
	scope,
	setScope,
	closeEditor,
	invalidate,
}: {
	targetScope: ResourceScope;
	scope: ResourceScope;
	setScope: Dispatch<SetStateAction<ResourceScope>>;
	closeEditor: () => void;
	invalidate: () => void;
}) {
	if (targetScope === "project" && scope === "global") setScope("project");
	closeEditor();
	invalidate();
}

export function useProjectImages(projectId: string | null) {
	const assets = useQuery({
		queryKey: ["assets", projectId],
		enabled: !!projectId,
		queryFn: () => projectsApi.assets(projectId as string, 100),
	});
	const images = (assets.data?.data ?? []).filter(
		(asset) => asset.kind === "image",
	);
	const imagePickerItems: ResourcePickerItem[] = images.map((asset) => ({
		id: asset.id,
		name: asset.rel_path.split("/").pop() ?? asset.id,
		description: asset.rel_path,
		visual: (
			<img
				className="resource-picker-thumb"
				src={`/api/v1/assets/${encodeURIComponent(asset.id)}/thumb?w=320`}
				alt=""
				loading="lazy"
			/>
		),
	}));
	return { images, imagePickerItems };
}

export function ScopeBadges({
	builtin,
	scope,
}: {
	builtin?: boolean;
	scope?: ResourceScope;
}) {
	return (
		<>
			{builtin ? <span className="badge">内置</span> : null}
			{!builtin && scope ? (
				<span className={scope === "global" ? "badge" : "badge active"}>
					{scope === "global" ? "全局" : "工程"}
				</span>
			) : null}
		</>
	);
}

export function ResourceMessage({
	message,
	editorOpen,
	testId,
}: {
	message: string | null;
	editorOpen: boolean;
	testId?: string;
}) {
	if (!message || editorOpen) return null;
	return (
		<p className="muted styles-message" data-testid={testId}>
			{message}
		</p>
	);
}

export function ResourceEditorFooter({
	actionsClassName,
	editing,
	formName,
	projectId,
	save,
	remove,
	closeEditor,
	message,
	testIdPrefix,
	messageClassName = "muted",
}: {
	actionsClassName: string;
	editing: EditableResource;
	formName: string;
	projectId: string | null;
	save: SaveMutation;
	remove: RemoveMutation;
	closeEditor: () => void;
	message: string | null;
	testIdPrefix: string;
	messageClassName?: string;
}) {
	const canDelete = Boolean(editing && !editing.builtin && !editing.readonly);
	return (
		<>
			<div className={`modal-actions ${actionsClassName}`}>
				<button
					type="button"
					data-testid={`${testIdPrefix}-save-global`}
					onClick={() => save.mutate("global")}
					disabled={!formName.trim() || save.isPending}
				>
					{save.isPending ? "保存中…" : "保存到全局"}
				</button>
				<button
					type="button"
					className="ghost"
					data-testid={`${testIdPrefix}-save-project`}
					onClick={() => save.mutate("project")}
					disabled={!projectId || !formName.trim() || save.isPending}
					title={!projectId ? "先选择一个工程" : undefined}
				>
					{save.isPending ? "保存中…" : "保存到项目"}
				</button>
				{canDelete && editing ? (
					<button
						type="button"
						className="ghost danger-text"
						data-testid={`${testIdPrefix}-delete`}
						onClick={() => remove.mutate(editing.id)}
						disabled={remove.isPending}
					>
						删除
					</button>
				) : null}
				<button
					type="button"
					className="ghost"
					data-testid={`${testIdPrefix}-cancel`}
					onClick={closeEditor}
				>
					取消
				</button>
			</div>
			{save.error instanceof Error ? (
				<p className="form-error">{save.error.message}</p>
			) : null}
			{remove.error instanceof Error ? (
				<p className="form-error">{remove.error.message}</p>
			) : null}
			{message ? <p className={messageClassName}>{message}</p> : null}
		</>
	);
}

export function LabeledInput({
	label,
	value,
	onChange,
}: {
	label: string;
	value: string | undefined;
	onChange: (value: string) => void;
}) {
	return (
		<label className="prompt-field">
			{label}
			<input
				value={value ?? ""}
				onChange={(event) => onChange(event.target.value)}
			/>
		</label>
	);
}

export function LabeledTextarea({
	label,
	value,
	rows = 3,
	onChange,
}: {
	label: string;
	value: string | undefined;
	rows?: number;
	onChange: (value: string) => void;
}) {
	return (
		<label className="prompt-field">
			{label}
			<textarea
				rows={rows}
				value={value ?? ""}
				onChange={(event) => onChange(event.target.value)}
			/>
		</label>
	);
}

export function ScopeToolbar({
	scope,
	setScope,
	projectId,
	newLabel,
	newTestId,
	onNew,
	hintGlobal = "内置 + 自定义全局",
	hintProject = "全局继承 + 当前工程",
	hintEmpty = "先选择一个工程",
}: {
	scope: ResourceScope;
	setScope: Dispatch<SetStateAction<ResourceScope>>;
	projectId: string | null;
	newLabel: string;
	newTestId: string;
	onNew: () => void;
	hintGlobal?: string;
	hintProject?: string;
	hintEmpty?: string;
}) {
	return (
		<div className="config-actions">
			<button
				type="button"
				className={scope === "global" ? "nav-button active" : "nav-button"}
				onClick={() => setScope("global")}
			>
				全局
			</button>
			<button
				type="button"
				className={scope === "project" ? "nav-button active" : "nav-button"}
				onClick={() => setScope("project")}
				disabled={!projectId}
			>
				工程
			</button>
			<button
				type="button"
				className="ghost"
				data-testid={newTestId}
				onClick={onNew}
			>
				{newLabel}
			</button>
			<span className="muted">
				{scope === "global" ? hintGlobal : projectId ? hintProject : hintEmpty}
			</span>
		</div>
	);
}

export function ThumbnailSelectionBox({
	thumbnailId,
	images,
	emptyText,
	clearText,
	disabled,
	onPick,
	onClear,
}: {
	thumbnailId: string | null;
	images: Asset[];
	emptyText: string;
	clearText: string;
	disabled?: boolean;
	onPick: () => void;
	onClear: () => void;
}) {
	const selectedName = thumbnailId
		? (images
				.find((asset) => asset.id === thumbnailId)
				?.rel_path.split("/")
				.pop() ?? "已绑定工程图片")
		: emptyText;
	return (
		<div className="resource-selection-box">
			<div>
				<strong>卡片真实缩略图</strong>
				<span className="muted">{selectedName}</span>
			</div>
			<div className="resource-selection-actions">
				<button
					type="button"
					className="ghost small"
					disabled={disabled}
					onClick={onPick}
				>
					选择缩略图
				</button>
				{thumbnailId ? (
					<button type="button" className="ghost small" onClick={onClear}>
						{clearText}
					</button>
				) : null}
			</div>
		</div>
	);
}

export function ResourceModalHeader({
	name,
	newLabel,
	builtin,
	testIdPrefix,
	closeLabel,
	onClose,
}: {
	name: string | undefined;
	newLabel: string;
	builtin?: boolean;
	testIdPrefix: string;
	closeLabel: string;
	onClose: () => void;
}) {
	return (
		<header className="modal-head">
			<div>
				<b>{name ?? newLabel}</b>
				{builtin ? (
					<span className="badge" data-testid="builtin-copy-badge">
						内置 · 保存为副本
					</span>
				) : null}
			</div>
			<button
				type="button"
				className="ghost small"
				data-testid={`${testIdPrefix}-close-editor`}
				aria-label={closeLabel}
				onClick={onClose}
			>
				×
			</button>
		</header>
	);
}

type DeleteMutationOptions = {
	mutationFn: (id: string) => Promise<unknown>;
	successMessage: string;
	setMessage: (message: string) => void;
	closeEditor: () => void;
	invalidate: () => void;
};

export function useResourceDeleteMutation({
	mutationFn,
	successMessage,
	setMessage,
	closeEditor,
	invalidate,
}: DeleteMutationOptions) {
	return useMutation({
		mutationFn,
		onSuccess: () => {
			setMessage(successMessage);
			closeEditor();
			invalidate();
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "删除失败"),
	});
}

export function completeResourceSave({
	targetScope,
	scope,
	setScope,
	closeEditor,
	invalidate,
	setMessage,
	message,
}: {
	targetScope: ResourceScope;
	scope: ResourceScope;
	setScope: Dispatch<SetStateAction<ResourceScope>>;
	closeEditor: () => void;
	invalidate: () => void;
	setMessage: (message: string) => void;
	message: string;
}) {
	setMessage(message);
	applySavedScope({
		targetScope,
		scope,
		setScope,
		closeEditor,
		invalidate,
	});
}

export function handleResourceMutationError(
	error: unknown,
	setMessage: (message: string) => void,
	fallback = "保存失败",
) {
	setMessage(error instanceof Error ? error.message : fallback);
}
