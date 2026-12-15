import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useState } from 'react';

import { sourcesApi } from '../../shared/api/sources';
import type {
  SourceSearchHit,
  SourceSearchSite,
  SourceSite,
} from '../../shared/api/types';

const KINDS = [
  { value: '', label: '全部类型' },
  { value: 'image', label: '图片' },
  { value: 'video', label: '视频' },
  { value: 'audio', label: '音频' },
];

export function SourcesPanel({
  projectId,
  site,
}: {
  projectId: string | null;
  /** 左栏选中的站点；不传就是全部站点。 */
  site?: string;
}) {
  const queryClient = useQueryClient();
  const sources = useQuery({
    queryKey: ['sources'],
    queryFn: sourcesApi.list,
  });
  const data = sources.data?.data;
  const sites = data?.sites ?? [];

  const [q, setQ] = useState('');
  const [kind, setKind] = useState('');
  const search = useMutation({
    mutationFn: () =>
      sourcesApi.search({
        q: q.trim(),
        kind: kind || undefined,
        site,
        limit: 24,
      }),
  });
  const results = search.data?.data;
  const importSource = useMutation({
    mutationFn: (hit: SourceSearchHit) => {
      if (!projectId) {
        throw new Error('先在左侧选择一个工程');
      }
      return sourcesApi.importSource(projectId, hit);
    },
    onSuccess: () => {
      if (projectId) {
        void queryClient.invalidateQueries({ queryKey: ['assets', projectId] });
      }
    },
  });

  return (
    <main className="main sources-panel">
      <section className="panel">
        <header className="panel-head">
          <div>
            <h2>素材来源</h2>
            <p className="muted">
              配置驱动的站点目录；搜索已接 Openverse / Wikimedia，Pexels / Pixabay
              填 key 后可用。
            </p>
          </div>
          {data ? (
            <span className="muted">
              {sites.length} 个站点 · 已实测排名 {data.ranked_count} · 未实测{' '}
              {data.unverified_count}
            </span>
          ) : null}
        </header>

        <form
          className="source-search"
          onSubmit={(event) => {
            event.preventDefault();
            search.mutate();
          }}
        >
          <input
            value={q}
            onChange={(event) => setQ(event.target.value)}
            placeholder="英文关键词，例如 sunset beach"
          />
          <select value={kind} onChange={(event) => setKind(event.target.value)}>
            {KINDS.map((item) => (
              <option key={item.value} value={item.value}>
                {item.label}
              </option>
            ))}
          </select>
          <button type="submit" disabled={!q.trim() || search.isPending}>
            {search.isPending ? '搜索中…' : '搜索'}
          </button>
        </form>

        {search.error instanceof Error ? (
          <p className="form-error">{search.error.message}</p>
        ) : null}
        {importSource.error instanceof Error ? (
          <p className="form-error">{importSource.error.message}</p>
        ) : null}
        {importSource.isSuccess ? (
          <p className="muted">
            已导入：{importSource.data.data.asset.rel_path}
          </p>
        ) : null}
        {!projectId ? (
          <p className="muted">先在左侧选择一个工程，搜索结果才能导入素材库。</p>
        ) : null}

        {results ? (
          <>
            <div className="source-status-list">
              {results.sites.map((site) => (
                <span
                  key={site.site}
                  className={`source-status ${statusClass(site)}`}
                >
                  {site.site}：{statusLabel(site)}
                </span>
              ))}
            </div>
            {results.results.length === 0 ? (
              <p className="muted">
                没有结果。看看上面的站点状态：缺 key、中文未映射或该站还没接。
              </p>
            ) : (
              <ul className="source-grid">
                {results.results.map((hit) => (
                  <SourceHitCard
                    key={`${hit.site}:${hit.id}`}
                    hit={hit}
                    canImport={Boolean(projectId)}
                    importing={importSource.isPending}
                    onImport={() => importSource.mutate(hit)}
                  />
                ))}
              </ul>
            )}
          </>
        ) : null}

        <p className="hint">
          评测分数只来自 <code>sdwd sources bench</code> 写出的{' '}
          <code>state/sources-score.json</code>。没实测的站点不进排名，也不会显示
          编造的延迟或条数；API key 只能由你自己粘贴。
        </p>

        {sources.isLoading ? <p className="muted">加载中…</p> : null}
        {sources.isError ? <p className="form-error">素材源加载失败</p> : null}
        {data && sites.length === 0 ? (
          <p className="muted">目录为空：检查 config/sources.yaml。</p>
        ) : null}

        <ul className="source-grid">
          {sites.map((site) => (
            <SourceCard key={site.id} site={site} />
          ))}
        </ul>
      </section>
    </main>
  );
}

