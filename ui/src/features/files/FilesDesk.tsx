import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";
import { ComponentScope } from "../../app/ComponentScope";
import { assetsApi, projectsApi } from "../../shared/api/projects";
import type { Project } from "../../shared/api/types";
import { must } from "../../shared/must";
import { CharacterPanel } from "../characters/CharacterPanel";
import { EpisodesPanel } from "../episodes/EpisodesPanel";
import { ExportPanel } from "../exports/ExportPanel";
import { ExportsDesk } from "../exports/ExportsDesk";
import { PackPanel } from "../packs/PackPanel";
import { ProjectsSidebar } from "../projects/ProjectsSidebar";
import { type FilesMode, FilesModeTabs } from "./FilesModeTabs";

type Props = {
	projectId: string | null;
	onSelectProject: (id: string) => void;
	onOpenEditor: (assetId?: string) => void;
	mode: FilesMode;
	onModeChange: (mode: FilesMode) => void;
	/** 打开 / 拖入的 Adobe 工程文件（.psd/.fla/.prproj） */
	onAdobeFile?: (file: File) => void;
};

function shortDate(value: number): string {
	return new Date(value).toLocaleString();
}

/** 文件：左工程列表，右工程概览 / 工程包 / 导出。 */
export function FilesDesk({
	projectId,
	onSelectProject,
	onOpenEditor,
	mode,
	onModeChange,
	onAdobeFile,
}: Props) {
	const queryClient = useQueryClient();
	const adobeInput = useRef<HTMLInputElement>(null);

	const project = useQuery({
		queryKey: ["project", projectId],
		enabled: !!projectId,
		queryFn: () => projectsApi.get(must(projectId)),
	});
	const summary = useQuery({
		queryKey: ["review-summary", projectId],
		enabled: !!projectId,
		queryFn: () => assetsApi.reviewSummary(must(projectId)),
	});
	const recent = useQuery({
		queryKey: ["assets", projectId, "recent"],
		enabled: !!projectId,
		queryFn: () => projectsApi.assets(must(projectId), 12),
	});

	const archive = useMutation({
		mutationFn: (status: "active" | "archived") =>
			projectsApi.update(must(projectId), { status }),
		onSuccess: () => {
			void queryClient.invalidateQueries({ queryKey: ["project", projectId] });
			void queryClient.invalidateQueries({ queryKey: ["projects"] });
		},
	});

	const remove = useMutation({
		mutationFn: () => projectsApi.remove(must(projectId)),
		onSuccess: () => {
			onSelectProject("");
			void queryClient.invalidateQueries({ queryKey: ["projects"] });
		},
	});

	const current: Project | null = project.data?.data ?? null;

	if (mode === "exports") {
		return (
			<ExportsDesk
				projectId={projectId}
				onShowProject={() => onModeChange("project")}
			/>
		);
	}

	return (
		<>
			<ProjectsSidebar
				selectedId={projectId}
				onSelect={(id) => {
					onSelectProject(id);
					onOpenEditor();
				}}
			/>
			<main className="content files-desk">
				<FilesModeTabs mode="project" onChange={onModeChange} />
				{!projectId ? (
					<div className="main empty">
						<div>
							<h1>从一个工程开始</h1>
							<p className="muted">在左侧新建或导入工程，再进入剪辑。</p>
						</div>
					</div>
				) : project.isLoading ? (
					<div className="main muted">加载工程…</div>
				) : !current ? (
					<div className="main error-box">工程不存在或加载失败</div>
				) : (
					<>
						<header className="project-header">
							<div>
								<h1>{current.name}</h1>
								<p className="muted">
									{current.root_path} · revision {current.revision} ·{" "}
									{new Date(current.updated_at).toLocaleString()}
								</p>
							</div>
							<div className="actions">
								<input
									ref={adobeInput}
									type="file"
									accept=".psd,.fla,.xfl,.prproj"
									hidden
									data-testid="adobe-file-input"
									onChange={(event) => {
										const file = event.target.files?.[0];
										if (file) onAdobeFile?.(file);
										event.target.value = "";
									}}
								/>
								<button
									type="button"
									className="ghost"
									data-testid="open-adobe-project"
									title="打开 Photoshop / Premiere / Animate 工程"
									onClick={() => adobeInput.current?.click()}
								>
									打开 Adobe 工程
								</button>
								<span className={`badge ${current.status}`}>
									{current.status === "archived" ? "已归档" : "进行中"}
								</span>
								<button
									type="button"
									className="ghost"
									data-testid="archive-project"
									onClick={() =>
										archive.mutate(
											current.status === "archived" ? "active" : "archived",
										)
									}
									disabled={archive.isPending}
								>
									{current.status === "archived" ? "取消归档" : "归档"}
								</button>
								<button
									type="button"
									className="danger"
									onClick={() => {
										if (window.confirm(`彻底删除工程「${current.name}」？`))
											remove.mutate();
									}}
									disabled={remove.isPending}
								>
									删除
								</button>
							</div>
						</header>

						<ComponentScope
							componentId="files-overview"
							configCategory="creative"
							as="section"
							className="panel file-summary"
						>
							<div className="section-title">
								概览
								<span>revision {current.revision}</span>
							</div>
							<div className="file-stats">
								<div>
									<b>{recent.data?.data.length ?? "—"}</b>
									<span>最近素材</span>
								</div>
								<div>
									<b>{summary.data?.data.pending ?? "—"}</b>
									<span>待审</span>
								</div>
								<div>
									<b>{summary.data?.data.approved ?? "—"}</b>
									<span>通过</span>
								</div>
								<div>
									<b>{summary.data?.data.rework ?? "—"}</b>
									<span>返工</span>
								</div>
								<div>
									<b>{summary.data?.data.rejected ?? "—"}</b>
									<span>打回</span>
								</div>
							</div>
						</ComponentScope>

						<ComponentScope
							componentId="files-recent"
							configCategory="creative"
							as="section"
							className="panel"
						>
							<div className="section-title">
								最近素材
								<span>点击进剪辑查看</span>
							</div>
							{(recent.data?.data.length ?? 0) === 0 ? (
								<p className="muted">还没有素材；进剪辑导入或生成。</p>
							) : (
								<div className="recent-assets">
									{(recent.data?.data ?? []).map((asset) => (
										<button
											type="button"
											key={asset.id}
											className="recent-asset"
											title={`${asset.rel_path}\n${shortDate(asset.created_at)}`}
											onClick={() => onOpenEditor(asset.id)}
										>
											{asset.kind === "image" ||
											/\.psd$/i.test(asset.rel_path) ? (
												<img
													src={
														/\.psd$/i.test(asset.rel_path)
															? `/api/v1/adobe/assets/${encodeURIComponent(asset.id)}/psd/preview?w=320`
															: `/api/v1/assets/${encodeURIComponent(asset.id)}/thumb?w=320`
													}
													alt=""
													loading="lazy"
												/>
											) : (
												<span className="recent-asset-placeholder">
													{asset.kind === "video" ? "▶" : asset.kind}
												</span>
											)}
											<span className={`state ${asset.review_state}`}>
												{asset.review_state}
											</span>
										</button>
									))}
								</div>
							)}
						</ComponentScope>

						<ComponentScope
							componentId="files-episodes"
							configCategory="creative"
							as="section"
							className="file-episodes"
						>
							<EpisodesPanel projectId={current.id} />
						</ComponentScope>

						<ComponentScope componentId="files-pack" configCategory="creative">
							<PackPanel projectId={current.id} />
						</ComponentScope>
						<ComponentScope
							componentId="files-export"
							configCategory="creative"
						>
							<ExportPanel projectId={current.id} />
						</ComponentScope>
						<ComponentScope
							componentId="files-characters"
							configCategory="characters"
						>
							<CharacterPanel projectId={current.id} />
						</ComponentScope>
					</>
				)}
			</main>
		</>
	);
}
