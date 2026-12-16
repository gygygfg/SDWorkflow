import { useEffect, useMemo, useRef } from "react";

import type {
	Asset,
	TimelineClip,
	TimelineDoc,
	TimelineTrack,
} from "../../shared/api/types";

type Props = {
	asset: Asset | null;
	clip: TimelineClip | null;
	doc?: TimelineDoc | null;
	assets?: Asset[];
	playheadMs: number;
	durationMs: number;
	playing: boolean;
	mode: "timeline" | "asset";
	onMode: (mode: "timeline" | "asset") => void;
	onTogglePlay: () => void;
	onSeek: (ms: number) => void;
	onOpenPhoto?: () => void;
	onAddClip?: () => void;
};

type ActiveLayer = {
	track: TimelineTrack;
	clip: TimelineClip;
	asset: Asset | null;
};

function timecode(ms: number) {
	const total = Math.max(0, Math.round(ms / 1000));
	const m = Math.floor(total / 60);
	const s = total % 60;
	return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
}

function mediaUrl(asset: Asset) {
	return `/api/v1/assets/${encodeURIComponent(asset.id)}/file`;
}

function clipOpacity(clip: TimelineClip, playheadMs: number) {
	if (clip.enabled === false) return 0;
	const local = Math.max(0, playheadMs - clip.start_ms);
	const remaining = Math.max(0, clip.start_ms + clip.duration_ms - playheadMs);
	let alpha = 1;
	if (clip.fade_in_ms && local < clip.fade_in_ms) {
		alpha *= local / clip.fade_in_ms;
	}
	if (clip.fade_out_ms && remaining < clip.fade_out_ms) {
		alpha *= remaining / clip.fade_out_ms;
	}
	if (
		clip.transition &&
		clip.transition.kind !== "cut" &&
		clip.transition.duration_ms > 0
	) {
		if (local < clip.transition.duration_ms) {
			alpha *= local / clip.transition.duration_ms;
		}
		if (
			clip.transition.kind === "dissolve" &&
			remaining < clip.transition.duration_ms
		) {
			alpha *= remaining / clip.transition.duration_ms;
		}
	}
	return Math.max(0, Math.min(1, alpha));
}

function mediaTimeSec(clip: TimelineClip, playheadMs: number) {
	const speed = Math.max(0.1, clip.speed ?? 1);
	const sourceIn = clip.source_in_ms ?? 0;
	return Math.max(0, (sourceIn + (playheadMs - clip.start_ms) * speed) / 1000);
}

function layerTransform(clip: TimelineClip) {
	const transform = clip.transform;
	const scale = transform?.scale ?? 1;
	const x = transform?.x ?? 0;
	const y = transform?.y ?? 0;
	return {
		left: `${50 + x * 100}%`,
		top: `${50 + y * 100}%`,
		width: `${scale * 100}%`,
		height: `${scale * 100}%`,
	};
}

function TimelineVideo({
	asset,
	clip,
	playheadMs,
	playing,
	muted,
	volume,
	className,
	style,
}: {
	asset: Asset;
	clip: TimelineClip;
	playheadMs: number;
	playing: boolean;
	muted: boolean;
	volume: number;
	className: string;
	style?: React.CSSProperties;
}) {
	const ref = useRef<HTMLVideoElement | null>(null);

	useEffect(() => {
		void asset.id;
		void clip.id;
		const video = ref.current;
		if (!video) return;
		try {
			video.playbackRate = Math.max(0.1, Math.min(8, clip.speed ?? 1));
		} catch {
			// 某些浏览器在元数据加载前不允许设置倍速，加载后会再次执行。
		}
		video.volume = Math.max(0, Math.min(1, volume));
		if (playing) {
			void video.play().catch(() => {});
		} else {
			video.pause();
		}
	}, [asset.id, clip.id, clip.speed, playing, volume]);

	useEffect(() => {
		const video = ref.current;
		if (!video) return;
		const target = mediaTimeSec(clip, playheadMs);
		const duration =
			Number.isFinite(video.duration) && video.duration > 0
				? video.duration
				: Number.POSITIVE_INFINITY;
		const clamped = Math.min(target, Math.max(0, duration - 0.03));
		if (!playing || Math.abs(video.currentTime - clamped) > 0.35) {
			try {
				video.currentTime = clamped;
			} catch {
				// 元数据尚未就绪时稍后会被 loadedmetadata 修正。
			}
		}
	}, [clip, playheadMs, playing]);

	return (
		<video
			ref={ref}
			className={className}
			style={style}
			src={mediaUrl(asset)}
			muted={muted}
			playsInline
			preload="auto"
			onLoadedMetadata={(event) => {
				const video = event.currentTarget;
				if (!playing) {
					const target = mediaTimeSec(clip, playheadMs);
					const duration =
						Number.isFinite(video.duration) && video.duration > 0
							? video.duration
							: Number.POSITIVE_INFINITY;
					try {
						video.currentTime = Math.min(target, Math.max(0, duration - 0.03));
					} catch {
						// 忽略元数据边缘情况
					}
				}
			}}
		/>
	);
}

