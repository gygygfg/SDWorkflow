import { useQuery } from '@tanstack/react-query';
import { useMemo, useState } from 'react';

import { SourcesPanel } from './SourcesPanel';
import { sourcesApi } from '../../shared/api/sources';

type Props = {
  projectId: string | null;
};

/** 素材源：左站点列表，右搜索与导入。 */
export function SourcesDesk({ projectId }: Props) {
  const [site, setSite] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const [verifiedOnly, setVerifiedOnly] = useState(false);
  const sources = useQuery({
    queryKey: ['sources'],
    queryFn: sourcesApi.list,
  });
  const data = sources.data?.data;
  const sites = data?.sites ?? [];

  const visible = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return sites.filter((item) => {
      if (verifiedOnly && item.unverified) return false;
      if (!needle) return true;
      return (
        item.name.toLowerCase().includes(needle) ||
        item.notes.toLowerCase().includes(needle) ||
        item.kinds.some((kind) => kind.toLowerCase().includes(needle))
      );
    });
  }, [query, sites, verifiedOnly]);

  return (
    <>
      <aside className="sidebar sources-sidebar">
        <div className="section-title">
          素材源
          <span>
            {visible.length}/{sites.length}
          </span>
        </div>
        <input
          className="side-search"
          aria-label="筛选素材站"
          placeholder="筛选站点 / 类型"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        <label className="side-check">
          <input
            type="checkbox"
            checked={verifiedOnly}
            onChange={(event) => setVerifiedOnly(event.target.checked)}
          />
          只看已实测
        </label>
        <button
          className={site === null ? 'source-site on' : 'source-site'}
          onClick={() => setSite(null)}
        >
          <span>全部站点</span>
          <b>{data?.ranked_count ?? 0}</b>
        </button>
        <ul className="source-site-list">
          {visible.map((item) => (
            <li key={item.id}>
              <button
                className={site === item.id ? 'source-site on' : 'source-site'}
                onClick={() => setSite(item.id)}
                title={item.notes || item.name}
              >
                <span>{item.name}</span>
                <b className={item.unverified ? 'unverified' : ''}>
                  {item.unverified ? '未实测' : item.score?.total?.toFixed?.(1) ?? '—'}
                </b>
              </button>
            </li>
          ))}
        </ul>
        {visible.length === 0 ? <p className="muted">没有匹配的站点。</p> : null}
        {data ? (
          <p className="muted source-side-note">
            已实测 {data.ranked_count} · 未实测 {data.unverified_count}
          </p>
        ) : null}
      </aside>

      <main className="content sources-desk">
        <SourcesPanel projectId={projectId} site={site ?? undefined} />
      </main>
    </>
  );
}
