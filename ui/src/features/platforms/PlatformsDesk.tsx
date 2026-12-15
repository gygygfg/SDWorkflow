import { useQuery } from '@tanstack/react-query';
import { useMemo, useState } from 'react';

import { PlatformPanel } from './PlatformPanel';
import { platformsApi } from '../../shared/api/platforms';

type Props = {
  projectId: string | null;
};

/** 平台：左账号列表，右登录 / 作品 / 发布。 */
export function PlatformsDesk({ projectId }: Props) {
  const [selected, setSelected] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const [connectedOnly, setConnectedOnly] = useState(false);
  const platforms = useQuery({
    queryKey: ['platforms'],
    queryFn: platformsApi.list,
  });
  const list = platforms.data?.data.platforms ?? [];
  const active =
    selected && list.some((platform) => platform.id === selected)
      ? selected
      : list[0]?.id ?? null;

  const visible = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return list.filter((platform) => {
      if (connectedOnly && !platform.connected) return false;
      if (!needle) return true;
      return (
        platform.label.toLowerCase().includes(needle) ||
        (platform.account?.display_name ?? '').toLowerCase().includes(needle)
      );
    });
  }, [connectedOnly, list, query]);

  const connected = list.filter((platform) => platform.connected).length;

  return (
    <>
      <aside className="sidebar platforms-sidebar">
        <div className="section-title">
          平台
          <span>
            已连接 {connected}/{list.length}
          </span>
        </div>
        <input
          className="side-search"
          aria-label="筛选平台"
          placeholder="筛选平台 / 账号"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
        <label className="side-check">
          <input
            type="checkbox"
            checked={connectedOnly}
            onChange={(event) => setConnectedOnly(event.target.checked)}
          />
          只看已连接
        </label>
        <ul className="platform-side-list">
          {visible.map((platform) => (
            <li key={platform.id}>
              <button
                className={platform.id === active ? 'platform-side on' : 'platform-side'}
                onClick={() => setSelected(platform.id)}
              >
                <span className={`platform-dot ${platform.connected ? 'on' : ''}`} />
                <span className="platform-side-name">{platform.label}</span>
                {platform.unverified ? <em>未实测</em> : null}
                <span className="muted">
                  {platform.account?.status ?? '未登录'}
                </span>
              </button>
            </li>
          ))}
        </ul>
        {visible.length === 0 ? <p className="muted">没有匹配的平台。</p> : null}
        {list.length === 0 ? <p className="muted">还没有平台配置。</p> : null}
      </aside>

      <main className="content platforms-desk">
        <PlatformPanel
          projectId={projectId}
          selectedId={active}
          onSelect={setSelected}
        />
      </main>
    </>
  );
}
