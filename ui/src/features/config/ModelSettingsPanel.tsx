import { useMutation, useQueries, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useMemo, useState } from 'react';

import { ApiError } from '../../shared/api/client';
import { configApi } from '../../shared/api/config';
import type { LocalModelItem, ProviderStatus } from '../../shared/api/types';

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
    id: 'text',
    label: '文本',
    hint: '剧本、提示词、分镜描述',
    fallbackBase: 'http://127.0.0.1:8080/v1',
    fallbackModel: 'local-text',
    keyEnv: 'SDW_TEXT_KEY',
    timeout: 60,
    provider: 'openai_compatible',
  },
  {
    id: 'image',
    label: '图片',
    hint: '首帧、参考图、素材生成',
    fallbackBase: 'http://127.0.0.1:8080/v1',
    fallbackModel: 'local-image',
    keyEnv: 'SDW_IMAGE_KEY',
    timeout: 120,
    provider: 'openai_compatible',
  },
  {
    id: 'video',
    label: '视频',
    hint: '镜头视频（默认走 ComfyUI）',
    fallbackBase: 'http://127.0.0.1:8188',
    fallbackModel: 'local-video',
    keyEnv: '',
    timeout: 600,
    provider: 'comfyui',
  },
  {
    id: 'vision',
    label: '视觉',
    hint: '看图、审片、画面理解',
    fallbackBase: 'http://127.0.0.1:8080/v1',
    fallbackModel: 'local-vision',
    keyEnv: 'SDW_VISION_KEY',
    timeout: 120,
    provider: 'openai_compatible',
  },
  {
    id: 'asr',
    label: '转写',
    hint: '语音转字幕',
    fallbackBase: 'http://127.0.0.1:8080/v1',
    fallbackModel: 'whisper-1',
    keyEnv: 'SDW_ASR_KEY',
    timeout: 300,
    provider: 'openai_compatible',
  },
  {
    id: 'audio',
    label: '语音',
    hint: '配音、TTS',
    fallbackBase: 'http://127.0.0.1:8080/v1',
    fallbackModel: 'local-audio',
    keyEnv: 'SDW_AUDIO_KEY',
    timeout: 120,
    provider: 'openai_compatible',
  },
];

type Role = (typeof ROLES)[number];

type Draft = {
  enabled: boolean;
  base_url: string;
  model: string;
};

function providerLabel(provider: string): string {
  if (provider === 'openai_compatible') return 'OpenAI 兼容';
  if (provider === 'comfyui') return 'ComfyUI';
  return provider || '未设置';
}

function humanBytes(bytes: number): string {
  const gib = 1024 * 1024 * 1024;
  const mib = 1024 * 1024;
  return bytes >= gib ? `${(bytes / gib).toFixed(1)} GB` : `${Math.round(bytes / mib)} MB`;
}

function draftFrom(role: Role, value: Record<string, unknown> | null): Draft {
  return {
    enabled: Boolean(value?.enabled),
    base_url: String(value?.base_url ?? role.fallbackBase),
    model: String(value?.model ?? role.fallbackModel),
  };
}

