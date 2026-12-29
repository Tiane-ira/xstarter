import { describe, expect, it, vi } from 'vitest';
import {
  compareSemver,
  createPluginClient,
  isHostVersionCompatible,
  isPluginSupportedOnPlatform,
} from './client.js';
import type { BridgeRequestMessage } from './types.js';

describe('createPluginClient', () => {
  it('sends ready message, correlates bridge RPC calls, and receives host events', async () => {
    const listeners = new Set<(e: MessageEvent) => void>();
    const posted: unknown[] = [];

    const mockTarget = {
      postMessage: vi.fn((msg: unknown) => {
        posted.push(msg);
        const req = msg as BridgeRequestMessage;
        if (req.channel === 'xstarter:bridge:req' && req.method === 'storage.get') {
          queueMicrotask(() => {
            listeners.forEach((fn) =>
              fn({
                data: {
                  channel: 'xstarter:bridge:res',
                  id: req.id,
                  ok: true,
                  result: { indent: 2 },
                },
              } as MessageEvent),
            );
          });
        } else if (req.channel === 'xstarter:bridge:req' && req.method === 'platform.getInfo') {
          queueMicrotask(() => {
            listeners.forEach((fn) =>
              fn({
                data: {
                  channel: 'xstarter:bridge:res',
                  id: req.id,
                  ok: true,
                  result: { os: 'macos', arch: 'aarch64' },
                },
              } as MessageEvent),
            );
          });
        } else if (req.channel === 'xstarter:bridge:req' && req.method === 'network.getInfo') {
          queueMicrotask(() => {
            listeners.forEach((fn) =>
              fn({
                data: {
                  channel: 'xstarter:bridge:res',
                  id: req.id,
                  ok: true,
                  result: {
                    hostname: 'dev-box',
                    primaryIpv4: '192.168.1.10',
                    primaryIpv6: null,
                    interfaces: [],
                  },
                },
              } as MessageEvent),
            );
          });
        } else if (req.channel === 'xstarter:bridge:req' && req.method === 'network.fetch') {
          queueMicrotask(() => {
            listeners.forEach((fn) =>
              fn({
                data: {
                  channel: 'xstarter:bridge:res',
                  id: req.id,
                  ok: true,
                  result: {
                    status: 200,
                    statusText: 'OK',
                    ok: true,
                    url: req.params.url,
                    headers: { 'content-type': 'application/json' },
                    body: '{"ip":"1.2.3.4"}',
                  },
                },
              } as MessageEvent),
            );
          });
        }
      }),
    };

    const mockEventTarget = {
      addEventListener: (_: string, cb: EventListener) => listeners.add(cb as (e: MessageEvent) => void),
      removeEventListener: (_: string, cb: EventListener) => listeners.delete(cb as (e: MessageEvent) => void),
    };

    const sdk = createPluginClient({
      targetWindow: mockTarget,
      eventTarget: mockEventTarget,
    });

    expect(posted[0]).toEqual({ channel: 'xstarter:plugin:ready' });

    const val = await sdk.storage.get<{ indent: number }>('prefs');
    expect(val).toEqual({ indent: 2 });

    const platform = await sdk.platform.getInfo();
    expect(platform).toEqual({ os: 'macos', arch: 'aarch64' });

    const netInfo = await sdk.network.getInfo();
    expect(netInfo).toEqual({
      hostname: 'dev-box',
      primaryIpv4: '192.168.1.10',
      primaryIpv6: null,
      interfaces: [],
    });

    const fetched = await sdk.network.fetch('https://api.ipify.org?format=json', { timeoutMs: 5000 });
    expect(fetched.ok).toBe(true);
    expect(fetched.status).toBe(200);
    expect(fetched.body).toBe('{"ip":"1.2.3.4"}');

    const received: string[] = [];
    sdk.onTriggerInput((p) => received.push(p.query));
    listeners.forEach((fn) =>
      fn({
        data: {
          channel: 'xstarter:host:event',
          event: 'trigger-input',
          payload: { query: '{"a":1}', triggerId: 'format' },
        },
      } as MessageEvent),
    );
    expect(received).toEqual(['{"a":1}']);

    listeners.forEach((fn) =>
      fn({
        key: 'Escape',
        defaultPrevented: false,
        isComposing: false,
        keyCode: 27,
      } as unknown as MessageEvent),
    );
    expect(posted.at(-1)).toEqual({ channel: 'xstarter:plugin:escape' });

    sdk.destroy();
  });
});

describe('isPluginSupportedOnPlatform', () => {
  it('treats omitted or empty platforms as universally supported', () => {
    expect(isPluginSupportedOnPlatform({}, 'windows')).toBe(true);
    expect(isPluginSupportedOnPlatform({ platforms: [] }, 'macos')).toBe(true);
    expect(isPluginSupportedOnPlatform({ platforms: undefined }, 'linux')).toBe(true);
  });

  it('matches declared platforms and normalizes aliases', () => {
    expect(isPluginSupportedOnPlatform({ platforms: ['macos', 'linux'] }, 'macos')).toBe(true);
    expect(isPluginSupportedOnPlatform({ platforms: ['macos', 'linux'] }, 'darwin')).toBe(true);
    expect(isPluginSupportedOnPlatform({ platforms: ['macos', 'linux'] }, 'windows')).toBe(false);
    expect(isPluginSupportedOnPlatform({ platforms: ['windows'] }, 'win32')).toBe(true);
    expect(isPluginSupportedOnPlatform({ platforms: ['windows'] }, 'linux')).toBe(false);
  });
});

describe('compareSemver & isHostVersionCompatible', () => {
  it('compares SemVer versions accurately', () => {
    expect(compareSemver('1.0.0', '1.0.0')).toBe(0);
    expect(compareSemver('v1.2.0', '1.1.9')).toBeGreaterThan(0);
    expect(compareSemver('0.2.0-beta.1', '0.2.0')).toBeLessThan(0);
    expect(compareSemver('0.2.0-beta.2', '0.2.0-beta.1')).toBeGreaterThan(0);
  });

  it('checks minHostVersion compatibility', () => {
    expect(isHostVersionCompatible(undefined, '0.1.0')).toBe(true);
    expect(isHostVersionCompatible('', '0.1.0')).toBe(true);
    expect(isHostVersionCompatible('0.1.0', '0.1.0')).toBe(true);
    expect(isHostVersionCompatible('0.1.0', '0.2.0')).toBe(true);
    expect(isHostVersionCompatible('0.2.0', '0.1.9')).toBe(false);
  });
});
