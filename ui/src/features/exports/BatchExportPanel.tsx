import { useMutation, useQuery } from '@tanstack/react-query';
import { useMemo } from 'react';

import { projectsApi } from '../../shared/api/projects';
import { exportsApi } from '../../shared/api/exports';

type Props = {
  projectId?: string | null;
  /** 批次选择放在左栏，这里只负责导出与结果。 */
  selected: string[];
  onSelectedChange: (ids: string[]) => void;
};

export function BatchExportPanel({ selected, onSelectedChange }: Props) {
  const projects = useQuery({
    queryKey: ['projects'],
    queryFn: () => projectsApi.list(100),
  });

  const batch = useMutation({
    mutationFn: () => exportsApi.batch(selected),
  });

  const names = useMemo(() => {
    const map = new Map<string, string>();
    for (const project of projects.data?.data ?? []) {
      map.set(project.id, project.name);
    }
    return map;
  }, [projects.data]);

  const report = batch.data?.data;
  const all = (projects.data?.data ?? []).map((project) => project.id);

  return (
    <main className="main">
      <section className="panel">
        <header className="panel-head">
          <div>
            <h2>批次导出</h2>
            <p className="muted">
              一次最多 20 个工程，按顺序逐个导出；单个失败不影响其它工程。
            </p>
          </div>
          <span className="muted">已选 {selected.length}</span>
        </header>

        <div className="pack-actions">
          <button className="ghost" type="button" onClick={() => onSelectedChange(all)}>
            全选
          </button>
          <button
            className="ghost"
            type="button"
            onClick={() => onSelectedChange([])}
          >
            清空
          </button>
          <button
            type="button"
            disabled={selected.length === 0 || batch.isPending}
            onClick={() => batch.mutate()}
          >
            {batch.isPending ? '导出中…' : '导出选中'}
          </button>
          {report ? (
            <span className="muted">
              成功 {report.ok_count} · 失败 {report.failed_count}
            </span>
          ) : null}
        </div>

        {batch.error instanceof Error ? (
          <p className="form-error">{batch.error.message}</p>
        ) : null}

        {selected.length === 0 ? (
          <p className="muted">在左侧勾选要导出的工程。</p>
        ) : null}

        {report ? (
          <ul className="pack-list">
            {report.items.map((item) => (
              <li key={item.project_id}>
                <span className="muted">
                  {names.get(item.project_id) ?? item.project_id}
                </span>
                {item.ok && item.export ? (
                  <a
                    className="pack-link"
                    href={exportsApi.fileUrl(item.export.id)}
                    download={`${item.export.id}.mp4`}
                  >
                    下载 .mp4
                  </a>
                ) : (
                  <span className="form-error">{item.error ?? '导出失败'}</span>
                )}
              </li>
            ))}
          </ul>
        ) : null}
      </section>
    </main>
  );
}
