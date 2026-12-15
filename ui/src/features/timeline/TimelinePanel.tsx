import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useState } from 'react';

import { ApiError } from '../../shared/api/client';
import { branchesApi } from '../../shared/api/branches';
import { projectsApi } from '../../shared/api/projects';
import { timelineApi } from '../../shared/api/timeline';
import type {
  Asset,
  ClipTransform,
  TimelineClip,
  TimelineDoc,
  TimelineTrack,
  TransitionKind,
} from '../../shared/api/types';

const DEFAULT_CLIP_MS = 3000;
const DEFAULT_TRANSITION_MS = 300;

function trackFor(doc: TimelineDoc, kind: TimelineTrack['kind']): TimelineTrack {
  const existing = doc.tracks.find((track) => track.kind === kind);
  if (existing) return existing;
  const track: TimelineTrack = {
    id: kind === 'video' ? 'v1' : kind === 'audio' ? 'a1' : 't1',
    kind,
    clips: [],
  };
  doc.tracks.push(track);
  return track;
}

function videoTracksOf(doc: TimelineDoc): TimelineTrack[] {
  return doc.tracks.filter((track) => track.kind === 'video');
}

const DEFAULT_TRANSFORM: ClipTransform = {
  x: 0,
  y: 0,
  scale: 0.5,
  opacity: 1,
};

type ResolvedTransform = {
  x: number;
  y: number;
  scale: number;
  opacity: number;
};

function transformOf(clip: TimelineClip): ResolvedTransform {
  return {
    x: clip.transform?.x ?? 0,
    y: clip.transform?.y ?? 0,
    scale: clip.transform?.scale ?? 1,
    opacity: clip.transform?.opacity ?? 1,
  };
}

function endOf(track: TimelineTrack): number {
  return track.clips.reduce(
    (max, clip) => Math.max(max, clip.start_ms + clip.duration_ms),
    0,
  );
}

