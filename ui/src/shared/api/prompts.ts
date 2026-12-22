import { api, type Data } from "./client";
import type { CompilePromptRequest, PromptPlan, PromptRefine } from "./types";

export const promptsApi = {
	compile: (request: CompilePromptRequest) =>
		api.post<Data<PromptPlan>>("/api/v1/prompts/compile", request),
	refine: (request: CompilePromptRequest, rounds = 2) =>
		api.post<Data<PromptRefine>>("/api/v1/prompts/refine", {
			request,
			rounds,
		}),
};
