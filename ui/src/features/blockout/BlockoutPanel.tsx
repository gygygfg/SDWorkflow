import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, useState } from "react";

import { blockoutApi } from "../../shared/api/blockout";
import { jobsApi } from "../../shared/api/jobs";
import { assetsApi, projectsApi } from "../../shared/api/projects";
import type {
	Asset,
	BlockoutScene,
	BlockoutVideoResponse,
} from "../../shared/api/types";
import {
	animationDuration,
	animationFps,
	type BlockoutCameraKey,
	type CameraPose,
	cameraAt,
	cameraKeys,
	hasAnimation,
	keyframePoses,
	sampleTimes,
} from "./animation";
import {
	type BlockoutChannel,
	BlockoutViewer,
	type BlockoutViewerHandle,
} from "./BlockoutViewer";

type ExportMode = "current" | "keys" | "sequence";
type PlaybackCameraMode = "follow" | "fixed";

type FrameSpec = { pose?: CameraPose; time?: number; index: number };

type ExportOptions = {
	mode: ExportMode;
	fps: number;
	width: number;
	height: number;
	channel: BlockoutChannel;
};

type ExportResult = {
	last: Asset;
	count: number;
	frames: Asset[];
	options: ExportOptions;
};

type ExportContext = {
	projectId: string;
	viewer: BlockoutViewerHandle;
	scene: BlockoutScene;
	exportMode: ExportMode;
	exportFps: number;
	exportSize: string;
	exportChannel: BlockoutChannel;
	revision: number;
	setProgress: (value: { done: number; total: number } | null) => void;
};

function cloneCameraKey(key: BlockoutCameraKey): BlockoutCameraKey {
	return {
		time_s: key.time_s,
		position: [...key.position],
		target: [...key.target],
		fov: key.fov ?? null,
	};
}

function numberInput(raw: string): number | null {
	if (raw.trim() === "") return null;
	const value = Number(raw);
	return Number.isFinite(value) ? value : null;
}

function validateCameraKeys(keys: BlockoutCameraKey[]): string | null {
	let previous = -1;
	for (const key of keys) {
		if (!Number.isFinite(key.time_s) || key.time_s < 0 || key.time_s > 3600) {
			return "关键帧时间必须在 0 到 3600 秒之间";
		}
		if (key.time_s <= previous) {
			return "关键帧时间必须严格递增";
		}
		previous = key.time_s;
		for (const value of [...key.position, ...key.target]) {
			if (!Number.isFinite(value) || Math.abs(value) > 10_000) {
				return "相机坐标必须是 ±10000 以内的有限数值";
			}
		}
		const distance = Math.hypot(
			key.position[0] - key.target[0],
			key.position[1] - key.target[1],
			key.position[2] - key.target[2],
		);
		if (!Number.isFinite(distance) || distance < 1e-6) {
			return "相机位置不能和看向点重合";
		}
		if (
			key.fov != null &&
			(!Number.isFinite(key.fov) || key.fov < 10 || key.fov > 120)
		) {
			return "关键帧 FOV 必须在 10 到 120 度之间";
		}
	}
	return null;
}

function buildExportFrames(
	scene: BlockoutScene,
	mode: ExportMode,
	fps: number,
): { frames: FrameSpec[]; videoFps: number } {
	let videoFps = fps;
	if (mode === "current") return { frames: [{ index: 0 }], videoFps };
	const keyframes = keyframePoses(scene);
	if (!keyframes.length) throw new Error("场景没有 anim 关键帧");
	if (mode === "keys") {
		const frames = keyframes.map((frame, index) => ({
			pose: frame.pose,
			time: frame.time,
			index,
		}));
		return { frames, videoFps };
	}
	const times = sampleTimes(scene, fps, 72);
	const span = (times[times.length - 1] ?? 0) - (times[0] ?? 0);
	videoFps =
		times.length > 1 && span > 0
			? Math.min(60, Math.max(1, Math.round((times.length - 1) / span)))
			: fps;
	const frames = times.map((time, index) => ({
		pose: cameraAt(scene, time) ?? undefined,
		time,
		index,
	}));
	return { frames, videoFps };
}

function frameTags(
	frame: FrameSpec,
	mode: ExportMode,
	channel: BlockoutChannel,
	revision: number,
): Array<[string, string]> {
	const tags: Array<[string, string]> = [
		["origin", "blockout"],
		["blockout_channel", channel],
	];
	if (revision > 0) tags.push(["blockout_revision", String(revision)]);
	if (mode === "current") return tags;
	tags.push(["blockout_anim", mode === "keys" ? "key" : "sequence"]);
	tags.push([
		mode === "keys" ? "blockout_key_index" : "blockout_frame_index",
		String(frame.index),
	]);
	if (frame.time !== undefined) {
		tags.push(["blockout_time_ms", String(Math.round(frame.time * 1000))]);
	}
	return tags;
}

