import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useMemo, useState } from 'react';

import { jobsApi } from '../../shared/api/jobs';
import { projectsApi } from '../../shared/api/projects';
import type { Job, JobState } from '../../shared/api/types';

const STATES: Array<{ value: 'all' | JobState; label: string }> = [
  { value: 'all', label: '全部状态' },
  { value: 'queued', label: '排队中' },
  { value: 'running', label: '运行中' },
  { value: 'succeeded', label: '已完成' },
  { value: 'failed', label: '失败' },
  { value: 'cancelled', label: '已取消' },
];

export function JobsQueuePanel() {
  const queryClient = useQueryClient();
  const [stateFilter, setStateFilter] = useState<'all' | JobState>('all');
  const [selected, setSelected] = useState<string[]>([]);

  const jobs = useQuery({
    queryKey: ['jobs', 'all'],
    queryFn: () => jobsApi.list(undefined, 100),
    refetchInterval: (query) => {
      const rows = query.state.data?.data;
      return rows?.some(
        (job) => job.state === 'queued' || job.state === 'running',
      )
        ? 3000
        : false;
    },
  });
  const projects = useQuery({
    queryKey: ['projects'],
    queryFn: () => projectsApi.list(100),
  });

  const names = useMemo(() => {
    const map = new Map<string, string>();
    for (const project of projects.data?.data ?? []) {
      map.set(project.id, project.name);
    }
    return map;
  }, [projects.data]);

  const rows = jobs.data?.data ?? [];
  const visible = rows.filter(
    (job) => stateFilter === 'all' || job.state === stateFilter,
  );
  const cancellable = visible.filter(
    (job) => job.state === 'queued' || job.state === 'running',
  );

  const cancel = useMutation({
    mutationFn: () => jobsApi.cancelMany(selected),
    onSuccess: () => {
      setSelected([]);
      void queryClient.invalidateQueries({ queryKey: ['jobs'] });
    },
  });

  const toggle = (id: string) => {
    setSelected((current) =>
      current.includes(id)
        ? current.filter((item) => item !== id)
        : [...current, id],
    );
  };

  const groups = new Map<string, Job[]>();
  for (const job of visible) {
    const list = groups.get(job.project_id) ?? [];
    list.push(job);
    groups.set(job.project_id, list);
  }

  const report = cancel.data?.data;

  return (
    <main className="main">
      <section className="panel">
        <header className="panel-head">
          <div>
            <h2>任务队列</h2>
            <p className="muted">
              跨工程查看作业，按工程分组；可多选取消排队中/运行中的作业。
            </p>
          </div>
          <span className="muted">{rows.length} 条</span>
        </header>

        <div className="config-actions">
          <select
            aria-label="任务状态"
            value={stateFilter}
            onChange={(event) => {
              setStateFilter(event.target.value as 'all' | JobState);
              setSelected([]);
            }}
          >
            {STATES.map((state) => (
              <option key={state.value} value={state.value}>
                {state.label}
              </option>
            ))}
          </select>
          <button
            className="ghost"
            onClick={() =>
              setSelected(cancellable.map((job) => job.id))
            }
            disabled={cancellable.length === 0}
          >
            全选可取消
          </button>
          <button
            className="ghost"
            onClick={() => setSelected([])}
            disabled={selected.length === 0}
          >
            清空
          </button>
          <button
            className="danger-text"
            onClick={() => cancel.mutate()}
            disabled={selected.length === 0 || cancel.isPending}
          >
            {cancel.isPending ? '取消中…' : `取消选中（${selected.length}）`}
          </button>
          {report ? (
            <span className="muted">
              已取消 {report.ok_count} · 失败 {report.failed_count}
            </span>
          ) : null}
        </div>

        {cancel.error instanceof Error ? (
          <p className="form-error">{cancel.error.message}</p>
        ) : null}
        {jobs.isLoading ? <p className="muted">加载中…</p> : null}
        {!jobs.isLoading && visible.length === 0 ? (
          <p className="muted">没有该状态的作业</p>
        ) : null}

        {[...groups.entries()].map(([projectId, list]) => {
          const count = (state: JobState) =>
            list.filter((job) => job.state === state).length;
          return (
            <div key={projectId} className="timeline-track">
              <div className="section-subtitle">
                {names.get(projectId) ?? projectId}
                <span>{list.length}</span>
              </div>
              <p className="muted job-group-counts">
                排队 {count('queued')} · 运行 {count('running')} · 完成{' '}
                {count('succeeded')} · 失败 {count('failed')} · 取消{' '}
                {count('cancelled')}
              </p>
              <ul className="job-list">
                {list.map((job) => {
                  const canCancel =
                    job.state === 'queued' || job.state === 'running';
                  return (
                    <li key={job.id}>
                      {canCancel ? (
                        <input
                          type="checkbox"
                          aria-label={`选择作业 ${job.id}`}
                          checked={selected.includes(job.id)}
                          onChange={() => toggle(job.id)}
                        />
                      ) : (
                        <span className="muted">·</span>
                      )}
                      <span className={`state ${job.state}`}>{job.state}</span>
                      <span className="job-kind">{job.kind}</span>
                      <span className="job-input">{summarize(job.input)}</span>
                      <span className="job-time">
                        {new Date(job.created_at).toLocaleString()}
                      </span>
                      {job.error ? (
                        <span className="form-error">{job.error}</span>
                      ) : null}
                    </li>
                  );
                })}
              </ul>
            </div>
          );
        })}
      </section>
    </main>
  );
}

function summarize(value: unknown): string {
  if (value && typeof value === 'object' && 'prompt' in value) {
    const prompt = (value as { prompt?: unknown }).prompt;
    if (typeof prompt === 'string' && prompt.trim()) return prompt;
  }
  return JSON.stringify(value);
}
