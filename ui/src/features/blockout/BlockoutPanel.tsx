import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useMemo, useRef, useState } from 'react';

import { blockoutApi } from '../../shared/api/blockout';
import { jobsApi } from '../../shared/api/jobs';
import { assetsApi, projectsApi } from '../../shared/api/projects';
import type {
  Asset,
  BlockoutScene,
  BlockoutVideoResponse,
} from '../../shared/api/types';
import {
  BlockoutViewer,
  type BlockoutChannel,
  type BlockoutViewerHandle,
} from './BlockoutViewer';
import {
  animationDuration,
  cameraAt,
  hasAnimation,
  keyframePoses,
  sampleTimes,
  type CameraPose,
} from './animation';

type ExportMode = 'current' | 'keys' | 'sequence';

export function BlockoutPanel({ projectId }: { projectId: string | null }) {
  const queryClient = useQueryClient();
  const query = useQuery({
    queryKey: ['blockout', projectId],
    queryFn: () => blockoutApi.get(projectId as string),
    enabled: Boolean(projectId),
  });
  const [text, setText] = useState('');
  const [revision, setRevision] = useState(0);
  const [aiPrompt, setAiPrompt] = useState('');
  const [jobId, setJobId] = useState<string | null>(null);
  const [exportSize, setExportSize] = useState('1280x720');
  const [exportChannel, setExportChannel] = useState<BlockoutChannel>('rgb');
  const [exportMode, setExportMode] = useState<ExportMode>('current');
  const [exportFps, setExportFps] = useState(12);
  const [exported, setExported] = useState<Asset | null>(null);
  const [exportCount, setExportCount] = useState(0);
  const [exportedFrames, setExportedFrames] = useState<Asset[]>([]);
  const [exportedOptions, setExportedOptions] = useState<{
    mode: ExportMode;
    fps: number;
    width: number;
    height: number;
    channel: BlockoutChannel;
  } | null>(null);
  const [composed, setComposed] = useState<BlockoutVideoResponse | null>(null);
  const [exportProgress, setExportProgress] = useState<{
    done: number;
    total: number;
  } | null>(null);
  const [previewTime, setPreviewTime] = useState<number | null>(null);
  const [playing, setPlaying] = useState(false);
  const viewerRef = useRef<BlockoutViewerHandle>(null);

  useEffect(() => {
    const data = query.data?.data;
    if (!data) return;
    const scene = data.scene ?? data.template;
    setText(JSON.stringify(scene, null, 2));
    setRevision(data.revision);
  }, [query.data]);

  const parsed = useMemo(() => {
    try {
      return {
        scene: JSON.parse(text) as BlockoutScene,
        error: null as string | null,
      };
    } catch (error) {
      return {
        scene: null,
        error: error instanceof Error ? error.message : 'JSON 解析失败',
      };
    }
  }, [text]);

  const duration = parsed.scene ? animationDuration(parsed.scene) : 0;
  const anim = parsed.scene ? hasAnimation(parsed.scene) : false;

  useEffect(() => {
    if (!playing || !parsed.scene || !anim) return;
    const id = window.setInterval(() => {
      setPreviewTime((current) => {
        const next = (current ?? 0) + 0.1;
        return next > duration ? 0 : next;
      });
    }, 100);
    return () => window.clearInterval(id);
  }, [playing, parsed.scene, anim, duration]);

  const save = useMutation({
    mutationFn: () => {
      if (!projectId) throw new Error('先选择一个工程');
      if (!parsed.scene) throw new Error('JSON 不能为空');
      return blockoutApi.save(projectId, parsed.scene, revision);
    },
    onSuccess: (result) => {
      const data = result.data;
      if (data.scene) setText(JSON.stringify(data.scene, null, 2));
      setRevision(data.revision);
      queryClient.setQueryData(['blockout', projectId], result);
    },
  });

  const plan = useMutation({
    mutationFn: () => {
      if (!projectId) throw new Error('先选择一个工程');
      return jobsApi.create({
        project_id: projectId,
        kind: 'text',
        input: {
          prompt: aiPrompt.trim(),
          format: 'blockout',
          max_objects: 30,
        },
      });
    },
    onSuccess: (result) => setJobId(result.data.id),
  });

  const job = useQuery({
    queryKey: ['blockout-job', jobId],
    queryFn: () => jobsApi.get(jobId as string),
    enabled: Boolean(jobId),
    refetchInterval: (query) => {
      const state = query.state.data?.data.state;
      return state === 'queued' || state === 'running' ? 2000 : false;
    },
  });
  const aiScene = (
    job.data?.data.output as { scene?: BlockoutScene } | null | undefined
  )?.scene;

  const exportImages = useMutation({
    mutationFn: async () => {
      if (!projectId) throw new Error('先选择一个工程');
      if (!viewerRef.current) throw new Error('预览还没准备好');
      if (!parsed.scene) throw new Error('JSON 不能为空');
      const scene = parsed.scene;
      const [width, height] = exportSize.split('x').map(Number);
      const frames: Array<{
        pose?: CameraPose;
        time?: number;
        index: number;
      }> = [];
      // 序列被抽稀（超过 72 帧）时，按实际帧间隔算视频帧率，避免合成后变速。
      let videoFps = exportFps;

      if (exportMode === 'current') {
        frames.push({ index: 0 });
      } else {
        const keyframes = keyframePoses(scene);
        if (!keyframes.length) throw new Error('场景没有 anim 关键帧');
        if (exportMode === 'keys') {
          keyframes.forEach((frame, index) =>
            frames.push({ pose: frame.pose, time: frame.time, index }),
          );
        } else {
          const times = sampleTimes(scene, exportFps, 72);
          const span = (times[times.length - 1] ?? 0) - (times[0] ?? 0);
          videoFps =
            times.length > 1 && span > 0
              ? Math.min(60, Math.max(1, Math.round((times.length - 1) / span)))
              : exportFps;
          times.forEach((time, index) =>
            frames.push({
              pose: cameraAt(scene, time) ?? undefined,
              time,
              index,
            }),
          );
        }
      }

      setExportProgress({ done: 0, total: frames.length });
      const saved: Asset[] = [];
      let last: Asset | null = null;
      for (const frame of frames) {
        const blob = await viewerRef.current.renderPng({
          width,
          height,
          channel: exportChannel,
          pose: frame.pose,
        });
        const file = new File(
          [blob],
          `blockout-${exportMode}-${frame.index}.png`,
          { type: 'image/png' },
        );
        const uploaded = await projectsApi.uploadAsset(projectId, file);
        const asset = uploaded.data;
        const tags: Array<[string, string]> = [
          ['origin', 'blockout'],
          ['blockout_channel', exportChannel],
        ];
        if (revision > 0) tags.push(['blockout_revision', String(revision)]);
        if (exportMode !== 'current') {
          tags.push([
            'blockout_anim',
            exportMode === 'keys' ? 'key' : 'sequence',
          ]);
          tags.push([
            exportMode === 'keys'
              ? 'blockout_key_index'
              : 'blockout_frame_index',
            String(frame.index),
          ]);
          if (frame.time !== undefined) {
            tags.push([
              'blockout_time_ms',
              String(Math.round(frame.time * 1000)),
            ]);
          }
        }
        for (const [key, value] of tags) {
          try {
            await assetsApi.addLabel(asset.id, key, value);
          } catch {
            // 标签失败不影响图片已经入库。
          }
        }
        saved.push(asset);
        last = asset;
        setExportProgress({ done: frame.index + 1, total: frames.length });
      }
      if (!last) throw new Error('没有生成任何图片');
      return {
        last,
        count: frames.length,
        frames: saved,
        options: {
          mode: exportMode,
          fps: videoFps,
          width,
          height,
          channel: exportChannel,
        },
      };
    },
    onSuccess: ({ last, count, frames, options }) => {
      setExported(last);
      setExportCount(count);
      setExportedFrames(frames);
      setExportedOptions(options);
      setComposed(null);
      setExportProgress(null);
      void queryClient.invalidateQueries({ queryKey: ['assets', projectId] });
    },
    onError: () => setExportProgress(null),
  });

  const composeVideo = useMutation({
    mutationFn: () => {
      if (!projectId) throw new Error('先选择一个工程');
      if (exportedFrames.length < 2) throw new Error('至少需要 2 帧');
      const options = exportedOptions;
      if (!options) throw new Error('先导出一段运镜序列');
      return blockoutApi.composeVideo(
        projectId,
        exportedFrames.map((asset) => asset.id),
        {
          fps: options.fps,
          width: options.width,
          height: options.height,
          channel: options.channel,
          revision,
        },
      );
    },
    onSuccess: (result) => {
      setComposed(result.data);
      void queryClient.invalidateQueries({ queryKey: ['assets', projectId] });
    },
  });

  const template = () =>
    setText(JSON.stringify(query.data?.data.template ?? { version: 1 }, null, 2));

  const reset = () =>
    setText(
      JSON.stringify(
        {
          version: 1,
          camera: { position: [5, 4, 8], target: [0, 1, 0], fov: 45 },
          objects: [],
          lights: [],
        },
        null,
        2,
      ),
    );

  const stopPlayback = () => {
    setPlaying(false);
    setPreviewTime(null);
  };

  if (!projectId) {
    return (
      <main className="main empty">
        <div>
          <h1>先选择一个工程</h1>
          <p className="muted">白模场景按工程保存。</p>
        </div>
      </main>
    );
  }

  return (
    <main className="main blockout-panel">
      <section className="panel">
        <header className="panel-head">
          <div>
            <h2>3D 白模</h2>
            <p className="muted">
              只表达体块、站位、机位和运镜；不生成图像、不产生费用。
            </p>
          </div>
          <span className="muted">
            revision {revision}
            {query.data?.data.exists ? '' : ' · 还没保存'}
          </span>
        </header>

        <div className="blockout-ai">
          <input
            value={aiPrompt}
            onChange={(event) => setAiPrompt(event.target.value)}
            placeholder="一句话描述场景，例如：两个人隔着长桌对峙，低机位"
          />
          <button
            type="button"
            onClick={() => plan.mutate()}
            disabled={!aiPrompt.trim() || plan.isPending}
          >
            {plan.isPending ? '提交中…' : 'AI 生成白模'}
          </button>
          {job.data ? (
            <span className={`state ${job.data.data.state}`}>
              {job.data.data.state}
            </span>
          ) : null}
          {aiScene ? (
            <button
              className="ghost"
              type="button"
              onClick={() => setText(JSON.stringify(aiScene, null, 2))}
            >
              应用 AI 场景（{aiScene.objects?.length ?? 0} 个对象）
            </button>
          ) : null}
        </div>
        {plan.error instanceof Error ? (
          <p className="form-error">{plan.error.message}</p>
        ) : null}
        {job.data?.data.error ? (
          <p className="form-error">{job.data.data.error}</p>
        ) : null}

        <div className="blockout-toolbar">
          <button className="ghost" type="button" onClick={template}>
            载入模板
          </button>
          <button className="ghost" type="button" onClick={reset}>
            清空
          </button>
          <button
            className="ghost"
            type="button"
            onClick={() => {
              if (parsed.scene) setText(JSON.stringify(parsed.scene, null, 2));
            }}
            disabled={!parsed.scene}
          >
            格式化
          </button>
          <button
            type="button"
            onClick={() => save.mutate()}
            disabled={!parsed.scene || save.isPending}
          >
            {save.isPending ? '保存中…' : '保存白模'}
          </button>
          <span className="muted">
            {(parsed.scene?.objects ?? []).length} 个对象 ·{' '}
            {(parsed.scene?.lights ?? []).length} 盏灯
            {anim ? ` · ${duration.toFixed(1)}s 运镜` : ''}
          </span>
        </div>

        {anim ? (
          <div className="blockout-timeline">
            <button
              className="ghost"
              type="button"
              onClick={() => setPlaying((value) => !value)}
            >
              {playing ? '暂停' : '播放'}
            </button>
            <input
              type="range"
              aria-label="运镜时间"
              min={0}
              max={Math.max(duration, 0.1)}
              step={0.05}
              value={previewTime ?? 0}
              onChange={(event) => {
                setPlaying(false);
                setPreviewTime(Number(event.target.value));
              }}
            />
            <span className="muted">
              {(previewTime ?? 0).toFixed(2)}s / {duration.toFixed(2)}s
            </span>
            <button className="ghost" type="button" onClick={stopPlayback}>
              回到自由视角
            </button>
          </div>
        ) : null}

        <div className="blockout-export-controls">
          <select
            aria-label="出图模式"
            value={exportMode}
            onChange={(event) => {
              setExportMode(event.target.value as ExportMode);
              setPlaying(false);
              setPreviewTime(null);
            }}
          >
            <option value="current">当前视角</option>
            <option value="keys">运镜关键帧</option>
            <option value="sequence">运镜序列</option>
          </select>
          <select
            aria-label="出图尺寸"
            value={exportSize}
            onChange={(event) => setExportSize(event.target.value)}
          >
            <option value="1280x720">1280×720</option>
            <option value="1920x1080">1920×1080</option>
            <option value="1024x1024">1024×1024</option>
          </select>
          <select
            aria-label="出图通道"
            value={exportChannel}
            onChange={(event) =>
              setExportChannel(event.target.value as BlockoutChannel)
            }
          >
            <option value="rgb">RGB</option>
            <option value="depth">深度</option>
            <option value="normal">法线</option>
          </select>
          {exportMode === 'sequence' ? (
            <select
              aria-label="序列帧率"
              value={exportFps}
              onChange={(event) => setExportFps(Number(event.target.value))}
            >
              <option value={6}>6 fps</option>
              <option value={12}>12 fps</option>
              <option value={24}>24 fps</option>
            </select>
          ) : null}
          <button
            className="ghost"
            type="button"
            onClick={() => exportImages.mutate()}
            disabled={!parsed.scene || exportImages.isPending}
          >
            {exportImages.isPending
              ? '出图中…'
              : exportMode === 'current'
                ? '当前视角出图'
                : '导出运镜'}
          </button>
          {exportProgress ? (
            <span className="muted">
              {exportProgress.done}/{exportProgress.total}
            </span>
          ) : null}
        </div>

        {parsed.error ? <p className="form-error">JSON 错误：{parsed.error}</p> : null}
        {save.error instanceof Error ? (
          <p className="form-error">{save.error.message}</p>
        ) : null}
        {save.isSuccess ? (
          <p className="muted">已保存 revision {revision}。</p>
        ) : null}
        {exportImages.error instanceof Error ? (
          <p className="form-error">{exportImages.error.message}</p>
        ) : null}
        {exported ? (
          <div className="blockout-export">
            <img
              src={`/api/v1/assets/${encodeURIComponent(exported.id)}/thumb?w=320`}
              alt="白模出图"
            />
            <span className="muted">
              已导出 {exportCount} 张，最后一张：{exported.rel_path}
            </span>
            {exportedOptions?.mode === 'sequence' &&
            exportedFrames.length >= 2 ? (
              <button
                type="button"
                onClick={() => composeVideo.mutate()}
                disabled={composeVideo.isPending}
              >
                {composeVideo.isPending
                  ? '合成中…'
                  : `合成视频（${exportedFrames.length} 帧 / ${(
                      exportedFrames.length / exportedOptions.fps
                    ).toFixed(1)}s）`}
              </button>
            ) : null}
          </div>
        ) : null}
        {composeVideo.error instanceof Error ? (
          <p className="form-error">{composeVideo.error.message}</p>
        ) : null}
        {composed ? (
          <div className="blockout-export">
            <video
              src={`/api/v1/assets/${encodeURIComponent(composed.asset.id)}/file`}
              poster={`/api/v1/assets/${encodeURIComponent(composed.asset.id)}/thumb?w=320`}
              controls
              muted
              loop
            />
            <span className="muted">
              已合成 {composed.frames} 帧 /{' '}
              {(composed.duration_ms / 1000).toFixed(2)}s ·{' '}
              {composed.deduplicated ? '复用已有素材' : '已入库'}：
              {composed.asset.rel_path}
            </span>
          </div>
        ) : null}

        <div className="blockout-stage">
          {parsed.scene ? (
            <BlockoutViewer
              ref={viewerRef}
              scene={parsed.scene}
              previewTime={previewTime}
            />
          ) : (
            <div className="blockout-viewer placeholder">
              场景 JSON 有误，展开下方「高级：场景 JSON」修正
            </div>
          )}
        </div>

        <details className="blockout-json">
          <summary>高级：场景 JSON</summary>
          <div className="blockout-editor">
            <textarea
              value={text}
              onChange={(event) => {
                setText(event.target.value);
                setPlaying(false);
                setPreviewTime(null);
              }}
              spellCheck={false}
              aria-label="白模场景 JSON"
            />
          </div>
        </details>

        <p className="hint">
          场景格式：<code>version: 1</code>、<code>camera</code>、
          <code>objects</code>（box / plane / cylinder）、<code>lights</code>、
          <code>anim</code>（fps + 相机关键帧）。颜色用 <code>#rrggbb</code>；
          对象 id 必须唯一，最多 200 个。
        </p>
      </section>
    </main>
  );
}
