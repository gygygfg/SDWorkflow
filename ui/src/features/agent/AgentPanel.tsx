import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { type DragEvent, useEffect, useRef, useState } from "react";

import { agentApi } from "../../shared/api/agent";
import type { Data } from "../../shared/api/client";
import {
	AGENT_PROGRESS_EVENT,
	type AgentProgressEvent,
} from "../../shared/api/realtime";
import type {
	AgentMessage,
	AgentSession,
	AgentSessionDetail,
	AgentToolCall,
	AgentUserAsk,
	AgentUserAskOption,
} from "../../shared/api/types";
import { readAgentSendMode, useDesktopConfig } from "../../shared/desktop";
import { MarkdownContent } from "./MarkdownContent";

const ROUND_LABEL: Record<AgentMessage["role"], string> = {
	system: "系统",
	user: "你",
	assistant: "助手",
	tool: "工具",
};

const ASSISTANT_GREETING =
	"我是当前工作空间的助手，可以整理素材、创建作业、检查时间轴和查询工作数据。";
const EMPTY_SUGGESTIONS = [
	"列出当前素材",
	"帮我创建一个图像作业",
	"读一下时间轴并告诉我还缺什么",
];

const TOOL_LABELS: Record<string, string> = {
	asset_list: "读取素材",
	job_list: "读取作业",
	job_create: "创建作业",
	prompt_compile: "编译提示词",
	timeline_get: "读取时间轴",
	config_resolve: "读取配置",
	db_query: "查询数据库",
	workspace: "工作空间",
	job: "作业",
	python_run: "运行 Python",
	agent_subtask: "子任务",
	ui_guide: "界面引导",
	model_config_set: "修改模型配置",
	ask_user: "询问选择",
};

type RunStep = {
	step: number;
	kind: "thinking" | "tool";
	tool?: string;
	arguments?: unknown;
	status: "running" | "done" | "failed" | "rejected";
	round?: number;
	elapsed_ms?: number;
	error?: string;
};

type AgentRun = {
	active: boolean;
	startedAt: number;
	steps: RunStep[];
	ok?: boolean;
	finalElapsedMs?: number;
	error?: string;
};

type ProcessStep =
	| {
			kind: "thinking";
			key: string;
			content: string;
			round: number;
	  }
	| {
			kind: "tool";
			key: string;
			call: AgentToolCall;
	  };

type ConversationItem =
	| { kind: "message"; message: AgentMessage }
	| {
			kind: "process";
			key: string;
			steps: ProcessStep[];
	  };

async function writeClipboardText(text: string) {
	if (navigator.clipboard?.writeText) {
		await navigator.clipboard.writeText(text);
		return;
	}
	const input = document.createElement("textarea");
	input.value = text;
	input.style.position = "fixed";
	input.style.opacity = "0";
	document.body.appendChild(input);
	input.select();
	const copied = document.execCommand("copy");
	input.remove();
	if (!copied) throw new Error("浏览器拒绝了复制");
}

function prettyToolJson(value: unknown): string {
	try {
		return JSON.stringify(value ?? {}, null, 2);
	} catch {
		return String(value);
	}
}

function prettyToolOutput(output: string): string {
	try {
		return JSON.stringify(JSON.parse(output), null, 2);
	} catch {
		return output;
	}
}

function processCopyText(
	steps: ProcessStep[],
	errors: Map<string, string>,
	outputs: Map<string, string>,
): string {
	const lines = ["Agent 过程"];
	for (const step of steps) {
		if (step.kind === "thinking") {
			lines.push(
				"",
				`思考 · 第 ${step.round} 轮`,
				step.content.trim() || "模型本轮直接请求工具。",
			);
			continue;
		}
		const error = errors.get(step.call.id);
		const output = outputs.get(step.call.id);
		lines.push(
			"",
			`工具 · ${TOOL_LABELS[step.call.name] ?? step.call.name}`,
			`参数：\n${prettyToolJson(step.call.arguments)}`,
		);
		if (error) lines.push(`错误：\n${error}`);
		else if (output) lines.push(`结果：\n${prettyToolOutput(output)}`);
		else lines.push("结果：等待结果");
	}
	return lines.join("\n");
}

type ProcessItem = Extract<ConversationItem, { kind: "process" }>;

function createProcessItem(message: AgentMessage): ProcessItem {
	return { kind: "process", key: `process-${message.id}`, steps: [] };
}

function appendAssistantProcess(
	process: ProcessItem,
	message: AgentMessage,
	round: number,
): void {
	process.steps.push({
		kind: "thinking",
		key: message.id,
		content: message.content,
		round,
	});
	for (const call of message.tool_calls) {
		process.steps.push({ kind: "tool", key: call.id, call });
	}
}

function buildConversationItems(messages: AgentMessage[]): ConversationItem[] {
	const items: ConversationItem[] = [];
	let process: ProcessItem | undefined;
	let round = 0;
	const flush = () => {
		if (!process) return;
		items.push(process);
		process = undefined;
		round = 0;
	};
	for (const message of messages) {
		if (message.role === "assistant" && message.tool_calls.length > 0) {
			process ??= createProcessItem(message);
			round += 1;
			appendAssistantProcess(process, message, round);
			continue;
		}
		if (message.role === "tool" && process) continue;
		flush();
		items.push({ kind: "message", message });
	}
	flush();
	return items;
}

function toolLabel(name: string | undefined): string {
	if (!name) return "工具";
	return TOOL_LABELS[name] ?? name;
}

function formatElapsed(ms: number | undefined): string {
	if (ms == null) return "";
	if (ms < 1000) return `${ms}ms`;
	return `${(ms / 1000).toFixed(1)}s`;
}

