import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useMemo, useState } from 'react';

import { AssetSidebar } from './AssetSidebar';
import { PreviewStage } from './PreviewStage';
import { TimelineEditor } from './TimelineEditor';
import { PhotoEditor, type PhotoAsset } from '../photo/PhotoEditor';
import { useTimeline } from './useTimeline';
import { adobeApi } from '../../shared/api/adobe';
import { projectsApi } from '../../shared/api/projects';
import { isExternalFileDrag } from '../../shared/dnd';
import { ProjectsSidebar } from '../projects/ProjectsSidebar';
import { workflowsApi } from '../../shared/api/workflows';
import { WorkflowInputEditor } from '../workflows/WorkflowInputEditor';
import type { Asset } from '../../shared/api/types';

type Props = {
  projectId: string | null;
  onSelectProject: (id: string) => void;
  onGoConfig: () => void;
  focusAssetId?: string | null;
  onFocusConsumed?: () => void;
};

/** 剪辑：左素材，中上预览 + 中下时间轴，右 Agent 由壳层渲染。 */
export function EditorDesk({
  projectId,
  onSelectProject,
  onGoConfig,
  focusAssetId,
  onFocusConsumed,
}: Props) {
  const queryClient = useQueryClient();
  const [dropping, setDropping] = useState(false);
  const [selectedAssetId, setSelectedAssetId] = useState<string | null>(null);
  const [playheadMs, setPlayheadMs] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [mode, setMode] = useState<'timeline' | 'asset'>('timeline');
  const [selectedClipId, setSelectedClipId] = useState<string | null>(null);
  const [targetTrackId, setTargetTrackId] = useState<string>('');
  const [photoAsset, setPhotoAsset] = useState<PhotoAsset | null>(null);
  const [photoToast, setPhotoToast] = useState<string | null>(null);

  const project = useQuery({
    queryKey: ['project', projectId],
    enabled: !!projectId,
    queryFn: () => projectsApi.get(projectId!),
  });
  const assetsQuery = useQuery({
    queryKey: ['assets', projectId],
    enabled: !!projectId,
    queryFn: () => projectsApi.assets(projectId!, 200),
  });
  const timeline = useTimeline(projectId);
  const assets = assetsQuery.data?.data ?? [];
  const videoTracks = timeline.doc?.tracks.filter((track) => track.kind === 'video') ?? [];

  useEffect(() => {
    setSelectedAssetId(null);
    setPlayheadMs(0);
    setPlaying(false);
    setSelectedClipId(null);
    setPhotoAsset(null);
  }, [projectId]);

  const selectedAsset = assets.find((asset) => asset.id === selectedAssetId) ?? null;

  // 文件页点「最近素材」跳过来：等素材列表加载完再选中目标，避免被首屏 effect 清掉。
  useEffect(() => {
    if (!focusAssetId) return;
    const target = assets.find((asset) => asset.id === focusAssetId);
    if (!target) return;
    setSelectedAssetId(target.id);
    setMode('asset');
    setPhotoAsset(null);
    if (target.rel_path.toLowerCase().endsWith('.psd')) {
      void openPsd(target);
    }
    onFocusConsumed?.();
  }, [assets, focusAssetId, onFocusConsumed]);

  const activeClip = useMemo(() => {
    if (!timeline.doc) return null;
    for (const track of timeline.doc.tracks) {
      const hit = track.clips.find(
        (clip) =>
          playheadMs >= clip.start_ms &&
          playheadMs < clip.start_ms + clip.duration_ms,
      );
      if (hit) return hit;
    }
    return null;
  }, [playheadMs, timeline.doc]);

  const clipAsset = activeClip?.asset_id
    ? assets.find((asset) => asset.id === activeClip.asset_id) ?? null
    : null;
  const previewAsset = mode === 'asset' ? selectedAsset : clipAsset ?? selectedAsset;
  const previewClip = mode === 'timeline' ? activeClip : null;

  const hasVideo =
    mode === 'timeline' &&
    clipAsset?.kind === 'video' &&
    activeClip !== null;

  useEffect(() => {
    if (!playing || hasVideo) return;
    const timer = window.setInterval(() => {
      setPlayheadMs((current) => {
        const next = current + 100;
        if (next >= timeline.durationMs) {
          setPlaying(false);
          return 0;
        }
        return next;
      });
    }, 100);
    return () => window.clearInterval(timer);
  }, [hasVideo, playing, timeline.durationMs]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
        event.preventDefault();
        if (timeline.dirty) timeline.save.mutate();
        return;
      }
      const target = event.target as HTMLElement | null;
      if (target && ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName)) return;
      if (target?.isContentEditable) return;
      if (event.code === 'Space') {
        // 焦点在按钮/链接上时交给控件自己处理，避免和播放按钮各切换一次。
        if (target?.closest('button, a, [role="button"]')) return;
        event.preventDefault();
        setPlaying((value) => !value);
      }
      if (event.key === 'Backspace' || event.key === 'Delete') {
        if (target?.closest('button, a, [role="button"]')) return;
        if (selectedClipId) timeline.removeClip(selectedClipId);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [selectedClipId, timeline]);

  const openPsd = async (asset: Asset) => {
    setSelectedAssetId(asset.id);
    setMode('asset');
    setPlaying(false);
    try {
      const response = await adobeApi.document(asset.id);
      const doc = response.data;
      if (doc.format !== 'psd' || doc.layers.length === 0) {
        setPhotoAsset(null);
        return;
      }
      setPhotoAsset({
        asset_id: asset.id,
        kind: 'image',
        rel_path: asset.rel_path,
        psd: {
          previewUrl: adobeApi.previewUrl(asset.id),
          docWidth: doc.width,
          docHeight: doc.height,
          layers: doc.layers.map((layer) => ({
            name: layer.name,
            visible: layer.visible,
            opacity: layer.opacity,
            blend: layer.blend,
            left: layer.left,
            top: layer.top,
            pngUrl: adobeApi.layerUrl(asset.id, layer.index),
          })),
        },
      });
    } catch {
      setPhotoAsset(null);
    }
  };

  const openAsset = (asset: Asset) => {
    setSelectedAssetId(asset.id);
    setMode('asset');
    if (asset.kind === 'video') setPlaying(false);
    if (asset.rel_path.toLowerCase().endsWith('.psd')) {
      void openPsd(asset);
      return;
    }
    if (asset.kind === 'image') {
      setPhotoAsset({ asset_id: asset.id, kind: asset.kind, rel_path: asset.rel_path });
    }
  };

  const openPhoto = () => {
    if (!selectedAsset || selectedAsset.kind !== 'image') return;
    setPhotoAsset({
      asset_id: selectedAsset.id,
      kind: selectedAsset.kind,
      rel_path: selectedAsset.rel_path,
    });
  };

  if (!projectId) {
    // 还没进工程时左栏就是工程列表；选中后自然切成素材库。
    return (
      <>
        <ProjectsSidebar selectedId={null} onSelect={onSelectProject} />
        <main
        className={`content editor-content${dropping ? ' drop-active' : ''}`}
        onDragOver={(event) => {
          if (!isExternalFileDrag(event.dataTransfer)) return;
          event.preventDefault();
          if (event.dataTransfer) event.dataTransfer.dropEffect = 'copy';
          setDropping(true);
        }}
        onDragLeave={(event) => {
          const next = event.relatedTarget as Node | null;
          if (!next || !event.currentTarget.contains(next)) setDropping(false);
        }}
        onDrop={(event) => {
          if (!isExternalFileDrag(event.dataTransfer)) return;
          event.preventDefault();
          setDropping(false);
          // 上传统一由 App 的全窗口 drop 处理，避免并发重复导入。
        }}
      >
          <div className="main empty">
            <div>
              <h1>从一个工程开始</h1>
              <p className="muted">
                在左侧新建或导入工程；进入后左栏会变成素材库，中间是预览和时间轴。
              </p>
            </div>
          </div>
        </main>
      </>
    );
  }

  return (
    <>
      <AssetSidebar
        projectId={projectId}
        selectedId={selectedAssetId}
        onSelect={(id) => {
          setSelectedAssetId(id);
          setMode('timeline');
        }}
        onOpen={openAsset}
      />

      <main className="content editor-content">
        <header className="editor-bar">
          <span className="editor-project">
            {project.data?.data.name ?? '…'}
            <em>revision {timeline.revision}</em>
            {timeline.dirty ? <b className="dirty">未保存</b> : null}
          </span>
          {photoAsset ? (
            <button
              className="ghost small photo-close"
              onClick={() => setPhotoAsset(null)}
            >
              ← 回剪辑
            </button>
          ) : null}
          <button
            className="ghost small"
            data-testid="editor-undo"
            onClick={timeline.undo}
            disabled={!timeline.canUndo}
            title="撤销"
          >
            ↶
          </button>
          <button
            className="ghost small"
            data-testid="editor-redo"
            onClick={timeline.redo}
            disabled={!timeline.canRedo}
            title="重做"
          >
            ↷
          </button>
          <button
            className="ghost small"
            data-testid="editor-split"
            onClick={() => {
              if (selectedClipId) timeline.splitAt(selectedClipId, playheadMs);
            }}
            disabled={!selectedClipId}
            title="在播放头分割"
          >
            分割
          </button>
          <button
            className="ghost small"
            data-testid="editor-delete"
            onClick={() => {
              if (selectedClipId) timeline.removeClip(selectedClipId);
            }}
            disabled={!selectedClipId}
            title="删除选中片段"
          >
            删除
          </button>
          <select
            className="branch-select"
            aria-label="落位轨道"
            value={targetTrackId}
            onChange={(event) => setTargetTrackId(event.target.value)}
            disabled={videoTracks.length === 0}
          >
            <option value="">主轨</option>
            {videoTracks.slice(1).map((track, index) => (
              <option key={track.id} value={track.id}>
                叠加轨 {index + 1}
              </option>
            ))}
          </select>
          <span className="badge" aria-label="当前分支">
            当前 {timeline.currentBranch?.name ?? '…'}
          </span>
          <select
            className="branch-select"
            aria-label="选择分支"
            value={timeline.branchId ?? ''}
            onChange={(event) => void timeline.requestSwitch(event.target.value)}
            disabled={!timeline.branchId || timeline.switchBranch.isPending}
          >
            {timeline.branches.map((branch) => (
              <option key={branch.id} value={branch.id}>
                {branch.name}
              </option>
            ))}
          </select>
          <input
            className="branch-name"
            aria-label="新分支名"
            value={timeline.branchName}
            onChange={(event) => timeline.setBranchName(event.target.value)}
            placeholder="新分支名"
            maxLength={64}
          />
          <button
            className="ghost small"
            onClick={() => timeline.createBranch.mutate()}
            disabled={!timeline.branchName.trim() || timeline.createBranch.isPending}
          >
            新建分支
          </button>
          {timeline.createBranch.error instanceof Error ? (
            <span className="form-error">{timeline.createBranch.error.message}</span>
          ) : null}
          <div className="spacer" />
          <button className="ghost small" onClick={onGoConfig}>
            配置
          </button>
          <button
            className="primary small"
            data-testid="editor-save"
            onClick={() => timeline.save.mutate()}
            disabled={!timeline.dirty || timeline.save.isPending}
          >
            {timeline.save.isPending ? '保存中…' : '保存'}
          </button>
          <GenerateButton projectId={projectId} onGoConfig={onGoConfig} />
        </header>

        {timeline.timeline.isError ? (
          <p className="form-error">时间轴加载失败</p>
        ) : null}
        {timeline.save.error instanceof Error ? (
          <p className="form-error">{timeline.save.error.message}</p>
        ) : null}

        {photoAsset ? (
          <div className="photo-wrap">
            <PhotoEditor
              projectId={projectId}
              asset={photoAsset}
              onSaved={() => {
                void queryClient.invalidateQueries({ queryKey: ['assets', projectId] });
                void queryClient.invalidateQueries({ queryKey: ['review-summary', projectId] });
                void queryClient.invalidateQueries({ queryKey: ['branch-assets', projectId] });
              }}
              say={setPhotoToast}
              onBack={() => setPhotoAsset(null)}
            />
            {photoToast ? <div className="photo-toast">{photoToast}</div> : null}
          </div>
        ) : (
          <>
            <PreviewStage
              asset={previewAsset}
              clip={previewClip}
              playheadMs={playheadMs}
              durationMs={timeline.durationMs}
              playing={playing}
              mode={mode}
              onMode={setMode}
              onTogglePlay={() => setPlaying((value) => !value)}
              onSeek={setPlayheadMs}
              onOpenPhoto={openPhoto}
              onAddClip={() => {
                if (selectedAsset) {
                  timeline.addAsset(selectedAsset, playheadMs, targetTrackId || undefined);
                }
              }}
            />

            {dropping ? <div className="editor-drop-hint">松开导入素材</div> : null}
            <TimelineEditor
              doc={timeline.doc}
              assets={assets}
              playheadMs={playheadMs}
              setPlayhead={setPlayheadMs}
              selectedClipId={selectedClipId}
              onSelectClip={setSelectedClipId}
              addAsset={timeline.addAsset}
              updateClip={timeline.updateClip}
              snapshot={timeline.snapshot}
              splitAt={timeline.splitAt}
              removeClip={timeline.removeClip}
              addTrack={timeline.addTrack}
              addText={timeline.addText}
              durationMs={timeline.durationMs}
            />
          </>
        )}
      </main>
    </>
  );
}

