import { useQueryClient } from "@tanstack/react-query";

import { AdobeOpenDialog } from "../features/adobe/AdobeOpenDialog";
import { BlockoutDesk } from "../features/blockout/BlockoutDesk";
import { ConfigDesk } from "../features/config/ConfigDesk";
import { EditorDesk } from "../features/editor/EditorDesk";
import { FilesDesk } from "../features/files/FilesDesk";
import type { FilesMode } from "../features/files/FilesModeTabs";
import { JobsDesk } from "../features/jobs/JobsDesk";
import { PlatformsDesk } from "../features/platforms/PlatformsDesk";
import { ReviewDesk } from "../features/review/ReviewDesk";
import { SourcesDesk } from "../features/sources/SourcesDesk";
import type { AdobeImportResult } from "../shared/api/adobe";
import type { RealtimeStatus } from "../shared/api/realtime";
import type { Project } from "../shared/api/types";
import type { ConfigCategory } from "./configCategories";
import { TABS, type View } from "./tabs";

type HeaderProps = {
	healthy: boolean;
	healthLoading: boolean;
	selectedId: string | null;
	projectList: Project[];
	projectsLoading: boolean;
	onSelectProject: (id: string | null) => void;
	view: View;
	onSelectView: (view: View) => void;
	exportActive: boolean;
	onOpenExports: () => void;
	queued: number;
	running: number;
	realtime: RealtimeStatus;
	mobileSidebar: boolean;
	mobileAgent: boolean;
	onToggleSidebar: () => void;
	onToggleAgent: () => void;
	onOpenLayout: () => void;
};