function isRunPersisted(run: AgentRun | undefined, messages: AgentMessage[]) {
	if (!run || run.active || run.ok !== true) return false;
	return messages.some(
		(message) =>
			message.role === "assistant" &&
			message.tool_calls.length === 0 &&
			message.created_at >= run.startedAt,
	);
}

function settleRunning(steps: RunStep[], status: RunStep["status"]): RunStep[] {
	return steps.map((step) =>
		step.status === "running" ? { ...step, status } : step,
	);
}

function applyProgress(
	previous: AgentRun | undefined,
	event: AgentProgressEvent,
): AgentRun {
	const base: AgentRun = previous ?? {
		active: true,
		startedAt: Date.now(),
		steps: [],
	};
	const nextStep = (): number => {
		const last = base.steps[base.steps.length - 1];
		return event.step ?? (last ? last.step + 1 : 1);
	};

	switch (event.phase) {
		case "started":
			return { active: true, startedAt: Date.now(), steps: [] };
		case "thinking": {
			const step = nextStep();
			const steps = base.steps.map((item) =>
				item.status === "running" && item.kind === "thinking"
					? { ...item, status: "done" as const }
					: item,
			);
			const existing = steps.findIndex((item) => item.step === step);
			const item: RunStep = {
				step,
				kind: "thinking",
				status: "running",
				round: event.round,
			};
			if (existing >= 0) steps[existing] = item;
			else steps.push(item);
			return { ...base, active: true, steps };
		}
		case "tool_started": {
			const step = nextStep();
			const steps = settleRunning(base.steps, "done");
			const existing = steps.findIndex((item) => item.step === step);
			const item: RunStep = {
				step,
				kind: "tool",
				tool: event.tool,
				arguments: event.arguments,
				status: "running",
			};
			if (existing >= 0) steps[existing] = { ...steps[existing], ...item };
			else steps.push(item);
			return { ...base, active: true, steps };
		}
		case "tool_finished": {
			const step = nextStep();
			const status: RunStep["status"] = event.rejected
				? "rejected"
				: event.ok === false
					? "failed"
					: "done";
			const steps = base.steps.map((item) =>
				item.step === step
					? {
							...item,
							tool: event.tool ?? item.tool,
							status,
							elapsed_ms: event.elapsed_ms,
							error:
								event.error ??
								(status === "failed" ? "工具执行失败" : undefined),
						}
					: item,
			);
			return { ...base, active: true, steps };
		}
		case "completed":
			return {
				...base,
				active: false,
				ok: true,
				finalElapsedMs: event.elapsed_ms,
				steps: settleRunning(base.steps, "done"),
			};
		case "failed":
			return {
				...base,
				active: false,
				ok: false,
				finalElapsedMs: event.elapsed_ms,
				error: event.error,
				steps: settleRunning(base.steps, "failed"),
			};
	}
}

type Props = {
	projectId: string | null;
	/** 右侧常驻的窄栏模式：会话用下拉选择，消息区自己滚动。 */
	compact?: boolean;
	/** 常驻栏收起成一条窄轨。 */
	collapsed?: boolean;
	onToggle?: () => void;
	/** `ask_user` 挂起时请求壳层展开 Agent（窄屏会打开右侧抽屉）。 */
	onRequestOpen?: () => void;
};

function AgentEmpty({ onPick }: { onPick: (text: string) => void }) {
	return (
		<div className="agent-empty">
			<p>{ASSISTANT_GREETING}</p>
			<p>可以直接说：</p>
			<ul className="muted">
				{EMPTY_SUGGESTIONS.map((item) => (
					<li key={item}>
						<button
							type="button"
							className="agent-suggestion"
							onClick={() => onPick(item)}
						>
							{item}
						</button>
					</li>
				))}
			</ul>
		</div>
	);
}

function AgentSessionDrawer({
	sessions,
	selectedId,
	isLoading,
	onSelect,
	onDelete,
	onCreate,
	creating,
	creatingError,
	deletingId,
	deletingError,
	onClose,
}: {
	sessions: AgentSession[];
	selectedId: string | null;
	isLoading: boolean;
	onSelect: (id: string) => void;
	onDelete: (id: string) => void;
	onCreate: () => void;
	creating: boolean;
	creatingError?: string;
	deletingId?: string;
	deletingError?: string;
	onClose: () => void;
}) {
	return (
		<div
			className="agent-session-drawer"
			role="dialog"
			aria-label="会话列表"
			data-testid="agent-session-drawer"
		>
			<header className="agent-session-drawer-head">
				<strong>会话</strong>
				<span className="muted">{sessions.length}</span>
				<button
					type="button"
					className="primary"
					onClick={onCreate}
					disabled={creating}
				>
					{creating ? "创建中…" : "新对话"}
				</button>
				<button
					type="button"
					className="ghost small"
					aria-label="关闭会话列表"
					onClick={onClose}
				>
					×
				</button>
			</header>
			{creatingError ? <p className="form-error">{creatingError}</p> : null}
			{deletingError ? <p className="form-error">{deletingError}</p> : null}
			<ul className="agent-session-list" data-testid="agent-session-list">
				{sessions.map((session) => (
					<li key={session.id} className="agent-session-row">
						<button
							type="button"
							className={
								session.id === selectedId
									? "agent-session active"
									: "agent-session"
							}
							data-testid={`agent-session-item-${session.id}`}
							onClick={() => onSelect(session.id)}
						>
							<span className="agent-session-title">{session.title}</span>
							<span className="muted">
								{new Date(session.updated_at).toLocaleString()}
							</span>
						</button>
						<button
							type="button"
							className="agent-session-delete"
							aria-label={`删除会话 ${session.title}`}
							title="删除会话"
							data-testid={`agent-session-delete-${session.id}`}
							disabled={deletingId === session.id}
							onClick={() => onDelete(session.id)}
						>
							{deletingId === session.id ? "…" : "×"}
						</button>
					</li>
				))}
			</ul>
			{!isLoading && sessions.length === 0 ? (
				<p className="muted">还没有会话，点「新对话」开始。</p>
			) : null}
		</div>
	);
}

