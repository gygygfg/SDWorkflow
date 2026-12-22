import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { branchesApi } from "../../shared/api/branches";
import { ApiError } from "../../shared/api/client";
import { projectsApi } from "../../shared/api/projects";
import { timelineApi } from "../../shared/api/timeline";
import type {
	Asset,
	ClipTransform,
	TimelineClip,
	TimelineDoc,
	TransitionKind,
} from "../../shared/api/types";
import { must } from "../../shared/must";
import {
	createTimelineBranch,
	DEFAULT_CLIP_MS,
	DEFAULT_TRANSITION_MS,
	endOf,
	invalidateAfterBranchSwitch,
	invalidateBranchList,
	newTimelineClip,
	saveTimelineDoc,
	switchTimelineBranch,
	TrackSelectOptions,
	TransitionOptions,
	trackFor,
	transformOf,
	videoTracksOf,
} from "./timelineShared";

export function TimelinePanel({ projectId }: { projectId: string }) {
	const queryClient = useQueryClient();
	const [doc, setDoc] = useState<TimelineDoc | null>(null);
	const [failedSaveSignature, setFailedSaveSignature] = useState<string | null>(
		null,
	);
	const [subtitle, setSubtitle] = useState("");
	const [targetTrackId, setTargetTrackId] = useState<string | null>(null);
	const [branchName, setBranchName] = useState("");
	const docRef = useRef<TimelineDoc | null>(null);
	const lastServerDocRef = useRef<TimelineDoc | null>(null);
	docRef.current = doc;

	const branches = useQuery({
		queryKey: ["branches", projectId],
		queryFn: () => branchesApi.list(projectId),
	});
	const currentBranch = branches.data?.data.find((branch) => branch.is_current);
	const branchId = currentBranch?.id;

	const timeline = useQuery({
		queryKey: ["timeline", projectId, branchId],
		queryFn: () => timelineApi.get(projectId, must(branchId)),
		enabled: !!branchId,
	});

	const assets = useQuery({
		queryKey: ["assets", projectId],
		queryFn: () => projectsApi.assets(projectId, 100),
	});

	// 切分支时先清空本地草稿，避免把上一个分支的文档画到新分支上。
	useEffect(() => {
		void branchId;
		setDoc(null);
		docRef.current = null;
		lastServerDocRef.current = null;
		setFailedSaveSignature(null);
	}, [branchId]);

	useEffect(() => {
		if (!timeline.data) return;
		const serverDoc = timeline.data.data.doc;
		const current = docRef.current;
		const previousServer = lastServerDocRef.current;
		const untouched =
			!current ||
			(previousServer !== null &&
				JSON.stringify(current) === JSON.stringify(previousServer));
		if (untouched) {
			docRef.current = serverDoc;
			setDoc(serverDoc);
		}
		lastServerDocRef.current = serverDoc;
	}, [timeline.data]);

	const save = useMutation({
		mutationFn: () => {
			if (!doc || !timeline.data || !branchId) {
				throw new Error("时间轴还没有加载完成");
			}
			return saveTimelineDoc(
				projectId,
				branchId,
				doc,
				timeline.data.data.revision,
			);
		},
		onMutate: () => ({ doc, branchId }),
		onSuccess: (result, _variables, context) => {
			if (context?.branchId) {
				queryClient.setQueryData(
					["timeline", projectId, context.branchId],
					result,
				);
				void queryClient.invalidateQueries({
					queryKey: ["export-check", projectId],
				});
			}
			const latest = docRef.current;
			if (
				context?.branchId === branchId &&
				latest &&
				context.doc &&
				JSON.stringify(latest) === JSON.stringify(context.doc)
			) {
				const saved = result.data.doc;
				docRef.current = saved;
				setDoc(saved);
			}
		},
	});

	const switchBranch = useMutation({
		mutationFn: (target: string) => switchTimelineBranch(projectId, target),
		onSuccess: () => {
			setDoc(null);
			invalidateAfterBranchSwitch(queryClient, projectId);
		},
	});

	const createBranch = useMutation({
		mutationFn: () => createTimelineBranch(projectId, branchName, branchId),
		onSuccess: () => {
			setBranchName("");
			invalidateBranchList(queryClient, projectId);
		},
	});

	const dirty =
		!!doc &&
		!!timeline.data &&
		JSON.stringify(doc) !== JSON.stringify(timeline.data.data.doc);

	const saveSignature = doc && branchId ? JSON.stringify(doc) : "";
	const saveNow = save.mutate;
	const savePending = save.isPending;
	useEffect(() => {
		if (
			!doc ||
			!branchId ||
			!timeline.data ||
			!dirty ||
			savePending ||
			failedSaveSignature === saveSignature
		) {
			return;
		}
		const timer = window.setTimeout(() => {
			saveNow(undefined, {
				onSuccess: () => setFailedSaveSignature(null),
				onError: () => setFailedSaveSignature(saveSignature),
			});
		}, 700);
		return () => window.clearTimeout(timer);
	}, [
		branchId,
		doc,
		dirty,
		failedSaveSignature,
		saveSignature,
		saveNow,
		savePending,
		timeline.data,
	]);

	const requestSwitch = async (target: string) => {
		if (!branchId || target === branchId) return;
		try {
			if (dirty && doc) {
				if (!window.confirm("当前分支有未保存修改，先保存再切换？")) return;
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
		if (
			asset.kind !== "image" &&
			asset.kind !== "video" &&
			asset.kind !== "audio"
		) {
			return;
		}
		edit((next) => {
			const kind = asset.kind === "audio" ? "audio" : "video";
			const target =
				kind === "video" && targetTrackId
					? next.tracks.find(
							(track) => track.kind === "video" && track.id === targetTrackId,
						)
					: undefined;
			const track = target ?? trackFor(next, kind);
			const overlay = kind === "video" && track !== videoTracksOf(next)[0];
			track.clips.push(newTimelineClip(asset, endOf(track), overlay));
		});
	};

	const addOverlayTrack = () => {
		let created: string | null = null;
		edit((next) => {
			const count = videoTracksOf(next).length;
			const id = `v${count + 1}`;
			next.tracks.push({ id, kind: "video", clips: [] });
			created = id;
		});
		if (created) setTargetTrackId(created);
	};

	const addSubtitle = () => {
		const text = subtitle.trim();
		if (!text) return;
		edit((next) => {
			const track = trackFor(next, "text");
			track.clips.push({
				id: `clip_${crypto.randomUUID()}`,
				asset_id: null,
				start_ms: endOf(track),
				duration_ms: DEFAULT_CLIP_MS,
				label: text,
				text,
			});
		});
		setSubtitle("");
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
	const targetId = targetTrackId ?? baseVideoId ?? "";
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
						value={branchId ?? ""}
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
				<span className="badge active">当前 {currentBranch?.name ?? "…"}</span>
				<input
					aria-label="新分支名"
					value={branchName}
					onChange={(event) => setBranchName(event.target.value)}
					placeholder="新分支名"
					maxLength={64}
				/>
				<button
					type="button"
					className="ghost small"
					onClick={() => createBranch.mutate()}
					disabled={!branchId || !branchName.trim() || createBranch.isPending}
				>
					{createBranch.isPending ? "创建中…" : "新建分支"}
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
				<span>
					revision {revision}
					{dirty ? " · 未保存" : ""}
				</span>
			</div>

			<div className="timeline-assets">
				<label className="clip-duration">
					落位轨道
					<select
						aria-label="落位轨道"
						value={targetId}
						onChange={(event) => setTargetTrackId(event.target.value)}
					>
						<TrackSelectOptions
							baseValue={baseVideoId ?? ""}
							tracks={videoTracks}
						/>
					</select>
				</label>
				{assets.data?.data.length === 0 ? (
					<p className="muted">先导入素材，再加入时间轴。</p>
				) : null}
				{assets.data?.data.map((asset) => {
					const label = asset.rel_path.split("/").pop();
					const supported =
						asset.kind === "image" ||
						asset.kind === "video" ||
						asset.kind === "audio";
					return (
						<button
							type="button"
							key={asset.id}
							className="ghost small"
							onClick={() => addAsset(asset)}
							disabled={!supported}
						>
							加入
							{asset.kind === "audio"
								? "音频轨道"
								: targetIsOverlay
									? "叠加轨道"
									: "视频轨道"}{" "}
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
				<button
					type="button"
					className="ghost"
					onClick={addSubtitle}
					disabled={!subtitle.trim()}
				>
					添加字幕
				</button>
				<button type="button" className="ghost" onClick={addOverlayTrack}>
					添加叠加轨道
				</button>
			</div>

			{!current || current.tracks.every((track) => track.clips.length === 0) ? (
				<p className="muted">时间轴为空</p>
			) : (
				current.tracks.map((track) => {
					if (track.clips.length === 0) return null;
					const isBaseVideo =
						track.kind === "video" && track.id === baseVideoId;
					const overlayIndex = videoTracks.findIndex(
						(item) => item.id === track.id,
					);
					return (
						<div key={track.id} className="timeline-track">
							<div className="section-subtitle">
								{track.kind === "video"
									? isBaseVideo
										? "视频（主轨）"
										: `视频（叠加轨 ${overlayIndex}）`
									: track.kind === "audio"
										? "音频"
										: "字幕"}
								<span>{track.clips.length}</span>
							</div>
							<ul className="timeline-clips">
								{track.clips.map((clip) => (
									<li key={clip.id} className="timeline-clip">
										<span className="clip-time">
											{(clip.start_ms / 1000).toFixed(1)}s –{" "}
											{((clip.start_ms + clip.duration_ms) / 1000).toFixed(1)}s
										</span>
										{track.kind === "text" ? (
											<input
												className="clip-text"
												value={clip.text ?? ""}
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
													value={clip.transition?.kind ?? "cut"}
													onChange={(event) => {
														const kind = event.target.value as TransitionKind;
														updateClip(clip.id, {
															transition:
																kind === "cut"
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
													<TransitionOptions />
												</select>
												{clip.transition ? (
													<label className="clip-duration">
														转场时长
														<input
															type="number"
															min={0.1}
															step={0.1}
															max={clip.duration_ms / 1000}
															value={(
																clip.transition.duration_ms / 1000
															).toFixed(1)}
															onChange={(event) =>
																updateClip(clip.id, {
																	transition: {
																		kind: must(clip.transition).kind,
																		duration_ms: Math.max(
																			100,
																			Math.min(
																				clip.duration_ms,
																				Math.round(
																					Number(event.target.value) * 1000,
																				),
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
										{track.kind === "video" && !isBaseVideo
											? (() => {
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
												})()
											: null}
										<button
											type="button"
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
				{error ? <span className="form-error">{error}</span> : null}
				{timeline.isError ? (
					<span className="form-error">时间轴加载失败</span>
				) : null}
			</div>
		</section>
	);
}
