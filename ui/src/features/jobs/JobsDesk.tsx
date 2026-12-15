import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useMemo, useState } from 'react';

import { jobsApi } from '../../shared/api/jobs';
import { projectsApi } from '../../shared/api/projects';
import { workflowsApi } from '../../shared/api/workflows';
import type {
  Job,
  JobKind,
  JobState,
  Workflow,
  WorkflowRun,
} from '../../shared/api/types';

type Props = {
  projectId: string | null;
};

const STATES: { value: 'all' | JobState; label: string }[] = [
  { value: 'all', label: '全部' },
  { value: 'queued', label: '排队' },
  { value: 'running', label: '运行' },
  { value: 'succeeded', label: '完成' },
  { value: 'failed', label: '失败' },
  { value: 'cancelled', label: '取消' },
];

const KINDS: JobKind[] = ['text', 'image', 'video', 'audio', 'asr', 'vision'];

function pretty(value: unknown): string {
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

function runDuration(run: WorkflowRun): string {
  if (!run.started_at || !run.finished_at) return '—';
  const ms = Math.max(0, run.finished_at - run.started_at);
  return ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(1)} s`;
}

/** 任务：左作业/工作流运行列表 + 新建，右详情与操作。 */
export function JobsDesk({ projectId }: Props) {
  const queryClient = useQueryClient();
  const [tab, setTab] = useState<'jobs' | 'runs'>('jobs');
  const [state, setState] = useState<'all' | JobState>('all');
  const [selected, setSelected] = useState<string | null>(null);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [kind, setKind] = useState<JobKind>('text');
  const [prompt, setPrompt] = useState('');
  const [message, setMessage] = useState<string | null>(null);
  const [runWorkflowId, setRunWorkflowId] = useState<string | null>(null);
  const [selectedRunId, setSelectedRunId] = useState<string | null>(null);

  const jobs = useQuery({
    queryKey: ['jobs', 'desk', projectId],
    queryFn: () => jobsApi.list(undefined, 100),
    refetchInterval: (query) => {
      const rows = query.state.data?.data;
      return rows?.some((job) => job.state === 'queued' || job.state === 'running')
        ? 3000
        : false;
    },
  });
  const projects = useQuery({
    queryKey: ['projects'],
    queryFn: () => projectsApi.list(100),
  });

  const workflows = useQuery({
    queryKey: ['workflows', projectId],
    enabled: !!projectId && tab === 'runs',
    queryFn: () => workflowsApi.list(projectId!, 50),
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
    queryKey: ['workflow-runs', runWorkflowId],
    enabled: !!runWorkflowId && tab === 'runs',
    queryFn: () => workflowsApi.listRuns(runWorkflowId!, 50),
    refetchInterval: (query) => {
      const rows = query.state.data?.data;
      return rows?.some((run) => run.state === 'queued' || run.state === 'running')
        ? 1500
        : false;
    },
  });

  const names = useMemo(() => {
    const map = new Map<string, string>();
    for (const item of projects.data?.data ?? []) map.set(item.id, item.name);
    return map;
  }, [projects.data]);

  const rows = jobs.data?.data ?? [];
  const visible = rows.filter((job) => state === 'all' || job.state === state);
  const active = visible.find((job) => job.id === selected) ?? visible[0] ?? null;

  const runRows = runs.data?.data ?? [];
  const activeRun =
    runRows.find((run) => run.id === selectedRunId) ?? runRows[0] ?? null;
  const activeWorkflow = workflowList.find((item) => item.id === runWorkflowId) ?? null;

  const groups = new Map<string, Job[]>();
  for (const job of visible) {
    const list = groups.get(job.project_id) ?? [];
    list.push(job);
    groups.set(job.project_id, list);
  }

  const refresh = () =>
    queryClient.invalidateQueries({ queryKey: ['jobs', 'desk', projectId] });

  const create = useMutation({
    mutationFn: () =>
      jobsApi.create({
        project_id: projectId!,
        kind,
        input: kind === 'text' ? { prompt } : { prompt, description: prompt },
      }),
    onSuccess: (result) => {
      setPrompt('');
      setSelected(result.data.id);
      setMessage('作业已创建');
      void refresh();
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '创建失败'),
  });

  const batchCancel = useMutation({
    mutationFn: () => jobsApi.cancelMany(selectedIds),
    onSuccess: (result) => {
      setMessage(`已取消 ${result.data.ok_count} · 失败 ${result.data.failed_count}`);
      setSelectedIds([]);
      void refresh();
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '取消失败'),
  });

  const cancel = useMutation({
    mutationFn: (id: string) => jobsApi.cancel(id),
    onSuccess: () => void refresh(),
  });
  const claim = useMutation({
    mutationFn: (id: string) => jobsApi.claim(id),
    onSuccess: () => void refresh(),
  });
  const complete = useMutation({
    mutationFn: (id: string) => jobsApi.complete(id, { text: 'E2E 完成' }),
    onSuccess: () => void refresh(),
  });
  const fail = useMutation({
    mutationFn: (id: string) => jobsApi.fail(id, 'E2E 失败'),
    onSuccess: () => void refresh(),
  });

  const refreshRuns = () =>
    queryClient.invalidateQueries({ queryKey: ['workflow-runs', runWorkflowId] });
  const cancelRun = useMutation({
    mutationFn: (id: string) => workflowsApi.cancelRun(id),
    onSuccess: () => {
      setMessage('已请求取消工作流运行');
      void refreshRuns();
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '取消失败'),
  });
  const retryRun = useMutation({
    mutationFn: (id: string) => workflowsApi.retryRun(id),
    onSuccess: (result) => {
      setSelectedRunId(result.data.id);
      setMessage('已重新排队');
      void refreshRuns();
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '重试失败'),
  });

  const toggle = (id: string) =>
    setSelectedIds((current) =>
      current.includes(id) ? current.filter((item) => item !== id) : [...current, id],
    );

  return (
    <>
      <aside className="sidebar jobs-sidebar">
        <div className="section-title">
          任务
          <span>{tab === 'jobs' ? rows.length : runRows.length}</span>
        </div>

        <div className="job-tabs" role="tablist" aria-label="任务视图">
          <button
            role="tab"
            aria-selected={tab === 'jobs'}
            className={tab === 'jobs' ? 'on' : ''}
            data-testid="jobs-tab-jobs"
            onClick={() => setTab('jobs')}
          >
            作业
          </button>
          <button
            role="tab"
            aria-selected={tab === 'runs'}
            className={tab === 'runs' ? 'on' : ''}
            data-testid="jobs-tab-runs"
            onClick={() => setTab('runs')}
          >
            工作流运行
          </button>
        </div>

        {tab === 'jobs' ? (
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
                <button type="submit" disabled={!prompt.trim() || create.isPending}>
                  {create.isPending ? '创建中…' : '创建作业'}
                </button>
              </form>
            ) : null}

            <select
              className="jobs-filter"
              aria-label="任务状态"
              value={state}
              onChange={(event) => {
                setState(event.target.value as 'all' | JobState);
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

            {selectedIds.length > 0 ? (
              <button
                className="ghost small jobs-batch"
                onClick={() => batchCancel.mutate()}
                disabled={batchCancel.isPending}
              >
                取消选中（{selectedIds.length}）
              </button>
            ) : null}
            <div className="muted job-count">{visible.length} 条</div>
            {message ? <p className="muted job-message">{message}</p> : null}

            <div className="job-groups">
              {[...groups.entries()].map(([pid, list]) => (
                <div className="job-group" key={pid}>
                  <div className="job-group-head">
                    {names.get(pid) ?? pid.slice(0, 8)}
                    <span>
                      排队 {list.filter((job) => job.state === 'queued').length} · 运行{' '}
                      {list.filter((job) => job.state === 'running').length}
                    </span>
                  </div>
                  <ul className="job-list">
                    {list.map((job) => (
                      <li key={job.id}>
                        <input
                          type="checkbox"
                          aria-label={`选择作业 ${job.kind}`}
                          checked={selectedIds.includes(job.id)}
                          onChange={() => toggle(job.id)}
                        />
                        <button
                          className={`job-row ${active?.id === job.id ? 'on' : ''}`}
                          onClick={() => setSelected(job.id)}
                        >
                          <span className={`state ${job.state}`}>{job.state}</span>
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
            {visible.length === 0 ? <p className="muted">没有该状态的作业。</p> : null}
          </>
        ) : !projectId ? (
          <p className="muted">先选一个工程。</p>
        ) : workflowList.length === 0 ? (
          <p className="muted">这个工程还没有工作流；去「配置 → 工作流」新建。</p>
        ) : (
          <>
            <select
              className="jobs-filter"
              aria-label="工作流"
              value={runWorkflowId ?? ''}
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
                    className={`job-row ${activeRun?.id === run.id ? 'on' : ''}`}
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

      <main className="content jobs-desk">
        {tab === 'runs' ? (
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
                  <h2>{activeWorkflow?.name ?? '工作流运行'}</h2>
                  <p className="muted mono">{activeRun.id}</p>
                </div>
                <div className="desk-actions">
                  <span className={`state ${activeRun.state}`}>{activeRun.state}</span>
                  {activeRun.state === 'queued' || activeRun.state === 'running' ? (
                    <button
                      className="ghost danger-text"
                      onClick={() => cancelRun.mutate(activeRun.id)}
                      disabled={cancelRun.isPending}
                    >
                      取消运行
                    </button>
                  ) : (
                    <button
                      className="ghost"
                      onClick={() => retryRun.mutate(activeRun.id)}
                      disabled={retryRun.isPending}
                    >
                      重新排队
                    </button>
                  )}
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
                      : '—'}
                  </b>
                </div>
                <div>
                  <span className="muted">结束</span>
                  <b>
                    {activeRun.finished_at
                      ? new Date(activeRun.finished_at).toLocaleString()
                      : '—'}
                  </b>
                </div>
                <div>
                  <span className="muted">耗时</span>
                  <b>{runDuration(activeRun)}</b>
                </div>
              </section>

              <section className="panel">
                <div className="section-title">输入</div>
                <pre className="job-json">{pretty(activeRun.input)}</pre>
              </section>
              <section className="panel">
                <div className="section-title">输出</div>
                <pre className="job-json">{pretty(activeRun.output)}</pre>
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
                <button
                  className="ghost"
                  onClick={() => claim.mutate(active.id)}
                  disabled={claim.isPending || active.state !== 'queued'}
                >
                  领取
                </button>
                <button
                  className="ghost"
                  onClick={() => complete.mutate(active.id)}
                  disabled={complete.isPending || active.state !== 'running'}
                >
                  完成
                </button>
                <button
                  className="ghost"
                  onClick={() => fail.mutate(active.id)}
                  disabled={fail.isPending || active.state !== 'running'}
                >
                  失败
                </button>
                <button
                  className="ghost danger-text"
                  onClick={() => cancel.mutate(active.id)}
                  disabled={
                    cancel.isPending ||
                    (active.state !== 'queued' && active.state !== 'running')
                  }
                >
                  取消
                </button>
              </div>
            </header>

            <JobTimeline job={active} />

            <section className="panel">
              <div className="section-title">输入</div>
              <pre className="job-json">{pretty(active.input)}</pre>
            </section>
            <section className="panel">
              <div className="section-title">输出</div>
              {active.output ? (
                <pre className="job-json">{pretty(active.output)}</pre>
              ) : (
                <p className="muted">还没有输出。</p>
              )}
              {active.error ? <pre className="job-json error">{active.error}</pre> : null}
            </section>
            {cancel.error instanceof Error ? (
              <p className="form-error">{cancel.error.message}</p>
            ) : null}
          </>
        )}
      </main>
    </>
  );
}

function JobTimeline({ job }: { job: Job }) {
  const rows: { label: string; value: string }[] = [
    { label: '创建', value: new Date(job.created_at).toLocaleString() },
    {
      label: '开始',
      value: job.started_at ? new Date(job.started_at).toLocaleString() : '—',
    },
    {
      label: '结束',
      value: job.finished_at ? new Date(job.finished_at).toLocaleString() : '—',
    },
    { label: '尝试', value: String(job.attempt) },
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
