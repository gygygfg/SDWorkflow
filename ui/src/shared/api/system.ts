import { api, type Data, queryString } from "./client";
import type {
	Diagnostics,
	DiagnosticsLogs,
	Health,
	LogUploadResponse,
	LogUploadSettings,
	SyncSnapshot,
	UpdateLogUploadSettingsRequest,
} from "./types";

export const systemApi = {
	health: () => api.get<Data<Health>>("/api/v1/health"),
	diagnostics: () => api.get<Data<Diagnostics>>("/api/v1/diagnostics"),
	diagnosticsLogs: (level = "all", limit = 200) =>
		api.get<Data<DiagnosticsLogs>>(
			`/api/v1/diagnostics/logs${queryString({ level, limit })}`,
		),
	syncSnapshot: () => api.get<Data<SyncSnapshot>>("/api/v1/sync/snapshot"),
	uploadLogs: (note: string) =>
		api.post<Data<LogUploadResponse>>("/api/v1/logs/upload", { note }),
	logUploadSettings: () =>
		api.get<Data<LogUploadSettings>>("/api/v1/diagnostics/log-upload"),
	updateLogUploadSettings: (input: UpdateLogUploadSettingsRequest) =>
		api.put<Data<LogUploadSettings>>("/api/v1/diagnostics/log-upload", input),
	clearLogUploadSettings: () =>
		api.delete<Data<LogUploadSettings>>("/api/v1/diagnostics/log-upload"),
};

export function listQuery(limit = 50, cursor?: string) {
	return queryString({ limit, cursor });
}
