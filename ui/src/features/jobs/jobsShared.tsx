import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";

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
		"revision_of",
		"revision_request",
		"revision_index",
	].includes(key);
}

function duplicateOutputRootKey(key: string): boolean {
	return [
		"provider",
		"model",
		"seed",
		"seeds",
		"width",
		"height",
		"fps",
		"duration_s",
		"count",
		"invocations",
		"ai_refine",
		"fallback_from",
		"fallback_used",
		"fallback_index",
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
	ai_refine: "AI 细化",
	ai_refine_rounds: "细化轮数",
	first_frame_asset_id: "首帧素材",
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
	rootHasExecution: boolean,
	atRoot: boolean,
): void {
	if (Array.isArray(value)) {
		const leaf = pathLeaf(parts);
		if (leaf === "seeds" && value.length <= 1) return;
		value.forEach((item, index) => {
			collectJobFields(
				item,
				[...parts, index],
				out,
				mode,
				rootHasExecution,
				false,
			);
		});
		return;
	}
	if (value && typeof value === "object") {
		for (const [key, child] of Object.entries(value)) {
			if (mode === "retry" && internalKey(key)) continue;
			if (atRoot && mode === "detail" && rootHasExecution && duplicateOutputRootKey(key))
				continue;
			collectJobFields(
				child,
				[...parts, key],
				out,
				mode,
				rootHasExecution,
				false,
			);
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
		first_frame_asset_id: 19,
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
	const rootHasExecution =
		!!value &&
		typeof value === "object" &&
		!(Array.isArray(value)) &&
		typeof (value as { execution?: unknown }).execution === "object";
	const fields: JobField[] = [];
	collectJobFields(value, [], fields, "detail", rootHasExecution, true);
	return sortJobFields(fields);
}

export function retryJobFields(kind: string, input: unknown): JobField[] {
	const fields: JobField[] = [];
	collectJobFields(input, [], fields, "retry", false, true);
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
			["seed", "number", ""],
			["negative", "text", ""],
		);
	}
	if (kind === "video") {
		known.push(
			["duration_s", "number", "6"],
			["fps", "number", "24"],
			["first_frame_asset_id", "text", ""],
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
}: {
	fields: JobField[];
	onChange: (fields: JobField[]) => void;
}) {
	return (
		<div className="job-fields">
			{fields.map((field, index) => (
				<label className="job-field" key={field.path}>
					<span className="job-field-label">{field.label}</span>
					{field.multiline ? (
						<textarea
							data-field-path={field.path}
							rows={Math.min(8, Math.max(3, Math.ceil(field.value.length / 42)))}
							value={field.value}
							onChange={(event) => {
								const next = [...fields];
								next[index] = { ...field, value: event.target.value };
								onChange(next);
							}}
						/>
					) : (
						<input
							data-field-path={field.path}
							value={field.value}
							onChange={(event) => {
								const next = [...fields];
								next[index] = { ...field, value: event.target.value };
								onChange(next);
							}}
						/>
					)}
				</label>
			))}
		</div>
	);
}