export function TimelinePanel({ projectId }: { projectId: string }) {
  const queryClient = useQueryClient();
  const [doc, setDoc] = useState<TimelineDoc | null>(null);
  const [subtitle, setSubtitle] = useState('');
  const [targetTrackId, setTargetTrackId] = useState<string | null>(null);
  const [branchName, setBranchName] = useState('');

  const branches = useQuery({
    queryKey: ['branches', projectId],
    queryFn: () => branchesApi.list(projectId),
  });
  const currentBranch = branches.data?.data.find((branch) => branch.is_current);
  const branchId = currentBranch?.id;

  const timeline = useQuery({
    queryKey: ['timeline', projectId, branchId],
    queryFn: () => timelineApi.get(projectId, branchId!),
    enabled: !!branchId,
  });

  const assets = useQuery({
    queryKey: ['assets', projectId],
    queryFn: () => projectsApi.assets(projectId, 100),
  });

  // 切分支时先清空本地草稿，避免把上一个分支的文档画到新分支上。
  useEffect(() => {
    setDoc(null);
  }, [branchId]);

  useEffect(() => {
    if (timeline.data) setDoc(timeline.data.data.doc);
  }, [timeline.data]);

  const save = useMutation({
    mutationFn: () => {
      if (!doc || !timeline.data || !branchId) {
        throw new Error('时间轴还没有加载完成');
      }
      return timelineApi.save(
        projectId,
        branchId,
        doc,
        timeline.data.data.revision,
      );
    },
    onSuccess: (result) => {
      setDoc(result.data.doc);
      void queryClient.invalidateQueries({
        queryKey: ['timeline', projectId, branchId],
      });
      void queryClient.invalidateQueries({
        queryKey: ['export-check', projectId],
      });
    },
  });

  const switchBranch = useMutation({
    mutationFn: (target: string) => branchesApi.setCurrent(projectId, target),
    onSuccess: () => {
      setDoc(null);
      void queryClient.invalidateQueries({ queryKey: ['branches', projectId] });
      void queryClient.invalidateQueries({ queryKey: ['timeline', projectId] });
      void queryClient.invalidateQueries({
        queryKey: ['export-check', projectId],
      });
    },
  });

  const createBranch = useMutation({
    mutationFn: () =>
      branchesApi.create(projectId, {
        name: branchName.trim(),
        parent_branch_id: branchId,
        copy_timeline: true,
      }),
    onSuccess: () => {
      setBranchName('');
      void queryClient.invalidateQueries({ queryKey: ['branches', projectId] });
    },
  });

  const dirty =
    !!doc &&
    !!timeline.data &&
    JSON.stringify(doc) !== JSON.stringify(timeline.data.data.doc);

  const requestSwitch = async (target: string) => {
    if (!branchId || target === branchId) return;
    try {
      if (dirty && doc) {
        if (!window.confirm('当前分支有未保存修改，先保存再切换？')) return;
        await save.mutateAsync();
      }
      await switchBranch.mutateAsync(target);
    } catch {
      // 错误由 save/switchBranch 的 error 状态展示。
    }
  };

  const edit = (fn: (next: TimelineDoc) => void) => {
    const current = doc ?? timeline.data?.data.doc;
    if (!current) return;
    const next: TimelineDoc = {
      ...current,
      tracks: current.tracks.map((track) => ({
        ...track,
        clips: track.clips.map((clip) => ({ ...clip })),
      })),
    };
    fn(next);
    setDoc(next);
  };

  const addAsset = (asset: Asset) => {
    if (asset.kind !== 'image' && asset.kind !== 'video' && asset.kind !== 'audio') {
      return;
    }
    edit((next) => {
      const kind = asset.kind === 'audio' ? 'audio' : 'video';
      const target =
        kind === 'video' && targetTrackId
          ? next.tracks.find(
              (track) => track.kind === 'video' && track.id === targetTrackId,
            )
          : undefined;
      const track = target ?? trackFor(next, kind);
      const overlay = kind === 'video' && track !== videoTracksOf(next)[0];
      track.clips.push({
        id: `clip_${crypto.randomUUID()}`,
        asset_id: asset.id,
        start_ms: endOf(track),
        duration_ms: DEFAULT_CLIP_MS,
        label: asset.rel_path.split('/').pop() ?? asset.rel_path,
        ...(overlay ? { transform: { ...DEFAULT_TRANSFORM } } : {}),
      });
    });
  };

  const addOverlayTrack = () => {
    let created: string | null = null;
    edit((next) => {
      const count = videoTracksOf(next).length;
      const id = `v${count + 1}`;
      next.tracks.push({ id, kind: 'video', clips: [] });
      created = id;
    });
    if (created) setTargetTrackId(created);
  };

  const addSubtitle = () => {
    const text = subtitle.trim();
    if (!text) return;
    edit((next) => {
      const track = trackFor(next, 'text');
      track.clips.push({
        id: `clip_${crypto.randomUUID()}`,
        asset_id: null,
        start_ms: endOf(track),
        duration_ms: DEFAULT_CLIP_MS,
        label: text,
        text,
      });
    });
    setSubtitle('');
  };

  const updateClip = (clipId: string, patch: Partial<TimelineClip>) => {
    edit((next) => {
      for (const track of next.tracks) {
        const clip = track.clips.find((item) => item.id === clipId);
        if (!clip) continue;
        Object.assign(clip, patch);
        if (clip.transition && clip.transition.duration_ms > clip.duration_ms) {
          clip.transition.duration_ms = clip.duration_ms;
        }
        return;
      }
    });
  };

  const removeClip = (clipId: string) => {
    edit((next) => {
      for (const track of next.tracks) {
        track.clips = track.clips.filter((clip) => clip.id !== clipId);
      }
    });
  };

  const current = doc ?? timeline.data?.data.doc;
  const revision = timeline.data?.data.revision ?? 0;
  const videoTracks = current ? videoTracksOf(current) : [];
  const baseVideoId = videoTracks[0]?.id;
  const targetId = targetTrackId ?? baseVideoId ?? '';
  const targetIsOverlay = videoTracks.some(
    (track) => track.id === targetId && track.id !== baseVideoId,
  );
  const error = save.error instanceof ApiError ? save.error.message : null;

  return (
    <section className="panel">
      <div className="timeline-branches">
        <label className="clip-duration">
          分支
          <select
            aria-label="选择分支"
            value={branchId ?? ''}
            onChange={(event) => void requestSwitch(event.target.value)}
            disabled={!branchId || branches.isLoading || switchBranch.isPending}
          >
            {branches.data?.data.map((branch) => (
              <option key={branch.id} value={branch.id}>
                {branch.name}
              </option>
            ))}
          </select>
        </label>
        <span className="badge active" aria-label="当前分支">
          当前 {currentBranch?.name ?? '…'}
        </span>
        <input
          aria-label="新分支名"
          value={branchName}
          onChange={(event) => setBranchName(event.target.value)}
          placeholder="新分支名"
          maxLength={64}
        />
        <button
          className="ghost small"
          onClick={() => createBranch.mutate()}
          disabled={!branchId || !branchName.trim() || createBranch.isPending}
        >
          {createBranch.isPending ? '创建中…' : '新建分支'}
        </button>
      </div>
      {createBranch.error instanceof ApiError ? (
        <p className="form-error">{createBranch.error.message}</p>
      ) : null}
      {branches.isError ? <p className="form-error">分支加载失败</p> : null}
      {switchBranch.error instanceof ApiError ? (
        <p className="form-error">{switchBranch.error.message}</p>
      ) : null}

      <div className="section-title">
        时间轴
        <span>revision {revision}{dirty ? ' · 未保存' : ''}</span>
      </div>

      <div className="timeline-assets">
        <label className="clip-duration">
          落位轨道
          <select
            aria-label="落位轨道"
            value={targetId}
            onChange={(event) => setTargetTrackId(event.target.value)}
          >
            <option value={baseVideoId ?? ''}>主轨</option>
            {videoTracks.slice(1).map((track, index) => (
              <option key={track.id} value={track.id}>
                叠加轨 {index + 1}
              </option>
            ))}
          </select>
        </label>
        {assets.data?.data.length === 0 ? (
          <p className="muted">先导入素材，再加入时间轴。</p>
        ) : null}
        {assets.data?.data.map((asset) => {
          const label = asset.rel_path.split('/').pop();
          const supported =
            asset.kind === 'image' || asset.kind === 'video' || asset.kind === 'audio';
          return (
            <button
              key={asset.id}
              className="ghost small"
              onClick={() => addAsset(asset)}
              disabled={!supported}
            >
              加入
              {asset.kind === 'audio'
                ? '音频轨道'
                : targetIsOverlay
                  ? '叠加轨道'
                  : '视频轨道'}{' '}
              · {label}
            </button>
          );
        })}
      </div>

      <div className="timeline-actions">
        <input
          value={subtitle}
          onChange={(event) => setSubtitle(event.target.value)}
          placeholder="字幕文本"
          aria-label="字幕文本"
        />
        <button className="ghost" onClick={addSubtitle} disabled={!subtitle.trim()}>
          添加字幕
        </button>
        <button className="ghost" onClick={addOverlayTrack}>
          添加叠加轨道
        </button>
      </div>

      {!current || current.tracks.every((track) => track.clips.length === 0) ? (
        <p className="muted">时间轴为空</p>
      ) : (
        current.tracks.map((track) => {
          if (track.clips.length === 0) return null;
          const isBaseVideo = track.kind === 'video' && track.id === baseVideoId;
          const overlayIndex = videoTracks.findIndex(
            (item) => item.id === track.id,
          );
          return (
            <div key={track.id} className="timeline-track">
              <div className="section-subtitle">
                {track.kind === 'video'
                  ? isBaseVideo
                    ? '视频（主轨）'
                    : `视频（叠加轨 ${overlayIndex}）`
                  : track.kind === 'audio'
                    ? '音频'
                    : '字幕'}
                <span>{track.clips.length}</span>
              </div>
              <ul className="timeline-clips">
                {track.clips.map((clip) => (
                  <li key={clip.id} className="timeline-clip">
                    <span className="clip-time">
                      {(clip.start_ms / 1000).toFixed(1)}s –{' '}
                      {((clip.start_ms + clip.duration_ms) / 1000).toFixed(1)}s
                    </span>
                    {track.kind === 'text' ? (
                      <input
                        className="clip-text"
                        value={clip.text ?? ''}
                        aria-label={`字幕 ${clip.id}`}
                        onChange={(event) =>
                          updateClip(clip.id, { text: event.target.value })
                        }
                      />
                    ) : (
                      <span className="clip-label">{clip.label}</span>
                    )}
                    <label className="clip-duration">
                      时长
                      <input
                        type="number"
                        min={0.1}
                        step={0.1}
                        value={(clip.duration_ms / 1000).toFixed(1)}
                        onChange={(event) =>
                          updateClip(clip.id, {
                            duration_ms: Math.max(
                              100,
                              Math.round(Number(event.target.value) * 1000),
                            ),
                          })
                        }
                      />
                      s
                    </label>
                    {isBaseVideo ? (
                      <>
                        <select
                          aria-label={`转场类型 ${clip.id}`}
                          value={clip.transition?.kind ?? 'cut'}
                          onChange={(event) => {
                            const kind = event.target.value as TransitionKind;
                            updateClip(clip.id, {
                              transition:
                                kind === 'cut'
                                  ? null
                                  : {
                                      kind,
                                      duration_ms: Math.min(
                                        clip.transition?.duration_ms ??
                                          DEFAULT_TRANSITION_MS,
                                        clip.duration_ms,
                                      ),
                                    },
                            });
                          }}
                        >
                          <option value="cut">硬切</option>
                          <option value="fade">淡入淡出</option>
                          <option value="dissolve">叠化</option>
                        </select>
                        {clip.transition ? (
                          <label className="clip-duration">
                            转场时长
                            <input
                              type="number"
                              min={0.1}
                              step={0.1}
                              max={clip.duration_ms / 1000}
                              value={(clip.transition.duration_ms / 1000).toFixed(1)}
                              onChange={(event) =>
                                updateClip(clip.id, {
                                  transition: {
                                    kind: clip.transition!.kind,
                                    duration_ms: Math.max(
                                      100,
                                      Math.min(
                                        clip.duration_ms,
                                        Math.round(Number(event.target.value) * 1000),
                                      ),
                                    ),
                                  },
                                })
                              }
                            />
                            s
                          </label>
                        ) : null}
                      </>
                    ) : null}
                    {track.kind === 'video' && !isBaseVideo ? (
                      <>
                        {(() => {
                          const transform = transformOf(clip);
                          const set = (patch: Partial<ClipTransform>) =>
                            updateClip(clip.id, {
                              transform: { ...transform, ...patch },
                            });
                          return (
                            <>
                              <label className="clip-duration">
                                缩放 {transform.scale.toFixed(2)}
                                <input
                                  type="range"
                                  min={0.05}
                                  max={1}
                                  step={0.05}
                                  aria-label={`缩放 ${clip.id}`}
                                  value={transform.scale}
                                  onChange={(event) =>
                                    set({ scale: Number(event.target.value) })
                                  }
                                />
                              </label>
                              <label className="clip-duration">
                                X {transform.x.toFixed(2)}
                                <input
                                  type="range"
                                  min={-1}
                                  max={1}
                                  step={0.05}
                                  aria-label={`横向 ${clip.id}`}
                                  value={transform.x}
                                  onChange={(event) =>
                                    set({ x: Number(event.target.value) })
                                  }
                                />
                              </label>
                              <label className="clip-duration">
                                Y {transform.y.toFixed(2)}
                                <input
                                  type="range"
                                  min={-1}
                                  max={1}
                                  step={0.05}
                                  aria-label={`纵向 ${clip.id}`}
                                  value={transform.y}
                                  onChange={(event) =>
                                    set({ y: Number(event.target.value) })
                                  }
                                />
                              </label>
                              <label className="clip-duration">
                                不透明度 {transform.opacity.toFixed(2)}
                                <input
                                  type="range"
                                  min={0}
                                  max={1}
                                  step={0.05}
                                  aria-label={`不透明度 ${clip.id}`}
                                  value={transform.opacity}
                                  onChange={(event) =>
                                    set({ opacity: Number(event.target.value) })
                                  }
                                />
                              </label>
                            </>
                          );
                        })()}
                      </>
                    ) : null}
                    <button
                      className="ghost small danger-text"
                      onClick={() => removeClip(clip.id)}
                    >
                      移除
                    </button>
                  </li>
                ))}
              </ul>
            </div>
          );
        })
      )}

      <div className="timeline-actions">
        <button
          onClick={() => save.mutate()}
          disabled={!doc || !branchId || save.isPending}
        >
          {save.isPending ? '保存中…' : '保存时间轴'}
        </button>
        {error ? <span className="form-error">{error}</span> : null}
        {timeline.isError ? <span className="form-error">时间轴加载失败</span> : null}
      </div>
    </section>
  );
}
