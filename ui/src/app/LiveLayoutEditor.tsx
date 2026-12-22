import {
	type PointerEvent as ReactPointerEvent,
	useEffect,
	useMemo,
	useRef,
	useState,
} from "react";

import {
	type ComponentGroup,
	sortedComponentCatalog,
	updateComponentPrefs,
	useAllComponentPrefs,
} from "./componentPrefs";

type Props = {
	sidebarValue: number;
	agentValue: number;
	onSidebarChange: (value: number) => void;
	onAgentChange: (value: number) => void;
	group: ComponentGroup;
};

const PREVIEW_NOMINAL_WIDTH = 1200;
const PREVIEW_MIN_SCALE = 0.35;

function clamp(value: number, min: number, max: number) {
	return Math.max(min, Math.min(max, Math.round(value)));
}

/** 直接在缩小的实时窗口里拖拽分栏与组件卡片，不显示数值输入框。 */
export function LiveLayoutEditor({
	sidebarValue,
	agentValue,
	onSidebarChange,
	onAgentChange,
	group,
}: Props) {
	const prefs = useAllComponentPrefs();
	const windowRef = useRef<HTMLDivElement>(null);
	const mainRef = useRef<HTMLElement>(null);
	const [scale, setScale] = useState(0.72);
	const ordered = useMemo(
		() =>
			sortedComponentCatalog(prefs).filter((item) => {
				const hidden = prefs[item.id]?.hidden;
				return item.group === group && (item.allowHide === false || !hidden);
			}),
		[group, prefs],
	);

	useEffect(() => {
		const node = windowRef.current;
		if (!node) return;
		const sync = () => {
			const width = node.clientWidth || PREVIEW_NOMINAL_WIDTH;
			setScale(
				Math.max(PREVIEW_MIN_SCALE, Math.min(1, width / PREVIEW_NOMINAL_WIDTH)),
			);
		};
		sync();
		if (typeof ResizeObserver === "undefined") return;
		const observer = new ResizeObserver(sync);
		observer.observe(node);
		return () => observer.disconnect();
	}, []);

	const dragWindow = (
		event: ReactPointerEvent<HTMLElement>,
		onMove: (moveEvent: globalThis.PointerEvent) => void,
	) => {
		if (event.button !== 0) return;
		event.preventDefault();
		event.stopPropagation();
		const move = (moveEvent: globalThis.PointerEvent) => onMove(moveEvent);
		const up = () => {
			window.removeEventListener("pointermove", move);
			window.removeEventListener("pointerup", up);
			window.removeEventListener("pointercancel", up);
			document.body.classList.remove("col-resizing");
		};
		document.body.classList.add("col-resizing");
		window.addEventListener("pointermove", move);
		window.addEventListener("pointerup", up);
		window.addEventListener("pointercancel", up);
	};

	const resizeSidebar = (event: ReactPointerEvent<HTMLElement>) => {
		const startX = event.clientX;
		const start = sidebarValue;
		dragWindow(event, (moveEvent) => {
			onSidebarChange(
				start + (moveEvent.clientX - startX) / Math.max(scale, 0.01),
			);
		});
	};

	const resizeAgent = (event: ReactPointerEvent<HTMLElement>) => {
		const startX = event.clientX;
		const start = agentValue;
		dragWindow(event, (moveEvent) => {
			onAgentChange(
				start - (moveEvent.clientX - startX) / Math.max(scale, 0.01),
			);
		});
	};

	const moveComponent = (event: ReactPointerEvent<HTMLElement>, id: string) => {
		const main = mainRef.current;
		if (!main) return;
		const rect = main.getBoundingClientRect();
		let last = prefs[id]?.align ?? "";
		dragWindow(event, (moveEvent) => {
			const ratio = (moveEvent.clientX - rect.left) / Math.max(rect.width, 1);
			const next = ratio < 0.34 ? "start" : ratio > 0.66 ? "end" : "center";
			if (next === last) return;
			last = next;
			updateComponentPrefs(id, { align: next });
		});
	};

	const resizeComponent = (
		event: ReactPointerEvent<HTMLElement>,
		id: string,
	) => {
		const main = mainRef.current;
		if (!main) return;
		const rect = main.getBoundingClientRect();
		const startX = event.clientX;
		const startY = event.clientY;
		const startWidth = prefs[id]?.width ?? 100;
		const startHeight = prefs[id]?.minHeight ?? 68;
		let width = startWidth;
		let height = startHeight;
		dragWindow(event, (moveEvent) => {
			const nextWidth = clamp(
				startWidth +
					((moveEvent.clientX - startX) / Math.max(rect.width, 1)) * 100,
				20,
				100,
			);
			const nextHeight = clamp(
				startHeight + (moveEvent.clientY - startY) / Math.max(scale, 0.01),
				40,
				420,
			);
			if (nextWidth === width && nextHeight === height) return;
			width = nextWidth;
			height = nextHeight;
			updateComponentPrefs(id, {
				width: nextWidth >= 100 ? undefined : nextWidth,
				minHeight: nextHeight,
			});
		});
	};

	const sidebarPreview = Math.max(64, Math.round(sidebarValue * scale));
	const agentPreview = Math.max(76, Math.round(agentValue * scale));

	return (
		<div
			ref={windowRef}
			className="live-layout-window"
			data-testid="layout-live-preview"
			data-preview-group={group}
		>
			<div className="live-layout-ribbon">
				<span>SDWorkflow</span>
				<i>实时窗口预览 · {group}</i>
				<strong>拖动改变，松手生效</strong>
			</div>
			<div className="live-layout-body">
				<aside
					className="live-layout-zone sidebar"
					style={{ width: sidebarPreview }}
				>
					<b>左栏</b>
					<span>工程 / 工作台</span>
				</aside>
				<hr
					className="live-layout-resizer vertical"
					aria-orientation="vertical"
					aria-label="拖动调整左栏宽度"
					data-testid="live-layout-sidebar-handle"
					onPointerDown={resizeSidebar}
				/>
				<main className="live-layout-main" ref={mainRef}>
					<div className="live-layout-component-stack">
						{ordered.map((item) => {
							const itemPrefs = prefs[item.id] ?? {};
							const align = itemPrefs.align ?? "start";
							const width = itemPrefs.width ?? 100;
							const minHeight = clamp(
								(itemPrefs.minHeight ?? 68) * scale,
								30,
								220,
							);
							return (
								<div
									key={item.id}
									className={`live-layout-card align-${align}`}
									data-testid={`live-layout-card-${item.id}`}
									style={{
										width: `${width}%`,
										minHeight,
										alignSelf: align,
									}}
								>
									<button
										type="button"
										className="live-layout-card-drag"
										aria-label={`拖动${item.label}调整水平位置`}
										onPointerDown={(event) => moveComponent(event, item.id)}
									>
										<span>⋮⋮</span>
										<b>{item.label}</b>
									</button>
									<span
										className="live-layout-card-resize"
										role="presentation"
										data-testid={`live-layout-resize-${item.id}`}
										onPointerDown={(event) => resizeComponent(event, item.id)}
									/>
								</div>
							);
						})}
						{ordered.length === 0 ? (
							<div className="live-layout-empty">当前界面没有可见组件</div>
						) : null}
					</div>
				</main>
				<hr
					className="live-layout-resizer vertical"
					aria-orientation="vertical"
					aria-label="拖动调整 Agent 宽度"
					data-testid="live-layout-agent-handle"
					onPointerDown={resizeAgent}
				/>
				<aside
					className="live-layout-zone agent"
					style={{ width: agentPreview }}
				>
					<b>Agent</b>
					<span>消息与工具过程</span>
				</aside>
			</div>
			<div className="live-layout-status">状态栏</div>
		</div>
	);
}