export function AgentPanel({
	projectId,
	compact = false,
	collapsed = false,
	onToggle,
	onRequestOpen,
}: Props) {
	const queryClient = useQueryClient();
	const desktopConfig = useDesktopConfig();
	const sendMode = readAgentSendMode(desktopConfig.data);
	const [selectedId, setSelectedId] = useState<string | null>(null);
	const [draft, setDraft] = useState("");
	const [runs, setRuns] = useState<Record<string, AgentRun>>({});
	const [expandedRuns, setExpandedRuns] = useState<Record<string, boolean>>({});
	const [assetDragOver, setAssetDragOver] = useState(false);
	const [sessionsOpen, setSessionsOpen] = useState(false);
	const [copiedMessageId, setCopiedMessageId] = useState<string | null>(null);
	const messagesRef = useRef<HTMLUListElement | null>(null);
	const textareaRef = useRef<HTMLTextAreaElement | null>(null);
	const stickToBottom = useRef(true);

	const sessions = useQuery({
		queryKey: ["agent-sessions", projectId],
		enabled: !!projectId,
		queryFn: () => agentApi.sessions(projectId as string),
	});

	useEffect(() => {
		void projectId;
		setSelectedId(null);
		setSessionsOpen(false);
		setRuns({});
		setExpandedRuns({});
		setDraft("");
	}, [projectId]);

	useEffect(() => {
		if (!projectId) return;
		const list = sessions.data?.data ?? [];
		if (!selectedId && list.length > 0) setSelectedId(list[0].id);
	}, [projectId, sessions.data, selectedId]);

	const detail = useQuery({
		queryKey: ["agent-session", projectId, selectedId],
		enabled: !!projectId && !!selectedId,
		queryFn: () => agentApi.session(selectedId as string),
	});

	const tools = useQuery({
		queryKey: ["agent-tools"],
		queryFn: () => agentApi.tools(),
	});
	const userAsks = useQuery({
		queryKey: ["agent-user-asks", projectId],
		enabled: !!projectId,
		queryFn: () => agentApi.userAsks(),
		refetchInterval: 1000,
	});

	const create = useMutation({
		mutationFn: () => {
			if (!projectId) throw new Error("先选择一个工程");
			return agentApi.createSession({ project_id: projectId });
		},
		onSuccess: (result) => {
			setSelectedId(result.data.id);
			setSessionsOpen(false);
			void queryClient.invalidateQueries({
				queryKey: ["agent-sessions", projectId],
			});
		},
	});

	const deleteSession = useMutation({
		mutationFn: (id: string) => agentApi.deleteSession(id),
		onSuccess: (_result, id) => {
			const remaining = (sessions.data?.data ?? []).filter(
				(session) => session.id !== id,
			);
			setSelectedId((current) =>
				current === id ? (remaining[0]?.id ?? null) : current,
			);
			queryClient.removeQueries({
				queryKey: ["agent-session", projectId, id],
			});
			void queryClient.invalidateQueries({
				queryKey: ["agent-sessions", projectId],
			});
		},
	});

	const chat = useMutation({
		mutationFn: (input: { sessionId: string; content: string }) =>
			agentApi.chat(input.sessionId, input.content),
		onMutate: ({ sessionId, content }) => {
			stickToBottom.current = true;
			setDraft("");
			setRuns((previous) => ({
				...previous,
				[sessionId]: { active: true, startedAt: Date.now(), steps: [] },
			}));
			setExpandedRuns((previous) => ({ ...previous, [sessionId]: false }));
			const createdAt = Date.now();
			const optimistic: AgentMessage = {
				id: `optimistic-${createdAt}`,
				session_id: sessionId,
				role: "user",
				content,
				tool_calls: [],
				tool_call_id: null,
				created_at: createdAt,
			};
			queryClient.setQueryData<Data<AgentSessionDetail>>(
				["agent-session", projectId, sessionId],
				(previous) =>
					previous
						? {
								...previous,
								data: {
									...previous.data,
									messages: [...previous.data.messages, optimistic],
								},
							}
						: previous,
			);
		},
		onSettled: (_data, error, input) => {
			// 无论模型是否可用，用户消息都已经落库；清空草稿并重新拉取真实状态。
			setDraft("");
			setRuns((previous) => {
				const run = previous[input.sessionId];
				if (!run?.active) return previous;
				return {
					...previous,
					[input.sessionId]: {
						...run,
						active: false,
						ok: !error,
						error:
							error instanceof Error
								? error.message
								: error
									? "发送失败"
									: undefined,
						steps: settleRunning(run.steps, error ? "failed" : "done"),
					},
				};
			});
			void queryClient.invalidateQueries({
				queryKey: ["agent-session", projectId, input.sessionId],
			});
			void queryClient.invalidateQueries({
				queryKey: ["agent-sessions", projectId],
			});
		},
	});

	const answerAsk = useMutation({
		mutationFn: (input: {
			id: string;
			selected: string[];
			cancelled: boolean;
		}) =>
			agentApi.answerUserAsk(input.id, {
				selected: input.selected,
				cancelled: input.cancelled,
			}),
		onSuccess: () => {
			void queryClient.invalidateQueries({
				queryKey: ["agent-user-asks", projectId],
			});
			void queryClient.invalidateQueries({
				queryKey: ["agent-session", projectId],
			});
			void queryClient.invalidateQueries({
				queryKey: ["project", projectId],
			});
			void queryClient.invalidateQueries({ queryKey: ["projects"] });
		},
	});

	const messages = detail.data?.data.messages ?? [];
	const openAsks = (userAsks.data?.data ?? []).filter(
		(ask) => ask.project_id === projectId,
	);
	const pendingAsk =
		openAsks.find((ask) => ask.session_id === selectedId) ?? openAsks[0];
	const openedAskId = useRef<string | null>(null);

	useEffect(() => {
		if (!pendingAsk || openedAskId.current === pendingAsk.id) return;
		openedAskId.current = pendingAsk.id;
		onRequestOpen?.();
	}, [onRequestOpen, pendingAsk]);

	const toolResultErrors = new Map<string, string>();
	const toolOutputs = new Map<string, string>();
	for (const message of messages) {
		if (message.role !== "tool" || !message.tool_call_id) continue;
		toolOutputs.set(message.tool_call_id, message.content);
		const error = parseToolOutput(message.content).error;
		if (error) toolResultErrors.set(message.tool_call_id, error);
	}
	const conversationItems = buildConversationItems(messages);
	const selectedRun = selectedId ? runs[selectedId] : undefined;
	const selectedRunPersisted = Boolean(
		selectedRun && isRunPersisted(selectedRun, messages),
	);
	const runExpanded = selectedId ? (expandedRuns[selectedId] ?? false) : false;
	const runSignature = selectedRun
		? `${selectedRun.active}:${selectedRun.steps
				.map((step) => `${step.step}:${step.status}`)
				.join(",")}`
		: "";
	const askSignature = pendingAsk?.id ?? "";

	useEffect(() => {
		const onProgress = (event: Event) => {
			const detail = (event as CustomEvent<AgentProgressEvent>).detail;
			if (!detail?.session_id) return;
			setRuns((previous) => ({
				...previous,
				[detail.session_id]: applyProgress(previous[detail.session_id], detail),
			}));
		};
		window.addEventListener(AGENT_PROGRESS_EVENT, onProgress);
		return () => window.removeEventListener(AGENT_PROGRESS_EVENT, onProgress);
	}, []);

	useEffect(() => {
		if (selectedId !== null) stickToBottom.current = true;
	}, [selectedId]);

	useEffect(() => {
		void askSignature;
		const element = messagesRef.current;
		if (!element || !stickToBottom.current || !selectedId) return;
		const idleEmpty = messages.length === 0 && !chat.isPending && !runSignature;
		if (detail.isLoading || idleEmpty) return;
		element.scrollTop = element.scrollHeight;
	}, [
		messages.length,
		chat.isPending,
		runSignature,
		askSignature,
		selectedId,
		detail.isLoading,
	]);

	const toggleRunExpanded = () => {
		if (!selectedId) return;
		setExpandedRuns((previous) => ({
			...previous,
			[selectedId]: !runExpanded,
		}));
	};

	const send = () => {
		const content = draft.trim();
		if (!projectId || !content || !selectedId || chat.isPending) return;
		chat.mutate({ sessionId: selectedId, content });
	};

	const copyMessage = async (message: AgentMessage) => {
		try {
			await writeClipboardText(message.content);
			setCopiedMessageId(message.id);
			window.setTimeout(() => {
				setCopiedMessageId((current) =>
					current === message.id ? null : current,
				);
			}, 1400);
		} catch {
			setCopiedMessageId(null);
		}
	};

	const insertAssetReference = (event: DragEvent<HTMLTextAreaElement>) => {
		const types = Array.from(event.dataTransfer.types ?? []);
		if (!types.includes("text/asset-id")) return;
		event.preventDefault();
		event.stopPropagation();
		setAssetDragOver(false);
		const id = event.dataTransfer.getData("text/asset-id");
		if (!id) return;
		const name = event.dataTransfer.getData("text/asset-name") || id;
		const reference = `[素材: ${name} (${id})]`;
		const element = textareaRef.current;
		const start = element?.selectionStart ?? draft.length;
		const end = element?.selectionEnd ?? start;
		const needsBefore = start > 0 && !/\s/.test(draft[start - 1] ?? "");
		const needsAfter = end < draft.length && !/\s/.test(draft[end] ?? "");
		const insertion = `${needsBefore ? " " : ""}${reference}${needsAfter ? " " : ""}`;
		setDraft(`${draft.slice(0, start)}${insertion}${draft.slice(end)}`);
		const cursor = start + insertion.length;
		requestAnimationFrame(() => {
			element?.focus();
			element?.setSelectionRange(cursor, cursor);
		});
	};

	const conversation = (
		<>
			{!projectId ? (
				<p className="muted">先从文件页选择或创建一个工程。</p>
			) : !selectedId ? (
				<p className="muted">选择或新建一个会话。</p>
			) : detail.isLoading ? (
				<p className="muted">加载中…</p>
			) : detail.isError ? (
				<p className="form-error">会话加载失败</p>
			) : messages.length === 0 && !selectedRun ? (
				<AgentEmpty onPick={setDraft} />
			) : (
				<ul
					ref={messagesRef}
					className="agent-messages"
					data-testid="agent-messages"
					onScroll={(event) => {
						const element = event.currentTarget;
						stickToBottom.current =
							element.scrollHeight - element.scrollTop - element.clientHeight <=
							24;
					}}
				>
					{conversationItems.map((item) =>
						item.kind === "process" ? (
							<li key={item.key} className="agent-process-item">
								<AgentProcessGroup
									steps={item.steps}
									errors={toolResultErrors}
									outputs={toolOutputs}
								/>
							</li>
						) : (
							<li
								key={item.message.id}
								className={`agent-message ${item.message.role}`}
								data-testid={`agent-message-${item.message.id}`}
								onContextMenu={(event) => {
									event.preventDefault();
									void copyMessage(item.message);
								}}
							>
								<div className="agent-message-head">
									<span className="agent-role">
										{ROUND_LABEL[item.message.role]}
									</span>
									<span className="agent-message-meta">
										{copiedMessageId === item.message.id ? (
											<span className="agent-copied">已复制整条消息</span>
										) : null}
										<span className="muted">
											{new Date(item.message.created_at).toLocaleTimeString()}
										</span>
									</span>
								</div>
								{item.message.role === "tool" && item.message.content ? (
									<ToolOutput content={item.message.content} />
								) : item.message.content ? (
									<div className="agent-content">
										<MarkdownContent
											content={item.message.content}
											sessionId={selectedId ?? undefined}
											allowExecute={item.message.role === "assistant"}
										/>
									</div>
								) : null}
							</li>
						),
					)}
					{selectedRun && !selectedRunPersisted ? (
						<li className="agent-run-item">
							<RunTrace
								run={selectedRun}
								expanded={runExpanded}
								onToggle={toggleRunExpanded}
							/>
						</li>
					) : null}
				</ul>
			)}
		</>
	);

	const askError =
		answerAsk.error instanceof Error &&
		answerAsk.variables?.id === pendingAsk?.id
			? answerAsk.error.message
			: null;
	const askPrompt = pendingAsk ? (
		<AskUserChatBox
			key={pendingAsk.id}
			ask={pendingAsk}
			busy={answerAsk.isPending && answerAsk.variables?.id === pendingAsk.id}
			error={askError}
			onAnswer={(selected, cancelled) =>
				answerAsk.mutate({
					id: pendingAsk.id,
					selected,
					cancelled,
				})
			}
		/>
	) : null;

	const composer = (
		<>
			<div className="agent-composer">
				<textarea
					ref={textareaRef}
					className={assetDragOver ? "asset-drop-target" : undefined}
					data-guide-id="agent-input"
					value={draft}
					onChange={(event) => setDraft(event.target.value)}
					onDragOver={(event) => {
						const types = Array.from(event.dataTransfer.types ?? []);
						if (!types.includes("text/asset-id")) return;
						event.preventDefault();
						event.dataTransfer.dropEffect = "copy";
						setAssetDragOver(true);
					}}
					onDragLeave={(event) => {
						const next = event.relatedTarget as Node | null;
						if (!next || !event.currentTarget.contains(next)) {
							setAssetDragOver(false);
						}
					}}
					onDrop={insertAssetReference}
					onKeyDown={(event) => {
						const primaryModifier = event.ctrlKey || event.metaKey;
						const shouldSend =
							event.key === "Enter"
								? sendMode === "enter"
									? !event.altKey && !event.shiftKey
									: primaryModifier && !event.altKey && !event.shiftKey
								: sendMode === "ctrl_enter" &&
									primaryModifier &&
									!event.altKey &&
									!event.shiftKey &&
									(event.code === "Space" || event.key === " ");
						if (
							shouldSend &&
							!event.nativeEvent.isComposing
						) {
							event.preventDefault();
							send();
						}
					}}
					placeholder={
						!projectId
							? "先选择一个工程"
							: selectedId
								? sendMode === "enter"
									? "输入消息，Enter 发送，Shift+Enter 换行"
									: "输入消息，Ctrl+Enter 发送，Enter 换行"
								: "先新建一个会话"
					}
					wrap="soft"
					rows={compact ? 2 : 3}
					disabled={!projectId || !selectedId || chat.isPending}
				/>
				<button
					type="button"
					data-guide-id="agent-send"
					onClick={send}
					disabled={
						!projectId || !selectedId || !draft.trim() || chat.isPending
					}
				>
					{chat.isPending ? "思考中…" : "发送"}
				</button>
			</div>
			{chat.error instanceof Error &&
			selectedRun?.error !== chat.error.message ? (
				<p className="form-error">{chat.error.message}</p>
			) : null}
		</>
	);

	const sessionList = sessions.data?.data ?? [];
	const selectedSession = sessionList.find(
		(session) => session.id === selectedId,
	);
	const sessionDrawer = sessionsOpen ? (
		<AgentSessionDrawer
			sessions={sessionList}
			selectedId={selectedId}
			isLoading={sessions.isLoading}
			onSelect={(id) => {
				setSelectedId(id);
				setSessionsOpen(false);
			}}
			onDelete={(id) => deleteSession.mutate(id)}
			onCreate={() => create.mutate()}
			creating={create.isPending}
			creatingError={
				create.error instanceof Error ? create.error.message : undefined
			}
			deletingId={deleteSession.isPending ? deleteSession.variables : undefined}
			deletingError={
				deleteSession.error instanceof Error
					? deleteSession.error.message
					: undefined
			}
			onClose={() => setSessionsOpen(false)}
		/>
	) : null;

	if (compact) {
		if (collapsed) {
			return (
				<aside className="agent-dock collapsed" aria-label="Agent 聊天栏">
					<button
						type="button"
						className="agent-rail"
						title="展开 Agent"
						aria-label="展开 Agent"
						onClick={onToggle}
					>
						Agent
					</button>
				</aside>
			);
		}
		return (
			<aside className="agent-dock" aria-label="Agent 聊天栏">
				{sessionDrawer}
				<header className="agent-dock-head">
					<span className="agent-dock-title">Agent</span>
					<button
						type="button"
						className="agent-session-trigger"
						aria-label="Agent 会话"
						aria-expanded={sessionsOpen}
						data-guide-id="agent-session-select"
						data-testid="agent-session-toggle"
						onClick={() => setSessionsOpen((value) => !value)}
						disabled={!projectId || sessions.isLoading}
					>
						<span className="agent-session-trigger-title">
							{selectedSession?.title ?? "选择会话"}
						</span>
						<span aria-hidden="true">▾</span>
					</button>
					<button
						type="button"
						className="ghost small"
						title="新对话"
						aria-label="新对话"
						data-guide-id="agent-new-chat"
						onClick={() => create.mutate()}
						disabled={!projectId || create.isPending}
					>
						{create.isPending ? "…" : "＋"}
					</button>
					<button
						type="button"
						className="ghost small agent-collapse"
						title="收起 Agent"
						aria-label="收起 Agent"
						onClick={onToggle}
					>
						›
					</button>
				</header>
				{create.error instanceof Error ? (
					<p className="form-error agent-dock-error">{create.error.message}</p>
				) : null}
				<div className="agent-dock-body">
					{conversation}
					{askPrompt}
					{composer}
				</div>
			</aside>
		);
	}

	return (
		<main className="main agent-panel">
			{sessionDrawer}
			<header className="project-header">
				<div>
					<h1>Agent</h1>
					<p className="muted">
						对话 + 工具调用：读写工程数据、查询 SQL、运行 Python
						脚本。删除/归档/审阅/花费确认仍只由你操作。
					</p>
				</div>
				<div className="agent-header-actions">
					<button
						type="button"
						aria-label="Agent 会话"
						aria-expanded={sessionsOpen}
						data-testid="agent-session-toggle"
						onClick={() => setSessionsOpen((value) => !value)}
					>
						{selectedSession?.title ?? "会话"}
					</button>
					<span className="badge">{tools.data?.data.length ?? 0} 个工具</span>
				</div>
			</header>

			<section className="panel agent-conversation agent-conversation-full">
				{conversation}
				{askPrompt}
				{composer}
			</section>
		</main>
	);
}

