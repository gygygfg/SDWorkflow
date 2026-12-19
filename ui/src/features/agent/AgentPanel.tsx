import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";

import { agentApi } from "../../shared/api/agent";
import type {
	AgentIdentity,
	AgentMessage,
	AgentToolCall,
} from "../../shared/api/types";
import { invalidateAgentSessions } from "../../shared/query";

const ROUND_LABEL: Record<AgentMessage["role"], string> = {
	system: "系统",
	user: "你",
	assistant: "助手",
	tool: "工具",
};

const DEFAULT_IDENTITY = "assistant";
const EMPTY_SUGGESTIONS = [
	"列出当前工程和素材",
	"帮我为工程 X 建一个图像作业",
	"读一下时间轴并告诉我还缺什么",
];

type Props = {
	/** 右侧常驻的窄栏模式：会话用下拉选择，消息区自己滚动。 */
	compact?: boolean;
	/** 常驻栏收起成一条窄轨。 */
	collapsed?: boolean;
	onToggle?: () => void;
};

function identityLabel(identities: AgentIdentity[], id: string) {
	return identities.find((item) => item.id === id)?.name ?? id;
}

function IdentityBar({
	identities,
	value,
	summary,
	disabled,
	onChange,
}: {
	identities: AgentIdentity[];
	value: string;
	summary?: string;
	disabled: boolean;
	onChange: (next: string) => void;
}) {
	const listed = identities.some((item) => item.id === value);
	return (
		<div className="agent-identity">
			<label className="agent-identity-label">
				<span>身份</span>
				<select
					aria-label="Agent 身份"
					value={value}
					disabled={disabled || identities.length === 0}
					onChange={(event) => onChange(event.target.value)}
				>
					{identities.map((item) => (
						<option key={item.id} value={item.id} title={item.summary}>
							{item.name}
						</option>
					))}
					{!listed ? <option value={value}>加载中…</option> : null}
				</select>
			</label>
			{summary ? (
				<span className="agent-identity-summary muted">{summary}</span>
			) : null}
		</div>
	);
}

