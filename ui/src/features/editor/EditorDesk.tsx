import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useState } from "react";
import { ComponentScope } from "../../app/ComponentScope";
import { adobeApi } from "../../shared/api/adobe";
import { effectsApi, effectsQueryKey } from "../../shared/api/effects";
import { projectsApi } from "../../shared/api/projects";
import type { Asset } from "../../shared/api/types";
import {
	workflowsApi,
	workflowsQueryKey,
} from "../../shared/api/workflows";
import { isExternalFileDrag } from "../../shared/dnd";
import { must } from "../../shared/must";
import { invalidateProjectAssets } from "../../shared/query";
import { type PhotoAsset, PhotoEditor } from "../photo/PhotoEditor";
import { ProjectsSidebar } from "../projects/ProjectsSidebar";
import { TrackSelectOptions } from "../timeline/timelineShared";
import { WorkflowInputEditor } from "../workflows/WorkflowInputEditor";
import { AssetSidebar } from "./AssetSidebar";
import { PreviewStage } from "./PreviewStage";
import { TimelineEditor } from "./TimelineEditor";
import { useTimeline } from "./useTimeline";

type Props = {
	projectId: string | null;
	onSelectProject: (id: string) => void;
	onGoConfig: () => void;
	focusAssetId?: string | null;
	onFocusConsumed?: () => void;
	onOpenReview: (assetId: string) => void;
};

type TimelineApi = ReturnType<typeof useTimeline>;

