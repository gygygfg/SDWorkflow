import { api, type Data } from './client';
import type { CompilePromptRequest, PromptPlan } from './types';

export const promptsApi = {
  compile: (request: CompilePromptRequest) =>
    api.post<Data<PromptPlan>>('/api/v1/prompts/compile', request),
};
