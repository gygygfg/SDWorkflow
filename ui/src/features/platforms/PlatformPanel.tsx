import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useMemo, useState } from 'react';

import { platformsApi } from '../../shared/api/platforms';
import { projectsApi } from '../../shared/api/projects';
import type {
  Platform,
  PlatformLoginStatus,
  PlatformPublishRecord,
  PlatformWork,
} from '../../shared/api/types';

const LOGIN_LABELS: Record<string, string> = {
  waiting_user: '等待人工登录',
  logged_in: '已登录',
  failed: '登录失败',
  expired: '登录已过期',
};

const PUBLISH_LABELS: Record<string, string> = {
  queued: '排队中',
  uploading: '上传/填表中',
  needs_user_action: '需要人工处理',
  published: '已发布',
  failed: '失败',
  cancelled: '已取消',
};

function formatTime(ms: number | null | undefined) {
  if (!ms) return '—';
  return new Date(ms).toLocaleString();
}

export function PlatformPanel({
  projectId,
  selectedId,
  onSelect,
}: {
  projectId: string | null;
  /** 左栏选中的平台；不传时组件自己维护。 */
  selectedId?: string | null;
  onSelect?: (id: string) => void;
}) {
  const queryClient = useQueryClient();
  const [ownSelected, setOwnSelected] = useState<string | null>(null);
  const selected = selectedId !== undefined ? selectedId : ownSelected;
  const setSelected = (id: string | null) => {
    if (onSelect) {
      onSelect(id ?? '');
    } else {
      setOwnSelected(id);
    }
  };
  const [loginSession, setLoginSession] = useState<{
    platform: string;
    sessionId: string;
  } | null>(null);
  const [assetId, setAssetId] = useState('');
  const [coverId, setCoverId] = useState('');
  const [title, setTitle] = useState('');
  const [desc, setDesc] = useState('');
  const [tags, setTags] = useState('');

  const platforms = useQuery({
    queryKey: ['platforms'],
    queryFn: platformsApi.list,
  });
  const list: Platform[] = platforms.data?.data.platforms ?? [];
  const activeId =
    selected && list.some((platform) => platform.id === selected)
      ? selected
      : list[0]?.id ?? null;
  const active = list.find((platform) => platform.id === activeId);

  const assets = useQuery({
    queryKey: ['assets', projectId],
    queryFn: () => projectsApi.assets(projectId!, 100),
    enabled: Boolean(projectId),
  });
  const assetItems = assets.data?.data ?? [];
  const mediaItems = assetItems.filter(
    (asset) => asset.kind === 'video' || asset.kind === 'image',
  );
  const coverItems = assetItems.filter((asset) => asset.kind === 'image');

  const works = useQuery({
    queryKey: ['platform-works', activeId],
    queryFn: () => platformsApi.works(activeId!),
    enabled: Boolean(activeId),
  });
  const publishes = useQuery({
    queryKey: ['platform-publishes', activeId],
    queryFn: () => platformsApi.publishes(activeId!),
    enabled: Boolean(activeId),
    refetchInterval: 4000,
  });

  const login = useMutation({
    mutationFn: (id: string) => platformsApi.login(id),
    onSuccess: (response, id) => {
      setLoginSession({ platform: id, sessionId: response.data.session_id });
    },
  });

  const loginStatus = useQuery({
    queryKey: ['platform-login', loginSession?.platform, loginSession?.sessionId],
    queryFn: () =>
      platformsApi.loginStatus(loginSession!.platform, loginSession!.sessionId),
    enabled: Boolean(loginSession),
    refetchInterval: (query) => {
      const status = (query.state.data as { data?: PlatformLoginStatus } | undefined)
        ?.data?.status;
      return status === 'waiting_user' ? 2000 : false;
    },
  });

  useEffect(() => {
    if (loginStatus.data?.data.status === 'logged_in') {
      void queryClient.invalidateQueries({ queryKey: ['platforms'] });
    }
  }, [loginStatus.data?.data.status, queryClient]);

  const logout = useMutation({
    mutationFn: (id: string) => platformsApi.logout(id),
    onSuccess: () => {
      setLoginSession(null);
      void queryClient.invalidateQueries({ queryKey: ['platforms'] });
    },
  });

  const sync = useMutation({
    mutationFn: (id: string) => platformsApi.sync(id),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['platform-works', activeId] });
    },
  });

  const publish = useMutation({
    mutationFn: () =>
      platformsApi.publish(activeId!, {
        asset_id: assetId,
        title: title.trim(),
        desc: desc.trim(),
        tags: tags
          .split(/[\s,，]+/)
          .map((tag) => tag.replace(/^#/, '').trim())
          .filter(Boolean),
        cover_asset_id: coverId || null,
      }),
    onSuccess: () => {
      void queryClient.invalidateQueries({
        queryKey: ['platform-publishes', activeId],
      });
    },
  });

  const status = loginStatus.data?.data;
  const publishRecords: PlatformPublishRecord[] = publishes.data?.data ?? [];
  const workItems: PlatformWork[] = works.data?.data.works ?? [];
  const lastSyncedAt = works.data?.data.last_synced_at ?? null;

  const tagsPreview = useMemo(
    () =>
      tags
        .split(/[\s,，]+/)
        .map((tag) => tag.replace(/^#/, '').trim())
        .filter(Boolean)
        .map((tag) => `#${tag}`)
        .join(' '),
    [tags],
  );

  return (
    <main className="main platforms-panel">
      <section className="panel">
        <header className="panel-head">
          <div>
            <h2>平台</h2>
            <p className="muted">
              登录由你在本机浏览器里扫码/填验证码完成；作品和指标只读取平台自己的接口。
              没有登录或没同步成功时，这里保持空状态，不显示演示数据。
            </p>
          </div>
          <span className="badge unverified">未对真实账号验收</span>
        </header>

        {platforms.isLoading ? <p className="muted">加载平台配置…</p> : null}
        {platforms.isError ? (
          <p className="form-error">平台配置加载失败</p>
        ) : null}

        <div className="platform-grid">
          {list.map((platform) => (
            <button
              key={platform.id}
              type="button"
              className={`platform-card ${platform.id === activeId ? 'active' : ''}`}
              onClick={() => {
                setSelected(platform.id);
                setLoginSession(null);
                publish.reset();
                sync.reset();
              }}
            >
              <div className="platform-card-head">
                <strong>{platform.label}</strong>
                <span className={`platform-dot ${platform.connected ? 'on' : ''}`} />
              </div>
              <span className="muted">
                {platform.connected
                  ? `已登录${platform.account?.display_name ? ` · ${platform.account.display_name}` : ''}`
                  : '未登录'}
              </span>
              <span className="platform-tags">
                <span className="badge unverified">未验收</span>
                {platform.publish_enabled ? null : (
                  <span className="badge">无发布入口</span>
                )}
              </span>
            </button>
          ))}
        </div>

        {active ? (
          <div className="platform-detail">
            <header className="platform-section-head">
              <div>
                <h3>{active.label}</h3>
                <p className="muted">
                  登录页 <code>{active.login_url}</code>
                </p>
              </div>
              <div className="platform-actions">
                {active.connected ? (
                  <button
                    type="button"
                    className="ghost"
                    disabled={logout.isPending}
                    onClick={() => logout.mutate(active.id)}
                  >
                    退出登录
                  </button>
                ) : null}
                <button
                  type="button"
                  disabled={login.isPending}
                  onClick={() => login.mutate(active.id)}
                >
                  {login.isPending
                    ? '打开浏览器…'
                    : active.connected
                      ? '重新登录'
                      : '登录'}
                </button>
                <button
                  type="button"
                  className="ghost"
                  disabled={!active.connected || sync.isPending}
                  onClick={() => sync.mutate(active.id)}
                >
                  {sync.isPending ? '同步中…' : '同步作品'}
                </button>
              </div>
            </header>

            <div className="platform-status-line">
              <span className={active.connected ? 'ok' : 'muted'}>
                {active.connected ? '已连接（本机 profile）' : '未登录 / 未连接'}
              </span>
              {active.account ? (
                <span className="muted">
                  登录时间 {formatTime(active.account.last_login_at)} · Cookie{' '}
                  {active.account.cookie_count} 条
                </span>
              ) : null}
              <span className="muted">{active.data_source}</span>
            </div>

            {login.error instanceof Error ? (
              <p className="form-error">
                打开登录窗口失败：{login.error.message}
              </p>
            ) : null}
            {logout.error instanceof Error ? (
              <p className="form-error">退出登录失败：{logout.error.message}</p>
            ) : null}

            {login.data ? (
              <div className="platform-login-box">
                <div>
                  <strong>{LOGIN_LABELS[status?.status ?? login.data.data.status]}</strong>
                  <p className="muted">
                    {status?.message ?? login.data.data.message}
                  </p>
                  {login.data.data.headed ? (
                    <p className="muted">
                      浏览器窗口已经打开：请扫码或用手机号/验证码登录，完成后这里会自动刷新。
                    </p>
                  ) : (
                    <p className="form-error">
                      当前是无头窗口（SDW_PLATFORM_HEADLESS=1），无法扫码；只用于流程联调。
                    </p>
                  )}
                  {status ? (
                    <p className="muted">
                      会话 {status.session_id.slice(0, 8)}… · Cookie{' '}
                      {status.cookie_count} 条 · 过期时间 {formatTime(status.expires_at)}
                    </p>
                  ) : null}
                </div>
                <button
                  type="button"
                  className="ghost"
                  onClick={() => setLoginSession(null)}
                >
                  收起
                </button>
              </div>
            ) : null}

            <section className="platform-block">
              <header className="platform-section-head">
                <h3>发布</h3>
                <span className="muted">
                  {active.publish_enabled
                    ? '走作业队列；遇到验证码/二次确认会停下来等你处理'
                    : '该平台没有普通发布页（v1 也没有），这一轮不提供发布'}
                </span>
              </header>
              {!projectId ? (
                <p className="muted">先在左侧选择一个工程，才能从素材库选视频发布。</p>
              ) : null}
              {active.publish_enabled && active.connected ? (
                <form
                  className="platform-publish-form"
                  onSubmit={(event) => {
                    event.preventDefault();
                    publish.mutate();
                  }}
                >
                  <label>
                    视频/图片素材
                    <select
                      value={assetId}
                      onChange={(event) => setAssetId(event.target.value)}
                    >
                      <option value="">选择素材</option>
                      {mediaItems.map((asset) => (
                        <option key={asset.id} value={asset.id}>
                          {asset.rel_path}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label>
                    封面（可选，图片素材）
                    <select
                      value={coverId}
                      onChange={(event) => setCoverId(event.target.value)}
                    >
                      <option value="">不指定</option>
                      {coverItems.map((asset) => (
                        <option key={asset.id} value={asset.id}>
                          {asset.rel_path}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label>
                    标题
                    <input
                      value={title}
                      onChange={(event) => setTitle(event.target.value)}
                      placeholder="平台标题"
                    />
                  </label>
                  <label className="platform-desc">
                    简介
                    <input
                      value={desc}
                      onChange={(event) => setDesc(event.target.value)}
                      placeholder="简介 / 正文"
                    />
                  </label>
                  <label>
                    话题
                    <input
                      value={tags}
                      onChange={(event) => setTags(event.target.value)}
                      placeholder="短剧, 预告"
                    />
                  </label>
                  <div className="platform-publish-submit">
                    <span className="muted">
                      {tagsPreview ? `发布时带上 ${tagsPreview}` : '话题可留空'}
                    </span>
                    <button
                      type="submit"
                      disabled={
                        publish.isPending || !assetId || !title.trim() || !projectId
                      }
                    >
                      {publish.isPending ? '入队中…' : '发布'}
                    </button>
                  </div>
                </form>
              ) : (
                <p className="muted">
                  {active.publish_enabled
                    ? '登录后才能发布：登录会复用本机 profile，不会保存账号密码。'
                    : '当前平台未配置发布页选择器。'}
                </p>
              )}
              {publish.error instanceof Error ? (
                <p className="form-error">发布失败：{publish.error.message}</p>
              ) : null}
              {publish.data ? (
                <p className="muted">
                  已入队：作业 {publish.data.data.job_id.slice(0, 8)}… · 记录状态{' '}
                  {PUBLISH_LABELS[publish.data.data.record.status] ??
                    publish.data.data.record.status}
                  。浏览器操作在后台进行，下面是实时记录。
                </p>
              ) : null}

              {publishRecords.length === 0 ? (
                <p className="muted">还没有发布记录。</p>
              ) : (
                <ul className="platform-list">
                  {publishRecords.map((record) => (
                    <li key={record.id}>
                      <div>
                        <strong>{record.title || '(无标题)'}</strong>
                        <p className="muted">
                          {formatTime(record.created_at)}
                          {record.remote_id ? ` · id ${record.remote_id}` : ''}
                        </p>
                        {record.error ? (
                          <p className="form-error">{record.error}</p>
                        ) : null}
                      </div>
                      <span
                        className={`platform-state ${record.status}`}
                        title={record.error ?? undefined}
                      >
                        {PUBLISH_LABELS[record.status] ?? record.status}
                      </span>
                    </li>
                  ))}
                </ul>
              )}
            </section>

            <section className="platform-block">
              <header className="platform-section-head">
                <div>
                  <h3>作品与指标</h3>
                  <p className="muted">
                    上次同步：{lastSyncedAt ? formatTime(lastSyncedAt) : '还没有同步'}
                  </p>
                </div>
              </header>
              {sync.error instanceof Error ? (
                <p className="form-error">同步失败：{sync.error.message}</p>
              ) : null}
              {sync.data ? (
                <p className="muted">
                  同步成功：{sync.data.data.works.length} 条作品
                  {sync.data.data.source === 'api'
                    ? '（来自页面接口响应）'
                    : sync.data.data.source === 'dom'
                      ? '（接口不可用，退回页面节点解析）'
                      : ''}
                  {sync.data.data.note ? ` · ${sync.data.data.note}` : ''}
                </p>
              ) : null}
              {!lastSyncedAt && workItems.length === 0 ? (
                <p className="muted">
                  还没有同步过。登录后点「同步作品」：程序只读取平台自己返回的数据，
                  拿不到就如实报错，不会显示假作品或假指标。
                </p>
              ) : workItems.length === 0 ? (
                <p className="muted">
                  同步成功，但账号下没有已发布作品（接口返回空列表）。
                </p>
              ) : (
                <ul className="platform-work-list">
                  {workItems.map((work) => (
                    <li key={work.id}>
                      {work.cover_url ? (
                        <img src={work.cover_url} alt="" loading="lazy" />
                      ) : (
                        <span className="platform-work-cover">无封面</span>
                      )}
                      <div className="platform-work-main">
                        <strong>{work.title || '(无标题)'}</strong>
                        <p className="muted">{formatTime(work.published_at)}</p>
                        <div className="platform-metrics">
                          <Metric label="播放" value={work.metrics.views ?? null} />
                          <Metric label="点赞" value={work.metrics.likes ?? null} />
                          <Metric label="评论" value={work.metrics.comments ?? null} />
                          <Metric label="分享" value={work.metrics.shares ?? null} />
                          <Metric label="收藏" value={work.metrics.favorites ?? null} />
                        </div>
                      </div>
                    </li>
                  ))}
                </ul>
              )}
            </section>
          </div>
        ) : null}

        <p className="hint">
          平台选择器/字段名在 <code>config/platforms.yaml</code>；所有平台当前都标
          「未对真实账号验收」。选择器易随平台改版失效，登录 Cookie 也可能过期——
          失败时按错误提示重新登录或修配置，不使用占位数据。
        </p>
      </section>
    </main>
  );
}

function Metric({ label, value }: { label: string; value: number | null }) {
  return (
    <span className="platform-metric">
      <span className="muted">{label}</span>
      <strong>{value === null ? '—' : value.toLocaleString()}</strong>
    </span>
  );
}
