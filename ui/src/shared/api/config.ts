import { api, type Data, type List, queryString } from "./client";
import type {
	ConfigItem,
	ConfigScope,
	ConfigVersion,
	LocalModelInstall,
	LocalModelsResponse,
	ProviderCatalogResponse,
	ProviderStatusResponse,
	ResolvedConfig,
} from "./types";

function scopeQuery(scope: ConfigScope, projectId: string | null) {
	return queryString({
		scope,
		project_id: scope === "project" ? (projectId ?? undefined) : undefined,
	});
}

export const configApi = {
	providerStatus: () =>
		api.get<Data<ProviderStatusResponse>>("/api/v1/providers/status"),
	providerCatalog: () =>
		api.get<Data<ProviderCatalogResponse>>("/api/v1/providers/catalog"),
	localModels: () => api.get<Data<LocalModelsResponse>>("/api/v1/models"),
	installModel: (id: string) =>
		api.post<Data<LocalModelInstall>>("/api/v1/models/install", { id }),
	list: (kind: string, scope: ConfigScope, projectId: string | null) =>
		api.get<List<ConfigItem>>(
			`/api/v1/config/${encodeURIComponent(kind)}${scopeQuery(scope, projectId)}`,
		),
	get: (
		kind: string,
		name: string,
		scope: ConfigScope,
		projectId: string | null,
	) =>
		api.get<Data<ConfigItem>>(
			`/api/v1/config/${encodeURIComponent(kind)}/${encodeURIComponent(name)}${scopeQuery(scope, projectId)}`,
		),
	set: (
		kind: string,
		name: string,
		scope: ConfigScope,
		projectId: string | null,
		value: unknown,
	) =>
		api.put<Data<ConfigItem>>(
			`/api/v1/config/${encodeURIComponent(kind)}/${encodeURIComponent(name)}${scopeQuery(scope, projectId)}`,
			{ value },
		),
	remove: (
		kind: string,
		name: string,
		scope: ConfigScope,
		projectId: string | null,
	) =>
		api.delete(
			`/api/v1/config/${encodeURIComponent(kind)}/${encodeURIComponent(name)}${scopeQuery(scope, projectId)}`,
		),
	resolve: (kind: string, name: string, projectId: string | null) =>
		api.get<Data<ResolvedConfig>>(
			`/api/v1/config/${encodeURIComponent(kind)}/${encodeURIComponent(name)}/resolve${queryString(
				{
					scope: "global",
					project_id: projectId ?? undefined,
				},
			)}`,
		),
	versions: (
		kind: string,
		name: string,
		scope: ConfigScope,
		projectId: string | null,
	) =>
		api.get<List<ConfigVersion>>(
			`/api/v1/config/${encodeURIComponent(kind)}/${encodeURIComponent(name)}/versions${scopeQuery(scope, projectId)}`,
		),
};
