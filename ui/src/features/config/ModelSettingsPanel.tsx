import {
	useMutation,
	useQueries,
	useQuery,
	useQueryClient,
} from "@tanstack/react-query";
import { useEffect, useMemo, useState } from "react";

import { ApiError } from "../../shared/api/client";
import { configApi } from "../../shared/api/config";
import type {
	LocalModelItem,
	ProviderCatalogItem,
	ProviderStatus,
} from "../../shared/api/types";

const ROLES: {
	id: string;
	label: string;
	hint: string;
	fallbackBase: string;
	fallbackModel: string;
	keyEnv: string;
	timeout: number;
	provider: string;
}[] = [
	{
		id: "text",
		label: "文本",
		hint: "剧本、提示词、分镜描述",
		fallbackBase: "http://127.0.0.1:8080/v1",
		fallbackModel: "local-text",
		keyEnv: "SDW_TEXT_KEY",
		timeout: 60,
		provider: "openai_compatible",
	},
	{
		id: "image",
		label: "图片",
		hint: "首帧、参考图、素材生成",
		fallbackBase: "http://127.0.0.1:8080/v1",
		fallbackModel: "local-image",
		keyEnv: "SDW_IMAGE_KEY",
		timeout: 120,
		provider: "openai_compatible",
	},
	{
		id: "video",
		label: "视频",
		hint: "镜头视频（默认走 ComfyUI）",
		fallbackBase: "http://127.0.0.1:8188",
		fallbackModel: "local-video",
		keyEnv: "",
		timeout: 600,
		provider: "comfyui",
	},
	{
		id: "vision",
		label: "视觉",
		hint: "看图、审片、画面理解",
		fallbackBase: "http://127.0.0.1:8080/v1",
		fallbackModel: "local-vision",
		keyEnv: "SDW_VISION_KEY",
		timeout: 120,
		provider: "openai_compatible",
	},
	{
		id: "asr",
		label: "转写",
		hint: "语音转字幕",
		fallbackBase: "http://127.0.0.1:8080/v1",
		fallbackModel: "whisper-1",
		keyEnv: "SDW_ASR_KEY",
		timeout: 300,
		provider: "openai_compatible",
	},
	{
		id: "audio",
		label: "语音",
		hint: "配音、TTS",
		fallbackBase: "http://127.0.0.1:8080/v1",
		fallbackModel: "local-audio",
		keyEnv: "SDW_AUDIO_KEY",
		timeout: 120,
		provider: "openai_compatible",
	},
];

type Role = (typeof ROLES)[number];

function providerLabel(provider: string): string {
	if (provider === "openai_compatible") return "OpenAI 兼容";
	if (provider === "comfyui") return "ComfyUI";
	if (provider === "bailian") return "阿里百炼";
	if (provider === "ark") return "火山引擎方舟";
	if (provider === "minimax") return "MiniMax";
	if (provider === "deepseek") return "DeepSeek";
	return provider || "未设置";
}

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

