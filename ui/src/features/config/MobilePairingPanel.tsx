import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useState } from 'react';

import { devicesApi } from '../../shared/api/devices';
import type { PairingCode } from '../../shared/api/types';

function formatTime(ms: number | null | undefined): string {
  if (!ms) return '—';
  return new Date(ms).toLocaleString();
}

/**
 * 配置 → 手机配对。生成一次性码（带 CA 指纹的 HTTPS 地址二维码），
 * 列出设备并支持撤销。P2P 本轮如实显示未实现。
 */
export function MobilePairingPanel() {
  const queryClient = useQueryClient();
  const [grant, setGrant] = useState<PairingCode | null>(null);
  const [message, setMessage] = useState<string | null>(null);

  const devices = useQuery({
    queryKey: ['devices'],
    queryFn: async () => (await devicesApi.list()).data,
  });

  const p2p = useQuery({
    queryKey: ['p2p-status'],
    queryFn: async () => (await devicesApi.p2pStatus()).data,
  });

  const relay = useQuery({
    queryKey: ['relay-status'],
    queryFn: async () => (await devicesApi.relayStatus()).data,
  });

  const probe = useMutation({
    mutationFn: async () => (await devicesApi.relayStatus(true)).data,
    onSuccess: (data) => {
      queryClient.setQueryData(['relay-status'], data);
      if (data.probe_ok) setMessage('公网链路自检通过');
    },
  });

  const createCode = useMutation({
    mutationFn: () => devicesApi.createPairingCode(),
    onSuccess: (result) => {
      setGrant(result.data);
      setMessage(null);
    },
    onError: (error) =>
      setMessage(error instanceof Error ? error.message : '配对码生成失败'),
  });

  const revoke = useMutation({
    mutationFn: (id: string) => devicesApi.revoke(id),
    onSuccess: () => {
      setMessage('已撤销该设备');
      void queryClient.invalidateQueries({ queryKey: ['devices'] });
    },
    onError: (error) =>
      setMessage(error instanceof Error ? error.message : '撤销失败'),
  });

  const qrSrc = grant
    ? `data:image/svg+xml;charset=utf-8,${encodeURIComponent(grant.qr_svg)}`
    : null;

  return (
    <section className="panel mobile-pairing">
      <div className="section-title">
        手机配对
        <span>{devices.data?.length ?? 0} 台设备</span>
      </div>
      <p className="muted">
        生成一次性配对码。手机在「手机配对」里输入码后会先试 P2P 直连，
        连不上再走下面的公网中转地址；设备 token 只会显示一次，
        列表里只保留打码前缀，撤销后立即失效。
      </p>

      <div className="pairing-status">
        <span className={p2p.data?.enabled ? 'badge active' : 'badge archived'}>
          P2P {p2p.data?.enabled ? '已就绪' : '未就绪'}
        </span>
        {p2p.data?.endpoint_id ? (
          <span className="muted">
            Endpoint {p2p.data.endpoint_id.slice(0, 12)}…
          </span>
        ) : null}
        {p2p.data?.relay ? (
          <span className="muted">relay {p2p.data.relay.replace('https://', '').replace(/\/$/, '')}</span>
        ) : null}
        {!p2p.data?.enabled && p2p.data?.reason ? (
          <span className="muted">{p2p.data.reason}</span>
        ) : null}
      </div>

      <div className="pairing-status">
        <span className={relay.data?.enabled ? 'badge active' : 'badge archived'}>
          公网中转 {relay.data?.enabled ? '已就绪' : '未启用'}
        </span>
        {relay.data?.public_url ? (
          <code className="muted">{relay.data.public_url}</code>
        ) : null}
        {relay.data?.enabled ? (
          <span className={relay.data.probe_ok ? 'muted' : 'form-error'}>
            {relay.data.probe_ok
              ? `链路正常 · ${relay.data.probe_latency_ms} ms`
              : relay.data.probe_checked_secs != null
                ? `自检失败：${relay.data.probe_error}`
                : '等待自检'}
          </span>
        ) : null}
        <button
          className="ghost small"
          onClick={() => probe.mutate()}
          disabled={probe.isPending || !relay.data?.enabled}
        >
          {probe.isPending ? '自检中…' : '重新自检'}
        </button>
      </div>
      {relay.data?.last_error ? (
        <p className="form-error">{relay.data.last_error}</p>
      ) : null}

      <div className="config-actions">
        <button onClick={() => createCode.mutate()} disabled={createCode.isPending}>
          {createCode.isPending ? '生成中…' : '生成配对码'}
        </button>
        <button
          className="ghost"
          onClick={() =>
            void queryClient.invalidateQueries({ queryKey: ['devices'] })
          }
          disabled={devices.isFetching}
        >
          {devices.isFetching ? '刷新中…' : '刷新设备'}
        </button>
        {grant ? (
          <span className="muted">
            有效期至 {new Date(grant.expires_at).toLocaleTimeString()}
          </span>
        ) : null}
      </div>

      {grant ? (
        <div className="pairing-grant">
          <div>
            <div className="pairing-code">{grant.code}</div>
            <p className="muted">配对码 10 分钟内有效，使用后立刻作废。</p>
            <p className="muted pairing-payload">{grant.qr_payload}</p>
            {grant.public_url ? (
              <p className="muted pairing-payload">
                外网：{grant.public_url}
              </p>
            ) : null}
          </div>
          {qrSrc ? (
            <img className="pairing-qr" src={qrSrc} alt="配对二维码" />
          ) : null}
        </div>
      ) : null}

      {message ? <p className="muted">{message}</p> : null}
      {createCode.isError ? <p className="form-error">配对码生成失败</p> : null}
      {devices.isError ? <p className="form-error">设备列表加载失败</p> : null}

      <ul className="diagnostics-list device-list">
        {(devices.data ?? []).map((device) => (
          <li key={device.id}>
            <span className={device.revoked_at ? 'badge archived' : 'badge active'}>
              {device.revoked_at ? '已撤销' : '可用'}
            </span>
            <span>{device.name}</span>
            <span className="muted">{device.platform}</span>
            <span className="muted device-token">{device.token_prefix}</span>
            <span className="muted">最后在线 {formatTime(device.last_seen_at)}</span>
            <span className="muted">创建于 {formatTime(device.created_at)}</span>
            <button
              className="ghost small danger"
              onClick={() => revoke.mutate(device.id)}
              disabled={!!device.revoked_at || revoke.isPending}
            >
              撤销
            </button>
          </li>
        ))}
      </ul>
      {devices.data && devices.data.length === 0 ? (
        <p className="muted">还没有配对设备</p>
      ) : null}

      <div className="pairing-p2p">
        <span className={p2p.data?.enabled ? 'badge active' : 'badge'}>
          {p2p.data?.enabled ? '已启用' : '未启用'}
        </span>
        <span>公网 P2P：</span>
        <span className="muted">
          {p2p.data?.reason ?? '状态读取中…'}
        </span>
      </div>
    </section>
  );
}
