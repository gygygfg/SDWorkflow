import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
	type PointerEvent as ReactPointerEvent,
	useEffect,
	useMemo,
	useRef,
	useState,
} from "react";
import { ApiError } from "../../shared/api/client";
import type {
	JobKind,
	ResourceScope,
	Workflow,
	WorkflowRun,
} from "../../shared/api/types";
import {
	workflowsApi,
	workflowsQueryKey,
} from "../../shared/api/workflows";
import { must } from "../../shared/must";
import { activePolling } from "../../shared/query";
import { WorkflowInputEditor } from "./WorkflowInputEditor";

const DEFAULT_DOC = {
	nodes: [
		{ id: "n1", kind: "text", prompt: "写一段关于 {{input.topic}} 的分镜描述" },
	],
};

const KINDS: JobKind[] = ["text", "image", "video", "audio", "asr", "vision"];

type DocNode = {
	id?: string;
	kind?: string;
	prompt?: string;
	label?: string;
	when?: string | null;
	depends_on?: string[];
	options?: unknown;
	matrix?: unknown;
	loop?: unknown;
	discussion?: unknown;
	position?: { x?: number; y?: number };
	[key: string]: unknown;
};

type DocShape = {
	nodes?: DocNode[];
	[key: string]: unknown;
};

function pretty(value: unknown): string {
	return JSON.stringify(value, null, 2);
}

function parseDoc(text: string): DocShape | null {
	try {
		const value = JSON.parse(text) as unknown;
		return value && typeof value === "object" && !Array.isArray(value)
			? (value as DocShape)
			: null;
	} catch {
		return null;
	}
}

function nodeId(node: DocNode): string {
	return typeof node.id === "string" && node.id.trim() ? node.id : "";
}

function asText(value: unknown): string {
	return typeof value === "string" ? value : "";
}

function asObject(value: unknown): Record<string, unknown> | null {
	return value && typeof value === "object" && !Array.isArray(value)
		? (value as Record<string, unknown>)
		: null;
}

function asStringArray(value: unknown): string[] {
	return Array.isArray(value) ? value.map((item) => String(item)) : [];
}

function splitList(text: string): string[] {
	return text
		.split(/[,，\n]/)
		.map((item) => item.trim())
		.filter(Boolean);
}

function jsonPreview(value: unknown, fallback = "—"): string {
	if (value === undefined || value === null) return fallback;
	if (typeof value === "string") return value.trim() || fallback;
	if (Array.isArray(value)) {
		return value.length ? value.map(String).join(", ") : fallback;
	}
	if (typeof value === "object") {
		const text = JSON.stringify(value);
		return text && text !== "{}" && text !== "[]" ? text : fallback;
	}
	return String(value);
}

function nodeLoop(node: DocNode): { var: string; items: string[] } {
	const loop = asObject(node.loop);
	return {
		var: asText(loop?.var),
		items: asStringArray(loop?.items),
	};
}

function nodeDiscussion(node: DocNode): {
	participants: string[];
	rounds: number;
	synthesis: boolean;
} {
	const discussion = asObject(node.discussion);
	const rounds = Number(discussion?.rounds);
	return {
		participants: asStringArray(discussion?.participants),
		rounds: Number.isFinite(rounds) && rounds > 0 ? rounds : 2,
		synthesis: discussion?.synthesis !== false,
	};
}

type JsonParseResult<T> = { value: T } | { error: string };

function parseJsonObjectText(
	text: string,
	field: string,
): JsonParseResult<Record<string, unknown>> {
	try {
		const parsed: unknown = JSON.parse(text || "{}");
		const value = asObject(parsed);
		if (!value) return { error: `${field} 必须是 JSON 对象` };
		return { value };
	} catch (parseError) {
		return {
			error: `${field} 不是合法 JSON：${parseError instanceof Error ? parseError.message : String(parseError)}`,
		};
	}
}

function validateMatrixEntries(
	object: Record<string, unknown>,
): JsonParseResult<Record<string, string[]>> {
	const matrix: Record<string, string[]> = {};
	for (const [key, value] of Object.entries(object)) {
		if (
			!Array.isArray(value) ||
			value.some((item) => typeof item !== "string")
		) {
			return { error: `matrix.${key} 必须是字符串数组` };
		}
		matrix[key] = value as string[];
	}
	return { value: matrix };
}

function parseMatrixText(
	text: string,
): JsonParseResult<Record<string, string[]>> {
	let parsed: unknown;
	try {
		parsed = JSON.parse(text || "{}");
	} catch (parseError) {
		return {
			error: `matrix 不是合法 JSON：${parseError instanceof Error ? parseError.message : String(parseError)}`,
		};
	}
	const object = asObject(parsed);
	if (!object) return { error: "matrix 必须是 JSON 对象（变量 → 字符串数组）" };
	return validateMatrixEntries(object);
}

type LoopResult = {
	ok: boolean;
	hasLoop: boolean;
	loopVar: string;
	loopItems: string[];
};

function validateLoop(
	loopVar: string,
	loopItems: string,
	matrix: Record<string, string[]>,
): LoopResult | string {
	const nextLoopVar = loopVar.trim();
	const nextLoopItems = splitList(loopItems);
	const hasLoop = nextLoopVar !== "" || nextLoopItems.length > 0;
	if (hasLoop && (!nextLoopVar || nextLoopItems.length === 0)) {
		return "loop 需要同时填写变量名和取值";
	}
	if (hasLoop && Object.keys(matrix).length > 0)
		return "matrix 与 loop 只能二选一";
	return { ok: true, hasLoop, loopVar: nextLoopVar, loopItems: nextLoopItems };
}

type DiscussionResult = {
	hasDiscussion: boolean;
	participants: string[];
	rounds: number;
};

