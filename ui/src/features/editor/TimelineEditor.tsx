import { useEffect, useMemo, useRef, useState } from 'react';

import type { Asset, TimelineClip, TimelineDoc, TimelineTrack } from '../../shared/api/types';

type Props = {
  doc: TimelineDoc | null;
  assets: Asset[];
  playheadMs: number;
  setPlayhead: (ms: number) => void;
  selectedClipId: string | null;
  onSelectClip: (id: string | null) => void;
  addAsset: (asset: Asset, atMs: number, targetTrackId?: string) => void;
  updateClip: (clipId: string, patch: Partial<TimelineClip>, record?: boolean) => void;
  snapshot: () => void;
  splitAt: (clipId: string, atMs: number) => void;
  removeClip: (clipId: string) => void;
  addTrack: (kind: 'video' | 'audio') => void;
  addText: (text: string, atMs: number) => void;
  durationMs: number;
};

const TRACK_LABEL: Record<TimelineTrack['kind'], string> = {
  video: 'V',
  audio: 'A',
  text: 'T',
};

type Drag = {
  mode: 'move' | 'trim-l' | 'trim-r';
  clipId: string;
  startX: number;
  startMs: number;
  durationMs: number;
  snapTaken: boolean;
};

export function TimelineEditor({
  doc,
  assets,
  playheadMs,
  setPlayhead,
  selectedClipId,
  onSelectClip,
  addAsset,
  updateClip,
  snapshot,
  splitAt,
  removeClip,
  addTrack,
  addText,
  durationMs,
}: Props) {
  const [zoom, setZoom] = useState(1);
  const [drag, setDrag] = useState<Drag | null>(null);
  const [dragOver, setDragOver] = useState(false);
  const [subtitle, setSubtitle] = useState('');
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const dragRef = useRef<Drag | null>(null);
  dragRef.current = drag;

  const pps = 44 * zoom;
  const innerW = Math.max(360, (durationMs / 1000) * pps);
  const assetsById = useMemo(() => {
    const map = new Map<string, Asset>();
    for (const asset of assets) map.set(asset.id, asset);
    return map;
  }, [assets]);

  const snap = (ms: number) => Math.round(ms / 100) * 100;

  useEffect(() => {
    if (!drag) return;
    const onMove = (event: PointerEvent) => {
      const current = dragRef.current;
      if (!current) return;
      const dx = event.clientX - current.startX;
      if (!current.snapTaken && Math.abs(dx) > 2) {
        snapshot();
        current.snapTaken = true;
      }
      if (!current.snapTaken) return;
      const delta = (dx / pps) * 1000;
      if (current.mode === 'move') {
        updateClip(
          current.clipId,
          { start_ms: Math.max(0, snap(current.startMs + delta)) },
          false,
        );
      } else if (current.mode === 'trim-r') {
        const next = Math.max(100, snap(current.durationMs + delta));
        updateClip(current.clipId, { duration_ms: next }, false);
      } else {
        const end = current.startMs + current.durationMs;
        const nextStart = Math.min(end - 100, Math.max(0, snap(current.startMs + delta)));
        updateClip(
          current.clipId,
          { start_ms: nextStart, duration_ms: Math.max(100, end - nextStart) },
          false,
        );
      }
    };
    const onUp = () => setDrag(null);
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
    return () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
    };
  }, [drag, pps, snapshot, updateClip]);

  const ticks = [];
  const tickStep = zoom >= 2 ? 0.5 : zoom >= 1 ? 1 : 2;
  for (let second = 0; second <= durationMs / 1000 + tickStep; second += tickStep) {
    ticks.push(second);
  }

  const onDrop = (event: React.DragEvent) => {
    event.preventDefault();
    setDragOver(false);
    const id = event.dataTransfer.getData('text/asset-id');
    const asset = assetsById.get(id);
    if (asset) addAsset(asset, playheadMs);
  };

  return (
    <section className="timeline-editor panel">
      <header className="timeline-head">
        <div className="timeline-title">
          <b>时间轴</b>
          <span className="muted">
            {doc ? `${doc.tracks.reduce((n, t) => n + t.clips.length, 0)} 个片段` : '—'}
          </span>
        </div>
        <div className="timeline-tools">
          <button
            className="ghost small"
            onClick={() => addTrack('video')}
            title="新增叠加视频轨"
          >
            + 视频轨
          </button>
          <button
            className="ghost small"
            onClick={() => addTrack('audio')}
            title="新增音频轨"
          >
            + 音频轨
          </button>
          <input
            className="timeline-subtitle"
            value={subtitle}
            onChange={(event) => setSubtitle(event.target.value)}
            placeholder="字幕文本"
            aria-label="字幕文本"
            onKeyDown={(event) => {
              if (event.key === 'Enter' && subtitle.trim()) {
                addText(subtitle, playheadMs);
                setSubtitle('');
              }
            }}
          />
          <button
            className="ghost small"
            onClick={() => {
              if (!subtitle.trim()) return;
              addText(subtitle, playheadMs);
              setSubtitle('');
            }}
            disabled={!subtitle.trim()}
          >
            + 字幕
          </button>
          <span className="timeline-zoom">
            缩放
            <input
              type="range"
              min={0.5}
              max={3}
              step={0.1}
              value={zoom}
              aria-label="时间轴缩放"
              onChange={(event) => setZoom(Number(event.target.value))}
            />
          </span>
        </div>
      </header>

      <div
        className={`timeline-scroll${dragOver ? ' over' : ''}`}
        ref={scrollRef}
        onDragOver={(event) => {
          if (!event.dataTransfer.types.includes('text/asset-id')) return;
          event.preventDefault();
          event.dataTransfer.dropEffect = 'copy';
          setDragOver(true);
        }}
        onDragLeave={() => setDragOver(false)}
        onDrop={onDrop}
      >
        <div className="timeline-inner" style={{ width: innerW + 76 }}>
          <div
            className="timeline-ruler"
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              const x = event.clientX - rect.left;
              setPlayhead(snap(Math.max(0, (x / pps) * 1000)));
            }}
          >
            {ticks.map((second) => (
              <span
                key={second}
                className="timeline-tick"
                style={{ left: 76 + second * pps }}
              >
                {second.toFixed(second % 1 === 0 ? 0 : 1)}s
              </span>
            ))}
          </div>

          {(doc?.tracks ?? []).map((track) => (
            <div className="timeline-row" key={track.id}>
              <div className="timeline-track-label">
                <b>{TRACK_LABEL[track.kind]}</b>
                <span>
                  {track.kind === 'text' ? '字幕' : track.kind === 'audio' ? '音频' : track.id}
                </span>
              </div>
              <div
                className="timeline-lane"
                onClick={(event) => {
                  const rect = event.currentTarget.getBoundingClientRect();
                  const x = event.clientX - rect.left;
                  setPlayhead(snap(Math.max(0, (x / pps) * 1000)));
                  onSelectClip(null);
                }}
              >
                {track.clips.map((clip) => {
                  const asset = clip.asset_id ? assetsById.get(clip.asset_id) : undefined;
                  return (
                    <div
                      key={clip.id}
                      className={`timeline-clip ${track.kind}${
                        selectedClipId === clip.id ? ' on' : ''
                      }`}
                      style={{
                        left: (clip.start_ms / 1000) * pps,
                        width: Math.max(16, (clip.duration_ms / 1000) * pps),
                      }}
                      onClick={(event) => {
                        event.stopPropagation();
                        onSelectClip(clip.id);
                      }}
                      onPointerDown={(event) => {
                        event.stopPropagation();
                        onSelectClip(clip.id);
                        const target = event.target as HTMLElement;
                        const mode = target.dataset.edge === 'l'
                          ? 'trim-l'
                          : target.dataset.edge === 'r'
                            ? 'trim-r'
                            : 'move';
                        setDrag({
                          mode,
                          clipId: clip.id,
                          startX: event.clientX,
                          startMs: clip.start_ms,
                          durationMs: clip.duration_ms,
                          snapTaken: false,
                        });
                      }}
                      onDoubleClick={() => splitAt(clip.id, playheadMs)}
                      title="拖动移动 · 拖两端修剪 · 双击在播放头分割"
                    >
                      {asset && asset.kind === 'image' ? (
                        <img
                          className="clip-thumb"
                          src={`/api/v1/assets/${encodeURIComponent(asset.id)}/thumb?w=160`}
                          alt=""
                          draggable={false}
                        />
                      ) : (
                        <span className="clip-thumb placeholder">
                          {asset?.kind === 'audio'
                            ? 'AUD'
                            : asset?.kind === 'video'
                              ? '▶'
                              : ''}
                        </span>
                      )}
                      <span className="clip-label">{clip.label || clip.text || '片段'}</span>
                      <span className="clip-edge l" data-edge="l" />
                      <span className="clip-edge r" data-edge="r" />
                    </div>
                  );
                })}
              </div>
            </div>
          ))}

          <div
            className="timeline-playhead"
            style={{ left: 76 + (playheadMs / 1000) * pps }}
          >
            <i />
          </div>
        </div>
      </div>

      {dragOver ? <div className="timeline-drop-hint">松手加入时间轴</div> : null}

      {selectedClipId ? (
        <ClipInspector
          doc={doc}
          clipId={selectedClipId}
          updateClip={updateClip}
          removeClip={removeClip}
          splitAt={splitAt}
          playheadMs={playheadMs}
        />
      ) : null}
    </section>
  );
}

