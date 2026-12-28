import { useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState } from "react";

import { configApi } from "../../shared/api/config";
import { assetsApi } from "../../shared/api/projects";
import { jobsApi } from "../../shared/api/jobs";
import type { Asset } from "../../shared/api/types";
import {
	AssetVersionPicker,
	useAssetVersions,
	useSelectedAssetVersion,
} from "./AssetVersionPicker";

type AssetRef = Asset;

type FieldKind = "text" | "number" | "boolean";

type FieldDef = {
	key: string;
	label: string;
	kind: FieldKind;
	placeholder?: string;
	multiline?: boolean;
	min?: number;
	max?: number;
	step?: number;
	media?: "image" | "video" | "audio";
	aliases?: string[];
	readOnly?: boolean;
};

const FIELDS: FieldDef[] = [
	{
		key: "prompt",
		label: "提示词",
		kind: "text",
		multiline: true,
		placeholder: "留空则沿用原素材提示词",
	},
	{
		key: "negative",
		label: "负面词",
		kind: "text",
		multiline: true,
		placeholder: "要排除的内容，留空沿用原设置",
	},
	{
		key: "width",
		label: "宽度",
		kind: "number",
		min: 1,
		max: 8192,
		media: "image",
		placeholder: "例如 1024",
	},
	{
		key: "height",
		label: "高度",
		kind: "number",
		min: 1,
		max: 8192,
		media: "image",
		placeholder: "例如 1024",
	},
	{
		key: "n",
		label: "生成数量",
		kind: "number",
		min: 1,
		max: 64,
		media: "image",
		placeholder: "默认 1",
		aliases: ["count"],
	},
	{
		key: "seed",
		label: "首次生成种子",
		kind: "number",
		min: 0,
		media: "image",
		placeholder: "固定种子可复现画面",
	},
	{
		key: "duration_s",
		label: "时长（秒）",
		kind: "number",
		min: 0.1,
		max: 3600,
		step: 0.1,
		media: "video",
		placeholder: "例如 6",
		aliases: ["seconds"],
	},
	{
		key: "fps",
		label: "帧率",
		kind: "number",
		min: 1,
		max: 120,
		media: "video",
		placeholder: "例如 24",
	},
	{
		key: "ai_refine",
		label: "AI 自动优化",
		kind: "boolean",
		media: "image",
	},
	{
		key: "ai_refine_rounds",
		label: "优化轮数",
		kind: "number",
		min: 1,
		max: 10,
		media: "image",
		placeholder: "1–10",
	},
	{
		key: "steps",
		label: "采样步数",
		kind: "number",
		min: 1,
		max: 10000,
		media: "image",
		placeholder: "例如 30",
	},
	{
		key: "cfg",
		label: "CFG",
		kind: "number",
		min: 0.01,
		max: 100,
		step: 0.1,
		media: "image",
		placeholder: "例如 7",
	},
	{
		key: "sampler",
		label: "采样器",
		kind: "text",
		media: "image",
		placeholder: "例如 euler",
		aliases: ["sampler_name"],
	},
	{
		key: "scheduler",
		label: "调度器",
		kind: "text",
		media: "image",
		placeholder: "例如 karras",
	},
	{
		key: "provider",
		label: "调用渠道（留空沿用首次生成）",
		kind: "text",
		placeholder: "沿用首次生成",
	},
	{
		key: "model",
		label: "调用模型（留空沿用首次生成）",
		kind: "text",
		placeholder: "沿用首次生成",
	},
	{
		key: "style_id",
		label: "风格卡",
		kind: "text",
		placeholder: "风格卡 id",
	},
	{
		key: "aspect_ratio",
		label: "画幅",
		kind: "text",
		placeholder: "例如 9:16",
	},
	{
		key: "first_frame_asset_id",
		label: "首帧素材",
		kind: "text",
		media: "video",
		placeholder: "素材 id",
		aliases: ["reference_first_frame"],
	},
	{
		key: "last_frame_asset_id",
		label: "末帧素材",
		kind: "text",
		media: "video",
		placeholder: "素材 id",
		aliases: ["reference_last_frame"],
	},
	{
		key: "asset_id",
		label: "底图素材",
		kind: "text",
		media: "image",
		placeholder: "局部重绘时的底图 id",
		aliases: ["reference_base"],
	},
	{
		key: "mask_asset_id",
		label: "遮罩素材",
		kind: "text",
		media: "image",
		placeholder: "局部重绘遮罩 id",
		aliases: ["reference_mask"],
	},
];

