import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";

import { systemApi } from "../../shared/api/system";
import type {
	Diagnostics,
	DiagnosticsLogEntry,
	LogUploadSettings,
} from "../../shared/api/types";
import { formatBytes } from "../../shared/format";

type UploadState = {
	uploading: boolean;
	uploaded: { id: string; bytes: number } | null;
	error: string | null;
};

function DiagnosticsActions({
	data,
	fetching,
	copied,
	onRefresh,
	onCopy,
}: {
	data: Diagnostics;
	fetching: boolean;
	copied: boolean;
	onRefresh: () => void;
	onCopy: () => void;
}) {
	return (
		<div className="config-actions">
			<button
				type="button"
				className="ghost"
				onClick={onRefresh}
				disabled={fetching}
			>
				{fetching ? "刷新中…" : "刷新"}
			</button>
			<button type="button" className="ghost" onClick={onCopy}>
				{copied ? "已复制" : "复制诊断信息"}
			</button>
			<span className="muted">运行 {formatDuration(data.uptime_ms)}</span>
		</div>
	);
}

function DiagnosticsInfoList({ data }: { data: Diagnostics }) {
	return (
		<ul className="diagnostics-list">
			<li>
				<span className="badge active">数据</span>
				<span className="version-value">{data.home}</span>
				<span className="muted">DB {formatBytes(data.db_size_bytes)}</span>
			</li>
			<li>
				<span className="badge">日志</span>
				<span className="version-value">{data.log_path}</span>
				<span className="muted">{formatBytes(data.log_size_bytes)}</span>
			</li>
			<li>
				<span className="badge">计数</span>
				<span className="version-value">
					工程 {data.counts.projects} · 素材 {data.counts.assets} · 标签{" "}
					{data.counts.active_labels} · 事件 {data.counts.events}
				</span>
				<span className="muted">
					作业 queued {data.counts.jobs_queued} / running{" "}
					{data.counts.jobs_running} / succeeded {data.counts.jobs_succeeded} /
					failed {data.counts.jobs_failed}
				</span>
			</li>
			<li>
				<span className="badge">配置</span>
				<span className="version-value">
					token {data.token_configured ? "已配置" : "未配置"} · HTTPS{" "}
					{data.tls_enabled ? "已开启" : "关闭"} · 更新{" "}
					{data.update_configured ? "已配置" : "未配置"}
				</span>
			</li>
		</ul>
	);
}

const LOG_LEVELS = [
	{ value: "all", label: "全部" },
	{ value: "error", label: "错误" },
	{ value: "warn", label: "警告" },
	{ value: "info", label: "信息" },
	{ value: "debug", label: "调试" },
] as const;

function logTime(entry: DiagnosticsLogEntry): string {
	if (entry.ts == null) return "—";
	return new Date(entry.ts).toLocaleString();
}

function DiagnosticsLogsCard() {
	const [level, setLevel] =
		useState<(typeof LOG_LEVELS)[number]["value"]>("all");
	const logs = useQuery({
		queryKey: ["diagnostics", "logs", level],
		queryFn: () => systemApi.diagnosticsLogs(level, 200),
		refetchOnWindowFocus: false,
	});
	const data = logs.data?.data;
	const counts = data?.counts;
	const refreshLogs = logs.refetch;
	const countFor = (value: (typeof LOG_LEVELS)[number]["value"]) => {
		if (!counts) return "";
		if (value === "all") {
			return String(
				counts.error + counts.warn + counts.info + counts.debug + counts.other,
			);
		}
		return String(counts[value] ?? 0);
	};

	return (
		<div className="diagnostics-logs-card" data-testid="diagnostics-logs-card">
			<div className="section-title">
				运行日志
				<span>
					{data
						? `${data.returned} / ${data.total}${data.truncated ? "（已截断）" : ""}`
						: "…"}
				</span>
			</div>
			<div className="diagnostics-log-toolbar">
				<div className="segmented" role="tablist" aria-label="日志级别">
					{LOG_LEVELS.map((item) => (
						<button
							type="button"
							key={item.value}
							role="tab"
							aria-selected={level === item.value}
							className={level === item.value ? "on" : ""}
							onClick={() => setLevel(item.value)}
						>
							{item.label}
							{counts ? <span>{countFor(item.value)}</span> : null}
						</button>
					))}
				</div>
				<button
					type="button"
					className="ghost small"
					onClick={() => void refreshLogs()}
					disabled={logs.isFetching}
				>
					{logs.isFetching ? "刷新中…" : "刷新日志"}
				</button>
			</div>
			{data?.path ? (
				<p className="muted diagnostics-log-path">{data.path}</p>
			) : null}
			{logs.isLoading ? <p className="muted">加载日志…</p> : null}
			{logs.isError ? (
				<p className="form-error">
					{logs.error instanceof Error ? logs.error.message : "日志加载失败"}
				</p>
			) : null}
			{data && data.entries.length === 0 ? (
				<p className="muted">当前级别没有日志。</p>
			) : null}
			{data && data.entries.length > 0 ? (
				<ul className="diagnostics-log-list">
					{data.entries.map((entry) => (
						<li
							key={`${entry.ts ?? "none"}-${entry.event}-${entry.level}-${entry.line}`}
							className={`diagnostics-log-row ${entry.level}`}
						>
							<div className="diagnostics-log-head">
								<span className={`state ${entry.level}`}>{entry.level}</span>
								<strong>{entry.event}</strong>
								<span className="muted">{logTime(entry)}</span>
							</div>
							<pre className="diagnostics-log-line">{entry.line}</pre>
						</li>
					))}
				</ul>
			) : null}
		</div>
	);
}

