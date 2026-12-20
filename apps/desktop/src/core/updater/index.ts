export interface UpdateReleaseInfo {
  version: string;
  notes: string;
  downloadUrl: string;
  publishedAt?: string;
}

export interface UpdatePlatformHint {
  os?: string;
  arch?: string;
}

export type UpdateCheckOutcome =
  | { status: 'unconfigured' }
  | { status: 'up-to-date'; currentVersion: string; latestVersion: string }
  | { status: 'available'; currentVersion: string; release: UpdateReleaseInfo }
  | { status: 'error'; message: string };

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

function pickGitHubPlatformAssetUrl(
  assets: unknown,
  platformHint?: UpdatePlatformHint,
): string | null {
  if (!Array.isArray(assets) || !platformHint?.os) return null;
  const os = platformHint.os.toLowerCase();
  const arch = (platformHint.arch ?? '').toLowerCase();

  const entries = assets
    .filter((a): a is Record<string, unknown> => Boolean(a) && typeof a === 'object')
    .map((a) => ({
      name: typeof a.name === 'string' ? a.name.toLowerCase() : '',
      url: typeof a.browser_download_url === 'string' ? a.browser_download_url : '',
    }))
    .filter((a) => a.name && a.url);

  if (os === 'macos' || os === 'darwin') {
    const isArm = arch.includes('aarch64') || arch.includes('arm64');
    const dmgs = entries.filter((a) => a.name.endsWith('.dmg'));
    const exact = dmgs.find((a) =>
      isArm
        ? a.name.includes('aarch64') || a.name.includes('arm64')
        : a.name.includes('x64') || a.name.includes('x86_64'),
    );
    return exact?.url ?? dmgs[0]?.url ?? null;
  }

  if (os === 'linux') {
    const debs = entries.filter((a) => a.name.endsWith('.deb'));
    return debs[0]?.url ?? null;
  }

  if (os === 'windows' || os === 'win32') {
    const installers = entries.filter(
      (a) => a.name.endsWith('.exe') || a.name.endsWith('.msi'),
    );
    return installers[0]?.url ?? null;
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

  const platformAssetUrl = pickGitHubPlatformAssetUrl(obj.assets, platformHint);
  const downloadUrl =
    platformAssetUrl ||
    (typeof obj.downloadUrl === 'string' && obj.downloadUrl) ||
    (typeof obj.url === 'string' && obj.url) ||
    (typeof obj.html_url === 'string' && obj.html_url) ||
    '';

  const publishedAt =
    (typeof obj.pub_date === 'string' && obj.pub_date) ||
    (typeof obj.published_at === 'string' && obj.published_at) ||
    undefined;

  return { version, notes, downloadUrl, publishedAt };
}

export async function checkForUpdates(
  currentVersion: string,
  feedUrl: string,
  platformHint?: UpdatePlatformHint,
): Promise<UpdateCheckOutcome> {
  const url = feedUrl.trim();
  if (!url) {
    return { status: 'unconfigured' };
  }
  if (!url.startsWith('https://') && !url.startsWith('http://')) {
    return { status: 'error', message: 'Invalid URL: must start with https:// or http://' };
  }

  try {
    const res = await fetch(url, {
      headers: { Accept: 'application/json' },
      signal: AbortSignal.timeout(10_000),
    });
    if (!res.ok) {
      return { status: 'error', message: `HTTP ${res.status} ${res.statusText}` };
    }
    const json: unknown = await res.json();
    const release = parseUpdateManifest(json, platformHint);
    if (!release) {
      return {
        status: 'error',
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
    };
  } catch (err) {
    return {
      status: 'error',
      message: err instanceof Error ? err.message : String(err),
    };
  }
}