function AskOptionPreview({ option }: { option: AgentUserAskOption }) {
	const [broken, setBroken] = useState(false);
	if (!option.preview_url || broken) {
		return (
			<span className="agent-ask-option-fallback" aria-hidden="true">
				{(option.group || option.label).trim().slice(0, 1)}
			</span>
		);
	}
	return (
		<img
			className="agent-ask-option-thumb"
			src={option.preview_url}
			alt=""
			loading="lazy"
			onError={() => setBroken(true)}
		/>
	);
}

type AskUserChatBoxProps = {
	ask: AgentUserAsk;
	busy: boolean;
	error?: string | null;
	onAnswer: (selected: string[], cancelled: boolean) => void;
};

function AskUserChatBox({ ask, busy, error, onAnswer }: AskUserChatBoxProps) {
	const [selected, setSelected] = useState<string[]>([]);
	const picked = new Set(selected);
	const choose = (value: string) => {
		if (busy) return;
		if (!ask.multiple) {
			onAnswer([value], false);
			return;
		}
		setSelected((current) =>
			current.includes(value)
				? current.filter((item) => item !== value)
				: [...current, value],
		);
	};

	return (
		<section
			className="agent-ask-user"
			aria-label="ask_user 选择"
			data-testid="agent-ask-user"
		>
			<header className="agent-ask-head">
				<span className="badge active">ask_user</span>
				<strong>{ask.question}</strong>
			</header>
			{ask.detail ? <p className="agent-ask-detail">{ask.detail}</p> : null}
			<div className="agent-ask-options" data-testid="agent-ask-options">
				{ask.options.map((option) => {
					const active = picked.has(option.value);
					return (
						<button
							key={option.value}
							type="button"
							className={`agent-ask-option${active ? " picked" : ""}`}
							aria-pressed={ask.multiple ? active : undefined}
							data-testid={`agent-ask-option-${option.value}`}
							disabled={busy}
							onClick={() => choose(option.value)}
						>
							<AskOptionPreview option={option} />
							<span className="agent-ask-option-copy">
								{option.group ? (
									<span className="agent-ask-option-group">{option.group}</span>
								) : null}
								<strong>{option.label}</strong>
								{option.description ? (
									<span className="agent-ask-option-description">
										{option.description}
									</span>
								) : null}
							</span>
						</button>
					);
				})}
			</div>
			<div className="agent-ask-actions">
				{ask.multiple ? (
					<button
						type="button"
						className="primary"
						data-testid="agent-ask-confirm"
						disabled={busy || selected.length === 0}
						onClick={() => onAnswer(selected, false)}
					>
						{busy ? "处理中…" : "确认所选"}
					</button>
				) : null}
				{ask.allow_cancel ? (
					<button
						type="button"
						className="ghost"
						data-testid="agent-ask-cancel"
						disabled={busy}
						onClick={() => onAnswer([], true)}
					>
						{ask.kind === "visual_style" ? "取消本次生成" : "取消"}
					</button>
				) : null}
				<span className="muted">
					{busy
						? "正在提交选择…"
						: ask.multiple
							? "可选择多项"
							: "点击后自动继续"}
				</span>
			</div>
			{error ? (
				<p className="form-error" role="alert">
					{error}
				</p>
			) : null}
		</section>
	);
}

