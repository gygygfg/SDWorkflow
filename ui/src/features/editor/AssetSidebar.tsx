import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo, useState } from "react";
import { ComponentScope } from "../../app/ComponentScope";
import { dispatchAdobeFile, isAdobeProjectFile } from "../../shared/api/adobe";
import { branchesApi } from "../../shared/api/branches";
import { assetsApi, projectsApi } from "../../shared/api/projects";
import type {
	Asset,
	AssetKind,
	Quality,
	ReviewAction,
	ReviewState,
} from "../../shared/api/types";
import { formatBytes } from "../../shared/format";
import { invalidateProjectAssets } from "../../shared/query";
import {
	QualityFilterSelect,
	ReviewFilterSelect,
} from "../assets/AssetFilterSelects";
import { AssetLabels } from "../assets/AssetLabels";
import { AssetShotEvidence } from "../assets/AssetShotEvidence";
import {
	assetDragLeave,
	assetDragOver,
	setAssetDragData,
} from "../assets/assetDrag";
import { ReviewActions } from "../assets/ReviewActions";
import { ReviewReworkDialog } from "../assets/ReviewReworkDialog";
import { promptReviewNote } from "../assets/reviewAction";
import { useVideoAnalysis } from "../assets/useVideoAnalysis";

type Props = {
	projectId: string;
	selectedId: string | null;
	onSelect: (id: string) => void;
	onOpen: (asset: Asset) => void;
	onOpenReview: (assetId: string) => void;
};

const KIND_LABEL: Record<AssetKind, string> = {
	image: "图片",
	video: "视频",
	audio: "音频",
	text: "文本",
	other: "其它",
};

