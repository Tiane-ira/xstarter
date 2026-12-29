import type {
  BridgeRequestMessage,
  BridgeResponseMessage,
  HostEventMessage,
  HostNetworkInfo,
  HostPlatformInfo,
  NetworkFetchOptions,
  NetworkFetchResponse,
  PluginManifest,
  PluginPermission,
  PluginPlatform,
  PluginEscapeMessage,
  PluginReadyMessage,
  TriggerInputPayload,
  XStarterSDK,
} from './types.js';

export const VALID_PLUGIN_PLATFORMS: readonly PluginPlatform[] = ['windows', 'macos', 'linux'];

export const VALID_PLUGIN_PERMISSIONS: readonly PluginPermission[] = [
  'clipboard.read',
  'clipboard.write',
  'storage',
  'shell.open',
  'network.read',
  'network.fetch',
];

export function normalizePlatformName(os: string | null | undefined): PluginPlatform | null {
  const lower = (os ?? '').trim().toLowerCase();
  if (lower === 'windows' || lower === 'win32') return 'windows';
  if (lower === 'macos' || lower === 'darwin') return 'macos';
  if (lower === 'linux') return 'linux';
  return null;
}

/**
 * Compares two SemVer strings (strips optional leading 'v' and build metadata).
 * Returns > 0 if a > b, < 0 if a < b, 0 if equal.
 */
export function compareSemver(a: string, b: string): number {
  const normalize = (v: string) => {
    const clean = v.trim().replace(/^v/i, '').split('+')[0] ?? '';
    const dashIdx = clean.indexOf('-');
    const core = dashIdx >= 0 ? clean.slice(0, dashIdx) : clean;
    const pre = dashIdx >= 0 ? clean.slice(dashIdx + 1) : '';
    const nums = (core || '0.0.0').split('.').map((n) => Number.parseInt(n, 10) || 0);
    while (nums.length < 3) nums.push(0);
    return { nums, pre };
  };

  const pa = normalize(a);
  const pb = normalize(b);

  for (let i = 0; i < 3; i++) {
    if (pa.nums[i] !== pb.nums[i]) {
      return pa.nums[i] - pb.nums[i];
    }
  }
  if (pa.pre === pb.pre) return 0;
  if (!pa.pre) return 1;
  if (!pb.pre) return -1;

  const aIds = pa.pre.split('.');
  const bIds = pb.pre.split('.');
  const len = Math.max(aIds.length, bIds.length);
  for (let i = 0; i < len; i++) {
    const ai = aIds[i];
    const bi = bIds[i];
    if (ai === undefined) return -1;
    if (bi === undefined) return 1;
    if (ai === bi) continue;
    const aNum = /^\d+$/.test(ai);
    const bNum = /^\d+$/.test(bi);
    if (aNum && bNum) return Number(ai) - Number(bi);
    if (aNum) return -1;
    if (bNum) return 1;
    return ai < bi ? -1 : 1;
  }
  return 0;
}

/**
 * Checks whether the current host version satisfies a plugin's `minHostVersion`.
 * Omitted or empty `minHostVersion` means compatible with any host version.
 */
export function isHostVersionCompatible(
  minHostVersion: string | null | undefined,
  currentHostVersion: string | null | undefined,
): boolean {
  const min = (minHostVersion ?? '').trim();
  const current = (currentHostVersion ?? '').trim();
  if (!min || !current) return true;
  return compareSemver(current, min) >= 0;
}

/**
 * Checks whether a plugin manifest supports the given OS.
 * Omitted or empty `platforms` means all platforms are supported.
 */
export function isPluginSupportedOnPlatform(
  manifest: Pick<PluginManifest, 'platforms'>,
  os: string | null | undefined,
): boolean {
  const declared = manifest.platforms;
  if (!declared || declared.length === 0) return true;
  const current = normalizePlatformName(os);
  if (!current) return true;
  return declared.some((p) => normalizePlatformName(p) === current);
}

interface PendingCall {
  resolve: (value: unknown) => void;
  reject: (err: Error) => void;
  timer: ReturnType<typeof setTimeout>;
}

export interface CreatePluginClientOptions {
  timeoutMs?: number;
  targetWindow?: Pick<Window, 'postMessage'>;
  eventTarget?: Pick<Window, 'addEventListener' | 'removeEventListener'>;
}