/** 配置 → 模型：自动读取/缓存供应商模型列表，页面不提供手动填写或搜索。 */
export function ModelSettingsPanel() {
	const queries = useQueries({
		queries: ROLES.map((role) => ({
			queryKey: ["config", "models", role.id, "resolve"],
			queryFn: async () => {
				try {
					return (await configApi.resolve("models", role.id, null)).data
						.value as Record<string, unknown>;
				} catch (error) {
					if (error instanceof ApiError && error.code === "not_found")
						return null;
					throw error;
				}
			},
			retry: false,
		})),
	});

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

	const byRole = useMemo(() => {
		const map = new Map<string, ProviderStatus>();
		for (const item of providers.data?.providers ?? [])
			map.set(item.role, item);
		return map;
	}, [providers.data]);

	const enabledCount = (providers.data?.providers ?? []).filter(
		(item) => item.enabled,
	).length;
	const installed = (localModels.data?.items ?? []).filter(
		(item) => item.installed,
	).length;

	return (
		<main className="main model-settings">
			<header className="project-header">
				<div>
					<h1>模型与供应商</h1>
					<p className="muted">
						进入页面自动读取并缓存模型列表，自动识别参数类型与调用方式；密钥只从系统环境变量读取。
					</p>
				</div>
				<span className="badge active">
					{enabledCount} / {ROLES.length} 已启用
				</span>
			</header>

			<section className="panel model-quick">
				<div className="section-title">开箱即用</div>
				<p className="muted model-quick-hint">
					本机 OpenAI 兼容服务默认是 <code>127.0.0.1:8080/v1</code>，ComfyUI
					默认是 <code>127.0.0.1:8188</code>。云端供应商模型列表会自动更新并缓存到本地；不需要在界面保存 Key。
				</p>
				<div className="model-facts">
					<span>
						本地 <b>{providers.data?.local_count ?? "—"}</b>
					</span>
					<span>
						云端 <b>{providers.data?.cloud_count ?? "—"}</b>
					</span>
					<span>
						本机模型{" "}
						<b>
							{installed}/{localModels.data?.items.length ?? 0}
						</b>
					</span>
					<span className={providers.isError ? "offline" : ""}>
						{providers.isError ? "供应商状态读取失败" : "状态已同步"}
					</span>
				</div>
			</section>

			<section className="panel provider-catalog">
				<div className="section-title">
					云端模型供应商
					<span className="muted provider-catalog-subtitle">
						阿里百炼 · 火山引擎方舟 · MiniMax · DeepSeek
					</span>
				</div>
				<p className="muted model-quick-hint">
					模型列表自动读取并缓存，自动识别参数类型与调用方式。密钥只从系统环境变量或{" "}
					<code>.env</code> 读取（如 <code>DASHSCOPE_API_KEY</code> /{" "}
					<code>ARK_API_KEY</code> / <code>MINIMAX_API_KEY</code> /{" "}
					<code>DEEPSEEK_API_KEY</code>）；本页面不接收、不回显明文 Key。
				</p>
				{providerCatalog.isLoading ? (
					<p className="muted">正在读取模型列表…</p>
				) : null}
				{providerCatalog.error instanceof Error ? (
					<p className="form-error">{providerCatalog.error.message}</p>
				) : null}
				<div className="provider-catalog-grid">
					{(providerCatalog.data?.providers ?? []).map((provider) => (
						<ProviderCard key={provider.id} provider={provider} />
					))}
				</div>
			</section>

			<div className="model-grid">
				{ROLES.map((role, index) => (
					<ModelCard
						key={role.id}
						role={role}
						value={queries[index].data ?? null}
						status={byRole.get(role.id)}
						loading={queries[index].isLoading}
					/>
				))}
			</div>

			<details className="panel model-advanced">
				<summary>模型供应商（只读）</summary>
				<ul className="diagnostics-list">
					{(providers.data?.providers ?? []).map((provider) => (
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
				{providers.data ? (
					<p className="muted">
						本地 {providers.data.local_count} · 云端{" "}
						{providers.data.cloud_count}
					</p>
				) : null}
				{providers.error instanceof Error ? (
					<p className="form-error">{providers.error.message}</p>
				) : null}
			</details>

			<details className="panel model-advanced local-models">
				<summary>本地模型（{localModels.data?.items.length ?? 0}）</summary>
				<p className="muted">
					只读清单；下载/安装用命令行{" "}
					<code>sdwd models install --preset h3</code>。 根目录：
					{localModels.data?.root ?? "读取中…"}
				</p>
				<ul className="diagnostics-list">
					{(localModels.data?.items ?? []).map((model: LocalModelItem) => (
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
				{localModels.data && localModels.data.items.length === 0 ? (
					<p className="muted">清单为空</p>
				) : null}
				{localModels.error instanceof Error ? (
					<p className="form-error">{localModels.error.message}</p>
				) : null}
			</details>
		</main>
	);
}

function ProviderCard({ provider }: { provider: ProviderCatalogItem }) {
	const models = provider.models ?? [];
	const remoteCount = models.filter((model) => model.source === "remote").length;
	const presetCount = models.length - remoteCount;
	const fetchedAt = provider.models_fetched_at
		? formatCacheTime(provider.models_fetched_at)
		: null;
	const cacheLabel = provider.models_from_cache
		? fetchedAt
			? `本地缓存 · ${fetchedAt}`
			: "本地缓存"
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
				<div className="provider-result-summary muted">
					共 {models.length} 个模型
					{remoteCount > 0 ? ` · 在线 ${remoteCount}` : ""}
					{presetCount > 0 ? ` · 内置 ${presetCount}` : ""}
					{fetchedAt ? ` · 更新于 ${fetchedAt}` : ""}
				</div>
			) : (
				<div className="provider-result-summary muted">没有可用模型</div>
			)}

			{models.length > 0 ? (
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
			) : null}
		</article>
	);
}

function ModelCard({
	role,
	value,
	status,
	loading,
}: {
	role: Role;
	value: Record<string, unknown> | null;
	status?: ProviderStatus;
	loading: boolean;
}) {
	const queryClient = useQueryClient();
	const base = useMemo<Record<string, unknown>>(
		() => ({
			provider: role.provider,
			base_url: role.fallbackBase,
			model: role.fallbackModel,
			api_key_env: role.keyEnv || undefined,
			timeout_secs: role.timeout,
			...(value ?? {}),
		}),
		[role, value],
	);
	const serverEnabled = Boolean(base.enabled);
	const [enabled, setEnabled] = useState(serverEnabled);
	const [workflowError, setWorkflowError] = useState<string | null>(null);

	useEffect(() => {
		if (!loading) setEnabled(serverEnabled);
	}, [loading, serverEnabled]);

	const saveToggle = useMutation({
		mutationFn: (nextEnabled: boolean) =>
			configApi.set("models", role.id, "global", null, {
				...base,
				enabled: nextEnabled,
			}),
		onSuccess: () => {
			void queryClient.invalidateQueries({
				queryKey: ["config", "models", role.id, "resolve"],
			});
			void queryClient.invalidateQueries({ queryKey: ["provider-status"] });
		},
	});

	const importWorkflow = useMutation({
		mutationFn: (workflow: unknown) =>
			configApi.set("models", role.id, "global", null, {
				...base,
				workflow,
			}),
		onSuccess: () => {
			setWorkflowError(null);
			void queryClient.invalidateQueries({
				queryKey: ["config", "models", role.id, "resolve"],
			});
			void queryClient.invalidateQueries({ queryKey: ["provider-status"] });
		},
		onError: (error) =>
			setWorkflowError(error instanceof Error ? error.message : "导入失败"),
	});

	const toggle = (next: boolean) => {
		setEnabled(next);
		saveToggle.mutate(next, {
			onError: () => setEnabled(serverEnabled),
		});
	};

	const keyEnv =
		status?.key_env ||
		(typeof base.api_key_env === "string" ? base.api_key_env : "");
	const provider = String(base.provider ?? role.provider);
	const local = status?.local ?? true;
	const baseUrl = String(base.base_url ?? role.fallbackBase);
	const modelName = String(base.model ?? role.fallbackModel);
	const modelType =
		typeof base.model_type === "string" ? base.model_type : "";
	const callMode = typeof base.call_mode === "string" ? base.call_mode : "";

	return (
		<section className={`model-card ${enabled ? "on" : ""}`}>
			<header className="model-card-head">
				<div className="model-card-title">
					<b>{role.label}</b>
					<span>{role.hint}</span>
				</div>
				<label
					className="model-switch"
					title={enabled ? "已启用" : "未启用"}
				>
					<input
						type="checkbox"
						aria-label={`启用 ${role.label}`}
						checked={enabled}
						disabled={loading || saveToggle.isPending}
						onChange={(event) => toggle(event.target.checked)}
					/>
					<span>{enabled ? "已启用" : "未启用"}</span>
				</label>
			</header>

			<div className="model-card-tags">
				<span className="model-tag">{providerLabel(provider)}</span>
				<span className={`model-tag ${local ? "local" : "cloud"}`}>
					{local ? "本地" : "云端"}
				</span>
				{keyEnv ? (
					<span className={`model-tag ${status?.key_present ? "ok" : "warn"}`}>
						{keyEnv} {status?.key_present ? "已设置" : "未设置"}
					</span>
				) : (
					<span className="model-tag">无需 Key</span>
				)}
				{modelType ? <span className="model-tag">{modelType}</span> : null}
				{callMode ? <span className="model-tag">{callMode}</span> : null}
			</div>

			<div className="model-card-readonly">
				<div>
					<span>服务地址</span>
					<code>{baseUrl}</code>
				</div>
				<div>
					<span>模型</span>
					<code>{modelName}</code>
				</div>
			</div>

			{provider === "comfyui" ? (
				<div className="model-workflow">
					<span className="muted">
						ComfyUI 工作流：{status?.workflow_ready ? "已配置" : "未配置"}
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
			) : null}

			{saveToggle.isPending ? (
				<span className="muted">正在更新启用状态…</span>
			) : null}
			{saveToggle.error instanceof Error ? (
				<p className="form-error">{saveToggle.error.message}</p>
			) : null}
		</section>
	);
}
