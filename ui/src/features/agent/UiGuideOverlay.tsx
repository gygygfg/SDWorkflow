import { useCallback, useEffect, useMemo, useState } from "react";

import {
	UI_GUIDE_EVENT,
	type UiGuide,
	type UiGuidePlacement,
	type UiGuideStep,
} from "../../shared/api/realtime";

type Rect = {
	top: number;
	left: number;
	width: number;
	height: number;
};

function resolveGuideTarget(selector: string): Element | null {
	const value = selector.trim();
	if (!value) return null;
	const marked = document.querySelectorAll("[data-guide-id], [data-testid]");
	for (const node of Array.from(marked)) {
		if (
			node.getAttribute("data-guide-id") === value ||
			node.getAttribute("data-testid") === value
		) {
			return node;
		}
	}
	try {
		return document.querySelector(value);
	} catch {
		return null;
	}
}

function popoverPosition(
	rect: Rect,
	placement: UiGuidePlacement | undefined,
): { top: number; left: number } {
	const viewportWidth = window.innerWidth;
	const viewportHeight = window.innerHeight;
	const width = Math.min(360, viewportWidth - 24);
	const estimatedHeight = 190;
	const gap = 14;
	let side = placement ?? "auto";
	if (side === "auto") {
		if (rect.top + rect.height + gap + estimatedHeight <= viewportHeight) {
			side = "bottom";
		} else if (rect.top - gap - estimatedHeight >= 0) {
			side = "top";
		} else if (rect.left + rect.width + gap + width <= viewportWidth) {
			side = "right";
		} else {
			side = "left";
		}
	}
	let top = rect.top + rect.height + gap;
	let left = rect.left;
	if (side === "top") top = rect.top - gap - estimatedHeight;
	if (side === "bottom") top = rect.top + rect.height + gap;
	if (side === "right") {
		top = rect.top;
		left = rect.left + rect.width + gap;
	}
	if (side === "left") {
		top = rect.top;
		left = rect.left - gap - width;
	}
	left = Math.max(12, Math.min(left, viewportWidth - width - 12));
	top = Math.max(12, Math.min(top, viewportHeight - estimatedHeight - 12));
	return { top, left };
}

const WAIT_LABEL: Record<string, string> = {
	click: "请点击高亮区域",
	input: "请在高亮区域输入",
	change: "请调整高亮选项",
	dblclick: "请双击高亮区域",
	hover: "请将鼠标移到高亮区域",
	manual: "阅读后点击下一步",
};

function syncGuideTarget(
	selector: string,
	target: Element | null,
	setMissing: (value: boolean) => void,
	setRect: (value: Rect | null) => void,
): Element | null {
	let next = target;
	if (!next || !document.contains(next)) {
		next = resolveGuideTarget(selector);
		if (next) {
			next.scrollIntoView({
				block: "center",
				inline: "center",
				behavior: "smooth",
			});
		}
	}
	if (!next) {
		setMissing(true);
		setRect(null);
		return null;
	}
	const box = next.getBoundingClientRect();
	if (box.width <= 0 || box.height <= 0) {
		setMissing(true);
		setRect(null);
		return null;
	}
	setMissing(false);
	setRect({
		top: box.top,
		left: box.left,
		width: box.width,
		height: box.height,
	});
	return next;
}

function guideEventName(waitFor: string): string | null {
	if (waitFor === "hover") return "mouseover";
	if (waitFor === "manual") return null;
	return waitFor;
}

function bindGuideStep(
	step: UiGuideStep,
	advance: () => void,
	setMissing: (value: boolean) => void,
	setRect: (value: Rect | null) => void,
	setTimedOut: (value: boolean) => void,
): () => void {
	let target: Element | null = null;
	let timer = 0;
	const waitFor = step.wait_for ?? "click";
	const update = () => {
		target = syncGuideTarget(step.selector, target, setMissing, setRect);
	};
	update();
	const poll = window.setInterval(update, 300);
	window.addEventListener("scroll", update, true);
	window.addEventListener("resize", update);
	const onAction = (event: Event) => {
		if (!target) return;
		const node = event.target;
		if (node instanceof Node && (node === target || target.contains(node)))
			advance();
	};
	const eventName = guideEventName(waitFor);
	if (eventName) window.addEventListener(eventName, onAction, true);
	if (step.timeout_ms && step.timeout_ms > 0) {
		timer = window.setTimeout(() => setTimedOut(true), step.timeout_ms);
	}
	return () => {
		window.clearInterval(poll);
		if (timer) window.clearTimeout(timer);
		window.removeEventListener("scroll", update, true);
		window.removeEventListener("resize", update);
		if (eventName) window.removeEventListener(eventName, onAction, true);
	};
}

type GuidePopoverProps = {
	step: UiGuideStep;
	stepIndex: number;
	isLast: boolean;
	rect: Rect | null;
	missing: boolean;
	timedOut: boolean;
	popover: { top: number; left: number } | null;
	onAdvance: () => void;
};

