import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { configApi } from "../../shared/api/config";
import { stylesApi, stylesQueryKey } from "../../shared/api/styles";
import type {
	ProviderCatalogItem,
	ResourceScope,
	StyleCard,
	StyleCardInput,
} from "../../shared/api/types";
import { useModalEscape } from "../../shared/useModalEscape";
import { useResourceScope } from "../../shared/useResourceScope";
import { ResourcePickerDialog } from "../resources/ResourcePickerDialog";
import {
	applySavedScope,
	invalidateResourceQueries,
	LabeledInput,
	LabeledTextarea,
	ResourceEditorFooter,
	ResourceMessage,
	ScopeBadges,
	ScopeToolbar,
	ThumbnailSelectionBox,
	useProjectImages,
} from "../resources/resourceShared";
import { isPortraitStyle, StyleThumb } from "./StyleThumb";
import {
	canonicalStyleFamily,
	defaultImageModelOrder,
	defaultVideoModelOrder,
	STYLE_FAMILIES,
	type StyleFamilyCode,
	styleFamilyLabel,
} from "./styleFamilies";

const EMPTY_PALETTE = {
	bg: "#0B1320",
	ink: "#F5F5F5",
	accent: "#6EA8FE",
	extra: [] as string[],
	grade: [] as string[],
};

const EMPTY: StyleCardInput = {
	name: "",
	en: "",
	family: "graphic",
	tags: [],
	summary: "",
	image_prompt: "",
	video_prompt: "",
	negative: "",
	use_for: [],
	aspect: [],
	checks: [],
	texture: "",
	text_policy: "",
	palette: EMPTY_PALETTE,
	fonts: { title: "", body: "", mono: "" },
	motion: { bpm: 0, cut_frames: 0, easing: "", camera: "", transition: "" },
	thumbnail_asset_id: null,
	image_model_order: defaultImageModelOrder("graphic"),
	video_model_order: defaultVideoModelOrder("graphic"),
};

function parseList(value: string): string[] {
	return value
		.split(/[,，\n]/)
		.map((item) => item.trim())
		.filter(Boolean);
}

function toInput(card: StyleCard): StyleCardInput {
	const family = canonicalStyleFamily(card.family) ?? card.family;
	return {
		id: card.id,
		name: card.name,
		en: card.en,
		family,
		tags: card.tags,
		summary: card.summary,
		use_for: card.use_for,
		aspect: card.aspect,
		checks: card.checks,
		image_prompt: card.image_prompt,
		video_prompt: card.video_prompt,
		negative: card.negative,
		texture: card.texture,
		text_policy: card.text_policy,
		palette: card.palette,
		fonts: card.fonts,
		motion: card.motion,
		thumbnail_asset_id: card.thumbnail_asset_id ?? null,
		image_model_order: card.image_model_order?.length
			? card.image_model_order
			: defaultImageModelOrder(family),
		video_model_order: card.video_model_order?.length
			? card.video_model_order
			: defaultVideoModelOrder(family),
	};
}

type ModelOption = {
	value: string;
	label: string;
};

function buildModelOptions(
	providers: ProviderCatalogItem[],
	kind: "image" | "video",
): ModelOption[] {
	const seen = new Set<string>();
	const options: ModelOption[] = [];
	for (const provider of providers) {
		for (const model of provider.models) {
			if (
				model.model_type !== kind ||
				model.needs_review ||
				model.available === false
			)
				continue;
			const value = `${provider.id}:${model.id}`;
			if (seen.has(value)) continue;
			seen.add(value);
			const note =
				provider.default_models.find((item) => item.id === model.id)?.note ??
				model.reason;
			options.push({
				value,
				label: `${provider.name} · ${model.id}${
					model.available === true ? " · 实测可用" : ""
				}${note ? ` · ${note}` : ""}`,
			});
		}
	}
	return options;
}

function sameOrder(left: string[], right: string[]): boolean {
	return (
		left.length === right.length &&
		left.every((value, index) => value === right[index])
	);
}

