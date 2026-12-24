import { api, type Data, type List, queryString } from "./client";
import type {
	AgentChatResponse,
	AgentExecuteResponse,
	AgentMessage,
	AgentSession,
	AgentSessionDetail,
	AgentTool,
	AgentUserAsk,
	AgentUserAskAnswerResponse,
	BillReconcile,
	BudgetStatus,
	CostAsk,
	CostBill,
	CostDecision,
	CostDecisionResponse,
	ToolAsk,
	ToolDecision,
	ToolDecisionResponse,
	UsageSummary,
} from "./types";

export const agentApi = {
	sessions: (projectId: string, limit = 50) =>
		api.get<List<AgentSession>>(
			`/api/v1/agent/sessions${queryString({ project_id: projectId, limit })}`,
		),
	createSession: (body: { project_id: string; title?: string }) =>
		api.post<Data<AgentSession>>("/api/v1/agent/sessions", body),
	updateSession: (id: string, body: { title?: string }) =>
		api.patch<Data<AgentSession>>(
			`/api/v1/agent/sessions/${encodeURIComponent(id)}`,
			body,
		),
	deleteSession: (id: string) =>
		api.delete<void>(`/api/v1/agent/sessions/${encodeURIComponent(id)}`),
	session: (id: string) =>
		api.get<Data<AgentSessionDetail>>(
			`/api/v1/agent/sessions/${encodeURIComponent(id)}`,
		),
	messages: (id: string, limit = 200) =>
		api.get<List<AgentMessage>>(
			`/api/v1/agent/sessions/${encodeURIComponent(id)}/messages${queryString({ limit })}`,
		),
	chat: (id: string, content: string) =>
		api.post<Data<AgentChatResponse>>(
			`/api/v1/agent/sessions/${encodeURIComponent(id)}/messages`,
			{ content },
		),
	execute: (id: string, language: string, code: string) =>
		api.post<Data<AgentExecuteResponse>>(
			`/api/v1/agent/sessions/${encodeURIComponent(id)}/execute`,
			{ language, code },
		),
	tools: () => api.get<List<AgentTool>>("/api/v1/agent/tools"),
	costPending: () => api.get<List<CostAsk>>("/api/v1/cost/pending"),
	costBudget: () => api.get<Data<BudgetStatus>>("/api/v1/cost/budget"),
	costUsage: (days = 30) =>
		api.get<Data<UsageSummary>>(`/api/v1/cost/usage?days=${days}`),
	toolApprovals: () =>
		api.get<List<ToolAsk>>("/api/v1/agent/tool-approvals/pending"),
	decideTool: (id: string, decision: ToolDecision) =>
		api.post<Data<ToolDecisionResponse>>(
			`/api/v1/agent/tool-approvals/${encodeURIComponent(id)}/decision`,
			{ decision },
		),
	userAsks: () =>
		api.get<List<AgentUserAsk>>("/api/v1/agent/user-asks/pending"),
	answerUserAsk: (
		id: string,
		body: { selected: string[]; cancelled?: boolean },
	) =>
		api.post<Data<AgentUserAskAnswerResponse>>(
			`/api/v1/agent/user-asks/${encodeURIComponent(id)}/answer`,
			body,
		),
	bills: (limit = 50) =>
		api.get<List<CostBill>>(`/api/v1/cost/bills?limit=${limit}`),
	createBill: (body: {
		provider: string;
		model?: string | null;
		currency: string;
		period_start: number;
		period_end: number;
		total: number;
		note?: string | null;
	}) => api.post<Data<CostBill>>("/api/v1/cost/bills", body),
	deleteBill: (id: string) =>
		api.delete<void>(`/api/v1/cost/bills/${encodeURIComponent(id)}`),
	reconcileBills: (days = 30, currency = "CNY") =>
		api.get<Data<BillReconcile>>(
			`/api/v1/cost/bills/reconcile?days=${days}&currency=${encodeURIComponent(currency)}`,
		),
	decideCost: (id: string, decision: CostDecision) =>
		api.post<Data<CostDecisionResponse>>(
			`/api/v1/cost/${encodeURIComponent(id)}/decision`,
			{ decision },
		),
};
