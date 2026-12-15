import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';

import { updateApi } from '../../shared/api/update';
import { systemApi } from '../../shared/api/system';

export function UpdatePanel() {
  const queryClient = useQueryClient();
  const status = useQuery({
    queryKey: ['update-status'],
    queryFn: () => updateApi.status(),
  });

  const check = useMutation({
    mutationFn: () => updateApi.check(),
    onSuccess: (result) => queryClient.setQueryData(['update-status'], result),
  });

  const apply = useMutation({
    mutationFn: () => updateApi.apply(),
  });

  const uploadLogs = useMutation({
    mutationFn: (note: string) => systemApi.uploadLogs(note),
  });

  const data = status.data?.data;
  const error =
    data?.error ??
    (check.error instanceof Error ? check.error.message : null) ??
    (apply.error instanceof Error ? apply.error.message : null);
  const pending = check.isPending || apply.isPending;

  return (
    <section className="panel update-panel">
      <div className="section-title">
        更新
        <span>{data ? `v${data.current_version}` : '…'}</span>
      </div>
      {!data ? (
        <p className="muted">加载更新状态…</p>
      ) : !data.configured ? (
        <p className="muted">更新源已关闭（SDW_UPDATE_URL 为空）；未设置时默认用内置更新源。</p>
      ) : null}
      <div className="config-actions">
        <button
          className="ghost"
          onClick={() => check.mutate()}
          disabled={pending || status.isLoading || !data?.configured}
        >
          {check.isPending ? '检查中…' : '检查更新'}
        </button>
        {data?.available ? (
          <button onClick={() => apply.mutate()} disabled={pending}>
            {apply.isPending ? '下载中…' : `下载并安装 v${data.latest_version}`}
          </button>
        ) : null}
        {data && data.configured && !data.available && data.checked_at_ms ? (
          <span className="muted">已经是最新版本</span>
        ) : null}
      </div>
      {data?.available && data.notes ? (
        <p className="muted update-notes">{data.notes}</p>
      ) : null}
      {apply.data?.data.started ? (
        <p className="muted">
          安装程序已启动，应用会自动退出并安装。
          {apply.data.data.signature === 'valid' ? '（安装包签名已校验）' : null}
          {apply.data.data.signature === 'unsigned' ? '（测试环境：安装包未签名）' : null}
        </p>
      ) : null}
      {apply.data && !apply.data.data.started ? (
        <p className="muted">安装包已下载并校验；当前环境不会自动启动安装程序。</p>
      ) : null}
      {error ? (
        <div className="update-error">
          <p className="form-error">{error}</p>
          <div className="config-actions">
            <button
              className="ghost small"
              onClick={() => uploadLogs.mutate(`更新检查失败：${error}`)}
              disabled={uploadLogs.isPending}
            >
              {uploadLogs.isPending ? '上传中…' : '上传日志'}
            </button>
            {uploadLogs.data ? (
              <span className="muted">已上传 {uploadLogs.data.data.id}</span>
            ) : null}
            {uploadLogs.error ? (
              <span className="form-error">
                上传失败：
                {uploadLogs.error instanceof Error
                  ? uploadLogs.error.message
                  : '未知错误'}
              </span>
            ) : null}
          </div>
        </div>
      ) : null}
    </section>
  );
}