const GENERATION_KNOWN_KEYS = new Set([
	"prompt",
	"description",
	"negative",
	"width",
	"height",
	"n",
	"count",
	"seed",
	"duration_s",
	"seconds",
	"fps",
	"ai_refine",
	"ai_refine_rounds",
	"steps",
	"sampler",
	"sampler_name",
	"scheduler",
	"cfg",
	"provider",
	"model",
	"style_id",
	"aspect_ratio",
	"first_frame_asset_id",
	"reference_first_frame",
	"last_frame_asset_id",
	"reference_last_frame",
	"asset_id",
	"reference_base",
	"mask_asset_id",
	"reference_mask",
]);

const GENERATION_METADATA_KEYS = new Set([
	"origin",
	"operation",
	"job_id",
	"mime",
	"name",
	"review",
	"quality",
	"media",
	"hash",
	"revision",
	"created_at",
	"updated_at",
	"prompt_session_id",
	"agent_session_id",
	"revision_of",
	"revision_asset_id",
	"revision_request",
	"revision_index",
	"first_frame_image",
	"last_frame_image",
	"reference_base_image",
	"reference_mask_image",
]);

function fieldVisible(field: FieldDef, kinds: Set<string>): boolean {
	if (!field.media) return true;
	if (field.media === "image") return kinds.has("image");
	if (field.media === "video") return kinds.has("video");
	return kinds.has("audio");
}

function scalarValue(raw: unknown): string | undefined {
	if (typeof raw === "string") return raw;
	if (typeof raw === "number" && Number.isFinite(raw)) return String(raw);
	if (typeof raw === "boolean") return String(raw);
	return undefined;
}

function normalizeFieldValue(
	field: FieldDef,
	raw: string | undefined,
): string | undefined {
	if (raw === undefined) return undefined;
	if (field.kind === "number") {
		const parsed = Number(raw);
		return Number.isFinite(parsed) ? String(parsed) : undefined;
	}
	if (field.kind === "boolean") {
		return raw === "true" || raw === "false" ? raw : undefined;
	}
	return raw;
}

function generationValues(
	fields: FieldDef[],
	labels: Array<{ key: string; value: string }>,
	input: unknown,
): Record<string, string> {
	const byKey = new Map<string, string | undefined>();
	if (input && typeof input === "object" && !Array.isArray(input)) {
		for (const [key, value] of Object.entries(input)) {
			byKey.set(key, scalarValue(value));
		}
	}
	// 服务端生成时写入的标签是实际调用参数，覆盖原作业输入里的同名字段。
	for (const label of labels) byKey.set(label.key, label.value);
	const out: Record<string, string> = {};
	for (const field of fields) {
		let raw = byKey.get(field.key);
		if (raw === undefined) {
			for (const alias of field.aliases ?? []) {
				if (byKey.has(alias)) {
					raw = byKey.get(alias);
					break;
				}
			}
		}
		const normalized = normalizeFieldValue(field, raw);
		if (normalized !== undefined) out[field.key] = normalized;
	}
	return out;
}

function generationExtra(
	labels: Array<{ key: string; value: string }>,
	input: unknown,
): Record<string, unknown> {
	const extra: Record<string, unknown> = {};
	for (const label of labels) {
		if (
			GENERATION_KNOWN_KEYS.has(label.key) ||
			GENERATION_METADATA_KEYS.has(label.key) ||
			label.value.length > 1024 ||
			label.value.trimStart().startsWith("data:")
		) {
			continue;
		}
		const numeric = Number(label.value);
		extra[label.key] =
			label.value.trim() !== "" && Number.isFinite(numeric)
				? numeric
				: label.value === "true"
					? true
					: label.value === "false"
						? false
						: label.value;
	}
	if (input && typeof input === "object" && !Array.isArray(input)) {
		for (const [key, value] of Object.entries(input)) {
			if (
				GENERATION_KNOWN_KEYS.has(key) ||
				GENERATION_METADATA_KEYS.has(key) ||
				(typeof value !== "string" &&
					typeof value !== "number" &&
					typeof value !== "boolean")
			) {
				continue;
			}
			if (
				typeof value === "string" &&
				(value.length > 1024 || value.trimStart().startsWith("data:"))
			) {
				continue;
			}
			if (!(key in extra)) extra[key] = value;
		}
	}
	return extra;
}

