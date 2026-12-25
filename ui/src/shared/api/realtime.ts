import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";

type WireEvent = {
	type?: string;
	topic?: string;
	epoch?: string;
	seq?: number;
	project_id?: string;
	data?: Record<string, unknown>;
};

export type RealtimeStatus = "connecting" | "live" | "offline";

export const AGENT_PROGRESS_EVENT = "sdw:agent-progress";
export const UI_GUIDE_EVENT = "sdw:ui-guide";

export type UiGuideWaitFor =
	| "click"
	| "input"
	| "change"
	| "dblclick"
	| "hover"
	| "manual";

export type UiGuidePlacement = "auto" | "top" | "bottom" | "left" | "right";

export type UiGuideStep = {
	index?: number;
	selector: string;
	instruction: string;
	wait_for?: UiGuideWaitFor;
	placement?: UiGuidePlacement;
	timeout_ms?: number;
};

export type UiGuide = {
	id: string;
	title: string;
	intro?: string;
	steps: UiGuideStep[];
};

export type AgentProgressEvent = {
	kind: "agent_progress";
	session_id: string;
	phase:
		| "started"
		| "thinking"
		| "tool_started"
		| "tool_finished"
		| "completed"
		| "failed";
	step?: number;
	round?: number;
	tool?: string;
	arguments?: unknown;
	ok?: boolean;
	rejected?: boolean;
	elapsed_ms?: number;
	error?: string;
};

/** 全应用只开一条 SSE；收到 invalidate 后按 topic 让 Query 重拉。 */
function invalidateForTopic(
	queryClient: ReturnType<typeof useQueryClient>,
	topic: string,
) {
	void queryClient.invalidateQueries({ queryKey: [topic] });
	if (topic === "assets" || topic === "review") {
		void queryClient.invalidateQueries({ queryKey: ["review-assets"] });
		void queryClient.invalidateQueries({ queryKey: ["review-summary"] });
		void queryClient.invalidateQueries({ queryKey: ["asset-labels"] });
	}
	if (topic === "jobs") {
		void queryClient.invalidateQueries({ queryKey: ["jobs-summary"] });
	}
	if (topic === "projects") {
		void queryClient.invalidateQueries({ queryKey: ["project"] });
	}
	if (topic === "agent") {
		void queryClient.invalidateQueries({ queryKey: ["agent-sessions"] });
		void queryClient.invalidateQueries({ queryKey: ["agent-session"] });
		void queryClient.invalidateQueries({ queryKey: ["cost-pending"] });
		void queryClient.invalidateQueries({ queryKey: ["agent-user-asks"] });
	}
}

type EventContext = {
	queryClient: ReturnType<typeof useQueryClient>;
	firstHello: { current: boolean };
	setStatus: (status: RealtimeStatus) => void;
};

function dispatchUiGuide(data: Record<string, unknown>): void {
	if (typeof window === "undefined") return;
	window.dispatchEvent(
		new CustomEvent<UiGuide>(UI_GUIDE_EVENT, {
			detail: data.guide as UiGuide,
		}),
	);
}

function dispatchAgentProgress(
	ctx: EventContext,
	data: Record<string, unknown>,
): void {
	const progress = data as AgentProgressEvent;
	if (typeof window !== "undefined") {
		window.dispatchEvent(
			new CustomEvent<AgentProgressEvent>(AGENT_PROGRESS_EVENT, {
				detail: progress,
			}),
		);
	}
	if (progress.phase !== "completed" && progress.phase !== "failed") return;
	void ctx.queryClient.invalidateQueries({
		queryKey: ["agent-session", progress.session_id],
	});
	void ctx.queryClient.invalidateQueries({ queryKey: ["agent-sessions"] });
}

function handleInvalidateEvent(ctx: EventContext, event: WireEvent): void {
	if (!event.topic) return;
	const data = event.data;
	if (event.topic === "agent" && data?.kind === "ui_guide" && data.guide) {
		dispatchUiGuide(data);
		return;
	}
	if (
		event.topic === "agent" &&
		data?.kind === "agent_progress" &&
		typeof data.session_id === "string"
	) {
		dispatchAgentProgress(ctx, data);
		return;
	}
	if (event.topic === "agent" && data?.kind === "agent_user_ask") {
		void ctx.queryClient.invalidateQueries({ queryKey: ["agent-user-asks"] });
		return;
	}
	invalidateForTopic(ctx.queryClient, event.topic);
}

function handleEvent(raw: MessageEvent<string>, ctx: EventContext) {
	let event: WireEvent;
	try {
		event = JSON.parse(raw.data) as WireEvent;
	} catch {
		return;
	}
	if (event.type === "hello") {
		ctx.setStatus("live");
		if (ctx.firstHello.current) ctx.firstHello.current = false;
		else void ctx.queryClient.invalidateQueries();
		return;
	}
	if (event.type === "resync") {
		void ctx.queryClient.invalidateQueries();
		return;
	}
	if (event.type === "invalidate") handleInvalidateEvent(ctx, event);
}
/** 全应用只开一条 SSE；收到 invalidate 后按 topic 让 Query 重拉。 */
export function useRealtime(): RealtimeStatus {
	const queryClient = useQueryClient();
	const [status, setStatus] = useState<RealtimeStatus>("connecting");
	const firstHello = useRef(true);

	useEffect(() => {
		const es = new EventSource("/api/v1/events");
		es.onopen = () => setStatus("live");
		es.onerror = () => setStatus("offline");
		es.onmessage = (raw) =>
			handleEvent(raw, { queryClient, firstHello, setStatus });
		return () => es.close();
	}, [queryClient]);

	return status;
}
