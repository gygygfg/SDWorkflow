import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";

import { configApi } from "../../shared/api/config";
import { jobsApi } from "../../shared/api/jobs";
import { projectsApi } from "../../shared/api/projects";
import type { Job } from "../../shared/api/types";
import { activePolling } from "../../shared/query";

export function useAllJobsQuery(queryKey: unknown[]) {
	return useQuery({
		queryKey,
		queryFn: () => jobsApi.list(undefined, 100),
		refetchInterval: activePolling<Job>(3000),
	});
}

export function useProjectNames() {
	const projects = useQuery({
		queryKey: ["projects"],
		queryFn: () => projectsApi.list(100),
	});
	const names = useMemo(() => {
		const map = new Map<string, string>();
		for (const project of projects.data?.data ?? []) {
			map.set(project.id, project.name);
		}
		return map;
	}, [projects.data]);
	return { projects, names };
}

export function groupJobsByProject(visible: Job[]) {
	const groups = new Map<string, Job[]>();
	for (const job of visible) {
		const list = groups.get(job.project_id) ?? [];
		list.push(job);
		groups.set(job.project_id, list);
	}
	return groups;
}

export function summarizeJob(value: unknown): string {
	if (value && typeof value === "object" && "prompt" in value) {
		const prompt = (value as { prompt?: unknown }).prompt;
		if (typeof prompt === "string" && prompt.trim()) return prompt;
	}
	const fields = flattenJobFields(value).slice(0, 3);
	if (fields.length > 0) {
		return fields.map((field) => `${field.label}=${field.value}`).join(" · ");
	}
	return "—";
}

export function JobSummaryFields({ job, time }: { job: Job; time: string }) {
	return (
		<>
			<span className={`state ${job.state}`}>{job.state}</span>
			<span className="job-kind">{job.kind}</span>
			<span className="job-input">{summarizeJob(job.input)}</span>
			<span className="job-time">{time}</span>
		</>
	);
}

type PathPart = string | number;
export type JobFieldKind = "text" | "number" | "boolean";

export type JobField = {
	path: string;
	label: string;
	value: string;
	multiline: boolean;
	kind: JobFieldKind;
	required: boolean;
	parts: PathPart[];
};

type CollectMode = "detail" | "retry";

function pathLeaf(parts: PathPart[]): string | undefined {
	for (let index = parts.length - 1; index >= 0; index -= 1) {
		const part = parts[index];
		if (typeof part === "string") return part;
	}
	return undefined;
}

function fieldPath(parts: PathPart[]): string {
	let out = "";
	for (const part of parts) {
		if (typeof part === "number") out += `[${part}]`;
		else out += out ? `.${part}` : part;
	}
	return out;
}

function internalKey(key: string): boolean {
	return [
		"prompt_session_id",
		"agent_session_id",
		"revision_of",
		"revision_asset_id",
		"revision_request",
		"revision_index",
	].includes(key);
}

const LABELS: Record<string, string> = {
	prompt: "提示词",
	description: "说明",
	final_prompt: "最终提示词",
	provider: "调用渠道",
	model: "调用模型",
	operation: "执行方式",
	width: "宽度",
	height: "高度",
	fps: "帧率",
	duration_s: "时长（秒）",
	count: "生成数量",
	n: "生成数量",
	seed: "种子",
	seeds: "全部种子",
	steps: "采样步数",
	sampler: "采样器",
	sampler_name: "采样器",
	scheduler: "调度器",
	cfg: "CFG",
	negative: "负面词",
	ai_refine: "AI 自动优化",
	ai_refine_rounds: "优化轮数",
	lora_name: "LoRA 模型",
	lora_strength: "LoRA 强度",
	include_project_settings: "引用工程设定",
	include_style_card: "引用风格卡",
	include_character_cards: "引用角色卡",
	first_frame_asset_id: "首帧素材",
	last_frame_asset_id: "末帧素材",
	reference_asset_ids: "参考图素材列表",
	reference_assets: "参考图（带职责）",
	reference_images: "实际发送参考图",
	post_tts: "台词后配音",
	shot_id: "镜号",
	episode: "集数",
	scene_id: "场次",
	shot_size: "景别",
	camera_move: "运镜",
	emotion: "情绪",
	transition: "转场",
	shot_context: "镜头约束",
	action: "动作",
	camera: "镜头语言",
	lighting: "光线",
	mood: "氛围",
	location: "环境",
	style: "风格",
	applied_to_prompt: "skill 已用于改写",
	assembly: "拼装方式",
	asset_id: "素材",
	asset_ids: "生成素材列表",
	mask_asset_id: "遮罩素材",
	hash: "内容哈希",
	mime: "媒体格式",
	edited: "局部重绘",
	usage: "用量",
	skill_id: "提示词 skill",
	skill_title: "skill 名称",
	skill_source_kind: "skill 来源类型",
	skill_source_url: "skill 来源链接",
	session_id: "提示词子会话",
	agent_session_id: "触发 Agent 会话",
	revision_asset_id: "修改来源素材",
	rounds: "细化轮数",
	original_chars: "原始字符数",
	final_chars: "最终字符数",
	error: "错误",
	text: "文本",
};

