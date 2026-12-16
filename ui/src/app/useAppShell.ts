import { type QueryClient, useQueryClient } from "@tanstack/react-query";
import {
	type Dispatch,
	type SetStateAction,
	useCallback,
	useEffect,
	useRef,
	useState,
} from "react";

import { isAdobeProjectFile } from "../shared/api/adobe";
import { projectsApi } from "../shared/api/projects";
import type { Project } from "../shared/api/types";
import {
	nativeBridge,
	readCloseBehavior,
	useDesktopConfig,
} from "../shared/desktop";
import { filesFromDataTransfer, isExternalFileDrag } from "../shared/dnd";
import {
	AGENT_DEFAULT,
	AGENT_MAX,
	AGENT_MIN,
	readStoredWidth,
	SIDEBAR_DEFAULT,
	SIDEBAR_MAX,
	SIDEBAR_MIN,
} from "./Splitter";
import { TAB_ORDER, type View } from "./tabs";

type AccentWindow = Window & { sdwNative?: { accent?: string } };

export function useLayoutWidths() {
	const layoutRef = useRef<HTMLDivElement>(null);
	const sidebarWidth = useRef(
		readStoredWidth("sdw.sidebar.w", SIDEBAR_DEFAULT, SIDEBAR_MIN, SIDEBAR_MAX),
	);
	const agentWidth = useRef(
		readStoredWidth("sdw.agent.w", AGENT_DEFAULT, AGENT_MIN, AGENT_MAX),
	);

	useEffect(() => {
		const layout = layoutRef.current;
		if (!layout) return;
		layout.style.setProperty("--sidebar-w", `${sidebarWidth.current}px`);
		layout.style.setProperty("--agent-w", `${agentWidth.current}px`);
	}, []);

	return { layoutRef, sidebarWidth, agentWidth };
}

export function useInitialProject(
	projectList: Project[],
	hasData: boolean,
	isLoading: boolean,
	selectedId: string | null,
	setSelectedId: Dispatch<SetStateAction<string | null>>,
) {
	const [initialProjectDone, setInitialProjectDone] = useState(false);
	useEffect(() => {
		if (initialProjectDone || isLoading || !hasData) return;
		setInitialProjectDone(true);
		if (
			!selectedId ||
			!projectList.some((project) => project.id === selectedId)
		) {
			setSelectedId(projectList[0]?.id ?? null);
		}
	}, [
		hasData,
		initialProjectDone,
		isLoading,
		projectList,
		selectedId,
		setSelectedId,
	]);
}

export function usePersistSelectedProject(selectedId: string | null) {
	useEffect(() => {
		if (selectedId) window.localStorage.setItem("sdw.project.id", selectedId);
		else window.localStorage.removeItem("sdw.project.id");
	}, [selectedId]);
}

export function usePersistAgentCollapse(collapsed: boolean) {
	useEffect(() => {
		window.localStorage.setItem("sdw.agent.collapsed", collapsed ? "1" : "0");
	}, [collapsed]);
}

export function useCloseBehaviorSync() {
	const desktopConfig = useDesktopConfig();
	useEffect(() => {
		nativeBridge()?.setCloseBehavior?.(readCloseBehavior(desktopConfig.data));
	}, [desktopConfig.data]);
}

