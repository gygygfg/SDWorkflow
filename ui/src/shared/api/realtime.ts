import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";

type WireEvent = {
	type?: string;
	topic?: string;
	epoch?: string;
	seq?: number;
};

export type RealtimeStatus = "connecting" | "live" | "offline";

/** 全应用只开一条 SSE；收到 invalidate 后按 topic 让 Query 重拉。 */
function invalidateForTopic(
	queryClient: ReturnType<typeof useQueryClient>,
	topic: string,
) {
	void queryClient.invalidateQueries({ queryKey: [topic] });
	if (topic === "projects") {
		void queryClient.invalidateQueries({ queryKey: ["project"] });
	}
	if (topic === "agent") {
		void queryClient.invalidateQueries({ queryKey: ["agent-sessions"] });
		void queryClient.invalidateQueries({ queryKey: ["agent-session"] });
		void queryClient.invalidateQueries({ queryKey: ["cost-pending"] });
	}
}

function handleEvent(
	raw: MessageEvent<string>,
	ctx: {
		queryClient: ReturnType<typeof useQueryClient>;
		firstHello: { current: boolean };
		setStatus: (status: RealtimeStatus) => void;
	},
) {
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
	if (event.type === "invalidate" && event.topic) {
		invalidateForTopic(ctx.queryClient, event.topic);
	}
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
