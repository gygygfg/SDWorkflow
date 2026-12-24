import { useQuery } from "@tanstack/react-query";

import { ApiError } from "./api/client";
import { configApi } from "./api/config";

export type CloseBehavior = "tray" | "exit";
export type AgentSendMode = "enter" | "ctrl_enter";

export function desktopConfigRecord(value: unknown): Record<string, unknown> {
	return value && typeof value === "object" && !Array.isArray(value)
		? (value as Record<string, unknown>)
		: {};
}

/** 只接受 tray / exit；缺省、旧配置或损坏值都回落到默认的 tray。 */
export function readCloseBehavior(value: unknown): CloseBehavior {
	if (desktopConfigRecord(value).close_behavior === "exit") return "exit";
	return "tray";
}

export function readAgentSendMode(value: unknown): AgentSendMode {
	return desktopConfigRecord(value).agent_send_mode === "enter"
		? "enter"
		: "ctrl_enter";
}

/** 全局唯一的桌面配置查询：App 和配置页共用同一个 key/形状，避免缓存串味。 */
export function useDesktopConfig() {
	return useQuery({
		queryKey: ["desktop-config"],
		queryFn: async () => {
			try {
				return (await configApi.resolve("desktop", "default", null)).data.value;
			} catch (error) {
				// 旧安装没有 desktop 默认值时，按 tray 显示，不阻塞其它配置。
				if (error instanceof ApiError && error.code === "not_found")
					return null;
				throw error;
			}
		},
		retry: false,
	});
}