function validateDiscussion(
	node: DocNode,
	participants: string,
	rounds: string,
	hasLoop: boolean,
	matrix: Record<string, string[]>,
): DiscussionResult | string {
	const nextParticipants = splitList(participants);
	const hasDiscussion = nextParticipants.length > 0;
	const roundsNumber = rounds.trim() === "" ? 2 : Number(rounds);
	if (!hasDiscussion)
		return { hasDiscussion: false, participants: [], rounds: roundsNumber };
	if (String(node.kind ?? "text") !== "text")
		return "discussion 只能用于 text 节点";
	if (nextParticipants.length < 2 || nextParticipants.length > 6) {
		return "讨论参与者需要 2-6 人";
	}
	if (!Number.isInteger(roundsNumber) || roundsNumber < 1 || roundsNumber > 5) {
		return "讨论轮数必须是 1-5 的整数";
	}
	if (hasLoop || Object.keys(matrix).length > 0)
		return "discussion 不能叠加 matrix/loop";
	return {
		hasDiscussion,
		participants: nextParticipants,
		rounds: roundsNumber,
	};
}

type PositionResult = { value?: { x: number; y: number } } | { error: string };

function parsePositionText(posX: string, posY: string): PositionResult {
	const rawX = posX.trim();
	const rawY = posY.trim();
	if (!rawX && !rawY) return { value: undefined };
	const x = Number(rawX);
	const y = Number(rawY);
	if (!rawX || !rawY || !Number.isFinite(x) || !Number.isFinite(y)) {
		return { error: "画布坐标需要同时填写 x 和 y" };
	}
	if (Math.abs(x) > 1_000_000 || Math.abs(y) > 1_000_000) {
		return { error: "画布坐标超出范围" };
	}
	return { value: { x: Math.round(x), y: Math.round(y) } };
}

type NodeParamsEditorProps = {
	node: DocNode;
	index: number;
	disabled: boolean;
	onPatch: (index: number, patch: Partial<DocNode>) => void;
};

