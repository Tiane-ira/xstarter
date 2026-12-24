import {
  compareSemver,
  isHostVersionCompatible,
  isPluginSupportedOnPlatform,
  type PluginRegistryEntry,
  type PluginRegistryIndex,
} from '@xstarter/plugin-sdk';

export const OFFICIAL_REGISTRY_URL =
  'https://tiane-ira.github.io/xstarter-plugin/registry/index.json';
export const FALLBACK_REGISTRY_URL =
  'https://cdn.jsdelivr.net/gh/Tiane-ira/xstarter-plugin@registry/registry/index.json';

const CACHE_KEY = 'xstarter:plugin-registry-cache:v1';
const CACHE_TTL_MS = 15 * 60 * 1000;
const FETCH_TIMEOUT_MS = 10_000;

interface CachedRegistryPayload {
  fetchedAt: number;
  sourceUrl: string;
  index: PluginRegistryIndex;
}

export interface RegistryFetchResult {
  index: PluginRegistryIndex;
  sourceUrl: string;
  fromCache: boolean;
  fetchedAt: number;
}

export type MarketplaceItemStatus =
  | 'not-installed'
  | 'installed'
  | 'update-available'
  | 'incompatible-platform'
  | 'incompatible-host';

export function isValidRegistryIndex(raw: unknown): raw is PluginRegistryIndex {
  if (!raw || typeof raw !== 'object') return false;
  const obj = raw as Record<string, unknown>;
  if (obj.schemaVersion !== 1 || !Array.isArray(obj.plugins)) return false;
  return obj.plugins.every(
    (p) =>
      p &&
      typeof p === 'object' &&
      typeof (p as Record<string, unknown>).id === 'string' &&
      typeof (p as Record<string, unknown>).version === 'string' &&
      typeof (p as Record<string, unknown>).downloadUrl === 'string' &&
      typeof (p as Record<string, unknown>).sha256 === 'string',
  );
}

export function buildDownloadUrls(rawUrl: string, mirrorPrefix?: string | null): string[] {
  const cleanUrl = rawUrl.trim();
  if (!cleanUrl) return [];
  const prefix = (mirrorPrefix ?? '').trim();
  if (!prefix || (!prefix.startsWith('https://') && !prefix.startsWith('http://'))) {
    return [cleanUrl];
  }
  const normalizedPrefix = prefix.endsWith('/') ? prefix : `${prefix}/`;
  const mirrored = `${normalizedPrefix}${cleanUrl}`;
  return mirrored === cleanUrl ? [cleanUrl] : [mirrored, cleanUrl];
}

export function diffNewPermissions(
  installedPermissions: readonly string[] | undefined,
  nextPermissions: readonly string[] | undefined,
): string[] {
  const existing = new Set(installedPermissions ?? []);
  return (nextPermissions ?? []).filter((p) => !existing.has(p));
}

export function getMarketplaceItemStatus(
  entry: PluginRegistryEntry,
  installedVersion: string | null | undefined,
  currentOs: string | null | undefined,
  currentHostVersion: string | null | undefined,
): MarketplaceItemStatus {
  if (!isPluginSupportedOnPlatform({ platforms: entry.platforms }, currentOs)) {
    return 'incompatible-platform';
  }
  if (!isHostVersionCompatible(entry.minHostVersion, currentHostVersion)) {
    return 'incompatible-host';
  }
  if (!installedVersion) {
    return 'not-installed';
  }
  if (compareSemver(entry.version, installedVersion) > 0) {
    return 'update-available';
  }
  return 'installed';
}

function readCache(): CachedRegistryPayload | null {
  try {
    if (typeof localStorage === 'undefined') return null;
    const raw = localStorage.getItem(CACHE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as CachedRegistryPayload;
    if (
      typeof parsed.fetchedAt !== 'number' ||
      Date.now() - parsed.fetchedAt > CACHE_TTL_MS ||
      !isValidRegistryIndex(parsed.index)
    ) {
      return null;
    }
    return parsed;
  } catch {
    return null;
  }
}

function writeCache(payload: CachedRegistryPayload): void {
  try {
    if (typeof localStorage === 'undefined') return;
    localStorage.setItem(CACHE_KEY, JSON.stringify(payload));
  } catch {
    // Ignore storage quota errors
  }
}

async function fetchJsonWithTimeout(url: string, signal?: AbortSignal): Promise<unknown> {
  const controller = new AbortController();
  const timer = globalThis.setTimeout(() => controller.abort(), FETCH_TIMEOUT_MS);
  const onAbort = () => controller.abort();
  signal?.addEventListener('abort', onAbort, { once: true });
  try {
    const res = await fetch(url, { cache: 'no-store', signal: controller.signal });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    return await res.json();
  } finally {
    globalThis.clearTimeout(timer);
    signal?.removeEventListener('abort', onAbort);
  }
}

export async function fetchPluginRegistry(options?: {
  forceRefresh?: boolean;
  customUrls?: string[];
  signal?: AbortSignal;
}): Promise<RegistryFetchResult> {
  if (!options?.forceRefresh) {
    const cached = readCache();
    if (cached) {
      return {
        index: cached.index,
        sourceUrl: cached.sourceUrl,
        fromCache: true,
        fetchedAt: cached.fetchedAt,
      };
    }
  }

  const candidateUrls = [
    ...(options?.customUrls ?? []).map((u) => u.trim()).filter(Boolean),
    OFFICIAL_REGISTRY_URL,
    FALLBACK_REGISTRY_URL,
  ].filter((url, idx, arr) => arr.indexOf(url) === idx);

  let lastError = 'No registry URL available';
  for (const url of candidateUrls) {
    try {
      const json = await fetchJsonWithTimeout(url, options?.signal);
      if (!isValidRegistryIndex(json)) {
        lastError = `${url}: invalid registry schema`;
        continue;
      }
      const fetchedAt = Date.now();
      writeCache({ fetchedAt, sourceUrl: url, index: json });
      return {
        index: json,
        sourceUrl: url,
        fromCache: false,
        fetchedAt,
      };
    } catch (err) {
      lastError = `${url}: ${err instanceof Error ? err.message : String(err)}`;
    }
  }

  throw new Error(`Failed to fetch plugin registry (${lastError})`);
}
