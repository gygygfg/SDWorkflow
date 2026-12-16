import { useQuery } from "@tanstack/react-query";
import { useCallback, useState } from "react";

import { AgentPanel } from "../features/agent/AgentPanel";
import { ToolApprovalPrompt } from "../features/agent/ToolApprovalPrompt";
import { CostPrompt } from "../features/cost/CostPrompt";
import { jobsApi } from "../shared/api/jobs";
import { projectsApi } from "../shared/api/projects";
import { useRealtime } from "../shared/api/realtime";
import { systemApi } from "../shared/api/system";
import {
	AdobeQueueDialog,
	AppHeader,
	AppStatusBar,
	DeskRouter,
} from "./AppChrome";
import {
	AGENT_DEFAULT,
	AGENT_MAX,
	AGENT_MIN,
	SIDEBAR_DEFAULT,
	SIDEBAR_MAX,
	SIDEBAR_MIN,
	Splitter,
} from "./Splitter";
import type { View } from "./tabs";
import {
	useAdobeFileEvents,
	useAdobeQueue,
	useCloseBehaviorSync,
	useDrawerKeyboardAndResize,
	useGlobalFileDrop,
	useInitialProject,
	useLayoutWidths,
	usePersistAgentCollapse,
	usePersistSelectedProject,
	useSidebarMobileAutoClose,
	useThemeAccent,
	useToastNavigation,
	useViewShortcuts,
} from "./useAppShell";

export type { View };

function readInitialProjectId(): string | null {
	return window.localStorage.getItem("sdw.project.id");
}

function readInitialAgentCollapsed(): boolean {
	return window.localStorage.getItem("sdw.agent.collapsed") === "1";
}