/** 配置 → 模型：按角色填地址/模型/开关；密钥只显示环境变量状态，不在界面保存。 */
export function ModelSettingsPanel() {
  const queries = useQueries({
    queries: ROLES.map((role) => ({
      queryKey: ['config', 'models', role.id, 'resolve'],
      queryFn: async () => {
        try {
          return (await configApi.resolve('models', role.id, null)).data.value as Record<
            string,
            unknown
          >;
        } catch (error) {
          if (error instanceof ApiError && error.code === 'not_found') return null;
          throw error;
        }
      },
      retry: false,
    })),
  });

  const providers = useQuery({
    queryKey: ['provider-status'],
    queryFn: async () => (await configApi.providerStatus()).data,
  });
  const localModels = useQuery({
    queryKey: ['local-models'],
    queryFn: async () => (await configApi.localModels()).data,
  });

  const byRole = useMemo(() => {
    const map = new Map<string, ProviderStatus>();
    for (const item of providers.data?.providers ?? []) map.set(item.role, item);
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
            填服务地址和模型名，打开开关即可；密钥只从系统环境变量读取。
          </p>
        </div>
        <span className="badge active">{enabledCount} / {ROLES.length} 已启用</span>
      </header>

      <section className="panel model-quick">
        <div className="section-title">开箱即用</div>
        <p className="muted model-quick-hint">
          本机 OpenAI 兼容服务默认是 <code>127.0.0.1:8080/v1</code>，ComfyUI 默认是{' '}
          <code>127.0.0.1:8188</code>。llama.cpp / LM Studio / vLLM 等只要兼容
          OpenAI 接口就能直接填这里；不需要在界面保存 Key。
        </p>
        <div className="model-facts">
          <span>
            本地 <b>{providers.data?.local_count ?? '—'}</b>
          </span>
          <span>
            云端 <b>{providers.data?.cloud_count ?? '—'}</b>
          </span>
          <span>
            本机模型 <b>{installed}/{localModels.data?.items.length ?? 0}</b>
          </span>
          <span className={providers.isError ? 'offline' : ''}>
            {providers.isError ? '供应商状态读取失败' : '状态已同步'}
          </span>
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
                {provider.local ? '本地' : '云端'} ·{' '}
                {provider.enabled ? '已启用' : '未启用'}
              </span>
              <span className="muted">
                {provider.key_env
                  ? `${provider.key_env} ${provider.key_present ? '已设置' : '未设置'}`
                  : '无需 key'}
              </span>
              {provider.key_hint ? (
                <span className="muted">key {provider.key_hint}</span>
              ) : null}
              {provider.provider === 'comfyui' ? (
                <span className="muted">
                  工作流 {provider.workflow_ready ? '已配置' : '未配置'}
                </span>
              ) : null}
            </li>
          ))}
        </ul>
        {providers.data ? (
          <p className="muted">
            本地 {providers.data.local_count} · 云端 {providers.data.cloud_count}
          </p>
        ) : null}
        {providers.error instanceof Error ? (
          <p className="form-error">{providers.error.message}</p>
        ) : null}
      </details>

      <details className="panel model-advanced local-models">
        <summary>本地模型（{localModels.data?.items.length ?? 0}）</summary>
        <p className="muted">
          只读清单；下载/安装用命令行 <code>sdwd models install --preset h3</code>。
          根目录：{localModels.data?.root ?? '读取中…'}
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
                    ? '已安装 · 已校验'
                    : '已安装 · 未校验'
                  : '未安装'}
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
  const base = useMemo(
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
  const [draft, setDraft] = useState<Draft>(() => draftFrom(role, value));
  const [dirty, setDirty] = useState(false);
  const [workflowError, setWorkflowError] = useState<string | null>(null);

  useEffect(() => {
    if (loading) return;
    setDraft(draftFrom(role, value));
    setDirty(false);
  }, [loading, role, value]);

  const save = useMutation({
    mutationFn: (next: Draft) =>
      configApi.set('models', role.id, 'global', null, {
        ...base,
        enabled: next.enabled,
        base_url: next.base_url.trim() || role.fallbackBase,
        model: next.model.trim() || role.fallbackModel,
      }),
    onSuccess: () => {
      setDirty(false);
      void queryClient.invalidateQueries({
        queryKey: ['config', 'models', role.id, 'resolve'],
      });
      void queryClient.invalidateQueries({ queryKey: ['provider-status'] });
    },
  });

  const importWorkflow = useMutation({
    mutationFn: (workflow: unknown) =>
      configApi.set('models', role.id, 'global', null, {
        ...base,
        enabled: draft.enabled,
        base_url: draft.base_url.trim() || role.fallbackBase,
        model: draft.model.trim() || role.fallbackModel,
        workflow,
      }),
    onSuccess: () => {
      setWorkflowError(null);
      void queryClient.invalidateQueries({
        queryKey: ['config', 'models', role.id, 'resolve'],
      });
      void queryClient.invalidateQueries({ queryKey: ['provider-status'] });
    },
    onError: (error) => setWorkflowError(error instanceof Error ? error.message : '导入失败'),
  });

  const change = (patch: Partial<Draft>) => {
    setDraft((current) => ({ ...current, ...patch }));
    setDirty(true);
  };

  const toggle = (enabled: boolean) => {
    const next = { ...draft, enabled };
    setDraft(next);
    setDirty(false);
    save.mutate(next);
  };

  const keyEnv = status?.key_env || (typeof base.api_key_env === 'string' ? base.api_key_env : '');
  const provider = String(base.provider ?? role.provider);
  const local = status?.local ?? true;

  return (
    <section className={`model-card ${draft.enabled ? 'on' : ''}`}>
      <header className="model-card-head">
        <div className="model-card-title">
          <b>{role.label}</b>
          <span>{role.hint}</span>
        </div>
        <label className="model-switch" title={draft.enabled ? '已启用' : '未启用'}>
          <input
            type="checkbox"
            aria-label={`启用 ${role.label}`}
            checked={draft.enabled}
            disabled={loading || save.isPending}
            onChange={(event) => toggle(event.target.checked)}
          />
          <span>{draft.enabled ? '已启用' : '未启用'}</span>
        </label>
      </header>

      <div className="model-card-tags">
        <span className="model-tag">{providerLabel(provider)}</span>
        <span className={`model-tag ${local ? 'local' : 'cloud'}`}>
          {local ? '本地' : '云端'}
        </span>
        {keyEnv ? (
          <span className={`model-tag ${status?.key_present ? 'ok' : 'warn'}`}>
            {keyEnv} {status?.key_present ? '已设置' : '未设置'}
          </span>
        ) : (
          <span className="model-tag">无需 Key</span>
        )}
      </div>

      <div className="model-card-fields">
        <label>
          服务地址
          <input
            aria-label={`${role.label} 服务地址`}
            value={draft.base_url}
            placeholder={role.fallbackBase}
            spellCheck={false}
            onChange={(event) => change({ base_url: event.target.value })}
          />
        </label>
        <label>
          模型名
          <input
            aria-label={`${role.label} 模型名`}
            value={draft.model}
            placeholder={role.fallbackModel}
            spellCheck={false}
            onChange={(event) => change({ model: event.target.value })}
          />
        </label>
      </div>

      {provider === 'comfyui' ? (
        <div className="model-workflow">
          <span className="muted">
            ComfyUI 工作流：{status?.workflow_ready ? '已配置' : '未配置'}
          </span>
          <label className="upload-button">
            导入 ComfyUI 工作流 .json
            <input
              aria-label="导入 ComfyUI 工作流"
              type="file"
              accept=".json,application/json"
              onChange={async (event) => {
                const file = event.target.files?.[0];
                event.target.value = '';
                if (!file) return;
                try {
                  const workflow = JSON.parse(await file.text()) as unknown;
                  if (!workflow || typeof workflow !== 'object') {
                    throw new Error('工作流必须是 JSON 对象');
                  }
                  importWorkflow.mutate(workflow);
                } catch (error) {
                  setWorkflowError(
                    error instanceof Error ? error.message : '工作流 JSON 解析失败',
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
          {importWorkflow.isPending ? <span className="muted">导入中…</span> : null}
          {workflowError ? <span className="form-error">{workflowError}</span> : null}
        </div>
      ) : null}

      <footer className="model-card-foot">
        <button
          className="ghost small"
          onClick={() => save.mutate(draft)}
          disabled={!dirty || save.isPending}
        >
          {save.isPending ? '保存中…' : '保存'}
        </button>
        {dirty ? <span className="muted">有未保存修改</span> : null}
        {save.error instanceof Error ? (
          <span className="form-error">{save.error.message}</span>
        ) : null}
      </footer>
    </section>
  );
}