function NodeParamsEditor({
	node,
	index,
	disabled,
	onPatch,
}: NodeParamsEditorProps) {
	const loop = nodeLoop(node);
	const discussion = nodeDiscussion(node);
	const position = persistedPosition(node);
	const storedLabel = asText(node.label);
	const storedWhen = asText(node.when);
	const storedOptions = pretty(node.options ?? {});
	const storedMatrix = pretty(node.matrix ?? {});
	const storedLoopVar = loop.var;
	const storedLoopItems = loop.items.join(", ");
	const storedParticipants = discussion.participants.join(", ");
	const storedRounds = String(discussion.rounds);
	const storedSynthesis = discussion.synthesis;
	const storedPosX = position ? String(Math.round(position.x)) : "";
	const storedPosY = position ? String(Math.round(position.y)) : "";

	const [label, setLabel] = useState(storedLabel);
	const [when, setWhen] = useState(storedWhen);
	const [optionsText, setOptionsText] = useState(storedOptions);
	const [matrixText, setMatrixText] = useState(storedMatrix);
	const [loopVar, setLoopVar] = useState(storedLoopVar);
	const [loopItems, setLoopItems] = useState(storedLoopItems);
	const [participants, setParticipants] = useState(storedParticipants);
	const [rounds, setRounds] = useState(storedRounds);
	const [synthesis, setSynthesis] = useState(storedSynthesis);
	const [posX, setPosX] = useState(storedPosX);
	const [posY, setPosY] = useState(storedPosY);
	const [error, setError] = useState<string | null>(null);

	useEffect(() => {
		setLabel(storedLabel);
		setWhen(storedWhen);
		setOptionsText(storedOptions);
		setMatrixText(storedMatrix);
	}, [storedLabel, storedWhen, storedOptions, storedMatrix]);

	useEffect(() => {
		setLoopVar(storedLoopVar);
		setLoopItems(storedLoopItems);
		setParticipants(storedParticipants);
		setRounds(storedRounds);
		setSynthesis(storedSynthesis);
	}, [
		storedLoopVar,
		storedLoopItems,
		storedParticipants,
		storedRounds,
		storedSynthesis,
	]);

	useEffect(() => {
		setPosX(storedPosX);
		setPosY(storedPosY);
	}, [storedPosX, storedPosY]);

	const apply = () => {
		const optionsResult = parseJsonObjectText(optionsText, "options");
		if ("error" in optionsResult) {
			setError(optionsResult.error);
			return;
		}
		const matrixResult = parseMatrixText(matrixText);
		if ("error" in matrixResult) {
			setError(matrixResult.error);
			return;
		}
		const loopResult = validateLoop(loopVar, loopItems, matrixResult.value);
		if (typeof loopResult === "string") {
			setError(loopResult);
			return;
		}
		const discussionResult = validateDiscussion(
			node,
			participants,
			rounds,
			loopResult.hasLoop,
			matrixResult.value,
		);
		if (typeof discussionResult === "string") {
			setError(discussionResult);
			return;
		}
		const positionResult = parsePositionText(posX, posY);
		if ("error" in positionResult) {
			setError(positionResult.error);
			return;
		}

		setError(null);
		onPatch(index, {
			label: label.trim(),
			when: when.trim() || undefined,
			options: optionsResult.value,
			matrix: matrixResult.value,
			loop: loopResult.hasLoop
				? { var: loopResult.loopVar, items: loopResult.loopItems }
				: undefined,
			discussion: discussionResult.hasDiscussion
				? {
						participants: discussionResult.participants,
						rounds: discussionResult.rounds,
						synthesis,
					}
				: undefined,
			position: positionResult.value,
		});
	};
	const loopSummary =
		loop.var || loop.items.length
			? `${loop.var} = [${loop.items.join(", ")}]`
			: "—";
	const discussionSummary = discussion.participants.length
		? `${discussion.participants.join(" / ")} · ${discussion.rounds} 轮 · 主持总结${discussion.synthesis ? "开" : "关"}`
		: "—";
	const positionSummary = position
		? `x=${Math.round(position.x)}, y=${Math.round(position.y)}`
		: "自动布局";

	return (
		<div className="workflow-node-params">
			<dl className="workflow-node-details">
				<div>
					<dt>label</dt>
					<dd>{asText(node.label) || "—"}</dd>
				</div>
				<div>
					<dt>when</dt>
					<dd>{asText(node.when) || "始终执行"}</dd>
				</div>
				<div>
					<dt>depends_on</dt>
					<dd>
						{Array.isArray(node.depends_on) && node.depends_on.length
							? node.depends_on.map(String).join(", ")
							: "—"}
					</dd>
				</div>
				<div>
					<dt>options</dt>
					<dd>
						<code>{jsonPreview(node.options, "{}")}</code>
					</dd>
				</div>
				<div>
					<dt>matrix</dt>
					<dd>
						<code>{jsonPreview(node.matrix, "{}")}</code>
					</dd>
				</div>
				<div>
					<dt>loop</dt>
					<dd>{loopSummary}</dd>
				</div>
				<div>
					<dt>discussion</dt>
					<dd>{discussionSummary}</dd>
				</div>
				<div>
					<dt>position</dt>
					<dd>{positionSummary}</dd>
				</div>
			</dl>
			<details className="workflow-node-params-editor" open>
				<summary>
					节点参数明细与编辑（when / options / matrix / loop / discussion /
					position）
				</summary>
				<div className="workflow-param-grid">
					<label className="prompt-field">
						标签 / 别名
						<input
							aria-label={`节点 ${index + 1} 标签`}
							value={label}
							disabled={disabled}
							placeholder="例如：关键帧"
							onChange={(event) => setLabel(event.target.value)}
						/>
					</label>
					<label className="prompt-field">
						执行条件 when
						<input
							aria-label={`节点 ${index + 1} 执行条件`}
							value={when}
							disabled={disabled}
							placeholder="{{n1.text}} contains 猫"
							onChange={(event) => setWhen(event.target.value)}
						/>
					</label>
				</div>
				<div className="workflow-param-grid">
					<label className="prompt-field">
						选项 options（JSON，如 width / height / seconds / voice /
						first_frame_asset_id）
						<textarea
							aria-label={`节点 ${index + 1} options`}
							rows={3}
							value={optionsText}
							disabled={disabled}
							spellCheck={false}
							onChange={(event) => setOptionsText(event.target.value)}
						/>
					</label>
					<label className="prompt-field">
						矩阵 matrix（JSON，变量 → 字符串数组；与 loop 二选一）
						<textarea
							aria-label={`节点 ${index + 1} matrix`}
							rows={3}
							value={matrixText}
							disabled={disabled}
							spellCheck={false}
							onChange={(event) => setMatrixText(event.target.value)}
						/>
					</label>
				</div>
				<div className="workflow-param-grid">
					<label className="prompt-field">
						循环变量 loop.var
						<input
							aria-label={`节点 ${index + 1} 循环变量`}
							value={loopVar}
							disabled={disabled}
							placeholder="如 style"
							onChange={(event) => setLoopVar(event.target.value)}
						/>
					</label>
					<label className="prompt-field">
						循环取值 loop.items（逗号分隔）
						<input
							aria-label={`节点 ${index + 1} 循环取值`}
							value={loopItems}
							disabled={disabled}
							placeholder="水彩, 油画"
							onChange={(event) => setLoopItems(event.target.value)}
						/>
					</label>
				</div>
				<div className="workflow-param-grid">
					<label className="prompt-field">
						讨论参与者（逗号分隔，仅 text，2-6 人）
						<input
							aria-label={`节点 ${index + 1} 讨论参与者`}
							value={participants}
							disabled={disabled}
							placeholder="编剧, 导演, 摄影"
							onChange={(event) => setParticipants(event.target.value)}
						/>
					</label>
					<label className="prompt-field">
						讨论轮数（1-5）
						<input
							aria-label={`节点 ${index + 1} 讨论轮数`}
							value={rounds}
							disabled={disabled}
							onChange={(event) => setRounds(event.target.value)}
						/>
					</label>
				</div>
				<label className="workflow-node-check">
					<input
						type="checkbox"
						checked={synthesis}
						disabled={disabled}
						onChange={(event) => setSynthesis(event.target.checked)}
					/>
					主持人总结
				</label>
				<div className="workflow-param-grid">
					<label className="prompt-field">
						画布 x
						<input
							aria-label={`节点 ${index + 1} 画布 x`}
							value={posX}
							disabled={disabled}
							placeholder="留空 = 自动布局"
							onChange={(event) => setPosX(event.target.value)}
						/>
					</label>
					<label className="prompt-field">
						画布 y
						<input
							aria-label={`节点 ${index + 1} 画布 y`}
							value={posY}
							disabled={disabled}
							placeholder="留空 = 自动布局"
							onChange={(event) => setPosY(event.target.value)}
						/>
					</label>
				</div>
				{error ? <p className="form-error">{error}</p> : null}
				<div className="config-actions">
					<button
						type="button"
						className="ghost"
						data-testid="workflow-node-apply"
						onClick={apply}
						disabled={disabled}
					>
						应用节点参数
					</button>
					<span className="muted">
						修改后点应用写回 DAG；保存工作流时再持久化。
					</span>
				</div>
			</details>
		</div>
	);
}

const NODE_WIDTH = 196;
const NODE_HEIGHT = 76;

