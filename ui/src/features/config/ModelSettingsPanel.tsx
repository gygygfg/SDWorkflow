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

/** 配置 → 模型：本地模型、ComfyUI 工作流与开箱即用状态。 */
export function ModelSettingsPanel() {
	const providers = useQuery({
		queryKey: ["provider-status"],
		queryFn: async () => (await configApi.providerStatus()).data,
	});
	const localModels = useQuery({
		queryKey: ["local-models"],
		queryFn: async () => (await configApi.localModels()).data,
		refetchInterval: (query) =>
			query.state.data?.items.some((item) => item.downloading) ? 1500 : false,
	});

	const statusProviders = providers.data?.providers ?? [];
	const videoStatus = statusProviders.find((item) => item.role === "video");

	return (
		<main className="main model-settings">
			<header className="project-header">
				<div>
					<h1>模型</h1>
					<p className="muted">
						查看本机模型清单与 ComfyUI
						工作流；云端供应商与密钥状态在「供应商」页统一管理。
					</p>
				</div>
				<span className="badge active">
					{localModels.data?.items.length ?? 0} 个本机模型
				</span>
			</header>

			<ModelQuickSection
				providers={providers.data}
				providersError={providers.isError}
				localModels={localModels.data}
			/>
			<ComfyWorkflowPanel status={videoStatus} />
			<LocalModelsPanel
				localModels={localModels.data}
				error={localModels.error}
			/>
		</main>
	);
}