function parseParameters(
	fields: FieldDef[],
	values: Record<string, string>,
	advanced: string,
): Record<string, unknown> {
	let extra: Record<string, unknown> = {};
	if (advanced.trim()) {
		const parsed: unknown = JSON.parse(advanced);
		if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
			throw new Error("高级参数必须是 JSON 对象");
		}
		extra = parsed as Record<string, unknown>;
	}
	const explicit: Record<string, unknown> = {};
	for (const field of fields) {
		const raw = values[field.key]?.trim() ?? "";
		if (!raw) continue;
		if (field.kind === "number") {
			const value = Number(raw);
			if (!Number.isFinite(value)) throw new Error(`${field.label}必须是数字`);
			if (field.min !== undefined && value < field.min) {
				throw new Error(`${field.label}不能小于 ${field.min}`);
			}
			if (field.max !== undefined && value > field.max) {
				throw new Error(`${field.label}不能大于 ${field.max}`);
			}
			explicit[field.key] = value;
		} else if (field.kind === "boolean") {
			if (raw !== "true" && raw !== "false") {
				throw new Error(`${field.label}必须选择 true 或 false`);
			}
			explicit[field.key] = raw === "true";
		} else {
			explicit[field.key] = raw;
		}
	}
	return { ...extra, ...explicit };
}