/** 剪辑左栏：素材库。保留 .assets-panel / .upload-button / .asset-list 供真机验收。 */
export function AssetSidebar({
	projectId,
	selectedId,
	onSelect,
	onOpen,
	onOpenReview,
}: Props) {
	const queryClient = useQueryClient();
	const [query, setQuery] = useState("");
	const [kind, setKind] = useState<"all" | AssetKind>("all");
	const [review, setReview] = useState<"all" | ReviewState>("all");
	const [quality, setQuality] = useState<"all" | Quality>("all");
	const [showOthers, setShowOthers] = useState(false);
	const [showTrash, setShowTrash] = useState(false);
	const [dragging, setDragging] = useState(false);
	const [selectedIds, setSelectedIds] = useState<string[]>([]);
	const [message, setMessage] = useState<string | null>(null);
	const [batchReworkOpen, setBatchReworkOpen] = useState(false);
	const { shots, describe, analyze } = useVideoAnalysis(projectId);

	const filtering =
		query.trim() !== "" ||
		kind !== "all" ||
		review !== "all" ||
		quality !== "all";

	const assets = useQuery({
		queryKey: [
			"assets",
			projectId,
			{ query, kind, review, quality, showTrash },
		],
		queryFn: () =>
			filtering || showTrash
				? assetsApi.search(projectId, {
						q: query.trim() || undefined,
						kind: kind === "all" ? undefined : kind,
						reviewState: review === "all" ? undefined : review,
						quality: quality === "all" ? undefined : quality,
						trashed: showTrash ? true : undefined,
						limit: 200,
					})
				: projectsApi.assets(projectId, 200),
	});
	const branch = useQuery({
		queryKey: ["branches", projectId],
		queryFn: () => branchesApi.list(projectId),
	});
	const current = branch.data?.data.find((item) => item.is_current);
	const scope = useQuery({
		queryKey: ["branch-assets", projectId, current?.id],
		enabled: !!current?.id && !showTrash,
		queryFn: () => branchesApi.assets(projectId, current?.id),
	});
	const summary = useQuery({
		queryKey: ["review-summary", projectId],
		queryFn: () => assetsApi.reviewSummary(projectId),
	});

	const upload = useMutation({
		mutationFn: async (files: File[]) => {
			const imported: Asset[] = [];
			for (const file of files) {
				const result = await projectsApi.uploadAsset(projectId, file);
				imported.push(result.data);
			}
			return imported;
		},
		onSuccess: (imported) => {
			const pending = [...imported]
				.reverse()
				.find((asset) => asset.review_state !== "approved");
			if (pending) onOpenReview(pending.id);
			else if (imported[0]) onSelect(imported[0].id);
			invalidateProjectAssets(queryClient, projectId);
		},
	});

	const trash = useMutation({
		mutationFn: (id: string) => assetsApi.trash(id),
		onSuccess: () => {
			invalidateProjectAssets(queryClient, projectId);
		},
	});
	const restore = useMutation({
		mutationFn: (id: string) => assetsApi.restore(id),
		onSuccess: () => {
			invalidateProjectAssets(queryClient, projectId);
		},
	});
	const purge = useMutation({
		mutationFn: (id: string) => assetsApi.purge(id),
		onSuccess: () => {
			invalidateProjectAssets(queryClient, projectId);
		},
	});

	const batch = useMutation({
		mutationFn: (input: {
			action: ReviewAction;
			note: string;
			parameters?: Record<string, unknown>;
		}) =>
			assetsApi.batchReview({
				assetIds: selectedIds,
				action: input.action,
				note: input.note,
				parameters: input.parameters,
				projectId,
			}),
		onSuccess: (result, input) => {
			setMessage(
				`已更新 ${result.data.ok_count} · 失败 ${result.data.failed_count}`,
			);
			setSelectedIds([]);
			setBatchReworkOpen(false);
			invalidateProjectAssets(queryClient, projectId);
			if (input.action === "rework") {
				void queryClient.invalidateQueries({ queryKey: ["jobs"] });
				void queryClient.invalidateQueries({ queryKey: ["jobs-summary"] });
			}
		},
	});

	const batchAct = (action: ReviewAction) => {
		if (action === "rework") {
			setBatchReworkOpen(true);
			return;
		}
		const note = promptReviewNote(action);
		if (note === null) return;
		batch.mutate({ action, note });
	};

	const all = useMemo(
		() =>
			(assets.data?.data ?? []).filter(
				(asset) => showTrash || asset.review_state === "approved",
			),
		[assets.data, showTrash],
	);
	const scoped = scope.data?.data;
	const cur = useMemo(() => new Set(scoped?.current ?? []), [scoped]);
	const others = useMemo(() => new Set(scoped?.others ?? []), [scoped]);

	const otherOnly = useMemo(
		() =>
			all.filter((asset) => others.has(asset.id) && !cur.has(asset.id)).length,
		[all, cur, others],
	);

	const rows = useMemo(() => {
		if (showTrash) return all;
		let list = all;
		if (scoped && !showOthers) {
			list = list.filter((asset) => cur.has(asset.id) || !others.has(asset.id));
		}
		return [...list].sort((a, b) => b.created_at - a.created_at);
	}, [all, cur, others, scoped, showOthers, showTrash]);
	const selectedAsset =
		rows.find((asset) => asset.id === selectedId) ??
		all.find((asset) => asset.id === selectedId) ??
		null;

	const importFiles = (files: FileList | File[]) => {
		const list = Array.from(files);
		const adobe = list.filter(isAdobeProjectFile);
		for (const file of adobe) dispatchAdobeFile(file);
		const media = list.filter((file) => !isAdobeProjectFile(file));
		if (media.length > 0) upload.mutate(media);
	};

	const clearFilters = () => {
		setQuery("");
		setKind("all");
		setReview("all");
		setQuality("all");
		setSelectedIds([]);
	};

	return (
		<ComponentScope
			as="aside"
			componentId="asset-sidebar"
			label="素材侧栏"
			configCategory="creative"
			allowHide={false}
			className="sidebar asset-sidebar"
		>
			<section
				aria-label="素材库"
				className={`assets-panel${dragging ? " drop-active" : ""}`}
				onDragOver={(event) => assetDragOver(event, setDragging)}
				onDragLeave={(event) => assetDragLeave(event, setDragging)}
				onDrop={(event) => {
					if (event.dataTransfer) event.preventDefault();
					setDragging(false);
				}}
			>
				<div className="section-title">
					素材库
					<span>{rows.length}</span>
				</div>

				<div className="asset-side-tools">
					<label className="upload-button">
						导入素材
						<input
							type="file"
							multiple
							onChange={(event) => {
								if (event.target.files) importFiles(event.target.files);
								event.target.value = "";
							}}
						/>
					</label>
					<button
						type="button"
						className={showTrash ? "ghost small active" : "ghost small"}
						onClick={() => {
							setShowTrash((value) => !value);
							setSelectedIds([]);
						}}
					>
						{showTrash ? "返回素材" : "回收站"}
					</button>
					{upload.isPending ? <span className="muted">上传中…</span> : null}
				</div>
				{upload.error instanceof Error ? (
					<p className="form-error">{upload.error.message}</p>
				) : null}

				<input
					className="asset-search"
					aria-label="搜索素材"
					placeholder="搜索文件名 / hash"
					value={query}
					onChange={(event) => setQuery(event.target.value)}
				/>

				<div className="asset-filter-row">
					<select
						aria-label="素材类型"
						value={kind}
						onChange={(event) =>
							setKind(event.target.value as "all" | AssetKind)
						}
					>
						<option value="all">全部类型</option>
						{(Object.keys(KIND_LABEL) as AssetKind[]).map((id) => (
							<option key={id} value={id}>
								{KIND_LABEL[id]}
							</option>
						))}
					</select>
					<ReviewFilterSelect value={review} onChange={setReview} />
					<QualityFilterSelect value={quality} onChange={setQuality} />
					{filtering ? (
						<button
							type="button"
							className="ghost small"
							onClick={clearFilters}
						>
							清除筛选
						</button>
					) : null}
				</div>

				{summary.data ? (
					<div className="review-summary asset-review-line">
						待审 {summary.data.data.pending} · 通过 {summary.data.data.approved}{" "}
						· 打回 {summary.data.data.rejected} · 修改{" "}
						{summary.data.data.rework}
					</div>
				) : null}

				{otherOnly > 0 && !showTrash ? (
					<div className="branch-scope">
						<span>其它分支素材 {otherOnly}</span>
						<button
							type="button"
							className={showOthers ? "ghost small on" : "ghost small"}
							onClick={() => setShowOthers((value) => !value)}
						>
							{showOthers ? "隐藏" : "显示"}
						</button>
					</div>
				) : null}

				{selectedIds.length > 0 && !showTrash ? (
					<div className="asset-batch">
						<span className="muted">已选 {selectedIds.length} 个</span>
						<button
							type="button"
							className="ghost small"
								onClick={() => batchAct("approve")}
							disabled={batch.isPending}
						>
							批量通过
						</button>
						<button
							type="button"
							className="ghost small"
								onClick={() => batchAct("reject")}
							disabled={batch.isPending}
						>
							批量打回
						</button>
						<button
							type="button"
							className="ghost small"
								onClick={() => batchAct("rework")}
							disabled={batch.isPending}
						>
							批量修改
						</button>
					</div>
				) : null}
				{message ? <p className="muted asset-message">{message}</p> : null}

				{assets.isLoading ? <p className="muted">加载素材…</p> : null}
				{assets.isError ? <p className="form-error">素材加载失败</p> : null}
				{!assets.isLoading && rows.length === 0 ? (
					<p className="muted asset-empty">
						{showTrash
							? "回收站是空的"
							: filtering
								? "没有匹配的素材"
								: "还没有素材，导入或拖文件进来。"}
					</p>
				) : null}

				<ul className="asset-list">
					{rows.map((asset) => (
						<li key={asset.id} className="asset-row">
							{!showTrash ? (
								<input
									type="checkbox"
									className="asset-select"
									aria-label={`选择素材 ${asset.id}`}
									checked={selectedIds.includes(asset.id)}
									onChange={() =>
										setSelectedIds((current) =>
											current.includes(asset.id)
												? current.filter((id) => id !== asset.id)
												: [...current, asset.id],
										)
									}
								/>
							) : null}
							<div
								role="none"
								className={`asset ${selectedId === asset.id ? "on" : ""} ${
									asset.media_state === "missing" ? "missing" : ""
								}`}
								draggable={!showTrash && asset.media_state !== "missing"}
								data-testid="pool-item"
								data-kind={asset.kind}
								onDragStart={(event) => {
									setAssetDragData(
										event,
										asset,
										event.currentTarget.querySelector(".asset-thumb"),
									);
								}}
								onClick={() => onSelect(asset.id)}
								onDoubleClick={() => (showTrash ? undefined : onOpen(asset))}
								title="点一下在预览区查看；拖到时间轴；双击打开"
							>
								<div className="asset-thumb-wrap">
									{asset.kind === "image" || /\.psd$/i.test(asset.rel_path) ? (
										<img
											className="asset-thumb"
											src={
												/\.psd$/i.test(asset.rel_path)
													? `/api/v1/adobe/assets/${encodeURIComponent(asset.id)}/psd/preview?w=160`
													: `/api/v1/assets/${encodeURIComponent(asset.id)}/thumb?w=160`
											}
											alt=""
											loading="lazy"
										/>
									) : asset.kind === "video" ? (
										<span className="asset-thumb placeholder">▶</span>
									) : (
										<span className="asset-thumb placeholder">
											{asset.kind === "audio" ? "AUD" : "TXT"}
										</span>
									)}
									{asset.media_state === "missing" ? (
										<span className="asset-quality bad">缺失</span>
									) : null}
								</div>
								<div className="asset-meta asset-main">
									<span className="name asset-path" title={asset.rel_path}>
										{asset.rel_path.split("/").pop()}
									</span>
									<span className="asset-sub muted">
										{asset.kind} · {asset.review_state} ·{" "}
										{formatBytes(asset.size_bytes)}
									</span>
									{asset.quality === "fail" ? (
										<span className="quality-badge fail">体检 fail</span>
									) : null}
								</div>
								<div className="asset-row-actions">
									{showTrash ? (
										<>
											<button
												type="button"
												className="ghost small"
												onClick={(event) => {
													event.stopPropagation();
													restore.mutate(asset.id);
												}}
											>
												恢复
											</button>
											<button
												type="button"
												className="ghost small danger-text"
												onClick={(event) => {
													event.stopPropagation();
													if (
														window.confirm(
															"彻底删除后素材和文件都不可恢复，确定继续？",
														)
													) {
														purge.mutate(asset.id);
													}
												}}
											>
												彻底删除
											</button>
										</>
									) : (
										<button
											type="button"
											className="ghost small"
											onClick={(event) => {
												event.stopPropagation();
												trash.mutate(asset.id);
											}}
										>
											删除
										</button>
									)}
								</div>
							</div>
						</li>
					))}
				</ul>

				{selectedAsset && !showTrash ? (
					<div className="asset-label-box">
						{selectedAsset.kind === "video" ? (
							<div className="asset-video-actions">
								<button
									type="button"
									className="ghost small"
									onClick={() => analyze.mutate(selectedAsset.id)}
									disabled={analyze.isPending}
								>
									{analyze.isPending ? "分析中…" : "场景分析"}
								</button>
								<button
									type="button"
									className="ghost small"
									onClick={() => describe.mutate(selectedAsset.id)}
									disabled={describe.isPending}
								>
									{describe.isPending ? "创建中…" : "逐镜头描述"}
								</button>
							</div>
						) : null}
						{selectedAsset.kind === "video" &&
						analyze.error instanceof Error &&
						analyze.variables === selectedAsset.id ? (
							<p className="form-error">{analyze.error.message}</p>
						) : null}
						{selectedAsset.kind === "video" &&
						describe.error instanceof Error &&
						describe.variables === selectedAsset.id ? (
							<p className="form-error">{describe.error.message}</p>
						) : null}
						{selectedAsset.kind === "video" &&
						describe.isSuccess &&
						describe.variables === selectedAsset.id ? (
							<p className="muted asset-message">
								已创建逐镜头分析作业，去任务页查看结果。
							</p>
						) : null}
						{shots[selectedAsset.id] ? (
							<AssetShotEvidence data={shots[selectedAsset.id]} />
						) : null}
						<ReviewActions asset={selectedAsset} />
						<AssetLabels assetId={selectedAsset.id} />
					</div>
				) : null}

				{dragging ? <div className="drop-hint">松开导入素材</div> : null}
			</section>
			{batchReworkOpen ? (
				<ReviewReworkDialog
					assets={rows.filter((asset) => selectedIds.includes(asset.id))}
					pending={batch.isPending}
					error={batch.error}
					onCancel={() => setBatchReworkOpen(false)}
					onSubmit={(input) =>
						batch.mutate({
							action: "rework",
							note: input.note,
							parameters: input.parameters,
						})
					}
				/>
			) : null}
		</ComponentScope>
	);
}