/** 配置 → 供应商：供应商目录、模型缓存与配置角色状态。 */
export function ProviderSettingsPanel() {
	const providers = useQuery({
		queryKey: ["provider-status"],
		queryFn: async () => (await configApi.providerStatus()).data,
	});
	const providerCatalog = useQuery({
		queryKey: ["provider-catalog"],
		queryFn: async () => (await configApi.providerCatalog()).data,
		staleTime: 5 * 60_000,
	});
	const statusProviders = providers.data?.providers ?? [];
	const enabledCount = statusProviders.filter((item) => item.enabled).length;
	return (
		<main className="main model-settings provider-settings">
			<header className="project-header">
				<div>
					<h1>供应商</h1>
					<p className="muted">
						进入页面自动读取并缓存供应商模型，自动识别参数类型与调用方式；密钥只从系统环境变量读取。
					</p>
				</div>
				<span className="badge active">
					{enabledCount} / {statusProviders.length || 6} 已启用
				</span>
			</header>
			<ProviderCatalogSection
				catalog={providerCatalog.data}
				isLoading={providerCatalog.isLoading}
				error={providerCatalog.error}
			/>
			<ProviderStatusList providers={providers.data} error={providers.error} />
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
	const queryClient = useQueryClient();
	const [message, setMessage] = useState<string | null>(null);
	const install = useMutation({
		mutationFn: (id: string) => configApi.installModel(id),
		onSuccess: (result) => {
			setMessage(result.data.message);
			void queryClient.invalidateQueries({ queryKey: ["local-models"] });
		},
		onError: (reason) =>
			setMessage(reason instanceof Error ? reason.message : "模型下载启动失败"),
	});
	const items = localModels?.items ?? [];
	const groups = useMemo(() => {
		const order = [
			"video",
			"image",
			"repair",
			"segment",
			"asr",
			"vlm",
			"svg",
			"other",
		];
		const grouped = new Map<
			string,
			{ id: string; label: string; items: LocalModelItem[] }
		>();
		for (const item of items) {
			const id = item.group_id || "other";
			const group = grouped.get(id) ?? {
				id,
				label: item.group_label || "其他模型",
				items: [],
			};
			group.items.push(item);
			grouped.set(id, group);
		}
		return [...grouped.values()].sort(
			(a, b) =>
				(order.indexOf(a.id) < 0 ? order.length : order.indexOf(a.id)) -
				(order.indexOf(b.id) < 0 ? order.length : order.indexOf(b.id)),
		);
	}, [items]);
	const installed = items.filter((item) => item.installed).length;

	return (
		<section className="panel local-models">
			<div className="section-title">
				本地模型
				<span>
					{installed} / {items.length} 已安装
				</span>
			</div>
			<p className="muted">
				按功能分组；点「下载」会由本机服务真实下载并校验，可断点续传。根目录：
				{localModels?.root ?? "读取中…"}
			</p>
			{groups.map((group) => (
				<section
					key={group.id}
					className="local-model-group"
					data-testid={`local-model-group-${group.id}`}
				>
					<div className="local-model-group-head">
						<b>{group.label}</b>
						<span>{group.items.length} 项</span>
					</div>
					<ul className="local-model-grid">
						{group.items.map((model) => {
							const percent =
								model.size_bytes > 0
									? Math.min(
											100,
											Math.round(
												(model.installed_bytes / model.size_bytes) * 100,
											),
										)
									: 0;
							const pending =
								install.isPending && install.variables === model.id;
							const buttonLabel = model.downloading
								? "下载中…"
								: model.installed && model.verified
									? "已安装"
									: model.installed
										? "校验并完成"
										: model.state === "partial" || model.error
											? "继续下载"
											: "下载";
							return (
								<li
									key={model.id}
									className="local-model-card"
									data-testid={`local-model-${model.id}`}
								>
									<div className="local-model-head">
										<div>
											<b>{model.title || model.id}</b>
											<code>{model.id}</code>
										</div>
										<span
											className={`badge ${
												model.installed && model.verified
													? "active"
													: model.downloading
														? "warn"
														: model.error || model.state === "broken"
															? "archived"
															: ""
											}`}
										>
											{model.downloading
												? "下载中"
												: model.installed
													? model.verified
														? "已安装 · 已校验"
														: "已安装 · 未校验"
													: model.error
														? "下载失败"
														: model.state === "partial"
															? "可续传"
															: model.state === "broken"
																? "文件异常"
																: "未安装"}
										</span>
									</div>
									<code className="local-model-target">{model.target}</code>
									{model.downloading || model.state === "partial" ? (
										<div className="local-model-progress">
											<span style={{ width: `${percent}%` }} />
											<em>
												{humanBytes(model.installed_bytes)} /{" "}
												{humanBytes(model.size_bytes)}
											</em>
										</div>
									) : null}
									<div className="local-model-foot">
										<span className="muted">
											{humanBytes(model.size_bytes)}
										</span>
										<button
											type="button"
											className="ghost small"
											data-testid={`model-download-${model.id}`}
											disabled={
												model.downloading ||
												(model.installed && model.verified) ||
												pending
											}
											onClick={() => install.mutate(model.id)}
										>
											{pending ? "提交中…" : buttonLabel}
										</button>
									</div>
									{model.error ? (
										<p className="form-error">{model.error}</p>
									) : null}
								</li>
							);
						})}
					</ul>
				</section>
			))}
			{localModels && items.length === 0 ? (
				<p className="muted">清单为空</p>
			) : null}
			{message ? <p className="muted">{message}</p> : null}
			{error instanceof Error ? (
				<p className="form-error">{error.message}</p>
			) : null}
		</section>
	);
}

function ProviderCard({ provider }: { provider: ProviderCatalogItem }) {
	const models = provider.models ?? [];
	const remoteCount = models.filter(
		(model) => model.source === "remote",
	).length;
	const presetCount = models.length - remoteCount;
	const verifiedAvailable = models.filter(
		(model) => model.available === true,
	).length;
	const verifiedUnavailable = models.filter(
		(model) => model.available === false,
	).length;
	const pendingVerification = models.length - verifiedAvailable - verifiedUnavailable;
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
						<b>模型列表</b>
						<span className="muted">
							共 {models.length} 个
							{verifiedAvailable > 0 ? ` · 实测可用 ${verifiedAvailable}` : ""}
							{verifiedUnavailable > 0
								? ` · 运行时不可用 ${verifiedUnavailable}`
								: ""}
							{pendingVerification > 0
								? ` · 待验证 ${pendingVerification}`
								: ""}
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
									<span
										className={`model-tag ${
											model.available === true
												? "ok"
												: model.available === false
													? "warn"
													: ""
										}`}
										title={
											model.availability_reason ??
											(model.available === true
												? "生产运行期调用成功"
												: "尚未发起真实调用")
										}
									>
										{model.available === true
											? "实测可用"
											: model.available === false
												? "运行时不可用"
												: "待验证"}
									</span>
									{model.capabilities.length > 0 ? (
										<span className="model-tag">
											{model.capabilities.join(" / ")}
										</span>
									) : null}
									{model.capability_edges?.length ? (
										<span className="model-tag">
											{model.capability_edges
												.map((edge) => edge.replace("->", " → "))
												.join(" / ")}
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
