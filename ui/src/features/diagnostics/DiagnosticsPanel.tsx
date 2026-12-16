import { useMutation, useQuery } from "@tanstack/react-query";
import { useState } from "react";

import { systemApi } from "../../shared/api/system";
import type { Diagnostics } from "../../shared/api/types";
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
					token {data.token_configured ? "开" : "关"} · TLS{" "}
					{data.tls_enabled ? "开" : "关"} · 更新{" "}
					{data.update_configured ? "开" : "关"}
				</span>
			</li>
		</ul>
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

function LogUploadPanel({
	configured,
	note,
	setNote,
	state,
	onUpload,
}: {
	configured: boolean;
	note: string;
	setNote: (value: string) => void;
	state: UploadState;
	onUpload: () => void;
}) {
	if (!configured) {
		return (
			<div className="log-upload">
				<div className="section-title">
					上传日志
					<span>未配置</span>
				</div>
				<p className="muted">
					安装包未内置日志上传配置（<code>config/log_upload.json</code>）。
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
	const report = useQuery({
		queryKey: ["diagnostics"],
		queryFn: () => systemApi.diagnostics(),
		refetchOnWindowFocus: false,
	});
	const [copied, setCopied] = useState(false);
	const [note, setNote] = useState("");
	const data = report.data?.data;
	const upload = useMutation({
		mutationFn: () => systemApi.uploadLogs(note.trim()),
		onSuccess: () => setNote(""),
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
		error:
			upload.error instanceof Error
				? upload.error.message
				: upload.error
					? "未知错误"
					: null,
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
						onRefresh={() => report.refetch()}
						onCopy={copy}
					/>
					<DiagnosticsInfoList data={data} />
					<DiagnosticsChecks data={data} />
					<LogUploadPanel
						configured={data.log_upload_configured}
						note={note}
						setNote={setNote}
						state={uploadState}
						onUpload={() => upload.mutate()}
					/>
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