function statusLabel(site: SourceSearchSite): string {
  switch (site.status) {
    case 'ok':
      return `${site.count} 条 · ${site.elapsed_ms}ms`;
    case 'empty':
      return `无结果 · ${site.elapsed_ms}ms`;
    case 'missing_key':
      return site.reason ?? '缺 key';
    case 'unmapped':
      return site.reason ?? '中文未映射';
    case 'unsupported':
      return site.reason ?? '未接搜索';
    case 'error':
      return site.reason ?? '请求失败';
    default:
      return site.status;
  }
}

function statusClass(site: SourceSearchSite): string {
  if (site.status === 'ok') return 'ok';
  if (site.status === 'missing_key' || site.status === 'unmapped') return 'warn';
  if (site.status === 'error') return 'error';
  return 'plain';
}

function SourceHitCard({
  hit,
  canImport,
  importing,
  onImport,
}: {
  hit: SourceSearchHit;
  canImport: boolean;
  importing: boolean;
  onImport: () => void;
}) {
  return (
    <li className="source-card hit">
      {hit.preview_url ? (
        <img className="source-thumb" src={hit.preview_url} alt="" loading="lazy" />
      ) : (
        <span className="source-thumb placeholder">{hit.kind}</span>
      )}
      <div className="source-head">
        <strong title={hit.title}>{hit.title}</strong>
      </div>
      <div className="source-tags">
        <span className="chip">{hit.site}</span>
        <span className="chip plain">{hit.kind}</span>
        <span className={`chip ${hit.commercial_ok ? 'ok' : 'warn'}`}>
          {hit.commercial_ok ? '可商用' : '需核对许可'}
        </span>
      </div>
      <p className="muted">
        {hit.license}
        {hit.author ? ` · ${hit.author}` : ''}
        {hit.width && hit.height ? ` · ${hit.width}×${hit.height}` : ''}
      </p>
      <div className="source-links">
        <a href={hit.page_url} target="_blank" rel="noreferrer">
          原页
        </a>
        <a href={hit.download_url} target="_blank" rel="noreferrer">
          直链
        </a>
        <button
          className="ghost small"
          onClick={onImport}
          disabled={!canImport || importing}
        >
          {importing ? '导入中…' : '导入工程'}
        </button>
      </div>
    </li>
  );
}

function SourceCard({ site }: { site: SourceSite }) {
  const ranked = !site.unverified && site.rank !== null;
  return (
    <li className={`source-card${ranked ? '' : ' unverified'}`}>
      <div className="source-head">
        <strong>{site.name}</strong>
        {ranked ? (
          <span className="badge ranked">第 {site.rank} 名</span>
        ) : (
          <span className="badge unverified">未实测</span>
        )}
        {ranked && site.score ? (
          <span className="badge score">
            {site.score.total.toFixed(1)} · {site.score.grade}
          </span>
        ) : null}
      </div>

      <div className="source-tags">
        {site.kinds.map((kind) => (
          <span className="chip" key={kind}>
            {kind}
          </span>
        ))}
        <span className="chip plain">{site.access}</span>
        <span className={`chip ${site.commercial_ok ? 'ok' : 'warn'}`}>
          {site.commercial_ok ? '可商用' : '需核对许可'}
        </span>
      </div>

      <p className="source-license">
        {site.license}
        {site.license_url ? (
          <a href={site.license_url} target="_blank" rel="noreferrer">
            许可说明
          </a>
        ) : null}
      </p>

      {ranked && site.score ? (
        <p className="muted">
          p95 {site.score.p95_ms}ms · {site.score.items} 条 ·{' '}
          {site.score.samples} 次采样
        </p>
      ) : null}

      {site.auth_env ? (
        <p className="muted">
          需要 key：<code>{site.auth_env}</code>（只能自己粘贴）
        </p>
      ) : null}

      {site.notes ? <p className="source-notes">{site.notes}</p> : null}

      <div className="source-links">
        {site.homepage ? (
          <a href={site.homepage} target="_blank" rel="noreferrer">
            主页
          </a>
        ) : null}
        {site.api_docs ? (
          <a href={site.api_docs} target="_blank" rel="noreferrer">
            API 文档
          </a>
        ) : null}
        {site.apply_url ? (
          <a href={site.apply_url} target="_blank" rel="noreferrer">
            申请 key
          </a>
        ) : null}
      </div>
    </li>
  );
}