async function exportOneFrame(
	ctx: ExportContext,
	frame: FrameSpec,
	width: number,
	height: number,
): Promise<Asset> {
	const blob = await ctx.viewer.renderPng({
		width,
		height,
		channel: ctx.exportChannel,
		pose: frame.pose,
	});
	const file = new File(
		[blob],
		`blockout-${ctx.exportMode}-${frame.index}.png`,
		{
			type: "image/png",
		},
	);
	const uploaded = await projectsApi.uploadAsset(ctx.projectId, file);
	const tags = frameTags(
		frame,
		ctx.exportMode,
		ctx.exportChannel,
		ctx.revision,
	);
	for (const [key, value] of tags) {
		try {
			await assetsApi.addLabel(uploaded.data.id, key, value);
		} catch {
			// 标签失败不影响图片已经入库。
		}
	}
	return uploaded.data;
}

async function runBlockoutExport(
	ctx: ExportContext,
	scene: BlockoutScene,
): Promise<ExportResult> {
	const [width, height] = ctx.exportSize.split("x").map(Number);
	const { frames, videoFps } = buildExportFrames(
		scene,
		ctx.exportMode,
		ctx.exportFps,
	);
	ctx.setProgress({ done: 0, total: frames.length });
	const saved: Asset[] = [];
	let last: Asset | null = null;
	for (const frame of frames) {
		const asset = await exportOneFrame(ctx, frame, width, height);
		saved.push(asset);
		last = asset;
		ctx.setProgress({ done: frame.index + 1, total: frames.length });
	}
	if (!last) throw new Error("没有生成任何图片");
	return {
		last,
		count: frames.length,
		frames: saved,
		options: {
			mode: ctx.exportMode,
			fps: videoFps,
			width,
			height,
			channel: ctx.exportChannel,
		},
	};
}

