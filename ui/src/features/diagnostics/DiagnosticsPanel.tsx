import { useMutation, useQuery } from '@tanstack/react-query';
import { useState } from 'react';

import { systemApi } from '../../shared/api/system';

export function DiagnosticsPanel() {
  const report = useQuery({
    queryKey: ['diagnostics'],
    queryFn: () => systemApi.diagnostics(),
    refetchOnWindowFocus: false,
  });
  const [copied, setCopied] = useState(false);
  const [note, setNote] = useState('');
  const data = report.data?.data;
  const refresh = report.refetch;
  const upload = useMutation({
    mutationFn: () => systemApi.uploadLogs(note.trim()),
    onSuccess: () => setNote(''),
  });

  const copy = async () => {
    if (!data) return;
    try {
      await navigator.clipboard.writeText(JSON.stringify(data, null, 2));
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    } catch {
      setCopied(false);
    }
  };

  return (
    <section className="panel diagnostics-panel">
      <div className="section-title">
        诊断
        <span>{data ? `${data.platform} · v${data.version}` : '…'}</span>
      </div>
      {report.isLoading ? <p className="muted">加载诊断信息…</p> : null}
      {report.isError ? <p className="form-error">诊断信息加载失败</p> : null}
      {data ? (
        <>
          <div className="config-actions">
            <button className="ghost" onClick={() => refresh()} disabled={report.isFetching}>
              {report.isFetching ? '刷新中…' : '刷新'}
            </button>
            <button className="ghost" onClick={copy} disabled={!data}>
              {copied ? '已复制' : '复制诊断信息'}
            </button>
            <span className="muted">运行 {formatDuration(data.uptime_ms)}</span>
          </div>
          <ul className="diagnostics-list">
            <li>
              <span className="badge active">数据</span>
              <span className="version-value">{data.home}</span>
              <span className="muted">DB {formatBytes(data.db_size_bytes)}</span>
            </li>
            <li>
              <span className="badge">日志</span>
              <span className="version-value">{data.log_path}</span>
              <span className="muted">{formatBytes(data.log_size_bytes)}</span>
            </li>
            <li>
              <span className="badge">计数</span>
              <span className="version-value">
                工程 {data.counts.projects} · 素材 {data.counts.assets} · 标签{' '}
                {data.counts.active_labels} · 事件 {data.counts.events}
              </span>
              <span className="muted">
                作业 queued {data.counts.jobs_queued} / running {data.counts.jobs_running} /
                succeeded {data.counts.jobs_succeeded} / failed {data.counts.jobs_failed}
              </span>
            </li>
            <li>
              <span className="badge">配置</span>
              <span className="version-value">
                token {data.token_configured ? '开' : '关'} · TLS{' '}
                {data.tls_enabled ? '开' : '关'} · 更新{' '}
                {data.update_configured ? '开' : '关'}
              </span>
            </li>
          </ul>
          <ul className="diagnostics-checks">
            {data.checks.map((check) => (
              <li key={check.name}>
                <span className={`badge ${check.ok ? 'active' : 'rejected'}`}>
                  {check.ok ? 'OK' : 'FAIL'}
                </span>
                <span className="version-value">{check.name}</span>
                <span className="muted">{check.detail}</span>
              </li>
            ))}
          </ul>

          <div className="log-upload">
            <div className="section-title">
              上传日志
              <span>{data.log_upload_configured ? '已配置' : '未配置'}</span>
            </div>
            {data.log_upload_configured ? (
              <>
                <p className="muted">
                  把本机 <code>sdwd.log</code> 尾部 + 诊断快照传到日志收集服务，
                  只用于排障；会包含工程路径等本机信息。
                </p>
                <div className="log-upload-row">
                  <input
                    aria-label="日志备注"
                    placeholder="备注，例如：更新检查失败 / 时间轴打不开"
                    value={note}
                    onChange={(event) => setNote(event.target.value)}
                    maxLength={2000}
                  />
                  <button
                    onClick={() => upload.mutate()}
                    disabled={upload.isPending}
                  >
                    {upload.isPending ? '上传中…' : '上传日志'}
                  </button>
                </div>
                {upload.data ? (
                  <p className="muted">
                    已上传 {upload.data.data.id}（{formatBytes(upload.data.data.bytes)}）
                  </p>
                ) : null}
                {upload.error ? (
                  <p className="form-error">
                    上传失败：
                    {upload.error instanceof Error ? upload.error.message : '未知错误'}
                  </p>
                ) : null}
              </>
            ) : (
              <p className="muted">
                安装包未内置日志上传配置（<code>config/log_upload.json</code>）。
              </p>
            )}
          </div>
        </>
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

function formatDuration(ms: number): string {
  const seconds = Math.floor(ms / 1000);
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m${seconds % 60}s`;
  const hours = Math.floor(minutes / 60);
  return `${hours}h${minutes % 60}m`;
}