function DiagnosticsChecks({ data }: { data: Diagnostics }) {
	return (
		<ul className="diagnostics-checks">
			{data.checks.map((check) => (
				<li key={check.name}>
					<span className={`badge ${check.ok ? "active" : "rejected"}`}>
						{check.ok ? "OK" : "FAIL"}
					</span>
					<span className="version-value">{check.name}</span>
					<span className="muted">{check.detail}</span>
				</li>
			))}
		</ul>
	);
}

function LogUploadResult({ state }: { state: UploadState }) {
	if (state.uploaded) {
		return (
			<p className="muted">
				已上传 {state.uploaded.id}（{formatBytes(state.uploaded.bytes)}）
			</p>
		);
	}
	if (!state.error) return null;
	return <p className="form-error">上传失败：{state.error}</p>;
}

function errorText(error: unknown): string {
	return error instanceof Error ? error.message : error ? "未知错误" : "";
}

function settingsSourceLabel(settings: LogUploadSettings): string {
	switch (settings.source) {
		case "env":
			return "环境变量 / 安装包 .env（只读）";
		case "package":
			return "安装包 config/log_upload.json（只读）";
		case "file":
			return "本机设置";
		default:
			return settings.url ? "待补全（可编辑）" : "未配置";
	}
}

function LogUploadSettingsForm({ settings }: { settings: LogUploadSettings }) {
	const queryClient = useQueryClient();
	const [url, setUrl] = useState(settings.url);
	const [token, setToken] = useState("");

	useEffect(() => {
		setUrl(settings.url);
		setToken("");
	}, [settings]);

	const save = useMutation({
		mutationFn: () => systemApi.updateLogUploadSettings({ url, token }),
		onSuccess: (result) => {
			queryClient.setQueryData(["log-upload-settings"], result);
			setToken("");
			queryClient.invalidateQueries({ queryKey: ["diagnostics"] });
		},
	});
	const clear = useMutation({
		mutationFn: () => systemApi.clearLogUploadSettings(),
		onSuccess: (result) => {
			queryClient.setQueryData(["log-upload-settings"], result);
			setToken("");
			queryClient.invalidateQueries({ queryKey: ["diagnostics"] });
		},
	});
	const error = errorText(save.error ?? clear.error);
	const readonly = !settings.editable;

	return (
		<div className="log-upload-settings">
			<div className="section-title">
				日志上传设置
				<span>{settingsSourceLabel(settings)}</span>
			</div>
			<p className="muted">
				{readonly
					? "当前配置由环境变量或安装包提供，界面只能查看；修改 .env 后重启服务，或重新打包。"
					: "地址只支持 http/https；Token 只写入本机数据目录，接口只返回打码前缀。"}
			</p>
			<label>
				上传地址
				<input
					aria-label="日志上传地址"
					data-testid="log-upload-url"
					placeholder="https://logs.example.com/upload"
					value={url}
					onChange={(event) => setUrl(event.target.value)}
					disabled={readonly || save.isPending || clear.isPending}
				/>
			</label>
			<label>
				Token
				<input
					type="password"
					aria-label="日志上传 Token"
					data-testid="log-upload-token"
					autoComplete="off"
					placeholder={
						settings.token_set
							? `已保存（${settings.token_hint}），留空保持不变`
							: "粘贴日志上传 Token"
					}
					value={token}
					onChange={(event) => setToken(event.target.value)}
					disabled={readonly || save.isPending || clear.isPending}
				/>
			</label>
			<div className="config-actions">
				<button
					type="button"
					onClick={() => save.mutate()}
					disabled={readonly || save.isPending || !url.trim()}
				>
					{save.isPending ? "保存中…" : "保存日志上传设置"}
				</button>
				{settings.source === "file" ? (
					<button
						type="button"
						className="ghost"
						onClick={() => clear.mutate()}
						disabled={clear.isPending}
					>
						{clear.isPending ? "清除中…" : "清除本机设置"}
					</button>
				) : null}
				{settings.token_set ? (
					<span className="muted">Token {settings.token_hint}</span>
				) : null}
			</div>
			{error ? <p className="form-error">设置失败：{error}</p> : null}
		</div>
	);
}