function ModelOrderEditor({
	testId,
	title,
	values,
	options,
	defaults,
	onChange,
}: {
	testId: string;
	title: string;
	values: string[];
	options: ModelOption[];
	defaults: string[];
	onChange: (next: string[]) => void;
}) {
	const [candidate, setCandidate] = useState("");
	const selected = new Set(values);
	const available = options.filter((option) => !selected.has(option.value));
	const optionMap = new Map(
		options.map((option) => [option.value, option.label]),
	);
	for (const value of values) {
		if (!optionMap.has(value)) optionMap.set(value, value);
	}
	const selectedForAdd = available.some((option) => option.value === candidate)
		? candidate
		: (available[0]?.value ?? "");

	const move = (from: number, to: number) => {
		if (to < 0 || to >= values.length) return;
		const next = [...values];
		const [item] = next.splice(from, 1);
		next.splice(to, 0, item);
		onChange(next);
	};

	return (
		<section className="model-order-editor" data-testid={testId}>
			<div className="model-order-head">
				<b>{title}</b>
				<button
					type="button"
					className="ghost small"
					onClick={() => onChange([...defaults])}
				>
					家族默认
				</button>
			</div>
			<div className="model-order-add">
				<select
					value={selectedForAdd}
					onChange={(event) => setCandidate(event.target.value)}
					disabled={available.length === 0}
					aria-label={`${title}可选模型`}
				>
					{available.length === 0 ? (
						<option value="">已选完</option>
					) : (
						available.map((option) => (
							<option key={option.value} value={option.value}>
								{option.label}
							</option>
						))
					)}
				</select>
				<button
					type="button"
					className="nav-button"
					disabled={!selectedForAdd}
					onClick={() => {
						if (selectedForAdd) onChange([...values, selectedForAdd]);
					}}
				>
					添加
				</button>
			</div>
			<ol className="model-order-list">
				{values.map((value, index) => (
					<li key={value}>
						<span className="model-order-index">{index + 1}</span>
						<span className="model-order-name" title={value}>
							{optionMap.get(value) ?? value}
						</span>
						<button
							type="button"
							className="icon-button"
							title="上移"
							aria-label={`上移 ${optionMap.get(value) ?? value}`}
							disabled={index === 0}
							onClick={() => move(index, index - 1)}
						>
							↑
						</button>
						<button
							type="button"
							className="icon-button"
							title="下移"
							aria-label={`下移 ${optionMap.get(value) ?? value}`}
							disabled={index === values.length - 1}
							onClick={() => move(index, index + 1)}
						>
							↓
						</button>
						<button
							type="button"
							className="icon-button danger"
							title="移除"
							aria-label={`移除 ${optionMap.get(value) ?? value}`}
							onClick={() =>
								onChange(values.filter((_, item) => item !== index))
							}
						>
							×
						</button>
					</li>
				))}
			</ol>
			{values.length === 0 ? <p className="muted">暂无模型</p> : null}
		</section>
	);
}