type ParsedToolOutput = {
	json: boolean;
	value?: unknown;
	text: string;
	error?: string;
};

function stringifyToolError(value: unknown): string | undefined {
	if (value == null) return undefined;
	const text = typeof value === "string" ? value : JSON.stringify(value);
	const trimmed = text?.trim();
	return trimmed ? trimmed : undefined;
}

function parseToolOutput(content: string): ParsedToolOutput {
	const text = content.trim();
	if (!text) return { json: false, text: "" };
	try {
		const value: unknown = JSON.parse(text);
		const error =
			value &&
			typeof value === "object" &&
			!Array.isArray(value) &&
			"error" in value
				? stringifyToolError((value as Record<string, unknown>).error)
				: undefined;
		return { json: true, value, text, error };
	} catch {
		return { json: false, text };
	}
}

function AgentProcessGroup({
	steps,
	errors,
	outputs,
}: {
	steps: ProcessStep[];
	errors: Map<string, string>;
	outputs: Map<string, string>;
}) {
	const [expanded, setExpanded] = useState(false);
	const [copied, setCopied] = useState(false);
	const thinkingCount = steps.filter((step) => step.kind === "thinking").length;
	const calls = steps.filter(
		(step): step is Extract<ProcessStep, { kind: "tool" }> =>
			step.kind === "tool",
	);
	const firstId =
		steps.find((step) => step.kind === "thinking")?.key ?? "process";
	const failures = calls.filter((step) => errors.has(step.call.id));
	return (
		<section
			aria-label="Agent 过程"
			className={`agent-process${failures.length > 0 ? " failed" : ""}`}
			onContextMenu={(event) => {
				const target = event.target;
				if (
					target instanceof Element &&
					target.closest(
						"pre, code, .agent-process-detail-body, .agent-tool-detail-body",
					)
				) {
					return;
				}
				event.preventDefault();
				void writeClipboardText(processCopyText(steps, errors, outputs))
					.then(() => {
						setCopied(true);
						window.setTimeout(() => setCopied(false), 1400);
					})
					.catch(() => setCopied(false));
			}}
		>
			<button
				type="button"
				className="agent-process-summary"
				aria-expanded={expanded}
				data-testid={`agent-process-toggle-${firstId}`}
				onClick={() => setExpanded((value) => !value)}
			>
				<span className="agent-tool-call-caret" aria-hidden="true">
					{expanded ? "▾" : "▸"}
				</span>
				<span className="agent-process-title">Agent 过程</span>
				<span className="muted">
					{thinkingCount} 轮思考 · {calls.length} 次工具调用
				</span>
				{failures.length > 0 ? (
					<span className="agent-tool-call-failed">
						{failures.length} 个失败
					</span>
				) : null}
				{copied ? <span className="agent-copied">已复制整块过程</span> : null}
			</button>
			{expanded ? (
				<div className="agent-process-body">
					<ol className="agent-process-sequence">
						{steps.map((step) =>
							step.kind === "thinking" ? (
								<AgentThinkingItem key={`thinking-${step.key}`} step={step} />
							) : (
								<ToolCall
									key={`tool-${step.call.id}`}
									call={step.call}
									error={errors.get(step.call.id)}
									output={outputs.get(step.call.id)}
								/>
							),
						)}
					</ol>
				</div>
			) : null}
		</section>
	);
}

