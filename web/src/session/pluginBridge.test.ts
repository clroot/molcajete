import {describe, expect, test} from 'bun:test';
import {buildHostDisconnectMessage, buildHostInitMessage, parsePluginMessage} from './pluginBridge';

describe('plugin iframe bridge', () => {
  test('parses valid plugin inbound messages and rejects malformed ones', () => {
    expect(parsePluginMessage({type: 'molcajete:plugin:ready'})).toEqual({type: 'molcajete:plugin:ready'});
    expect(parsePluginMessage({type: 'molcajete:plugin:open-menu'})).toEqual({
      type: 'molcajete:plugin:open-menu',
    });
    expect(parsePluginMessage({type: 'molcajete:plugin:leave'})).toEqual({type: 'molcajete:plugin:leave'});
    expect(parsePluginMessage({type: 'molcajete:plugin:status', kind: 'connected'})).toEqual({
      type: 'molcajete:plugin:status',
      status: {kind: 'connected'},
    });
    expect(
      parsePluginMessage({
        type: 'molcajete:plugin:status',
        kind: 'failed',
        title: 'Refused',
        detail: 'Pair first',
      }),
    ).toEqual({
      type: 'molcajete:plugin:status',
      status: {kind: 'failed', title: 'Refused', detail: 'Pair first'},
    });

    expect(parsePluginMessage(null)).toBeNull();
    expect(parsePluginMessage('ready')).toBeNull();
    expect(parsePluginMessage({type: 'molcajete:plugin:status', kind: 'unknown'})).toBeNull();
    expect(parsePluginMessage({type: 'other:event'})).toBeNull();

    expect(
      parsePluginMessage({
        type: 'molcajete:plugin:stats',
        rttMs: 12.5,
        bytesToBrowser: 2048.4,
        bytesToHost: 128.9,
      }),
    ).toEqual({
      type: 'molcajete:plugin:stats',
      stats: {rttMs: 12.5, bytesToBrowser: 2048, bytesToHost: 129},
    });
    expect(parsePluginMessage({type: 'molcajete:plugin:stats', rttMs: 8})).toEqual({
      type: 'molcajete:plugin:stats',
      stats: {rttMs: 8},
    });
    expect(parsePluginMessage({type: 'molcajete:plugin:stats'})).toBeNull();
    expect(parsePluginMessage({type: 'molcajete:plugin:stats', rttMs: -1})).toBeNull();
    expect(parsePluginMessage({type: 'molcajete:plugin:stats', bytesToBrowser: Number.NaN})).toBeNull();
  });

  test('builds host outbound messages', () => {
    expect(buildHostInitMessage({theme: 'neutral', locale: 'ko', connectionName: 'Gaming PC'})).toEqual({
      type: 'molcajete:host:init',
      theme: 'neutral',
      locale: 'ko',
      connectionName: 'Gaming PC',
    });
    expect(buildHostDisconnectMessage()).toEqual({type: 'molcajete:host:disconnect'});
  });
});
