import { useQueryClient } from "@tanstack/react-query";

import { AdobeOpenDialog } from "../features/adobe/AdobeOpenDialog";
import { BlockoutDesk } from "../features/blockout/BlockoutDesk";
import { ConfigDesk } from "../features/config/ConfigDesk";
import { EditorDesk } from "../features/editor/EditorDesk";
import { ExportsDesk } from "../features/exports/ExportsDesk";
import { FilesDesk } from "../features/files/FilesDesk";
import { JobsDesk } from "../features/jobs/JobsDesk";
import { PlatformsDesk } from "../features/platforms/PlatformsDesk";
import { ReviewDesk } from "../features/review/ReviewDesk";
import { SourcesDesk } from "../features/sources/SourcesDesk";
import type { AdobeImportResult } from "../shared/api/adobe";
import type { RealtimeStatus } from "../shared/api/realtime";
import type { Project } from "../shared/api/types";
import { TABS, type View } from "./tabs";

type HeaderProps = {
	healthy: boolean;
	healthLoading: boolean;
	selectedId: string | null;
	projectList: Project[];
	onSelectProject: (id: string | null) => void;
	view: View;
	onSelectView: (view: View) => void;
	queued: number;
	running: number;
	realtime: RealtimeStatus;
	mobileSidebar: boolean;
	mobileAgent: boolean;
	onToggleSidebar: () => void;
	onToggleAgent: () => void;
};

export function AppHeader({
	healthy,
	healthLoading,
	selectedId,
	projectList,
	onSelectProject,
	view,
	onSelectView,
	queued,
	running,
	realtime,
	mobileSidebar,
	mobileAgent,
	onToggleSidebar,
	onToggleAgent,
}: HeaderProps) {
	return (
		<header className="topbar">
			<button
				type="button"
				className="ghost icon sidebar-toggle"
				data-testid="sidebar-toggle"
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
				<svg
					className="brand-mark"
					viewBox="0 0 32 32"
					width="28"
					height="28"
					aria-hidden="true"
				>
					<defs>
						<linearGradient
							id="sdw-brand-grad"
							x1="5"
							y1="5"
							x2="27"
							y2="27"
							gradientUnits="userSpaceOnUse"
						>
							<stop offset="0" stopColor="#7aa2f7" />
							<stop offset="1" stopColor="#bb9af7" />
						</linearGradient>
					</defs>
					<rect
						x="1"
						y="1"
						width="30"
						height="30"
						rx="8"
						fill="#11141c"
						stroke="#2c3342"
					/>
					<rect
						x="3.4"
						y="3.4"
						width="25.2"
						height="25.2"
						rx="5.8"
						fill="none"
						stroke="url(#sdw-brand-grad)"
						strokeOpacity="0.28"
						strokeWidth="0.9"
					/>
					<text
						x="15.7"
						y="22.1"
						textAnchor="middle"
						fontFamily="SimHei, '黑体', 'Microsoft YaHei', 'PingFang SC', 'Noto Sans CJK SC', sans-serif"
						fontSize="16.5"
						fontWeight="600"
						letterSpacing="0.2"
					>
						<tspan fill="#7aa2f7">S</tspan>
						<tspan fill="#bb9af7">D</tspan>
					</text>
				</svg>
				<span className="logo-word">
					<span className="logo-sd">
						<span className="logo-s">S</span>
						<span className="logo-d">D</span>
					</span>
					<em>Workflow</em>
				</span>
			</div>
			<select
				className="proj-select"
				data-testid="project-select"
				aria-label="切换工程"
				value={selectedId ?? ""}
				onChange={(event) => onSelectProject(event.target.value || null)}
			>
				{projectList.length === 0 ? <option value="">未打开工程</option> : null}
				{projectList.map((project) => (
					<option key={project.id} value={project.id}>
						{project.name}
					</option>
				))}
			</select>
			<button
				type="button"
				className="ghost"
				data-testid="manage-projects"
				title="管理工程 / 导入工程包"
				onClick={() => onSelectView("files")}
			>
				管理
			</button>
			<button
				type="button"
				className="ghost"
				data-testid="new-project"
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
				{TABS.map((tab) => (
					<button
						type="button"
						key={tab.id}
						className={`view-tab ${view === tab.id ? "on" : ""}`}
						data-testid={`tab-${tab.id}`}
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
				className="ghost agent-toggle"
				data-testid="agent-toggle"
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
			<span className={healthy ? "" : "offline"}>
				<i className={`dot ${healthy ? "live" : "bad"}`} />
				{healthy ? "服务在线" : "服务离线"}
			</span>
			<span>
				工程 <b>{projectCount}</b>
			</span>
			<span>
				等待 <b>{queued}</b> · 正在工作 <b>{running}</b>
			</span>
			<span>
				当前 <b>{selectedName ?? "未打开"}</b>
			</span>
			<div className="spacer" />
			<span data-testid="app-version" title="服务端版本">
				版本 <b>{version ? `v${version}` : "…"}</b>
			</span>
			<span>
				schema <b>{schema ?? "…"}</b>
			</span>
			<span data-testid="ui-build" title="界面构建时间；刷新后没变说明用了缓存">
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
	onAdobeFile: (file: File) => void;
};

export function DeskRouter({
	view,
	projectId,
	onSelectProject,
	onSelectView,
	onOpenEditor,
	pendingAssetId,
	onFocusConsumed,
	onAdobeFile,
}: DeskRouterProps) {
	switch (view) {
		case "files":
			return (
				<FilesDesk
					projectId={projectId}
					onSelectProject={onSelectProject}
					onOpenEditor={onOpenEditor}
					onAdobeFile={onAdobeFile}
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
				/>
			);
		case "review":
			return <ReviewDesk projectId={projectId} />;
		case "jobs":
			return <JobsDesk projectId={projectId} />;
		case "blockout":
			return <BlockoutDesk projectId={projectId} />;
		case "sources":
			return <SourcesDesk projectId={projectId} />;
		case "platforms":
			return <PlatformsDesk projectId={projectId} />;
		case "exports":
			return <ExportsDesk projectId={projectId} />;
		case "config":
			return <ConfigDesk projectId={projectId} />;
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
