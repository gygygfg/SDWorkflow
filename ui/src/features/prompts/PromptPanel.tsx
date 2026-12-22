import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";

import { charactersApi } from "../../shared/api/characters";
import { projectsApi } from "../../shared/api/projects";
import { promptsApi } from "../../shared/api/prompts";
import { stylesApi } from "../../shared/api/styles";
import type {
	CompilePromptRequest,
	ProjectCreative,
	PromptLanguage,
	PromptProvider,
} from "../../shared/api/types";
import { must } from "../../shared/must";
import { CharacterThumb } from "../characters/CharacterPanel";
import { ResourcePickerDialog } from "../resources/ResourcePickerDialog";
import { StyleThumb } from "../styles/StyleThumb";
import { styleFamilyLabel } from "../styles/styleFamilies";
import { PromptContentPreview } from "./PromptContentPreview";

function creativeSummary(creative: ProjectCreative): string | null {
	const parts = [
		creative.genre,
		creative.visual_style,
		creative.tone,
		creative.era,
		creative.lighting,
		creative.camera_language,
	];
	const present = parts.filter((item): item is string => Boolean(item?.trim()));
	if (present.length > 0) return present.join(" · ");
	const fallback = creative.logline?.trim() || creative.premise?.trim();
	if (fallback) return fallback;
	const counts = [
		(creative.character_ids?.length ?? 0) > 0
			? `${creative.character_ids?.length} 位人物`
			: "",
		(creative.scenes?.length ?? 0) > 0
			? `${creative.scenes?.length} 个场景`
			: "",
	].filter(Boolean);
	return counts.length > 0 ? counts.join(" · ") : null;
}