function AgentThinkingItem({
	step,
}: {
	step: Extract<ProcessStep, { kind: "thinking" }>;
}) {
	const content = step.content.trim();
	return (
		<li className="agent-process-sequence-item">
			<details
				className="agent-process-detail"
				data-testid={`agent-thinking-${step.key}`}
			>
				<summary
					className="agent-process-sub-toggle"
					data-testid={`agent-thinking-toggle-${step.key}`}
				>
					<span className="agent-tool-call-caret" aria-hidden="true">
						▸
					</span>
					<span>思考 · 第 {step.round} 轮</span>
					<span className="muted">{content ? "已完成" : "直接调用工具"}</span>
				</summary>
				<div className="agent-process-detail-body">
					{content ? (
						<p className="agent-thinking-content">{content}</p>
					) : (
						<p className="muted">模型本轮直接请求工具。</p>
					)}
				</div>
			</details>
		</li>
	);
}

function ToolCall({
	call,
	error,
	output,
}: {
	call: AgentToolCall;
	error?: string;
	output?: string;
}) {
	const label = toolLabel(call.name);
	let argumentsText = "{}";
	try {
		argumentsText = JSON.stringify(call.arguments ?? {}, null, 2) ?? "{}";
	} catch {
		argumentsText = String(call.arguments ?? "{}");
	}
	const parsedOutput = output ? parseToolOutput(output) : undefined;
	const outputText = parsedOutput?.text
		? parsedOutput.json
			? (JSON.stringify(parsedOutput.value, null, 2) ?? parsedOutput.text)
			: parsedOutput.text
		: undefined;
	return (
		<li
			className="agent-tool-call agent-process-sequence-item"
			data-testid={`tool-call-${call.id}`}
			data-tool={call.name}
		>
			<details className="agent-tool-call-details">
				<summary
					className="agent-tool-call-head"
					data-testid={`tool-toggle-${call.id}`}
				>
					<span className="agent-tool-call-caret" aria-hidden="true">
						▸
					</span>
					<span className="badge active">{label}</span>
					{label !== call.name ? (
						<span className="muted">{call.name}</span>
					) : null}
					{error ? (
						<span className="agent-tool-call-failed">失败</span>
					) : (
						<span className="muted agent-tool-call-detail">
							{outputText ? "已返回结果" : "参数"}
						</span>
					)}
				</summary>
				<div className="agent-tool-detail-body">
					{error ? <div className="agent-tool-call-error">{error}</div> : null}
					<div className="agent-tool-detail-label">工具参数</div>
					<pre className="agent-tool-args" data-testid={`tool-args-${call.id}`}>
						{argumentsText}
					</pre>
					{outputText ? (
						<>
							<div className="agent-tool-detail-label">工具结果</div>
							<pre
								className="agent-tool-args"
								data-testid={`tool-result-${call.id}`}
							>
								{outputText}
							</pre>
						</>
					) : null}
				</div>
			</details>
		</li>
	);
}

