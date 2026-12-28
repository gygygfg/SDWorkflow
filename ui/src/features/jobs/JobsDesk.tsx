import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { ComponentScope } from "../../app/ComponentScope";
import { jobsApi } from "../../shared/api/jobs";
import type {
	Job,
	JobKind,
	JobState,
	Workflow,
	WorkflowRun,
} from "../../shared/api/types";
import {
	workflowsApi,
	workflowsQueryKey,
} from "../../shared/api/workflows";
import { must } from "../../shared/must";
import { activePolling } from "../../shared/query";
import { AiRefineRoundsSelect } from "./AiRefineRoundsSelect";
import {
	EditableJobFields,
	groupJobsByProject,
	type JobField,
	restoreJobFields,
	retryJobFields,
	StructuredJobFields,
	useAllJobsQuery,
	useProjectNames,
} from "./jobsShared";

type Props = {
	projectId: string | null;
};

const STATES: { value: "all" | JobState; label: string }[] = [
	{ value: "all", label: "全部" },
	{ value: "queued", label: "排队" },
	{ value: "running", label: "运行" },
	{ value: "succeeded", label: "完成" },
	{ value: "failed", label: "失败" },
	{ value: "cancelled", label: "取消" },
];

const KINDS: JobKind[] = ["text", "image", "video", "audio", "asr", "vision"];

function hasOutput(value: unknown): boolean {
	if (!value) return false;
	if (typeof value === "object") return Object.keys(value).length > 0;
	return true;
}

function executionParameters(value: unknown): unknown {
	if (!value || typeof value !== "object" || Array.isArray(value)) return null;
	const execution = (value as { execution?: unknown }).execution;
	return execution && typeof execution === "object" ? execution : null;
}

