import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ApiError } from "../../shared/api/client";
import { jobsApi } from "../../shared/api/jobs";
import { projectsApi } from "../../shared/api/projects";
import { timelineApi } from "../../shared/api/timeline";
import type { Job, JobKind, JobState } from "../../shared/api/types";
import { AiRefineRoundsSelect } from "./AiRefineRoundsSelect";
import { JobSummaryFields, summarizeJob } from "./jobsShared";

const KINDS: JobKind[] = [
	"image",
	"video",
	"text",
	"audio",
	"asr",
	"vision",
	"other",
];

export function JobsPanel({ projectId }: { projectId: string }) {
	const queryClient = useQueryClient();
	const [kind, setKind] = useState<JobKind>("image");
	const [prompt, setPrompt] = useState("");
	const [assetId, setAssetId] = useState("");
	const [shotsMode, setShotsMode] = useState(false);
	const [editMode, setEditMode] = useState(false);
	const [maskId, setMaskId] = useState("");
	const [aiRefine, setAiRefine] = useState(true);
	const [aiRefineRounds, setAiRefineRounds] = useState(2);
	const [includeProjectSettings, setIncludeProjectSettings] = useState(true);
	const [includeStyleCard, setIncludeStyleCard] = useState(true);
	const [includeCharacterCards, setIncludeCharacterCards] = useState(true);
	const [deleteArmedId, setDeleteArmedId] = useState<string | null>(null);

	const project = useQuery({
		queryKey: ["project", projectId],
		queryFn: () => projectsApi.get(projectId),
	});

	const assets = useQuery({
		queryKey: ["assets", projectId],
		queryFn: () => projectsApi.assets(projectId, 100),
	});
	const audioAssets = (assets.data?.data ?? []).filter(
		(asset) => asset.kind === "audio",
	);
	const imageAssets = (assets.data?.data ?? []).filter(
		(asset) => asset.kind === "image",
	);
	const videoAssets = (assets.data?.data ?? []).filter(
		(asset) => asset.kind === "video",
	);
	const visionAssets = shotsMode ? videoAssets : imageAssets;

	const jobs = useQuery({
		queryKey: ["jobs", projectId],
		queryFn: () => jobsApi.list(projectId, 50),
		// 有排队/运行中的作业时自动刷新，任务页不需要手动点。
		refetchInterval: (query) => {
			const rows = query.state.data?.data;
			return rows?.some(
				(job) => job.state === "queued" || job.state === "running",
			)
				? 3000
				: false;
		},
	});
	const [stateFilter, setStateFilter] = useState<"all" | JobState>("all");

	const invalidate = () => {
		void queryClient.invalidateQueries({ queryKey: ["jobs"] });
		void queryClient.invalidateQueries({ queryKey: ["jobs-summary"] });
	};

	const create = useMutation({
		mutationFn: () =>
			jobsApi.create({
				project_id: projectId,
				kind,
				input:
					kind === "asr"
						? {
								asset_id: assetId,
								prompt: prompt.trim() || undefined,
							}
						: kind === "vision"
							? shotsMode
								? {
										asset_id: assetId,
										prompt: prompt.trim(),
										shots: true,
									}
								: {
										asset_id: assetId,
										prompt: prompt.trim(),
									}
							: kind === "image" && editMode
								? {
										prompt: prompt.trim(),
										asset_id: assetId,
										...(maskId ? { mask_asset_id: maskId } : {}),
										ai_refine: aiRefine,
										ai_refine_rounds: aiRefineRounds,
									}
								: {
										prompt: prompt.trim(),
										...(kind === "image" || kind === "video"
											? {
													ai_refine: aiRefine,
													ai_refine_rounds: aiRefineRounds,
													include_project_settings: includeProjectSettings,
													include_style_card: includeStyleCard,
													include_character_cards: includeCharacterCards,
												}
											: {}),
									},
			}),
		onSuccess: () => {
			setPrompt("");
			invalidate();
		},
	});

	const claim = useMutation({
		mutationFn: (id: string) => jobsApi.claim(id),
		onSuccess: invalidate,
	});
	const complete = useMutation({
		mutationFn: (id: string) => jobsApi.complete(id, { ok: true }),
		onSuccess: invalidate,
	});
	const fail = useMutation({
		mutationFn: (id: string) => jobsApi.fail(id, "手动标记失败"),
		onSuccess: invalidate,
	});
	const cancel = useMutation({
		mutationFn: (id: string) => jobsApi.cancel(id),
		onSuccess: () => {
			setDeleteArmedId(null);
			invalidate();
		},
	});
	const remove = useMutation({
		mutationFn: (id: string) => jobsApi.remove(id),
		onSuccess: () => {
			setDeleteArmedId(null);
			invalidate();
		},
	});
	const applyAsr = useMutation({
		mutationFn: async (id: string) => {
			const timeline = await timelineApi.get(projectId);
			return jobsApi.applyAsr(id, timeline.data.revision, "replace");
		},
		onSuccess: () => {
			void queryClient.invalidateQueries({ queryKey: ["timeline", projectId] });
		},
	});

	const actionError =
		create.error instanceof ApiError
			? create.error.message
			: claim.error instanceof ApiError
				? claim.error.message
				: cancel.error instanceof ApiError
					? cancel.error.message
					: remove.error instanceof ApiError
						? remove.error.message
						: applyAsr.error instanceof ApiError
							? applyAsr.error.message
							: null;

	const refresh = jobs.refetch;
	const rows = jobs.data?.data ?? [];
	const visible = rows.filter(
		(job) => stateFilter === "all" || job.state === stateFilter,
	);

	return (
		<section className="panel">
			<div className="section-title">
				作业
				<span>{rows.length}</span>
			</div>
			<div className="config-actions">
				<select
					value={stateFilter}
					onChange={(event) => {
						setStateFilter(event.target.value as "all" | JobState);
						setDeleteArmedId(null);
					}}
				>
					<option value="all">全部状态</option>
					<option value="queued">排队中</option>
					<option value="running">运行中</option>
					<option value="succeeded">已完成</option>
					<option value="failed">失败</option>
					<option value="cancelled">已取消</option>
				</select>
				<button
					type="button"
					className="ghost"
					onClick={() => refresh()}
					disabled={jobs.isFetching}
				>
					{jobs.isFetching ? "刷新中…" : "刷新"}
				</button>
				<span className="muted">{visible.length} 条</span>
			</div>

			{kind === "vision" ? (
				<label className="muted inline-check">
					<input
						type="checkbox"
						checked={shotsMode}
						onChange={(event) => {
							setShotsMode(event.target.checked);
							setAssetId("");
						}}
					/>
					逐镜头分析（视频）
				</label>
			) : null}
			{kind === "image" ? (
				<label className="muted inline-check">
					<input
						type="checkbox"
						checked={editMode}
						onChange={(event) => {
							setEditMode(event.target.checked);
							setAssetId("");
							setMaskId("");
						}}
					/>
					局部重绘（底图 + 可选遮罩）
				</label>
			) : null}
			<form
				className="job-form"
				onSubmit={(event) => {
					event.preventDefault();
					create.mutate();
				}}
			>
				<select
					value={kind}
					onChange={(event) => setKind(event.target.value as JobKind)}
				>
					{KINDS.map((value) => (
						<option key={value} value={value}>
							{value}
						</option>
					))}
				</select>
				{kind === "asr" || kind === "vision" ? (
					<select
						aria-label={
							kind === "asr" ? "音频素材" : shotsMode ? "视频素材" : "图片素材"
						}
						value={assetId}
						onChange={(event) => setAssetId(event.target.value)}
					>
						<option value="">
							{kind === "asr"
								? "选择音频素材"
								: shotsMode
									? "选择视频素材"
									: "选择图片素材"}
						</option>
						{(kind === "asr" ? audioAssets : visionAssets).map((asset) => (
							<option key={asset.id} value={asset.id}>
								{asset.rel_path.split("/").pop()}
							</option>
						))}
					</select>
				) : null}
				{kind === "image" && editMode ? (
					<>
						<select
							aria-label="底图素材"
							value={assetId}
							onChange={(event) => setAssetId(event.target.value)}
						>
							<option value="">选择底图素材</option>
							{imageAssets.map((asset) => (
								<option key={asset.id} value={asset.id}>
									{asset.rel_path.split("/").pop()}
								</option>
							))}
						</select>
						<select
							aria-label="遮罩素材（可选）"
							value={maskId}
							onChange={(event) => setMaskId(event.target.value)}
						>
							<option value="">遮罩（可选）</option>
							{imageAssets.map((asset) => (
								<option key={asset.id} value={asset.id}>
									{asset.rel_path.split("/").pop()}
								</option>
							))}
						</select>
					</>
				) : null}
				<input
					value={prompt}
					onChange={(event) => setPrompt(event.target.value)}
					placeholder={
						kind === "asr"
							? "语言 / 提示词（可选）"
							: kind === "vision"
								? shotsMode
									? "每个镜头的要求，例如：描述画面、人物和动作"
									: "分析要求，例如：描述画面、识别角色"
								: kind === "image" && editMode
									? "重绘要求，例如：把背景换成夜空"
									: "提示词 / 说明"
					}
				/>
				{kind === "image" || kind === "video" ? (
					<>
						<label className="muted inline-check job-refine-toggle">
							<input
								type="checkbox"
								checked={aiRefine}
								onChange={(event) => setAiRefine(event.target.checked)}
							/>
							AI 自动优化提示词（默认开启）
							<AiRefineRoundsSelect
								value={aiRefineRounds}
								disabled={!aiRefine}
								onChange={setAiRefineRounds}
							/>
						</label>
						{!editMode ? (
							<>
								<label className="muted inline-check">
									<input
										type="checkbox"
										checked={includeProjectSettings}
										onChange={(event) =>
											setIncludeProjectSettings(event.target.checked)
										}
									/>
									引用工程设定
								</label>
								<label className="muted inline-check">
									<input
										type="checkbox"
										checked={includeStyleCard}
										onChange={(event) => setIncludeStyleCard(event.target.checked)}
									/>
									引用风格卡
								</label>
								<label className="muted inline-check">
									<input
										type="checkbox"
										checked={includeCharacterCards}
										onChange={(event) =>
											setIncludeCharacterCards(event.target.checked)
										}
									/>
									引用角色卡
								</label>
							</>
						) : null}
					</>
				) : null}
				<button
					type="submit"
					disabled={
						create.isPending ||
						(kind === "asr"
							? !assetId
							: kind === "vision"
								? !assetId || !prompt.trim()
								: kind === "image" && editMode
									? !assetId || !prompt.trim()
									: !prompt.trim())
					}
				>
					创建作业
				</button>
			</form>
			{kind === "image" || kind === "video" ? (
				<p className="muted job-context-hint">
					生成时会自动引用项目创作设定（画风、人物、场景、镜头、限制等）
					{project.data?.data.creative?.visual_style
						? ` · 画风：${project.data.data.creative.visual_style}`
						: ""}
				</p>
			) : null}
			{actionError ? <p className="form-error">{actionError}</p> : null}

			{jobs.isLoading ? <p className="muted">加载中…</p> : null}
			{rows.length === 0 ? <p className="muted">队列为空</p> : null}
			{rows.length > 0 && visible.length === 0 ? (
				<p className="muted">没有该状态的作业</p>
			) : null}

			<ul className="job-list">
				{visible.map((job: Job) => (
					<li key={job.id}>
						<JobSummaryFields job={job} time={formatTime(job.created_at)} />
						<span className="job-actions">
							{job.state === "queued" ? (
								<button
									type="button"
									className="ghost small"
									onClick={() => claim.mutate(job.id)}
								>
									领取
								</button>
							) : null}
							{job.state === "running" ? (
								<>
									<button
										type="button"
										className="ghost small"
										onClick={() => complete.mutate(job.id)}
									>
										完成
									</button>
									<button
										type="button"
										className="ghost small danger-text"
										onClick={() => fail.mutate(job.id)}
									>
										失败
									</button>
								</>
							) : null}
							{job.state === "queued" || job.state === "running" ? (
								<button
									type="button"
									className="ghost small danger-text"
									onClick={() => cancel.mutate(job.id)}
									disabled={cancel.isPending}
								>
									取消
								</button>
							) : null}
							<button
								type="button"
								className={
									deleteArmedId === job.id
										? "danger small"
										: "ghost small danger-text"
								}
								onClick={() => {
									if (deleteArmedId === job.id) remove.mutate(job.id);
									else setDeleteArmedId(job.id);
								}}
								disabled={remove.isPending || job.state === "running"}
								title={
									job.state === "running"
										? "运行中的作业请先取消，再删除"
										: undefined
								}
							>
								{remove.isPending
									? "删除中…"
									: deleteArmedId === job.id
										? "确认删除"
										: "删除…"}
							</button>
							{job.kind === "asr" && job.state === "succeeded" ? (
								<button
									type="button"
									className="ghost small"
									onClick={() => applyAsr.mutate(job.id)}
									disabled={applyAsr.isPending}
								>
									回填字幕
								</button>
							) : null}
						</span>
						{job.output ? (
							<span className="job-output">{summarizeOutput(job.output)}</span>
						) : null}
						{job.error ? <span className="form-error">{job.error}</span> : null}
					</li>
				))}
			</ul>
		</section>
	);
}

function formatTime(ms: number): string {
	const date = new Date(ms);
	return Number.isNaN(date.getTime()) ? "" : date.toLocaleString();
}

function shotPreview(shot: unknown): string {
	const row = shot as { start_s?: unknown; text?: unknown };
	const at =
		typeof row.start_s === "number" ? `${row.start_s.toFixed(1)}s ` : "";
	return `${at}${String(row.text ?? "")}`;
}

function summarizeOutput(value: unknown): string {
	if (!value || typeof value !== "object") return summarizeJob(value);
	const shots = (value as { shots?: unknown }).shots;
	if (!Array.isArray(shots)) return summarizeJob(value);
	const preview = shots.slice(0, 3).map(shotPreview);
	const suffix = shots.length > 3 ? " …" : "";
	return `${shots.length} 个镜头：${preview.join(" / ")}${suffix}`;
}