export function createPluginClient(options: CreatePluginClientOptions = {}): XStarterSDK {
  const timeoutMs = options.timeoutMs ?? 10_000;
  const targetWindow = options.targetWindow ?? window.parent;
  const eventTarget = options.eventTarget ?? window;

  let seq = 0;
  const pending = new Map<string, PendingCall>();

  const triggerListeners = new Set<(payload: TriggerInputPayload) => void>();
  const queryListeners = new Set<(query: string) => void>();
  const themeListeners = new Set<(theme: 'light' | 'dark') => void>();
  const langListeners = new Set<(lang: 'zh-CN' | 'en-US') => void>();

  const onMessage = (event: MessageEvent) => {
    const data = event.data as BridgeResponseMessage | HostEventMessage | null;
    if (!data || typeof data !== 'object') return;

    if (data.channel === 'xstarter:bridge:res') {
      const entry = pending.get(data.id);
      if (!entry) return;
      clearTimeout(entry.timer);
      pending.delete(data.id);
      if (data.ok) {
        entry.resolve(data.result);
      } else {
        entry.reject(new Error(data.error || 'Bridge call failed'));
      }
      return;
    }

    if (data.channel === 'xstarter:host:event') {
      switch (data.event) {
        case 'trigger-input':
          triggerListeners.forEach((cb) => cb(data.payload as TriggerInputPayload));
          break;
        case 'query-change':
          queryListeners.forEach((cb) => cb(String(data.payload ?? '')));
          break;
        case 'theme-change':
          themeListeners.forEach((cb) => cb(data.payload as 'light' | 'dark'));
          break;
        case 'language-change':
          langListeners.forEach((cb) => cb(data.payload as 'zh-CN' | 'en-US'));
          break;
      }
    }
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing || event.keyCode === 229) {
      return;
    }
    if (typeof document !== 'undefined' && document.querySelector('dialog[open], [popover]:popover-open')) {
      return;
    }
    const escMsg: PluginEscapeMessage = { channel: 'xstarter:plugin:escape' };
    targetWindow.postMessage(escMsg, '*');
  };

  eventTarget.addEventListener('message', onMessage as EventListener);
  eventTarget.addEventListener('keydown', onKeyDown as EventListener);

  const call = <T = unknown>(
    method: string,
    params: Record<string, unknown> = {},
    callTimeoutMs = timeoutMs,
  ): Promise<T> => {
    const id = `xs_${Date.now()}_${++seq}`;
    const msg: BridgeRequestMessage = {
      channel: 'xstarter:bridge:req',
      id,
      method,
      params,
    };
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => {
        pending.delete(id);
        reject(new Error(`Bridge call '${method}' timed out after ${callTimeoutMs}ms`));
      }, callTimeoutMs);
      pending.set(id, {
        resolve: resolve as (v: unknown) => void,
        reject,
        timer,
      });
      targetWindow.postMessage(msg, '*');
    });
  };

  // Signal to host that the plugin frame is ready to receive initial payload & theme
  const readyMsg: PluginReadyMessage = { channel: 'xstarter:plugin:ready' };
  targetWindow.postMessage(readyMsg, '*');

  return {
    clipboard: {
      readText: () => call<string>('clipboard.readText'),
      writeText: async (text: string) => {
        await call('clipboard.writeText', { text });
      },
    },
    storage: {
      get: <T = unknown>(key: string) => call<T | null>('storage.get', { key }),
      set: async <T = unknown>(key: string, value: T) => {
        await call('storage.set', { key, value });
      },
      remove: async (key: string) => {
        await call('storage.remove', { key });
      },
    },
    shell: {
      openUrl: async (url: string) => {
        await call('shell.openUrl', { url });
      },
    },
    ui: {
      hideWindow: async () => {
        await call('ui.hideWindow');
      },
    },
    plugin: {
      getConfig: <T = Record<string, unknown>>() => call<T>('plugin.getConfig'),
    },
    platform: {
      getInfo: () => call<HostPlatformInfo>('platform.getInfo'),
    },
    network: {
      getInfo: () => call<HostNetworkInfo>('network.getInfo'),
      fetch: (url: string, fetchOptions?: NetworkFetchOptions) => {
        const reqTimeout = fetchOptions?.timeoutMs ?? 10_000;
        const clamped = Math.min(Math.max(reqTimeout, 500), 30_000);
        return call<NetworkFetchResponse>(
          'network.fetch',
          {
            url,
            ...(fetchOptions?.method ? { method: fetchOptions.method } : {}),
            ...(fetchOptions?.headers ? { headers: fetchOptions.headers } : {}),
            ...(fetchOptions?.body !== undefined ? { body: fetchOptions.body } : {}),
            timeoutMs: clamped,
          },
          Math.max(timeoutMs, clamped + 2_000),
        );
      },
    },
    onTriggerInput(cb) {
      triggerListeners.add(cb);
      return () => triggerListeners.delete(cb);
    },
    onQueryChange(cb) {
      queryListeners.add(cb);
      return () => queryListeners.delete(cb);
    },
    onThemeChange(cb) {
      themeListeners.add(cb);
      return () => themeListeners.delete(cb);
    },
    onLanguageChange(cb) {
      langListeners.add(cb);
      return () => langListeners.delete(cb);
    },
    destroy() {
      eventTarget.removeEventListener('message', onMessage as EventListener);
      eventTarget.removeEventListener('keydown', onKeyDown as EventListener);
      pending.forEach((p) => {
        clearTimeout(p.timer);
        p.reject(new Error('Plugin client destroyed'));
      });
      pending.clear();
    },
  };
}
