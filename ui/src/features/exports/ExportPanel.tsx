import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';

import { branchesApi } from '../../shared/api/branches';
import { exportsApi } from '../../shared/api/exports';

export function ExportPanel({ projectId }: { projectId: string }) {
  const queryClient = useQueryClient();
  const exports = useQuery({
    queryKey: ['exports', projectId],
    queryFn: () => exportsApi.list(projectId),
  });

  const branches = useQuery({
    queryKey: ['branches', projectId],
    queryFn: () => branchesApi.list(projectId),
  });
  const branchId = branches.data?.data.find((branch) => branch.is_current)?.id;

  const check = useQuery({
    queryKey: ['export-check', projectId, branchId],
    queryFn: () => exportsApi.check(projectId, branchId!),
    enabled: !!branchId,
  });
  const report = check.data?.data;

  const create = useMutation({
    mutationFn: () => exportsApi.create(projectId, branchId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['exports', projectId] });
    },
  });

  return (
    <section className="panel">
      <div className="section-title">
        导出 MP4
        <span>{exports.data?.data.length ?? 0}</span>
      </div>
      <div className="pack-actions">
        <button
          onClick={() => create.mutate()}
          disabled={
            !branchId || create.isPending || report?.ok === false
          }
        >
          {create.isPending ? '导出中…' : '导出 MP4'}
        </button>
        <button
          className="ghost"
          onClick={() =>
            void queryClient.invalidateQueries({
              queryKey: ['export-check', projectId, branchId],
            })
          }
        >
          重新检查
        </button>
        <span className="muted">时间轴图片/视频 clip → H.264 MP4</span>
      </div>
      {report ? (
        <div className="export-check">
          <p className={report.ok ? 'muted' : 'form-error'}>
            {report.ok
              ? '可以导出'
              : `有 ${report.blockers.length} 个问题会阻止导出`}
          </p>
          {report.timeline ? (
            <p className="muted">
              主轨 {report.timeline.video_clips} 段 · 叠加{' '}
              {report.timeline.overlay_clips} 段 · 音频{' '}
              {report.timeline.audio_clips} 段 · 字幕{' '}
              {report.timeline.subtitles} 条 ·{' '}
              {(report.timeline.duration_ms / 1000).toFixed(1)}s ·{' '}
              {report.timeline.width}×{report.timeline.height}
            </p>
          ) : null}
          {report.blockers.length > 0 ? (
            <ul className="export-issues">
              {report.blockers.map((item) => (
                <li key={`${item.code}-${item.asset_id ?? ''}`}>
                  <span className="form-error">阻止：</span>
                  {item.message}
                </li>
              ))}
            </ul>
          ) : null}
          {report.warnings.length > 0 ? (
            <ul className="export-issues">
              {report.warnings.map((item) => (
                <li key={`${item.code}-${item.asset_id ?? ''}`}>
                  <span className="muted">提示：</span>
                  {item.message}
                </li>
              ))}
            </ul>
          ) : null}
        </div>
      ) : null}
      {check.error instanceof Error ? (
        <p className="form-error">{check.error.message}</p>
      ) : null}
      {create.error instanceof Error ? (
        <p className="form-error">{create.error.message}</p>
      ) : null}
      <ul className="pack-list">
        {exports.data?.data.map((record) => (
          <li key={record.id}>
            <a
              className="pack-link"
              href={exportsApi.fileUrl(record.id)}
              download={`${record.id}.mp4`}
            >
              下载 .mp4
            </a>
            <span className="muted">{formatBytes(record.size_bytes)}</span>
            <span className="muted">{new Date(record.created_at).toLocaleString()}</span>
          </li>
        ))}
      </ul>
      {exports.data && exports.data.data.length === 0 ? (
        <p className="muted">还没有导出记录</p>
      ) : null}
    </section>
  );
}

function formatBytes(bytes: number): string {
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)}G`;
  if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(1)}M`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)}K`;
  return `${bytes}B`;
}
