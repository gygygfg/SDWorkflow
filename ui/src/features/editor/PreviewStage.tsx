import { useEffect, useRef } from 'react';

import type { Asset, TimelineClip } from '../../shared/api/types';

type Props = {
  asset: Asset | null;
  clip: TimelineClip | null;
  playheadMs: number;
  durationMs: number;
  playing: boolean;
  mode: 'timeline' | 'asset';
  onMode: (mode: 'timeline' | 'asset') => void;
  onTogglePlay: () => void;
  onSeek: (ms: number) => void;
  onOpenPhoto?: () => void;
  onAddClip?: () => void;
};

function timecode(ms: number) {
  const total = Math.max(0, Math.round(ms / 1000));
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
}

/** 预览：时间轴模式跟着播放头走，素材模式单独看素材。 */
export function PreviewStage({
  asset,
  clip,
  playheadMs,
  durationMs,
  playing,
  mode,
  onMode,
  onTogglePlay,
  onSeek,
  onOpenPhoto,
  onAddClip,
}: Props) {
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const clipStart = clip?.start_ms ?? 0;

  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    if (playing) {
      void video.play().catch(() => {});
    } else {
      video.pause();
    }
  }, [asset?.id, clip?.id, playing]);

  useEffect(() => {
    const video = videoRef.current;
    if (!video || playing) return;
    const target = mode === 'timeline' ? Math.max(0, (playheadMs - clipStart) / 1000) : 0;
    if (Number.isFinite(target) && Math.abs(video.currentTime - target) > 0.25) {
      video.currentTime = target;
    }
  }, [clipStart, mode, playheadMs, playing]);

  return (
    <section className="preview-stage panel">
      <header className="preview-head">
        <div className="preview-title">
          {clip ? clip.label || '时间轴片段' : asset?.rel_path.split('/').pop() ?? '预览'}
        </div>
        <div className="preview-tools">
          <span className="preview-mode-switch">
            <button
              className={mode === 'timeline' ? 'on' : ''}
              onClick={() => onMode('timeline')}
              disabled={!clip}
            >
              时间轴
            </button>
            <button
              className={mode === 'asset' ? 'on' : ''}
              onClick={() => onMode('asset')}
              disabled={!asset}
            >
              素材
            </button>
          </span>
          {asset && asset.kind !== 'text' ? (
            <button className="primary small" onClick={onAddClip} title="加入时间轴">
              加入时间轴
            </button>
          ) : null}
          {asset?.kind === 'image' ? (
            <button
              className="ghost small"
              onClick={onOpenPhoto}
              title="进入 P 图"
            >
              P 图
            </button>
          ) : null}
        </div>
      </header>

      <div className="preview-screen">
        {!asset ? (
          <div className="preview-hint">
            <b>点左边的素材开始编辑</b>
            <span>图片进 P 图，视频进时间轴</span>
          </div>
        ) : asset.kind === 'video' ? (
          <video
            key={asset.id}
            ref={videoRef}
            className="preview-media"
            src={`/api/v1/assets/${encodeURIComponent(asset.id)}/file`}
            muted
            playsInline
            controls={mode === 'asset'}
            onTimeUpdate={(event) => {
              if (mode !== 'timeline' || !playing) return;
              const next = clipStart + event.currentTarget.currentTime * 1000;
              if (next <= durationMs) onSeek(next);
            }}
            onEnded={() => {
              if (playing) onTogglePlay();
            }}
          />
        ) : asset.kind === 'image' ? (
          <img
            className="preview-media"
            src={`/api/v1/assets/${encodeURIComponent(asset.id)}/file`}
            alt={asset.rel_path}
          />
        ) : asset.kind === 'audio' ? (
          <div className="preview-hint">
            <b>音频素材</b>
            <span>{asset.rel_path.split('/').pop()}</span>
          </div>
        ) : (
          <div className="preview-hint">
            <b>文本素材</b>
            <span>{asset.rel_path.split('/').pop()}</span>
          </div>
        )}
        {clip ? <span className="preview-badge">{clip.label || '时间轴'}</span> : null}
      </div>

      <footer className="preview-controls">
        <button className="btn" onClick={onTogglePlay} disabled={!asset || asset.kind === 'image'}>
          {playing ? '暂停' : '播放'}
        </button>
        <span className="mono">
          {timecode(playheadMs)} / {timecode(durationMs)}
        </span>
        <span className="muted preview-clip">
          {clip ? `${clip.start_ms / 1000}s – ${(clip.start_ms + clip.duration_ms) / 1000}s` : '自由预览'}
        </span>
      </footer>
    </section>
  );
}
