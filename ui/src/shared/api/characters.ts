import { api, type Data, type List } from './client';
import type { CharacterCard, CharacterInput } from './types';

export const charactersApi = {
  list: (projectId: string) =>
    api.get<List<CharacterCard>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/characters`,
    ),
  create: (projectId: string, input: CharacterInput) =>
    api.post<Data<CharacterCard>>(
      `/api/v1/projects/${encodeURIComponent(projectId)}/characters`,
      input,
    ),
  update: (id: string, input: CharacterInput) =>
    api.put<Data<CharacterCard>>(
      `/api/v1/characters/${encodeURIComponent(id)}`,
      input,
    ),
  remove: (id: string) =>
    api.delete<void>(`/api/v1/characters/${encodeURIComponent(id)}`),
};