function ToolOutput({ content }: { content: string }) {
	const [expanded, setExpanded] = useState(false);
	const parsed = parseToolOutput(content);
	if (!parsed.text) return null;
	if (!parsed.json) {
		return <p className="agent-content">{parsed.text}</p>;
	}
	const pretty = JSON.stringify(parsed.value, null, 2) ?? parsed.text;
	return (
		<div className="agent-tool-output">
			{parsed.error ? (
				<div className="agent-tool-error" role="alert">
					<strong>工具执行失败</strong>
					<span>{parsed.error}</span>
				</div>
			) : null}
			<button
				type="button"
				className="agent-tool-result-toggle"
				aria-expanded={expanded}
				onClick={() => setExpanded((value) => !value)}
			>
				<span className="agent-tool-call-caret" aria-hidden="true">
					{expanded ? "▾" : "▸"}
				</span>
				{parsed.error ? "查看完整结果" : "查看工具结果"}
			</button>
			{expanded ? <pre className="agent-tool-args">{pretty}</pre> : null}
		</div>
	);
}

type RunTraceProps = {
	run: AgentRun;
	expanded: boolean;
	onToggle: () => void;
};

function RunTrace({ run, expanded, onToggle }: RunTraceProps) {
	const orderedSteps = [...run.steps].sort(
		(left, right) => left.step - right.step,
	);
	const activeStep = [...orderedSteps]
		.reverse()
		.find((step) => step.status === "running");
	const failedTools = orderedSteps.filter(
		(step) => step.kind === "tool" && step.status !== "done",
	).length;
	let summary = "正在准备…";
	if (!run.active && run.ok) {
		const elapsed = formatElapsed(run.finalElapsedMs);
		summary = `已完成 · ${run.steps.length} 步${
			failedTools > 0 ? ` · ${failedTools} 个工具失败` : ""
		}${elapsed ? ` · ${elapsed}` : ""}`;
	} else if (!run.active) {
		const elapsed = formatElapsed(run.finalElapsedMs);
		summary = `运行失败${elapsed ? ` · ${elapsed}` : ""}`;
	} else if (activeStep?.kind === "tool") {
		summary = `正在${toolLabel(activeStep.tool)}…`;
	} else if (activeStep) {
		summary = `正在思考…`;
	}

	return (
		<div
			className={`agent-run ${
				run.active ? "running" : run.ok && failedTools === 0 ? "done" : "failed"
			}`}
		>
			<button
				type="button"
				className="agent-run-summary"
				aria-expanded={expanded}
				onClick={onToggle}
			>
				<span className="agent-run-caret" aria-hidden="true">
					{expanded ? "▾" : "▸"}
				</span>
				{run.active ? (
					<span className="agent-run-spinner" aria-hidden="true" />
				) : null}
				<span className="agent-process-title">Agent 过程</span>
				<span className="agent-run-text">{summary}</span>
			</button>
			{expanded ? (
				<div className="agent-run-body">
					{run.error ? (
						<p
							className="agent-run-error"
							data-testid="agent-run-error"
							role="alert"
						>
							{run.error}
						</p>
					) : null}
					{orderedSteps.length === 0 ? (
						<p className="muted">准备请求…</p>
					) : (
						<ol className="agent-run-steps agent-process-sequence">
							{orderedSteps.map((step) =>
								step.kind === "thinking" ? (
									<RunThinkingStep key={step.step} step={step} />
								) : (
									<RunToolStep key={step.step} step={step} />
								),
							)}
						</ol>
					)}
				</div>
			) : null}
		</div>
	);
}