type NodePoint = { x: number; y: number };
type NodeDrag = {
	id: string;
	startX: number;
	startY: number;
	originX: number;
	originY: number;
	currentX: number;
	currentY: number;
	moved: boolean;
};

function persistedPosition(node: DocNode): NodePoint | null {
	const position = node.position;
	if (!position || typeof position !== "object") return null;
	const x = Number(position.x);
	const y = Number(position.y);
	if (!Number.isFinite(x) || !Number.isFinite(y)) return null;
	return { x, y };
}

function layoutNodes(nodes: DocNode[]): Record<string, NodePoint> {
	const depth: Record<string, number> = {};
	for (const node of nodes) {
		const id = nodeId(node);
		if (id) depth[id] = 0;
	}
	for (let pass = 0; pass < nodes.length; pass += 1) {
		let changed = false;
		for (const node of nodes) {
			const id = nodeId(node);
			if (!id) continue;
			let next = 0;
			for (const dependency of node.depends_on ?? []) {
				const dep = String(dependency);
				if (dep in depth) next = Math.max(next, depth[dep] + 1);
			}
			next = Math.min(next, 8);
			if (depth[id] !== next) {
				depth[id] = next;
				changed = true;
			}
		}
		if (!changed) break;
	}
	const rows: Record<number, number> = {};
	const out: Record<string, NodePoint> = {};
	nodes.forEach((node, index) => {
		const id = nodeId(node) || `__node_${index}`;
		const level = depth[nodeId(node)] ?? 0;
		const row = rows[level] ?? 0;
		rows[level] = row + 1;
		out[id] = persistedPosition(node) ?? {
			x: 28 + level * (NODE_WIDTH + 52),
			y: 28 + row * (NODE_HEIGHT + 26),
		};
	});
	return out;
}

