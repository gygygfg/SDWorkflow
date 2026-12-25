import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef, useState } from "react";

import {
	charactersApi,
	charactersQueryKey,
} from "../../shared/api/characters";
import type {
	CharacterCard,
	CharacterInput,
	ResourceScope,
} from "../../shared/api/types";
import { useModalEscape } from "../../shared/useModalEscape";
import { useResourceScope } from "../../shared/useResourceScope";
import { ResourcePickerDialog } from "../resources/ResourcePickerDialog";
import {
	completeResourceSave,
	handleResourceMutationError,
	invalidateResourceQueries,
	ResourceEditorFooter,
	ResourceMessage,
	ResourceModalHeader,
	ScopeBadges,
	ScopeToolbar,
	ThumbnailSelectionBox,
	useProjectImages,
	useResourceDeleteMutation,
} from "../resources/resourceShared";

type CharacterForm = {
	name: string;
	appearance: string;
	wardrobe: string;
	consistency: string;
	negative: string;
	ref_asset_ids: string[];
	turnaround_asset_ids: string[];
	thumbnail_asset_id: string | null;
};

const EMPTY: CharacterForm = {
	name: "",
	appearance: "",
	wardrobe: "",
	consistency: "",
	negative: "",
	ref_asset_ids: [],
	turnaround_asset_ids: ["", "", ""],
	thumbnail_asset_id: null,
};

const TURNAROUND_LABELS = ["正面", "侧面", "背面"] as const;

function toForm(card: CharacterCard): CharacterForm {
	const turnaround = [0, 1, 2].map(
		(index) => card.turnaround_asset_ids?.[index] ?? "",
	);
	return {
		name: card.name,
		appearance: card.appearance ?? "",
		wardrobe: card.wardrobe ?? "",
		consistency: card.consistency ?? "",
		negative: card.negative ?? "",
		ref_asset_ids: card.ref_asset_ids ?? [],
		turnaround_asset_ids: turnaround,
		thumbnail_asset_id: card.thumbnail_asset_id ?? null,
	};
}

function characterThumbnailId(card: CharacterCard): string | null {
	return (
		card.thumbnail_asset_id ??
		card.turnaround_asset_ids?.find(Boolean) ??
		card.ref_asset_ids?.[0] ??
		null
	);
}

export function CharacterThumb({
	card,
	className,
}: {
	card: CharacterCard;
	className?: string;
}) {
	const assetId = characterThumbnailId(card);
	const source = assetId
		? `/api/v1/assets/${encodeURIComponent(assetId)}/thumb?w=320`
		: card.has_thumbnail
			? charactersApi.thumbnailUrl(card.id)
			: null;
	const classes = ["character-thumb", className].filter(Boolean).join(" ");
	if (!source) {
		return (
			<span className={`${classes} character-thumb-empty`}>暂无真实图</span>
		);
	}
	return (
		<img
			className={classes}
			src={source}
			alt={`${card.name} 角色缩略图`}
			loading="lazy"
		/>
	);
}