function ClipInspector({
  doc,
  clipId,
  updateClip,
  removeClip,
  splitAt,
  playheadMs,
}: {
  doc: TimelineDoc | null;
  clipId: string;
  updateClip: (clipId: string, patch: Partial<TimelineClip>, record?: boolean) => void;
  removeClip: (clipId: string) => void;
  splitAt: (clipId: string, atMs: number) => void;
  playheadMs: number;
}) {
  const found = findClip(doc, clipId);
  if (!found) return null;
  const { track, clip } = found;
  return (
    <footer className="clip-inspector">
      <span className="muted">{track.id}</span>
      <label>
        起点
        <input
          type="number"
          min={0}
          step={0.1}
          value={(clip.start_ms / 1000).toFixed(1)}
          onChange={(event) =>
            updateClip(clip.id, {
              start_ms: Math.max(0, Math.round(Number(event.target.value) * 1000)),
            })
          }
        />
        s
      </label>
      <label>
        时长
        <input
          type="number"
          min={0.1}
          step={0.1}
          value={(clip.duration_ms / 1000).toFixed(1)}
          onChange={(event) =>
            updateClip(clip.id, {
              duration_ms: Math.max(100, Math.round(Number(event.target.value) * 1000)),
            })
          }
        />
        s
      </label>
      {track.kind === 'text' ? (
        <label className="clip-inspector-text">
          文本
          <input
            value={clip.text ?? ''}
            onChange={(event) => updateClip(clip.id, { text: event.target.value })}
          />
        </label>
      ) : (
        <>
        {(() => {
          const base = doc?.tracks.find((item) => item.kind === 'video')?.id;
          if (track.kind !== 'video' || track.id === base) return null;
          const transform = {
            x: clip.transform?.x ?? 0,
            y: clip.transform?.y ?? 0,
            scale: clip.transform?.scale ?? 1,
            opacity: clip.transform?.opacity ?? 1,
          };
          const set = (patch: Partial<typeof transform>) =>
            updateClip(clip.id, { transform: { ...transform, ...patch } });
          return (
            <>
              <label>
                缩放 {transform.scale.toFixed(2)}
                <input
                  type="range"
                  min={0.05}
                  max={1}
                  step={0.05}
                  value={transform.scale}
                  onChange={(event) => set({ scale: Number(event.target.value) })}
                />
              </label>
              <label>
                横向 {transform.x.toFixed(2)}
                <input
                  type="range"
                  min={-1}
                  max={1}
                  step={0.05}
                  value={transform.x}
                  onChange={(event) => set({ x: Number(event.target.value) })}
                />
              </label>
              <label>
                纵向 {transform.y.toFixed(2)}
                <input
                  type="range"
                  min={-1}
                  max={1}
                  step={0.05}
                  value={transform.y}
                  onChange={(event) => set({ y: Number(event.target.value) })}
                />
              </label>
              <label>
                不透明度 {transform.opacity.toFixed(2)}
                <input
                  type="range"
                  min={0}
                  max={1}
                  step={0.05}
                  value={transform.opacity}
                  onChange={(event) => set({ opacity: Number(event.target.value) })}
                />
              </label>
            </>
          );
        })()}
        <label>
          转场
          <select
            value={clip.transition?.kind ?? 'cut'}
            onChange={(event) => {
              const kind = event.target.value as 'cut' | 'fade' | 'dissolve';
              updateClip(clip.id, {
                transition:
                  kind === 'cut'
                    ? undefined
                    : { kind, duration_ms: Math.min(300, clip.duration_ms) },
              });
            }}
          >
            <option value="cut">硬切</option>
            <option value="fade">淡入淡出</option>
            <option value="dissolve">叠化</option>
          </select>
        </label>
        </>
      )}
      <button className="ghost small" onClick={() => splitAt(clip.id, playheadMs)}>
        分割
      </button>
      <button className="ghost small danger-text" onClick={() => removeClip(clip.id)}>
        删除
      </button>
    </footer>
  );
}

function findClip(
  doc: TimelineDoc | null,
  clipId: string,
): { track: TimelineTrack; clip: TimelineClip } | null {
  for (const track of doc?.tracks ?? []) {
    const clip = track.clips.find((item) => item.id === clipId);
    if (clip) return { track, clip };
  }
  return null;
}
