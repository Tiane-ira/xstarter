export const DEFAULT_REPO_URL = 'https://github.com/Tiane-ira/xstarter';
export const DEFAULT_ISSUES_URL = `${DEFAULT_REPO_URL}/issues`;
export const DEFAULT_RELEASES_PAGE_URL = `${DEFAULT_REPO_URL}/releases`;
export const OFFICIAL_UPDATE_FEED_URL =
  'https://api.github.com/repos/Tiane-ira/xstarter/releases/latest';

const REQUEST_TIMEOUT_MS = 10_000;

export interface UpdateReleaseInfo {
  version: string;
  notes: string;
  downloadUrl: string;
  releasePageUrl?: string;
  assetName?: string;
  assetSize?: number;
  publishedAt?: string;
}

export interface UpdatePlatformHint {
  os?: string;
  arch?: string;
}

export type UpdateErrorCode = 'no-release' | 'rate-limit' | 'timeout' | 'network' | 'http' | 'parse';

export type UpdateCheckOutcome =
  | {
      status: 'up-to-date';
      currentVersion: string;
      latestVersion: string;
      releasePageUrl?: string;
      checkedAt: number;
    }
  | { status: 'available'; currentVersion: string; release: UpdateReleaseInfo; checkedAt: number }
  | {
      status: 'error';
      code?: UpdateErrorCode;
      message: string;
      retryAfterSec?: number;
      checkedAt: number;
    };

export function sanitizeHttpUrl(raw: unknown): string | undefined {
  if (typeof raw !== 'string') return undefined;
  const trimmed = raw.trim();
  if (!trimmed) return undefined;
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') return undefined;
    if (!parsed.hostname) return undefined;
    return parsed.href;
  } catch {
    return undefined;
  }
}

export function formatFileSize(bytes?: number): string | null {
  if (typeof bytes !== 'number' || !Number.isFinite(bytes) || bytes <= 0) return null;
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb.toFixed(1)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}

/**
 * Compares two SemVer 2.0 strings (strips optional leading 'v' and ignores build metadata).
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
  if (!pa.pre) return 1; // stable > prerelease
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

interface MatchedAsset {
  name: string;
  size?: number;
  url: string;
}

function matchesArch(fileName: string, isArm: boolean): boolean {
  const lower = fileName.toLowerCase();
  if (isArm) {
    return lower.includes('aarch64') || lower.includes('arm64');
  }
  return lower.includes('x64') || lower.includes('x86_64') || lower.includes('amd64');
}

function pickGitHubPlatformAsset(
  assets: unknown,
  platformHint?: UpdatePlatformHint,
): MatchedAsset | null {
  if (!Array.isArray(assets) || !platformHint?.os) return null;
  const os = platformHint.os.toLowerCase();
  const arch = (platformHint.arch ?? '').toLowerCase();
  const isArm = arch.includes('aarch64') || arch.includes('arm64');

  const entries = assets
    .filter((a): a is Record<string, unknown> => Boolean(a) && typeof a === 'object')
    .map((a) => ({
      name: typeof a.name === 'string' ? a.name : '',
      lower: typeof a.name === 'string' ? a.name.toLowerCase() : '',
      url: sanitizeHttpUrl(a.browser_download_url) ?? '',
      size: typeof a.size === 'number' && a.size > 0 ? a.size : undefined,
    }))
    .filter((a) => a.name && a.url);

  const pickByExt = (exts: string[]) => {
    for (const ext of exts) {
      const matched = entries.filter((a) => a.lower.endsWith(ext));
      if (matched.length === 0) continue;
      const exact = matched.find((a) => matchesArch(a.lower, isArm));
      const chosen = exact ?? matched[0];
      if (chosen) return { name: chosen.name, size: chosen.size, url: chosen.url };
    }
    return null;
  };

  if (os === 'macos' || os === 'darwin') {
    return pickByExt(['.dmg']);
  }

  if (os === 'linux') {
    return pickByExt(['.deb', '.appimage', '.rpm']);
  }

  if (os === 'windows' || os === 'win32') {
    const exes = entries.filter((a) => a.lower.endsWith('.exe'));
    const msis = entries.filter((a) => a.lower.endsWith('.msi'));
    const archExe =
      exes.find((a) => matchesArch(a.lower, isArm) && a.lower.includes('setup')) ??
      exes.find((a) => matchesArch(a.lower, isArm));
    const archMsi = msis.find((a) => matchesArch(a.lower, isArm));
    const chosen = archExe ?? exes[0] ?? archMsi ?? msis[0];
    return chosen ? { name: chosen.name, size: chosen.size, url: chosen.url } : null;
  }

  return null;
}

/**
 * Parses a GitHub Releases API response (`tag_name`, `body`, `html_url`, `published_at`, `assets`).
 */