function AgentEmpty({
	identity,
	onPick,
}: {
	identity?: AgentIdentity;
	onPick: (text: string) => void;
}) {
	const suggestions = identity?.suggestions.length
		? identity.suggestions
		: EMPTY_SUGGESTIONS;
	return (
		<div className="agent-empty">
			{identity ? <p>{identity.greeting}</p> : null}
			<p>可以直接说：</p>
			<ul className="muted">
				{suggestions.map((item) => (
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

export function AgentPanel({
	compact = false,
	collapsed = false,
	onToggle,
}: Props) {
	const queryClient = useQueryClient();
	const [selectedId, setSelectedId] = useState<string | null>(null);
	const [identityDraft, setIdentityDraft] = useState(DEFAULT_IDENTITY);
	const [draft, setDraft] = useState("");
	const bottom = useRef<HTMLDivElement | null>(null);

	const sessions = useQuery({
		queryKey: ["agent-sessions"],
		queryFn: () => agentApi.sessions(),
	});

	const identitiesQuery = useQuery({
		queryKey: ["agent-identities"],
		queryFn: () => agentApi.identities(),
		staleTime: 5 * 60_000,
	});
	const identities = identitiesQuery.data?.data ?? [];

	useEffect(() => {
		const list = sessions.data?.data ?? [];
		if (!selectedId && list.length > 0) setSelectedId(list[0].id);
	}, [sessions.data, selectedId]);

	const detail = useQuery({
		queryKey: ["agent-session", selectedId],
		enabled: !!selectedId,
		queryFn: () => agentApi.session(selectedId as string),
	});

	const tools = useQuery({
		queryKey: ["agent-tools"],
		queryFn: () => agentApi.tools(),
	});

	const selectedSession =
		detail.data?.data.session ??
		sessions.data?.data.find((session) => session.id === selectedId);
	const sessionIdentity = selectedSession?.identity;

	useEffect(() => {
		if (sessionIdentity) setIdentityDraft(sessionIdentity);
	}, [sessionIdentity]);

	const create = useMutation({
		mutationFn: () =>
			agentApi.createSession({ identity: identityDraft || DEFAULT_IDENTITY }),
		onSuccess: (result) => {
			setSelectedId(result.data.id);
			setIdentityDraft(result.data.identity || DEFAULT_IDENTITY);
			void queryClient.invalidateQueries({ queryKey: ["agent-sessions"] });
		},
	});

	const switchIdentity = useMutation({
		mutationFn: (input: { id: string; identity: string }) =>
			agentApi.updateSession(input.id, { identity: input.identity }),
		onSuccess: (result) => {
			setIdentityDraft(result.data.identity);
			invalidateAgentSessions(queryClient);
		},
		onError: () => {
			if (sessionIdentity) setIdentityDraft(sessionIdentity);
		},
	});

	const chat = useMutation({
		mutationFn: (content: string) =>
			agentApi.chat(selectedId as string, content),
		onSettled: () => {
			// 无论模型是否可用，用户消息都已经落库；清空草稿并重新拉取真实状态。
			setDraft("");
			void queryClient.invalidateQueries({
				queryKey: ["agent-session", selectedId],
			});
			void queryClient.invalidateQueries({ queryKey: ["agent-sessions"] });
		},
	});

	const messages = detail.data?.data.messages ?? [];

	useEffect(() => {
		void messages.length;
		void chat.isPending;
		bottom.current?.scrollIntoView({ block: "end" });
	}, [messages.length, chat.isPending]);

	const send = () => {
		const content = draft.trim();
		if (!content || !selectedId || chat.isPending) return;
		chat.mutate(content);
	};

	const changeIdentity = (next: string) => {
		setIdentityDraft(next);
		if (selectedId) switchIdentity.mutate({ id: selectedId, identity: next });
	};

	const currentIdentity =
		identities.find((item) => item.id === identityDraft) ?? identities[0];
	const identityBar = (
		<IdentityBar
			identities={identities}
			value={currentIdentity?.id ?? identityDraft}
			summary={currentIdentity?.summary}
			disabled={
				identitiesQuery.isLoading ||
				switchIdentity.isPending ||
				create.isPending
			}
			onChange={changeIdentity}
		/>
	);
	const identityError =
		switchIdentity.error instanceof Error ? switchIdentity.error.message : null;

	const conversation = (
		<>
			{!selectedId ? (
				<p className="muted">选择或新建一个会话。</p>
			) : detail.isLoading ? (
				<p className="muted">加载中…</p>
			) : detail.isError ? (
				<p className="form-error">会话加载失败</p>
			) : messages.length === 0 ? (
				<AgentEmpty identity={currentIdentity} onPick={setDraft} />
			) : (
				<ul className="agent-messages">
					{messages.map((message) => (
						<li key={message.id} className={`agent-message ${message.role}`}>
							<div className="agent-message-head">
								<span className="agent-role">{ROUND_LABEL[message.role]}</span>
								<span className="muted">
									{new Date(message.created_at).toLocaleTimeString()}
								</span>
							</div>
							{message.content ? (
								<p className="agent-content">{message.content}</p>
							) : null}
							{message.tool_calls.length > 0 ? (
								<ul className="agent-tool-calls">
									{message.tool_calls.map((call) => (
										<ToolCall key={call.id} call={call} />
									))}
								</ul>
							) : null}
						</li>
					))}
				</ul>
			)}
			<div ref={bottom} />
		</>
	);

	const composer = (
		<>
			<div className="agent-composer">
				<textarea
					value={draft}
					onChange={(event) => setDraft(event.target.value)}
					onKeyDown={(event) => {
						if (event.key === "Enter" && !event.shiftKey) {
							event.preventDefault();
							send();
						}
					}}
					placeholder={
						selectedId
							? "输入消息，Enter 发送，Shift+Enter 换行"
							: "先新建一个会话"
					}
					rows={compact ? 2 : 3}
					disabled={!selectedId || chat.isPending}
				/>
				<button
					type="button"
					onClick={send}
					disabled={!selectedId || !draft.trim() || chat.isPending}
				>
					{chat.isPending ? "思考中…" : "发送"}
				</button>
			</div>
			{chat.error instanceof Error ? (
				<p className="form-error">{chat.error.message}</p>
			) : null}
		</>
	);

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
				<header className="agent-dock-head">
					<span className="agent-dock-title">Agent</span>
					<select
						aria-label="Agent 会话"
						value={selectedId ?? ""}
						onChange={(event) => setSelectedId(event.target.value || null)}
						disabled={sessions.isLoading}
					>
						{(sessions.data?.data.length ?? 0) === 0 ? (
							<option value="">无会话</option>
						) : null}
						{sessions.data?.data.map((session) => (
							<option key={session.id} value={session.id}>
								{session.title}
							</option>
						))}
					</select>
					<button
						type="button"
						className="ghost small"
						title="新对话"
						aria-label="新对话"
						onClick={() => create.mutate()}
						disabled={create.isPending}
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
				{identityError ? (
					<p className="form-error agent-dock-error">{identityError}</p>
				) : null}
				<div className="agent-dock-body">
					{identityBar}
					{conversation}
					{composer}
				</div>
			</aside>
		);
	}

	return (
		<main className="main agent-panel">
			<header className="project-header">
				<div>
					<h1>Agent</h1>
					<p className="muted">
						对话 +
						工具调用：读取工程、创建作业、编译提示词。删除/归档/审阅/花费确认仍只由你操作。
					</p>
				</div>
				<span className="badge">{tools.data?.data.length ?? 0} 个工具</span>
			</header>

			<div className="agent-layout">
				<section className="panel agent-sessions">
					<div className="section-title">
						会话
						<span>{sessions.data?.data.length ?? 0}</span>
					</div>
					<button
						type="button"
						onClick={() => create.mutate()}
						disabled={create.isPending}
					>
						{create.isPending ? "创建中…" : "新对话"}
					</button>
					{create.error instanceof Error ? (
						<p className="form-error">{create.error.message}</p>
					) : null}
					<ul className="agent-session-list">
						{sessions.data?.data.map((session) => (
							<li key={session.id}>
								<button
									type="button"
									className={
										session.id === selectedId
											? "agent-session active"
											: "agent-session"
									}
									onClick={() => setSelectedId(session.id)}
								>
									<span className="agent-session-title">{session.title}</span>
									<span className="muted">
										{identityLabel(identities, session.identity)} ·{" "}
										{new Date(session.updated_at).toLocaleString()}
									</span>
								</button>
							</li>
						))}
					</ul>
					{sessions.data && sessions.data.data.length === 0 ? (
						<p className="muted">还没有会话，点「新对话」开始。</p>
					) : null}
				</section>

				<section className="panel agent-conversation">
					{identityBar}
					{identityError ? (
						<p className="form-error">{identityError}</p>
					) : null}
					{conversation}
					{composer}
				</section>
			</div>
		</main>
	);
}

function ToolCall({ call }: { call: AgentToolCall }) {
	return (
		<li className="agent-tool-call">
			<span className="badge active">{call.name}</span>
			<code>{JSON.stringify(call.arguments)}</code>
		</li>
	);
}