export function BlockoutPanel({ projectId }: { projectId: string | null }) {
	const queryClient = useQueryClient();
	const query = useQuery({
		queryKey: ["blockout", projectId],
		queryFn: () => blockoutApi.get(projectId as string),
		enabled: Boolean(projectId),
	});
	const [text, setText] = useState("");
	const [revision, setRevision] = useState(0);
	const [aiPrompt, setAiPrompt] = useState("");
	const [jobId, setJobId] = useState<string | null>(null);
	const [exportSize, setExportSize] = useState("1280x720");
	const [exportChannel, setExportChannel] = useState<BlockoutChannel>("rgb");
	const [exportMode, setExportMode] = useState<ExportMode>("current");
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
	const [cameraMode, setCameraMode] = useState<PlaybackCameraMode>("fixed");
	const [selectedKeyIndex, setSelectedKeyIndex] = useState<number | null>(null);
	const [frameError, setFrameError] = useState<string | null>(null);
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
				error: error instanceof Error ? error.message : "JSON 解析失败",
			};
		}
	}, [text]);

	const duration = parsed.scene ? animationDuration(parsed.scene) : 0;
	const fps = parsed.scene ? animationFps(parsed.scene) : 24;
	const anim = parsed.scene ? hasAnimation(parsed.scene) : false;
	const frameKeys = parsed.scene ? cameraKeys(parsed.scene) : [];
	const selectedKey =
		selectedKeyIndex == null ? null : (frameKeys[selectedKeyIndex] ?? null);

	useEffect(() => {
		if (!playing || !parsed.scene || !anim) return;
		const frameStep = 1 / Math.max(1, fps);
		const delay = Math.max(16, Math.round(1000 / Math.max(1, fps)));
		const id = window.setInterval(() => {
			setPreviewTime((current) => {
				const next = (current ?? 0) + frameStep;
				return next > duration ? 0 : next;
			});
		}, delay);
		return () => window.clearInterval(id);
	}, [playing, parsed.scene, anim, duration, fps]);

	const writeScene = (
		scene: BlockoutScene,
		options?: { time?: number | null; selected?: number | null },
	) => {
		setText(JSON.stringify(scene, null, 2));
		setPlaying(false);
		setFrameError(null);
		if (options && "time" in options) setPreviewTime(options.time ?? null);
		if (options && "selected" in options) {
			setSelectedKeyIndex(options.selected ?? null);
		}
	};

	const updateAnimation = (
		scene: BlockoutScene,
		keys: BlockoutCameraKey[],
	): BlockoutScene => {
		if (keys.length === 0) {
			const next = { ...scene };
			delete next.anim;
			return next;
		}
		return {
			...scene,
			anim: {
				fps: scene.anim?.fps ?? 24,
				keys,
			},
		};
	};

	const captureCurrentFrame = () => {
		if (!parsed.scene || !viewerRef.current) return;
		const pose = viewerRef.current.getPose();
		if (!pose) return;
		const time = previewTime ?? 0;
		const keys = frameKeys.map(cloneCameraKey);
		const existing = keys.findIndex(
			(key) => Math.abs(key.time_s - time) < 0.005,
		);
		const nextKey: BlockoutCameraKey = {
			time_s: Math.max(0, Math.round(time * 1000) / 1000),
			position: [...pose.position],
			target: [...pose.target],
			fov: pose.fov,
		};
		if (existing >= 0) keys[existing] = nextKey;
		else keys.push(nextKey);
		keys.sort((left, right) => left.time_s - right.time_s);
		const error = validateCameraKeys(keys);
		if (error) {
			setFrameError(error);
			return;
		}
		const selected = keys.findIndex(
			(key) => Math.abs(key.time_s - nextKey.time_s) < 1e-6,
		);
		writeScene(updateAnimation(parsed.scene, keys), {
			time: nextKey.time_s,
			selected,
		});
	};

	const updateSelectedFrame = (
		updater: (key: BlockoutCameraKey) => BlockoutCameraKey,
	) => {
		if (!parsed.scene || selectedKeyIndex == null) return;
		const keys = frameKeys.map(cloneCameraKey);
		const current = keys[selectedKeyIndex];
		if (!current) return;
		const updated = cloneCameraKey(updater(current));
		keys[selectedKeyIndex] = updated;
		keys.sort((left, right) => left.time_s - right.time_s);
		const error = validateCameraKeys(keys);
		if (error) {
			setFrameError(error);
			return;
		}
		const selected = keys.findIndex(
			(key) => Math.abs(key.time_s - updated.time_s) < 1e-6,
		);
		writeScene(updateAnimation(parsed.scene, keys), {
			time: updated.time_s,
			selected,
		});
	};

	const updateSelectedFrameVector = (
		field: "position" | "target",
		axis: 0 | 1 | 2,
		value: number,
	) => {
		updateSelectedFrame((key) => {
			const vector = [...key[field]] as [number, number, number];
			vector[axis] = value;
			return { ...key, [field]: vector };
		});
	};

	const deleteSelectedFrame = () => {
		if (!parsed.scene || selectedKeyIndex == null) return;
		const keys = frameKeys
			.map(cloneCameraKey)
			.filter((_, index) => index !== selectedKeyIndex);
		const nextSelected = keys.length
			? Math.min(selectedKeyIndex, keys.length - 1)
			: null;
		writeScene(updateAnimation(parsed.scene, keys), {
			time: nextSelected == null ? null : (keys[nextSelected]?.time_s ?? 0),
			selected: nextSelected,
		});
	};

	const changeAnimationFps = (fps: number) => {
		if (!parsed.scene) return;
		writeScene({
			...parsed.scene,
			anim: {
				fps: Math.max(1, Math.min(60, Math.round(fps))),
				keys: frameKeys.map(cloneCameraKey),
			},
		});
	};

	const save = useMutation({
		mutationFn: () => {
			if (!projectId) throw new Error("先选择一个工程");
			if (!parsed.scene) throw new Error("JSON 不能为空");
			return blockoutApi.save(projectId, parsed.scene, revision);
		},
		onSuccess: (result) => {
			const data = result.data;
			if (data.scene) setText(JSON.stringify(data.scene, null, 2));
			setRevision(data.revision);
			queryClient.setQueryData(["blockout", projectId], result);
		},
	});

	const plan = useMutation({
		mutationFn: () => {
			if (!projectId) throw new Error("先选择一个工程");
			return jobsApi.create({
				project_id: projectId,
				kind: "text",
				input: {
					prompt: aiPrompt.trim(),
					format: "blockout",
					max_objects: 30,
				},
			});
		},
		onSuccess: (result) => setJobId(result.data.id),
	});

	const job = useQuery({
		queryKey: ["blockout-job", jobId],
		queryFn: () => jobsApi.get(jobId as string),
		enabled: Boolean(jobId),
		refetchInterval: (query) => {
			const state = query.state.data?.data.state;
			return state === "queued" || state === "running" ? 2000 : false;
		},
	});
	const aiScene = (
		job.data?.data.output as { scene?: BlockoutScene } | null | undefined
	)?.scene;

	const exportImages = useMutation({
		mutationFn: async () => {
			if (!projectId) throw new Error("先选择一个工程");
			if (!viewerRef.current) throw new Error("预览还没准备好");
			if (!parsed.scene) throw new Error("JSON 不能为空");
			return runBlockoutExport(
				{
					projectId,
					viewer: viewerRef.current,
					scene: parsed.scene,
					exportMode,
					exportFps,
					exportSize,
					exportChannel,
					revision,
					setProgress: setExportProgress,
				},
				parsed.scene,
			);
		},
		onSuccess: ({ last, count, frames, options }) => {
			setExported(last);
			setExportCount(count);
			setExportedFrames(frames);
			setExportedOptions(options);
			setComposed(null);
			setExportProgress(null);
			void queryClient.invalidateQueries({ queryKey: ["assets", projectId] });
		},
	});

	const composeVideo = useMutation({
		mutationFn: () => {
			if (!projectId) throw new Error("先选择一个工程");
			if (exportedFrames.length < 2) throw new Error("至少需要 2 帧");
			const options = exportedOptions;
			if (!options) throw new Error("先导出一段运镜序列");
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
			void queryClient.invalidateQueries({ queryKey: ["assets", projectId] });
		},
	});

	const template = () => {
		setText(
			JSON.stringify(query.data?.data.template ?? { version: 1 }, null, 2),
		);
		setPreviewTime(null);
		setSelectedKeyIndex(null);
		setFrameError(null);
		setPlaying(false);
	};

	const reset = () => {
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
		setPreviewTime(null);
		setSelectedKeyIndex(null);
		setFrameError(null);
		setPlaying(false);
	};

	const stopPlayback = () => {
		setPlaying(false);
		setPreviewTime(null);
		setCameraMode("fixed");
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
						{query.data?.data.exists ? "" : " · 还没保存"}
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
						{plan.isPending ? "提交中…" : "AI 生成白模"}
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
							onClick={() => {
								writeScene(aiScene, { time: null, selected: null });
							}}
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
						{save.isPending ? "保存中…" : "保存白模"}
					</button>
					<span className="muted">
						{(parsed.scene?.objects ?? []).length} 个对象 ·{" "}
						{(parsed.scene?.lights ?? []).length} 盏灯
						{anim ? ` · ${duration.toFixed(1)}s 运镜` : ""}
					</span>
				</div>

				{parsed.scene ? (
					<section className="blockout-animation-panel">
						<div className="blockout-timeline">
							<button
								className="ghost"
								type="button"
								disabled={!anim}
								onClick={() => {
									if (!anim) return;
									setPreviewTime((time) => time ?? 0);
									setPlaying((value) => !value);
								}}
							>
								{playing ? "暂停" : "播放"}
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
							<span className="muted blockout-time-readout">
								{(previewTime ?? 0).toFixed(2)}s / {duration.toFixed(2)}s
							</span>
							<div
								className="blockout-view-mode"
								role="toolbar"
								aria-label="播放视角"
							>
								<button
									type="button"
									className={cameraMode === "follow" ? "on" : ""}
									aria-pressed={cameraMode === "follow"}
									data-testid="blockout-camera-follow"
									onClick={() => {
										setCameraMode("follow");
										setPreviewTime((time) => time ?? 0);
									}}
								>
									跟随视角
								</button>
								<button
									type="button"
									className={cameraMode === "fixed" ? "on" : ""}
									aria-pressed={cameraMode === "fixed"}
									data-testid="blockout-camera-fixed"
									onClick={() => setCameraMode("fixed")}
								>
									固定视角
								</button>
							</div>
							<button className="ghost" type="button" onClick={stopPlayback}>
								回到自由视角
							</button>
						</div>

						<div className="blockout-frame-toolbar">
							<button
								type="button"
								disabled={!parsed.scene}
								data-testid="blockout-capture-view"
								onClick={captureCurrentFrame}
							>
								捕获当前视角
							</button>
							<label className="blockout-inline-field">
								运镜帧率
								<select
									aria-label="运镜帧率"
									value={parsed.scene.anim?.fps ?? 24}
									onChange={(event) =>
										changeAnimationFps(Number(event.target.value))
									}
								>
									<option value={12}>12 fps</option>
									<option value={24}>24 fps</option>
									<option value={30}>30 fps</option>
									<option value={60}>60 fps</option>
								</select>
							</label>
							<span className="muted">{frameKeys.length} 个关键帧</span>
							{frameError ? (
								<span className="form-error" role="alert">
									{frameError}
								</span>
							) : null}
						</div>

						<div className="blockout-frame-workspace">
							<ul className="blockout-key-list" data-testid="blockout-key-list">
								{frameKeys.map((key, index) => (
									<li key={`${key.time_s}-${JSON.stringify(key)}`}>
										<button
											type="button"
											className={selectedKeyIndex === index ? "active" : ""}
											data-testid={`blockout-key-${index}`}
											onClick={() => {
												setPlaying(false);
												setCameraMode("follow");
												setPreviewTime(key.time_s);
												setSelectedKeyIndex(index);
											}}
										>
											<span>帧 {index + 1}</span>
											<b>{key.time_s.toFixed(2)}s</b>
											<span className="muted">
												FOV {Math.round(key.fov ?? 45)}°
											</span>
										</button>
									</li>
								))}
								{frameKeys.length === 0 ? (
									<li className="muted">还没有关键帧，调整视角后点捕获。</li>
								) : null}
							</ul>

							{selectedKey ? (
								<div
									className="blockout-key-editor"
									data-testid="blockout-key-editor"
								>
									<div className="blockout-key-editor-head">
										<b>编辑帧 {(selectedKeyIndex ?? 0) + 1}</b>
										<button
											type="button"
											className="ghost small"
											data-testid="blockout-delete-key"
											onClick={deleteSelectedFrame}
										>
											删除关键帧
										</button>
									</div>
									<div className="blockout-key-grid">
										<label>
											时间 (s)
											<input
												type="number"
												min={0}
												max={3600}
												step={0.05}
												aria-label="关键帧时间"
												value={selectedKey.time_s}
												onChange={(event) => {
													const value = numberInput(event.target.value);
													if (value != null) {
														updateSelectedFrame((key) => ({
															...key,
															time_s: value,
														}));
													}
												}}
											/>
										</label>
										<label>
											FOV
											<input
												type="number"
												min={10}
												max={120}
												step={1}
												aria-label="关键帧 FOV"
												data-testid="blockout-key-fov"
												value={selectedKey.fov ?? 45}
												onChange={(event) => {
													const value = numberInput(event.target.value);
													if (value != null) {
														updateSelectedFrame((key) => ({
															...key,
															fov: value,
														}));
													}
												}}
											/>
										</label>
										{(["position", "target"] as const).map((field) =>
											(["X", "Y", "Z"] as const).map((axis, index) => (
												<label key={`${field}-${axis}`}>
													{field === "position" ? "机位" : "看向"} {axis}
													<input
														type="number"
														step={0.1}
														aria-label={`关键帧${field === "position" ? "位置" : "看向"} ${axis}`}
														value={selectedKey[field][index] ?? 0}
														onChange={(event) => {
															const value = numberInput(event.target.value);
															if (value != null) {
																updateSelectedFrameVector(
																	field,
																	index as 0 | 1 | 2,
																	value,
																);
															}
														}}
													/>
												</label>
											)),
										)}
									</div>
								</div>
							) : (
								<p className="muted blockout-key-empty">
									点选一个关键帧后，可编辑时间、机位、看向点与 FOV。
								</p>
							)}
						</div>
					</section>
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
					{exportMode === "sequence" ? (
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
							? "出图中…"
							: exportMode === "current"
								? "当前视角出图"
								: "导出运镜"}
					</button>
					{exportProgress ? (
						<span className="muted">
							{exportProgress.done}/{exportProgress.total}
						</span>
					) : null}
				</div>

				{parsed.error ? (
					<p className="form-error">JSON 错误：{parsed.error}</p>
				) : null}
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
						{exportedOptions?.mode === "sequence" &&
						exportedFrames.length >= 2 ? (
							<button
								type="button"
								onClick={() => composeVideo.mutate()}
								disabled={composeVideo.isPending}
							>
								{composeVideo.isPending
									? "合成中…"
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
							已合成 {composed.frames} 帧 /{" "}
							{(composed.duration_ms / 1000).toFixed(2)}s ·{" "}
							{composed.deduplicated ? "复用已有素材" : "已入库"}：
							{composed.asset.rel_path}
						</span>
					</div>
				) : null}

				<div className="blockout-stage">
					{parsed.scene ? (
						<BlockoutViewer
							ref={viewerRef}
							scene={parsed.scene}
							previewTime={cameraMode === "follow" ? previewTime : null}
							followCamera={cameraMode === "follow"}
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
								setSelectedKeyIndex(null);
								setFrameError(null);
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