function TimelineAudio({
	asset,
	clip,
	playheadMs,
	playing,
	muted,
}: {
	asset: Asset;
	clip: TimelineClip;
	playheadMs: number;
	playing: boolean;
	muted: boolean;
}) {
	const ref = useRef<HTMLAudioElement | null>(null);
	const gain = (clip.volume ?? 1) * clipOpacity(clip, playheadMs);

	useEffect(() => {
		void asset.id;
		void clip.id;
		const audio = ref.current;
		if (!audio) return;
		try {
			audio.playbackRate = Math.max(0.1, Math.min(8, clip.speed ?? 1));
		} catch {
			// 忽略元数据前限制
		}
		audio.volume = Math.max(0, Math.min(1, gain));
		if (playing) {
			void audio.play().catch(() => {});
		} else {
			audio.pause();
		}
	}, [asset.id, clip.id, clip.speed, gain, playing]);

	useEffect(() => {
		const audio = ref.current;
		if (!audio) return;
		const target = mediaTimeSec(clip, playheadMs);
		if (!playing || Math.abs(audio.currentTime - target) > 0.25) {
			try {
				audio.currentTime = target;
			} catch {
				// 稍后再试
			}
		}
		audio.volume = Math.max(0, Math.min(1, gain));
	}, [clip, gain, playheadMs, playing]);

	return (
		<audio
			ref={ref}
			src={mediaUrl(asset)}
			muted={muted}
			preload="auto"
			style={{ display: "none" }}
		/>
	);
}