export function parseGitHubRelease(
  payload: unknown,
  platformHint?: UpdatePlatformHint,
): UpdateReleaseInfo | null {
  if (!payload || typeof payload !== 'object') return null;
  const obj = payload as Record<string, unknown>;

  const rawVersion = typeof obj.tag_name === 'string' ? obj.tag_name : '';
  const version = rawVersion.trim().replace(/^v/i, '');
  if (!version) return null;

  const notes = typeof obj.body === 'string' ? obj.body : '';
  const releasePageUrl = sanitizeHttpUrl(obj.html_url);
  const platformAsset = pickGitHubPlatformAsset(obj.assets, platformHint);
  const downloadUrl = platformAsset?.url || releasePageUrl || '';
  const publishedAt = typeof obj.published_at === 'string' ? obj.published_at : undefined;

  return {
    version,
    notes,
    downloadUrl,
    ...(releasePageUrl ? { releasePageUrl } : {}),
    ...(platformAsset?.name ? { assetName: platformAsset.name } : {}),
    ...(platformAsset?.size ? { assetSize: platformAsset.size } : {}),
    publishedAt,
  };
}

function parseRetryAfterSeconds(headers: Headers): number | undefined {
  const retryAfter = headers.get('retry-after');
  if (retryAfter) {
    const secs = Number.parseInt(retryAfter, 10);
    if (Number.isFinite(secs) && secs > 0) return secs;
  }
  const reset = headers.get('x-ratelimit-reset');
  if (reset) {
    const resetUnixSec = Number.parseInt(reset, 10);
    if (Number.isFinite(resetUnixSec) && resetUnixSec > 0) {
      const diff = resetUnixSec - Math.floor(Date.now() / 1000);
      if (diff > 0) return diff;
    }
  }
  return undefined;
}

export async function checkForUpdates(
  currentVersion: string,
  platformHint?: UpdatePlatformHint,
  externalSignal?: AbortSignal,
): Promise<UpdateCheckOutcome> {
  const controller = new AbortController();
  let timedOut = false;
  const timeoutId = globalThis.setTimeout(() => {
    timedOut = true;
    controller.abort();
  }, REQUEST_TIMEOUT_MS);

  const onExternalAbort = () => controller.abort();
  if (externalSignal) {
    if (externalSignal.aborted) {
      controller.abort();
    } else {
      externalSignal.addEventListener('abort', onExternalAbort, { once: true });
    }
  }

  try {
    const res = await fetch(OFFICIAL_UPDATE_FEED_URL, {
      headers: {
        Accept: 'application/vnd.github+json',
      },
      cache: 'no-store',
      signal: controller.signal,
    });

    if (!res.ok) {
      if (res.status === 404) {
        return {
          status: 'error',
          code: 'no-release',
          message: `HTTP 404 ${res.statusText || 'Not Found'}`.trim(),
          checkedAt: Date.now(),
        };
      }
      if (
        res.status === 429 ||
        (res.status === 403 && res.headers.get('x-ratelimit-remaining') === '0')
      ) {
        return {
          status: 'error',
          code: 'rate-limit',
          message: 'GitHub API rate limit exceeded',
          retryAfterSec: parseRetryAfterSeconds(res.headers),
          checkedAt: Date.now(),
        };
      }
      return {
        status: 'error',
        code: 'http',
        message: `HTTP ${res.status} ${res.statusText}`.trim(),
        checkedAt: Date.now(),
      };
    }

    let json: unknown;
    try {
      json = await res.json();
    } catch {
      return {
        status: 'error',
        code: 'parse',
        message: 'Invalid JSON response from GitHub Releases API',
        checkedAt: Date.now(),
      };
    }

    const release = parseGitHubRelease(json, platformHint);
    if (!release) {
      return {
        status: 'error',
        code: 'parse',
        message: 'Unrecognized release response (missing tag_name)',
        checkedAt: Date.now(),
      };
    }

    const doneAt = Date.now();
    if (compareSemver(release.version, currentVersion) > 0) {
      return { status: 'available', currentVersion, release, checkedAt: doneAt };
    }
    return {
      status: 'up-to-date',
      currentVersion,
      latestVersion: release.version,
      releasePageUrl: release.releasePageUrl,
      checkedAt: doneAt,
    };
  } catch (err) {
    if (timedOut) {
      return {
        status: 'error',
        code: 'timeout',
        message: 'Request timed out',
        checkedAt: Date.now(),
      };
    }
    return {
      status: 'error',
      code: 'network',
      message: err instanceof Error ? err.message : String(err),
      checkedAt: Date.now(),
    };
  } finally {
    globalThis.clearTimeout(timeoutId);
    externalSignal?.removeEventListener('abort', onExternalAbort);
  }
}
