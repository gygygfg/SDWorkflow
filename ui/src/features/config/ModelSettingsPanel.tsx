import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo, useState } from "react";

import { ApiError } from "../../shared/api/client";
import { configApi } from "../../shared/api/config";
import type {
	LocalModelItem,
	ProviderCatalogItem,
	ProviderStatus,
} from "../../shared/api/types";

const COMFY_VIDEO_DEFAULTS = {
	provider: "comfyui",
	base_url: "http://127.0.0.1:8188",
	model: "local-video",
	timeout_secs: 600,
};

function modelSourceLabel(source: string): string {
	return source === "remote" ? "在线" : "内置";
}

function formatCacheTime(ms: number): string {
	return new Date(ms).toLocaleString("zh-CN", {
		month: "2-digit",
		day: "2-digit",
		hour: "2-digit",
		minute: "2-digit",
		hour12: false,
	});
}

function humanBytes(bytes: number): string {
	const gib = 1024 * 1024 * 1024;
	const mib = 1024 * 1024;
	return bytes >= gib
		? `${(bytes / gib).toFixed(1)} GB`
		: `${Math.round(bytes / mib)} MB`;
}

/** 配置 → 模型：自动读取并缓存供应商模型，页面不提供手动填写或搜索。 */
export function ModelSettingsPanel() {
	const providers = useQuery({
		queryKey: ["provider-status"],
		queryFn: async () => (await configApi.providerStatus()).data,
	});
	const providerCatalog = useQuery({
		queryKey: ["provider-catalog"],
		queryFn: async () => (await configApi.providerCatalog()).data,
		staleTime: 5 * 60_000,
	});
	const localModels = useQuery({
		queryKey: ["local-models"],
		queryFn: async () => (await configApi.localModels()).data,
	});

	const statusProviders = providers.data?.providers ?? [];
	const enabledCount = statusProviders.filter((item) => item.enabled).length;
	const videoStatus = statusProviders.find((item) => item.role === "video");

	return (
		<main className="main model-settings">
			<header className="project-header">
				<div>
					<h1>模型与供应商</h1>
					<p className="muted">
						进入页面自动读取并缓存供应商模型，自动识别参数类型与调用方式；密钥只从系统环境变量读取。
					</p>
				</div>
				<span className="badge active">
					{enabledCount} / {statusProviders.length || 6} 已启用
				</span>
			</header>

			<ModelQuickSection
				providers={providers.data}
				providersError={providers.isError}
				localModels={localModels.data}
			/>
			<ProviderCatalogSection
				catalog={providerCatalog.data}
				isLoading={providerCatalog.isLoading}
				error={providerCatalog.error}
			/>
			<ComfyWorkflowPanel status={videoStatus} />
			<ProviderStatusList providers={providers.data} error={providers.error} />
			<LocalModelsPanel
				localModels={localModels.data}
				error={localModels.error}
			/>
		</main>
	);
}

type ProviderStatusData = NonNullable<
	Awaited<ReturnType<typeof configApi.providerStatus>>["data"]
>;
type LocalModelsData = NonNullable<
	Awaited<ReturnType<typeof configApi.localModels>>["data"]
>;
type ProviderCatalogData = NonNullable<
	Awaited<ReturnType<typeof configApi.providerCatalog>>["data"]
>;

function ModelQuickSection({
	providers,
	providersError,
	localModels,
}: {
	providers?: ProviderStatusData;
	providersError: boolean;
	localModels?: LocalModelsData;
}) {
	const installed = (localModels?.items ?? []).filter(
		(item) => item.installed,
	).length;
	return (
		<section className="panel model-quick">
			<div className="section-title">开箱即用</div>
			<p className="muted model-quick-hint">
				本机 OpenAI 兼容服务默认是 <code>127.0.0.1:8080/v1</code>，ComfyUI
				默认是 <code>127.0.0.1:8188</code>
				。云端供应商模型会自动更新并缓存到本地；不需要在界面保存 Key。
			</p>
			<div className="model-facts">
				<span>
					本地 <b>{providers?.local_count ?? "—"}</b>
				</span>
				<span>
					云端 <b>{providers?.cloud_count ?? "—"}</b>
				</span>
				<span>
					本机模型{" "}
					<b>
						{installed}/{localModels?.items.length ?? 0}
					</b>
				</span>
				<span className={providersError ? "offline" : ""}>
					{providersError ? "供应商状态读取失败" : "状态已同步"}
				</span>
			</div>
		</section>
	);
}