export function AppHeader({
	healthy,
	healthLoading,
	selectedId,
	projectList,
	projectsLoading,
	onSelectProject,
	view,
	onSelectView,
	exportActive,
	onOpenExports,
	queued,
	running,
	realtime,
	mobileSidebar,
	mobileAgent,
	onToggleSidebar,
	onToggleAgent,
	onOpenLayout,
}: HeaderProps) {
	return (
		<header className="topbar">
			<button
				type="button"
				className="ghost icon sidebar-toggle"
				data-testid="sidebar-toggle"
				data-guide-id="sidebar-toggle"
				aria-label="切换左栏"
				aria-expanded={mobileSidebar}
				title="展开 / 收起左栏（窄屏抽屉）"
				onClick={onToggleSidebar}
			>
				<svg
					className="ui-icon"
					viewBox="0 0 16 16"
					width="15"
					height="15"
					aria-hidden="true"
				>
					<rect
						x="1.5"
						y="2"
						width="13"
						height="12"
						rx="2.5"
						fill="none"
						stroke="currentColor"
						strokeWidth="1.2"
					/>
					<path d="M5.6 2.2v11.6" stroke="currentColor" strokeWidth="1.2" />
					<path
						d="M8.4 5.6h4M8.4 8h4M8.4 10.4h4"
						stroke="currentColor"
						strokeWidth="1.1"
						strokeLinecap="round"
						opacity="0.65"
					/>
				</svg>
			</button>
			<div className="logo" role="img" aria-label="SDWorkflow">
				<span className="logo-word">
					<span className="logo-sd">
						<span className="logo-s">S</span>
						<span className="logo-d">D</span>
					</span>
					<em>Workflow</em>
				</span>
			</div>
			{projectsLoading ? (
				<span
					className="proj-select project-select-loading"
					role="status"
					aria-label="正在加载工程"
					aria-busy="true"
				>
					加载工程…
				</span>
			) : (
				<select
					className="proj-select"
					data-testid="project-select"
					data-guide-id="project-select"
					aria-label="切换工程"
					value={selectedId ?? ""}
					onChange={(event) => onSelectProject(event.target.value || null)}
				>
					{projectList.length === 0 ? (
						<option value="">未打开工程</option>
					) : null}
					{projectList.map((project) => (
						<option key={project.id} value={project.id}>
							{project.name}
						</option>
					))}
				</select>
			)}
			<button
				type="button"
				className="ghost"
				data-testid="manage-projects"
				data-guide-id="manage-projects"
				title="管理工程 / 导入工程包"
				onClick={() => onSelectView("files")}
			>
				管理
			</button>
			<button
				type="button"
				className="ghost"
				data-testid="new-project"
				data-guide-id="new-project"
				title="新建工程"
				onClick={() => {
					onSelectView("files");
					window.setTimeout(() => {
						const input = document.getElementById(
							"new-project-name",
						) as HTMLInputElement | null;
						input?.scrollIntoView({ block: "center" });
						input?.focus();
					}, 40);
				}}
			>
				＋ 新工程
			</button>
			<span
				className={`badge stage ${healthy ? "ok" : ""}`}
				data-testid="stage-badge"
			>
				{healthLoading ? "检查服务…" : healthy ? "服务在线" : "服务离线"}
			</span>

			<nav className="views" aria-label="主视图">
				{TABS.slice(0, -1).map((tab) => (
					<button
						type="button"
						key={tab.id}
						className={`view-tab ${
							view === tab.id && !(tab.id === "files" && exportActive)
								? "on"
								: ""
						}`}
						data-testid={`tab-${tab.id}`}
						data-guide-id={`tab-${tab.id}`}
						title={tab.title}
						onClick={() => onSelectView(tab.id)}
					>
						{tab.label}
					</button>
				))}
				<button
					type="button"
					className={`view-tab ${exportActive ? "on" : ""}`}
					data-testid="tab-exports"
					data-guide-id="tab-exports"
					title="快捷打开：文件 → 导出"
					onClick={onOpenExports}
				>
					导出
				</button>
				{TABS.slice(-1).map((tab) => (
					<button
						type="button"
						key={tab.id}
						className={`view-tab ${view === tab.id ? "on" : ""}`}
						data-testid={`tab-${tab.id}`}
						data-guide-id={`tab-${tab.id}`}
						title={tab.title}
						onClick={() => onSelectView(tab.id)}
					>
						{tab.label}
					</button>
				))}
			</nav>

			<div className="spacer" />
			<button
				type="button"
				className="ghost"
				data-testid="open-layout"
				data-guide-id="open-layout"
				title="自定义布局：分栏宽度、组件顺序与显示"
				onClick={onOpenLayout}
			>
				布局
			</button>
			<button
				type="button"
				className="ghost agent-toggle"
				data-testid="agent-toggle"
				data-guide-id="agent-toggle"
				aria-label="切换 Agent"
				aria-expanded={mobileAgent}
				title="展开 / 收起 Agent（窄屏抽屉）"
				onClick={onToggleAgent}
			>
				Agent
			</button>
			<button
				type="button"
				className="ghost queue-badge"
				data-testid="queue-badge"
				data-guide-id="queue-badge"
				title="打开任务队列"
				onClick={() => onSelectView("jobs")}
			>
				队列 <b>{queued}</b> / <b>{running}</b>
			</button>
			<span
				className="badge conn"
				data-testid="realtime-status"
				title="SSE 实时通道"
			>
				<i className={`dot ${realtime}`} />
				{realtime === "live"
					? "实时"
					: realtime === "offline"
						? "离线"
						: "连接中"}
			</span>
		</header>
	);
}

type StatusBarProps = {
	healthy: boolean;
	projectCount: number;
	queued: number;
	running: number;
	selectedName: string | null;
	version?: string;
	schema?: number;
};

export function AppStatusBar({
	healthy,
	projectCount,
	queued,
	running,
	selectedName,
	version,
	schema,
}: StatusBarProps) {
	return (
		<footer className="statusbar">
			<span className={`status-service${healthy ? "" : " offline"}`}>
				<i className={`dot ${healthy ? "live" : "bad"}`} />
				{healthy ? "服务在线" : "服务离线"}
			</span>
			<span className="status-project-count">
				工程 <b>{projectCount}</b>
			</span>
			<span className="status-jobs">
				等待 <b>{queued}</b> · 正在工作 <b>{running}</b>
			</span>
			<span className="status-current">
				当前 <b>{selectedName ?? "未打开"}</b>
			</span>
			<div className="spacer" />
			<span
				className="status-version"
				data-testid="app-version"
				title="服务端版本"
			>
				版本 <b>{version ? `v${version}` : "…"}</b>
			</span>
			<span className="status-schema">
				schema <b>{schema ?? "…"}</b>
			</span>
			<span
				className="status-ui"
				data-testid="ui-build"
				title="界面构建时间；刷新后没变说明用了缓存"
			>
				UI <b>{__UI_BUILD__}</b>
			</span>
		</footer>
	);
}

