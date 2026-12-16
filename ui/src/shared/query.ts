import type { QueryClient } from "@tanstack/react-query";

export function invalidateProjectAssets(
	queryClient: QueryClient,
	projectId: string | null,
) {
	void queryClient.invalidateQueries({ queryKey: ["assets", projectId] });
	void queryClient.invalidateQueries({
		queryKey: ["branch-assets", projectId],
	});
	void queryClient.invalidateQueries({
		queryKey: ["review-summary", projectId],
	});
}

export function invalidateAgentSessions(queryClient: QueryClient) {
	void queryClient.invalidateQueries({ queryKey: ["agent-session"] });
	void queryClient.invalidateQueries({ queryKey: ["agent-sessions"] });
}

export function activePolling<T extends { state: string }>(intervalMs: number) {
	return (query: { state: { data?: { data?: T[] } } }) => {
		const rows = query.state.data?.data;
		return rows?.some(
			(row) => row.state === "queued" || row.state === "running",
		)
			? intervalMs
			: false;
	};
}
