import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { systemApi } from "../../shared/api/system";
import type { UpdateStatus } from "../../shared/api/types";
import { updateApi } from "../../shared/api/update";

function errorText(error: unknown): string | null {
	if (error instanceof Error) return error.message;
	return null;
}

type AndroidUpdateBridge = {
	downloadMobileUpdate?: (url: string) => void;
};

function androidUpdateBridge(): AndroidUpdateBridge | undefined {
	return (
		window as Window & { SDWorkflowAndroid?: AndroidUpdateBridge }
	).SDWorkflowAndroid;
}

function isMobileClient(): boolean {
	if (androidUpdateBridge()?.downloadMobileUpdate) return true;
	return typeof navigator !== "undefined" && /Android/i.test(navigator.userAgent);
}

function UpdateBanner({
	data,
	loading,
	error,
}: {
	data?: UpdateStatus;
	loading: boolean;
	error: string | null;
}) {
	if (!data) {
		if (loading) return <p className="muted">加载更新状态…</p>;
		if (error) return null;
		return <p className="muted">没有可用的更新状态</p>;
	}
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
	applyingTarget,
	retryingStatus,
	statusFailed,
	mobileClient,
	onCheck,
	onRetryStatus,
	onApplyDesktop,
	onApplyMobile,
}: {
	data?: UpdateStatus;
	pending: boolean;
	checking: boolean;
	applyingTarget: "desktop" | "mobile" | null;
	retryingStatus: boolean;
	statusFailed: boolean;
	mobileClient: boolean;
	onCheck: () => void;
	onRetryStatus: () => void;
	onApplyDesktop: () => void;
	onApplyMobile: () => void;
}) {
	const ready = Boolean(data?.configured);
	const latest =
		data?.configured && !data.available && data.checked_at_ms ? (
			<span className="muted">桌面端已经是最新版本</span>
		) : null;
	return (
		<div className="config-actions">
			{statusFailed ? (
				<button
					type="button"
					className="ghost"
					onClick={onRetryStatus}
					disabled={retryingStatus}
				>
					{retryingStatus ? "重试中…" : "重试加载"}
				</button>
			) : (
				<button
					type="button"
					className="ghost"
					onClick={onCheck}
					disabled={pending || !ready}
				>
					{checking ? "检查中…" : "检查更新"}
				</button>
			)}
			{data?.available ? (
				<button type="button" onClick={onApplyDesktop} disabled={pending}>
					{applyingTarget === "desktop"
						? "更新桌面端中…"
						: `更新桌面端 v${data.latest_version}`}
				</button>
			) : null}
			{mobileClient && data?.mobile ? (
				<button type="button" onClick={onApplyMobile} disabled={pending}>
					{applyingTarget === "mobile"
						? "准备移动端下载…"
						: `更新移动端 v${data.mobile.version}`}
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
	target,
}: {
	started: boolean;
	hasResult: boolean;
	signature?: string;
	target: "desktop" | "mobile" | null;
}) {
	if (target === "mobile" && hasResult) {
		return (
			<p className="muted">
				已通过桌面端校验移动端安装包，正在下载并请求系统安装；失败时改用浏览器。
			</p>
		);
	}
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
	const mobileClient = isMobileClient();
	const [applyTarget, setApplyTarget] = useState<"desktop" | "mobile" | null>(
		null,
	);
	const status = useQuery({
		queryKey: ["update-status"],
		queryFn: () => updateApi.status(),
		retry: false,
	});
	const check = useMutation({
		mutationFn: () => updateApi.check(),
		onSuccess: (result) => queryClient.setQueryData(["update-status"], result),
	});
	const apply = useMutation({
		mutationFn: (target: "desktop" | "mobile") => updateApi.apply(target),
		onMutate: (target) => setApplyTarget(target),
		onSettled: () => setApplyTarget(null),
	});
	const uploadLogs = useMutation({
		mutationFn: (note: string) => systemApi.uploadLogs(note),
	});

	const data = status.data?.data;
	const statusError = errorText(status.error);
	const error =
		data?.error ?? statusError ?? errorText(check.error) ?? errorText(apply.error);
	const pending = check.isPending || apply.isPending;
	const applyDesktop = () => apply.mutate("desktop");
	const applyMobile = () => {
		const url = data?.mobile?.url;
		if (!url) return;
		apply.mutate("mobile", {
			onSuccess: () => {
				const bridge = androidUpdateBridge();
				if (bridge?.downloadMobileUpdate) {
					bridge.downloadMobileUpdate(url);
					return;
				}
				const link = document.createElement("a");
				link.href = url;
				link.rel = "noopener";
				link.click();
			},
		});
	};

	return (
		<section className="panel update-panel">
			<div className="section-title">
				更新
				<span>{data ? `v${data.current_version}` : "…"}</span>
			</div>
			<UpdateBanner
				data={data}
				loading={status.isPending}
				error={statusError}
			/>
			<UpdateActions
				data={data}
				pending={pending}
				checking={check.isPending}
				applyingTarget={applyTarget}
				retryingStatus={status.isFetching}
				statusFailed={Boolean(statusError)}
				mobileClient={mobileClient}
				onCheck={() => check.mutate()}
				onRetryStatus={() => {
					void queryClient.invalidateQueries({ queryKey: ["update-status"] });
				}}
				onApplyDesktop={applyDesktop}
				onApplyMobile={applyMobile}
			/>
			{data?.available && data.notes ? (
				<p className="muted update-notes">{data.notes}</p>
			) : null}
			<UpdateApplyResult
				started={Boolean(apply.data?.data.started)}
				hasResult={Boolean(apply.data)}
				signature={apply.data?.data.signature}
				target={applyTarget ?? apply.variables ?? null}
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