export function useViewShortcuts(onSelectView: (view: View) => void) {
	useEffect(() => {
		const onKey = (event: KeyboardEvent) => {
			if (!event.altKey || event.ctrlKey || event.metaKey || event.shiftKey)
				return;
			const next = TAB_ORDER[Number(event.key) - 1];
			if (!next) return;
			event.preventDefault();
			onSelectView(next);
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [onSelectView]);
}

export function useDrawerKeyboardAndResize(
	setMobileSidebar: Dispatch<SetStateAction<boolean>>,
	setMobileAgent: Dispatch<SetStateAction<boolean>>,
) {
	useEffect(() => {
		const closeDrawers = () => {
			setMobileSidebar(false);
			setMobileAgent(false);
		};
		const onKey = (event: KeyboardEvent) => {
			if (event.key === "Escape") closeDrawers();
		};
		const onResize = () => {
			if (window.innerWidth > 1180) closeDrawers();
		};
		window.addEventListener("keydown", onKey);
		window.addEventListener("resize", onResize);
		return () => {
			window.removeEventListener("keydown", onKey);
			window.removeEventListener("resize", onResize);
		};
	}, [setMobileAgent, setMobileSidebar]);
}

export function useSidebarMobileAutoClose(
	mobileSidebar: boolean,
	setMobileSidebar: Dispatch<SetStateAction<boolean>>,
) {
	useEffect(() => {
		if (!mobileSidebar) return;
		const onClick = (event: MouseEvent) => {
			if (window.innerWidth > 800) return;
			const target = event.target as HTMLElement | null;
			if (!target?.closest(".sidebar")) return;
			if (
				target.closest(
					"input, select, textarea, .assets-panel, .create-project, .job-create, .label-form",
				)
			) {
				return;
			}
			if (
				target.closest(
					".project, .nav-button, .review-filter, .config-cat, .source-site, .platform-side, .export-project, .job-row",
				)
			) {
				setMobileSidebar(false);
			}
		};
		document.addEventListener("click", onClick);
		return () => document.removeEventListener("click", onClick);
	}, [mobileSidebar, setMobileSidebar]);
}

async function uploadMediaFiles(
	projectId: string,
	files: File[],
	queryClient: QueryClient,
	onError: (message: string) => void,
) {
	for (const file of files) {
		try {
			await projectsApi.uploadAsset(projectId, file);
		} catch (error) {
			onError(error instanceof Error ? error.message : "导入素材失败");
		}
	}
	void queryClient.invalidateQueries({ queryKey: ["assets", projectId] });
	void queryClient.invalidateQueries({
		queryKey: ["branch-assets", projectId],
	});
	void queryClient.invalidateQueries({
		queryKey: ["review-summary", projectId],
	});
}

export function useGlobalFileDrop(
	selectedId: string | null,
	onAdobeFiles: (files: File[]) => void,
) {
	const queryClient = useQueryClient();
	const [dropping, setDropping] = useState(false);
	const [uploadError, setUploadError] = useState<string | null>(null);

	useEffect(() => {
		const onOver = (event: DragEvent) => {
			if (!selectedId || !isExternalFileDrag(event.dataTransfer)) return;
			event.preventDefault();
			if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
			setDropping(true);
		};
		const onLeave = (event: DragEvent) => {
			if (!event.relatedTarget) setDropping(false);
		};
		const onDrop = (event: DragEvent) => {
			if (!selectedId || !isExternalFileDrag(event.dataTransfer)) return;
			const files = filesFromDataTransfer(event.dataTransfer);
			setDropping(false);
			if (files.length === 0) return;
			event.preventDefault();
			setUploadError(null);
			const adobeFiles = files.filter(isAdobeProjectFile);
			const mediaFiles = files.filter((file) => !isAdobeProjectFile(file));
			if (adobeFiles.length > 0) onAdobeFiles(adobeFiles);
			if (mediaFiles.length === 0) return;
			void uploadMediaFiles(
				selectedId,
				mediaFiles,
				queryClient,
				setUploadError,
			);
		};
		window.addEventListener("dragover", onOver, true);
		window.addEventListener("dragleave", onLeave, true);
		window.addEventListener("drop", onDrop, true);
		return () => {
			window.removeEventListener("dragover", onOver, true);
			window.removeEventListener("dragleave", onLeave, true);
			window.removeEventListener("drop", onDrop, true);
		};
	}, [onAdobeFiles, queryClient, selectedId]);

	return { dropping, uploadError };
}

export function useAdobeQueue() {
	const [queue, setQueue] = useState<File[]>([]);
	const addFile = useCallback((file: File) => {
		setQueue((current) => [...current, file]);
	}, []);
	const addFiles = useCallback((files: File[]) => {
		setQueue((current) => [...current, ...files]);
	}, []);
	const shift = useCallback(() => {
		setQueue((current) => current.slice(1));
	}, []);
	return { queue, addFile, addFiles, shift };
}

export function useAdobeFileEvents(onAdobeFile: (file: File) => void) {
	useEffect(() => {
		const handler = (event: Event) => {
			const file = (event as CustomEvent<File>).detail;
			if (file) onAdobeFile(file);
		};
		window.addEventListener("sdw:adobe-file", handler);
		return () => window.removeEventListener("sdw:adobe-file", handler);
	}, [onAdobeFile]);
}

export function useToastNavigation(onSelectView: (view: View) => void) {
	useEffect(() => {
		const openJobs = () => onSelectView("jobs");
		window.addEventListener("sdw:toast-click", openJobs);
		return () => window.removeEventListener("sdw:toast-click", openJobs);
	}, [onSelectView]);
}

export function useThemeAccent() {
	useEffect(() => {
		const paint = (accent?: string) => {
			if (accent)
				document.documentElement.style.setProperty("--accent", accent);
		};
		paint((window as AccentWindow).sdwNative?.accent);
		const onTheme = (event: Event) => {
			paint((event as CustomEvent<{ accent?: string }>).detail?.accent);
		};
		window.addEventListener("sdw:theme", onTheme);
		return () => window.removeEventListener("sdw:theme", onTheme);
	}, []);
}