function isEditableTarget(target: HTMLElement | null): boolean {
	if (!target) return false;
	return (
		["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName) ||
		target.isContentEditable
	);
}

function controlOwnsShortcut(target: HTMLElement | null): boolean {
	return Boolean(target?.closest('button, a, [role="button"]'));
}

function handleEditorSave(
	event: KeyboardEvent,
	timeline: TimelineApi,
): boolean {
	if (event.key.toLowerCase() !== "s") return false;
	event.preventDefault();
	if (timeline.dirty) timeline.save.mutate();
	return true;
}

function handleEditorModKey(
	event: KeyboardEvent,
	ctx: {
		timeline: TimelineApi;
		selectedClipId: string | null;
		playheadMs: number;
		targetTrackId: string;
		setSelectedClipId: (id: string | null) => void;
	},
): void {
	const key = event.key.toLowerCase();
	if (key === "z") {
		event.preventDefault();
		if (event.shiftKey) ctx.timeline.redo();
		else ctx.timeline.undo();
		return;
	}
	if (key === "y") {
		event.preventDefault();
		ctx.timeline.redo();
		return;
	}
	if (key === "c") {
		if (!ctx.selectedClipId) return;
		event.preventDefault();
		ctx.timeline.copyClip(ctx.selectedClipId);
		return;
	}
	if (key === "v") {
		event.preventDefault();
		const id = ctx.timeline.pasteClip(
			ctx.playheadMs,
			ctx.targetTrackId || undefined,
		);
		if (id) ctx.setSelectedClipId(id);
		return;
	}
	if (key === "d") {
		event.preventDefault();
		if (!ctx.selectedClipId) {
			ctx.setSelectedClipId(null);
			return;
		}
		const id = ctx.timeline.duplicateClip(ctx.selectedClipId);
		if (id) ctx.setSelectedClipId(id);
	}
}

function handleEditorPlainKey(
	event: KeyboardEvent,
	ctx: {
		timeline: TimelineApi;
		selectedClipId: string | null;
		setPlaying: (updater: (value: boolean) => boolean) => void;
		setSelectedClipId: (id: string | null) => void;
	},
): void {
	const target = event.target as HTMLElement | null;
	if (event.code === "Space") {
		if (controlOwnsShortcut(target)) return;
		event.preventDefault();
		ctx.setPlaying((value) => !value);
		return;
	}
	if (event.key !== "Backspace" && event.key !== "Delete") return;
	if (controlOwnsShortcut(target)) return;
	const clipId = ctx.selectedClipId;
	if (!clipId) return;
	event.preventDefault();
	if (event.shiftKey) ctx.timeline.rippleDelete(clipId);
	else ctx.timeline.removeClip(clipId);
	ctx.setSelectedClipId(null);
}

function handleEditorKey(
	event: KeyboardEvent,
	ctx: {
		photoAsset: PhotoAsset | null;
		timeline: TimelineApi;
		selectedClipId: string | null;
		playheadMs: number;
		targetTrackId: string;
		setSelectedClipId: (id: string | null) => void;
		setPlaying: (updater: (value: boolean) => boolean) => void;
	},
): void {
	if (ctx.photoAsset) return;
	const mod = event.ctrlKey || event.metaKey;
	if (mod && handleEditorSave(event, ctx.timeline)) return;
	if (isEditableTarget(event.target as HTMLElement | null)) return;
	if (mod) {
		handleEditorModKey(event, ctx);
		return;
	}
	handleEditorPlainKey(event, ctx);
}

/** 剪辑：左素材，中上预览 + 中下时间轴，右 Agent 由壳层渲染。 */
export function EditorDesk({
	projectId,
	onSelectProject,
	onGoConfig,
	focusAssetId,
	onFocusConsumed,
	onOpenReview,
}: Props) {
	const queryClient = useQueryClient();
	const [dropping, setDropping] = useState(false);
	const [selectedAssetId, setSelectedAssetId] = useState<string | null>(null);
	const [playheadMs, setPlayheadMs] = useState(0);
	const [playing, setPlaying] = useState(false);
	const [mode, setMode] = useState<"timeline" | "asset">("timeline");
	const [selectedClipId, setSelectedClipId] = useState<string | null>(null);
	const [targetTrackId, setTargetTrackId] = useState<string>("");
	const [photoAsset, setPhotoAsset] = useState<PhotoAsset | null>(null);
	const [photoToast, setPhotoToast] = useState<string | null>(null);

	const project = useQuery({
		queryKey: ["project", projectId],
		enabled: !!projectId,
		queryFn: () => projectsApi.get(must(projectId)),
	});
	const assetsQuery = useQuery({
		queryKey: ["assets", projectId],
		enabled: !!projectId,
		queryFn: () => projectsApi.assets(must(projectId), 200),
	});
	const effectsQuery = useQuery({
		queryKey: effectsQueryKey(projectId, "project"),
		enabled: !!projectId,
		queryFn: () =>
			effectsApi.list({
				scope: "project",
				project_id: must(projectId),
			}),
	});
	const timeline = useTimeline(projectId);
	const assets = useMemo(
		() =>
			(assetsQuery.data?.data ?? []).filter(
				(asset) => asset.review_state === "approved",
			),
		[assetsQuery.data],
	);
	const effects = effectsQuery.data?.data ?? [];
	const videoTracks =
		timeline.doc?.tracks.filter((track) => track.kind === "video") ?? [];

	const openPsd = useCallback(async (asset: Asset) => {
		setSelectedAssetId(asset.id);
		setMode("asset");
		setPlaying(false);
		try {
			const response = await adobeApi.document(asset.id);
			const doc = response.data;
			if (doc.format !== "psd" || doc.layers.length === 0) {
				setPhotoAsset(null);
				return;
			}
			setPhotoAsset({
				asset_id: asset.id,
				kind: "image",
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
	}, []);

	useEffect(() => {
		void projectId;
		setSelectedAssetId(null);
		setPlayheadMs(0);
		setPlaying(false);
		setSelectedClipId(null);
		setPhotoAsset(null);
	}, [projectId]);

	const selectedAsset =
		assets.find((asset) => asset.id === selectedAssetId) ?? null;

	// 文件页点「最近素材」跳过来：等素材列表加载完再选中目标，避免被首屏 effect 清掉。
	useEffect(() => {
		if (!focusAssetId) return;
		const target = assets.find((asset) => asset.id === focusAssetId);
		if (!target) return;
		setSelectedAssetId(target.id);
		setMode("asset");
		setPhotoAsset(null);
		if (target.rel_path.toLowerCase().endsWith(".psd")) {
			void openPsd(target);
		}
		onFocusConsumed?.();
	}, [assets, focusAssetId, onFocusConsumed, openPsd]);

	const activeClip = useMemo(() => {
		if (!timeline.doc) return null;
		for (const track of timeline.doc.tracks) {
			if (track.hidden) continue;
			const hit = track.clips.find(
				(clip) =>
					clip.enabled !== false &&
					playheadMs >= clip.start_ms &&
					playheadMs < clip.start_ms + clip.duration_ms,
			);
			if (hit) return hit;
		}
		return null;
	}, [playheadMs, timeline.doc]);

	const clipAsset = activeClip?.asset_id
		? (assets.find((asset) => asset.id === activeClip.asset_id) ?? null)
		: null;
	const previewAsset =
		mode === "asset" ? selectedAsset : (clipAsset ?? selectedAsset);
	const previewClip = mode === "timeline" ? activeClip : null;

	useEffect(() => {
		if (!playing) return;
		let frame = 0;
		let last = performance.now();
		const tick = (now: number) => {
			const elapsed = Math.max(0, now - last);
			last = now;
			setPlayheadMs((current) => {
				const next = current + elapsed;
				if (next >= timeline.durationMs) {
					setPlaying(false);
					return 0;
				}
				return next;
			});
			frame = requestAnimationFrame(tick);
		};
		frame = requestAnimationFrame(tick);
		return () => cancelAnimationFrame(frame);
	}, [playing, timeline.durationMs]);

	useEffect(() => {
		const onKey = (event: KeyboardEvent) => {
			handleEditorKey(event, {
				photoAsset,
				timeline,
				selectedClipId,
				playheadMs,
				targetTrackId,
				setSelectedClipId,
				setPlaying,
			});
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [photoAsset, playheadMs, selectedClipId, targetTrackId, timeline]);

	const openAsset = (asset: Asset) => {
		setSelectedAssetId(asset.id);
		setMode("asset");
		if (asset.kind === "video") setPlaying(false);
		if (window.matchMedia("(max-width: 800px)").matches) {
			// 窄屏把素材栏、预览和时间轴纵向排开，避免双击误入 P 图后遮住时间轴。
			setPhotoAsset(null);
			return;
		}
		if (asset.rel_path.toLowerCase().endsWith(".psd")) {
			void openPsd(asset);
			return;
		}
		if (asset.kind === "image") {
			setPhotoAsset({
				asset_id: asset.id,
				kind: asset.kind,
				rel_path: asset.rel_path,
			});
		}
	};

	const openPhoto = () => {
		if (selectedAsset?.kind !== "image") return;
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
				<ComponentScope
					as="main"
					componentId="editor-workspace"
					label="剪辑工作区"
					configCategory="workflows"
					allowHide={false}
					className={`content editor-content${dropping ? " drop-active" : ""}`}
					onDragOver={(event) => {
						if (!isExternalFileDrag(event.dataTransfer)) return;
						event.preventDefault();
						if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
						setDropping(true);
					}}
					onDragLeave={(event) => {
						const next = event.relatedTarget as Node | null;
						if (!next || !event.currentTarget.contains(next))
							setDropping(false);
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
								点击左上角菜单新建或导入工程；进入后左栏会变成素材库，中间是预览和时间轴。
							</p>
						</div>
					</div>
				</ComponentScope>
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
					setMode("timeline");
				}}
				onOpen={openAsset}
				onOpenReview={onOpenReview}
			/>

			<ComponentScope
				as="main"
				componentId="editor-workspace"
				label="剪辑工作区"
				configCategory="workflows"
				allowHide={false}
				className="content editor-content"
			>
				<header className="editor-bar">
					<span className="editor-project">
						{project.data?.data.name ?? "…"}
						<em>revision {timeline.revision}</em>
						{timeline.dirty ? <b className="dirty">未保存</b> : null}
					</span>
					{photoAsset ? (
						<button
							type="button"
							className="ghost small photo-close"
							onClick={() => setPhotoAsset(null)}
						>
							← 回剪辑
						</button>
					) : null}
					<button
						type="button"
						className="ghost small"
						data-testid="editor-undo"
						onClick={timeline.undo}
						disabled={!timeline.canUndo}
						title="撤销"
					>
						↶
					</button>
					<button
						type="button"
						className="ghost small"
						data-testid="editor-redo"
						onClick={timeline.redo}
						disabled={!timeline.canRedo}
						title="重做"
					>
						↷
					</button>
					<button
						type="button"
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
						type="button"
						className="ghost small"
						data-testid="editor-delete"
						onClick={() => {
							if (selectedClipId) {
								timeline.removeClip(selectedClipId);
								setSelectedClipId(null);
							}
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
						<TrackSelectOptions baseValue="" tracks={videoTracks} />
					</select>
					<span className="badge" role="status" aria-label="当前分支">
						当前 {timeline.currentBranch?.name ?? "…"}
					</span>
					<select
						className="branch-select"
						aria-label="选择分支"
						value={timeline.branchId ?? ""}
						onChange={(event) =>
							void timeline.requestSwitch(event.target.value)
						}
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
						type="button"
						className="ghost small"
						onClick={() => timeline.createBranch.mutate()}
						disabled={
							!timeline.branchName.trim() || timeline.createBranch.isPending
						}
					>
						新建分支
					</button>
					{timeline.createBranch.error instanceof Error ? (
						<span className="form-error">
							{timeline.createBranch.error.message}
						</span>
					) : null}
					<div className="spacer" />
					<button type="button" className="ghost small" onClick={onGoConfig}>
						配置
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
							onSaved={() => invalidateProjectAssets(queryClient, projectId)}
							say={setPhotoToast}
							onBack={() => setPhotoAsset(null)}
						/>
						{photoToast ? (
							<div className="photo-toast">{photoToast}</div>
						) : null}
					</div>
				) : (
					<>
						<PreviewStage
							asset={previewAsset}
							clip={previewClip}
							doc={timeline.doc}
							assets={assets}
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
									timeline.addAsset(
										selectedAsset,
										playheadMs,
										targetTrackId || undefined,
									);
								}
							}}
						/>

						{dropping ? (
							<div className="editor-drop-hint">松开导入素材</div>
						) : null}
						<TimelineEditor
							doc={timeline.doc}
							assets={assets}
							effects={effects}
							playheadMs={playheadMs}
							setPlayhead={setPlayheadMs}
							selectedClipId={selectedClipId}
							onSelectClip={setSelectedClipId}
							addAsset={timeline.addAsset}
							updateClip={timeline.updateClip}
							updateTrack={timeline.updateTrack}
							snapshot={timeline.snapshot}
							splitAt={timeline.splitAt}
							removeClip={timeline.removeClip}
							rippleDelete={timeline.rippleDelete}
							copyClip={timeline.copyClip}
							pasteClip={timeline.pasteClip}
							duplicateClip={timeline.duplicateClip}
							moveClipToTrack={timeline.moveClipToTrack}
							clipboardReady={timeline.clipboardReady}
							addTrack={timeline.addTrack}
							addText={timeline.addText}
							durationMs={timeline.durationMs}
						/>
					</>
				)}
			</ComponentScope>
		</>
	);
}

function GenerateButton({
	projectId,
	onGoConfig,
}: {
	projectId: string;
	onGoConfig: () => void;
}) {
	const [open, setOpen] = useState(false);
	return (
		<>
			<button
				type="button"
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

type DialogAction = () => void;

function GenerateDialog({
	projectId,
	onClose,
	onGoConfig,
}: {
	projectId: string;
	onClose: DialogAction;
	onGoConfig: DialogAction;
}) {
	const [selected, setSelected] = useState<string | null>(null);
	const [input, setInput] = useState("{}");
	const [message, setMessage] = useState<string | null>(null);

	const workflows = useQuery({
		queryKey: workflowsQueryKey(projectId, "project"),
		queryFn: () =>
			workflowsApi.listLibrary({
				scope: "project",
				project_id: projectId,
				limit: 100,
			}),
	});
	const rows = workflows.data?.data ?? [];
	const active = rows.find((item) => item.id === selected) ?? rows[0] ?? null;

	const run = useMutation({
		mutationFn: () => {
			if (!active) throw new Error("还没有工作流");
			return workflowsApi.startRun(active.id, JSON.parse(input));
		},
		onSuccess: () => setMessage("已排队运行，去「任务」查看进度。"),
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "运行失败"),
	});

	return (
		<div className="modal-backdrop" role="none" onClick={onClose}>
			<div
				className="modal generate-modal"
				role="dialog"
				aria-modal="true"
				aria-label="生成"
				onClick={(event) => event.stopPropagation()}
				onKeyDown={(event) => event.stopPropagation()}
			>
				<header className="modal-head">
					<b>生成</b>
					<button type="button" className="ghost small" onClick={onClose}>
						×
					</button>
				</header>
				{rows.length === 0 ? (
					<div className="modal-body">
						<p className="muted">这个工程还没有工作流。</p>
						<button type="button" className="primary" onClick={onGoConfig}>
							去配置新建工作流
						</button>
					</div>
				) : (
					<div className="modal-body">
						<label>
							工作流
							<select
								value={active?.id ?? ""}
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
								type="button"
								className="primary"
								onClick={() => {
									try {
										JSON.parse(input);
									} catch {
										setMessage("输入不是合法 JSON");
										return;
									}
									run.mutate();
								}}
								disabled={!active || run.isPending}
							>
								{run.isPending ? "提交中…" : "运行工作流"}
							</button>
							<button type="button" className="ghost" onClick={onGoConfig}>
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