function GenerateButton({ projectId, onGoConfig }: { projectId: string; onGoConfig: () => void }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <button
        className="small generate-btn"
        data-testid="editor-generate"
        onClick={() => setOpen(true)}
      >
        生成
      </button>
      {open ? (
        <GenerateDialog
          projectId={projectId}
          onClose={() => setOpen(false)}
          onGoConfig={() => {
            setOpen(false);
            onGoConfig();
          }}
        />
      ) : null}
    </>
  );
}

function GenerateDialog({
  projectId,
  onClose,
  onGoConfig,
}: {
  projectId: string;
  onClose: () => void;
  onGoConfig: () => void;
}) {
  const [selected, setSelected] = useState<string | null>(null);
  const [input, setInput] = useState('{}');
  const [message, setMessage] = useState<string | null>(null);

  const workflows = useQuery({
    queryKey: ['workflows', projectId],
    queryFn: () => workflowsApi.list(projectId, 50),
  });
  const rows = workflows.data?.data ?? [];
  const active = rows.find((item) => item.id === selected) ?? rows[0] ?? null;

  const run = useMutation({
    mutationFn: () => {
      if (!active) throw new Error('还没有工作流');
      return workflowsApi.startRun(active.id, JSON.parse(input));
    },
    onSuccess: () => setMessage('已排队运行，去「任务」查看进度。'),
    onError: (error) => setMessage(error instanceof Error ? error.message : '运行失败'),
  });

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal generate-modal" onClick={(event) => event.stopPropagation()}>
        <header className="modal-head">
          <b>生成</b>
          <button className="ghost small" onClick={onClose}>
            ×
          </button>
        </header>
        {rows.length === 0 ? (
          <div className="modal-body">
            <p className="muted">这个工程还没有工作流。</p>
            <button className="primary" onClick={onGoConfig}>
              去配置新建工作流
            </button>
          </div>
        ) : (
          <div className="modal-body">
            <label>
              工作流
              <select
                value={active?.id ?? ''}
                onChange={(event) => setSelected(event.target.value)}
              >
                {rows.map((item) => (
                  <option key={item.id} value={item.id}>
                    {item.name}
                  </option>
                ))}
              </select>
            </label>
            <div className="workflow-run-input">
              <span className="muted">运行输入</span>
              <WorkflowInputEditor value={input} onChange={setInput} />
            </div>
            <div className="modal-actions">
              <button
                className="primary"
                onClick={() => {
                  try {
                    JSON.parse(input);
                  } catch {
                    setMessage('输入不是合法 JSON');
                    return;
                  }
                  run.mutate();
                }}
                disabled={!active || run.isPending}
              >
                {run.isPending ? '提交中…' : '运行工作流'}
              </button>
              <button className="ghost" onClick={onGoConfig}>
                编辑工作流
              </button>
            </div>
            {message ? <p className="muted">{message}</p> : null}
          </div>
        )}
      </div>
    </div>
  );
}
