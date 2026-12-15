import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useState } from 'react';

import type { List } from '../../shared/api/client';
import { assetsApi, projectsApi } from '../../shared/api/projects';
import { jobsApi } from '../../shared/api/jobs';
import type {
  AssetKind,
  Project,
  Quality,
  ReviewAction,
  ReviewState,
  VideoShots,
} from '../../shared/api/types';
import { AssetLabels } from '../assets/AssetLabels';
import { ReviewActions } from '../assets/ReviewActions';
import { CharacterPanel } from '../characters/CharacterPanel';
import { ExportPanel } from '../exports/ExportPanel';
import { JobsPanel } from '../jobs/JobsPanel';
import { PackPanel } from '../packs/PackPanel';
import { TimelinePanel } from '../timeline/TimelinePanel';

type Props = {
  projectId: string;
  onDeleted: () => void;
};

export function ProjectView({ projectId, onDeleted }: Props) {
  const queryClient = useQueryClient();
  const [dragging, setDragging] = useState(false);
  const [shots, setShots] = useState<Record<string, VideoShots>>({});
  const [selectedAssets, setSelectedAssets] = useState<string[]>([]);
  const [query, setQuery] = useState('');
  const [kindFilter, setKindFilter] = useState<'all' | AssetKind>('all');
  const [reviewFilter, setReviewFilter] = useState<'all' | ReviewState>('all');
  const [qualityFilter, setQualityFilter] = useState<'all' | Quality>('all');
  const [showTrash, setShowTrash] = useState(false);

  useEffect(() => {
    setSelectedAssets([]);
  }, [projectId]);

  const project = useQuery({
    queryKey: ['project', projectId],
    queryFn: () => projectsApi.get(projectId),
  });

  const filtering =
    showTrash ||
    query.trim() !== '' ||
    kindFilter !== 'all' ||
    reviewFilter !== 'all' ||
    qualityFilter !== 'all';

  const assets = useQuery({
    queryKey: [
      'assets',
      projectId,
      { query, kindFilter, reviewFilter, qualityFilter, showTrash },
    ],
    queryFn: () =>
      filtering
        ? assetsApi.search(projectId, {
            q: query.trim() || undefined,
            kind: kindFilter === 'all' ? undefined : kindFilter,
            reviewState: reviewFilter === 'all' ? undefined : reviewFilter,
            quality: qualityFilter === 'all' ? undefined : qualityFilter,
            trashed: showTrash ? true : undefined,
            limit: 100,
          })
        : projectsApi.assets(projectId, 100),
  });

  const toggleArchive = useMutation({
    mutationFn: (status: 'active' | 'archived') =>
      projectsApi.update(projectId, { status }),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['project', projectId] });
      void queryClient.invalidateQueries({ queryKey: ['projects'] });
    },
  });

  const upload = useMutation({
    mutationFn: async (files: File[]) => {
      for (const file of files) {
        await projectsApi.uploadAsset(projectId, file);
      }
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['assets', projectId] });
      void queryClient.invalidateQueries({ queryKey: ['review-summary', projectId] });
    },
  });

  const describe = useMutation({
    mutationFn: (assetId: string) =>
      jobsApi.create({
        project_id: projectId,
        kind: 'vision',
        input: {
          asset_id: assetId,
          prompt: '描述这个镜头的画面、人物和动作',
          shots: true,
        },
      }),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['jobs', projectId] });
    },
  });

  const analyze = useMutation({
    mutationFn: (assetId: string) => assetsApi.shots(assetId),
    onSuccess: (result) => {
      setShots((old) => ({
        ...old,
        [result.data.asset_id]: result.data,
      }));
    },
  });

  const reviewSummary = useQuery({
    queryKey: ['review-summary', projectId],
    queryFn: () => assetsApi.reviewSummary(projectId),
  });

  const trashAsset = useMutation({
    mutationFn: (assetId: string) => assetsApi.trash(assetId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['assets', projectId] });
      void queryClient.invalidateQueries({ queryKey: ['review-summary', projectId] });
      void queryClient.invalidateQueries({ queryKey: ['export-check'] });
    },
  });

  const restoreAsset = useMutation({
    mutationFn: (assetId: string) => assetsApi.restore(assetId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['assets', projectId] });
      void queryClient.invalidateQueries({ queryKey: ['review-summary', projectId] });
      void queryClient.invalidateQueries({ queryKey: ['export-check'] });
    },
  });

  const purgeAsset = useMutation({
    mutationFn: (assetId: string) => assetsApi.purge(assetId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['assets', projectId] });
      void queryClient.invalidateQueries({ queryKey: ['review-summary', projectId] });
    },
  });

  const confirmPurge = (assetId: string) => {
    if (
      window.confirm('彻底删除后素材和文件都不可恢复，确定继续？')
    ) {
      purgeAsset.mutate(assetId);
    }
  };

  const batchReview = useMutation({
    mutationFn: (input: { action: ReviewAction; note: string }) =>
      assetsApi.batchReview({
        assetIds: selectedAssets,
        action: input.action,
        note: input.note,
        projectId,
      }),
    onSuccess: () => {
      setSelectedAssets([]);
      void queryClient.invalidateQueries({ queryKey: ['assets', projectId] });
      void queryClient.invalidateQueries({ queryKey: ['review-summary', projectId] });
      void queryClient.invalidateQueries({ queryKey: ['asset-reviews'] });
      void queryClient.invalidateQueries({ queryKey: ['export-check'] });
    },
  });

  const batchAct = (action: ReviewAction) => {
    let note = '';
    if (action !== 'approve') {
      const input = window.prompt(
        action === 'reject' ? '批量打回原因' : '批量返工要求',
        '',
      );
      if (input === null || !input.trim()) return;
      note = input.trim();
    }
    batchReview.mutate({ action, note });
  };

  const remove = useMutation({
    mutationFn: () => projectsApi.remove(projectId),
    onSuccess: () => {
      queryClient.setQueryData<List<Project>>(['projects'], (old) =>
        old ? { ...old, data: old.data.filter((p) => p.id !== projectId) } : old,
      );
      void queryClient.invalidateQueries({ queryKey: ['projects'] });
      onDeleted();
    },
  });

  if (project.isLoading) return <main className="main muted">加载工程…</main>;
  if (project.isError || !project.data) {
    return <main className="main error-box">工程不存在或加载失败</main>;
  }

  const p = project.data.data;
  const isArchived = p.status === 'archived';

  return (
    <main className="main">
      <header className="project-header">
        <div>
          <h1>{p.name}</h1>
          <p className="muted">
            {p.root_path} · revision {p.revision} · {new Date(p.updated_at).toLocaleString()}
          </p>
        </div>
        <div className="actions">
          <span className={`badge ${p.status}`}>{isArchived ? '已归档' : '进行中'}</span>
          <button
            className="ghost"
            onClick={() => toggleArchive.mutate(isArchived ? 'active' : 'archived')}
            disabled={toggleArchive.isPending}
          >
            {isArchived ? '取消归档' : '归档'}
          </button>
          <button
            className="danger"
            onClick={() => {
              if (window.confirm(`彻底删除工程「${p.name}」？`)) remove.mutate();
            }}
            disabled={remove.isPending}
          >
            删除
          </button>
        </div>
      </header>

      <TimelinePanel projectId={projectId} />

      <section
        className={`panel assets-panel${dragging ? ' drop-active' : ''}`}
        onDragOver={(event) => {
          if (!Array.from(event.dataTransfer.types).includes('Files')) return;
          event.preventDefault();
          event.dataTransfer.dropEffect = 'copy';
          setDragging(true);
        }}
        onDragLeave={(event) => {
          const next = event.relatedTarget as Node | null;
          if (!next || !event.currentTarget.contains(next)) setDragging(false);
        }}
        onDrop={(event) => {
          event.preventDefault();
          setDragging(false);
          const files = Array.from(event.dataTransfer.files ?? []);
          if (files.length > 0) upload.mutate(files);
        }}
      >
        <div className="section-title">
          素材
          <span>{assets.data?.data.length ?? 0}</span>
        </div>
        <div className="asset-toolbar">
          <label className="upload-button">
            导入素材
            <input
              type="file"
              multiple
              onChange={(event) => {
                const files = Array.from(event.target.files ?? []);
                if (files.length > 0) upload.mutate(files);
                event.target.value = '';
              }}
            />
          </label>
          {upload.isPending ? <span className="muted">上传中…</span> : null}
          {upload.error instanceof Error ? (
            <span className="form-error">{upload.error.message}</span>
          ) : null}
          <button
            className={showTrash ? 'ghost small active' : 'ghost small'}
            onClick={() => {
              setShowTrash((current) => !current);
              setSelectedAssets([]);
            }}
          >
            {showTrash ? '返回素材' : '回收站'}
          </button>
          <input
            className="asset-search"
            aria-label="搜索素材"
            placeholder="搜索文件名"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
          />
          <select
            aria-label="素材类型"
            value={kindFilter}
            onChange={(event) =>
              setKindFilter(event.target.value as 'all' | AssetKind)
            }
          >
            <option value="all">全部类型</option>
            <option value="image">图片</option>
            <option value="video">视频</option>
            <option value="audio">音频</option>
            <option value="text">文本</option>
            <option value="other">其他</option>
          </select>
          <select
            aria-label="审阅状态"
            value={reviewFilter}
            onChange={(event) =>
              setReviewFilter(event.target.value as 'all' | ReviewState)
            }
          >
            <option value="all">全部审阅</option>
            <option value="pending">待审</option>
            <option value="approved">通过</option>
            <option value="rejected">打回</option>
            <option value="rework">返工</option>
          </select>
          <select
            aria-label="体检状态"
            value={qualityFilter}
            onChange={(event) =>
              setQualityFilter(event.target.value as 'all' | Quality)
            }
          >
            <option value="all">全部体检</option>
            <option value="pass">通过</option>
            <option value="warn">警告</option>
            <option value="fail">不合格</option>
            <option value="unchecked">未体检</option>
          </select>
          {filtering ? (
            <button
              className="ghost small"
              onClick={() => {
                setQuery('');
                setKindFilter('all');
                setReviewFilter('all');
                setQualityFilter('all');
              }}
            >
              清除筛选
            </button>
          ) : null}
          {reviewSummary.data ? (
            <span className="muted review-summary">
              待审 {reviewSummary.data.data.pending} · 通过{' '}
              {reviewSummary.data.data.approved} · 打回{' '}
              {reviewSummary.data.data.rejected} · 返工{' '}
              {reviewSummary.data.data.rework}
            </span>
          ) : null}
        </div>
        {selectedAssets.length > 0 ? (
          <div className="asset-batch">
            <span className="muted">已选 {selectedAssets.length} 个</span>
            <button
              className="ghost small"
              onClick={() => batchAct('approve')}
              disabled={batchReview.isPending}
            >
              批量通过
            </button>
            <button
              className="ghost small"
              onClick={() => batchAct('reject')}
              disabled={batchReview.isPending}
            >
              批量打回
            </button>
            <button
              className="ghost small"
              onClick={() => batchAct('rework')}
              disabled={batchReview.isPending}
            >
              批量返工
            </button>
            <button
              className="ghost small"
              onClick={() => setSelectedAssets([])}
            >
              清空
            </button>
          </div>
        ) : null}
        {batchReview.data ? (
          <p className="muted">
            已更新 {batchReview.data.data.ok_count} · 失败{' '}
            {batchReview.data.data.failed_count}
          </p>
        ) : null}
        {batchReview.error instanceof Error ? (
          <p className="form-error">{batchReview.error.message}</p>
        ) : null}
        {dragging ? <div className="drop-hint">松开导入素材</div> : null}
        {assets.isLoading ? <p className="muted">加载中…</p> : null}
        {assets.isError ? <p className="form-error">素材加载失败</p> : null}
        {assets.data && assets.data.data.length === 0 ? (
          <p className="muted">
            {showTrash
              ? '回收站是空的'
              : filtering
                ? '没有匹配的素材'
                : '还没有素材。下一步接入导入与生成。'}
          </p>
        ) : null}
        <ul className="asset-list">
          {assets.data?.data.map((asset) => (
            <li key={asset.id} className="asset-row">
              <div className="asset-main">
                {showTrash ? null : (
                  <input
                    type="checkbox"
                    className="asset-select"
                    aria-label={`选择素材 ${asset.id}`}
                    checked={selectedAssets.includes(asset.id)}
                    onChange={() =>
                      setSelectedAssets((current) =>
                        current.includes(asset.id)
                          ? current.filter((id) => id !== asset.id)
                          : [...current, asset.id],
                      )
                    }
                  />
                )}
                {asset.kind === 'image' ? (
                  <img
                    className="asset-thumb"
                    src={`/api/v1/assets/${encodeURIComponent(asset.id)}/thumb?w=320`}
                    alt=""
                    loading="lazy"
                  />
                ) : asset.kind === 'video' ? (
                  <video
                    className="asset-thumb"
                    src={`/api/v1/assets/${encodeURIComponent(asset.id)}/file`}
                    muted
                  />
                ) : (
                  <span className="asset-thumb placeholder">{asset.kind}</span>
                )}
                <span className={`asset-kind ${asset.kind}`}>{asset.kind}</span>
                <span className="asset-path">{asset.rel_path}</span>
                <span className="muted">{formatBytes(asset.size_bytes)}</span>
                <span className="muted">{asset.review_state}</span>
                <span className={`quality-badge ${asset.quality}`}>
                  {asset.quality === 'unchecked'
                    ? '未体检'
                    : `体检 ${asset.quality}`}
                </span>
                {asset.kind === 'video' ? (
                  <>
                    <button
                      className="ghost small"
                      onClick={() => analyze.mutate(asset.id)}
                      disabled={analyze.isPending}
                    >
                      场景分析
                    </button>
                    <button
                      className="ghost small"
                      onClick={() => describe.mutate(asset.id)}
                      disabled={describe.isPending}
                    >
                      逐镜头描述
                    </button>
                  </>
                ) : null}
                {showTrash ? (
                  <>
                    <button
                      className="ghost small"
                      onClick={() => restoreAsset.mutate(asset.id)}
                      disabled={restoreAsset.isPending}
                    >
                      恢复
                    </button>
                    <button
                      className="danger-text small"
                      onClick={() => confirmPurge(asset.id)}
                      disabled={purgeAsset.isPending}
                    >
                      彻底删除
                    </button>
                  </>
                ) : (
                  <>
                    <ReviewActions assetId={asset.id} />
                    <button
                      className="ghost small"
                      onClick={() => trashAsset.mutate(asset.id)}
                      disabled={trashAsset.isPending}
                    >
                      删除
                    </button>
                    {asset.review_state === 'rejected' ? (
                      <button
                        className="danger-text small"
                        onClick={() => confirmPurge(asset.id)}
                        disabled={purgeAsset.isPending}
                      >
                        彻底删除
                      </button>
                    ) : null}
                  </>
                )}
              </div>
              <AssetLabels assetId={asset.id} />
              {shots[asset.id] ? (
                <p className="muted asset-shots">
                  {shots[asset.id].shots.length} 个镜头：
                  {shots[asset.id].shots
                    .slice(0, 8)
                    .map(
                      (shot) =>
                        `${shot.start_s.toFixed(1)}–${shot.end_s.toFixed(1)}s`,
                    )
                    .join(' · ')}
                  {shots[asset.id].shots.length > 8 ? ' …' : ''}
                </p>
              ) : null}
            </li>
          ))}
        </ul>
        {trashAsset.error instanceof Error ? (
          <p className="form-error">{trashAsset.error.message}</p>
        ) : null}
        {restoreAsset.error instanceof Error ? (
          <p className="form-error">{restoreAsset.error.message}</p>
        ) : null}
        {purgeAsset.error instanceof Error ? (
          <p className="form-error">{purgeAsset.error.message}</p>
        ) : null}
        {analyze.error instanceof Error ? (
          <p className="form-error">{analyze.error.message}</p>
        ) : null}
        {describe.error instanceof Error ? (
          <p className="form-error">{describe.error.message}</p>
        ) : null}
        {describe.isSuccess ? (
          <p className="muted">已创建逐镜头分析作业，去任务页查看结果。</p>
        ) : null}
      </section>

      <CharacterPanel projectId={projectId} />
      <JobsPanel projectId={projectId} />
      <PackPanel projectId={projectId} />
      <ExportPanel projectId={projectId} />
    </main>
  );
}

function formatBytes(bytes: number): string {
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)}G`;
  if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(1)}M`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)}K`;
  return `${bytes}B`;
}