function fieldLabel(path: string): string {
	const withoutIndexes = path.replace(/\[[0-9]+\]/g, "");
	const leaf = withoutIndexes.split(".").pop() ?? path;
	const label = LABELS[leaf] ?? leaf;
	return path === leaf ? label : `${label} · ${path}`;
}

function requiredPath(path: string): boolean {
	const leaf = path.replace(/\[[0-9]+\]/g, "").split(".").pop();
	return [
		"prompt",
		"width",
		"height",
		"n",
		"duration_s",
		"fps",
		"ai_refine",
		"ai_refine_rounds",
	].includes(leaf ?? "");
}

function multilinePath(path: string): boolean {
	const leaf = path.replace(/\[[0-9]+\]/g, "").split(".").pop();
	return ["prompt", "final_prompt", "negative", "text", "output", "focus"].includes(
		leaf ?? "",
	);
}

function collectJobFields(
	value: unknown,
	parts: PathPart[],
	out: JobField[],
	mode: CollectMode,
): void {
	if (Array.isArray(value)) {
		const leaf = pathLeaf(parts);
		if (mode === "retry" && leaf === "seeds" && value.length <= 1) return;
		value.forEach((item, index) => {
			collectJobFields(item, [...parts, index], out, mode);
		});
		return;
	}
	if (value && typeof value === "object") {
		for (const [key, child] of Object.entries(value)) {
			if (mode === "retry" && internalKey(key)) continue;
			collectJobFields(child, [...parts, key], out, mode);
		}
		return;
	}
	if (value === null || value === undefined) return;
	if (typeof value === "string" && value.trimStart().startsWith("data:")) {
		if (mode === "retry") return;
		const path = fieldPath(parts);
		out.push({
			path,
			label: fieldLabel(path),
			value: "（内嵌媒体数据，不展开）",
			multiline: false,
			kind: "text",
			required: false,
			parts,
		});
		return;
	}
	const path = fieldPath(parts);
	const kind: JobFieldKind =
		typeof value === "number"
			? "number"
			: typeof value === "boolean"
				? "boolean"
				: "text";
	const text = String(value);
	out.push({
		path,
		label: fieldLabel(path),
		value: text,
		multiline:
			kind === "text" &&
			(text.includes("\n") || text.length > 110 || multilinePath(path)),
		kind,
		required: requiredPath(path),
		parts,
	});
}

function sortJobFields(fields: JobField[]): JobField[] {
	const priority: Record<string, number> = {
		prompt: 0,
		description: 1,
		provider: 2,
		model: 3,
		operation: 4,
		width: 5,
		height: 6,
		fps: 7,
		duration_s: 8,
		count: 9,
		n: 9,
		seed: 10,
		seeds: 11,
		steps: 12,
		sampler: 13,
		sampler_name: 13,
		scheduler: 14,
		cfg: 15,
		negative: 16,
		ai_refine: 17,
		ai_refine_rounds: 18,
		lora_name: 36,
		lora_strength: 37,
		first_frame_asset_id: 19,
		last_frame_asset_id: 19,
		asset_id: 20,
		asset_ids: 20,
		mask_asset_id: 21,
		final_prompt: 22,
		skill_id: 23,
		skill_title: 24,
		skill_source_kind: 25,
		skill_source_url: 26,
		session_id: 27,
		rounds: 28,
		original_chars: 29,
		final_chars: 30,
	};
	return [...fields].sort((left, right) => {
		const leftLeaf = left.path.replace(/\[[0-9]+\]/g, "").split(".").pop() ?? "";
		const rightLeaf = right.path.replace(/\[[0-9]+\]/g, "").split(".").pop() ?? "";
		return (
			(priority[leftLeaf] ?? 100) - (priority[rightLeaf] ?? 100) ||
			left.path.localeCompare(right.path)
		);
	});
}

export function flattenJobFields(value: unknown): JobField[] {
	const fields: JobField[] = [];
	collectJobFields(value, [], fields, "detail");
	return sortJobFields(fields);
}