export function PromptPanel({ projectId }: { projectId: string | null }) {
	const queryClient = useQueryClient();
	const [provider, setProvider] = useState<PromptProvider>("generic");
	const [language, setLanguage] = useState<PromptLanguage>("zh");
	const [subject, setSubject] = useState("");
	const [action, setAction] = useState("");
	const [camera, setCamera] = useState("");
	const [lighting, setLighting] = useState("");
	const [style, setStyle] = useState("");
	const [negative, setNegative] = useState("");
	const [characterIds, setCharacterIds] = useState<string[]>([]);
	const [styleId, setStyleId] = useState("");
	const [aspectRatio, setAspectRatio] = useState("16:9");
	const [rounds, setRounds] = useState(2);
	const [editorOpen, setEditorOpen] = useState(false);
	const [picker, setPicker] = useState<"style" | "characters" | null>(null);
	const seededProject = useRef<string | null>(null);

	const project = useQuery({
		queryKey: ["project", projectId],
		enabled: Boolean(projectId),
		queryFn: () => projectsApi.get(must(projectId)),
	});
	const styles = useQuery({
		queryKey: ["styles", "prompt", projectId],
		queryFn: () => stylesApi.list(projectId),
	});
	const selectedStyle = (styles.data?.data ?? []).find(
		(card) => card.id === styleId,
	);
	const styleAssets = useQuery({
		queryKey: ["style-assets"],
		queryFn: () => stylesApi.assets(),
	});
	const installStylePack = useMutation({
		mutationFn: (id: string) => stylesApi.installAsset(id),
		onSuccess: () => {
			void queryClient.invalidateQueries({ queryKey: ["styles"] });
			void queryClient.invalidateQueries({ queryKey: ["style-assets"] });
		},
	});
	const stylePack = styleAssets.data?.data.packs[0];

	const previousProject = useRef(projectId);
	useEffect(() => {
		if (previousProject.current === projectId) return;
		previousProject.current = projectId;
		seededProject.current = null;
		setCharacterIds([]);
		setStyleId("");
		setAspectRatio("16:9");
		setEditorOpen(false);
	}, [projectId]);

	useEffect(() => {
		if (!editorOpen) return;
		const onKey = (event: KeyboardEvent) => {
			if (event.key === "Escape") setEditorOpen(false);
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [editorOpen]);

	useEffect(() => {
		if (!projectId || !project.data || seededProject.current === projectId) {
			return;
		}
		seededProject.current = projectId;
		const creative = project.data.data.creative;
		if (!creative) return;
		setCharacterIds(creative.character_ids ?? []);
		setStyleId(creative.visual_style_id ?? "");
		setAspectRatio(creative.aspect_ratio?.trim() || "16:9");
		setStyle((current) => current || creative.visual_style || "");
		setCamera((current) => current || creative.camera_language || "");
		setLighting((current) => current || creative.lighting || "");
	}, [project.data, projectId]);

	const characters = useQuery({
		queryKey: ["characters", "prompt", projectId],
		queryFn: () => charactersApi.listLibrary({ project_id: projectId }),
		enabled: Boolean(projectId),
	});

	const request = (): CompilePromptRequest => ({
		provider,
		language,
		subject,
		action,
		camera,
		lighting,
		style,
		negative: negative
			.split(",")
			.map((item) => item.trim())
			.filter(Boolean),
		aspect_ratio: aspectRatio || "16:9",
		project_id: projectId,
		character_ids: characterIds,
		style_id: styleId || undefined,
	});

	const compile = useMutation({
		mutationFn: () => promptsApi.compile(request()),
	});
	const refine = useMutation({
		mutationFn: () => promptsApi.refine(request(), rounds),
	});

	const plan = compile.data?.data;
	const refinement = refine.data?.data;
	const projectCreative = project.data?.data.creative;
	const projectCreativeSummary = projectCreative
		? creativeSummary(projectCreative)
		: null;
	const selectedCharacterCards = (characters.data?.data ?? []).filter((card) =>
		characterIds.includes(card.id),
	);
	const hasContext = Boolean(
		subject.trim() ||
			projectCreative?.logline?.trim() ||
			projectCreative?.premise?.trim() ||
			projectCreative?.genre?.trim() ||
			projectCreative?.visual_style?.trim() ||
			(projectCreative?.character_ids?.length ?? 0) > 0,
	);

	return (
		<main className="main prompt-panel">
			<header className="project-header">
				<div>
					<h1>提示词编译</h1>
					<p className="muted">
						确定性编译 + AI 循环细化：镜头、角色、项目设定、风格 → 稳定
						PromptPlan。
					</p>
				</div>
			</header>

			<section className="panel">
				<div className="section-title">
					提示词编辑
					<span>
						{projectCreativeSummary
							? "自动引用当前项目设定、角色卡与风格卡"
							: "填写主体或先补全项目设定"}
					</span>
				</div>
				<div className="creative-summary-card">
					<div>
						<strong>确定性编译 + AI 多轮细化</strong>
						<p className="muted">
							{projectCreativeSummary ??
								"在弹窗中填写主体、动作、镜头、光线与风格，生成稳定 PromptPlan。"}
						</p>
					</div>
					<button
						type="button"
						className="primary"
						data-testid="open-prompt-editor"
						onClick={() => setEditorOpen(true)}
					>
						打开提示词编辑
					</button>
				</div>
			</section>

			<PromptContentPreview
				provider={provider}
				language={language}
				aspectRatio={aspectRatio}
				subject={subject}
				action={action}
				camera={camera}
				lighting={lighting}
				style={style}
				negative={negative}
				projectSummary={projectCreativeSummary}
				selectedStyle={selectedStyle}
				characters={selectedCharacterCards}
				plan={plan}
				refinement={refinement}
			/>

			{editorOpen ? (
				<div
					className="modal-backdrop"
					role="none"
					onClick={() => setEditorOpen(false)}
					onKeyDown={(event) => {
						if (event.key === "Escape") setEditorOpen(false);
					}}
				>
					<section
						className="generate-modal prompt-edit-modal"
						role="dialog"
						aria-modal="true"
						aria-label="编辑提示词"
						onClick={(event) => event.stopPropagation()}
						onKeyDown={(event) => event.stopPropagation()}
					>
						<header className="modal-head">
							<div>
								<b>提示词编译</b>
								<span className="badge">{provider}</span>
								<span className="badge">
									{language === "zh" ? "中文" : "English"}
								</span>
							</div>
							<button
								type="button"
								className="ghost small"
								aria-label="关闭提示词编辑"
								onClick={() => setEditorOpen(false)}
							>
								×
							</button>
						</header>
						<div className="prompt-edit-body">
							{projectCreative && projectCreativeSummary ? (
								<div className="prompt-project-context">
									<div>
										<strong>将自动引用项目设定</strong>
										<span className="muted">{projectCreativeSummary}</span>
									</div>
									<button
										type="button"
										className="ghost small"
										onClick={() =>
											window.dispatchEvent(
												new CustomEvent("sdw:open-config", {
													detail: { category: "creative" },
												}),
											)
										}
									>
										编辑项目设定
									</button>
								</div>
							) : null}
							<div className="prompt-form">
								<label>
									Provider
									<select
										value={provider}
										onChange={(event) =>
											setProvider(event.target.value as PromptProvider)
										}
									>
										<option value="generic">generic</option>
										<option value="h3_local">h3_local</option>
										<option value="comfy">comfy</option>
										<option value="seedance">seedance</option>
									</select>
								</label>
								<label>
									语言
									<select
										value={language}
										onChange={(event) =>
											setLanguage(event.target.value as PromptLanguage)
										}
									>
										<option value="zh">中文</option>
										<option value="en">English</option>
									</select>
								</label>
								<label>
									画幅
									<input
										aria-label="画幅"
										value={aspectRatio}
										onChange={(event) => setAspectRatio(event.target.value)}
										placeholder="16:9 / 9:16 / 1:1"
									/>
								</label>
							</div>

							<div className="prompt-field">
								角色卡
								<div className="resource-selection-box">
									<div className="resource-selected-list">
										{(characters.data?.data ?? [])
											.filter((card) => characterIds.includes(card.id))
											.map((card) => (
												<span key={card.id} className="resource-selected-chip">
													{card.name}
												</span>
											))}
										{characterIds.length === 0 ? (
											<span className="muted">
												{!projectId ? "先选择一个工程" : "还没有选择角色卡"}
											</span>
										) : null}
									</div>
									<div className="resource-selection-actions">
										<button
											type="button"
											className="ghost small"
											disabled={!projectId}
											onClick={() => setPicker("characters")}
										>
											选择角色卡
										</button>
										{characterIds.length > 0 ? (
											<button
												type="button"
												className="ghost small"
												onClick={() => setCharacterIds([])}
											>
												清空
											</button>
										) : null}
									</div>
								</div>
							</div>

							<label className="prompt-field">
								主体
								<input
									value={subject}
									onChange={(event) => setSubject(event.target.value)}
									placeholder="雨夜里的女剑客（留空则使用项目一句话故事）"
								/>
							</label>
							<div className="prompt-field">
								风格卡
								<div className="resource-selection-box">
									{selectedStyle ? (
										<div className="resource-selection-current">
											<StyleThumb
												card={selectedStyle}
												className="resource-selection-thumb"
											/>
											<div>
												<strong>{selectedStyle.name}</strong>
												<span>{selectedStyle.summary || "已绑定风格卡"}</span>
											</div>
										</div>
									) : (
										<span className="muted">不使用风格卡</span>
									)}
									<div className="resource-selection-actions">
										<button
											type="button"
											className="ghost small"
											aria-label="选择风格卡"
											onClick={() => setPicker("style")}
										>
											选择风格卡
										</button>
										{styleId ? (
											<button
												type="button"
												className="ghost small"
												onClick={() => setStyleId("")}
											>
												不使用风格卡
											</button>
										) : null}
									</div>
								</div>
							</div>
							{selectedStyle ? (
								<div className="style-card-preview">
									{selectedStyle.has_frame ? (
										<img
											className="style-frame"
											src={stylesApi.frameUrl(selectedStyle.id)}
											alt={`${selectedStyle.name} 参考帧`}
										/>
									) : null}
									<span className="muted">{selectedStyle.summary}</span>
									<span className="style-palette">
										{[
											selectedStyle.palette.bg,
											selectedStyle.palette.ink,
											selectedStyle.palette.accent,
											...selectedStyle.palette.extra,
										]
											.filter(Boolean)
											.slice(0, 6)
											.map((color) => (
												<span
													key={color}
													className="style-swatch"
													style={{ background: color }}
													title={color}
												/>
											))}
									</span>
									{stylePack && !stylePack.installed ? (
										<span className="style-pack-actions">
											<button
												type="button"
												className="ghost small"
												onClick={() => installStylePack.mutate(stylePack.id)}
												disabled={installStylePack.isPending}
											>
												{installStylePack.isPending
													? "下载中…"
													: `下载参考包（约 ${Math.round(stylePack.bytes / 1024 / 1024)}MB）`}
											</button>
										</span>
									) : null}
									{installStylePack.error instanceof Error ? (
										<span className="form-error">
											{installStylePack.error.message}
										</span>
									) : null}
								</div>
							) : null}
							<div className="prompt-grid">
								<label className="prompt-field">
									动作
									<input
										value={action}
										onChange={(event) => setAction(event.target.value)}
									/>
								</label>
								<label className="prompt-field">
									镜头
									<input
										value={camera}
										onChange={(event) => setCamera(event.target.value)}
									/>
								</label>
								<label className="prompt-field">
									光线
									<input
										value={lighting}
										onChange={(event) => setLighting(event.target.value)}
									/>
								</label>
								<label className="prompt-field">
									风格
									<input
										value={style}
										onChange={(event) => setStyle(event.target.value)}
									/>
								</label>
							</div>
							<label className="prompt-field">
								额外负面词（逗号分隔）
								<input
									value={negative}
									onChange={(event) => setNegative(event.target.value)}
								/>
							</label>

							<div className="prompt-actions">
								<button
									type="button"
									onClick={() => compile.mutate()}
									disabled={compile.isPending || !hasContext}
								>
									{compile.isPending ? "编译中…" : "编译提示词"}
								</button>
								<label className="prompt-rounds">
									细化轮数
									<select
										aria-label="细化轮数"
										value={rounds}
										onChange={(event) => setRounds(Number(event.target.value))}
									>
										<option value={1}>1 轮</option>
										<option value={2}>2 轮（推荐）</option>
										<option value={3}>3 轮</option>
									</select>
								</label>
								<button
									type="button"
									className="ghost"
									data-testid="prompt-refine"
									onClick={() => refine.mutate()}
									disabled={refine.isPending || !hasContext || !projectId}
									title={
										projectId
											? "让 AI 围绕主体、环境、镜头与连续性多轮补充细节"
											: "先选择一个工程"
									}
								>
									{refine.isPending
										? `AI 细化中（${rounds} 轮）…`
										: "AI 循环细化"}
								</button>
							</div>
							{compile.error instanceof Error ? (
								<p className="form-error">{compile.error.message}</p>
							) : null}
							{refine.error instanceof Error ? (
								<p className="form-error">{refine.error.message}</p>
							) : null}

							{plan ? (
								<section className="panel">
									<div className="section-title">
										编译结果
										<span>{plan.sections.length} 段</span>
									</div>
									<pre className="prompt-positive">{plan.positive}</pre>
									<div className="prompt-negative">
										<strong>负面：</strong>
										{plan.negative}
									</div>
									{plan.truncated ? (
										<p className="form-error">结果已按 max_chars 截断</p>
									) : null}
								</section>
							) : null}

							{refinement ? (
								<section className="panel prompt-refine-result">
									<div className="section-title">
										AI 循环细化结果
										<span>
											{refinement.model} ·{" "}
											{refinement.prompt_tokens + refinement.completion_tokens}{" "}
											tokens
										</span>
									</div>
									<pre className="prompt-refined">{refinement.prompt}</pre>
									<div className="prompt-negative">
										<strong>负面：</strong>
										{refinement.plan.negative}
									</div>
									<ol className="prompt-refine-rounds">
										{refinement.rounds.map((item) => (
											<li key={item.round}>
												<div className="prompt-refine-round-head">
													<b>第 {item.round} 轮</b>
													<span className="muted">{item.focus}</span>
												</div>
												<p>{item.output}</p>
											</li>
										))}
									</ol>
								</section>
							) : null}
						</div>
						<div className="modal-actions prompt-edit-actions">
							<button
								type="button"
								className="ghost"
								onClick={() => setEditorOpen(false)}
							>
								关闭
							</button>
						</div>
					</section>
				</div>
			) : null}
			<ResourcePickerDialog
				open={picker === "style"}
				title="选择风格卡"
				items={(styles.data?.data ?? []).map((card) => ({
					id: card.id,
					name: card.name,
					description: card.summary,
					meta: styleFamilyLabel(card.family),
					visual: <StyleThumb card={card} className="resource-picker-thumb" />,
				}))}
				selectedIds={styleId ? [styleId] : []}
				emptyText="还没有风格卡，可在配置 → 风格卡新增。"
				onClose={() => setPicker(null)}
				onConfirm={(ids) => {
					setStyleId(ids[0] ?? "");
					setPicker(null);
				}}
			/>
			<ResourcePickerDialog
				open={picker === "characters"}
				title="选择角色卡"
				items={(characters.data?.data ?? []).map((card) => ({
					id: card.id,
					name: card.name,
					description: card.appearance || card.wardrobe,
					meta: card.has_thumbnail ? "有真实缩略图" : "",
					visual: (
						<CharacterThumb card={card} className="resource-picker-thumb" />
					),
				}))}
				selectedIds={characterIds}
				multiple
				emptyText={!projectId ? "先选择一个工程" : "工程里还没有角色卡"}
				onClose={() => setPicker(null)}
				onConfirm={(ids) => {
					setCharacterIds(ids);
					setPicker(null);
				}}
			/>
		</main>
	);
}
