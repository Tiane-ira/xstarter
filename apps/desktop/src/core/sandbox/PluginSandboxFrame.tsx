import { useEffect, useMemo, useRef, useState } from 'react';
import type {
  BridgeRequestMessage,
  BridgeResponseMessage,
  HostEventMessage,
  PluginEscapeMessage,
  PluginManifest,
  PluginReadyMessage,
} from '@xstarter/plugin-sdk';
import { ipc, isTauriEnv } from '../ipc/client';

interface PluginSandboxFrameProps {
  manifest: PluginManifest;
  devUrl?: string | null;
  developerMode?: boolean;
  initialQuery?: string;
  triggerId?: string;
  liveQuery: string;
  resolvedTheme: 'light' | 'dark';
  language: 'zh-CN' | 'en-US';
  onRequestClose?: () => void;
  onToast: (msg: string) => void;
}

/**
 * Resolves the Tauri custom protocol URL for an external plugin asset.
 * On Windows WebView2 Tauri maps custom schemes to `http://<scheme>.localhost/...`.
 */
export function buildExternalPluginUrl(pluginId: string, relEntry: string): string {
  const cleanEntry = relEntry.replace(/^\/+/, '');
  if (isTauriEnv() && navigator.userAgent.toLowerCase().includes('windows')) {
    return `http://xplugin.localhost/${pluginId}/${cleanEntry}`;
  }
  return `xplugin://${pluginId}/${cleanEntry}`;
}

const METHOD_PERMISSION_MAP: Record<string, string | null> = {
  'clipboard.readText': 'clipboard.read',
  'clipboard.writeText': 'clipboard.write',
  'storage.get': 'storage',
  'storage.set': 'storage',
  'storage.remove': 'storage',
  'shell.openUrl': 'shell.open',
  'ui.hideWindow': null,
  'plugin.getConfig': null,
  'platform.getInfo': null,
  'network.getInfo': 'network.read',
  'network.fetch': 'network.fetch',
};

export function PluginSandboxFrame({
  manifest,
  devUrl,
  developerMode,
  initialQuery,
  triggerId,
  liveQuery,
  resolvedTheme,
  language,
  onRequestClose,
  onToast,
}: PluginSandboxFrameProps) {
  const iframeRef = useRef<HTMLIFrameElement | null>(null);
  const [ready, setReady] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const entryView = manifest.entry?.view || 'index.html';
  const src = useMemo(() => {
    if (developerMode && devUrl && /^http:\/\/(localhost|127\.0\.0\.1)(:\d+)?(\/|$)/.test(devUrl)) {
      return devUrl;
    }
    return buildExternalPluginUrl(manifest.id, entryView);
  }, [developerMode, devUrl, manifest.id, entryView]);

  const postHostEvent = (event: HostEventMessage['event'], payload: unknown) => {
    const win = iframeRef.current?.contentWindow;
    if (!win) return;
    const msg: HostEventMessage = {
      channel: 'xstarter:host:event',
      event,
      payload,
    };
    win.postMessage(msg, '*');
  };

  // Push live theme, language, and query changes to the sandboxed plugin
  useEffect(() => {
    if (!ready) return;
    postHostEvent('theme-change', resolvedTheme);
  }, [ready, resolvedTheme]);

  useEffect(() => {
    if (!ready) return;
    postHostEvent('language-change', language);
  }, [ready, language]);

  useEffect(() => {
    if (!ready) return;
    postHostEvent('query-change', liveQuery);
  }, [ready, liveQuery]);

  // Listen for bridge RPC calls and ready handshake from this specific iframe
  useEffect(() => {
    const allowedPerms = new Set(manifest.permissions ?? []);

    const handleMessage = async (event: MessageEvent) => {
      if (!iframeRef.current || event.source !== iframeRef.current.contentWindow) {
        return;
      }
      const data = event.data as
        | BridgeRequestMessage
        | PluginReadyMessage
        | PluginEscapeMessage
        | null;
      if (!data || typeof data !== 'object') return;

      if (data.channel === 'xstarter:plugin:escape') {
        onRequestClose?.();
        return;
      }

      if (data.channel === 'xstarter:plugin:ready') {
        setReady(true);
        postHostEvent('theme-change', resolvedTheme);
        postHostEvent('language-change', language);
        postHostEvent('trigger-input', {
          query: initialQuery ?? '',
          triggerId,
        });
        return;
      }

      if (data.channel === 'xstarter:bridge:req') {
        const respond = (res: Omit<BridgeResponseMessage, 'channel' | 'id'>) => {
          iframeRef.current?.contentWindow?.postMessage(
            {
              channel: 'xstarter:bridge:res',
              id: data.id,
              ...res,
            } satisfies BridgeResponseMessage,
            '*',
          );
        };

        // Host-side permission guard (first layer; Rust enforces second layer)
        if (!(data.method in METHOD_PERMISSION_MAP)) {
          respond({ ok: false, error: `Unsupported bridge method: ${data.method}` });
          return;
        }
        const neededPerm = METHOD_PERMISSION_MAP[data.method];
        if (neededPerm && !allowedPerms.has(neededPerm)) {
          const msg = `Permission denied: '${manifest.id}' did not declare '${neededPerm}'`;
          onToast(msg);
          respond({ ok: false, error: msg });
          return;
        }

        try {
          const result = await ipc.pluginBridgeCall(manifest.id, data.method, data.params ?? {});
          respond({ ok: true, result });
        } catch (err) {
          respond({
            ok: false,
            error: err instanceof Error ? err.message : String(err),
          });
        }
      }
    };

    window.addEventListener('message', handleMessage);
    return () => window.removeEventListener('message', handleMessage);
  }, [manifest, initialQuery, triggerId, resolvedTheme, language, onRequestClose, onToast]);

  return (
    <div className="sandbox-frame-wrapper">
      {error && <div className="sandbox-error">{error}</div>}
      <iframe
        ref={iframeRef}
        title={manifest.name}
        src={src}
        className="sandbox-iframe"
        sandbox="allow-scripts allow-forms"
        onError={() => setError(`Failed to load plugin view: ${src}`)}
      />
    </div>
  );
}