export function App() {
	const realtime = useRealtime();
	const [selectedId, setSelectedId] = useState<string | null>(
		readInitialProjectId,
	);
	const [view, setView] = useState<View>("editor");
	const [agentCollapsed, setAgentCollapsed] = useState(
		readInitialAgentCollapsed,
	);
	// 窄屏抽屉：左栏和 Agent 都从侧边滑出，避免 800px 以下把内容挤成上下两截。
	const [mobileSidebar, setMobileSidebar] = useState(false);
	const [mobileAgent, setMobileAgent] = useState(false);
	// 文件页点最近素材 → 剪辑页直接选中它。
	const [pendingAssetId, setPendingAssetId] = useState<string | null>(null);

	const { layoutRef, sidebarWidth, agentWidth } = useLayoutWidths();

	const health = useQuery({
		queryKey: ["health"],
		queryFn: () => systemApi.health(),
	});

	const projects = useQuery({
		queryKey: ["projects"],
		queryFn: () => projectsApi.list(100),
	});

	const jobs = useQuery({
		queryKey: ["jobs-summary"],
		queryFn: () => jobsApi.list(undefined, 100),
		refetchInterval: 15000,
	});

	const projectList = projects.data?.data ?? [];
	const jobList = jobs.data?.data ?? [];
	const queued = jobList.filter((job) => job.state === "queued").length;
	const running = jobList.filter((job) => job.state === "running").length;

	useInitialProject(
		projectList,
		projects.data != null,
		projects.isLoading,
		selectedId,
		setSelectedId,
	);
	usePersistSelectedProject(selectedId);
	usePersistAgentCollapse(agentCollapsed);
	useCloseBehaviorSync();
	useDrawerKeyboardAndResize(setMobileSidebar, setMobileAgent);
	useSidebarMobileAutoClose(mobileSidebar, setMobileSidebar);

	const adobeQueue = useAdobeQueue();
	const { dropping, uploadError } = useGlobalFileDrop(
		selectedId,
		adobeQueue.addFiles,
	);
	useAdobeFileEvents(adobeQueue.addFile);

	const selectView = useCallback((next: View) => {
		setView(next);
		setMobileSidebar(false);
		setMobileAgent(false);
	}, []);
	useViewShortcuts(selectView);
	useToastNavigation(selectView);
	useThemeAccent();

	const healthy = health.data?.data.status === "ok";
	const version = health.data?.data.version;
	const schema = health.data?.data.schema_version;
	const selected =
		projectList.find((project) => project.id === selectedId) ?? null;

	const handleOpenEditor = (assetId?: string) => {
		if (assetId) setPendingAssetId(assetId);
		selectView("editor");
	};
	const handleToggleSidebar = () => {
		setMobileSidebar((value) => !value);
		setMobileAgent(false);
	};
	const handleToggleAgent = () => {
		const next = !mobileAgent;
		setMobileAgent(next);
		setMobileSidebar(false);
		if (next) setAgentCollapsed(false);
	};
	const handleCloseDrawers = () => {
		setMobileSidebar(false);
		setMobileAgent(false);
	};

	const layoutClasses = ["layout with-agent agent-drawer"];
	if (agentCollapsed) layoutClasses.push("agent-collapsed");
	if (mobileSidebar) layoutClasses.push("sidebar-open");
	if (mobileAgent) layoutClasses.push("agent-open");
	const layoutClass = layoutClasses.join(" ");

	return (
		<div className="app">
			<AppHeader
				healthy={healthy}
				healthLoading={health.isLoading}
				selectedId={selectedId}
				projectList={projectList}
				onSelectProject={setSelectedId}
				view={view}
				onSelectView={selectView}
				queued={queued}
				running={running}
				realtime={realtime}
				mobileSidebar={mobileSidebar}
				mobileAgent={mobileAgent}
				onToggleSidebar={handleToggleSidebar}
				onToggleAgent={handleToggleAgent}
			/>

			<div className={layoutClass} ref={layoutRef}>
				<DeskRouter
					view={view}
					projectId={selectedId}
					onSelectProject={setSelectedId}
					onSelectView={selectView}
					onOpenEditor={handleOpenEditor}
					pendingAssetId={pendingAssetId}
					onFocusConsumed={() => setPendingAssetId(null)}
					onAdobeFile={adobeQueue.addFile}
				/>
				<AgentPanel
					compact
					collapsed={agentCollapsed}
					onToggle={() => setAgentCollapsed((value) => !value)}
				/>
				<Splitter
					side="left"
					label="调整左栏宽度"
					layoutRef={layoutRef}
					widthRef={sidebarWidth}
					cssVar="--sidebar-w"
					storageKey="sdw.sidebar.w"
					fallback={SIDEBAR_DEFAULT}
					min={SIDEBAR_MIN}
					max={SIDEBAR_MAX}
				/>
				{!agentCollapsed ? (
					<Splitter
						side="right"
						label="调整 Agent 宽度"
						layoutRef={layoutRef}
						widthRef={agentWidth}
						cssVar="--agent-w"
						storageKey="sdw.agent.w"
						fallback={AGENT_DEFAULT}
						min={AGENT_MIN}
						max={AGENT_MAX}
					/>
				) : null}
				{mobileSidebar || mobileAgent ? (
					<button
						type="button"
						className={`drawer-backdrop${mobileAgent ? " agent" : ""}`}
						aria-label="关闭抽屉"
						data-testid="drawer-backdrop"
						onClick={handleCloseDrawers}
					/>
				) : null}
			</div>

			<AppStatusBar
				healthy={healthy}
				projectCount={projectList.length}
				queued={queued}
				running={running}
				selectedName={selected?.name ?? null}
				version={version}
				schema={schema}
			/>

			{uploadError ? (
				<div className="form-error global-upload-error" role="alert">
					{uploadError}
				</div>
			) : null}
			{dropping ? (
				<div className="global-drop-hint">松开导入素材到当前工程</div>
			) : null}
			<CostPrompt />
			<ToolApprovalPrompt />

			{adobeQueue.queue.length > 0 && selectedId ? (
				<AdobeQueueDialog
					projectId={selectedId}
					file={adobeQueue.queue[0]}
					onClose={adobeQueue.shift}
					onOpenPhoto={(assetId) => {
						setPendingAssetId(assetId);
						selectView("editor");
						adobeQueue.shift();
					}}
					onShowEditor={() => selectView("editor")}
				/>
			) : null}
		</div>
	);
}
