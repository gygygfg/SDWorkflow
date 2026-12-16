import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { systemApi } from "../../shared/api/system";
import type { UpdateStatus } from "../../shared/api/types";
import { updateApi } from "../../shared/api/update";

function errorText(error: unknown): string | null {
	if (error instanceof Error) return error.message;
	return null;
}

function UpdateBanner({ data }: { data?: UpdateStatus }) {
	if (!data) return <p className="muted">加载更新状态…</p>;
	if (data.configured) return null;
	return (
		<p className="muted">
			更新源已关闭（SDW_UPDATE_URL 为空）；未设置时默认用内置更新源。
		</p>
	);
}

function UpdateActions({
	data,
	pending,
	checking,
	applying,
	onCheck,
	onApply,
}: {
	data?: UpdateStatus;
	pending: boolean;
	checking: boolean;
	applying: boolean;
	onCheck: () => void;
	onApply: () => void;
}) {
	const ready = Boolean(data?.configured);
	const latest =
		data?.configured && !data.available && data.checked_at_ms ? (
			<span className="muted">已经是最新版本</span>
		) : null;
	return (
		<div className="config-actions">
			<button
				type="button"
				className="ghost"
				onClick={onCheck}
				disabled={pending || !ready}
			>
				{checking ? "检查中…" : "检查更新"}
			</button>
			{data?.available ? (
				<button type="button" onClick={onApply} disabled={pending}>
					{applying ? "下载中…" : `下载并安装 v${data.latest_version}`}
				</button>
			) : null}
			{latest}
		</div>
	);
}

function UpdateApplyResult({
	started,
	hasResult,
	signature,
}: {
	started: boolean;
	hasResult: boolean;
	signature?: string;
}) {
	if (started) {
		return (
			<p className="muted">
				安装程序已启动，应用会自动退出并安装。
				{signature === "valid" ? "（安装包签名已校验）" : null}
				{signature === "unsigned" ? "（测试环境：安装包未签名）" : null}
			</p>
		);
	}
	if (hasResult) {
		return (
			<p className="muted">
				安装包已下载并校验；当前环境不会自动启动安装程序。
			</p>
		);
	}
	return null;
}

function UpdateErrorBlock({
	error,
	uploadPending,
	uploadedId,
	uploadError,
	onUpload,
}: {
	error: string;
	uploadPending: boolean;
	uploadedId?: string;
	uploadError?: unknown;
	onUpload: () => void;
}) {
	return (
		<div className="update-error">
			<p className="form-error">{error}</p>
			<div className="config-actions">
				<button
					type="button"
					className="ghost small"
					onClick={onUpload}
					disabled={uploadPending}
				>
					{uploadPending ? "上传中…" : "上传日志"}
				</button>
				{uploadedId ? <span className="muted">已上传 {uploadedId}</span> : null}
				{uploadError ? (
					<span className="form-error">
						上传失败：
						{errorText(uploadError) ?? "未知错误"}
					</span>
				) : null}
			</div>
		</div>
	);
}

export function UpdatePanel() {
	const queryClient = useQueryClient();
	const status = useQuery({
		queryKey: ["update-status"],
		queryFn: () => updateApi.status(),
	});
	const check = useMutation({
		mutationFn: () => updateApi.check(),
		onSuccess: (result) => queryClient.setQueryData(["update-status"], result),
	});
	const apply = useMutation({ mutationFn: () => updateApi.apply() });
	const uploadLogs = useMutation({
		mutationFn: (note: string) => systemApi.uploadLogs(note),
	});

	const data = status.data?.data;
	const error = data?.error ?? errorText(check.error) ?? errorText(apply.error);
	const pending = check.isPending || apply.isPending;

	return (
		<section className="panel update-panel">
			<div className="section-title">
				更新
				<span>{data ? `v${data.current_version}` : "…"}</span>
			</div>
			<UpdateBanner data={data} />
			<UpdateActions
				data={data}
				pending={pending}
				checking={check.isPending}
				applying={apply.isPending}
				onCheck={() => check.mutate()}
				onApply={() => apply.mutate()}
			/>
			{data?.available && data.notes ? (
				<p className="muted update-notes">{data.notes}</p>
			) : null}
			<UpdateApplyResult
				started={Boolean(apply.data?.data.started)}
				hasResult={Boolean(apply.data)}
				signature={apply.data?.data.signature}
			/>
			{error ? (
				<UpdateErrorBlock
					error={error}
					uploadPending={uploadLogs.isPending}
					uploadedId={uploadLogs.data?.data.id}
					uploadError={uploadLogs.error}
					onUpload={() => uploadLogs.mutate(`更新检查失败：${error}`)}
				/>
			) : null}
		</section>
	);
}