export function retryJobFields(kind: string, input: unknown): JobField[] {
	const fields: JobField[] = [];
	collectJobFields(input, [], fields, "retry");
	const media = kind === "image" || kind === "video";
	const known: [string, JobFieldKind, string][] = [
		["prompt", "text", ""],
		["description", "text", ""],
	];
	if (media) {
		known.push(
			["width", "number", kind === "video" ? "1280" : "1024"],
			["height", "number", kind === "video" ? "720" : "1024"],
			["n", "number", "1"],
			["ai_refine", "boolean", "true"],
			["ai_refine_rounds", "number", "2"],
			["include_project_settings", "boolean", "true"],
			["include_style_card", "boolean", "true"],
			["include_character_cards", "boolean", "true"],
			["seed", "number", ""],
			["negative", "text", ""],
			["lora_name", "text", ""],
			["lora_strength", "number", ""],
		);
	}
	if (kind === "video") {
		known.push(
			["duration_s", "number", "6"],
			["fps", "number", "24"],
			["first_frame_asset_id", "text", ""],
			["last_frame_asset_id", "text", ""],
			["post_tts", "boolean", "false"],
			["shot_id", "text", ""],
			["scene_id", "text", ""],
			["shot_size", "text", ""],
			["camera_move", "text", ""],
		);
	}
	if (kind === "image") {
		known.push(
			["asset_id", "text", ""],
			["mask_asset_id", "text", ""],
		);
	}
	for (const [key, fieldKind, fallback] of known) {
		if (fields.some((field) => field.path === key)) continue;
		const path = key;
		fields.push({
			path,
			label: fieldLabel(path),
			value: fallback,
			multiline: false,
			kind: fieldKind,
			required: requiredPath(path),
			parts: [key],
		});
	}
	return sortJobFields(fields);
}

function parseBoolean(raw: string): boolean | null {
	switch (raw.toLowerCase()) {
		case "true":
		case "1":
		case "yes":
		case "y":
		case "是":
		case "开":
			return true;
		case "false":
		case "0":
		case "no":
		case "n":
		case "否":
		case "关":
			return false;
		default:
			return null;
	}
}

function deletePath(root: unknown, parts: PathPart[]): void {
	let current: unknown = root;
	for (let index = 0; index < parts.length - 1; index += 1) {
		const part = parts[index];
		if (!current || typeof current !== "object") return;
		current = Array.isArray(current)
			? current[part as number]
			: (current as Record<string, unknown>)[part as string];
	}
	if (!current || typeof current !== "object" || parts.length === 0) return;
	const last = parts[parts.length - 1];
	if (Array.isArray(current) && typeof last === "number") return;
	if (!Array.isArray(current) && typeof last === "string") {
		delete (current as Record<string, unknown>)[last];
	}
}

function setPath(root: unknown, parts: PathPart[], value: unknown): void {
	if (!root || typeof root !== "object" || parts.length === 0) return;
	let current: Record<string, unknown> | unknown[] = root as
		| Record<string, unknown>
		| unknown[];
	for (let index = 0; index < parts.length; index += 1) {
		const part = parts[index];
		const last = index === parts.length - 1;
		if (Array.isArray(current) && typeof part === "number") {
			if (last) {
				current[part] = value;
				return;
			}
			if (!current[part] || typeof current[part] !== "object") {
				current[part] = typeof parts[index + 1] === "number" ? [] : {};
			}
			current = current[part] as Record<string, unknown> | unknown[];
			continue;
		}
		if (Array.isArray(current) || typeof part !== "string") return;
		if (last) {
			current[part] = value;
			return;
		}
		if (!current[part] || typeof current[part] !== "object") {
			current[part] = typeof parts[index + 1] === "number" ? [] : {};
		}
		current = current[part] as Record<string, unknown> | unknown[];
	}
}

export function restoreJobFields(original: unknown, fields: JobField[]): unknown {
	const restored =
		original && typeof original === "object" && !Array.isArray(original)
			? structuredClone(original)
			: {};
	for (const field of fields) {
		const raw = field.value.trim();
		if (!raw) {
			if (field.required) throw new Error(`“${field.label}”不能为空`);
			deletePath(restored, field.parts);
			continue;
		}
		let value: unknown = field.value;
		if (field.kind === "boolean") {
			const parsed = parseBoolean(raw);
			if (parsed === null) throw new Error(`“${field.label}”必须填 true / false`);
			value = parsed;
		} else if (field.kind === "number") {
			const parsed = Number(raw);
			if (!Number.isFinite(parsed)) throw new Error(`“${field.label}”必须是数字`);
			value = parsed;
		}
		setPath(restored, field.parts, value);
	}
	return restored;
}

export function StructuredJobFields({
	value,
	emptyText = "没有可展示的字段",
}: {
	value: unknown;
	emptyText?: string;
}) {
	const fields = useMemo(() => flattenJobFields(value), [value]);
	if (fields.length === 0) return <p className="muted">{emptyText}</p>;
	return (
		<div className="job-fields">
			{fields.map((field) => (
				<label className="job-field" key={field.path}>
					<span className="job-field-label">{field.label}</span>
					{field.multiline ? (
						<textarea
							data-field-path={field.path}
							readOnly
							rows={Math.min(8, Math.max(3, Math.ceil(field.value.length / 42)))}
							value={field.value}
						/>
					) : (
						<input
							data-field-path={field.path}
							readOnly
							value={field.value}
						/>
					)}
				</label>
			))}
		</div>
	);
}

