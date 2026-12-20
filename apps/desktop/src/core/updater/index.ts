export const DEFAULT_UPDATE_FEED_URL =
  'https://api.github.com/repos/Tiane-ira/xstarter/releases/latest';

export const DEFAULT_RELEASES_PAGE_URL = 'https://github.com/Tiane-ira/xstarter/releases';

export interface UpdateReleaseInfo {
  version: string;
  notes: string;
  downloadUrl: string;
  releasePageUrl?: string;
  assetName?: string;
  publishedAt?: string;
}

export interface UpdatePlatformHint {
  os?: string;
  arch?: string;
}

export type UpdateErrorCode =
  | 'invalid-url'
  | 'no-release'
  | 'rate-limit'
  | 'network'
  | 'http'
  | 'parse';

export type UpdateCheckOutcome =
  | { status: 'unconfigured' }
  | {
      status: 'up-to-date';
      currentVersion: string;
      latestVersion: string;
      releasePageUrl?: string;
    }
  | { status: 'available'; currentVersion: string; release: UpdateReleaseInfo }
  | { status: 'error'; code?: UpdateErrorCode; message: string };

export function resolveUpdateFeedUrl(feedUrl?: string): string {
  const trimmed = (feedUrl ?? '').trim();
  return trimmed || DEFAULT_UPDATE_FEED_URL;
}

/**
 * Compares two semver strings (strips optional leading 'v' and ignores build metadata).
 * Returns > 0 if a > b, < 0 if a < b, 0 if equal.
 */
export function compareSemver(a: string, b: string): number {
  const normalize = (v: string) => {
    const clean = v.trim().replace(/^v/i, '').split('+')[0] ?? '';
    const [core, pre] = clean.split('-');
    const nums = (core ?? '0.0.0').split('.').map((n) => Number.parseInt(n, 10) || 0);
    while (nums.length < 3) nums.push(0);
    return { nums, pre: pre ?? '' };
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
  return pa.pre.localeCompare(pb.pre);
}

interface MatchedAsset {
  name: string;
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
      url: typeof a.browser_download_url === 'string' ? a.browser_download_url : '',
    }))
    .filter((a) => a.name && a.url);

  if (os === 'macos' || os === 'darwin') {
    const dmgs = entries.filter((a) => a.lower.endsWith('.dmg'));
    const exact = dmgs.find((a) => matchesArch(a.lower, isArm));
    const chosen = exact ?? dmgs[0];
    return chosen ? { name: chosen.name, url: chosen.url } : null;
  }

  if (os === 'linux') {
    const debs = entries.filter((a) => a.lower.endsWith('.deb'));
    const exact = debs.find((a) => matchesArch(a.lower, isArm));
    const chosen = exact ?? debs[0];
    return chosen ? { name: chosen.name, url: chosen.url } : null;
  }

  if (os === 'windows' || os === 'win32') {
    const exes = entries.filter((a) => a.lower.endsWith('.exe'));
    const msis = entries.filter((a) => a.lower.endsWith('.msi'));
    const archExe =
      exes.find((a) => matchesArch(a.lower, isArm) && a.lower.includes('setup')) ??
      exes.find((a) => matchesArch(a.lower, isArm));
    const archMsi = msis.find((a) => matchesArch(a.lower, isArm));
    const chosen = archExe ?? exes[0] ?? archMsi ?? msis[0];
    return chosen ? { name: chosen.name, url: chosen.url } : null;
  }

  return null;
}

/**
 * Supports both GitHub Releases API JSON (`tag_name`, `body`, `html_url`, `published_at`, `assets`)
 * and standard update manifest JSON (`version`, `notes`, `url` / `downloadUrl`, `pub_date`).
 */
export function parseUpdateManifest(
  payload: unknown,
  platformHint?: UpdatePlatformHint,
): UpdateReleaseInfo | null {
  if (!payload || typeof payload !== 'object') return null;
  const obj = payload as Record<string, unknown>;

  const rawVersion =
    (typeof obj.version === 'string' && obj.version) ||
    (typeof obj.tag_name === 'string' && obj.tag_name) ||
    '';
  const version = rawVersion.trim().replace(/^v/i, '');
  if (!version) return null;

  const notes =
    (typeof obj.notes === 'string' && obj.notes) ||
    (typeof obj.body === 'string' && obj.body) ||
    '';

  const releasePageUrl =
    typeof obj.html_url === 'string' && obj.html_url.trim() ? obj.html_url.trim() : undefined;

  const platformAsset = pickGitHubPlatformAsset(obj.assets, platformHint);
  const downloadUrl =
    platformAsset?.url ||
    (typeof obj.downloadUrl === 'string' && obj.downloadUrl) ||
    (typeof obj.url === 'string' && obj.url) ||
    releasePageUrl ||
    '';

  const publishedAt =
    (typeof obj.pub_date === 'string' && obj.pub_date) ||
    (typeof obj.published_at === 'string' && obj.published_at) ||
    undefined;

  return {
    version,
    notes,
    downloadUrl,
    ...(releasePageUrl ? { releasePageUrl } : {}),
    ...(platformAsset?.name ? { assetName: platformAsset.name } : {}),
    publishedAt,
  };
}

export async function checkForUpdates(
  currentVersion: string,
  feedUrl?: string,
  platformHint?: UpdatePlatformHint,
): Promise<UpdateCheckOutcome> {
  const url = resolveUpdateFeedUrl(feedUrl);
  if (!url.startsWith('https://') && !url.startsWith('http://')) {
    return {
      status: 'error',
      code: 'invalid-url',
      message: 'Invalid URL: must start with https:// or http://',
    };
  }

  try {
    const res = await fetch(url, {
      headers: {
        Accept: 'application/vnd.github+json, application/json;q=0.9',
      },
      cache: 'no-store',
      signal: AbortSignal.timeout(10_000),
    });

    if (!res.ok) {
      if (res.status === 404) {
        return {
          status: 'error',
          code: 'no-release',
          message: `HTTP 404 ${res.statusText || 'Not Found'}`.trim(),
        };
      }
      if (res.status === 403 && res.headers.get('x-ratelimit-remaining') === '0') {
        return {
          status: 'error',
          code: 'rate-limit',
          message: 'GitHub API rate limit exceeded',
        };
      }
      return {
        status: 'error',
        code: 'http',
        message: `HTTP ${res.status} ${res.statusText}`.trim(),
      };
    }

    const json: unknown = await res.json();
    const release = parseUpdateManifest(json, platformHint);
    if (!release) {
      return {
        status: 'error',
        code: 'parse',
        message: 'Unrecognized update manifest format (missing version or tag_name)',
      };
    }

    if (compareSemver(release.version, currentVersion) > 0) {
      return { status: 'available', currentVersion, release };
    }
    return {
      status: 'up-to-date',
      currentVersion,
      latestVersion: release.version,
      releasePageUrl: release.releasePageUrl,
    };
  } catch (err) {
    return {
      status: 'error',
      code: 'network',
      message: err instanceof Error ? err.message : String(err),
    };
  }
}