type DeskRouterProps = {
	view: View;
	projectId: string | null;
	onSelectProject: (id: string | null) => void;
	onSelectView: (view: View) => void;
	onOpenEditor: (assetId?: string) => void;
	pendingAssetId: string | null;
	onFocusConsumed: () => void;
	onOpenReview: (assetId: string) => void;
	pendingReviewAssetId: string | null;
	onReviewFocusConsumed: () => void;
	onAdobeFile: (file: File) => void;
	configCategory: ConfigCategory | null;
	onConfigCategoryChange: (category: ConfigCategory) => void;
	filesMode: FilesMode;
	onFilesModeChange: (mode: FilesMode) => void;
};

export function DeskRouter({
	view,
	projectId,
	onSelectProject,
	onSelectView,
	onOpenEditor,
	pendingAssetId,
	onFocusConsumed,
	onOpenReview,
	pendingReviewAssetId,
	onReviewFocusConsumed,
	onAdobeFile,
	configCategory,
	onConfigCategoryChange,
	filesMode,
	onFilesModeChange,
}: DeskRouterProps) {
	switch (view) {
		case "files":
			return (
				<FilesDesk
					projectId={projectId}
					onSelectProject={onSelectProject}
					onOpenEditor={onOpenEditor}
					onAdobeFile={onAdobeFile}
					mode={filesMode}
					onModeChange={onFilesModeChange}
				/>
			);
		case "editor":
			return (
				<EditorDesk
					projectId={projectId}
					onSelectProject={onSelectProject}
					onGoConfig={() => onSelectView("config")}
					focusAssetId={pendingAssetId}
					onFocusConsumed={onFocusConsumed}
					onOpenReview={onOpenReview}
				/>
			);
		case "review":
			return (
				<ReviewDesk
					projectId={projectId}
					focusAssetId={pendingReviewAssetId}
					onFocusConsumed={onReviewFocusConsumed}
				/>
			);
		case "jobs":
			return <JobsDesk projectId={projectId} />;
		case "blockout":
			return <BlockoutDesk projectId={projectId} />;
		case "sources":
			return <SourcesDesk projectId={projectId} />;
		case "platforms":
			return <PlatformsDesk projectId={projectId} />;
		case "config":
			return (
				<ConfigDesk
					projectId={projectId}
					category={configCategory ?? undefined}
					onCategoryChange={onConfigCategoryChange}
				/>
			);
		default:
			return null;
	}
}

type AdobeQueueDialogProps = {
	projectId: string;
	file: File;
	onClose: () => void;
	onOpenPhoto: (assetId: string) => void;
	onShowEditor: () => void;
};

export function AdobeQueueDialog({
	projectId,
	file,
	onClose,
	onOpenPhoto,
	onShowEditor,
}: AdobeQueueDialogProps) {
	const queryClient = useQueryClient();
	return (
		<AdobeOpenDialog
			projectId={projectId}
			file={file}
			onClose={onClose}
			onOpenPhoto={onOpenPhoto}
			onImported={(result: AdobeImportResult) => {
				void queryClient.invalidateQueries({
					queryKey: ["branches", projectId],
				});
				void queryClient.invalidateQueries({
					queryKey: ["timeline", projectId],
				});
				void queryClient.invalidateQueries({ queryKey: ["assets", projectId] });
				onShowEditor();
				if (result.branch_id) {
					void queryClient.invalidateQueries({
						queryKey: ["timeline", projectId],
					});
				}
			}}
		/>
	);
}