/** 工作流：常用节点用表单编辑；条件/矩阵/讨论等复杂结构才展开高级 JSON。 */
export function WorkflowsPanel({ projectId }: { projectId: string | null }) {
	const queryClient = useQueryClient();
	const [scope, setScope] = useState<ResourceScope>(
		projectId ? "project" : "global",
	);
	const [selectedId, setSelectedId] = useState<string | null>(null);
	const [pendingSelectId, setPendingSelectId] = useState<string | null>(null);
	const [name, setName] = useState("");
	const [doc, setDoc] = useState(pretty(DEFAULT_DOC));
	const [input, setInput] = useState("{}");
	const [message, setMessage] = useState<string | null>(null);
	const [expandedRun, setExpandedRun] = useState<string | null>(null);
	const retryRunLocks = useRef(new Set<string>());
	const [retryingRunIds, setRetryingRunIds] = useState<Set<string>>(new Set());
	const [drag, setDrag] = useState<NodeDrag | null>(null);
	const [editorOpen, setEditorOpen] = useState(false);

	useEffect(() => {
		if (!projectId) setScope("global");
	}, [projectId]);

	useEffect(() => {
		void projectId;
		setEditorOpen(false);
		setDrag(null);
	}, [projectId]);

	useEffect(() => {
		if (!editorOpen) return;
		const onKey = (event: KeyboardEvent) => {
			if (event.key === "Escape") {
				setEditorOpen(false);
				setDrag(null);
			}
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [editorOpen]);

	const selectionKey = `${scope}:${selectedId ?? ""}`;
	const previousSelection = useRef(selectionKey);
	useEffect(() => {
		if (previousSelection.current === selectionKey) return;
		previousSelection.current = selectionKey;
		setDrag(null);
	}, [selectionKey]);

	const list = useQuery({
		queryKey: workflowsQueryKey(
			scope === "project" ? projectId : null,
			scope,
		),
		enabled: scope === "global" || !!projectId,
		queryFn: () =>
			workflowsApi.listLibrary({
				scope,
				project_id: scope === "project" ? must(projectId) : undefined,
				limit: 100,
			}),
	});

	useEffect(() => {
		const rows = list.data?.data ?? [];
		if (pendingSelectId && rows.some((row) => row.id === pendingSelectId)) {
			setSelectedId(pendingSelectId);
			setPendingSelectId(null);
			return;
		}
		if (rows.length === 0) {
			setSelectedId(null);
			return;
		}
		if (!selectedId || !rows.some((row) => row.id === selectedId)) {
			setSelectedId(rows[0].id);
		}
	}, [list.data, selectedId, pendingSelectId]);

	const selected =
		(list.data?.data ?? []).find((item) => item.id === selectedId) ?? null;
	const lastSelectedKey = useRef<string | null>(null);
	useEffect(() => {
		if (!selected) {
			lastSelectedKey.current = null;
			return;
		}
		const key = `${selected.id}:${selected.revision}`;
		if (lastSelectedKey.current === key) return;
		lastSelectedKey.current = key;
		setName(selected.name);
		setDoc(pretty(selected.doc));
	}, [selected]);

	const runs = useQuery({
		queryKey: ["workflow-runs", selectedId],
		enabled: !!selectedId,
		queryFn: () => workflowsApi.listRuns(must(selectedId), 20),
		refetchInterval: activePolling<WorkflowRun>(1500),
	});

	const parsedDoc = useMemo(() => parseDoc(doc), [doc]);
	const nodes = useMemo(
		() => (Array.isArray(parsedDoc?.nodes) ? parsedDoc.nodes : []),
		[parsedDoc],
	);
	const layout = useMemo(() => {
		const next = layoutNodes(nodes);
		if (drag) next[drag.id] = { x: drag.currentX, y: drag.currentY };
		return next;
	}, [nodes, drag]);
	const edges = useMemo(
		() =>
			nodes.flatMap((node) => {
				const target = nodeId(node);
				if (!target) return [];
				return (node.depends_on ?? []).map((dependency) => ({
					from: String(dependency),
					to: target,
				}));
			}),
		[nodes],
	);

	const updateDoc = (next: DocShape) => setDoc(pretty(next));

	const addNode = () => {
		const base = parsedDoc ?? { nodes: [] };
		const existing = new Set(nodes.map(nodeId).filter(Boolean));
		let index = nodes.length + 1;
		while (existing.has(`n${index}`)) index += 1;
		updateDoc({
			...base,
			nodes: [...nodes, { id: `n${index}`, kind: "text", prompt: "" }],
		});
	};

	const removeNode = (index: number) => {
		if (!parsedDoc) return;
		const removed = nodeId(nodes[index]);
		const next = nodes
			.filter((_, itemIndex) => itemIndex !== index)
			.map((node) => {
				if (!removed || !Array.isArray(node.depends_on)) return node;
				return {
					...node,
					depends_on: node.depends_on.filter((item) => item !== removed),
				};
			});
		updateDoc({ ...parsedDoc, nodes: next });
	};

	const patchNode = (index: number, patch: Partial<DocNode>) => {
		if (!parsedDoc) return;
		updateDoc({
			...parsedDoc,
			nodes: nodes.map((node, itemIndex) =>
				itemIndex === index ? { ...node, ...patch } : node,
			),
		});
	};

	const toggleDepends = (index: number, dependency: string) => {
		const current = Array.isArray(nodes[index]?.depends_on)
			? nodes[index].depends_on.map(String)
			: [];
		const next = current.includes(dependency)
			? current.filter((item) => item !== dependency)
			: [...current, dependency];
		patchNode(index, { depends_on: next });
	};

	const beginDrag = (
		event: ReactPointerEvent<HTMLDivElement>,
		id: string,
		position: NodePoint,
	) => {
		event.preventDefault();
		event.stopPropagation();
		event.currentTarget.setPointerCapture(event.pointerId);
		setDrag({
			id,
			startX: event.clientX,
			startY: event.clientY,
			originX: position.x,
			originY: position.y,
			currentX: position.x,
			currentY: position.y,
			moved: false,
		});
	};

	const moveDrag = (event: ReactPointerEvent<HTMLDivElement>, id: string) => {
		setDrag((current) => {
			if (!current || current.id !== id) return current;
			const x = Math.max(0, current.originX + event.clientX - current.startX);
			const y = Math.max(0, current.originY + event.clientY - current.startY);
			return {
				...current,
				currentX: x,
				currentY: y,
				moved:
					current.moved ||
					Math.abs(x - current.originX) > 0.5 ||
					Math.abs(y - current.originY) > 0.5,
			};
		});
	};

	const endDrag = (
		event: ReactPointerEvent<HTMLDivElement>,
		id: string,
		cancelled: boolean,
	) => {
		if (event.currentTarget.hasPointerCapture(event.pointerId)) {
			event.currentTarget.releasePointerCapture(event.pointerId);
		}
		if (drag && drag.id === id && !cancelled && drag.moved) {
			const index = nodes.findIndex((node) => nodeId(node) === id);
			if (index >= 0) {
				patchNode(index, {
					position: {
						x: Math.round(drag.currentX),
						y: Math.round(drag.currentY),
					},
				});
			}
		}
		setDrag(null);
	};

	const create = useMutation({
		mutationFn: () => {
			if (scope === "project" && !projectId) {
				throw new Error("先选择一个工程");
			}
			return workflowsApi.createLibrary({
				scope,
				project_id: scope === "project" ? projectId : null,
				name: name.trim() || "未命名工作流",
				doc: DEFAULT_DOC,
			});
		},
		onSuccess: (result) => {
			setPendingSelectId(result.data.id);
			setName(result.data.name);
			setDoc(pretty(result.data.doc));
			setMessage("已创建工作流");
			setEditorOpen(true);
			void queryClient.invalidateQueries({ queryKey: ["workflows"] });
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "创建失败"),
	});

	const saveTo = useMutation({
		mutationFn: (targetScope: ResourceScope) => {
			if (!selected) throw new Error("没有选中的工作流");
			if (targetScope === "project" && !projectId) {
				throw new Error("先选择一个工程");
			}
			const nextDoc = JSON.parse(doc);
			if (
				!selected.builtin &&
				!selected.readonly &&
				selected.scope === targetScope
			) {
				return workflowsApi.update(selected.id, {
					expected_revision: selected.revision,
					name: name.trim() || selected.name,
					doc: nextDoc,
				});
			}
			return workflowsApi.createLibrary({
				scope: targetScope,
				project_id: targetScope === "project" ? projectId : null,
				name: name.trim() || selected.name,
				doc: nextDoc,
			});
		},
		onSuccess: (result, targetScope) => {
			setPendingSelectId(result.data.id);
			setMessage(
				targetScope === "global" ? "已保存到全局工作流" : "已保存到工程工作流",
			);
			if (targetScope === "project" && scope === "global") {
				setScope("project");
			}
			void queryClient.invalidateQueries({ queryKey: ["workflows"] });
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "保存失败"),
	});

	const remove = useMutation({
		mutationFn: (id: string) => workflowsApi.remove(id),
		onSuccess: () => {
			setSelectedId(null);
			setPendingSelectId(null);
			setMessage("已删除");
			setEditorOpen(false);
			void queryClient.invalidateQueries({ queryKey: ["workflows"] });
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "删除失败"),
	});

	const run = useMutation({
		mutationFn: () => {
			if (!selected) throw new Error("没有选中的工作流");
			const targetProject = selected.project_id ?? projectId;
			if (!targetProject) throw new Error("运行全局工作流前先选择一个工程");
			return workflowsApi.startRun(
				selected.id,
				JSON.parse(input),
				targetProject,
			);
		},
		onSuccess: (result) => {
			setExpandedRun(result.data.id);
			setMessage("已排队运行");
			void queryClient.invalidateQueries({
				queryKey: ["workflow-runs", selected?.id ?? null],
			});
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "运行失败"),
	});

	const refreshRuns = runs.refetch;
	const cancelRun = useMutation({
		mutationFn: (id: string) => workflowsApi.cancelRun(id),
		onSuccess: () => {
			setMessage("已请求取消");
			void queryClient.invalidateQueries({
				queryKey: ["workflow-runs", selected?.id ?? null],
			});
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "取消失败"),
	});

	const importFlow = useMutation({
		mutationFn: (body: unknown) => {
			if (!projectId) throw new Error("先选择一个工程");
			return workflowsApi.importBundle(projectId, body);
		},
		onSuccess: (result) => {
			const { imported, skipped } = result.data;
			if (imported.length > 0) setPendingSelectId(imported[0].id);
			const skipText = skipped.length
				? `：${skipped.map((item) => `${item.name}（${item.error}）`).join("；")}`
				: "";
			setMessage(
				`导入 ${imported.length} 个，跳过 ${skipped.length} 个${skipText}`,
			);
			void queryClient.invalidateQueries({ queryKey: ["workflows"] });
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "导入失败"),
	});

	const retryRun = useMutation({
		mutationFn: (id: string) => workflowsApi.retryRun(id),
		onSuccess: (result) => {
			setExpandedRun(result.data.id);
			setMessage("已重新排队");
			void queryClient.invalidateQueries({
				queryKey: ["workflow-runs", selected?.id ?? null],
			});
		},
		onSettled: (_result, _error, id) => {
			retryRunLocks.current.delete(id);
			setRetryingRunIds(new Set(retryRunLocks.current));
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "重试失败"),
	});
	const submitRunRetry = (id: string) => {
		if (retryRunLocks.current.has(id)) return;
		retryRunLocks.current.add(id);
		setRetryingRunIds(new Set(retryRunLocks.current));
		retryRun.mutate(id);
	};

	const error =
		create.error ??
		saveTo.error ??
		run.error ??
		remove.error ??
		cancelRun.error ??
		retryRun.error ??
		importFlow.error;
	const actionError = error instanceof ApiError ? error.message : null;
	const rows = list.data?.data ?? [];
	const canvasWidth = Math.max(
		680,
		...Object.values(layout).map((point) => point.x + NODE_WIDTH + 60),
	);
	const canvasHeight = Math.max(
		300,
		...Object.values(layout).map((point) => point.y + NODE_HEIGHT + 60),
	);

	return (
		<main className="main workflows-panel">
			<header className="project-header">
				<div>
					<h1>工作流</h1>
					<p className="muted">
						工作流是可复用脚本：每个节点的参数明细都可见、可编辑；全局工作流会自动出现在工程中，内置项可编辑另存。
					</p>
				</div>
				{selected && !editorOpen ? (
					<span className="badge active">revision {selected.revision}</span>
				) : null}
			</header>

			<section className="panel">
				<div className="section-title">
					工作流列表
					<span>{rows.length}</span>
				</div>
				<div className="config-actions">
					<button
						type="button"
						className={scope === "global" ? "nav-button active" : "nav-button"}
						onClick={() => {
							setScope("global");
							setEditorOpen(false);
						}}
					>
						全局
					</button>
					<button
						type="button"
						className={scope === "project" ? "nav-button active" : "nav-button"}
						data-testid="workflow-scope-project"
						onClick={() => {
							setScope("project");
							setEditorOpen(false);
						}}
						disabled={!projectId}
					>
						工程
					</button>
					<span className="muted">
						{scope === "global"
							? "全局工作流可在任意工程运行"
							: projectId
								? "全局继承 + 当前工程"
								: "先选择一个工程"}
					</span>
				</div>
				<ul className="diagnostics-list">
					{rows.map((workflow: Workflow) => (
						<li key={workflow.id}>
							<button
								type="button"
								className={
									workflow.id === selectedId
										? "nav-button active"
										: "nav-button"
								}
								onClick={() => {
									setSelectedId(workflow.id);
									setEditorOpen(true);
								}}
							>
								{workflow.name}
							</button>
							{workflow.builtin ? <span className="badge">内置</span> : null}
							{!workflow.builtin ? (
								<span
									className={
										workflow.scope === "global" ? "badge" : "badge active"
									}
								>
									{workflow.scope === "global" ? "全局" : "工程"}
								</span>
							) : null}
							<span className="muted">
								{(workflow.doc.nodes ?? []).length} 个节点
							</span>
							{workflow.updated_at > 0 ? (
								<span className="muted">
									{new Date(workflow.updated_at).toLocaleString()}
								</span>
							) : null}
						</li>
					))}
				</ul>
				{rows.length === 0 && scope === "project" && !projectId ? (
					<p className="muted">先选择一个工程查看工程工作流。</p>
				) : rows.length === 0 ? (
					<p className="muted">还没有工作流。</p>
				) : null}
				<div className="config-actions">
					<input
						aria-label="工作流名称"
						data-testid="workflow-name"
						value={name}
						placeholder="新工作流名称"
						onChange={(event) => setName(event.target.value)}
					/>
					<button
						type="button"
						className="ghost"
						data-testid="workflow-new"
						onClick={() => create.mutate()}
						disabled={(scope === "project" && !projectId) || create.isPending}
					>
						{create.isPending
							? "创建中…"
							: scope === "global"
								? "新建全局工作流"
								: "新建工程工作流"}
					</button>
					<label
						className="upload-button"
						title={!projectId ? "先选择工程" : undefined}
					>
						导入 .sdwflow.json
						<input
							aria-label="导入工作流"
							type="file"
							accept=".json,application/json"
							disabled={!projectId}
							onChange={async (event) => {
								const file = event.target.files?.[0];
								event.target.value = "";
								if (!file) return;
								try {
									const parsed = JSON.parse(await file.text()) as unknown;
									importFlow.mutate(parsed);
								} catch (error) {
									setMessage(
										`导入文件不是合法 JSON：${
											error instanceof Error ? error.message : String(error)
										}`,
									);
								}
							}}
						/>
					</label>
					{!projectId ? (
						<span className="muted">导入会写入工程；先选工程</span>
					) : null}
				</div>
			</section>

			{message && !editorOpen ? (
				<p className="muted styles-message" data-testid="workflow-message">
					{message}
				</p>
			) : null}
			{actionError && !editorOpen ? (
				<p className="form-error">{actionError}</p>
			) : null}

			{editorOpen ? (
				<div
					className="modal-backdrop"
					role="none"
					onClick={() => {
						setEditorOpen(false);
						setDrag(null);
					}}
					onKeyDown={(event) => {
						if (event.key === "Escape") {
							setEditorOpen(false);
							setDrag(null);
						}
					}}
				>
					<section
						className="generate-modal workflow-edit-modal"
						role="dialog"
						aria-modal="true"
						aria-label="编辑工作流"
						onClick={(event) => event.stopPropagation()}
						onKeyDown={(event) => event.stopPropagation()}
					>
						<header className="modal-head">
							<div>
								<b>{selected?.name ?? name ?? "编辑工作流"}</b>
								{selected ? (
									<span className="badge">revision {selected.revision}</span>
								) : null}
								{selected?.builtin ? (
									<span className="badge" data-testid="builtin-copy-badge">
										内置 · 保存为副本
									</span>
								) : null}
							</div>
							<button
								type="button"
								className="ghost small"
								data-testid="workflow-close-editor"
								aria-label="关闭工作流编辑"
								onClick={() => {
									setEditorOpen(false);
									setDrag(null);
								}}
							>
								×
							</button>
						</header>
						<div className="workflow-edit-body">
							<section className="panel">
								<div className="section-title">
									节点
									<span>{nodes.length}</span>
								</div>
								<label className="config-editor">
									名称
									<input
										value={name}
										onChange={(event) => setName(event.target.value)}
									/>
								</label>

								{!parsedDoc ? (
									<p className="form-error">
										DAG JSON 解析失败；展开下面的「高级：DAG JSON」修正。
									</p>
								) : (
									<>
										<div className="workflow-canvas-wrap">
											<div
												className="workflow-canvas"
												data-testid="workflow-canvas"
												style={{ width: canvasWidth, height: canvasHeight }}
											>
												<svg
													className="workflow-canvas-edges"
													width={canvasWidth}
													height={canvasHeight}
													aria-hidden="true"
												>
													<defs>
														<marker
															id="workflow-arrow"
															viewBox="0 0 8 8"
															refX="7"
															refY="4"
															markerWidth="7"
															markerHeight="7"
															orient="auto-start-reverse"
														>
															<path d="M 0 0 L 8 4 L 0 8 z" />
														</marker>
													</defs>
													{edges.map(({ from, to }) => {
														const start = layout[from];
														const end = layout[to];
														if (!start || !end) return null;
														const x1 = start.x + NODE_WIDTH;
														const y1 = start.y + NODE_HEIGHT / 2;
														const x2 = end.x;
														const y2 = end.y + NODE_HEIGHT / 2;
														const curve = Math.max(28, Math.abs(x2 - x1) * 0.4);
														return (
															<path
																key={`${from}-${to}`}
																className="workflow-canvas-edge"
																d={`M ${x1} ${y1} C ${x1 + curve} ${y1}, ${x2 - curve} ${y2}, ${x2} ${y2}`}
																markerEnd="url(#workflow-arrow)"
															/>
														);
													})}
												</svg>
												{nodes.map((node) => {
													const id = nodeId(node);
													if (!id) return null;
													const point = layout[id] ?? { x: 28, y: 28 };
													const dragging = drag?.id === id;
													return (
														<div
															key={id}
															className={`workflow-canvas-node${dragging ? " dragging" : ""}`}
															data-testid={`workflow-node-${id}`}
															data-x={Math.round(point.x)}
															data-y={Math.round(point.y)}
															style={{ left: point.x, top: point.y }}
															onPointerDown={(event) =>
																beginDrag(event, id, point)
															}
															onPointerMove={(event) => moveDrag(event, id)}
															onPointerUp={(event) => endDrag(event, id, false)}
															onPointerCancel={(event) =>
																endDrag(event, id, true)
															}
														>
															<div className="workflow-canvas-node-head">
																<code>{id}</code>
																<span className="badge">
																	{String(node.kind ?? "text")}
																</span>
															</div>
															<p>
																{String(node.prompt ?? "").trim() ||
																	"（未填写提示词）"}
															</p>
														</div>
													);
												})}
											</div>
										</div>
										<p className="muted workflow-canvas-hint">
											拖动节点调整布局；坐标会随工作流保存。
										</p>

										<div className="workflow-nodes">
											{nodes.length === 0 ? (
												<p className="muted">还没有节点。</p>
											) : null}
											{nodes.map((node, index) => {
												const id = nodeId(node);
												return (
													<div
														className="workflow-node"
														key={id || JSON.stringify(node)}
													>
														<div className="workflow-node-head">
															<code>{id || `#${index + 1}`}</code>
															<select
																aria-label={`节点 ${index + 1} 类型`}
																value={String(node.kind ?? "text")}
																disabled={!selected}
																onChange={(event) =>
																	patchNode(index, { kind: event.target.value })
																}
															>
																{KINDS.map((kind) => (
																	<option key={kind} value={kind}>
																		{kind}
																	</option>
																))}
															</select>
															<button
																type="button"
																className="ghost small danger-text"
																onClick={() => removeNode(index)}
																disabled={!selected}
															>
																删除
															</button>
														</div>
														<textarea
															aria-label={`节点 ${index + 1} 提示词`}
															rows={2}
															value={String(node.prompt ?? "")}
															disabled={!selected}
															placeholder="提示词，可用 {{input.key}} / {{节点id.text}}"
															onChange={(event) =>
																patchNode(index, { prompt: event.target.value })
															}
														/>
														{nodes.some(
															(other, otherIndex) =>
																otherIndex !== index && nodeId(other),
														) ? (
															<div className="workflow-deps">
																<span>依赖</span>
																{nodes.map((other, otherIndex) => {
																	const otherId = nodeId(other);
																	if (otherIndex === index || !otherId)
																		return null;
																	const deps = Array.isArray(node.depends_on)
																		? node.depends_on.map(String)
																		: [];
																	return (
																		<label key={otherId}>
																			<input
																				type="checkbox"
																				aria-label={`节点 ${index + 1} 依赖 ${otherId}`}
																				checked={deps.includes(otherId)}
																				disabled={!selected}
																				onChange={() =>
																					toggleDepends(index, otherId)
																				}
																			/>
																			{otherId}
																		</label>
																	);
																})}
															</div>
														) : null}
														<NodeParamsEditor
															key={`${selected?.id ?? "new"}-${id || index}`}
															node={node}
															index={index}
															disabled={!selected}
															onPatch={patchNode}
														/>
													</div>
												);
											})}
										</div>
									</>
								)}

								<div className="config-actions">
									<button
										type="button"
										className="ghost"
										onClick={addNode}
										disabled={!parsedDoc || !selected}
									>
										＋ 添加节点
									</button>
									<button
										type="button"
										data-testid="workflow-save-global"
										onClick={() => saveTo.mutate("global")}
										disabled={!selected || !parsedDoc || saveTo.isPending}
									>
										{saveTo.isPending ? "保存中…" : "保存到全局"}
									</button>
									<button
										type="button"
										className="ghost"
										data-testid="workflow-save-project"
										onClick={() => saveTo.mutate("project")}
										disabled={
											!projectId || !selected || !parsedDoc || saveTo.isPending
										}
										title={!projectId ? "先选择一个工程" : undefined}
									>
										{saveTo.isPending ? "保存中…" : "保存到项目"}
									</button>
									{selected ? (
										<a
											className="upload-button"
											href={workflowsApi.exportUrl(selected.id)}
											download
										>
											导出
										</a>
									) : null}
									<button
										type="button"
										className="ghost danger-text"
										onClick={() => selected && remove.mutate(selected.id)}
										disabled={
											!selected ||
											selected.builtin ||
											selected.readonly ||
											remove.isPending
										}
									>
										删除工作流
									</button>
									<span className="muted">
										节点 id 只能包含字母数字/下划线/短横线
									</span>
								</div>

								<details className="workflow-advanced">
									<summary>高级：DAG JSON（条件 / 矩阵 / 讨论 / 选项）</summary>
									<label className="config-editor">
										JSON
										<textarea
											aria-label="工作流 JSON"
											value={doc}
											onChange={(event) => setDoc(event.target.value)}
											spellCheck={false}
											rows={16}
										/>
									</label>
								</details>

								{actionError ? (
									<p className="form-error">{actionError}</p>
								) : null}
								{message ? (
									<p className="muted" data-testid="workflow-editor-message">
										{message}
									</p>
								) : null}
							</section>

							<section className="panel">
								<div className="section-title">运行</div>
								<WorkflowInputEditor value={input} onChange={setInput} />

								<div className="config-actions">
									<button
										type="button"
										onClick={() => run.mutate()}
										disabled={
											!selected ||
											run.isPending ||
											(!selected.project_id && !projectId)
										}
									>
										{run.isPending ? "提交中…" : "运行工作流"}
									</button>
									<button
										type="button"
										className="ghost"
										onClick={() => refreshRuns()}
										disabled={!selected || runs.isFetching}
									>
										刷新运行
									</button>
								</div>

								<ul className="diagnostics-list">
									{(runs.data?.data ?? []).map((item: WorkflowRun) => (
										<li key={item.id}>
											<span
												className={`badge ${item.state === "succeeded" ? "active" : ""}`}
											>
												{item.state}
											</span>
											<span className="muted">
												{new Date(item.created_at).toLocaleString()}
											</span>
											<button
												type="button"
												className="ghost small"
												onClick={() =>
													setExpandedRun(
														expandedRun === item.id ? null : item.id,
													)
												}
											>
												{expandedRun === item.id ? "收起" : "查看输出"}
											</button>
											{item.state === "queued" || item.state === "running" ? (
												<button
													type="button"
													className="ghost small danger-text"
													onClick={() => cancelRun.mutate(item.id)}
													disabled={cancelRun.isPending}
												>
													取消
												</button>
											) : null}
											{item.state === "failed" ? (
												<button
													type="button"
													className="ghost small"
													onClick={() => submitRunRetry(item.id)}
													disabled={
														retryRun.isPending || retryingRunIds.has(item.id)
													}
												>
													{retryingRunIds.has(item.id) || retryRun.isPending
														? "重试中…"
														: "重试"}
												</button>
											) : null}
											{item.error ? (
												<span className="form-error">{item.error}</span>
											) : null}
											{expandedRun === item.id ? (
												<pre className="workflow-output">
													{pretty(item.output)}
												</pre>
											) : null}
										</li>
									))}
								</ul>
								{runs.data && runs.data.data.length === 0 ? (
									<p className="muted">还没有运行记录。</p>
								) : null}
							</section>
						</div>
					</section>
				</div>
			) : null}
		</main>
	);
}