export function EditableJobFields({
	fields,
	onChange,
	kind,
}: {
	fields: JobField[];
	onChange: (fields: JobField[]) => void;
	kind?: string;
}) {
	const providerCatalog = useQuery({
		queryKey: ["provider-catalog"],
		queryFn: async () => (await configApi.providerCatalog()).data,
		staleTime: 5 * 60_000,
	});
	const providerChoices = useMemo(
		() =>
			(providerCatalog.data?.providers ?? []).map((provider) => ({
				id: provider.id,
				name: provider.name,
			})),
		[providerCatalog.data],
	);
	const modelChoices = useMemo(() => {
		const modelType = kind === "video" ? "video" : kind === "image" ? "image" : null;
		if (!modelType) return [];
		const seen = new Set<string>();
		const choices: Array<{ provider: string; model: string; label: string; detail: string }> = [];
		for (const provider of providerCatalog.data?.providers ?? []) {
			for (const model of provider.models) {
				if (
					model.model_type !== modelType ||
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
					model: model.id,
					label: `${provider.name} · ${model.id}${detail ? ` · ${detail}` : ""}`,
					detail,
				});
			}
		}
		return choices;
	}, [kind, providerCatalog.data]);
	const setFieldValue = (target: JobField, value: string, extra?: Record<string, string>) => {
		onChange(
			fields.map((field) => {
				if (field.path === target.path) return { ...field, value };
				if (extra && field.path in extra) return { ...field, value: extra[field.path] };
				return field;
			}),
		);
	};
	const fieldValue = (path: string) =>
		fields.find((field) => field.path === path)?.value.trim() ?? "";
	return (
		<div className="job-fields">
			{fields.map((field) => {
				const selectedProvider = fieldValue("provider");
				const visibleModels = selectedProvider
					? modelChoices.filter((choice) => choice.provider === selectedProvider)
					: modelChoices;
				if (field.path === "provider") {
					return (
						<label className="job-field" key={field.path}>
							<span className="job-field-label">{field.label}</span>
							<select
								data-field-path={field.path}
								value={field.value}
								onChange={(event) => {
									const nextProvider = event.target.value;
									if (!nextProvider) {
										setFieldValue(field, "");
										return;
									}
									const currentModel = fieldValue("model");
									const options = modelChoices.filter(
										(choice) => choice.provider === nextProvider,
									);
									const compatible =
										currentModel &&
										options.some((choice) => choice.model === currentModel);
									setFieldValue(field, nextProvider, {
										model: compatible
											? currentModel
											: (options[0]?.model ?? ""),
									});
								}}
							>
								<option value="">自动路由</option>
								{providerChoices.map((provider) => (
									<option key={provider.id} value={provider.id}>
										{provider.name}（{provider.id}）
									</option>
								))}
								{field.value && !providerChoices.some((item) => item.id === field.value) ? (
									<option value={field.value}>{field.value}</option>
								) : null}
							</select>
						</label>
					);
				}
				if (field.path === "model") {
					const currentModel = field.value.trim();
					return (
						<label className="job-field" key={field.path}>
							<span className="job-field-label">{field.label}</span>
							<select
								data-field-path={field.path}
								value={field.value}
								onChange={(event) => {
									const nextModel = event.target.value;
									if (!nextModel) {
										setFieldValue(field, "");
										return;
									}
									const choice =
										visibleModels.find((item) => item.model === nextModel) ??
										modelChoices.find((item) => item.model === nextModel);
									setFieldValue(
										field,
										nextModel,
										choice && !selectedProvider
											? { provider: choice.provider }
											: undefined,
									);
								}}
							>
								<option value="">自动路由</option>
								{visibleModels.map((choice) => (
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
								!visibleModels.some((choice) => choice.model === currentModel) ? (
									<option value={currentModel}>{currentModel}</option>
								) : null}
							</select>
						</label>
					);
				}
				return (
					<label className="job-field" key={field.path}>
						<span className="job-field-label">{field.label}</span>
						{field.multiline ? (
							<textarea
								data-field-path={field.path}
								rows={Math.min(8, Math.max(3, Math.ceil(field.value.length / 42)))}
								value={field.value}
								onChange={(event) => setFieldValue(field, event.target.value)}
							/>
						) : (
							<input
								data-field-path={field.path}
								value={field.value}
								onChange={(event) => setFieldValue(field, event.target.value)}
							/>
						)}
					</label>
				);
			})}
		</div>
	);
}