/** 预览：时间轴模式跟随统一播放头合成主轨、叠加轨、字幕和音频。 */
export function PreviewStage({
	asset,
	clip,
	doc = null,
	assets = [],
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
	const assetsById = useMemo(() => {
		const map = new Map<string, Asset>();
		for (const item of assets) map.set(item.id, item);
		return map;
	}, [assets]);
	const timelineClipCount =
		doc?.tracks.reduce((count, track) => count + track.clips.length, 0) ?? 0;
	const hasTimeline = !!doc && timelineClipCount > 0;

	const layers = useMemo<ActiveLayer[]>(() => {
		if (!doc || mode !== "timeline") return [];
		const out: ActiveLayer[] = [];
		for (const track of doc.tracks) {
			if (track.hidden) continue;
			for (const item of track.clips) {
				if (item.enabled === false) continue;
				if (
					playheadMs < item.start_ms ||
					playheadMs >= item.start_ms + item.duration_ms
				) {
					continue;
				}
				out.push({
					track,
					clip: item,
					asset: item.asset_id ? (assetsById.get(item.asset_id) ?? null) : null,
				});
			}
		}
		return out;
	}, [assetsById, doc, mode, playheadMs]);

	const firstVideoTrackId = doc?.tracks.find(
		(track) => track.kind === "video",
	)?.id;
	const videoLayers = layers.filter(
		(layer) =>
			layer.track.kind === "video" &&
			layer.asset &&
			(layer.asset.kind === "video" || layer.asset.kind === "image"),
	);
	const mainLayers = videoLayers.filter(
		(layer) => layer.track.id === firstVideoTrackId,
	);
	const overlayLayers = videoLayers.filter(
		(layer) => layer.track.id !== firstVideoTrackId,
	);
	const subtitleLayers = layers.filter((layer) => layer.track.kind === "text");
	const audioLayers = layers.filter(
		(layer) =>
			layer.track.kind === "audio" &&
			!layer.track.muted &&
			layer.asset &&
			(layer.asset.kind === "audio" || layer.asset.kind === "video"),
	);
	const missingLayers = layers.filter(
		(layer) => layer.track.kind !== "text" && !layer.asset,
	);

	useEffect(() => {
		if (mode !== "asset") return;
		void asset?.id;
		const video = videoRef.current;
		if (!video) return;
		if (playing) {
			void video.play().catch(() => {});
		} else {
			video.pause();
		}
	}, [asset?.id, mode, playing]);

	const title =
		mode === "timeline" && doc
			? clip?.label || clip?.text || (hasTimeline ? "时间轴合成" : "时间轴预览")
			: (asset?.rel_path.split("/").pop() ?? "预览");
	const playDisabled =
		mode === "asset"
			? !asset || asset.kind === "image"
			: !hasTimeline && !(clip && asset?.kind === "video");

	return (
		<section className="preview-stage panel">
			<header className="preview-head">
				<div className="preview-title">{title}</div>
				<div className="preview-tools">
					<span className="preview-mode-switch">
						<button
							type="button"
							className={mode === "timeline" ? "on" : ""}
							onClick={() => onMode("timeline")}
							disabled={!clip && !hasTimeline}
						>
							时间轴
						</button>
						<button
							type="button"
							className={mode === "asset" ? "on" : ""}
							onClick={() => onMode("asset")}
							disabled={!asset}
						>
							素材
						</button>
					</span>
					{asset && asset.kind !== "text" ? (
						<button
							type="button"
							className="primary small"
							onClick={onAddClip}
							title="加入时间轴"
						>
							加入时间轴
						</button>
					) : null}
					{asset?.kind === "image" ? (
						<button
							type="button"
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
				{mode === "timeline" && doc ? (
					hasTimeline || layers.length > 0 ? (
						<div className="preview-composite">
							<div
								className="preview-frame"
								style={
									{
										"--ar": doc.width / Math.max(1, doc.height),
										aspectRatio: `${doc.width} / ${doc.height}`,
									} as React.CSSProperties
								}
							>
								{mainLayers.length === 0 ? (
									<div className="preview-gap" role="presentation" />
								) : (
									mainLayers.map(({ track, clip: item, asset: layerAsset }) => {
										if (!layerAsset) return null;
										const opacity = clipOpacity(item, playheadMs);
										if (layerAsset.kind === "image") {
											return (
												<img
													key={item.id}
													className="preview-layer main"
													src={mediaUrl(layerAsset)}
													alt={item.label || layerAsset.rel_path}
													style={{ opacity }}
												/>
											);
										}
										return (
											<TimelineVideo
												key={item.id}
												asset={layerAsset}
												clip={item}
												playheadMs={playheadMs}
												playing={playing}
												muted={track.muted ?? false}
												volume={(item.volume ?? 1) * opacity}
												className="preview-layer main"
												style={{ opacity }}
											/>
										);
									})
								)}
								{overlayLayers.map(
									({ track, clip: item, asset: layerAsset }) => {
										if (!layerAsset) return null;
										const transform = layerTransform(item);
										const opacity =
											clipOpacity(item, playheadMs) *
											(item.transform?.opacity ?? 1);
										const style = { ...transform, opacity };
										if (layerAsset.kind === "image") {
											return (
												<img
													key={item.id}
													className="preview-layer overlay"
													src={mediaUrl(layerAsset)}
													alt={item.label || layerAsset.rel_path}
													style={style}
												/>
											);
										}
										return (
											<TimelineVideo
												key={item.id}
												asset={layerAsset}
												clip={item}
												playheadMs={playheadMs}
												playing={playing}
												muted={track.muted ?? false}
												volume={(item.volume ?? 1) * opacity}
												className="preview-layer overlay"
												style={style}
											/>
										);
									},
								)}
								{subtitleLayers.map(({ clip: item }) => (
									<div
										key={item.id}
										className="preview-layer subtitle"
										style={{ opacity: clipOpacity(item, playheadMs) }}
									>
										{item.text || item.label}
									</div>
								))}
								{missingLayers.map(({ clip: item, track }) => (
									<div key={item.id} className="preview-missing">
										{track.kind === "audio" ? "音频素材缺失" : "素材缺失"} ·{" "}
										{item.label || item.id}
									</div>
								))}
							</div>
							{audioLayers.map(({ clip: item, asset: layerAsset }) =>
								layerAsset ? (
									<TimelineAudio
										key={item.id}
										asset={layerAsset}
										clip={item}
										playheadMs={playheadMs}
										playing={playing}
										muted={false}
									/>
								) : null,
							)}
						</div>
					) : (
						<div className="preview-hint">
							<b>时间轴还是空的</b>
							<span>从左边的素材点「加入时间轴」，或把素材拖到下方轨道</span>
						</div>
					)
				) : !asset ? (
					<div className="preview-hint">
						<b>点左边的素材开始编辑</b>
						<span>图片进 P 图，视频进时间轴</span>
					</div>
				) : asset.kind === "video" ? (
					<video
						key={asset.id}
						ref={videoRef}
						className="preview-media"
						src={mediaUrl(asset)}
						muted
						playsInline
						controls={mode === "asset"}
						onTimeUpdate={(event) => {
							if (mode !== "timeline" || !playing) return;
							const next = clipStart + event.currentTarget.currentTime * 1000;
							if (next <= durationMs) onSeek(next);
						}}
						onEnded={() => {
							if (playing) onTogglePlay();
						}}
					/>
				) : asset.kind === "image" ? (
					<img
						className="preview-media"
						src={mediaUrl(asset)}
						alt={asset.rel_path}
					/>
				) : asset.kind === "audio" ? (
					<div className="preview-hint">
						<b>音频素材</b>
						<span>{asset.rel_path.split("/").pop()}</span>
					</div>
				) : (
					<div className="preview-hint">
						<b>文本素材</b>
						<span>{asset.rel_path.split("/").pop()}</span>
					</div>
				)}
				{clip ? (
					<span className="preview-badge">{clip.label || "时间轴"}</span>
				) : null}
			</div>

			<footer className="preview-controls">
				<button
					type="button"
					className="btn"
					onClick={onTogglePlay}
					disabled={playDisabled}
				>
					{playing ? "暂停" : "播放"}
				</button>
				<span className="mono">
					{timecode(playheadMs)} / {timecode(durationMs)}
				</span>
				<span className="muted preview-clip">
					{clip
						? `${clip.start_ms / 1000}s – ${(clip.start_ms + clip.duration_ms) / 1000}s`
						: mode === "timeline" && doc
							? `${doc.tracks.length} 轨 · ${timelineClipCount} 片段`
							: "自由预览"}
				</span>
			</footer>
		</section>
	);
}