function ProviderCatalogSection({
	catalog,
	isLoading,
	error,
}: {
	catalog?: ProviderCatalogData;
	isLoading: boolean;
	error: unknown;
}) {
	const total = catalog?.providers.length ?? 0;
	return (
		<section className="panel provider-catalog">
			<div className="section-title">
				云端模型供应商
				<span className="muted provider-catalog-subtitle">
					已接入 {total} 家供应商
				</span>
			</div>
			<p className="muted model-quick-hint">
				云端模型自动读取并缓存，自动识别参数类型与调用方式。密钥只从系统环境变量或{" "}
				<code>.env</code> 读取；本页面不接收、不回显明文 Key。
			</p>
			{isLoading ? <p className="muted">正在读取供应商模型…</p> : null}
			{error instanceof Error ? (
				<p className="form-error">{error.message}</p>
			) : null}
			<div className="provider-catalog-grid">
				{(catalog?.providers ?? []).map((provider) => (
					<ProviderCard key={provider.id} provider={provider} />
				))}
			</div>
		</section>
	);
}

function ProviderStatusList({
	providers,
	error,
}: {
	providers?: ProviderStatusData;
	error: unknown;
}) {
	return (
		<details className="panel model-advanced">
			<summary>模型供应商（只读）</summary>
			<ul className="diagnostics-list">
				{(providers?.providers ?? []).map((provider) => (
					<li key={provider.role}>
						<span className="badge active">{provider.role}</span>
						<span>{provider.provider}</span>
						<span className="muted">{provider.model}</span>
						<span className="muted">
							{provider.local ? "本地" : "云端"} ·{" "}
							{provider.enabled ? "已启用" : "未启用"}
						</span>
						<span className="muted">
							{provider.key_env
								? `${provider.key_env} ${provider.key_present ? "已设置" : "未设置"}`
								: "无需 key"}
						</span>
						{provider.key_hint ? (
							<span className="muted">key {provider.key_hint}</span>
						) : null}
						{provider.provider === "comfyui" ? (
							<span className="muted">
								工作流 {provider.workflow_ready ? "已配置" : "未配置"}
							</span>
						) : null}
					</li>
				))}
			</ul>
			{providers ? (
				<p className="muted">
					本地 {providers.local_count} · 云端 {providers.cloud_count}
				</p>
			) : null}
			{error instanceof Error ? (
				<p className="form-error">{error.message}</p>
			) : null}
		</details>
	);
}

function LocalModelsPanel({
	localModels,
	error,
}: {
	localModels?: LocalModelsData;
	error: unknown;
}) {
	const items = localModels?.items ?? [];
	return (
		<details className="panel model-advanced local-models">
			<summary>本地模型（{items.length}）</summary>
			<p className="muted">
				只读清单；下载/安装用命令行 <code>sdwd models install --preset h3</code>
				。 根目录：
				{localModels?.root ?? "读取中…"}
			</p>
			<ul className="diagnostics-list">
				{items.map((model: LocalModelItem) => (
					<li key={model.id}>
						<span className="badge active">{model.id}</span>
						<span>{model.title}</span>
						<span className="muted">{humanBytes(model.size_bytes)}</span>
						<span className="muted">
							{model.installed
								? model.verified
									? "已安装 · 已校验"
									: "已安装 · 未校验"
								: "未安装"}
						</span>
						<span className="muted">{model.target}</span>
					</li>
				))}
			</ul>
			{localModels && items.length === 0 ? (
				<p className="muted">清单为空</p>
			) : null}
			{error instanceof Error ? (
				<p className="form-error">{error.message}</p>
			) : null}
		</details>
	);
}

