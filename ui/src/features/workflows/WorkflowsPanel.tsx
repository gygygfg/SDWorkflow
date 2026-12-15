import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useMemo, useState } from 'react';

import { ApiError } from '../../shared/api/client';
import { workflowsApi } from '../../shared/api/workflows';
import { WorkflowInputEditor } from './WorkflowInputEditor';
import type { JobKind, Workflow, WorkflowRun } from '../../shared/api/types';

const DEFAULT_DOC = {
  nodes: [{ id: 'n1', kind: 'text', prompt: '写一段关于 {{input.topic}} 的分镜描述' }],
};

const KINDS: JobKind[] = ['text', 'image', 'video', 'audio', 'asr', 'vision'];

type DocNode = {
  id?: string;
  kind?: string;
  prompt?: string;
  depends_on?: string[];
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
    return value && typeof value === 'object' && !Array.isArray(value)
      ? (value as DocShape)
      : null;
  } catch {
    return null;
  }
}

function nodeId(node: DocNode): string {
  return typeof node.id === 'string' && node.id.trim() ? node.id : '';
}

/** 工作流：常用节点用表单编辑；条件/矩阵/讨论等复杂结构才展开高级 JSON。 */
export function WorkflowsPanel({ projectId }: { projectId: string | null }) {
  const queryClient = useQueryClient();
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [name, setName] = useState('');
  const [doc, setDoc] = useState(pretty(DEFAULT_DOC));
  const [input, setInput] = useState('{}');
  const [message, setMessage] = useState<string | null>(null);
  const [expandedRun, setExpandedRun] = useState<string | null>(null);

  const list = useQuery({
    queryKey: ['workflows', projectId],
    enabled: !!projectId,
    queryFn: () => workflowsApi.list(projectId!, 50),
  });

  useEffect(() => {
    const rows = list.data?.data ?? [];
    if (!selectedId && rows.length > 0) setSelectedId(rows[0].id);
  }, [list.data, selectedId]);

  const selected = (list.data?.data ?? []).find((item) => item.id === selectedId) ?? null;

  useEffect(() => {
    if (!selected) return;
    setName(selected.name);
    setDoc(pretty(selected.doc));
  }, [selected?.id, selected?.revision]);

  const runs = useQuery({
    queryKey: ['workflow-runs', selectedId],
    enabled: !!selectedId,
    queryFn: () => workflowsApi.listRuns(selectedId!, 20),
    refetchInterval: (query) => {
      const rows = query.state.data?.data;
      return rows?.some((run) => run.state === 'queued' || run.state === 'running')
        ? 1500
        : false;
    },
  });

  const parsedDoc = useMemo(() => parseDoc(doc), [doc]);
  const nodes = useMemo(
    () => (Array.isArray(parsedDoc?.nodes) ? parsedDoc.nodes : []),
    [parsedDoc],
  );

  const updateDoc = (next: DocShape) => setDoc(pretty(next));

  const addNode = () => {
    const base = parsedDoc ?? { nodes: [] };
    const existing = new Set(nodes.map(nodeId).filter(Boolean));
    let index = nodes.length + 1;
    while (existing.has(`n${index}`)) index += 1;
    updateDoc({
      ...base,
      nodes: [...nodes, { id: `n${index}`, kind: 'text', prompt: '' }],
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

  const create = useMutation({
    mutationFn: () => {
      if (!projectId) throw new Error('先选择一个工程');
      return workflowsApi.create(projectId, {
        name: name.trim() || '未命名工作流',
        doc: JSON.parse(doc),
      });
    },
    onSuccess: (result) => {
      setSelectedId(result.data.id);
      setMessage('已创建工作流');
      void queryClient.invalidateQueries({ queryKey: ['workflows', projectId] });
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '创建失败'),
  });

  const save = useMutation({
    mutationFn: () => {
      if (!selected) throw new Error('没有选中的工作流');
      return workflowsApi.update(selected.id, {
        expected_revision: selected.revision,
        name: name.trim() || selected.name,
        doc: JSON.parse(doc),
      });
    },
    onSuccess: () => {
      setMessage('已保存');
      void queryClient.invalidateQueries({ queryKey: ['workflows', projectId] });
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '保存失败'),
  });

  const remove = useMutation({
    mutationFn: (id: string) => workflowsApi.remove(id),
    onSuccess: () => {
      setSelectedId(null);
      setMessage('已删除');
      void queryClient.invalidateQueries({ queryKey: ['workflows', projectId] });
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '删除失败'),
  });

  const run = useMutation({
    mutationFn: () => {
      if (!selected) throw new Error('没有选中的工作流');
      return workflowsApi.startRun(selected.id, JSON.parse(input));
    },
    onSuccess: (result) => {
      setExpandedRun(result.data.id);
      setMessage('已排队运行');
      void queryClient.invalidateQueries({ queryKey: ['workflow-runs', selected?.id ?? null] });
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '运行失败'),
  });

  const refreshRuns = runs.refetch;
  const cancelRun = useMutation({
    mutationFn: (id: string) => workflowsApi.cancelRun(id),
    onSuccess: () => {
      setMessage('已请求取消');
      void queryClient.invalidateQueries({ queryKey: ['workflow-runs', selected?.id ?? null] });
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '取消失败'),
  });

  const importFlow = useMutation({
    mutationFn: (body: unknown) => {
      if (!projectId) throw new Error('先选择一个工程');
      return workflowsApi.importBundle(projectId, body);
    },
    onSuccess: (result) => {
      const { imported, skipped } = result.data;
      if (imported.length > 0) setSelectedId(imported[0].id);
      const skipText = skipped.length
        ? `：${skipped.map((item) => `${item.name}（${item.error}）`).join('；')}`
        : '';
      setMessage(`导入 ${imported.length} 个，跳过 ${skipped.length} 个${skipText}`);
      void queryClient.invalidateQueries({ queryKey: ['workflows', projectId] });
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '导入失败'),
  });

  const retryRun = useMutation({
    mutationFn: (id: string) => workflowsApi.retryRun(id),
    onSuccess: (result) => {
      setExpandedRun(result.data.id);
      setMessage('已重新排队');
      void queryClient.invalidateQueries({ queryKey: ['workflow-runs', selected?.id ?? null] });
    },
    onError: (error) => setMessage(error instanceof Error ? error.message : '重试失败'),
  });

  const error =
    create.error ??
    save.error ??
    run.error ??
    remove.error ??
    cancelRun.error ??
    retryRun.error ??
    importFlow.error;
  const actionError = error instanceof ApiError ? error.message : null;
  const rows = list.data?.data ?? [];

  return (
    <main className="main workflows-panel">
      <header className="project-header">
        <div>
          <h1>工作流</h1>
          <p className="muted">常用节点用表单添加；条件、矩阵、讨论等复杂结构再展开高级 JSON。</p>
        </div>
        {selected ? <span className="badge active">revision {selected.revision}</span> : null}
      </header>

      <section className="panel">
        <div className="section-title">
          工作流列表
          <span>{rows.length}</span>
        </div>
        <ul className="diagnostics-list">
          {rows.map((workflow: Workflow) => (
            <li key={workflow.id}>
              <button
                className={workflow.id === selectedId ? 'nav-button active' : 'nav-button'}
                onClick={() => setSelectedId(workflow.id)}
              >
                {workflow.name}
              </button>
              <span className="muted">{(workflow.doc.nodes ?? []).length} 个节点</span>
              <span className="muted">
                {new Date(workflow.updated_at).toLocaleString()}
              </span>
            </li>
          ))}
        </ul>
        {rows.length === 0 ? <p className="muted">还没有工作流。</p> : null}
        <div className="config-actions">
          <input
            aria-label="工作流名称"
            value={name}
            placeholder="新工作流名称"
            onChange={(event) => setName(event.target.value)}
          />
          <button className="ghost" onClick={() => create.mutate()} disabled={!projectId || create.isPending}>
            {create.isPending ? '创建中…' : '新建工作流'}
          </button>
          <label className="upload-button">
            导入 .sdwflow.json
            <input
              aria-label="导入工作流"
              type="file"
              accept=".json,application/json"
              onChange={async (event) => {
                const file = event.target.files?.[0];
                event.target.value = '';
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
          {!projectId ? <span className="muted">先在左侧选择一个工程</span> : null}
        </div>
      </section>

      <section className="panel">
        <div className="section-title">
          节点
          <span>{nodes.length}</span>
        </div>
        <label className="config-editor">
          名称
          <input value={name} onChange={(event) => setName(event.target.value)} />
        </label>

        {!parsedDoc ? (
          <p className="form-error">DAG JSON 解析失败；展开下面的「高级：DAG JSON」修正。</p>
        ) : (
          <div className="workflow-nodes">
            {nodes.length === 0 ? <p className="muted">还没有节点。</p> : null}
            {nodes.map((node, index) => {
              const id = nodeId(node);
              return (
                <div className="workflow-node" key={`${id || 'node'}-${index}`}>
                  <div className="workflow-node-head">
                    <code>{id || `#${index + 1}`}</code>
                    <select
                      aria-label={`节点 ${index + 1} 类型`}
                      value={String(node.kind ?? 'text')}
                      onChange={(event) => patchNode(index, { kind: event.target.value })}
                    >
                      {KINDS.map((kind) => (
                        <option key={kind} value={kind}>
                          {kind}
                        </option>
                      ))}
                    </select>
                    <button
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
                    value={String(node.prompt ?? '')}
                    placeholder="提示词，可用 {{input.key}} / {{节点id.text}}"
                    onChange={(event) => patchNode(index, { prompt: event.target.value })}
                  />
                  {nodes.some((other, otherIndex) => otherIndex !== index && nodeId(other)) ? (
                    <div className="workflow-deps">
                      <span>依赖</span>
                      {nodes.map((other, otherIndex) => {
                        const otherId = nodeId(other);
                        if (otherIndex === index || !otherId) return null;
                        const deps = Array.isArray(node.depends_on)
                          ? node.depends_on.map(String)
                          : [];
                        return (
                          <label key={otherId}>
                            <input
                              type="checkbox"
                              aria-label={`节点 ${index + 1} 依赖 ${otherId}`}
                              checked={deps.includes(otherId)}
                              onChange={() => toggleDepends(index, otherId)}
                            />
                            {otherId}
                          </label>
                        );
                      })}
                    </div>
                  ) : null}
                </div>
              );
            })}
          </div>
        )}

        <div className="config-actions">
          <button className="ghost" onClick={addNode} disabled={!parsedDoc}>
            ＋ 添加节点
          </button>
          <button onClick={() => save.mutate()} disabled={!selected || save.isPending}>
            {save.isPending ? '保存中…' : '保存'}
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
            className="ghost danger-text"
            onClick={() => selected && remove.mutate(selected.id)}
            disabled={!selected || remove.isPending}
          >
            删除工作流
          </button>
          <span className="muted">节点 id 只能包含字母数字/下划线/短横线</span>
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

        {actionError ? <p className="form-error">{actionError}</p> : null}
        {message ? <p className="muted">{message}</p> : null}
      </section>

      <section className="panel">
        <div className="section-title">运行</div>
        <WorkflowInputEditor value={input} onChange={setInput} />

        <div className="config-actions">
          <button onClick={() => run.mutate()} disabled={!selected || run.isPending}>
            {run.isPending ? '提交中…' : '运行工作流'}
          </button>
          <button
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
              <span className={`badge ${item.state === 'succeeded' ? 'active' : ''}`}>
                {item.state}
              </span>
              <span className="muted">{new Date(item.created_at).toLocaleString()}</span>
              <button
                className="ghost small"
                onClick={() =>
                  setExpandedRun(expandedRun === item.id ? null : item.id)
                }
              >
                {expandedRun === item.id ? '收起' : '查看输出'}
              </button>
              {item.state === 'queued' || item.state === 'running' ? (
                <button
                  className="ghost small danger-text"
                  onClick={() => cancelRun.mutate(item.id)}
                  disabled={cancelRun.isPending}
                >
                  取消
                </button>
              ) : null}
              {item.state === 'failed' || item.state === 'cancelled' ? (
                <button
                  className="ghost small"
                  onClick={() => retryRun.mutate(item.id)}
                  disabled={retryRun.isPending}
                >
                  重试
                </button>
              ) : null}
              {item.error ? <span className="form-error">{item.error}</span> : null}
              {expandedRun === item.id ? (
                <pre className="workflow-output">{pretty(item.output)}</pre>
              ) : null}
            </li>
          ))}
        </ul>
        {runs.data && runs.data.data.length === 0 ? (
          <p className="muted">还没有运行记录。</p>
        ) : null}
      </section>
    </main>
  );
}
