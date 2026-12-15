import { useQuery } from '@tanstack/react-query';

import { ApiError } from './api/client';
import { configApi } from './api/config';

export type CloseBehavior = 'tray' | 'exit';

export type NativeBridge = {
  version?: number;
  platform?: string;
  accent?: string;
  dark?: boolean;
  setCloseBehavior?: (mode: CloseBehavior) => void;
};

export function nativeBridge(): NativeBridge | undefined {
  return (window as Window & { sdwNative?: NativeBridge }).sdwNative;
}

/** 只接受 tray / exit；缺省、旧配置或损坏值都回落到默认的 tray。 */
export function readCloseBehavior(value: unknown): CloseBehavior {
  if (value && typeof value === 'object') {
    const mode = (value as { close_behavior?: unknown }).close_behavior;
    if (mode === 'exit') return 'exit';
  }
  return 'tray';
}

/** 全局唯一的桌面配置查询：App 和配置页共用同一个 key/形状，避免缓存串味。 */
export function useDesktopConfig() {
  return useQuery({
    queryKey: ['desktop-config'],
    queryFn: async () => {
      try {
        return (await configApi.resolve('desktop', 'default', null)).data.value;
      } catch (error) {
        // 旧安装没有 desktop 默认值时，按 tray 显示，不阻塞其它配置。
        if (error instanceof ApiError && error.code === 'not_found') return null;
        throw error;
      }
    },
    retry: false,
  });
}