export function StyleCardsPanel({ projectId }: { projectId: string | null }) {
	const queryClient = useQueryClient();
	const [scope, setScope] = useResourceScope(projectId);
	const [editing, setEditing] = useState<StyleCard | null>(null);
	const [form, setForm] = useState<StyleCardInput>({ ...EMPTY });
	const [message, setMessage] = useState<string | null>(null);
	const [editorOpen, setEditorOpen] = useState(false);
	const [thumbnailPickerOpen, setThumbnailPickerOpen] = useState(false);
	const [familyFilter, setFamilyFilter] = useState<"all" | StyleFamilyCode>(
		"all",
	);
	const [openFamilies, setOpenFamilies] = useState<Set<StyleFamilyCode>>(
		() => new Set(STYLE_FAMILIES.map((family) => family.code)),
	);

	useEffect(() => {
		void projectId;
		setEditing(null);
		setForm({ ...EMPTY });
		setMessage(null);
		setEditorOpen(false);
		setThumbnailPickerOpen(false);
		setFamilyFilter("all");
		setOpenFamilies(new Set(STYLE_FAMILIES.map((family) => family.code)));
	}, [projectId]);

	const list = useQuery({
		queryKey: stylesQueryKey(
			scope === "project" ? projectId : null,
			scope,
		),
		enabled: scope === "global" || !!projectId,
		queryFn: () =>
			stylesApi.list(scope === "project" ? projectId : null, scope),
	});

	const rows = list.data?.data ?? [];
	const familyGroups = STYLE_FAMILIES.map((family) => ({
		family,
		cards: rows
			.filter((card) => canonicalStyleFamily(card.family) === family.code)
			.sort((left, right) => Number(Boolean(right.hot)) - Number(Boolean(left.hot))),
	})).filter(
		(group) =>
			group.cards.length > 0 &&
			(familyFilter === "all" || group.family.code === familyFilter),
	);
	const providerCatalog = useQuery({
		queryKey: ["provider-catalog"],
		queryFn: async () => (await configApi.providerCatalog()).data,
		staleTime: 5 * 60_000,
	});
	const providers = providerCatalog.data?.providers ?? [];
	const imageModelOptions = buildModelOptions(providers, "image");
	const videoModelOptions = buildModelOptions(providers, "video");
	const { images, imagePickerItems } = useProjectImages(projectId);

	const invalidate = () =>
		invalidateResourceQueries(queryClient, [["styles"], ["jobs"]]);

	const save = useMutation({
		mutationFn: (targetScope: ResourceScope) => {
			if (targetScope === "project" && !projectId) {
				throw new Error("先选择一个工程");
			}
			const card = {
				...form,
				tags: [],
				thumbnail_asset_id:
					targetScope === "project" ? (form.thumbnail_asset_id ?? null) : null,
			};
			if (
				editing &&
				!editing.builtin &&
				!editing.readonly &&
				editing.scope === targetScope
			) {
				return stylesApi.update(editing.id, card);
			}
			return stylesApi.create({
				scope: targetScope,
				project_id: targetScope === "project" ? projectId : null,
				card: { ...card, id: undefined },
			});
		},
		onSuccess: (result, targetScope) => {
			const redrawRequested = Boolean(
				editing &&
					!editing.builtin &&
					!editing.readonly &&
					editing.scope === targetScope &&
					(editing.has_frame || editing.thumbnail_asset_id),
			);
			setEditing(result.data);
			setForm(toInput(result.data));
			setMessage(
				targetScope === "global"
					? `已保存到全局风格卡${redrawRequested ? "；已自动请求重绘缩略图" : ""}`
					: `已保存到工程风格卡${redrawRequested ? "；已自动请求重绘缩略图" : ""}`,
			);
			applySavedScope({
				targetScope,
				scope,
				setScope,
				closeEditor: () => setEditorOpen(false),
				invalidate,
			});
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "保存失败"),
	});

	const remove = useMutation({
		mutationFn: (id: string) => stylesApi.remove(id),
		onSuccess: () => {
			setEditing(null);
			setForm({ ...EMPTY });
			setMessage("已删除风格卡");
			setEditorOpen(false);
			invalidate();
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "删除失败"),
	});

	const pick = (card: StyleCard) => {
		setEditing(card);
		setForm(toInput(card));
		setMessage(null);
		setEditorOpen(true);
	};

	const newCard = () => {
		setEditing(null);
		setForm({ ...EMPTY });
		setMessage(null);
		setEditorOpen(true);
	};

	const closeEditor = () => {
		setEditorOpen(false);
		setEditing(null);
		setForm({ ...EMPTY });
		setMessage(null);
		setThumbnailPickerOpen(false);
	};
	const toggleFamily = (family: StyleFamilyCode) => {
		setOpenFamilies((current) => {
			const next = new Set(current);
			if (next.has(family)) next.delete(family);
			else next.add(family);
			return next;
		});
	};
	const selectFamily = (family: "all" | StyleFamilyCode) => {
		setFamilyFilter(family);
		if (family !== "all") {
			setOpenFamilies((current) => new Set(current).add(family));
		}
	};
	useModalEscape(editorOpen, closeEditor);

	return (
		<main className="main styles-panel">
			<header className="project-header">
				<div>
					<h1>风格卡</h1>
					<p className="muted">
						内置与全局风格卡会自动出现在工程中；编辑内置项后保存会创建自定义副本。
					</p>
				</div>
				<span className="badge">{rows.length} 张</span>
			</header>

			<section className="panel">
				<ScopeToolbar
					scope={scope}
					setScope={setScope}
					projectId={projectId}
					newLabel="新建风格卡"
					newTestId="style-new"
					onNew={newCard}
				/>
				<div
					className="style-family-filter"
					role="toolbar"
					aria-label="按风格家族筛选"
				>
					<button
						type="button"
						className={
							familyFilter === "all" ? "chip-button active" : "chip-button"
						}
						onClick={() => selectFamily("all")}
					>
						全部
					</button>
					{STYLE_FAMILIES.map((family) => (
						<button
							key={family.code}
							type="button"
							className={
								familyFilter === family.code
									? "chip-button active"
									: "chip-button"
							}
							onClick={() => selectFamily(family.code)}
						>
							{family.label}
						</button>
					))}
					<button
						type="button"
						className="chip-button"
						onClick={() =>
							setOpenFamilies(new Set(STYLE_FAMILIES.map((item) => item.code)))
						}
					>
						全部展开
					</button>
					<button
						type="button"
						className="chip-button"
						onClick={() => setOpenFamilies(new Set())}
					>
						全部折叠
					</button>
				</div>
				<div className="style-family-groups">
					{familyGroups.map(({ family, cards }) => {
						const open =
							familyFilter === family.code || openFamilies.has(family.code);
						const hotCount = cards.filter((card) => card.hot).length;
						return (
							<section className="style-family-group" key={family.code}>
								<button
									type="button"
									className="style-family-toggle"
									aria-expanded={open}
									onClick={() => toggleFamily(family.code)}
								>
									<span>
										{open ? "▾" : "▸"} {family.label} · {cards.length} 张
									</span>
									{hotCount > 0 ? (
										<span className="badge">★ {hotCount} 爆款</span>
									) : null}
								</button>
								{open ? (
									<ul className="style-card-grid">
										{cards.map((card) => {
											const active = card.id === editing?.id;
											return (
												<li
													key={card.id}
													className={
														active ? "style-library-card on" : "style-library-card"
													}
												>
													<button
														type="button"
														className="style-library-card-main"
														aria-label={card.hot ? `★ ${card.name}` : card.name}
														title={card.summary || card.name}
														onClick={() => pick(card)}
													>
														<StyleThumb
															card={card}
															className="style-library-thumb"
															alt={`${card.name} 风格缩略图`}
														/>
														<span className="style-library-name">
															{card.hot ? `★ ${card.name}` : card.name}
														</span>
														{card.summary ? (
															<span className="style-library-summary">
																{card.summary}
															</span>
														) : null}
													</button>
													<div className="style-library-meta">
														<span className="badge">
															{styleFamilyLabel(card.family)}
														</span>
														{card.hot ? (
															<span className="badge active">爆款</span>
														) : null}
														<ScopeBadges
															builtin={card.builtin}
															scope={card.scope}
														/>
														{card.has_frame ? (
															<span className="badge active">真实参考图</span>
														) : null}
													</div>
												</li>
											);
										})}
									</ul>
								) : null}
							</section>
						);
					})}
				</div>
				{rows.length === 0 ? (
					<p className="muted">
						{scope === "project" && !projectId
							? "先选择一个工程。"
							: "还没有风格卡。"}
					</p>
				) : familyGroups.length === 0 ? (
					<p className="muted">当前家族下没有风格卡。</p>
				) : null}
			</section>

			<ResourceMessage
				message={message}
				editorOpen={editorOpen}
				testId="style-message"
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
						className="generate-modal style-edit-modal"
						role="dialog"
						aria-modal="true"
						aria-label="编辑风格卡"
						onClick={(event) => event.stopPropagation()}
						onKeyDown={(event) => event.stopPropagation()}
					>
						<header className="modal-head">
							<div>
								<b>{editing ? editing.name : "新建风格卡"}</b>
								{editing?.builtin ? (
									<span className="badge" data-testid="builtin-copy-badge">
										内置 · 保存为副本
									</span>
								) : null}
							</div>
							<button
								type="button"
								className="ghost small"
								data-testid="style-close-editor"
								aria-label="关闭风格卡编辑"
								onClick={closeEditor}
							>
								×
							</button>
						</header>
						<div className="modal-body style-edit-body">
							{editing?.builtin ? (
								<p className="muted">
									内置风格卡不可原地修改；填写后选择保存到全局或项目会创建自定义副本。
								</p>
							) : null}
							<div className="prompt-grid">
								<LabeledInput
									label="名称"
									value={form.name}
									onChange={(name) => setForm({ ...form, name })}
								/>
								<label className="prompt-field">
									英文名
									<input
										value={form.en ?? ""}
										onChange={(event) =>
											setForm({ ...form, en: event.target.value })
										}
									/>
								</label>
								<label className="prompt-field">
									风格家族
									<select
										value={canonicalStyleFamily(form.family) ?? "graphic"}
										onChange={(event) => {
											const nextFamily = event.target.value;
											const currentImage = form.image_model_order ?? [];
											const currentVideo = form.video_model_order ?? [];
											setForm({
												...form,
												family: nextFamily,
												image_model_order:
													currentImage.length === 0 ||
													sameOrder(
														currentImage,
														defaultImageModelOrder(form.family),
													)
														? defaultImageModelOrder(nextFamily)
														: currentImage,
												video_model_order:
													currentVideo.length === 0 ||
													sameOrder(
														currentVideo,
														defaultVideoModelOrder(form.family),
													)
														? defaultVideoModelOrder(nextFamily)
														: currentVideo,
											});
										}}
									>
										{STYLE_FAMILIES.map((family) => (
											<option key={family.code} value={family.code}>
												{family.label}
											</option>
										))}
									</select>
								</label>
							</div>
							<div className="model-order-grid">
								<ModelOrderEditor
									testId="style-image-model-order"
									title="生图模型次序"
									values={form.image_model_order ?? []}
									options={imageModelOptions}
									defaults={defaultImageModelOrder(form.family)}
									onChange={(image_model_order) =>
										setForm({ ...form, image_model_order })
									}
								/>
								<ModelOrderEditor
									testId="style-video-model-order"
									title="生视频模型次序"
									values={form.video_model_order ?? []}
									options={videoModelOptions}
									defaults={defaultVideoModelOrder(form.family)}
									onChange={(video_model_order) =>
										setForm({ ...form, video_model_order })
									}
								/>
							</div>
							<LabeledInput
								label="摘要"
								value={form.summary}
								onChange={(summary) => setForm({ ...form, summary })}
							/>
							<LabeledTextarea
								label="图片提示词"
								value={form.image_prompt}
								onChange={(image_prompt) => setForm({ ...form, image_prompt })}
							/>
							<LabeledTextarea
								label="视频提示词"
								value={form.video_prompt}
								onChange={(video_prompt) => setForm({ ...form, video_prompt })}
							/>
							<LabeledInput
								label="负面提示"
								value={form.negative}
								onChange={(negative) => setForm({ ...form, negative })}
							/>

							<div className="creative-subsection">
								<div className="creative-section-title">
									<span>画风辅助配置</span>
									<span className="muted">
										适用场景、画幅、材质、文字策略、字体与运动参数
									</span>
								</div>
								<div className="prompt-grid">
									<label className="prompt-field">
										适用场景（逗号分隔）
										<input
											value={(form.use_for ?? []).join(", ")}
											onChange={(event) =>
												setForm({
													...form,
													use_for: parseList(event.target.value),
												})
											}
										/>
									</label>
									<label className="prompt-field">
										画幅（逗号分隔）
										<input
											value={(form.aspect ?? []).join(", ")}
											onChange={(event) =>
												setForm({
													...form,
													aspect: parseList(event.target.value),
												})
											}
											placeholder="16:9, 9:16"
										/>
									</label>
									<label className="prompt-field">
										材质与颗粒
										<input
											value={form.texture ?? ""}
											onChange={(event) =>
												setForm({ ...form, texture: event.target.value })
											}
										/>
									</label>
									<label className="prompt-field">
										文字策略
										<input
											value={form.text_policy ?? ""}
											onChange={(event) =>
												setForm({ ...form, text_policy: event.target.value })
											}
										/>
									</label>
									<label className="prompt-field wide">
										一致性检查项（逗号分隔）
										<input
											value={(form.checks ?? []).join(", ")}
											onChange={(event) =>
												setForm({
													...form,
													checks: parseList(event.target.value),
												})
											}
										/>
									</label>
								</div>
							</div>

							<div className="prompt-grid">
								<label className="prompt-field">
									背景色
									<input
										value={form.palette?.bg ?? ""}
										onChange={(event) =>
											setForm({
												...form,
												palette: {
													...EMPTY_PALETTE,
													...form.palette,
													bg: event.target.value,
												},
											})
										}
									/>
								</label>
								<label className="prompt-field">
									文字色
									<input
										value={form.palette?.ink ?? ""}
										onChange={(event) =>
											setForm({
												...form,
												palette: {
													...EMPTY_PALETTE,
													...form.palette,
													ink: event.target.value,
												},
											})
										}
									/>
								</label>
								<label className="prompt-field">
									强调色
									<input
										value={form.palette?.accent ?? ""}
										onChange={(event) =>
											setForm({
												...form,
												palette: {
													...EMPTY_PALETTE,
													...form.palette,
													accent: event.target.value,
												},
											})
										}
									/>
								</label>
								<label className="prompt-field">
									补充色板（逗号分隔）
									<input
										value={(form.palette?.extra ?? []).join(", ")}
										onChange={(event) =>
											setForm({
												...form,
												palette: {
													...EMPTY_PALETTE,
													...form.palette,
													extra: parseList(event.target.value),
												},
											})
										}
									/>
								</label>
								<label className="prompt-field">
									调色说明（逗号分隔）
									<input
										value={(form.palette?.grade ?? []).join(", ")}
										onChange={(event) =>
											setForm({
												...form,
												palette: {
													...EMPTY_PALETTE,
													...form.palette,
													grade: parseList(event.target.value),
												},
											})
										}
									/>
								</label>
							</div>

							<div className="creative-subsection">
								<div className="creative-section-title">
									<span>字体与运动</span>
									<span className="muted">
										标题 / 正文字体，BPM、切镜与转场
									</span>
								</div>
								<div className="prompt-grid">
									<label className="prompt-field">
										标题字体
										<input
											value={form.fonts?.title ?? ""}
											onChange={(event) =>
												setForm({
													...form,
													fonts: {
														title: event.target.value,
														body: form.fonts?.body ?? "",
														mono: form.fonts?.mono ?? "",
													},
												})
											}
										/>
									</label>
									<label className="prompt-field">
										正文字体
										<input
											value={form.fonts?.body ?? ""}
											onChange={(event) =>
												setForm({
													...form,
													fonts: {
														title: form.fonts?.title ?? "",
														body: event.target.value,
														mono: form.fonts?.mono ?? "",
													},
												})
											}
										/>
									</label>
									<label className="prompt-field">
										等宽字体
										<input
											value={form.fonts?.mono ?? ""}
											onChange={(event) =>
												setForm({
													...form,
													fonts: {
														title: form.fonts?.title ?? "",
														body: form.fonts?.body ?? "",
														mono: event.target.value,
													},
												})
											}
										/>
									</label>
									<label className="prompt-field">
										节奏 BPM
										<input
											type="number"
											min={0}
											value={form.motion?.bpm ?? 0}
											onChange={(event) =>
												setForm({
													...form,
													motion: {
														bpm: Math.max(0, Number(event.target.value) || 0),
														cut_frames: form.motion?.cut_frames ?? 0,
														easing: form.motion?.easing ?? "",
														camera: form.motion?.camera ?? "",
														transition: form.motion?.transition ?? "",
													},
												})
											}
										/>
									</label>
									<label className="prompt-field">
										切镜帧数
										<input
											type="number"
											min={0}
											value={form.motion?.cut_frames ?? 0}
											onChange={(event) =>
												setForm({
													...form,
													motion: {
														bpm: form.motion?.bpm ?? 0,
														cut_frames: Math.max(
															0,
															Number(event.target.value) || 0,
														),
														easing: form.motion?.easing ?? "",
														camera: form.motion?.camera ?? "",
														transition: form.motion?.transition ?? "",
													},
												})
											}
										/>
									</label>
									<label className="prompt-field">
										缓动
										<input
											value={form.motion?.easing ?? ""}
											onChange={(event) =>
												setForm({
													...form,
													motion: {
														bpm: form.motion?.bpm ?? 0,
														cut_frames: form.motion?.cut_frames ?? 0,
														easing: event.target.value,
														camera: form.motion?.camera ?? "",
														transition: form.motion?.transition ?? "",
													},
												})
											}
										/>
									</label>
									<label className="prompt-field">
										运镜
										<input
											value={form.motion?.camera ?? ""}
											onChange={(event) =>
												setForm({
													...form,
													motion: {
														bpm: form.motion?.bpm ?? 0,
														cut_frames: form.motion?.cut_frames ?? 0,
														easing: form.motion?.easing ?? "",
														camera: event.target.value,
														transition: form.motion?.transition ?? "",
													},
												})
											}
										/>
									</label>
									<label className="prompt-field">
										转场
										<input
											value={form.motion?.transition ?? ""}
											onChange={(event) =>
												setForm({
													...form,
													motion: {
														bpm: form.motion?.bpm ?? 0,
														cut_frames: form.motion?.cut_frames ?? 0,
														easing: form.motion?.easing ?? "",
														camera: form.motion?.camera ?? "",
														transition: event.target.value,
													},
												})
											}
										/>
									</label>
								</div>
							</div>

							{editing?.has_frame ? (
								<img
									className={
										isPortraitStyle(editing)
											? "style-frame style-thumb-portrait"
											: "style-frame"
									}
									src={stylesApi.frameUrl(editing.id)}
									alt={`${editing.name} 参考图`}
								/>
							) : editing ? (
								<span className="style-frame-placeholder">未生成参考图</span>
							) : null}

							<ThumbnailSelectionBox
								thumbnailId={form.thumbnail_asset_id ?? null}
								images={images}
								emptyText="不绑定工程缩略图"
								clearText="不绑定"
								disabled={!projectId}
								onPick={() => setThumbnailPickerOpen(true)}
								onClear={() => setForm({ ...form, thumbnail_asset_id: null })}
							/>
							{form.thumbnail_asset_id ? (
								<img
									className="style-frame style-style-thumbnail-preview"
									src={`/api/v1/assets/${encodeURIComponent(form.thumbnail_asset_id)}/thumb?w=480`}
									alt="已绑定风格缩略图"
								/>
							) : null}

							<ResourceEditorFooter
								actionsClassName="style-edit-actions"
								editing={editing}
								formName={form.name}
								projectId={projectId}
								save={save}
								remove={remove}
								closeEditor={closeEditor}
								message={message}
								testIdPrefix="style"
								messageClassName="form-error"
							/>
						</div>
					</section>
				</div>
			) : null}
			<ResourcePickerDialog
				open={thumbnailPickerOpen}
				title="选择风格卡缩略图"
				items={imagePickerItems}
				selectedIds={form.thumbnail_asset_id ? [form.thumbnail_asset_id] : []}
				emptyText="先导入真实的图片素材"
				onClose={() => setThumbnailPickerOpen(false)}
				onConfirm={(ids) => {
					setForm({ ...form, thumbnail_asset_id: ids[0] ?? null });
					setThumbnailPickerOpen(false);
				}}
			/>
		</main>
	);
}
