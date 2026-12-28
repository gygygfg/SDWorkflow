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
	checking,
	applyingTargets,
	installingTargets,
	retryingStatus,
	statusFailed,
	mobileClient,
	onCheck,
	onRetryStatus,
	onApplyDesktop,
	onApplyMobile,
	onApplyAll,
}: {
	data?: UpdateStatus;
	checking: boolean;
	applyingTargets: ReadonlySet<"desktop" | "mobile">;
	installingTargets: ReadonlySet<"desktop" | "mobile">;
	retryingStatus: boolean;
	statusFailed: boolean;
	mobileClient: boolean;
	onCheck: () => void;
	onRetryStatus: () => void;
	onApplyDesktop: () => void;
	onApplyMobile: () => void;
	onApplyAll: () => void;
}) {
	const ready = Boolean(data?.configured);
	const latest =
		data?.configured && !data.available && data.checked_at_ms ? (
			<span className="muted">桌面端已经是最新版本</span>
		) : null;
	const desktopBusy =
		applyingTargets.has("desktop") || installingTargets.has("desktop");
	const mobileBusy =
		applyingTargets.has("mobile") || installingTargets.has("mobile");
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
					disabled={checking || !ready}
				>
					{checking ? "检查中…" : "检查更新"}
				</button>
			)}
			{data?.available ? (
				<button
					type="button"
					onClick={onApplyDesktop}
					disabled={desktopBusy}
				>
					{installingTargets.has("desktop")
						? "安装中…"
						: applyingTargets.has("desktop")
							? "下载中…"
							: `更新桌面端 v${data.latest_version}`}
				</button>
			) : null}
			{mobileClient && data?.mobile ? (
				<button
					type="button"
					onClick={onApplyMobile}
					disabled={mobileBusy}
				>
					{installingTargets.has("mobile")
						? "安装中…"
						: applyingTargets.has("mobile")
							? "下载中…"
							: `更新移动端 v${data.mobile.version}`}
				</button>
			) : null}
			{mobileClient && data?.available && data?.mobile ? (
				<button
					type="button"
					onClick={onApplyAll}
					disabled={desktopBusy && mobileBusy}
				>
					{installingTargets.has("desktop") &&
					installingTargets.has("mobile")
						? "安装中…"
						: desktopBusy && mobileBusy
							? "更新中…"
							: "一键更新所有"}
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
				已通过桌面端校验移动端安装包，正在安装；如系统要求请允许 SDWorkflow 安装应用。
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
	const [applyingTargets, setApplyingTargets] = useState<
		Set<"desktop" | "mobile">
	>(() => new Set());
	const [installingTargets, setInstallingTargets] = useState<
		Set<"desktop" | "mobile">
	>(() => new Set());
	const addApplying = (target: "desktop" | "mobile") =>
		setApplyingTargets((current) => new Set(current).add(target));
	const removeApplying = (target: "desktop" | "mobile") =>
		setApplyingTargets((current) => {
			const next = new Set(current);
			next.delete(target);
			return next;
		});
	const status = useQuery({
		queryKey: ["update-status"],
		queryFn: () => updateApi.status(),
		retry: false,
	});
	const check = useMutation({
		mutationFn: () => updateApi.check(),
		onSuccess: (result) => queryClient.setQueryData(["update-status"], result),
	});
	// 桌面端与移动端各用独立 mutation，互不阻塞、可同时下载。
	const desktopApply = useMutation({
		mutationFn: () => updateApi.apply("desktop"),
		onMutate: () => addApplying("desktop"),
		onSuccess: (result) => {
			removeApplying("desktop");
			if (Boolean(result.data?.started)) {
				setInstallingTargets((current) => new Set(current).add("desktop"));
			}
		},
		onError: () => removeApplying("desktop"),
	});
	const mobileApply = useMutation({
		mutationFn: async (url: string) => ({
			result: await updateApi.apply("mobile"),
			url,
		}),
		onMutate: () => addApplying("mobile"),
		onSuccess: ({ result, url }) => {
			removeApplying("mobile");
			setInstallingTargets((current) => new Set(current).add("mobile"));
			if (result.data === undefined) return;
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
		onError: () => removeApplying("mobile"),
	});
	const uploadLogs = useMutation({
		mutationFn: (note: string) => systemApi.uploadLogs(note),
	});

	const data = status.data?.data;
	const statusError = errorText(status.error);
	const error =
		data?.error ??
		statusError ??
		errorText(check.error) ??
		errorText(desktopApply.error) ??
		errorText(mobileApply.error);
	const applyDesktop = () => desktopApply.mutate();
	const applyMobile = () => {
		const url = data?.mobile?.url;
		if (!url) return;
		mobileApply.mutate(url);
	};
	const desktopBusy =
		applyingTargets.has("desktop") || installingTargets.has("desktop");
	const mobileBusy =
		applyingTargets.has("mobile") || installingTargets.has("mobile");
	const applyAll = () => {
		if (!desktopBusy && data?.available) applyDesktop();
		if (!mobileBusy && data?.mobile?.url) applyMobile();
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
				checking={check.isPending}
				applyingTargets={applyingTargets}
				installingTargets={installingTargets}
				retryingStatus={status.isFetching}
				statusFailed={Boolean(statusError)}
				mobileClient={mobileClient}
				onCheck={() => check.mutate()}
				onRetryStatus={() => {
					void queryClient.invalidateQueries({ queryKey: ["update-status"] });
				}}
				onApplyDesktop={applyDesktop}
				onApplyMobile={applyMobile}
				onApplyAll={applyAll}
			/>
			{data?.available && data.notes ? (
				<p className="muted update-notes">{data.notes}</p>
			) : null}
			{desktopApply.data ? (
				<UpdateApplyResult
					started={Boolean(desktopApply.data.data.started)}
					hasResult
					signature={desktopApply.data.data.signature}
					target="desktop"
				/>
			) : null}
			{mobileApply.data ? (
				<UpdateApplyResult
					started={Boolean(mobileApply.data.result.data.started)}
					hasResult
					signature={mobileApply.data.result.data.signature}
					target="mobile"
				/>
			) : null}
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