function runDuration(run: WorkflowRun): string {
	if (!run.started_at || !run.finished_at) return "—";
	const ms = Math.max(0, run.finished_at - run.started_at);
	return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`;
}

/** 任务：左作业/工作流运行列表 + 新建，右详情与操作。 */
export function JobsDesk({ projectId }: Props) {
	const queryClient = useQueryClient();
	const [tab, setTab] = useState<"jobs" | "runs">("jobs");
	const [state, setState] = useState<"all" | JobState>("all");
	const [selected, setSelected] = useState<string | null>(null);
	const [selectedIds, setSelectedIds] = useState<string[]>([]);
	const [kind, setKind] = useState<JobKind>("text");
	const [prompt, setPrompt] = useState("");
	const [aiRefine, setAiRefine] = useState(true);
	const [aiRefineRounds, setAiRefineRounds] = useState(2);
	const [includeProjectSettings, setIncludeProjectSettings] = useState(true);
	const [includeStyleCard, setIncludeStyleCard] = useState(true);
	const [includeCharacterCards, setIncludeCharacterCards] = useState(true);
	const [baseAssetId, setBaseAssetId] = useState("");
	const [firstFrameId, setFirstFrameId] = useState("");
	const [lastFrameId, setLastFrameId] = useState("");
	const [message, setMessage] = useState<string | null>(null);
	const [runWorkflowId, setRunWorkflowId] = useState<string | null>(null);
	const [selectedRunId, setSelectedRunId] = useState<string | null>(null);
	const [retryEditing, setRetryEditing] = useState(false);
	const [retryFields, setRetryFields] = useState<JobField[]>([]);
	const [deleteArmed, setDeleteArmed] = useState(false);
	const retryJobLocks = useRef(new Set<string>());
	const retryRunLocks = useRef(new Set<string>());
	const [retryingJobIds, setRetryingJobIds] = useState<Set<string>>(
		() => new Set(),
	);
	const [retryingRunIds, setRetryingRunIds] = useState<Set<string>>(
		() => new Set(),
	);

	const jobs = useAllJobsQuery(["jobs", "desk", projectId]);
	const { names } = useProjectNames();

	const workflows = useQuery({
		queryKey: workflowsQueryKey(projectId, "project"),
		enabled: !!projectId && tab === "runs",
		queryFn: () =>
			workflowsApi.listLibrary({
				scope: "project",
				project_id: must(projectId),
				limit: 100,
			}),
	});

	const workflowList = workflows.data?.data ?? [];
	useEffect(() => {
		if (!runWorkflowId && workflowList.length > 0) {
			setRunWorkflowId(workflowList[0].id);
		}
		if (
			runWorkflowId &&
			workflowList.length > 0 &&
			!workflowList.some((item) => item.id === runWorkflowId)
		) {
			setRunWorkflowId(workflowList[0].id);
		}
	}, [runWorkflowId, workflowList]);

	const runs = useQuery({
		queryKey: ["workflow-runs", runWorkflowId],
		enabled: !!runWorkflowId && tab === "runs",
		queryFn: () => workflowsApi.listRuns(must(runWorkflowId), 50),
		refetchInterval: activePolling<WorkflowRun>(1500),
	});

	const rows = jobs.data?.data ?? [];
	const visible = rows.filter((job) => state === "all" || job.state === state);
	const active = visible.find((job) => job.id === selected) ?? null;

	const activeId = active?.id;
	const activeKind = active?.kind;
	const activeInput = active?.input;
	useEffect(() => {
		void activeId;
		setRetryEditing(false);
		setDeleteArmed(false);
		setRetryFields(activeKind ? retryJobFields(activeKind, activeInput) : []);
	}, [activeId, activeKind, activeInput]);

	const runRows = runs.data?.data ?? [];
	const activeRun =
		runRows.find((run) => run.id === selectedRunId) ?? runRows[0] ?? null;
	const activeWorkflow =
		workflowList.find((item) => item.id === runWorkflowId) ?? null;

	const groups = groupJobsByProject(visible);

	const refresh = () => {
		void queryClient.invalidateQueries({ queryKey: ["jobs"] });
		void queryClient.invalidateQueries({ queryKey: ["jobs-summary"] });
	};
	const beginJobRetry = (id: string) => {
		if (retryJobLocks.current.has(id)) return false;
		retryJobLocks.current.add(id);
		setRetryingJobIds(new Set(retryJobLocks.current));
		return true;
	};
	const endJobRetry = (id: string) => {
		retryJobLocks.current.delete(id);
		setRetryingJobIds(new Set(retryJobLocks.current));
	};
	const beginRunRetry = (id: string) => {
		if (retryRunLocks.current.has(id)) return false;
		retryRunLocks.current.add(id);
		setRetryingRunIds(new Set(retryRunLocks.current));
		return true;
	};
	const endRunRetry = (id: string) => {
		retryRunLocks.current.delete(id);
		setRetryingRunIds(new Set(retryRunLocks.current));
	};

	const create = useMutation({
		mutationFn: () =>
			jobsApi.create({
				project_id: must(projectId),
				kind,
				input:
					kind === "image" || kind === "video"
						? {
								prompt,
								description: prompt,
								ai_refine: aiRefine,
								ai_refine_rounds: aiRefineRounds,
								...(kind === "image" && baseAssetId.trim()
									? { asset_id: baseAssetId.trim() }
									: {
											include_project_settings: includeProjectSettings,
											include_style_card: includeStyleCard,
											include_character_cards: includeCharacterCards,
										}),
								...(kind === "video" && firstFrameId.trim()
									? { first_frame_asset_id: firstFrameId.trim() }
									: {}),
								...(kind === "video" && lastFrameId.trim()
									? { last_frame_asset_id: lastFrameId.trim() }
									: {}),
							}
						: kind === "text"
							? { prompt }
							: { prompt, description: prompt },
			}),
		onSuccess: (result) => {
			setPrompt("");
			setBaseAssetId("");
			setFirstFrameId("");
			setLastFrameId("");
			setSelected(result.data.id);
			setMessage("作业已创建");
			void refresh();
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "创建失败"),
	});

	const batchCancel = useMutation({
		mutationFn: () => jobsApi.cancelMany(selectedIds),
		onSuccess: (result) => {
			setMessage(
				`已取消 ${result.data.ok_count} · 失败 ${result.data.failed_count}`,
			);
			setSelectedIds([]);
			void refresh();
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "取消失败"),
	});

	const cancel = useMutation({
		mutationFn: (id: string) => jobsApi.cancel(id),
		onSuccess: () => {
			setDeleteArmed(false);
			refresh();
		},
	});
	const removeJob = useMutation({
		mutationFn: (id: string) => jobsApi.remove(id),
		onSuccess: (_result, id) => {
			setSelected((current) => (current === id ? null : current));
			setSelectedIds((current) => current.filter((item) => item !== id));
			setDeleteArmed(false);
			setMessage("作业已删除");
			refresh();
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "删除失败"),
	});
	const claim = useMutation({
		mutationFn: (id: string) => jobsApi.claim(id),
		onSuccess: () => {
			setDeleteArmed(false);
			refresh();
		},
	});
	const complete = useMutation({
		mutationFn: (id: string) => jobsApi.complete(id, { text: "E2E 完成" }),
		onSuccess: () => {
			setDeleteArmed(false);
			refresh();
		},
	});
	const fail = useMutation({
		mutationFn: (id: string) => jobsApi.fail(id, "E2E 失败"),
		onSuccess: () => {
			setDeleteArmed(false);
			refresh();
		},
	});
	const retryJob = useMutation({
		mutationFn: ({ id, input }: { id: string; input?: unknown }) =>
			jobsApi.retry(id, input),
		onSuccess: (result) => {
			setSelected(result.data.id);
			setRetryEditing(false);
			setMessage(
				`已保留失败记录，并创建重做作业 ${result.data.id.slice(0, 8)}`,
			);
			void refresh();
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "重做失败"),
		onSettled: (_result, _error, variables) => endJobRetry(variables.id),
	});

	const submitRetry = (useModifiedInput: boolean) => {
		if (active?.state !== "failed") return;
		let input: unknown;
		if (useModifiedInput) {
			try {
				input = restoreJobFields(active.input, retryFields);
			} catch (error) {
				setMessage(
					`字段不合法：${error instanceof Error ? error.message : String(error)}`,
				);
				return;
			}
		}
		if (!beginJobRetry(active.id)) return;
		retryJob.mutate({ id: active.id, input });
	};

	const refreshRuns = () =>
		queryClient.invalidateQueries({
			queryKey: ["workflow-runs", runWorkflowId],
		});
	const cancelRun = useMutation({
		mutationFn: (id: string) => workflowsApi.cancelRun(id),
		onSuccess: () => {
			setMessage("已请求取消工作流运行");
			void refreshRuns();
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "取消失败"),
	});
	const retryRun = useMutation({
		mutationFn: (id: string) => workflowsApi.retryRun(id),
		onSuccess: (result) => {
			setSelectedRunId(result.data.id);
			setMessage("已重新排队");
			void refreshRuns();
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "重试失败"),
		onSettled: (_result, _error, id) => endRunRetry(id),
	});
	const submitRunRetry = () => {
		if (activeRun?.state !== "failed") return;
		if (!beginRunRetry(activeRun.id)) return;
		retryRun.mutate(activeRun.id);
	};

	const toggle = (id: string) =>
		setSelectedIds((current) =>
			current.includes(id)
				? current.filter((item) => item !== id)
				: [...current, id],
		);
	const batchBar = (testId: string) =>
		tab === "jobs" && selectedIds.length > 0 ? (
			<div
				className={`jobs-batch-bar${testId === "jobs-batch-bar-sidebar" ? " jobs-batch-sidebar" : ""}`}
				role="region"
				aria-label="已选任务操作"
				data-testid={testId}
			>
				<strong>已选 {selectedIds.length} 项</strong>
				<div className="jobs-batch-actions">
					<button
						type="button"
						className="ghost small"
						onClick={() => setSelectedIds([])}
					>
						清空
					</button>
					<button
						type="button"
						className="ghost small danger-text"
						onClick={() => batchCancel.mutate()}
						disabled={batchCancel.isPending}
					>
						{batchCancel.isPending
							? "取消中…"
							: `取消选中（${selectedIds.length}）`}
					</button>
				</div>
			</div>
		) : null;

	return (
		<>
			<aside className="sidebar jobs-sidebar">
				<div className="section-title">
					任务
					<span>{tab === "jobs" ? rows.length : runRows.length}</span>
				</div>
				{batchBar("jobs-batch-bar-sidebar")}

				<div className="job-tabs" role="tablist" aria-label="任务视图">
					<button
						type="button"
						role="tab"
						aria-selected={tab === "jobs"}
						className={tab === "jobs" ? "on" : ""}
						data-testid="jobs-tab-jobs"
						onClick={() => setTab("jobs")}
					>
						作业
					</button>
					<button
						type="button"
						role="tab"
						aria-selected={tab === "runs"}
						className={tab === "runs" ? "on" : ""}
						data-testid="jobs-tab-runs"
						onClick={() => setTab("runs")}
					>
						工作流运行
					</button>
				</div>

				{tab === "jobs" ? (
					<>
						{projectId ? (
							<form
								className="job-create"
								onSubmit={(event) => {
									event.preventDefault();
									if (prompt.trim()) create.mutate();
								}}
							>
								<select
									aria-label="作业类型"
									value={kind}
									onChange={(event) => setKind(event.target.value as JobKind)}
								>
									{KINDS.map((item) => (
										<option key={item} value={item}>
											{item}
										</option>
									))}
								</select>
								<textarea
									aria-label="作业提示词"
									placeholder="提示词 / 说明"
									rows={2}
									value={prompt}
									onChange={(event) => setPrompt(event.target.value)}
								/>
								{kind === "image" ? (
									<input
										aria-label="底图素材 ID"
										placeholder="底图素材 ID（任意版本，可空）"
										value={baseAssetId}
										onChange={(event) => setBaseAssetId(event.target.value)}
									/>
								) : null}
								{kind === "video" ? (
									<>
										<input
											aria-label="视频首帧素材 ID"
											placeholder="首帧素材 ID（图片或视频，可空）"
											value={firstFrameId}
											onChange={(event) => setFirstFrameId(event.target.value)}
										/>
										<input
											aria-label="视频末帧素材 ID"
											placeholder="末帧素材 ID（图片或视频，可空）"
											value={lastFrameId}
											onChange={(event) => setLastFrameId(event.target.value)}
										/>
									</>
								) : null}
								{kind === "image" || kind === "video" ? (
									<>
										<label className="muted inline-check">
											<input
												type="checkbox"
												checked={aiRefine}
												onChange={(event) => setAiRefine(event.target.checked)}
											/>
											AI 自动优化（默认开启）
											<AiRefineRoundsSelect
												value={aiRefineRounds}
												disabled={!aiRefine}
												onChange={setAiRefineRounds}
											/>
										</label>
										{!(kind === "image" && baseAssetId.trim()) ? (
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
														onChange={(event) =>
															setIncludeStyleCard(event.target.checked)
														}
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
									disabled={!prompt.trim() || create.isPending}
								>
									{create.isPending ? "创建中…" : "创建作业"}
								</button>
							</form>
						) : null}

						<select
							className="jobs-filter"
							aria-label="任务状态"
							value={state}
							onChange={(event) => {
								setState(event.target.value as "all" | JobState);
								setSelected(null);
								setSelectedIds([]);
							}}
						>
							{STATES.map((item) => (
								<option key={item.value} value={item.value}>
									{item.label}
								</option>
							))}
						</select>

						<div className="muted job-count">{visible.length} 条</div>
						{message ? <p className="muted job-message">{message}</p> : null}

						<div className="job-groups">
							{[...groups.entries()].map(([pid, list]) => (
								<div className="job-group" key={pid}>
									<div className="job-group-head">
										{names.get(pid) ?? pid.slice(0, 8)}
										<span>
											排队 {list.filter((job) => job.state === "queued").length}{" "}
											· 运行{" "}
											{list.filter((job) => job.state === "running").length}
										</span>
									</div>
									<ul className="job-list">
										{list.map((job) => (
											<li key={job.id}>
												{job.state === "queued" || job.state === "running" ? (
													<input
														type="checkbox"
														aria-label={`选择作业 ${job.kind}`}
														checked={selectedIds.includes(job.id)}
														onChange={() => toggle(job.id)}
													/>
												) : (
													<span className="muted">·</span>
												)}
												<button
													type="button"
													className={`job-row ${active?.id === job.id ? "on" : ""}`}
													onClick={() => setSelected(job.id)}
												>
													<span className={`state ${job.state}`}>
														{job.state}
													</span>
													<span className="job-kind">{job.kind}</span>
													<span className="muted">
														{new Date(job.created_at).toLocaleTimeString()}
													</span>
												</button>
											</li>
										))}
									</ul>
								</div>
							))}
						</div>
						{visible.length === 0 ? (
							<p className="muted">没有该状态的作业。</p>
						) : null}
					</>
				) : !projectId ? (
					<p className="muted">先选一个工程。</p>
				) : workflowList.length === 0 ? (
					<p className="muted">
						这个工程还没有工作流；去「配置 → 工作流」新建。
					</p>
				) : (
					<>
						<select
							className="jobs-filter"
							aria-label="工作流"
							value={runWorkflowId ?? ""}
							onChange={(event) => {
								setRunWorkflowId(event.target.value || null);
								setSelectedRunId(null);
							}}
						>
							{workflowList.map((workflow: Workflow) => (
								<option key={workflow.id} value={workflow.id}>
									{workflow.name}
								</option>
							))}
						</select>
						<div className="job-run-toolbar">
							<span className="muted">{runRows.length} 次运行</span>
							<button
								type="button"
								className="ghost small"
								onClick={() => void refreshRuns()}
								disabled={runs.isFetching}
							>
								刷新
							</button>
						</div>
						{message ? <p className="muted job-message">{message}</p> : null}
						<ul className="job-run-list">
							{runRows.map((run) => (
								<li key={run.id}>
									<button
										type="button"
										className={`job-row ${activeRun?.id === run.id ? "on" : ""}`}
										onClick={() => setSelectedRunId(run.id)}
										title={run.id}
									>
										<span className={`state ${run.state}`}>{run.state}</span>
										<span className="muted">
											{new Date(run.created_at).toLocaleTimeString()}
										</span>
										<span className="muted">{runDuration(run)}</span>
									</button>
								</li>
							))}
						</ul>
						{!runs.isLoading && runRows.length === 0 ? (
							<p className="muted">这个工作流还没有运行记录。</p>
						) : null}
					</>
				)}
			</aside>

			<ComponentScope
				as="main"
				componentId="jobs-desk"
				label="任务台"
				configCategory="models"
				allowHide={false}
				className="content jobs-desk"
			>
				{batchBar("jobs-batch-bar")}
				{tab === "runs" ? (
					!activeRun ? (
						<div className="main empty">
							<div>
								<h1>没有选中的工作流运行</h1>
								<p className="muted">
									左侧选一个工作流和一次运行；运行记录来自配置页的手动运行与自动任务。
								</p>
							</div>
						</div>
					) : (
						<>
							<header className="desk-head">
								<div>
									<h2>{activeWorkflow?.name ?? "工作流运行"}</h2>
									<p className="muted mono">{activeRun.id}</p>
								</div>
								<div className="desk-actions">
									<span className={`state ${activeRun.state}`}>
										{activeRun.state}
									</span>
									{activeRun.state === "queued" ||
									activeRun.state === "running" ? (
										<button
											type="button"
											className="ghost danger-text"
											onClick={() => cancelRun.mutate(activeRun.id)}
											disabled={cancelRun.isPending}
										>
											取消运行
										</button>
									) : activeRun.state === "failed" ? (
										<button
											type="button"
											className="ghost"
											onClick={submitRunRetry}
											disabled={
												retryRun.isPending || retryingRunIds.has(activeRun.id)
											}
										>
											{retryingRunIds.has(activeRun.id) || retryRun.isPending
												? "重做中…"
												: "重做"}
										</button>
									) : null}
								</div>
							</header>

							<section className="panel job-timeline">
								<div>
									<span className="muted">创建</span>
									<b>{new Date(activeRun.created_at).toLocaleString()}</b>
								</div>
								<div>
									<span className="muted">开始</span>
									<b>
										{activeRun.started_at
											? new Date(activeRun.started_at).toLocaleString()
											: "—"}
									</b>
								</div>
								<div>
									<span className="muted">结束</span>
									<b>
										{activeRun.finished_at
											? new Date(activeRun.finished_at).toLocaleString()
											: "—"}
									</b>
								</div>
								<div>
									<span className="muted">耗时</span>
									<b>{runDuration(activeRun)}</b>
								</div>
							</section>

							<section className="panel">
								<div className="section-title">输入</div>
								<StructuredJobFields value={activeRun.input} />
							</section>
							<section className="panel">
								<div className="section-title">输出</div>
								<StructuredJobFields value={activeRun.output} />
								{activeRun.error ? (
									<pre className="job-json error">{activeRun.error}</pre>
								) : null}
							</section>
							{cancelRun.error instanceof Error ? (
								<p className="form-error">{cancelRun.error.message}</p>
							) : null}
							{retryRun.error instanceof Error ? (
								<p className="form-error">{retryRun.error.message}</p>
							) : null}
						</>
					)
				) : !active ? (
					<div className="main empty">
						<div>
							<h1>没有选中的任务</h1>
							<p className="muted">左侧列出所有工程的作业，点一条查看详情。</p>
						</div>
					</div>
				) : (
					<>
						<header className="desk-head">
							<div>
								<h2>{active.kind} 作业</h2>
								<p className="muted mono">{active.id}</p>
							</div>
							<div className="desk-actions">
								<span className={`state ${active.state}`}>{active.state}</span>
								{active.state === "failed" ? (
									<>
										<button
											type="button"
											className="ghost"
											onClick={() => setRetryEditing((value) => !value)}
										>
											修改
										</button>
										<button
											type="button"
											onClick={() => submitRetry(false)}
											disabled={
												retryJob.isPending || retryingJobIds.has(active.id)
											}
										>
											{retryingJobIds.has(active.id) || retryJob.isPending
												? "重做中…"
												: "重做"}
										</button>
									</>
								) : null}
								<button
									type="button"
									className="ghost"
									onClick={() => claim.mutate(active.id)}
									disabled={claim.isPending || active.state !== "queued"}
								>
									领取
								</button>
								<button
									type="button"
									className="ghost"
									onClick={() => complete.mutate(active.id)}
									disabled={complete.isPending || active.state !== "running"}
								>
									完成
								</button>
								<button
									type="button"
									className="ghost"
									onClick={() => fail.mutate(active.id)}
									disabled={fail.isPending || active.state !== "running"}
								>
									失败
								</button>
								<button
									type="button"
									className="ghost danger-text"
									onClick={() => cancel.mutate(active.id)}
									disabled={
										cancel.isPending ||
										(active.state !== "queued" && active.state !== "running")
									}
								>
									取消
								</button>
								<button
									type="button"
									className={deleteArmed ? "danger" : "ghost danger-text"}
									onClick={() => {
										if (deleteArmed) removeJob.mutate(active.id);
										else setDeleteArmed(true);
									}}
									disabled={removeJob.isPending || active.state === "running"}
									title={
										active.state === "running"
											? "运行中的作业请先取消，再删除"
											: undefined
									}
								>
									{removeJob.isPending
										? "删除中…"
										: deleteArmed
											? "确认删除"
											: "删除…"}
								</button>
							</div>
						</header>

						<JobTimeline job={active} />

						{active.state === "failed" && retryEditing ? (
							<section className="panel job-retry-panel">
								<div className="section-title">
									修改失败任务输入
									<span>原失败记录会保留</span>
								</div>
								<EditableJobFields
									fields={retryFields}
									onChange={setRetryFields}
									kind={active.kind}
								/>
								<div className="config-actions">
									<button
										type="button"
										className="primary"
										onClick={() => submitRetry(true)}
										disabled={
											retryJob.isPending || retryingJobIds.has(active.id)
										}
									>
										{retryingJobIds.has(active.id) || retryJob.isPending
											? "重做中…"
											: "按修改内容重做"}
									</button>
									<button
										type="button"
										className="ghost"
											onClick={() =>
												setRetryFields(
													retryJobFields(active.kind, active.input),
												)
											}
									>
										恢复原输入
									</button>
									<button
										type="button"
										className="ghost"
										onClick={() => setRetryEditing(false)}
									>
										取消
									</button>
								</div>
							</section>
						) : null}

						<section className="panel">
							<div className="section-title">输入</div>
							<StructuredJobFields value={active.input} />
						</section>
						{executionParameters(active.output) ? (
							<section className="panel" data-testid="job-execution-params">
								<div className="section-title">完整执行参数</div>
								<StructuredJobFields
									value={executionParameters(active.output)}
								/>
							</section>
						) : null}
						<section className="panel">
							<div className="section-title">完整输出结果</div>
							{hasOutput(active.output) ? (
								<StructuredJobFields value={active.output} />
							) : (
								<p className="muted">还没有输出。</p>
							)}
							{active.error ? (
								<pre className="job-json error">{active.error}</pre>
							) : null}
						</section>
						{cancel.error instanceof Error ? (
							<p className="form-error">{cancel.error.message}</p>
						) : null}
						{removeJob.error instanceof Error ? (
							<p className="form-error">{removeJob.error.message}</p>
						) : null}
						{retryJob.error instanceof Error ? (
							<p className="form-error">{retryJob.error.message}</p>
						) : null}
					</>
				)}
			</ComponentScope>
		</>
	);
}

function JobTimeline({ job }: { job: Job }) {
	const rows: { label: string; value: string }[] = [
		{ label: "创建", value: new Date(job.created_at).toLocaleString() },
		{
			label: "开始",
			value: job.started_at ? new Date(job.started_at).toLocaleString() : "—",
		},
		{
			label: "结束",
			value: job.finished_at ? new Date(job.finished_at).toLocaleString() : "—",
		},
		{ label: "尝试", value: String(job.attempt) },
	];
	return (
		<section className="panel job-timeline">
			{rows.map((row) => (
				<div key={row.label}>
					<span className="muted">{row.label}</span>
					<b>{row.value}</b>
				</div>
			))}
		</section>
	);
}
