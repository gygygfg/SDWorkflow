import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useState } from "react";

import { agentApi } from "../../shared/api/agent";
import { configApi } from "../../shared/api/config";
import {
	type AgentSendMode,
	desktopConfigRecord,
	readAgentSendMode,
	useDesktopConfig,
} from "../../shared/desktop";

type Mode = "none" | "all" | "tools";

/** 配置 → Agent 审批：普通用户用勾选/单选，不需要写 JSON。 */
export function AgentSettingsPanel() {
	const queryClient = useQueryClient();
	const desktop = useDesktopConfig();
	const initialSendMode = readAgentSendMode(desktop.data);
	const [sendMode, setSendMode] = useState<AgentSendMode>(initialSendMode);
	const resolved = useQuery({
		queryKey: ["config", "agent", "approval", "resolve"],
		queryFn: async () =>
			(await configApi.resolve("agent", "approval", null)).data.value,
		retry: false,
	});
	const tools = useQuery({
		queryKey: ["agent-tools"],
		queryFn: () => agentApi.tools(),
	});

	const initial = useMemo<{ mode: Mode; picked: string[] }>(() => {
		const value = resolved.data;
		if (!value || typeof value !== "object") {
			return { mode: "none" as Mode, picked: [] as string[] };
		}
		const object = value as { all?: unknown; tools?: unknown };
		const picked = Array.isArray(object.tools)
			? object.tools.filter((item): item is string => typeof item === "string")
			: [];
		return {
			mode: object.all === true ? "all" : picked.length > 0 ? "tools" : "none",
			picked,
		};
	}, [resolved.data]);

	const [mode, setMode] = useState<Mode>(initial.mode);
	const [picked, setPicked] = useState<string[]>(initial.picked);
	const [filter, setFilter] = useState("");

	useEffect(() => {
		setMode(initial.mode);
		setPicked(initial.picked);
	}, [initial]);

	useEffect(() => {
		setSendMode(initialSendMode);
	}, [initialSendMode]);

	const saveSendMode = useMutation({
		mutationFn: (input: { mode: AgentSendMode; previous: AgentSendMode }) =>
			configApi.set("desktop", "default", "global", null, {
				...desktopConfigRecord(desktop.data),
				agent_send_mode: input.mode,
			}),
		onSuccess: () => {
			void queryClient.invalidateQueries({ queryKey: ["desktop-config"] });
		},
		onError: (_error, input) => {
			setSendMode(input.previous);
		},
	});

	const save = useMutation({
		mutationFn: (input: { mode: Mode; picked: string[] }) =>
			configApi.set("agent", "approval", "global", null, {
				all: input.mode === "all",
				tools: input.mode === "tools" ? input.picked : [],
			}),
		onSuccess: () => {
			void queryClient.invalidateQueries({
				queryKey: ["config", "agent", "approval", "resolve"],
			});
		},
	});

	const visible = (tools.data?.data ?? []).filter((tool) => {
		const needle = filter.trim().toLowerCase();
		if (!needle) return true;
		return (
			tool.name.toLowerCase().includes(needle) ||
			tool.description.toLowerCase().includes(needle)
		);
	});

	const toggleTool = (name: string) => {
		setPicked((current) =>
			current.includes(name)
				? current.filter((item) => item !== name)
				: [...current, name],
		);
	};

	const saveNow = () => save.mutate({ mode, picked });
	const chooseSendMode = (next: AgentSendMode) => {
		if (next === sendMode || saveSendMode.isPending) return;
		const previous = sendMode;
		setSendMode(next);
		saveSendMode.mutate({ mode: next, previous });
	};

	return (
		<main className="main agent-settings">
			<header className="project-header">
				<div>
					<h1>Agent 审批</h1>
					<p className="muted">
						默认不拦截；开启后 Agent 调用对应工具前会挂起，等你在界面确认。
					</p>
				</div>
				<span className={`badge ${mode === "none" ? "" : "active"}`}>
					{mode === "none"
						? "不拦截"
						: mode === "all"
							? "全部工具"
							: `${picked.length} 个工具`}
				</span>
			</header>

			<section className="panel">
				<div className="section-title">
					输入框发送方式
					<span>
						{sendMode === "enter" ? "Enter 发送" : "Ctrl+Enter 发送"}
					</span>
				</div>
				<div
					className="choice-cards"
					role="radiogroup"
					aria-label="Agent 输入框发送方式"
				>
					<label
						className={`choice-card ${sendMode === "ctrl_enter" ? "on" : ""}`}
					>
						<input
							type="radio"
							name="agent-send-mode"
							value="ctrl_enter"
							checked={sendMode === "ctrl_enter"}
							data-testid="agent-send-mode-ctrl-enter"
							onChange={() => chooseSendMode("ctrl_enter")}
							disabled={saveSendMode.isPending}
						/>
						<span className="choice-card-body">
							<b>Ctrl+Enter 发送</b>
							<span>Enter 换行，Ctrl+Enter 发送；适合连续输入多行消息。</span>
						</span>
					</label>
					<label
						className={`choice-card ${sendMode === "enter" ? "on" : ""}`}
					>
						<input
							type="radio"
							name="agent-send-mode"
							value="enter"
							checked={sendMode === "enter"}
							data-testid="agent-send-mode-enter"
							onChange={() => chooseSendMode("enter")}
							disabled={saveSendMode.isPending}
						/>
						<span className="choice-card-body">
							<b>Enter 直接发送</b>
							<span>Enter 直接发送，Shift+Enter 换行；适合快速对话。</span>
						</span>
					</label>
				</div>
				{saveSendMode.error instanceof Error ? (
					<p className="form-error">{saveSendMode.error.message}</p>
				) : null}
			</section>

			<section className="panel">
				<div className="section-title">审批范围</div>
				<div
					className="choice-cards"
					role="radiogroup"
					aria-label="Agent 审批范围"
				>
					<label className={`choice-card ${mode === "none" ? "on" : ""}`}>
						<input
							type="radio"
							name="agent-approval-mode"
							value="none"
							checked={mode === "none"}
							data-testid="agent-approval-none"
							onChange={() => setMode("none")}
						/>
						<span className="choice-card-body">
							<b>不拦截</b>
							<span>Agent 直接执行工具；适合只读、低风险操作。</span>
						</span>
					</label>
					<label className={`choice-card ${mode === "all" ? "on" : ""}`}>
						<input
							type="radio"
							name="agent-approval-mode"
							value="all"
							checked={mode === "all"}
							data-testid="agent-approval-all"
							onChange={() => setMode("all")}
						/>
						<span className="choice-card-body">
							<b>全部工具</b>
							<span>每次工具调用都先确认；最安全，但操作会慢一些。</span>
						</span>
					</label>
					<label className={`choice-card ${mode === "tools" ? "on" : ""}`}>
						<input
							type="radio"
							name="agent-approval-mode"
							value="tools"
							checked={mode === "tools"}
							data-testid="agent-approval-tools"
							onChange={() => setMode("tools")}
						/>
						<span className="choice-card-body">
							<b>指定工具</b>
							<span>只拦截下面勾选的工具，其它工具照常执行。</span>
						</span>
					</label>
				</div>
			</section>

			{mode === "tools" ? (
				<section className="panel">
					<div className="section-title">
						要审批的工具
						<span>{picked.length} 个</span>
					</div>
					<input
						className="side-search"
						aria-label="筛选 Agent 工具"
						placeholder="筛选工具名 / 说明"
						value={filter}
						onChange={(event) => setFilter(event.target.value)}
					/>
					{tools.isLoading ? <p className="muted">加载工具…</p> : null}
					{tools.isError ? (
						<p className="form-error">工具列表加载失败</p>
					) : null}
					<ul className="approval-tools">
						{visible.map((tool) => (
							<li key={tool.name}>
								<label>
									<input
										type="checkbox"
										aria-label={`审批工具 ${tool.name}`}
										checked={picked.includes(tool.name)}
										onChange={() => toggleTool(tool.name)}
									/>
									<span>
										<b>{tool.name}</b>
										<em>{tool.description}</em>
									</span>
								</label>
							</li>
						))}
					</ul>
					{visible.length === 0 ? (
						<p className="muted">没有匹配的工具。</p>
					) : null}
				</section>
			) : null}

			<div className="config-actions">
				<button type="button" onClick={saveNow} disabled={save.isPending}>
					{save.isPending ? "保存中…" : "保存审批设置"}
				</button>
				{save.error instanceof Error ? (
					<span className="form-error">{save.error.message}</span>
				) : null}
				{save.isSuccess ? <span className="muted">已保存</span> : null}
			</div>
		</main>
	);
}
