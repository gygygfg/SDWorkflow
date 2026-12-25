import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type {
	Asset,
	EffectKind,
	EffectTemplate,
	TimelineClip,
	TimelineDoc,
	TimelineTrack,
} from "../../shared/api/types";
import { must } from "../../shared/must";
import { TransitionOptions } from "../timeline/timelineShared";

type Props = {
	doc: TimelineDoc | null;
	assets: Asset[];
	effects: EffectTemplate[];
	playheadMs: number;
	setPlayhead: (ms: number) => void;
	selectedClipId: string | null;
	onSelectClip: (id: string | null) => void;
	addAsset: (asset: Asset, atMs: number, targetTrackId?: string) => void;
	updateClip: (
		clipId: string,
		patch: Partial<TimelineClip>,
		record?: boolean,
	) => void;
	updateTrack: (
		trackId: string,
		patch: Partial<Pick<TimelineTrack, "muted" | "locked" | "hidden">>,
		record?: boolean,
	) => void;
	snapshot: () => void;
	splitAt: (clipId: string, atMs: number) => void;
	removeClip: (clipId: string) => void;
	rippleDelete: (clipId: string) => void;
	copyClip: (clipId: string) => void;
	pasteClip: (atMs: number, targetTrackId?: string) => string | null;
	duplicateClip: (clipId: string) => string | null;
	moveClipToTrack: (clipId: string, targetTrackId: string) => boolean;
	clipboardReady: boolean;
	addTrack: (kind: "video" | "audio") => void;
	addText: (text: string, atMs: number) => void;
	durationMs: number;
};

const TRACK_LABEL: Record<TimelineTrack["kind"], string> = {
	video: "V",
	audio: "A",
	text: "T",
};

const TRANSITION_LABEL: Record<string, string> = {
	cut: "硬切",
	fade: "淡入淡出",
	dissolve: "叠化",
};

const EFFECT_LABEL: Record<string, string> = {
	fade: "淡入淡出",
	whip_pan: "甩镜",
	freeze_zoom: "定格推近",
	title_pop: "标题弹入",
};

const EFFECT_DEFAULT_MS: Record<string, number> = {
	fade: 400,
	whip_pan: 220,
	freeze_zoom: 900,
	title_pop: 260,
};

type Drag = {
	mode: "move" | "trim-l" | "trim-r";
	clipId: string;
	trackId: string;
	startX: number;
	startMs: number;
	durationMs: number;
	sourceInMs: number;
	speed: number;
	recorded: boolean;
};

type ContextState = {
	x: number;
	y: number;
	clipId: string;
	trackId: string;
};

type TimelineKeyContext = {
	doc: TimelineDoc | null;
	selectedClipId: string | null;
	playheadMs: number;
	context: ContextState | null;
	durationMs: number;
	splitAt: (clipId: string, atMs: number) => void;
	updateClip: (
		clipId: string,
		patch: Partial<TimelineClip>,
		record?: boolean,
	) => void;
	setPlayhead: (ms: number) => void;
	setTool: (tool: "select" | "razor") => void;
	setSnapping: (updater: (value: boolean) => boolean) => void;
	setZoom: (updater: (value: number) => number) => void;
};

