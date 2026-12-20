import { describe, expect, it, vi } from 'vitest';
import { createPluginClient, isPluginSupportedOnPlatform } from './client.js';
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
