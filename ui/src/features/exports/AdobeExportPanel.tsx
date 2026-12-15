import { useEffect, useState } from 'react';
import { useQuery } from '@tanstack/react-query';

import { adobeApi, type AdobeExportResult } from '../../shared/api/adobe';
import { branchesApi } from '../../shared/api/branches';

type Props = {
  projectId: string | null;
};

type Kind = 'premiere' | 'fla';

/** 导出 Adobe 侧交付物：Premiere 交换包 / Animate FLA。 */
export function AdobeExportPanel({ projectId }: Props) {
  const [branchId, setBranchId] = useState('');
  const [busy, setBusy] = useState<Kind | null>(null);
  const [result, setResult] = useState<AdobeExportResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  const branches = useQuery({
    queryKey: ['branches', projectId],
    enabled: !!projectId,
    queryFn: () => branchesApi.list(projectId!),
  });

  useEffect(() => {
    const rows = branches.data?.data ?? [];
    if (rows.length === 0) return;
    if (!rows.some((branch) => branch.id === branchId)) {
      setBranchId((rows.find((branch) => branch.is_current) ?? rows[0]).id);
    }
  }, [branches.data, branchId]);

  const run = async (kind: Kind) => {
    if (!projectId) return;
    setBusy(kind);
    setError(null);
    setResult(null);
    try {
      const response =
        kind === 'premiere'
          ? await adobeApi.exportPremiere(projectId, { branch_id: branchId || null })
          : await adobeApi.exportFla(projectId, { branch_id: branchId || null });
      setResult(response.data);
      const link = document.createElement('a');
      link.href = adobeApi.downloadUrl(
        response.data.asset_id,
        response.data.filename,
      );
      link.download = response.data.filename;
      document.body.appendChild(link);
      link.click();
      link.remove();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : '导出失败');
    } finally {
      setBusy(null);
    }
  };

  if (!projectId) return null;

  return (
    <section className="panel adobe-export">
      <div className="section-title">
        Adobe 工程
        <span>可导入 Premiere / DaVinci / Animate</span>
      </div>
      <div className="pack-actions">
        <label className="field inline">
          分支
          <select
            value={branchId}
            onChange={(event) => setBranchId(event.target.value)}
            data-testid="adobe-export-branch"
          >
            {(branches.data?.data ?? []).map((branch) => (
              <option key={branch.id} value={branch.id}>
                {branch.name}
                {branch.is_current ? '（当前）' : ''}
              </option>
            ))}
          </select>
        </label>
        <button
          data-testid="adobe-export-premiere"
          onClick={() => void run('premiere')}
          disabled={busy !== null || !branchId}
        >
          {busy === 'premiere' ? '打包中…' : '导出 Premiere 交换包'}
        </button>
        <button
          className="ghost"
          data-testid="adobe-export-fla"
          onClick={() => void run('fla')}
          disabled={busy !== null || !branchId}
        >
          {busy === 'fla' ? '生成中…' : '导出 Animate .fla'}
        </button>
      </div>
      <p className="muted adobe-export-hint">
        Premiere 交换包 = FCP7 XML + CMX3600 EDL + 媒体文件。原生 .prproj 没有公开格式，
        所以只做导入；保存输出 Premiere 官方可导入的格式。PSD 在 P 图里「保存 PSD」。
      </p>
      {error ? <p className="form-error">{error}</p> : null}
      {result ? (
        <div className="adobe-result">
          已生成 <b>{result.filename}</b>（
          {Math.max(1, Math.round(result.size_bytes / 1024))} KB）。下载已开始；
          也可以
          <a
            href={adobeApi.downloadUrl(result.asset_id, result.filename)}
            download={result.filename}
          >
            重新下载
          </a>
          。
          {result.warnings.map((warning) => (
            <p key={warning} className="muted">
              {warning}
            </p>
          ))}
        </div>
      ) : null}
    </section>
  );
}
