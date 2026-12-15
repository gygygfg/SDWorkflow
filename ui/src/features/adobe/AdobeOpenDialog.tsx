import { useEffect, useMemo, useState } from 'react';

import {
  adobeApi,
  adobeFormatLabel,
  type AdobeDocument,
  type AdobeImportResult,
} from '../../shared/api/adobe';

type Props = {
  projectId: string;
  file: File;
  onClose: () => void;
  /** PSD：在 P 图里打开 */
  onOpenPhoto: (assetId: string) => void;
  /** PR/FLA：导入成新分支后跳到剪辑 */
  onImported: (result: AdobeImportResult) => void;
};

/**
 * 「打开 Adobe 工程」：上传后展示解析结果，再决定在 P 图编辑还是导入成时间轴分支。
 * 解析失败不影响原文件已经落在素材库里的那一行。
 */
export function AdobeOpenDialog({ projectId, file, onClose, onOpenPhoto, onImported }: Props) {
  const [doc, setDoc] = useState<AdobeDocument | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [sequence, setSequence] = useState(0);
  const [branchName, setBranchName] = useState('');
  const [importing, setImporting] = useState(false);
  const [result, setResult] = useState<AdobeImportResult | null>(null);

  useEffect(() => {
    let alive = true;
    setDoc(null);
    setError(null);
    setResult(null);
    setSequence(0);
    adobeApi
      .open(projectId, file)
      .then((response) => {
        if (!alive) return;
        setDoc(response.data);
        setBranchName(`${file.name.replace(/\.[^.]+$/, '')} · 导入`);
      })
      .catch((reason: unknown) => {
        if (!alive) return;
        setError(reason instanceof Error ? reason.message : '打开工程失败');
      });
    return () => {
      alive = false;
    };
  }, [projectId, file]);

  const warnings = useMemo(() => doc?.warnings ?? [], [doc]);
  const isPsd = doc?.format === 'psd';
  const canImport = doc?.format === 'fla' || doc?.format === 'prproj';

  const importNow = async () => {
    if (!doc) return;
    setImporting(true);
    try {
      const response = await adobeApi.importTimeline(doc.asset_id, {
        sequence_index: sequence,
        branch_name: branchName.trim() || null,
      });
      setResult(response.data);
      onImported(response.data);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : '导入失败');
    } finally {
      setImporting(false);
    }
  };

  return (
    <div className="modal-backdrop" role="dialog" aria-modal="true">
      <div className="generate-modal adobe-modal" data-testid="adobe-open-dialog">
        <div className="modal-head">
          <h2>打开 Adobe 工程</h2>
          <button className="ghost small" onClick={onClose} aria-label="关闭">
            ×
          </button>
        </div>
        <div className="modal-body">
          <p className="muted adobe-file">
            {file.name} · {Math.max(1, Math.round(file.size / 1024))} KB
          </p>
          {error ? <p className="form-error">{error}</p> : null}
          {!doc && !error ? <p className="muted">解析中…</p> : null}

          {doc ? (
            <>
              <div className="adobe-summary">
                <span className="badge">{adobeFormatLabel(doc.format)}</span>
                <span>
                  {doc.width} × {doc.height}
                  {doc.fps ? ` · ${doc.fps.toFixed(2)} fps` : ''}
                </span>
                {isPsd ? <span>{doc.layer_count} 个可编辑图层</span> : null}
                {doc.format === 'fla' ? (
                  <span>
                    {doc.clips.length} 个位图帧 · {doc.bitmaps.length} 个库位图
                  </span>
                ) : null}
                {doc.format === 'prproj' ? (
                  <span>
                    {doc.sequences.length} 个序列 ·{' '}
                    {doc.sequences.reduce((sum, item) => sum + item.clip_count, 0)} 个片段
                  </span>
                ) : null}
              </div>

              {isPsd ? (
                <div className="adobe-note">
                  图层会带名字、可见性、不透明度和混合模式进 P 图；文字层/调整层/智能对象
                  没有像素，会被跳过。保存时用「文件 → 保存为 PSD」写回真正的分层 PSD。
                </div>
              ) : null}

              {doc.format === 'prproj' ? (
                <label className="field">
                  序列
                  <select
                    value={sequence}
                    onChange={(event) => setSequence(Number(event.target.value))}
                  >
                    {doc.sequences.map((item) => (
                      <option key={item.index} value={item.index}>
                        {item.name} · {item.clip_count} 片段 · {item.track_count} 轨
                      </option>
                    ))}
                  </select>
                </label>
              ) : null}

              {canImport ? (
                <label className="field">
                  分支名称
                  <input
                    value={branchName}
                    onChange={(event) => setBranchName(event.target.value)}
                    placeholder="导入后作为新分支"
                  />
                </label>
              ) : null}

              {doc.format === 'prproj' && doc.media_paths.length > 0 ? (
                <details className="adobe-media">
                  <summary>引用的媒体文件（{doc.media_paths.length}）</summary>
                  <ul>
                    {doc.media_paths.slice(0, 20).map((path) => (
                      <li key={path}>{path}</li>
                    ))}
                  </ul>
                  <p className="muted">
                    这些是原工程里的本机路径。先把对应文件拖进素材库，再执行导入，
                    剪辑片段会自动绑定同名素材；没绑定的片段仍然保留轨道和时长。
                  </p>
                </details>
              ) : null}

              {warnings.length > 0 ? (
                <ul className="adobe-warnings">
                  {warnings.map((warning) => (
                    <li key={warning}>{warning}</li>
                  ))}
                </ul>
              ) : null}

              {result ? (
                <div className="adobe-result">
                  已导入分支「{result.branch_name}」：{result.track_count} 轨 /{' '}
                  {result.clip_count} 片段
                  {result.warnings.map((warning) => (
                    <p key={warning} className="muted">
                      {warning}
                    </p>
                  ))}
                </div>
              ) : null}
            </>
          ) : null}
        </div>
        <div className="modal-actions">
          <button className="ghost" onClick={onClose}>
            {result ? '关闭' : '取消'}
          </button>
          {doc && isPsd && doc.layer_count > 0 ? (
            <button
              className="primary"
              data-testid="adobe-open-photo"
              onClick={() => onOpenPhoto(doc.asset_id)}
            >
              在 P 图中编辑
            </button>
          ) : null}
          {doc && canImport && !result ? (
            <button
              className="primary"
              data-testid="adobe-import-branch"
              onClick={() => void importNow()}
              disabled={importing}
            >
              {importing ? '导入中…' : '导入为新分支'}
            </button>
          ) : null}
          {result ? (
            <button className="primary" onClick={onClose}>
              去剪辑查看
            </button>
          ) : null}
        </div>
      </div>
    </div>
  );
}