export function ReviewReworkDialog({
	assets,
	pending,
	error,
	onCancel,
	onSubmit,
	onVersionSelected,
}: {
	assets: AssetRef[];
	pending: boolean;
	error?: unknown;
	onCancel: () => void;
	onSubmit: (input: {
		assetId?: string;
		note: string;
		parameters?: Record<string, unknown>;
	}) => void;
	onVersionSelected?: (assetId: string) => void;
}) {
	const [note, setNote] = useState("");
	const [values, setValues] = useState<Record<string, string>>({});
	const [advanced, setAdvanced] = useState("");
	const [localError, setLocalError] = useState<string | null>(null);
	const [selectedVersionId, setSelectedVersionId] = useState<string | null>(
		null,
	);
	const initializedFor = useRef<string | null>(null);
	const first = assets[0] ?? null;
	const versionState = useSelectedAssetVersion(
		assets.length === 1 ? first : null,
		selectedVersionId,
		setSelectedVersionId,
	);
	const firstAssetVersions = useAssetVersions(first);
	const firstVersion = firstAssetVersions.versions[0] ?? first;
	const activeAssets =
		assets.length === 1
			? [versionState.selected ?? first].filter(
					(asset): asset is AssetRef => asset !== null,
				)
			: assets;
	const activeAsset = activeAssets[0] ?? null;
	const kinds = useMemo(
		() => new Set(activeAssets.map((asset) => asset.kind)),
		[activeAssets],
	);
	const fields = useMemo(
		() => FIELDS.filter((field) => fieldVisible(field, kinds)),
		[kinds],
	);
	const providerCatalog = useQuery({
		queryKey: ["provider-catalog"],
		queryFn: async () => (await configApi.providerCatalog()).data,
		staleTime: 5 * 60_000,
	});
	const modelChoices = useMemo(() => {
		const targetTypes = new Set<string>();
		if (kinds.has("image")) targetTypes.add("image");
		if (kinds.has("video")) targetTypes.add("video");
		if (targetTypes.size === 0) return [];
		const seen = new Set<string>();
		const choices: Array<{
			provider: string;
			providerName: string;
			model: string;
			label: string;
			detail: string;
		}> = [];
		for (const provider of providerCatalog.data?.providers ?? []) {
			for (const model of provider.models) {
				if (
					!targetTypes.has(model.model_type) ||
					model.needs_review ||
					model.available === false
				) {
					continue;
				}
				const key = `${provider.id}:${model.id}`;
				if (seen.has(key)) continue;
				seen.add(key);
				const note =
					provider.default_models.find((item) => item.id === model.id)?.note ??
					model.reason;
				const detail = `${model.available === true ? "实测可用" : ""}${model.available === true && note ? " · " : ""}${note ?? ""}`;
				choices.push({
					provider: provider.id,
					providerName: provider.name,
					model: model.id,
					label: `${provider.name} · ${model.id}${detail ? ` · ${detail}` : ""}`,
					detail,
				});
			}
		}
		return choices;
	}, [kinds, providerCatalog.data]);
	const providerChoices = useMemo(() => {
		const seen = new Map<string, string>();
		for (const provider of providerCatalog.data?.providers ?? []) {
			seen.set(provider.id, provider.name);
		}
		for (const choice of modelChoices) {
			if (!seen.has(choice.provider)) seen.set(choice.provider, choice.providerName);
		}
		return [...seen.entries()].map(([id, name]) => ({ id, name }));
	}, [modelChoices, providerCatalog.data]);
	const labels = useQuery({
		queryKey: ["asset-labels", activeAsset?.id],
		enabled: !!activeAsset?.id,
		queryFn: () => assetsApi.labels(activeAsset?.id as string),
	});
	const firstLabels = useQuery({
		queryKey: ["asset-labels", firstVersion?.id],
		enabled: !!firstVersion?.id,
		queryFn: () => assetsApi.labels(firstVersion?.id as string),
	});
	const generationJobId = labels.data?.data.find(
		(label) => label.key === "job_id",
	)?.value;
	const generationJob = useQuery({
		queryKey: ["job", generationJobId],
		enabled: !!generationJobId,
		queryFn: () => jobsApi.get(generationJobId as string),
		retry: false,
	});
	const firstGenerationJobId = firstLabels.data?.data.find(
		(label) => label.key === "job_id",
	)?.value;
	const firstGenerationJob = useQuery({
		queryKey: ["job", firstGenerationJobId],
		enabled: !!firstGenerationJobId,
		queryFn: () => jobsApi.get(firstGenerationJobId as string),
		retry: false,
	});

	useEffect(() => {
		const key = `${activeAsset?.id ?? ""}:${generationJobId ?? ""}:${firstVersion?.id ?? ""}:${firstGenerationJobId ?? ""}:${[...kinds].sort().join(",")}`;
		const waitingForVersions =
			assets.length === 1 &&
			(!versionState.ready || !firstAssetVersions.ready);
		const waitingForJob = !!generationJobId && !generationJob.isFetched;
		const waitingForFirstJob =
			!!firstGenerationJobId && !firstGenerationJob.isFetched;
		if (
			!activeAsset ||
			!firstVersion ||
			waitingForVersions ||
			!labels.isFetched ||
			waitingForJob ||
			!firstLabels.isFetched ||
			waitingForFirstJob ||
			initializedFor.current === key
		) {
			return;
		}
		initializedFor.current = key;
		const nextValues = generationValues(
			fields,
			labels.data?.data ?? [],
			generationJob.data?.data.input,
		);
		const firstSeed = generationValues(
			fields,
			firstLabels.data?.data ?? [],
			firstGenerationJob.data?.data.input,
		).seed;
		if (firstSeed !== undefined) nextValues.seed = firstSeed;
		setValues(nextValues);
		const extra = generationExtra(
			labels.data?.data ?? [],
			generationJob.data?.data.input,
		);
		setAdvanced(Object.keys(extra).length > 0 ? JSON.stringify(extra, null, 2) : "");
	}, [
		activeAsset,
		firstGenerationJob.data,
		firstGenerationJob.isFetched,
		firstGenerationJobId,
		firstLabels.data,
		firstLabels.isFetched,
		firstVersion,
		fields,
		generationJob.data,
		generationJob.isFetched,
		generationJobId,
		kinds,
		labels.data,
		labels.isFetched,
		firstAssetVersions.ready,
		versionState.ready,
	]);

	useEffect(() => {
		const onKey = (event: KeyboardEvent) => {
			if (event.key === "Escape" && !pending) onCancel();
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [onCancel, pending]);

	const submit = () => {
		const trimmed = note.trim();
		try {
			const parameters = parseParameters(fields, values, advanced);
			setLocalError(null);
			onSubmit({
				assetId: assets.length === 1 ? activeAsset?.id : undefined,
				note: trimmed,
				parameters:
					Object.keys(parameters).length > 0 ? parameters : undefined,
			});
		} catch (submitError) {
			setLocalError(
				submitError instanceof Error
					? submitError.message
					: "详细参数格式不正确",
			);
		}
	};

	const selectedProvider = (values.provider ?? "").trim();
	const currentModel = (values.model ?? "").trim();
	const visibleModelChoices = selectedProvider
		? modelChoices.filter((choice) => choice.provider === selectedProvider)
		: modelChoices;

	const names = activeAssets
		.slice(0, 3)
		.map((asset) => asset.rel_path.split(/[\\/]/).pop() || asset.id)
		.join("、");
	const more = assets.length > 3 ? ` 等 ${assets.length} 个素材` : "";
	const message =
		localError ??
		(error instanceof Error ? error.message : error ? String(error) : null);

	return (
		<div
			className="modal-backdrop"
			role="presentation"
			onMouseDown={(event) => {
				if (event.target === event.currentTarget && !pending) onCancel();
			}}
		>
			<section
				className="generate-modal review-rework-modal"
				role="dialog"
				aria-modal="true"
				aria-labelledby="review-rework-title"
				data-testid="review-rework-dialog"
			>
				<header className="modal-head">
					<div>
						<h2 id="review-rework-title">
							{assets.length > 1
								? `批量修改 · ${assets.length} 个素材`
								: "修改素材"}
						</h2>
						<p>
							{names}
							{more}
						</p>
					</div>
					<button
						type="button"
						className="ghost small"
						onClick={onCancel}
						disabled={pending}
					>
						关闭
					</button>
				</header>
				<div className="modal-body review-rework-body">
					<div className="review-rework-preview">
						<div className="review-rework-thumb">
							{activeAsset &&
							(activeAsset.kind === "image" || activeAsset.kind === "video") ? (
								<img
									data-testid="review-rework-thumb"
									src={`/api/v1/assets/${encodeURIComponent(activeAsset.id)}/thumb?w=480`}
									alt={activeAsset.rel_path}
								/>
							) : (
								<span className="asset-thumb placeholder">
									{activeAsset?.kind ?? "无素材"}
								</span>
							)}
						</div>
						<div className="review-rework-preview-meta">
							{assets.length === 1 ? (
								<AssetVersionPicker
									versions={versionState.versions}
									selectedId={versionState.selected?.id ?? activeAsset?.id}
									onSelect={(id) => {
										setSelectedVersionId(id);
										onVersionSelected?.(id);
									}}
									testId="review-rework-versions"
								/>
							) : (
								<span className="muted">批量修改 {assets.length} 个素材</span>
							)}
							{activeAsset ? (
								<span className="muted review-rework-filename" title={activeAsset.rel_path}>
									{activeAsset.rel_path.split(/[\\/]/).pop() || activeAsset.id}
								</span>
							) : null}
						</div>
					</div>
					<label className="job-field review-rework-note">
						<span className="job-field-label">修改要求</span>
						<textarea
							data-testid="review-rework-note"
							rows={3}
							value={note}
							placeholder="可选：说明需要修改的画面、节奏、风格或具体问题"
							onChange={(event) => setNote(event.target.value)}
						/>
					</label>
					<div className="review-rework-grid">
						{fields.map((field) => (
							<label className="job-field" key={field.key}>
								<span className="job-field-label">{field.label}</span>
								{field.key === "provider" ? (
									<select
										data-testid="review-rework-provider"
										value={values.provider ?? ""}
										onChange={(event) => {
											const nextProvider = event.target.value;
											setValues((current) => {
												if (!nextProvider) {
													return { ...current, provider: "" };
												}
												const model = (current.model ?? "").trim();
												const options = modelChoices.filter(
													(choice) => choice.provider === nextProvider,
												);
												const compatible =
													model && options.some((choice) => choice.model === model);
												return {
													...current,
													provider: nextProvider,
													model: compatible
														? model
														: (options[0]?.model ?? ""),
												};
											});
										}}
									>
										<option value="">沿用首次生成</option>
										{providerChoices.map((provider) => (
											<option key={provider.id} value={provider.id}>
												{provider.name}（{provider.id}）
											</option>
										))}
										{selectedProvider &&
										!providerChoices.some((provider) => provider.id === selectedProvider) ? (
											<option value={selectedProvider}>{selectedProvider}</option>
										) : null}
									</select>
								) : field.key === "model" ? (
									<select
										data-testid="review-rework-model"
										value={values.model ?? ""}
										onChange={(event) => {
											const nextModel = event.target.value;
											setValues((current) => {
												if (!nextModel) return { ...current, model: "" };
												const provider = (current.provider ?? "").trim();
												const choice =
													modelChoices.find(
														(item) =>
															item.model === nextModel &&
															(!provider || item.provider === provider),
													) ?? modelChoices.find((item) => item.model === nextModel);
												return {
													...current,
													model: nextModel,
													...(choice && !provider
														? { provider: choice.provider }
														: {}),
												};
											});
										}}
									>
										<option value="">沿用首次生成</option>
										{visibleModelChoices.map((choice) => (
											<option
												key={`${choice.provider}:${choice.model}`}
												value={choice.model}
											>
												{selectedProvider
													? `${choice.model}${choice.detail ? ` · ${choice.detail}` : ""}`
													: choice.label}
											</option>
										))}
										{currentModel &&
										!visibleModelChoices.some(
											(choice) => choice.model === currentModel,
										) ? (
											<option value={currentModel}>{currentModel}</option>
										) : null}
									</select>
								) : field.kind === "boolean" ? (
									<select
										data-testid={`review-rework-${field.key}`}
										value={values[field.key] ?? ""}
										onChange={(event) =>
											setValues((current) => ({
												...current,
												[field.key]: event.target.value,
											}))
										}
									>
										<option value="">不覆盖</option>
										<option value="true">true</option>
										<option value="false">false</option>
									</select>
								) : field.multiline ? (
									<textarea
										data-testid={`review-rework-${field.key}`}
										rows={3}
										value={values[field.key] ?? ""}
										placeholder={field.placeholder}
										onChange={(event) =>
											setValues((current) => ({
												...current,
												[field.key]: event.target.value,
											}))
										}
									/>
								) : (
									<input
										data-testid={`review-rework-${field.key}`}
										type={field.kind === "number" ? "number" : "text"}
										min={field.min}
										max={field.max}
										step={field.step}
										value={values[field.key] ?? ""}
										placeholder={field.placeholder}
										readOnly={field.readOnly}
										onChange={(event) =>
											setValues((current) => ({
												...current,
												[field.key]: event.target.value,
											}))
										}
									/>
								)}
							</label>
						))}
					</div>
					<label className="job-field review-rework-advanced">
						<span className="job-field-label">高级参数（JSON 对象）</span>
						<textarea
							data-testid="review-rework-advanced"
							rows={3}
							value={advanced}
							placeholder='例如 {"denoise": 0.55, "lora_strength": 0.8}'
							onChange={(event) => setAdvanced(event.target.value)}
						/>
					</label>
					<p className="muted review-rework-hint">
						留空字段沿用原素材或项目默认；已填写的准确参数会随本次修改记录保存，
						原素材不会被覆盖。
					</p>
					{message ? <p className="form-error">{message}</p> : null}
				</div>
				<footer className="modal-actions">
					<button
						type="button"
						className="ghost"
						onClick={onCancel}
						disabled={pending}
					>
						取消
					</button>
					<button
						type="button"
						className="primary"
						data-testid="review-rework-submit"
						onClick={submit}
						disabled={pending}
					>
						{pending ? "提交中…" : "提交修改"}
					</button>
				</footer>
			</section>
		</div>
	);
}
