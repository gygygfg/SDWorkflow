import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';

import { packsApi } from '../../shared/api/packs';

export function PackPanel({ projectId }: { projectId: string }) {
  const queryClient = useQueryClient();
  const packs = useQuery({
    queryKey: ['packs', projectId],
    queryFn: () => packsApi.list(projectId),
  });

  const create = useMutation({
    mutationFn: () => packsApi.create(projectId),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ['packs', projectId] });
    },
  });

  const verify = useMutation({
    mutationFn: (packId: string) => packsApi.verify(packId),
  });

  return (
    <section className="panel">
      <div className="section-title">
        工程打包
        <span>{packs.data?.data.length ?? 0}</span>
      </div>
      <div className="pack-actions">
        <button onClick={() => create.mutate()} disabled={create.isPending}>
          {create.isPending ? '打包中…' : '打包工程'}
        </button>
        <span className="muted">生成 .sdwpack（manifest + 素材文件）</span>
      </div>
      {create.error instanceof Error ? (
        <p className="form-error">{create.error.message}</p>
      ) : null}
      {verify.error instanceof Error ? (
        <p className="form-error">{verify.error.message}</p>
      ) : null}
      <ul className="pack-list">
        {packs.data?.data.map((pack) => (
          <li key={pack.id}>
            <a
              className="pack-link"
              href={packsApi.fileUrl(pack.id)}
              download={`${pack.id}.sdwpack`}
            >
              下载 .sdwpack
            </a>
            <span className="muted">{formatBytes(pack.size_bytes)}</span>
            <span className="muted">{new Date(pack.created_at).toLocaleString()}</span>
            <button
              className="ghost"
              onClick={() => verify.mutate(pack.id)}
              disabled={verify.isPending}
            >
              校验
            </button>
            {verify.data?.data.pack_id === pack.id ? (
              verify.data.data.ok ? (
                <span className="muted">校验通过</span>
              ) : (
                <span className="form-error">
                  校验失败：{verifyProblem(verify.data.data)}
                </span>
              )
            ) : null}
          </li>
        ))}
      </ul>
      {packs.data && packs.data.data.length === 0 ? (
        <p className="muted">还没有打包记录</p>
      ) : null}
    </section>
  );
}

function verifyProblem(report: {
  issues: string[];
  missing: string[];
  hash_mismatch: string[];
  size_mismatch: string[];
  unlisted: string[];
}): string {
  const parts: string[] = [];
  if (report.issues.length) parts.push(report.issues.join('；'));
  if (report.missing.length) parts.push(`缺文件 ${report.missing.length}`);
  if (report.hash_mismatch.length) parts.push(`哈希不符 ${report.hash_mismatch.length}`);
  if (report.size_mismatch.length) parts.push(`大小不符 ${report.size_mismatch.length}`);
  if (report.unlisted.length) parts.push(`未登记文件 ${report.unlisted.length}`);
  return parts.join('；') || '未知原因';
}

function formatBytes(bytes: number): string {
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)}G`;
  if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(1)}M`;
  if (bytes >= 1024) return `${Math.round(bytes / 1024)}K`;
  return `${bytes}B`;
}