function runStepStatus(step: RunStep): string {
	if (step.status === "running") return "进行中";
	if (step.status === "rejected") return "已拒绝";
	if (step.status === "failed") return "失败";
	return formatElapsed(step.elapsed_ms) || "完成";
}

function RunThinkingStep({ step }: { step: RunStep }) {
	return (
		<li
			className={`agent-run-step ${step.status}`}
			data-testid={`agent-run-thinking-${step.step}`}
		>
			<details className="agent-run-detail">
				<summary
					className="agent-process-sub-toggle"
					data-testid={`agent-run-thinking-toggle-${step.step}`}
				>
					<span className="agent-tool-call-caret" aria-hidden="true">
						▸
					</span>
					<span className="agent-run-mark" aria-hidden="true">
						{step.status === "running"
							? "…"
							: step.status === "done"
								? "✓"
								: "×"}
					</span>
					<span className="agent-run-label">
						思考{step.round ? ` · 第 ${step.round} 轮` : ""}
					</span>
					<span className="muted">{runStepStatus(step)}</span>
				</summary>
				<div className="agent-run-step-body">
					{step.error ? (
						<div className="agent-run-step-error">{step.error}</div>
					) : (
						<p className="muted" data-testid="agent-run-thinking-body">
							{step.status === "running"
								? "模型正在整理下一步。"
								: "本轮思考已完成。"}
						</p>
					)}
				</div>
			</details>
		</li>
	);
}

function RunToolStep({ step }: { step: RunStep }) {
	let argumentsText = "{}";
	try {
		argumentsText =
			step.arguments == null
				? "{}"
				: (JSON.stringify(step.arguments, null, 2) ?? "{}");
	} catch {
		argumentsText = String(step.arguments ?? "{}");
	}
	return (
		<li
			className={`agent-tool-call agent-run-tool-step ${step.status}`}
			data-testid={`agent-run-tool-${step.step}`}
		>
			<details className="agent-tool-call-details">
				<summary
					className="agent-tool-call-head"
					data-testid={`agent-run-tool-toggle-${step.step}`}
					data-tool={step.tool ?? ""}
				>
					<span className="agent-tool-call-caret" aria-hidden="true">
						▸
					</span>
					<span className="badge active">{toolLabel(step.tool)}</span>
					{step.error ? (
						<span className="agent-tool-call-failed">失败</span>
					) : (
						<span className="muted agent-tool-call-detail">
							{runStepStatus(step)}
						</span>
					)}
				</summary>
				<div className="agent-tool-detail-body">
					{step.error ? (
						<div className="agent-tool-call-error">{step.error}</div>
					) : null}
					<div className="agent-tool-detail-label">工具参数</div>
					<pre
						className="agent-tool-args"
						data-testid={`agent-run-tool-args-${step.step}`}
					>
						{argumentsText}
					</pre>
				</div>
			</details>
		</li>
	);
}