function ProviderCard({ provider }: { provider: ProviderCatalogItem }) {
	const models = provider.models ?? [];
	const remoteCount = models.filter(
		(model) => model.source === "remote",
	).length;
	const presetCount = models.length - remoteCount;
	const fetchedAt = provider.models_fetched_at
		? formatCacheTime(provider.models_fetched_at)
		: null;
	const cacheLabel = provider.models_from_cache
		? fetchedAt
			? `已缓存 · ${fetchedAt}`
			: "已缓存"
		: remoteCount > 0 && fetchedAt
			? `已更新并缓存 · ${fetchedAt}`
			: null;

	return (
		<article
			className="provider-card"
			data-testid={`provider-card-${provider.id}`}
		>
			<header className="provider-card-head">
				<div>
					<b>{provider.name}</b>
					<span className="muted">{provider.id}</span>
				</div>
				<a
					className="provider-docs"
					href={provider.docs_url}
					target="_blank"
					rel="noreferrer"
				>
					官方文档
				</a>
			</header>
			<p className="provider-summary">{provider.summary}</p>
			<div className="model-card-tags">
				<span className={`model-tag ${provider.key_present ? "ok" : "warn"}`}>
					{provider.key_env} {provider.key_present ? "已设置" : "未设置"}
				</span>
				{provider.key_hint ? (
					<span className="model-tag">key {provider.key_hint}</span>
				) : null}
				<span className="model-tag">模型 {models.length}</span>
				{cacheLabel ? <span className="model-tag ok">{cacheLabel}</span> : null}
				{provider.configured_roles.map((role) => (
					<span key={role} className="model-tag">
						已用于 {role}
					</span>
				))}
			</div>
			<code className="provider-base-url">{provider.base_url}</code>

			{provider.models_error ? (
				<p className="provider-search-warning">{provider.models_error}</p>
			) : null}
			{models.length > 0 ? (
				<details
					className="provider-models"
					data-testid={`provider-models-${provider.id}`}
				>
					<summary>
						<b>可用模型</b>
						<span className="muted">
							共 {models.length} 个
							{remoteCount > 0 ? ` · 在线 ${remoteCount}` : ""}
							{presetCount > 0 ? ` · 内置 ${presetCount}` : ""}
							{fetchedAt ? ` · 更新于 ${fetchedAt}` : ""}
						</span>
					</summary>
					<ul className="provider-model-list">
						{models.map((model) => (
							<li
								key={model.id}
								className="provider-model-row"
								data-testid={`provider-model-${provider.id}-${model.id}`}
							>
								<div className="provider-model-main">
									<code>{model.id}</code>
									<span className="model-tag">{model.model_type}</span>
									<span className="model-tag">{model.call_method}</span>
									<span
										className={`model-tag ${model.source === "remote" ? "ok" : "warn"}`}
									>
										{modelSourceLabel(model.source)}
									</span>
									{model.capabilities.length > 0 ? (
										<span className="model-tag">
											{model.capabilities.join(" / ")}
										</span>
									) : null}
									{model.needs_review ? (
										<span className="model-tag warn">需确认</span>
									) : null}
									<span className="muted">{model.confidence}%</span>
								</div>
								<p className="provider-model-reason">{model.reason}</p>
							</li>
						))}
					</ul>
				</details>
			) : (
				<div className="provider-result-summary muted">暂无模型</div>
			)}
		</article>
	);
}

function ComfyWorkflowPanel({ status }: { status?: ProviderStatus }) {
	const queryClient = useQueryClient();
	const videoConfig = useQuery({
		queryKey: ["config", "models", "video", "resolve"],
		queryFn: async () => {
			try {
				return (await configApi.resolve("models", "video", null)).data
					.value as Record<string, unknown>;
			} catch (error) {
				if (error instanceof ApiError && error.code === "not_found")
					return null;
				throw error;
			}
		},
		retry: false,
	});
	const [workflowError, setWorkflowError] = useState<string | null>(null);
	const base = useMemo<Record<string, unknown>>(
		() => ({
			...COMFY_VIDEO_DEFAULTS,
			...(videoConfig.data ?? {}),
		}),
		[videoConfig.data],
	);

	const importWorkflow = useMutation({
		mutationFn: (workflow: unknown) =>
			configApi.set("models", "video", "global", null, {
				...base,
				workflow,
			}),
		onSuccess: () => {
			setWorkflowError(null);
			void queryClient.invalidateQueries({
				queryKey: ["config", "models", "video", "resolve"],
			});
			void queryClient.invalidateQueries({ queryKey: ["provider-status"] });
		},
		onError: (error) =>
			setWorkflowError(error instanceof Error ? error.message : "导入失败"),
	});

	return (
		<section className="panel comfy-workflow-panel">
			<div className="section-title">ComfyUI 工作流</div>
			<div className="model-workflow">
				<span className="muted">
					状态：{status?.workflow_ready ? "已配置" : "未配置"}
				</span>
				<label className="upload-button">
					导入 ComfyUI 工作流 .json
					<input
						aria-label="导入 ComfyUI 工作流"
						type="file"
						accept=".json,application/json"
						onChange={async (event) => {
							const file = event.target.files?.[0];
							event.target.value = "";
							if (!file) return;
							try {
								const workflow = JSON.parse(await file.text()) as unknown;
								if (!workflow || typeof workflow !== "object") {
									throw new Error("工作流必须是 JSON 对象");
								}
								importWorkflow.mutate(workflow);
							} catch (error) {
								setWorkflowError(
									error instanceof Error
										? error.message
										: "工作流 JSON 解析失败",
								);
							}
						}}
					/>
				</label>
				{status?.workflow_ready ? (
					<button
						type="button"
						className="ghost small danger-text"
						onClick={() => importWorkflow.mutate({})}
						disabled={importWorkflow.isPending}
					>
						清除
					</button>
				) : null}
				{importWorkflow.isPending ? (
					<span className="muted">导入中…</span>
				) : null}
				{workflowError ? (
					<span className="form-error">{workflowError}</span>
				) : null}
			</div>
		</section>
	);
}
