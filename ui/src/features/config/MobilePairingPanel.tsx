import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";

import { devicesApi } from "../../shared/api/devices";
import type {
	Device,
	P2pStatus,
	PairingCode,
	RelayStatus,
} from "../../shared/api/types";

function formatTime(ms: number | null | undefined): string {
	if (!ms) return "—";
	return new Date(ms).toLocaleString();
}

function relayProbeText(relay?: RelayStatus): string | null {
	if (!relay?.enabled || !relay.frpc_running) return null;
	if (relay.probe_ok) return `链路正常 · ${relay.probe_latency_ms} ms`;
	if (relay.probe_checked_secs != null) return `自检失败：${relay.probe_error}`;
	return "等待自检";
}

function RelaySection({
	relay,
	pending,
	onProbe,
}: {
	relay?: RelayStatus;
	pending: boolean;
	onProbe: () => void;
}) {
	const ready = Boolean(relay?.enabled && relay.frpc_running);
	const probeText = relayProbeText(relay);
	return (
		<>
			<div className="pairing-status">
				<span className={ready ? "badge active" : "badge archived"}>
					公网中转 {ready ? "已就绪" : relay?.enabled ? "未就绪" : "未启用"}
				</span>
				{relay?.public_url ? (
					<code className="muted">{relay.public_url}</code>
				) : null}
				{probeText ? (
					<span className={relay?.probe_ok ? "muted" : "form-error"}>
						{probeText}
					</span>
				) : null}
				<button
					type="button"
					className="ghost small"
					onClick={onProbe}
					disabled={pending || !ready}
				>
					{pending ? "自检中…" : "重新自检"}
				</button>
			</div>
			{relay?.enabled && !ready && relay.frpc_note ? (
				<p className="form-error">{relay.frpc_note}</p>
			) : null}
			{relay?.last_error ? (
				<p className="form-error">{relay.last_error}</p>
			) : null}
		</>
	);
}

function P2pSection({ p2p }: { p2p?: P2pStatus }) {
	return (
		<>
			<div className="pairing-status">
				<span className={p2p?.enabled ? "badge active" : "badge archived"}>
					P2P {p2p?.enabled ? "已就绪" : "未就绪"}
				</span>
				{p2p?.endpoint_id ? (
					<span className="muted">
						Endpoint {p2p.endpoint_id.slice(0, 12)}…
					</span>
				) : null}
				{p2p?.relay ? (
					<span className="muted">
						relay {p2p.relay.replace("https://", "").replace(/\/$/, "")}
					</span>
				) : null}
				{!p2p?.enabled && p2p?.reason ? (
					<span className="muted">{p2p.reason}</span>
				) : null}
			</div>
			<div className="pairing-p2p">
				<span className={p2p?.enabled ? "badge active" : "badge"}>
					{p2p?.enabled ? "已启用" : "未启用"}
				</span>
				<span>公网 P2P：</span>
				<span className="muted">{p2p?.reason ?? "状态读取中…"}</span>
			</div>
		</>
	);
}

function PairingGrantView({ grant }: { grant: PairingCode }) {
	const qrSrc = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(grant.qr_svg)}`;
	return (
		<>
			<div className="config-actions">
				<span className="muted">
					有效期至 {new Date(grant.expires_at).toLocaleTimeString()}
				</span>
			</div>
			<div className="pairing-grant">
				<div>
					<div className="pairing-code">{grant.code}</div>
					<p className="muted">配对码 10 分钟内有效，使用后立刻作废。</p>
					<p className="muted pairing-payload">{grant.qr_payload}</p>
					{grant.public_url ? (
						<p className="muted pairing-payload">外网：{grant.public_url}</p>
					) : null}
				</div>
				<img className="pairing-qr" src={qrSrc} alt="配对二维码" />
			</div>
		</>
	);
}

function DeviceList({
	devices,
	pending,
	onRevoke,
}: {
	devices: Device[];
	pending: boolean;
	onRevoke: (id: string) => void;
}) {
	if (devices.length === 0) {
		return <p className="muted">还没有配对设备</p>;
	}
	return (
		<ul className="diagnostics-list device-list">
			{devices.map((device) => (
				<li key={device.id}>
					<span
						className={device.revoked_at ? "badge archived" : "badge active"}
					>
						{device.revoked_at ? "已撤销" : "可用"}
					</span>
					<span>{device.name}</span>
					<span className="muted">{device.platform}</span>
					<span className="muted device-token">{device.token_prefix}</span>
					<span className="muted">
						最后在线 {formatTime(device.last_seen_at)}
					</span>
					<span className="muted">创建于 {formatTime(device.created_at)}</span>
					<button
						type="button"
						className="ghost small danger"
						onClick={() => onRevoke(device.id)}
						disabled={!!device.revoked_at || pending}
					>
						撤销
					</button>
				</li>
			))}
		</ul>
	);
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
		queryKey: ["devices"],
		queryFn: async () => (await devicesApi.list()).data,
	});
	const p2p = useQuery({
		queryKey: ["p2p-status"],
		queryFn: async () => (await devicesApi.p2pStatus()).data,
	});
	const relay = useQuery({
		queryKey: ["relay-status"],
		queryFn: async () => (await devicesApi.relayStatus()).data,
	});

	const probe = useMutation({
		mutationFn: async () => (await devicesApi.relayStatus(true)).data,
		onSuccess: (data) => {
			queryClient.setQueryData(["relay-status"], data);
			if (data.probe_ok) setMessage("公网链路自检通过");
		},
	});

	const createCode = useMutation({
		mutationFn: () => devicesApi.createPairingCode(),
		onSuccess: (result) => {
			setGrant(result.data);
			setMessage(null);
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "配对码生成失败"),
	});

	const revoke = useMutation({
		mutationFn: (id: string) => devicesApi.revoke(id),
		onSuccess: () => {
			setMessage("已撤销该设备");
			void queryClient.invalidateQueries({ queryKey: ["devices"] });
		},
		onError: (error) =>
			setMessage(error instanceof Error ? error.message : "撤销失败"),
	});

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

			<P2pSection p2p={p2p.data} />
			<RelaySection
				relay={relay.data}
				pending={probe.isPending}
				onProbe={() => probe.mutate()}
			/>

			<div className="config-actions">
				<button
					type="button"
					onClick={() => createCode.mutate()}
					disabled={createCode.isPending}
				>
					{createCode.isPending ? "生成中…" : "生成配对码"}
				</button>
				<button
					type="button"
					className="ghost"
					onClick={() =>
						void queryClient.invalidateQueries({ queryKey: ["devices"] })
					}
					disabled={devices.isFetching}
				>
					{devices.isFetching ? "刷新中…" : "刷新设备"}
				</button>
			</div>

			{grant ? <PairingGrantView grant={grant} /> : null}

			{message ? <p className="muted">{message}</p> : null}
			{createCode.isError ? <p className="form-error">配对码生成失败</p> : null}
			{devices.isError ? <p className="form-error">设备列表加载失败</p> : null}

			<DeviceList
				devices={devices.data ?? []}
				pending={revoke.isPending}
				onRevoke={(id) => revoke.mutate(id)}
			/>
		</section>
	);
}
