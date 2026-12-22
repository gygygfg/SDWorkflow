import { api, type Data, type List, queryString } from "./client";
import type { BatchExport, Export, ExportCheck, JianYingExport } from "./types";

export const exportsApi = {
	list: (projectId: string) =>
		api.get<List<Export>>(
			`/api/v1/projects/${encodeURIComponent(projectId)}/exports`,
		),
	create: (projectId: string, branchId?: string) =>
		api.post<Data<Export>>(
			`/api/v1/projects/${encodeURIComponent(projectId)}/exports${queryString({
				branch_id: branchId,
			})}`,
			{},
		),
	exportJianying: (projectId: string, branchId?: string) =>
		api.post<Data<JianYingExport>>(
			`/api/v1/projects/${encodeURIComponent(projectId)}/exports/jianying${queryString(
				{
					branch_id: branchId,
				},
			)}`,
			{},
		),
	batch: (projectIds: string[]) =>
		api.post<Data<BatchExport>>("/api/v1/exports/batch", {
			project_ids: projectIds,
		}),
	check: (projectId: string, branchId?: string) =>
		api.get<Data<ExportCheck>>(
			`/api/v1/projects/${encodeURIComponent(projectId)}/export-check${queryString(
				{
					branch_id: branchId,
				},
			)}`,
		),
	fileUrl: (exportId: string) =>
		`/api/v1/exports/${encodeURIComponent(exportId)}/file`,
};