function LogUploadPanel({
	settings,
	note,
	setNote,
	state,
	onUpload,
}: {
	settings: LogUploadSettings;
	note: string;
	setNote: (value: string) => void;
	state: UploadState;
	onUpload: () => void;
}) {
	if (!settings.configured) {
		return (
			<div className="log-upload">
				<div className="section-title">
					上传日志
					<span>未配置</span>
				</div>
				<p className="muted">
					{settings.source === "env"
						? "环境变量已显式关闭日志上传；移除空值或重新配置后即可上传。"
						: settings.url
							? "已检测到上传地址，请补充 Token 并保存后即可上传本机日志。"
							: "填写并保存上面的上传地址与 Token 后，即可上传本机日志。"}
				</p>
			</div>
		);
	}
	return (
		<div className="log-upload">
			<div className="section-title">
				上传日志
				<span>已配置</span>
			</div>
			<p className="muted">
				把本机 <code>sdwd.log</code> 尾部 +
				诊断快照传到日志收集服务，只用于排障；会包含工程路径等本机信息。
			</p>
			<div className="log-upload-row">
				<input
					aria-label="日志备注"
					placeholder="备注，例如：更新检查失败 / 时间轴打不开"
					value={note}
					onChange={(event) => setNote(event.target.value)}
					maxLength={2000}
				/>
				<button type="button" onClick={onUpload} disabled={state.uploading}>
					{state.uploading ? "上传中…" : "上传日志"}
				</button>
			</div>
			<LogUploadResult state={state} />
		</div>
	);
}

export function DiagnosticsPanel() {
	const queryClient = useQueryClient();
	const report = useQuery({
		queryKey: ["diagnostics"],
		queryFn: () => systemApi.diagnostics(),
		refetchOnWindowFocus: false,
	});
	const settingsQuery = useQuery({
		queryKey: ["log-upload-settings"],
		queryFn: () => systemApi.logUploadSettings(),
		refetchOnWindowFocus: false,
	});
	const [copied, setCopied] = useState(false);
	const [note, setNote] = useState("");
	const data = report.data?.data;
	const refreshDiagnostics = report.refetch;
	const settings = settingsQuery.data?.data;
	const upload = useMutation({
		mutationFn: () => systemApi.uploadLogs(note.trim()),
		onSuccess: () => {
			setNote("");
			queryClient.invalidateQueries({ queryKey: ["diagnostics"] });
		},
	});

	const copy = async () => {
		if (!data) return;
		try {
			await navigator.clipboard.writeText(JSON.stringify(data, null, 2));
			setCopied(true);
			window.setTimeout(() => setCopied(false), 1500);
		} catch {
			setCopied(false);
		}
	};

	const uploadState: UploadState = {
		uploading: upload.isPending,
		uploaded: upload.data?.data ?? null,
		error: errorText(upload.error) || null,
	};

	return (
		<section className="panel diagnostics-panel">
			<div className="section-title">
				诊断
				<span>{data ? `${data.platform} · v${data.version}` : "…"}</span>
			</div>
			{report.isLoading ? <p className="muted">加载诊断信息…</p> : null}
			{report.isError ? <p className="form-error">诊断信息加载失败</p> : null}
			{data ? (
				<>
					<DiagnosticsActions
						data={data}
						fetching={report.isFetching}
						copied={copied}
						onRefresh={() => void refreshDiagnostics()}
						onCopy={copy}
					/>
					<DiagnosticsInfoList data={data} />
					<DiagnosticsChecks data={data} />
					{settingsQuery.isLoading ? (
						<p className="muted">加载日志上传设置…</p>
					) : null}
					{settingsQuery.isError ? (
						<p className="form-error">日志上传设置加载失败</p>
					) : null}
					{settings ? (
						<>
							<LogUploadSettingsForm settings={settings} />
							<LogUploadPanel
								settings={settings}
								note={note}
								setNote={setNote}
								state={uploadState}
								onUpload={() => upload.mutate()}
							/>
						</>
					) : null}
					<DiagnosticsLogsCard />
				</>
			) : null}
		</section>
	);
}

function formatDuration(ms: number): string {
	const seconds = Math.floor(ms / 1000);
	if (seconds < 60) return `${seconds}s`;
	const minutes = Math.floor(seconds / 60);
	if (minutes < 60) return `${minutes}m${seconds % 60}s`;
	const hours = Math.floor(minutes / 60);
	return `${hours}h${minutes % 60}m`;
}