function GuidePopover({
	step,
	stepIndex,
	isLast,
	rect,
	missing,
	timedOut,
	popover,
	onAdvance,
}: GuidePopoverProps) {
	return (
		<>
			{rect ? (
				<div
					className="ui-guide-highlight"
					data-testid="ui-guide-highlight"
					style={{
						top: rect.top - 4,
						left: rect.left - 4,
						width: rect.width + 8,
						height: rect.height + 8,
					}}
				/>
			) : null}
			{popover || missing ? (
				<div
					className="ui-guide-popover"
					data-testid="ui-guide-popover"
					style={
						popover
							? { top: popover.top, left: popover.left }
							: { top: 72, left: "50%", transform: "translateX(-50%)" }
					}
				>
					<div className="ui-guide-instruction">{step.instruction}</div>
					{missing ? (
						<p className="form-error">
							目标组件还没出现或已离开页面（选择器：{step.selector}）。
						</p>
					) : null}
					{timedOut ? (
						<p className="form-error">等待超时，可以重试、跳过或退出引导。</p>
					) : null}
					<div className="ui-guide-actions">
						<span className="muted">
							{WAIT_LABEL[step.wait_for ?? "click"] ?? WAIT_LABEL.click}
						</span>
						{step.wait_for === "manual" ? (
							<button
								type="button"
								className="primary small"
								data-testid="ui-guide-advance"
								onClick={onAdvance}
							>
								{isLast ? "完成引导" : "下一步"}
							</button>
						) : (
							<button
								type="button"
								className="ghost small"
								data-testid="ui-guide-advance"
								onClick={onAdvance}
							>
								{isLast ? "完成引导" : "跳过此步"}
							</button>
						)}
					</div>
				</div>
			) : null}
			<span data-guide-step={stepIndex} hidden />
		</>
	);
}

/** Agent 引导脚本的前端执行器：高亮组件、显示引导文字并等待用户操作。 */
export function UiGuideOverlay() {
	const [guide, setGuide] = useState<UiGuide | null>(null);
	const [stepIndex, setStepIndex] = useState(0);
	const [rect, setRect] = useState<Rect | null>(null);
	const [missing, setMissing] = useState(false);
	const [timedOut, setTimedOut] = useState(false);

	const step = guide?.steps[stepIndex] ?? null;
	const isLast = Boolean(guide && stepIndex >= guide.steps.length - 1);

	const finish = useCallback(() => {
		setGuide(null);
		setStepIndex(0);
		setRect(null);
		setMissing(false);
		setTimedOut(false);
	}, []);

	const advance = useCallback(() => {
		if (!guide) return;
		setTimedOut(false);
		setMissing(false);
		if (stepIndex >= guide.steps.length - 1) {
			finish();
			return;
		}
		setStepIndex((current) => current + 1);
	}, [finish, guide, stepIndex]);

	useEffect(() => {
		const onGuide = (event: Event) => {
			const detail = (event as CustomEvent<UiGuide>).detail;
			if (
				!detail ||
				!Array.isArray(detail.steps) ||
				detail.steps.length === 0
			) {
				return;
			}
			setGuide(detail);
			setStepIndex(0);
			setRect(null);
			setMissing(false);
			setTimedOut(false);
		};
		window.addEventListener(UI_GUIDE_EVENT, onGuide);
		return () => window.removeEventListener(UI_GUIDE_EVENT, onGuide);
	}, []);

	useEffect(() => {
		if (!guide) return;
		const onKey = (event: KeyboardEvent) => {
			if (event.key === "Escape") finish();
		};
		window.addEventListener("keydown", onKey);
		return () => window.removeEventListener("keydown", onKey);
	}, [finish, guide]);

	useEffect(() => {
		if (!guide || !step) return;
		return bindGuideStep(step, advance, setMissing, setRect, setTimedOut);
	}, [advance, guide, step]);

	const popover = useMemo(() => {
		if (!rect || !step) return null;
		return popoverPosition(rect, step.placement);
	}, [rect, step]);

	if (!guide || !step) return null;

	return (
		<div
			className="ui-guide-root"
			data-testid="ui-guide-overlay"
			role="dialog"
			aria-modal="false"
			aria-label={`界面引导：${guide.title}`}
		>
			<div className="ui-guide-header">
				<div>
					<strong>{guide.title}</strong>
					{guide.intro ? <span className="muted">{guide.intro}</span> : null}
				</div>
				<span className="badge active">
					步骤 {stepIndex + 1}/{guide.steps.length}
				</span>
				<button
					type="button"
					className="ghost small"
					data-testid="ui-guide-exit"
					onClick={finish}
				>
					退出引导
				</button>
			</div>
			<GuidePopover
				step={step}
				stepIndex={stepIndex}
				isLast={isLast}
				rect={rect}
				missing={missing}
				timedOut={timedOut}
				popover={popover}
				onAdvance={advance}
			/>
		</div>
	);
}
