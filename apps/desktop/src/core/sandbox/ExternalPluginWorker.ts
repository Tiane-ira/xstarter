import type { InlineResultItem, PluginManifest } from '@xstarter/plugin-sdk';
import { ipc, isTauriEnv } from '../ipc/client';
import { buildExternalPluginUrl } from './PluginSandboxFrame';

interface WorkerSession {
  worker: Worker;
  pluginId: string;
  blobUrl?: string;
}

const sessions = new Map<string, WorkerSession>();

async function spawnWorkerSession(manifest: PluginManifest): Promise<WorkerSession | null> {
  if (!manifest.entry?.worker) return null;

  // Prefer Blob URL via Tauri IPC so WKWebView (macOS) and WebKitGTK (Linux)
  // do not block module workers across custom `xplugin://` origins.
  if (isTauriEnv()) {
    try {
      const source = await ipc.readPluginWorkerScript(manifest.id);
      const blob = new Blob([source], { type: 'text/javascript' });
      const blobUrl = URL.createObjectURL(blob);
      const worker = new Worker(blobUrl, { type: 'module' });
      return { worker, pluginId: manifest.id, blobUrl };
    } catch {
      // Fallback to custom protocol URL below
    }
  }

  try {
    const workerUrl = buildExternalPluginUrl(manifest.id, manifest.entry.worker);
    const worker = new Worker(workerUrl, { type: 'module' });
    return { worker, pluginId: manifest.id };
  } catch {
    return null;
  }
}

function disposeSession(session: WorkerSession): void {
  session.worker.terminate();
  if (session.blobUrl) {
    URL.revokeObjectURL(session.blobUrl);
  }
}

/**
 * Executes an external plugin's `entry.worker` inline query in an isolated Web Worker
 * with a strict timeout fuse so a slow plugin can never block the main search bar.
 */
export async function queryExternalPluginWorker(
  manifest: PluginManifest,
  query: string,
  timeoutMs = 300,
): Promise<InlineResultItem[]> {
  if (!manifest.entry?.worker) return [];

  let session = sessions.get(manifest.id);
  if (!session) {
    const created = await spawnWorkerSession(manifest);
    if (!created) return [];
    session = created;
    sessions.set(manifest.id, session);
  }

  const reqId = `wq_${Date.now()}_${Math.random().toString(36).slice(2, 8)}`;

  return new Promise<InlineResultItem[]>((resolve) => {
    const currentSession = session!;
    const activeWorker = currentSession.worker;
    const timer = setTimeout(() => {
      activeWorker.removeEventListener('message', onMsg);
      // Terminate hung worker so next query gets a clean slate
      disposeSession(currentSession);
      sessions.delete(manifest.id);
      resolve([]);
    }, timeoutMs);

    const onMsg = (ev: MessageEvent) => {
      if (ev.data?.id !== reqId) return;
      clearTimeout(timer);
      activeWorker.removeEventListener('message', onMsg);
      resolve(Array.isArray(ev.data.items) ? ev.data.items : []);
    };

    activeWorker.addEventListener('message', onMsg);
    activeWorker.postMessage({ id: reqId, type: 'query', query });
  });
}

export function terminateExternalPluginWorker(pluginId: string): void {
  const session = sessions.get(pluginId);
  if (session) {
    disposeSession(session);
    sessions.delete(pluginId);
  }
}