function isTimelineEditable(target: HTMLElement | null): boolean {
	if (!target) return false;
	return (
		["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName) ||
		target.isContentEditable
	);
}

function handleTimelineSplitKey(
	event: KeyboardEvent,
	ctx: TimelineKeyContext,
): boolean {
	if (event.key.toLowerCase() !== "k") return false;
	if (!ctx.selectedClipId) return true;
	const found = findClip(ctx.doc, ctx.selectedClipId);
	if (found && !found.track.locked) {
		event.preventDefault();
		ctx.splitAt(ctx.selectedClipId, ctx.playheadMs);
	}
	return true;
}

function handleTimelineZoomKey(
	event: KeyboardEvent,
	ctx: TimelineKeyContext,
): boolean {
	if (event.key === "=" || event.key === "+") {
		event.preventDefault();
		ctx.setZoom((value) => Math.min(3, Number((value + 0.1).toFixed(2))));
		return true;
	}
	if (event.key === "-") {
		event.preventDefault();
		ctx.setZoom((value) => Math.max(0.5, Number((value - 0.1).toFixed(2))));
		return true;
	}
	if (event.key === "Home") {
		event.preventDefault();
		ctx.setPlayhead(0);
		return true;
	}
	if (event.key === "End") {
		event.preventDefault();
		ctx.setPlayhead(Math.max(0, Math.round(ctx.durationMs)));
		return true;
	}
	return false;
}

function handleTimelineArrowKey(
	event: KeyboardEvent,
	ctx: TimelineKeyContext,
): void {
	if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
	const direction = event.key === "ArrowRight" ? 1 : -1;
	const step = event.shiftKey ? 1000 : 100;
	event.preventDefault();
	if (ctx.selectedClipId) {
		const found = findClip(ctx.doc, ctx.selectedClipId);
		if (!found || found.track.locked) return;
		const next = Math.max(0, found.clip.start_ms + direction * step);
		if (next !== found.clip.start_ms) {
			ctx.updateClip(ctx.selectedClipId, { start_ms: next });
		}
		return;
	}
	const limit = Math.max(ctx.durationMs, 6000);
	ctx.setPlayhead(
		Math.max(0, Math.min(limit, ctx.playheadMs + direction * step)),
	);
}

function handleTimelineKey(
	event: KeyboardEvent,
	ctx: TimelineKeyContext,
): void {
	if (isTimelineEditable(event.target as HTMLElement | null)) return;
	const mod = event.ctrlKey || event.metaKey;
	if (mod && handleTimelineSplitKey(event, ctx)) return;
	if (mod || event.altKey || ctx.context) return;
	const lower = event.key.toLowerCase();
	if (lower === "v") {
		ctx.setTool("select");
		return;
	}
	if (lower === "c") {
		ctx.setTool("razor");
		return;
	}
	if (lower === "s") {
		ctx.setSnapping((value) => !value);
		return;
	}
	if (handleTimelineZoomKey(event, ctx)) return;
	handleTimelineArrowKey(event, ctx);
}

export function TimelineEditor({
	doc,
	assets,
	effects,
	playheadMs,
	setPlayhead,
	selectedClipId,
	onSelectClip,
	addAsset,
	updateClip,
	updateTrack,
	snapshot,
	splitAt,
	removeClip,
	rippleDelete,
	copyClip,
	pasteClip,
	duplicateClip,
	moveClipToTrack,
	clipboardReady,
	addTrack,
	addText,
	durationMs,
}: Props) {
	const [zoom, setZoom] = useState(1);
	const [tool, setTool] = useState<"select" | "razor">("select");
	const [snapping, setSnapping] = useState(true);
	const [drag, setDrag] = useState<Drag | null>(null);
	const [dragOver, setDragOver] = useState(false);
	const [subtitle, setSubtitle] = useState("");
	const [snapGuide, setSnapGuide] = useState<number | null>(null);
	const [context, setContext] = useState<ContextState | null>(null);
	const scrollRef = useRef<HTMLDivElement | null>(null);
	const dragRef = useRef<Drag | null>(null);
	const targetTrackRef = useRef<string | null>(null);
	const docRef = useRef(doc);
	const ppsRef = useRef(44 * zoom);
	const playheadRef = useRef(playheadMs);
	const durationRef = useRef(durationMs);
	const zoomRef = useRef(zoom);
	const snapRef = useRef(snapping);
	docRef.current = doc;
	ppsRef.current = 44 * zoom;
	playheadRef.current = playheadMs;
	durationRef.current = durationMs;
	zoomRef.current = zoom;
	snapRef.current = snapping;

	const pps = 44 * zoom;
	const innerW = Math.max(360, (durationMs / 1000) * pps);
	const assetsById = useMemo(() => {
		const map = new Map<string, Asset>();
		for (const asset of assets) map.set(asset.id, asset);
		return map;
	}, [assets]);

	const snapTime = useCallback(
		(
			rawMs: number,
			ignoreClipId?: string,
		): { ms: number; guide: number | null } => {
			const clamped = Math.max(0, rawMs);
			if (!snapRef.current) return { ms: Math.round(clamped), guide: null };
			const currentPps = ppsRef.current;
			const threshold = (8 / currentPps) * 1000;
			const current = docRef.current;
			const candidates: number[] = [0, playheadRef.current];
			for (const track of current?.tracks ?? []) {
				for (const clip of track.clips) {
					if (clip.id === ignoreClipId) continue;
					candidates.push(clip.start_ms, clip.start_ms + clip.duration_ms);
				}
			}
			const grid =
				zoomRef.current >= 2 ? 250 : zoomRef.current >= 1 ? 500 : 1000;
			const max = Math.max(durationRef.current, clamped) + grid;
			for (let t = 0; t <= max; t += grid) candidates.push(t);
			let best: number | null = null;
			let bestDistance = threshold;
			for (const candidate of candidates) {
				const distance = Math.abs(candidate - clamped);
				if (distance < bestDistance) {
					best = candidate;
					bestDistance = distance;
				}
			}
			return best === null
				? { ms: Math.round(clamped / 100) * 100, guide: null }
				: { ms: best, guide: best };
		},
		[],
	);

	useEffect(() => {
		dragRef.current = drag;
		if (!drag) return;
		const onMove = (event: PointerEvent) => {
			const current = dragRef.current;
			if (!current) return;
			const dx = event.clientX - current.startX;
			if (!current.recorded && Math.abs(dx) > 2) {
				snapshot();
				current.recorded = true;
			}
			if (!current.recorded) return;
			const delta = (dx / ppsRef.current) * 1000;
			if (current.mode === "move") {
				const next = snapTime(current.startMs + delta, current.clipId);
				setSnapGuide(next.guide);
				updateClip(current.clipId, { start_ms: Math.max(0, next.ms) }, false);
				const lane = (
					document.elementFromPoint(
						event.clientX,
						event.clientY,
					) as HTMLElement | null
				)?.closest<HTMLElement>(".timeline-lane[data-track-id]");
				if (lane?.dataset.trackId)
					targetTrackRef.current = lane.dataset.trackId;
			} else if (current.mode === "trim-r") {
				const rawEnd = current.startMs + current.durationMs + delta;
				const next = snapTime(rawEnd, current.clipId);
				setSnapGuide(next.guide);
				updateClip(
					current.clipId,
					{ duration_ms: Math.max(100, next.ms - current.startMs) },
					false,
				);
			} else {
				const rawStart = current.startMs + delta;
				const next = snapTime(rawStart, current.clipId);
				setSnapGuide(next.guide);
				const end = current.startMs + current.durationMs;
				const minStart = Math.max(
					0,
					current.startMs - Math.round(current.sourceInMs / current.speed),
				);
				const nextStart = Math.min(end - 100, Math.max(minStart, next.ms));
				const shift = nextStart - current.startMs;
				updateClip(
					current.clipId,
					{
						start_ms: nextStart,
						duration_ms: Math.max(100, end - nextStart),
						source_in_ms: Math.max(
							0,
							current.sourceInMs + Math.round(shift * current.speed),
						),
					},
					false,
				);
			}
		};
		const onUp = () => {
			const current = dragRef.current;
			if (
				current?.mode === "move" &&
				targetTrackRef.current &&
				targetTrackRef.current !== current.trackId
			) {
				moveClipToTrack(current.clipId, targetTrackRef.current);
			}
			targetTrackRef.current = null;
			dragRef.current = null;
			setDrag(null);
			setSnapGuide(null);
		};
		window.addEventListener("pointermove", onMove);
		window.addEventListener("pointerup", onUp);
		return () => {
			window.removeEventListener("pointermove", onMove);
			window.removeEventListener("pointerup", onUp);
		};
	}, [drag, moveClipToTrack, snapTime, snapshot, updateClip]);

	useEffect(() => {
		if (!context) return;
		const close = () => setContext(null);
		const onKey = (event: KeyboardEvent) => {
			if (event.key === "Escape") close();
		};
		window.addEventListener("pointerdown", close);
		window.addEventListener("keydown", onKey);
		return () => {
			window.removeEventListener("pointerdown", close);
			window.removeEventListener("keydown", onKey);
		};
	}, [context]);

	// Premiere Pro 常用快捷键：V 选择、C 剃刀、S 吸附、Ctrl+K 在播放头分割、
	// 方向键微调选中片段或播放头、Home/End 跳到首尾、+/- 缩放时间轴。
	useEffect(() => {
		const onKey = (event: KeyboardEvent) => {
			handleTimelineKey(event, {
				doc,
				selectedClipId,
				playheadMs,
				context,
				durationMs,
				splitAt,
				updateClip,
				setPlayhead,
				setTool,
				setSnapping,
				setZoom,
			});
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [
		context,
		doc,
		durationMs,
		playheadMs,
		selectedClipId,
		setPlayhead,
		splitAt,
		updateClip,
	]);

	const ticks = [];
	const tickStep = zoom >= 2 ? 0.5 : zoom >= 1 ? 1 : 2;
	for (
		let second = 0;
		second <= durationMs / 1000 + tickStep;
		second += tickStep
	) {
		ticks.push(second);
	}

	const timeAtClientX = (clientX: number, lane: Element) => {
		const rect = lane.getBoundingClientRect();
		const ms = Math.max(0, ((clientX - rect.left) / pps) * 1000);
		return Math.round(ms / 100) * 100;
	};

	const onLaneDrop = (event: React.DragEvent, track: TimelineTrack) => {
		if (!event.dataTransfer.types.includes("text/asset-id")) return;
		event.preventDefault();
		event.stopPropagation();
		setDragOver(false);
		const id = event.dataTransfer.getData("text/asset-id");
		const asset = assetsById.get(id);
		if (!asset) return;
		addAsset(
			asset,
			timeAtClientX(event.clientX, event.currentTarget),
			track.id,
		);
	};

	const onScrollDrop = (event: React.DragEvent) => {
		if (!event.dataTransfer.types.includes("text/asset-id")) return;
		event.preventDefault();
		setDragOver(false);
		const id = event.dataTransfer.getData("text/asset-id");
		const asset = assetsById.get(id);
		if (!asset) return;
		const lane = (
			document.elementFromPoint(
				event.clientX,
				event.clientY,
			) as HTMLElement | null
		)?.closest<HTMLElement>(".timeline-lane[data-track-id]");
		if (lane?.dataset.trackId) {
			addAsset(asset, timeAtClientX(event.clientX, lane), lane.dataset.trackId);
			return;
		}
		addAsset(asset, playheadMs);
	};

	const contextFound = context ? findClip(doc, context.clipId) : null;
	const contextLocked = contextFound?.track.locked ?? false;

	return (
		<section
			className={`timeline-editor panel${tool === "razor" ? " razor-mode" : ""}`}
		>
			<header className="timeline-head">
				<div className="timeline-title">
					<b>时间轴</b>
					<span className="muted">
						{doc
							? `${doc.tracks.reduce((n, t) => n + t.clips.length, 0)} 个片段`
							: "—"}
					</span>
				</div>
				<div className="timeline-tools">
					<fieldset className="timeline-tool-group" aria-label="剪辑工具">
						<button
							type="button"
							className={tool === "select" ? "on" : ""}
							onClick={() => setTool("select")}
							title="选择工具 (V)"
							aria-label="选择工具"
						>
							▰
						</button>
						<button
							type="button"
							className={tool === "razor" ? "on" : ""}
							onClick={() => setTool("razor")}
							title="剃刀工具 (C)"
							aria-label="剃刀工具"
						>
							✂
						</button>
					</fieldset>
					<button
						type="button"
						className={`ghost small timeline-snap${snapping ? " on" : ""}`}
						onClick={() => setSnapping((value) => !value)}
						title="吸附到片段边缘、播放头与网格"
						aria-pressed={snapping}
					>
						吸附
					</button>
					<button
						type="button"
						className="ghost small"
						onClick={() => addTrack("video")}
						title="新增叠加视频轨"
					>
						+ 视频轨
					</button>
					<button
						type="button"
						className="ghost small"
						onClick={() => addTrack("audio")}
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
							if (event.key === "Enter" && subtitle.trim()) {
								addText(subtitle, playheadMs);
								setSubtitle("");
							}
						}}
					/>
					<button
						type="button"
						className="ghost small"
						onClick={() => {
							if (!subtitle.trim()) return;
							addText(subtitle, playheadMs);
							setSubtitle("");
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
				role="none"
				className={`timeline-scroll${dragOver ? " over" : ""}`}
				ref={scrollRef}
				onDragOver={(event) => {
					if (!event.dataTransfer.types.includes("text/asset-id")) return;
					event.preventDefault();
					event.dataTransfer.dropEffect = "copy";
					setDragOver(true);
				}}
				onDragLeave={(event) => {
					const next = event.relatedTarget as Node | null;
					if (!next || !event.currentTarget.contains(next)) setDragOver(false);
				}}
				onDrop={onScrollDrop}
			>
				<div className="timeline-inner" style={{ width: innerW + 76 }}>
					<button
						type="button"
						className="timeline-ruler"
						onClick={(event) => {
							const rect = event.currentTarget.getBoundingClientRect();
							const x = event.clientX - rect.left;
							setPlayhead(
								Math.max(0, Math.round(((x / pps) * 1000) / 100) * 100),
							);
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
					</button>

					{(doc?.tracks ?? []).map((track) => (
						<div
							className={`timeline-row${track.hidden ? " hidden" : ""}${
								track.muted ? " muted" : ""
							}`}
							key={track.id}
						>
							<div className="timeline-track-label">
								<b>{TRACK_LABEL[track.kind]}</b>
								<span>
									{track.kind === "text"
										? "字幕"
										: track.kind === "audio"
											? "音频"
											: track.id}
								</span>
								<div className="timeline-track-actions">
									{track.kind === "audio" ? (
										<button
											type="button"
											className={track.muted ? "on" : ""}
											onClick={() =>
												updateTrack(track.id, { muted: !track.muted })
											}
											title={track.muted ? "取消静音" : "静音轨"}
											aria-label={track.muted ? "取消静音" : "静音轨"}
										>
											{track.muted ? "M" : "m"}
										</button>
									) : (
										<button
											type="button"
											className={track.hidden ? "on" : ""}
											onClick={() =>
												updateTrack(track.id, { hidden: !track.hidden })
											}
											title={track.hidden ? "显示轨道" : "隐藏轨道"}
											aria-label={track.hidden ? "显示轨道" : "隐藏轨道"}
										>
											{track.hidden ? "○" : "◉"}
										</button>
									)}
									<button
										type="button"
										className={track.locked ? "on" : ""}
										onClick={() =>
											updateTrack(track.id, { locked: !track.locked })
										}
										title={track.locked ? "解锁此轨" : "锁定此轨"}
										aria-label={track.locked ? "解锁此轨" : "锁定此轨"}
									>
										{track.locked ? "🔒" : "🔓"}
									</button>
								</div>
							</div>
							<div
								role="none"
								className={`timeline-lane${track.locked ? " locked" : ""}${
									track.hidden ? " hidden" : ""
								}`}
								data-track-id={track.id}
								onDragOver={(event) => {
									if (!event.dataTransfer.types.includes("text/asset-id"))
										return;
									event.preventDefault();
									event.dataTransfer.dropEffect = "copy";
									setDragOver(true);
								}}
								onDrop={(event) => onLaneDrop(event, track)}
								onClick={(event) => {
									const rect = event.currentTarget.getBoundingClientRect();
									const x = event.clientX - rect.left;
									setPlayhead(
										Math.max(0, Math.round(((x / pps) * 1000) / 100) * 100),
									);
									onSelectClip(null);
									setContext(null);
								}}
							>
								{track.clips.map((clip) => {
									const asset = clip.asset_id
										? assetsById.get(clip.asset_id)
										: undefined;
									const disabled = clip.enabled === false;
									const speed = clip.speed ?? 1;
									const volume = clip.volume ?? 1;
									const hasFade =
										(clip.fade_in_ms ?? 0) > 0 || (clip.fade_out_ms ?? 0) > 0;
									return (
										<div
											key={clip.id}
											role="none"
											className={`timeline-clip ${track.kind}${
												selectedClipId === clip.id ? " on" : ""
											}${disabled ? " disabled" : ""}${
												track.locked ? " locked" : ""
											}${tool === "razor" ? " razor" : ""}`}
											style={{
												left: (clip.start_ms / 1000) * pps,
												width: Math.max(16, (clip.duration_ms / 1000) * pps),
											}}
											onClick={(event) => {
												event.stopPropagation();
												if (tool === "razor") {
													if (!track.locked) {
														const at = timeAtClientX(
															event.clientX,
															must(event.currentTarget.parentElement),
														);
														setPlayhead(at);
														splitAt(clip.id, at);
													}
													return;
												}
												onSelectClip(clip.id);
											}}
											onContextMenu={(event) => {
												event.preventDefault();
												event.stopPropagation();
												onSelectClip(clip.id);
												setContext({
													x: event.clientX,
													y: event.clientY,
													clipId: clip.id,
													trackId: track.id,
												});
											}}
											onPointerDown={(event) => {
												if (event.button !== 0) return;
												event.stopPropagation();
												onSelectClip(clip.id);
												if (tool === "razor" || track.locked) return;
												const target = event.target as HTMLElement;
												const mode =
													target.dataset.edge === "l"
														? "trim-l"
														: target.dataset.edge === "r"
															? "trim-r"
															: "move";
												const next: Drag = {
													mode,
													clipId: clip.id,
													trackId: track.id,
													startX: event.clientX,
													startMs: clip.start_ms,
													durationMs: clip.duration_ms,
													sourceInMs: clip.source_in_ms ?? 0,
													speed: Math.max(0.1, speed),
													recorded: false,
												};
												dragRef.current = next;
												targetTrackRef.current = track.id;
												setDrag(next);
											}}
											onDoubleClick={() => {
												if (!track.locked) splitAt(clip.id, playheadMs);
											}}
											title={
												track.locked
													? "轨道已锁定"
													: "拖动移动 · 拖两端修剪 · 双击在播放头分割 · 右键更多操作"
											}
										>
											{asset && asset.kind === "image" ? (
												<img
													className="clip-thumb"
													src={`/api/v1/assets/${encodeURIComponent(asset.id)}/thumb?w=160`}
													alt=""
													draggable={false}
												/>
											) : (
												<span className="clip-thumb placeholder">
													{asset?.kind === "audio"
														? "AUD"
														: asset?.kind === "video"
															? "▶"
															: ""}
												</span>
											)}
											<span className="clip-label">
												{clip.label || clip.text || "片段"}
											</span>
											<span className="clip-badges" aria-hidden="true">
												{disabled ? <em>停用</em> : null}
												{track.locked ? <em>锁</em> : null}
												{Math.abs(speed - 1) > 0.001 ? (
													<em>{speed.toFixed(2)}×</em>
												) : null}
												{Math.abs(volume - 1) > 0.001 ? (
													<em>{Math.round(volume * 100)}%</em>
												) : null}
												{hasFade ? <em>淡入出</em> : null}
												{clip.transition ? (
													<em>
														{TRANSITION_LABEL[clip.transition.kind] ??
															clip.transition.kind}
													</em>
												) : null}
											</span>
											{!track.locked ? (
												<>
													<span className="clip-edge l" data-edge="l" />
													<span className="clip-edge r" data-edge="r" />
												</>
											) : null}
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
					{snapGuide !== null ? (
						<div
							className="timeline-snap-line"
							style={{ left: 76 + (snapGuide / 1000) * pps }}
						/>
					) : null}
				</div>
			</div>

			{dragOver ? (
				<div className="timeline-drop-hint">松手加入时间轴</div>
			) : null}

			{context ? (
				<div
					role="none"
					className="timeline-context-overlay"
					onPointerDown={() => setContext(null)}
					onContextMenu={(event) => {
						event.preventDefault();
						setContext(null);
					}}
				>
					<div
						role="menu"
						className="timeline-context"
						style={{
							left: Math.max(4, Math.min(context.x, window.innerWidth - 190)),
							top: Math.max(4, Math.min(context.y, window.innerHeight - 260)),
						}}
						onPointerDown={(event) => event.stopPropagation()}
					>
						<button
							type="button"
							disabled={contextLocked}
							onClick={() => {
								splitAt(context.clipId, playheadMs);
								setContext(null);
							}}
						>
							在播放头分割
						</button>
						<button
							type="button"
							disabled={contextLocked}
							onClick={() => {
								if (contextFound) {
									updateClip(context.clipId, {
										enabled: contextFound.clip.enabled === false,
									});
								}
								setContext(null);
							}}
						>
							{contextFound?.clip.enabled === false ? "启用所选" : "停用所选"}
						</button>
						<button
							type="button"
							onClick={() => {
								copyClip(context.clipId);
								setContext(null);
							}}
						>
							复制
						</button>
						<button
							type="button"
							disabled={contextLocked}
							onClick={() => {
								const id = duplicateClip(context.clipId);
								if (id) onSelectClip(id);
								setContext(null);
							}}
						>
							复制已选片段
						</button>
						<button
							type="button"
							disabled={!clipboardReady}
							onClick={() => {
								const id = pasteClip(playheadMs);
								if (id) onSelectClip(id);
								setContext(null);
							}}
						>
							粘贴
						</button>
						<span className="sep" />
						<button
							type="button"
							disabled={contextLocked}
							onClick={() => {
								rippleDelete(context.clipId);
								onSelectClip(null);
								setContext(null);
							}}
						>
							波纹删除并左移
						</button>
						<button
							type="button"
							className="danger-text"
							disabled={contextLocked}
							onClick={() => {
								removeClip(context.clipId);
								onSelectClip(null);
								setContext(null);
							}}
						>
							删除
						</button>
					</div>
				</div>
			) : null}

			{selectedClipId ? (
				<ClipInspector
					doc={doc}
					clipId={selectedClipId}
					effects={effects}
					updateClip={updateClip}
					removeClip={removeClip}
					rippleDelete={rippleDelete}
					splitAt={splitAt}
					playheadMs={playheadMs}
					copyClip={copyClip}
					pasteClip={pasteClip}
					duplicateClip={duplicateClip}
					moveClipToTrack={moveClipToTrack}
					clipboardReady={clipboardReady}
					onSelectClip={onSelectClip}
				/>
			) : null}
		</section>
	);
}

type ClipSelectHandler = (id: string | null) => void;

function ClipInspector({
	doc,
	clipId,
	effects,
	updateClip,
	removeClip,
	rippleDelete,
	splitAt,
	playheadMs,
	copyClip,
	pasteClip,
	duplicateClip,
	moveClipToTrack,
	clipboardReady,
	onSelectClip,
}: {
	doc: TimelineDoc | null;
	clipId: string;
	effects: EffectTemplate[];
	updateClip: (
		clipId: string,
		patch: Partial<TimelineClip>,
		record?: boolean,
	) => void;
	removeClip: (clipId: string) => void;
	rippleDelete: (clipId: string) => void;
	splitAt: (clipId: string, atMs: number) => void;
	playheadMs: number;
	copyClip: (clipId: string) => void;
	pasteClip: (atMs: number, targetTrackId?: string) => string | null;
	duplicateClip: (clipId: string) => string | null;
	moveClipToTrack: (clipId: string, targetTrackId: string) => boolean;
	clipboardReady: boolean;
	onSelectClip: ClipSelectHandler;
}) {
	const found = findClip(doc, clipId);
	if (!found) return null;
	const { track, clip } = found;
	const locked = track.locked;
	const speed = clip.speed ?? 1;
	const volume = clip.volume ?? 1;
	const fadeIn = clip.fade_in_ms ?? 0;
	const fadeOut = clip.fade_out_ms ?? 0;
	const sourceIn = clip.source_in_ms ?? 0;
	const effect = clip.effect;
	const effectTemplates = effects.filter((template) =>
		["fade", "whip_pan", "freeze_zoom", "title_pop"].includes(
			template.renderer,
		),
	);
	const activeTemplate = effect?.template_id
		? effectTemplates.find((template) => template.id === effect.template_id)
		: undefined;
	const effectSelectValue = !effect
		? "none"
		: activeTemplate
			? `template:${activeTemplate.id}`
			: `renderer:${effect.kind}`;
	const applyEffectTemplate = (value: string) => {
		if (value === "none") {
			updateClip(clip.id, { effect: undefined });
			return;
		}
		if (value.startsWith("template:")) {
			const templateId = value.slice("template:".length);
			const template = effectTemplates.find(
				(item) => item.id === templateId,
			);
			if (!template) return;
			const kind = template.renderer as EffectKind;
			const params =
				template.params &&
				typeof template.params === "object" &&
				!Array.isArray(template.params)
					? { ...(template.params as Record<string, unknown>) }
					: {};
			const configured =
				typeof params.duration_ms === "number" &&
				Number.isFinite(params.duration_ms)
					? params.duration_ms
					: (EFFECT_DEFAULT_MS[kind] ?? 400);
			updateClip(clip.id, {
				effect: {
					kind,
					duration_ms: Math.min(
						clip.duration_ms,
						Math.max(1, Math.round(configured)),
					),
					template_id: template.id,
					params,
				},
			});
			return;
		}
		if (value.startsWith("renderer:")) {
			const kind = value.slice("renderer:".length) as EffectKind;
			updateClip(clip.id, {
				effect: {
					kind,
					duration_ms: Math.min(
						clip.duration_ms,
						EFFECT_DEFAULT_MS[kind] ?? 400,
					),
					params: effect?.params ?? {},
				},
			});
		}
	};
	const numeric = (
		event: React.ChangeEvent<HTMLInputElement>,
		fallback: number,
	) => {
		const value = Number(event.target.value);
		return Number.isFinite(value) ? value : fallback;
	};
	const moveTargets = (doc?.tracks ?? []).filter(
		(item) => item.kind === track.kind && item.id !== track.id,
	);
	return (
		<footer className="clip-inspector">
			<span className="muted">{track.id}</span>
			<label>
				<input
					type="checkbox"
					checked={clip.enabled !== false}
					disabled={locked}
					onChange={(event) =>
						updateClip(clip.id, { enabled: event.target.checked })
					}
				/>
				启用
			</label>
			<label>
				起点
				<input
					type="number"
					min={0}
					step={0.1}
					disabled={locked}
					value={(clip.start_ms / 1000).toFixed(1)}
					onChange={(event) =>
						updateClip(clip.id, {
							start_ms: Math.max(
								0,
								Math.round(numeric(event, clip.start_ms / 1000) * 1000),
							),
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
					disabled={locked}
					value={(clip.duration_ms / 1000).toFixed(1)}
					onChange={(event) =>
						updateClip(clip.id, {
							duration_ms: Math.max(
								100,
								Math.round(numeric(event, clip.duration_ms / 1000) * 1000),
							),
						})
					}
				/>
				s
			</label>
			{track.kind === "text" ? (
				<label className="clip-inspector-text">
					文本
					<input
						value={clip.text ?? ""}
						disabled={locked}
						onChange={(event) =>
							updateClip(clip.id, { text: event.target.value })
						}
					/>
				</label>
			) : (
				<>
					{(() => {
						const base = doc?.tracks.find((item) => item.kind === "video")?.id;
						if (track.kind !== "video" || track.id === base) return null;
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
										disabled={locked}
										value={transform.scale}
										onChange={(event) =>
											set({ scale: Number(event.target.value) })
										}
									/>
								</label>
								<label>
									横向 {transform.x.toFixed(2)}
									<input
										type="range"
										min={-1}
										max={1}
										step={0.05}
										disabled={locked}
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
										disabled={locked}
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
										disabled={locked}
										value={transform.opacity}
										onChange={(event) =>
											set({ opacity: Number(event.target.value) })
										}
									/>
								</label>
							</>
						);
					})()}
					<label>
						倍速 {speed.toFixed(2)}
						<input
							type="range"
							min={0.1}
							max={8}
							step={0.1}
							disabled={locked}
							value={speed}
							onChange={(event) =>
								updateClip(clip.id, { speed: Number(event.target.value) })
							}
						/>
					</label>
					<label>
						音量 {volume.toFixed(2)}
						<input
							type="range"
							min={0}
							max={2}
							step={0.05}
							disabled={locked}
							value={volume}
							onChange={(event) =>
								updateClip(clip.id, { volume: Number(event.target.value) })
							}
						/>
					</label>
					<label>
						淡入
						<input
							type="number"
							min={0}
							max={clip.duration_ms / 1000}
							step={0.1}
							disabled={locked}
							value={(fadeIn / 1000).toFixed(1)}
							onChange={(event) =>
								updateClip(clip.id, {
									fade_in_ms: Math.max(
										0,
										Math.round(numeric(event, fadeIn / 1000) * 1000),
									),
								})
							}
						/>
						s
					</label>
					<label>
						淡出
						<input
							type="number"
							min={0}
							max={clip.duration_ms / 1000}
							step={0.1}
							disabled={locked}
							value={(fadeOut / 1000).toFixed(1)}
							onChange={(event) =>
								updateClip(clip.id, {
									fade_out_ms: Math.max(
										0,
										Math.round(numeric(event, fadeOut / 1000) * 1000),
									),
								})
							}
						/>
						s
					</label>
					<label>
						入点
						<input
							type="number"
							min={0}
							step={0.1}
							disabled={locked}
							value={(sourceIn / 1000).toFixed(1)}
							onChange={(event) =>
								updateClip(clip.id, {
									source_in_ms: Math.max(
										0,
										Math.round(numeric(event, sourceIn / 1000) * 1000),
									),
								})
							}
						/>
						s
					</label>
					<label>
						转场
						<select
							aria-label="转场"
							disabled={locked}
							value={clip.transition?.kind ?? "cut"}
							onChange={(event) => {
								const kind = event.target.value as "cut" | "fade" | "dissolve";
								updateClip(clip.id, {
									transition:
										kind === "cut"
											? undefined
											: { kind, duration_ms: Math.min(300, clip.duration_ms) },
								});
							}}
						>
							<TransitionOptions />
						</select>
					</label>
					{moveTargets.length > 0 ? (
						<label>
							移动轨道
							<select
								value=""
								disabled={locked}
								onChange={(event) => {
									if (event.target.value)
										moveClipToTrack(clip.id, event.target.value);
								}}
							>
								<option value="">选择轨道</option>
								{moveTargets.map((target) => (
									<option
										key={target.id}
										value={target.id}
										disabled={target.locked}
									>
										{target.id}
									</option>
								))}
							</select>
						</label>
					) : null}
				</>
			)}
			{track.kind !== "audio" ? (
				<>
					<label>
						程序特效
						<select
							aria-label="程序特效"
							disabled={locked}
							data-testid="clip-effect-template"
							value={effectSelectValue}
							onChange={(event) =>
								applyEffectTemplate(event.target.value)
							}
						>
							<option value="none">无</option>
							{effectTemplates.map((template) => (
								<option
									key={`${template.scope}:${template.id}`}
									value={`template:${template.id}`}
								>
									{template.name}
								</option>
							))}
							{effect && !activeTemplate ? (
								<option value={`renderer:${effect.kind}`}>
									自定义 ·{" "}
									{EFFECT_LABEL[effect.kind] ?? effect.kind}
								</option>
							) : null}
						</select>
					</label>
					{effect ? (
						<label>
							特效时长
							<input
								type="number"
								min={0.1}
								max={clip.duration_ms / 1000}
								step={0.1}
								disabled={locked}
								value={(effect.duration_ms / 1000).toFixed(1)}
								onChange={(event) =>
									updateClip(clip.id, {
										effect: {
											...effect,
											duration_ms: Math.min(
												clip.duration_ms,
												Math.max(
													1,
													Math.round(numeric(event, 0.4) * 1000),
												),
											),
										},
									})
								}
							/>
						</label>
					) : null}
				</>
			) : null}
			<button
				type="button"
				className="ghost small"
				disabled={locked}
				onClick={() => splitAt(clip.id, playheadMs)}
			>
				分割
			</button>
			<button
				type="button"
				className="ghost small"
				onClick={() => copyClip(clip.id)}
			>
				复制
			</button>
			<button
				type="button"
				className="ghost small"
				disabled={locked}
				onClick={() => {
					const id = duplicateClip(clip.id);
					if (id) onSelectClip(id);
				}}
			>
				复制已选片段
			</button>
			<button
				type="button"
				className="ghost small"
				disabled={!clipboardReady || track.locked}
				onClick={() => {
					const id = pasteClip(playheadMs, track.id);
					if (id) onSelectClip(id);
				}}
			>
				粘贴
			</button>
			<button
				type="button"
				className="ghost small"
				disabled={locked}
				onClick={() => {
					rippleDelete(clip.id);
					onSelectClip(null);
				}}
			>
				波纹删除并左移
			</button>
			<button
				type="button"
				className="ghost small danger-text"
				disabled={locked}
				onClick={() => removeClip(clip.id)}
			>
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
