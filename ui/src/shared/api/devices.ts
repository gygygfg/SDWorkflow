import { api, type Data, type List } from './client';
import type {
  Device,
  PairDevice,
  PairingCode,
  P2pStatus,
  RelayStatus,
} from './types';

export const devicesApi = {
  createPairingCode: () =>
    api.post<Data<PairingCode>>('/api/v1/devices/pairing-codes'),
  pair: (code: string, name: string, platform: string) =>
    api.post<Data<PairDevice>>('/api/v1/devices/pair', {
      code,
      name,
      platform,
    }),
  list: () => api.get<List<Device>>('/api/v1/devices'),
  revoke: (id: string) =>
    api.post<Data<Device>>(`/api/v1/devices/${encodeURIComponent(id)}/revoke`),
  p2pStatus: () => api.get<Data<P2pStatus>>('/api/v1/p2p/status'),
  relayStatus: (probe = false) =>
    api.get<Data<RelayStatus>>(
      `/api/v1/relay/status${probe ? '?probe=1' : ''}`,
    ),
};
