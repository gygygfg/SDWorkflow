import { useQuery } from "@tanstack/react-query";
import { useCallback, useEffect, useState } from "react";

import { AgentPanel } from "../features/agent/AgentPanel";
import { ToolApprovalPrompt } from "../features/agent/ToolApprovalPrompt";
import { UiGuideOverlay } from "../features/agent/UiGuideOverlay";
import { CostPrompt } from "../features/cost/CostPrompt";
import type { FilesMode } from "../features/files/FilesModeTabs";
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
	LAYOUT_DENSITY_EVENT,
	type LayoutDensity,
	readLayoutDensity,
	writeLayoutDensity,
} from "./componentPrefs";
import type { ConfigCategory } from "./configCategories";
import { LayoutManager } from "./LayoutManager";
import {
	AGENT_DEFAULT,
	AGENT_MAX,
	AGENT_MIN,
	AGENT_WIDTH_KEY,
	SIDEBAR_DEFAULT,
	SIDEBAR_MAX,
	SIDEBAR_MIN,
	SIDEBAR_WIDTH_KEY,
	Splitter,
} from "./Splitter";
import type { View } from "./tabs";
import {
	useAdobeFileEvents,
	useAdobeQueue,
	useDrawerKeyboardAndResize,
	useGlobalFileDrop,
	useInitialProject,
	useLayoutWidths,
	usePersistAgentCollapse,
	usePersistSelectedProject,
	useSidebarMobileAutoClose,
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
	const [pendingReviewAssetId, setPendingReviewAssetId] = useState<
		string | null
	>(null);
	const [layoutOpen, setLayoutOpen] = useState(false);
	const [configCategory, setConfigCategory] = useState<ConfigCategory | null>(
		null,
	);
	const [filesMode, setFilesMode] = useState<FilesMode>("project");
	const [density, setDensity] = useState<LayoutDensity>(readLayoutDensity);

	const {
		layoutRef,
		sidebarWidth,
		agentWidth,
		sidebarValue,
		agentValue,
		applyWidth,
		resetWidths,
	} = useLayoutWidths(agentCollapsed);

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
	useDrawerKeyboardAndResize(setMobileSidebar, setMobileAgent);
	useSidebarMobileAutoClose(mobileSidebar, setMobileSidebar);

	const selectView = useCallback((next: View) => {
		if (next === "files") setFilesMode("project");
		setView(next);
		setMobileSidebar(false);
		setMobileAgent(false);
	}, []);
	const handleOpenReview = useCallback(
		(assetId: string) => {
			setPendingReviewAssetId(assetId);
			selectView("review");
		},
		[selectView],
	);
	const handleReviewFocusConsumed = useCallback(
		() => setPendingReviewAssetId(null),
		[],
	);
	const adobeQueue = useAdobeQueue();
	const { dropping, uploadError } = useGlobalFileDrop(
		selectedId,
		adobeQueue.addFiles,
		(asset) => {
			if (asset.review_state !== "approved") handleOpenReview(asset.id);
		},
	);
	useAdobeFileEvents(adobeQueue.addFile);

	const openExports = useCallback(() => {
		setFilesMode("exports");
		setView("files");
		setMobileSidebar(false);
		setMobileAgent(false);
	}, []);
	useEffect(() => {
		const onOpenConfig = (event: Event) => {
			const detail = (event as CustomEvent<{ category?: ConfigCategory }>)
				.detail;
			if (detail?.category) setConfigCategory(detail.category);
			selectView("config");
		};
		window.addEventListener("sdw:open-config", onOpenConfig);
		return () => window.removeEventListener("sdw:open-config", onOpenConfig);
	}, [selectView]);
	useEffect(() => {
		document.documentElement.dataset.density = density;
	}, [density]);
	useEffect(() => {
		const syncDensity = () => setDensity(readLayoutDensity());
		window.addEventListener(LAYOUT_DENSITY_EVENT, syncDensity);
		window.addEventListener("storage", syncDensity);
		return () => {
			window.removeEventListener(LAYOUT_DENSITY_EVENT, syncDensity);
			window.removeEventListener("storage", syncDensity);
		};
	}, []);
	useViewShortcuts(selectView);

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
	const handleRequestOpenAgent = () => {
		setAgentCollapsed(false);
		if (window.matchMedia("(max-width: 1180px)").matches) {
			setMobileAgent(true);
			setMobileSidebar(false);
		}
	};
	const handleCloseDrawers = () => {
		setMobileSidebar(false);
		setMobileAgent(false);
	};
	const handleDensityChange = (next: LayoutDensity) => {
		setDensity(next);
		writeLayoutDensity(next);
	};

	const layoutClasses = ["layout with-agent agent-drawer"];
	layoutClasses.push(`view-${view}`);
	if (agentCollapsed) layoutClasses.push("agent-collapsed");
	if (mobileSidebar) layoutClasses.push("sidebar-open");
	if (mobileAgent) layoutClasses.push("agent-open");
	const layoutClass = layoutClasses.join(" ");

	return (
		<div className={`app density-${density}`}>
			<AppHeader
				healthy={healthy}
				healthLoading={health.isLoading}
				selectedId={selectedId}
				projectList={projectList}
				projectsLoading={projects.isLoading}
				onSelectProject={setSelectedId}
				view={view}
				onSelectView={selectView}
				exportActive={view === "files" && filesMode === "exports"}
				onOpenExports={openExports}
				queued={queued}
				running={running}
				realtime={realtime}
				mobileSidebar={mobileSidebar}
				mobileAgent={mobileAgent}
				onToggleSidebar={handleToggleSidebar}
				onToggleAgent={handleToggleAgent}
				onOpenLayout={() => setLayoutOpen(true)}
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
					onOpenReview={handleOpenReview}
					pendingReviewAssetId={pendingReviewAssetId}
					onReviewFocusConsumed={handleReviewFocusConsumed}
					onAdobeFile={adobeQueue.addFile}
					configCategory={configCategory}
					onConfigCategoryChange={setConfigCategory}
					filesMode={filesMode}
					onFilesModeChange={setFilesMode}
				/>
				<AgentPanel
					projectId={selectedId}
					compact
					collapsed={agentCollapsed}
					onToggle={() => setAgentCollapsed((value) => !value)}
					onRequestOpen={handleRequestOpenAgent}
				/>
				<Splitter
					side="left"
					label="调整左栏宽度"
					layoutRef={layoutRef}
					widthRef={sidebarWidth}
					cssVar="--sidebar-w"
					storageKey={SIDEBAR_WIDTH_KEY}
					fallback={SIDEBAR_DEFAULT}
					min={SIDEBAR_MIN}
					max={SIDEBAR_MAX}
					onCommit={(value) => applyWidth("left", value, false)}
				/>
				{!agentCollapsed ? (
					<Splitter
						side="right"
						label="调整 Agent 宽度"
						layoutRef={layoutRef}
						widthRef={agentWidth}
						cssVar="--agent-w"
						storageKey={AGENT_WIDTH_KEY}
						fallback={AGENT_DEFAULT}
						min={AGENT_MIN}
						max={AGENT_MAX}
						onCommit={(value) => applyWidth("right", value, false)}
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
			<UiGuideOverlay />
			<LayoutManager
				open={layoutOpen}
				onClose={() => setLayoutOpen(false)}
				sidebarValue={sidebarValue}
				agentValue={agentValue}
				onSidebarChange={(value) => applyWidth("left", value, true)}
				onAgentChange={(value) => applyWidth("right", value, true)}
				onResetWidths={() => {
					resetWidths();
					setAgentCollapsed(false);
				}}
				density={density}
				onDensityChange={handleDensityChange}
			/>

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
