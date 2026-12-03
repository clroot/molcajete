// Host <-> plugin iframe postMessage contract.

export type PluginBridgeStatus =
  | {kind: 'connecting'}
  | {kind: 'connected'}
  | {kind: 'disconnected'}
  | {kind: 'failed'; title?: string; detail?: string};

export type PluginBridgeStats = {
  rttMs?: number;
  bytesToBrowser?: number;
  bytesToHost?: number;
};

export type PluginInboundMessage =
  | {type: 'molcajete:plugin:ready'}
  | {type: 'molcajete:plugin:status'; status: PluginBridgeStatus}
  | {type: 'molcajete:plugin:stats'; stats: PluginBridgeStats}
  | {type: 'molcajete:plugin:open-menu'}
  | {type: 'molcajete:plugin:leave'};

export type HostInitMessage = {
  type: 'molcajete:host:init';
  theme: string;
  locale: string;
  connectionName: string;
};

export type HostDisconnectMessage = {
  type: 'molcajete:host:disconnect';
};

export type HostOutboundMessage = HostInitMessage | HostDisconnectMessage;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isFiniteNonNegative(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0;
}

/** Validates and parses an inbound postMessage payload from a plugin iframe. */
export function parsePluginMessage(data: unknown): PluginInboundMessage | null {
  if (!isRecord(data) || typeof data.type !== 'string') return null;
  switch (data.type) {
    case 'molcajete:plugin:ready':
      return {type: 'molcajete:plugin:ready'};
    case 'molcajete:plugin:open-menu':
      return {type: 'molcajete:plugin:open-menu'};
    case 'molcajete:plugin:leave':
      return {type: 'molcajete:plugin:leave'};
    case 'molcajete:plugin:status': {
      const kind = data.kind;
      if (kind === 'connecting' || kind === 'connected' || kind === 'disconnected') {
        return {type: 'molcajete:plugin:status', status: {kind}};
      }
      if (kind === 'failed') {
        return {
          type: 'molcajete:plugin:status',
          status: {
            kind: 'failed',
            title: typeof data.title === 'string' ? data.title : undefined,
            detail: typeof data.detail === 'string' ? data.detail : undefined,
          },
        };
      }
      return null;
    }
    case 'molcajete:plugin:stats': {
      const stats: PluginBridgeStats = {};
      if ('rttMs' in data && data.rttMs !== undefined) {
        if (!isFiniteNonNegative(data.rttMs)) return null;
        stats.rttMs = data.rttMs;
      }
      if ('bytesToBrowser' in data && data.bytesToBrowser !== undefined) {
        if (!isFiniteNonNegative(data.bytesToBrowser)) return null;
        stats.bytesToBrowser = Math.round(data.bytesToBrowser);
      }
      if ('bytesToHost' in data && data.bytesToHost !== undefined) {
        if (!isFiniteNonNegative(data.bytesToHost)) return null;
        stats.bytesToHost = Math.round(data.bytesToHost);
      }
      if (Object.keys(stats).length === 0) return null;
      return {type: 'molcajete:plugin:stats', stats};
    }
    default:
      return null;
  }
}

export function buildHostInitMessage(params: Omit<HostInitMessage, 'type'>): HostInitMessage {
  return {type: 'molcajete:host:init', ...params};
}

export function buildHostDisconnectMessage(): HostDisconnectMessage {
  return {type: 'molcajete:host:disconnect'};
}
