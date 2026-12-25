import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useState } from "react";
import { ComponentScope } from "../../app/ComponentScope";
import { assetsApi, projectsApi } from "../../shared/api/projects";
import type { Asset, ReviewAction, ReviewState } from "../../shared/api/types";
import { must } from "../../shared/must";
import { invalidateProjectAssets } from "../../shared/query";
import { AssetLabels } from "../assets/AssetLabels";
import {
	AssetVersionPicker,
	useAssetVersions,
} from "../assets/AssetVersionPicker";
import { ReviewActions } from "../assets/ReviewActions";
import { ReviewReworkDialog } from "../assets/ReviewReworkDialog";
import { setAssetDragData } from "../assets/assetDrag";
import { promptReviewNote } from "../assets/reviewAction";
import { StructuredJobFields } from "../jobs/jobsShared";

type Props = {
	projectId: string | null;
	focusAssetId?: string | null;
	onFocusConsumed?: () => void;
};

const FILTERS: { id: "all" | ReviewState; label: string }[] = [
	{ id: "all", label: "全部" },
	{ id: "pending", label: "待审" },
	{ id: "rework", label: "修改" },
	{ id: "rejected", label: "打回" },
	{ id: "approved", label: "通过" },
];

function fileSize(bytes: number): string {
	if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
	if (bytes < 1024) return `${bytes} B`;
	if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
	return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** 审阅：左分组，右素材宫格与批量操作；点卡片打开右侧详情。 */
export function ReviewDesk({
	projectId,
	focusAssetId,
	onFocusConsumed,
}: Props) {
	const queryClient = useQueryClient();
	const [filter, setFilter] = useState<"all" | ReviewState>("pending");
	const [query, setQuery] = useState("");
	const [selected, setSelected] = useState<string[]>([]);
	const [detailId, setDetailId] = useState<string | null>(null);
	const [focusTarget, setFocusTarget] = useState<string | null>(null);
	const [batchReworkOpen, setBatchReworkOpen] = useState(false);
	const [versionSelection, setVersionSelection] = useState<
		Record<string, string>
	>({});

	const summary = useQuery({
		queryKey: ["review-summary", projectId],
		enabled: !!projectId,
		queryFn: () => assetsApi.reviewSummary(must(projectId)),
	});

	const assets = useQuery({
		queryKey: ["review-assets", projectId, filter, query.trim()],
		enabled: !!projectId,
		queryFn: () =>
			query.trim() || filter !== "all"
				? assetsApi.search(must(projectId), {
						q: query.trim() || undefined,
						reviewState: filter === "all" ? undefined : filter,
						limit: 100,
					})
				: projectsApi.assets(must(projectId), 100),
	});

	const batch = useMutation({
		mutationFn: (input: {
			action: ReviewAction;
			note: string;
			parameters?: Record<string, unknown>;
		}) =>
			assetsApi.batchReview({
				assetIds: selected,
				action: input.action,
				note: input.note,
				parameters: input.parameters,
				projectId: must(projectId),
			}),
		onSuccess: (_result, input) => {
			setSelected([]);
			setBatchReworkOpen(false);
			void queryClient.invalidateQueries({
				queryKey: ["review-assets", projectId],
			});
			invalidateProjectAssets(queryClient, projectId);
			if (input.action === "rework") {
				void queryClient.invalidateQueries({ queryKey: ["jobs"] });
				void queryClient.invalidateQueries({ queryKey: ["jobs-summary"] });
			}
		},
	});

	const rows = assets.data?.data ?? [];
	const counts = useMemo(
		() => ({
			all:
				(summary.data?.data.pending ?? 0) +
				(summary.data?.data.approved ?? 0) +
				(summary.data?.data.rejected ?? 0) +
				(summary.data?.data.rework ?? 0),
			pending: summary.data?.data.pending ?? 0,
			rework: summary.data?.data.rework ?? 0,
			rejected: summary.data?.data.rejected ?? 0,
			approved: summary.data?.data.approved ?? 0,
		}),
		[summary.data],
	);

	const detail = rows.find((asset) => asset.id === detailId) ?? null;
	const selectVersion = useCallback((key: string, assetId: string) => {
		setVersionSelection((current) => ({ ...current, [key]: assetId }));
	}, []);
	useEffect(() => {
		setVersionSelection({});
	}, [projectId]);

	const handlePurged = (assetId: string) => {
		setDetailId((current) => (current === assetId ? null : current));
		setSelected((current) => current.filter((id) => id !== assetId));
		void queryClient.invalidateQueries({
			queryKey: ["review-assets", projectId],
		});
		void queryClient.invalidateQueries({
			queryKey: ["review-summary", projectId],
		});
		invalidateProjectAssets(queryClient, projectId);
	};

	useEffect(() => {
		if (!focusAssetId) return;
		setFilter("pending");
		setQuery("");
		setSelected([focusAssetId]);
		setDetailId(focusAssetId);
		setFocusTarget(focusAssetId);
		onFocusConsumed?.();
	}, [focusAssetId, onFocusConsumed]);

	// 等目标素材进入新列表后再保留详情；过滤/搜索后不在了就自动关闭。
	useEffect(() => {
		if (focusTarget && rows.some((asset) => asset.id === focusTarget)) {
			setDetailId(focusTarget);
			setFocusTarget(null);
			return;
		}
		if (
			detailId &&
			!focusTarget &&
			!rows.some((asset) => asset.id === detailId)
		)
			setDetailId(null);
	}, [detailId, focusTarget, rows]);

	// 详情打开时：Esc 关闭，↑/↓ 在当前列表里换一张。
	useEffect(() => {
		if (!detailId) return;
		const onKey = (event: KeyboardEvent) => {
			if (event.key === "Escape") {
				setDetailId(null);
				return;
			}
			if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
			const index = rows.findIndex((asset) => asset.id === detailId);
			if (index < 0) return;
			const next = index + (event.key === "ArrowDown" ? 1 : -1);
			if (next < 0 || next >= rows.length) return;
			event.preventDefault();
			setDetailId(rows[next].id);
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [detailId, rows]);

	const toggle = (id: string) =>
		setSelected((current) =>
			current.includes(id)
				? current.filter((item) => item !== id)
				: [...current, id],
		);

	const act = (action: ReviewAction) => {
		if (action === "rework") {
			setBatchReworkOpen(true);
			return;
		}
		const note = promptReviewNote(action);
		if (note === null) return;
		batch.mutate({ action, note });
	};

	return (
		<>
			<aside className="sidebar review-sidebar">
				<div className="section-title">
					审阅
					<span>{counts.all}</span>
				</div>
				<div className="review-filters">
					{FILTERS.map((item) => (
						<button
							type="button"
							key={item.id}
							className={
								filter === item.id ? "review-filter on" : "review-filter"
							}
							data-testid={`review-filter-${item.id}`}
							onClick={() => {
								setFilter(item.id);
								setFocusTarget(null);
								setSelected([]);
							}}
						>
							<span>{item.label}</span>
							<b>{counts[item.id]}</b>
						</button>
					))}
				</div>
				<p className="muted review-note">
					通过 = 可进剪辑；打回会直接生效；修改可填写要求与准确参数，只有已打回素材可二次确认彻底删除。
					标签由系统按生成参数自动管理。点卡片打开详情，↑/↓ 切换，Esc 关闭。
				</p>
			</aside>

			<ComponentScope
				as="main"
				componentId="review-desk"
				label="审阅台"
				configCategory="creative"
				allowHide={false}
				className="content review-desk"
			>
				{!projectId ? (
					<div className="main empty">
						<div>
							<h1>先选一个工程</h1>
							<p className="muted">
								审阅按工程隔离；去「文件」新建或打开工程。
							</p>
						</div>
					</div>
				) : (
					<>
						<header className="desk-head">
							<div>
								<h2>
									{FILTERS.find((item) => item.id === filter)?.label ?? "审阅"}
								</h2>
								<p className="muted">
									{rows.length} 个素材 · 已选 {selected.length}
								</p>
							</div>
							<div className="desk-actions">
								<input
									className="asset-search"
									aria-label="搜索待审素材"
									placeholder="搜索文件名"
									value={query}
									onChange={(event) => setQuery(event.target.value)}
								/>
								<button
									type="button"
									className="ghost"
									onClick={() => setSelected(rows.map((asset) => asset.id))}
									disabled={rows.length === 0}
								>
									全选
								</button>
								<button
									type="button"
									className="ghost"
									onClick={() => setSelected([])}
									disabled={selected.length === 0}
								>
									清空
								</button>
								<button
									type="button"
									className="ghost"
									onClick={() => act("approve")}
									disabled={selected.length === 0 || batch.isPending}
								>
									批量通过
								</button>
								<button
									type="button"
									className="ghost"
									onClick={() => act("rework")}
									disabled={selected.length === 0 || batch.isPending}
								>
									批量修改
								</button>
								<button
									type="button"
									className="ghost danger-text"
									onClick={() => act("reject")}
									disabled={selected.length === 0 || batch.isPending}
								>
									批量打回
								</button>
							</div>
						</header>

						{batch.error instanceof Error ? (
							<p className="form-error">{batch.error.message}</p>
						) : null}

						<div className="review-body">
							{assets.isLoading ? <p className="muted">加载素材…</p> : null}
							{rows.length === 0 ? (
								<div className="main empty">
									<div>
										<h2>这里还没有素材</h2>
										<p className="muted">
											{filter === "pending"
												? "待审队列是空的，去剪辑页生成或导入素材。"
												: "换个分组或搜索词试试。"}
										</p>
									</div>
								</div>
							) : (
								<ul className="review-grid">
									{rows.map((asset: Asset) => (
										<li
											key={asset.id}
											draggable={asset.media_state !== "missing"}
											className={`review-card ${
												selected.includes(asset.id) ? "picked" : ""
											} ${detailId === asset.id ? "detail-on" : ""} ${
												asset.ai_review === "checking" ? "ai-checking" : ""
											}`}
											aria-busy={asset.ai_review === "checking"}
											onDragStart={(event) =>
												setAssetDragData(
													event,
													asset,
													event.currentTarget.querySelector(
														".review-shot img, .review-shot video",
													),
												)
											}
											onClick={(event) => {
												if (
													(event.target as HTMLElement).closest(
														"input, button, label, form, a",
													)
												) {
													return;
												}
												setDetailId(asset.id);
											}}
											onKeyDown={(event) => {
												if (event.target !== event.currentTarget) return;
												if (event.key === "Enter" || event.key === " ") {
													event.preventDefault();
													setDetailId(asset.id);
												}
											}}
										>
											<label className="review-check">
												<input
													type="checkbox"
													aria-label={`选择素材 ${asset.id}`}
													checked={selected.includes(asset.id)}
													onChange={() => toggle(asset.id)}
												/>
											</label>
											<div className="review-shot">
												{asset.kind === "image" ? (
													<img
														src={`/api/v1/assets/${encodeURIComponent(asset.id)}/thumb?w=480`}
														alt=""
														loading="lazy"
													/>
												) : asset.kind === "video" ? (
													<video
														src={`/api/v1/assets/${encodeURIComponent(asset.id)}/file`}
														poster={`/api/v1/assets/${encodeURIComponent(asset.id)}/thumb?w=480`}
														muted
														preload="metadata"
													/>
												) : (
													<span className="asset-thumb placeholder">
														{asset.kind}
													</span>
												)}
												<span className={`review-state ${asset.review_state}`}>
													{asset.review_state}
												</span>
											</div>
											<div className="review-card-info">
												<div className="review-meta">
													<span className="asset-path" title={asset.rel_path}>
														{asset.rel_path.split("/").pop()}
													</span>
													<span className="muted">
														{asset.kind} · {asset.quality} · {asset.media_state}
													</span>
												</div>
												<AssetLabels assetId={asset.id} compact />
											</div>
											<div className="review-card-foot">
												<button
													type="button"
													className="ghost small"
													onClick={() => setDetailId(asset.id)}
												>
													详情
												</button>
												{asset.review_state === "rejected" ? (
													<ReviewCardPurge
														asset={asset}
														onPurged={() => handlePurged(asset.id)}
													/>
												) : null}
												<ReviewActions asset={asset} />
											</div>
											{asset.ai_review === "checking" ? (
												<div
													className="review-checking-mask"
													role="status"
													aria-label="正在自动检查"
												>
													<span className="review-checking-spinner" />
													<span>正在自动检查</span>
												</div>
											) : null}
										</li>
									))}
								</ul>
							)}

							{detail ? (
								<ReviewDetail
									asset={detail}
									selectedVersionId={
										versionSelection[detail.slot_id ?? detail.id]
									}
									onSelectVersion={selectVersion}
									onClose={() => setDetailId(null)}
									onPurged={() => handlePurged(detail.id)}
								/>
							) : null}
						</div>
					</>
				)}
			</ComponentScope>
			{batchReworkOpen ? (
				<ReviewReworkDialog
					assets={rows.filter((asset) => selected.includes(asset.id))}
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
		</>
	);
}

function ReviewCardPurge({
	asset,
	onPurged,
}: {
	asset: Asset;
	onPurged: () => void;
}) {
	const [armed, setArmed] = useState(false);
	const purge = useMutation({
		mutationFn: () => assetsApi.purge(asset.id),
		onSuccess: onPurged,
	});
	useEffect(() => {
		void asset.id;
		setArmed(false);
	}, [asset.id]);

	return (
		<>
			<button
				type="button"
				className={armed ? "danger small" : "ghost small danger-text"}
				onClick={() => {
					if (armed) purge.mutate();
					else setArmed(true);
				}}
				disabled={purge.isPending}
			>
				{purge.isPending ? "删除中…" : armed ? "确认删除" : "删除…"}
			</button>
			{purge.error instanceof Error ? (
				<span className="form-error">{purge.error.message}</span>
			) : null}
		</>
	);
}

function ReviewDetail({
	asset: sourceAsset,
	selectedVersionId,
	onSelectVersion,
	onClose,
	onPurged,
}: {
	asset: Asset;
	selectedVersionId?: string;
	onSelectVersion: (key: string, assetId: string) => void;
	onClose: () => void;
	onPurged: () => void;
}) {
	const [armed, setArmed] = useState(false);
	const versionKey = sourceAsset.slot_id ?? sourceAsset.id;
	const versionState = useAssetVersions(sourceAsset);
	const asset =
		versionState.versions.find((item) => item.id === selectedVersionId) ??
		(versionState.ready
			? versionState.versions[versionState.versions.length - 1]
			: undefined) ??
		sourceAsset;
	useEffect(() => {
		if (!versionState.ready || versionState.versions.length === 0) return;
		if (
			selectedVersionId &&
			versionState.versions.some((item) => item.id === selectedVersionId)
		) {
			return;
		}
		const latest = versionState.versions[versionState.versions.length - 1];
		if (latest) onSelectVersion(versionKey, latest.id);
	}, [onSelectVersion, selectedVersionId, versionKey, versionState]);

	const reviews = useQuery({
		queryKey: ["asset-reviews", asset.id],
		queryFn: () => assetsApi.reviews(asset.id),
	});
	const text = useQuery({
		queryKey: ["asset-text", asset.id],
		enabled: asset.kind === "text",
		queryFn: () => assetsApi.text(asset.id),
	});
	const purge = useMutation({
		mutationFn: () => assetsApi.purge(asset.id),
		onSuccess: onPurged,
	});

	useEffect(() => {
		void asset.id;
		setArmed(false);
	}, [asset.id]);

	const actionLabel: Record<ReviewAction, string> = {
		approve: "通过",
		reject: "打回",
		rework: "修改",
	};

	return (
		<aside className="review-detail" role="dialog" aria-label="素材详情">
			<header className="review-detail-head">
				<div>
					<b className="review-detail-name" title={asset.rel_path}>
						{asset.rel_path.split("/").pop()}
					</b>
					<span className={`state ${asset.review_state}`}>
						{asset.review_state}
					</span>
				</div>
				<button
					type="button"
					className="ghost small"
					aria-label="关闭详情"
					onClick={onClose}
				>
					×
				</button>
			</header>
				<AssetVersionPicker
					versions={versionState.versions}
					selectedId={asset.id}
					onSelect={(assetId) => onSelectVersion(versionKey, assetId)}
					testId="review-detail-versions"
				/>

			<div
				className="review-detail-shot"
				draggable={asset.media_state !== "missing"}
				onDragStart={(event) =>
					setAssetDragData(
						event,
						asset,
						event.currentTarget.querySelector("img, video"),
					)
				}
			>
				{asset.kind === "image" ? (
					<img
						src={`/api/v1/assets/${encodeURIComponent(asset.id)}/file`}
						alt={asset.rel_path}
					/>
				) : asset.kind === "video" ? (
					<video
						controls
						src={`/api/v1/assets/${encodeURIComponent(asset.id)}/file`}
						poster={`/api/v1/assets/${encodeURIComponent(asset.id)}/thumb?w=900`}
					>
						<track kind="captions" srcLang="zh" label="字幕" />
					</video>
				) : asset.kind === "audio" ? (
					<audio
						controls
						src={`/api/v1/assets/${encodeURIComponent(asset.id)}/file`}
					>
						<track kind="captions" srcLang="zh" label="字幕" />
					</audio>
				) : asset.kind === "text" ? (
					<pre className="review-detail-text">
						{text.isLoading
							? "加载文本…"
							: text.isError
								? "读取失败"
								: text.data}
					</pre>
				) : (
					<span className="asset-thumb placeholder">{asset.kind}</span>
				)}
			</div>

			<dl className="review-detail-meta">
				<div>
					<dt>类型</dt>
					<dd>{asset.kind}</dd>
				</div>
				<div>
					<dt>体检</dt>
					<dd>{asset.quality}</dd>
				</div>
				<div>
					<dt>媒体</dt>
					<dd>{asset.media_state}</dd>
				</div>
				<div>
					<dt>大小</dt>
					<dd>{fileSize(asset.size_bytes)}</dd>
				</div>
				<div>
					<dt>创建</dt>
					<dd>{new Date(asset.created_at).toLocaleString()}</dd>
				</div>
				<div>
					<dt>哈希</dt>
					<dd title={asset.hash}>{asset.hash.slice(0, 12)}…</dd>
				</div>
			</dl>

			<AssetLabels assetId={asset.id} />

			<section className="review-detail-section">
				<div className="section-title">审阅记录</div>
				{reviews.isLoading ? <p className="muted">加载中…</p> : null}
				{reviews.data && reviews.data.data.length === 0 ? (
					<p className="muted">还没有审阅记录。</p>
				) : null}
				<ul className="review-history">
					{(reviews.data?.data ?? []).map((item) => (
						<li key={`${item.created_at}-${item.action}-${item.note ?? ""}`}>
							<span className={`review-history-action ${item.action}`}>
								{actionLabel[item.action]}
							</span>
							<span className="muted">
								{new Date(item.created_at).toLocaleString()}
							</span>
							{item.note ? <p>{item.note}</p> : null}
							{item.parameters ? (
								<details className="review-history-params">
									<summary>详细参数</summary>
									<StructuredJobFields value={item.parameters} />
								</details>
							) : null}
						</li>
					))}
				</ul>
			</section>

			<div className="review-detail-actions">
					<ReviewActions
						asset={asset}
						onVersionSelected={(assetId) =>
							onSelectVersion(versionKey, assetId)
						}
					/>
			</div>

			{asset.review_state === "rejected" ? (
				<div className="review-purge">
					<button
						type="button"
						className={armed ? "danger" : "ghost danger-text"}
						onClick={() => {
							if (armed) purge.mutate();
							else setArmed(true);
						}}
						disabled={purge.isPending}
					>
						{purge.isPending ? "删除中…" : armed ? "确认彻底删除" : "彻底删除…"}
					</button>
					<span className="muted">
						{armed
							? "文件会从磁盘移除且不可恢复；再点一次确认。"
							: "只在「已打回」时出现，需要二次确认。"}
					</span>
					{purge.error instanceof Error ? (
						<p className="form-error">{purge.error.message}</p>
					) : null}
				</div>
			) : null}
		</aside>
	);
}