export function CharacterPanel({ projectId }: { projectId: string | null }) {
	const queryClient = useQueryClient();
	const [scope, setScope] = useResourceScope(projectId);
	const [message, setMessage] = useState<string | null>(null);
	const [editorOpen, setEditorOpen] = useState(false);
	const [editing, setEditing] = useState<CharacterCard | null>(null);
	const [form, setForm] = useState<CharacterForm>({ ...EMPTY });
	const [assetPicker, setAssetPicker] = useState<
		| { mode: "thumbnail" }
		| { mode: "turnaround"; index: number }
		| { mode: "refs" }
		| null
	>(null);

	const cards = useQuery({
		queryKey: charactersQueryKey(
			scope === "project" ? projectId : null,
			scope,
		),
		enabled: scope === "global" || !!projectId,
		queryFn: () =>
			charactersApi.listLibrary({
				scope,
				project_id: scope === "project" ? (projectId as string) : undefined,
			}),
	});

	const previousProject = useRef(projectId);
	useEffect(() => {
		if (previousProject.current === projectId) return;
		previousProject.current = projectId;
		setEditing(null);
		setForm({ ...EMPTY, turnaround_asset_ids: ["", "", ""] });
		setMessage(null);
		setEditorOpen(false);
		setAssetPicker(null);
	}, [projectId]);

	const closeEditor = useCallback(() => {
		setEditorOpen(false);
		setEditing(null);
		setForm({ ...EMPTY, turnaround_asset_ids: ["", "", ""] });
		setAssetPicker(null);
	}, []);

	useModalEscape(editorOpen, closeEditor);

	const invalidate = () =>
		invalidateResourceQueries(queryClient, [
			["characters"],
			["assets", projectId],
			["jobs"],
		]);

	const save = useMutation({
		mutationFn: (targetScope: ResourceScope) => {
			if (targetScope === "project" && !projectId) {
				throw new Error("先选择一个工程");
			}
			const bindAssets = targetScope === "project";
			const turnaround = Array.from(
				new Set(form.turnaround_asset_ids.filter(Boolean)),
			).slice(0, 3);
			const input: CharacterInput = {
				name: form.name,
				appearance: form.appearance,
				wardrobe: form.wardrobe,
				consistency: form.consistency,
				negative: form.negative,
				ref_asset_ids: bindAssets ? form.ref_asset_ids : [],
				turnaround_asset_ids: bindAssets ? turnaround : [],
				thumbnail_asset_id: bindAssets ? form.thumbnail_asset_id : null,
			};
			if (
				editing &&
				!editing.builtin &&
				!editing.readonly &&
				editing.scope === targetScope
			) {
				return charactersApi.update(editing.id, input);
			}
			return charactersApi.createLibrary({
				scope: targetScope,
				project_id: targetScope === "project" ? projectId : null,
				card: input,
			});
		},
		onSuccess: (_result, targetScope) => {
			const redrawRequested = Boolean(
				editing &&
					!editing.builtin &&
					!editing.readonly &&
					editing.scope === targetScope &&
					(characterThumbnailId(editing) || editing.has_thumbnail),
			);
			completeResourceSave({
				targetScope,
				scope,
				setScope,
				closeEditor,
				invalidate,
				setMessage,
				message: `${targetScope === "global" ? "已保存到全局角色卡" : "已保存到工程角色卡"}${redrawRequested ? "；已自动请求重绘缩略图" : ""}`,
			});
		},
		onError: (error) => handleResourceMutationError(error, setMessage),
	});

	const remove = useResourceDeleteMutation({
		mutationFn: (id: string) => charactersApi.remove(id),
		successMessage: "已删除角色卡",
		setMessage,
		closeEditor,
		invalidate,
	});

	const setTurnaround = (index: number, assetId: string) => {
		setForm((current) => {
			const slots = [0, 1, 2].map(
				(slot) => current.turnaround_asset_ids[slot] ?? "",
			);
			if (assetId) {
				for (let slot = 0; slot < slots.length; slot += 1) {
					if (slot !== index && slots[slot] === assetId) slots[slot] = "";
				}
			}
			slots[index] = assetId;
			return { ...current, turnaround_asset_ids: slots };
		});
	};

	const edit = (card: CharacterCard) => {
		setEditing(card);
		setForm(toForm(card));
		setMessage(null);
		setEditorOpen(true);
	};

	const newCard = () => {
		setEditing(null);
		setForm({ ...EMPTY, turnaround_asset_ids: ["", "", ""] });
		setMessage(null);
		setEditorOpen(true);
	};

	const { images, imagePickerItems } = useProjectImages(projectId);
	const rows = cards.data?.data ?? [];
	const selectedTurnaround = form.turnaround_asset_ids;

	return (
		<section className="panel character-panel">
			<div className="section-title">
				角色卡
				<span>{rows.length}</span>
			</div>
			<p className="muted">
				角色卡可绑定当前工程的人物设定、三视图和真实缩略图；全局角色卡可被所有工程继承。
			</p>
			<ScopeToolbar
				scope={scope}
				setScope={setScope}
				projectId={projectId}
				newLabel="新建角色卡"
				newTestId="character-new"
				onNew={newCard}
				hintGlobal="内置与自定义全局角色"
			/>

			<ul className="character-list character-card-grid">
				{rows.map((card) => (
					<li key={card.id} className="character-card">
						<button
							type="button"
							className="character-card-main"
							title={card.appearance || card.name}
							onClick={() => edit(card)}
						>
							<CharacterThumb card={card} />
							<span className="character-card-copy">
								<strong>{card.name}</strong>
								<span className="character-card-badges">
									<ScopeBadges builtin={card.builtin} scope={card.scope} />
									{(card.turnaround_asset_ids?.length ?? 0) > 0 ? (
										<span className="badge active">
											{card.turnaround_asset_ids.length} 张三视图
										</span>
									) : null}
								</span>
								<span className="muted character-card-summary">
									{card.appearance || "未填写人物设定"}
								</span>
							</span>
						</button>
						<div className="character-actions">
							<button
								type="button"
								className="ghost small"
								onClick={() => edit(card)}
							>
								编辑
							</button>
							{!card.readonly ? (
								<button
									type="button"
									className="ghost small danger-text"
									onClick={() => remove.mutate(card.id)}
									disabled={remove.isPending}
								>
									删除
								</button>
							) : null}
						</div>
					</li>
				))}
				{cards.data && rows.length === 0 ? (
					<li className="muted character-empty">还没有角色卡</li>
				) : null}
			</ul>

			<ResourceMessage
				message={message}
				editorOpen={editorOpen}
				testId="character-message"
			/>

			{editorOpen ? (
				<div
					className="modal-backdrop"
					role="none"
					onClick={closeEditor}
					onKeyDown={(event) => {
						if (event.key === "Escape") closeEditor();
					}}
				>
					<section
						className="generate-modal character-edit-modal"
						role="dialog"
						aria-modal="true"
						aria-label="编辑角色卡"
						onClick={(event) => event.stopPropagation()}
						onKeyDown={(event) => event.stopPropagation()}
					>
						<ResourceModalHeader
							name={editing?.name}
							newLabel="新建角色卡"
							builtin={editing?.builtin}
							testIdPrefix="character"
							closeLabel="关闭角色卡编辑"
							onClose={closeEditor}
						/>
						<div className="modal-body character-edit-body">
							{editing?.builtin ? (
								<p className="muted">
									内置角色卡不可原地修改；填写后选择保存到全局或项目会创建自定义副本。
								</p>
							) : null}
							<div className="prompt-grid">
								<label className="prompt-field">
									角色名
									<input
										aria-label="角色名"
										value={form.name}
										onChange={(event) =>
											setForm({ ...form, name: event.target.value })
										}
									/>
								</label>
								<label className="prompt-field">
									服装
									<input
										aria-label="角色服装"
										value={form.wardrobe}
										onChange={(event) =>
											setForm({ ...form, wardrobe: event.target.value })
										}
									/>
								</label>
							</div>
							<label className="prompt-field">
								外貌
								<textarea
									aria-label="角色外貌"
									rows={2}
									value={form.appearance}
									onChange={(event) =>
										setForm({ ...form, appearance: event.target.value })
									}
								/>
							</label>
							<label className="prompt-field">
								一致性约束
								<textarea
									aria-label="一致性约束"
									rows={2}
									value={form.consistency}
									onChange={(event) =>
										setForm({ ...form, consistency: event.target.value })
									}
								/>
							</label>
							<label className="prompt-field">
								负面提示
								<input
									aria-label="角色负面提示"
									value={form.negative}
									onChange={(event) =>
										setForm({ ...form, negative: event.target.value })
									}
								/>
							</label>

							{projectId ? (
								<>
									<div className="character-refs">
										<div className="creative-label-row">
											<strong>人物设定三视图</strong>
											<span className="muted">
												正面 / 侧面 / 背面，仅保存为工程角色时绑定
											</span>
										</div>
										<div className="character-turnaround-grid">
											{TURNAROUND_LABELS.map((label, index) => (
												<div
													key={label}
													className="resource-selection-box compact"
												>
													<strong>{label}</strong>
													<span className="muted">
														{selectedTurnaround[index]
															? (images
																	.find(
																		(asset) =>
																			asset.id === selectedTurnaround[index],
																	)
																	?.rel_path.split("/")
																	.pop() ?? selectedTurnaround[index])
															: "未绑定"}
													</span>
													<div className="resource-selection-actions">
														<button
															type="button"
															className="ghost small"
															onClick={() =>
																setAssetPicker({ mode: "turnaround", index })
															}
														>
															选择{label}
														</button>
														{selectedTurnaround[index] ? (
															<button
																type="button"
																className="ghost small"
																onClick={() => setTurnaround(index, "")}
															>
																清除
															</button>
														) : null}
													</div>
												</div>
											))}
										</div>
										<div className="character-turnaround-preview">
											{TURNAROUND_LABELS.map((label, index) => {
												const assetId = selectedTurnaround[index];
												return assetId ? (
													<figure key={label}>
														<img
															src={`/api/v1/assets/${encodeURIComponent(assetId)}/thumb?w=320`}
															alt={`${form.name || "角色"} ${label}三视图`}
														/>
														<figcaption>{label}</figcaption>
													</figure>
												) : null;
											})}
										</div>
									</div>

									<ThumbnailSelectionBox
										thumbnailId={form.thumbnail_asset_id}
										images={images}
										emptyText="自动使用第一张三视图 / 参考图"
										clearText="自动选择"
										onPick={() => setAssetPicker({ mode: "thumbnail" })}
										onClear={() =>
											setForm({
												...form,
												thumbnail_asset_id: null,
											})
										}
									/>
									{form.thumbnail_asset_id ? (
										<img
											className="character-thumbnail-preview"
											src={`/api/v1/assets/${encodeURIComponent(form.thumbnail_asset_id)}/thumb?w=480`}
											alt="已绑定角色缩略图"
										/>
									) : editing?.has_thumbnail ? (
										<img
											className="character-thumbnail-preview"
											src={charactersApi.thumbnailUrl(editing.id)}
											alt={`${editing.name} 内置角色缩略图`}
										/>
									) : null}

									<div className="character-refs">
										<div className="creative-label-row">
											<strong>参考素材</strong>
											<span className="muted">
												最多 8 张，已选 {form.ref_asset_ids.length} 张
											</span>
										</div>
										<div className="resource-selection-actions">
											<button
												type="button"
												className="ghost small"
												onClick={() => setAssetPicker({ mode: "refs" })}
											>
												选择参考素材
											</button>
											{form.ref_asset_ids.length > 0 ? (
												<button
													type="button"
													className="ghost small"
													onClick={() =>
														setForm({ ...form, ref_asset_ids: [] })
													}
												>
													清空
												</button>
											) : null}
										</div>
										<div className="character-ref-grid">
											{images
												.filter((asset) =>
													form.ref_asset_ids.includes(asset.id),
												)
												.map((asset) => (
													<div
														key={asset.id}
														className="character-ref-option active"
													>
														<img
															src={`/api/v1/assets/${encodeURIComponent(asset.id)}/thumb?w=160`}
															alt=""
															loading="lazy"
														/>
														<span>{asset.rel_path.split("/").pop()}</span>
													</div>
												))}
										</div>
									</div>
								</>
							) : (
								<p className="muted">
									先选择工程后，才能绑定三视图、参考图和真实缩略图。
								</p>
							)}

							<ResourceEditorFooter
								actionsClassName="character-edit-actions"
								editing={editing}
								formName={form.name}
								projectId={projectId}
								save={save}
								remove={remove}
								closeEditor={closeEditor}
								message={message}
								testIdPrefix="character"
							/>
						</div>
					</section>
				</div>
			) : null}
			<ResourcePickerDialog
				open={assetPicker != null}
				title={
					assetPicker?.mode === "turnaround"
						? `选择${TURNAROUND_LABELS[assetPicker.index]}三视图`
						: assetPicker?.mode === "refs"
							? "选择参考素材"
							: "选择角色卡缩略图"
				}
				items={imagePickerItems.map((item) => ({
					...item,
					disabled:
						assetPicker?.mode === "turnaround" &&
						selectedTurnaround.some(
							(value, slot) => slot !== assetPicker.index && value === item.id,
						),
				}))}
				selectedIds={
					assetPicker?.mode === "thumbnail"
						? form.thumbnail_asset_id
							? [form.thumbnail_asset_id]
							: []
						: assetPicker?.mode === "turnaround"
							? selectedTurnaround[assetPicker.index]
								? [selectedTurnaround[assetPicker.index]]
								: []
							: form.ref_asset_ids
				}
				multiple={assetPicker?.mode === "refs"}
				maxSelection={assetPicker?.mode === "refs" ? 8 : undefined}
				emptyText="先导入真实的图片素材"
				onClose={() => setAssetPicker(null)}
				onConfirm={(ids) => {
					if (assetPicker?.mode === "thumbnail") {
						setForm({ ...form, thumbnail_asset_id: ids[0] ?? null });
					} else if (assetPicker?.mode === "turnaround") {
						setTurnaround(assetPicker.index, ids[0] ?? "");
					} else if (assetPicker?.mode === "refs") {
						setForm({ ...form, ref_asset_ids: ids.slice(0, 8) });
					}
					setAssetPicker(null);
				}}
			/>
		</section>
	);
}
