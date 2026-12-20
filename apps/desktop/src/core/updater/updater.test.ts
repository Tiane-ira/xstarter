import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  checkForUpdates,
  compareSemver,
  formatFileSize,
  OFFICIAL_UPDATE_FEED_URL,
  parseGitHubRelease,
} from './index';

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('updater semver and GitHub Releases parsing', () => {
  it('compares semantic versions accurately including numeric prerelease segments', () => {
    expect(compareSemver('0.2.0', '0.1.0')).toBeGreaterThan(0);
    expect(compareSemver('v1.0.0', '1.0.0')).toBe(0);
    expect(compareSemver('1.0.0', '1.0.0-beta.1')).toBeGreaterThan(0);
    expect(compareSemver('0.1.9', '0.1.10')).toBeLessThan(0);
    expect(compareSemver('1.0.0-beta.10', '1.0.0-beta.2')).toBeGreaterThan(0);
    expect(compareSemver('1.0.0-alpha.1', '1.0.0-alpha.beta')).toBeLessThan(0);
  });

  it('formats file sizes cleanly', () => {
    expect(formatFileSize(0)).toBeNull();
    expect(formatFileSize(512)).toBe('512 B');
    expect(formatFileSize(1536)).toBe('1.5 KB');
    expect(formatFileSize(8.4 * 1024 * 1024)).toBe('8.4 MB');
  });

  it('parses GitHub Releases API payload and strips non-HTTP URLs', () => {
    const gh = parseGitHubRelease({
      tag_name: 'v0.3.0',
      body: 'Bug fixes and improvements',
      html_url: 'https://github.com/Tiane-ira/xstarter/releases/tag/v0.3.0',
      published_at: '2026-12-20T00:00:00Z',
    });
    expect(gh).toEqual({
      version: '0.3.0',
      notes: 'Bug fixes and improvements',
      downloadUrl: 'https://github.com/Tiane-ira/xstarter/releases/tag/v0.3.0',
      releasePageUrl: 'https://github.com/Tiane-ira/xstarter/releases/tag/v0.3.0',
      publishedAt: '2026-12-20T00:00:00Z',
    });

    const unsafe = parseGitHubRelease({
      tag_name: 'v0.4.0',
      html_url: 'javascript:alert(1)',
      assets: [{ name: 'bad.exe', browser_download_url: 'file:///C:/Windows/calc.exe' }],
    });
    expect(unsafe?.downloadUrl).toBe('');
    expect(unsafe?.releasePageUrl).toBeUndefined();
  });

  it('picks matching GitHub Release asset with size for Windows, macOS arm64, and Linux', () => {
    const releasePayload = {
      tag_name: 'v0.5.0',
      body: 'Cross-platform release',
      html_url: 'https://github.com/Tiane-ira/xstarter/releases/tag/v0.5.0',
      assets: [
        {
          name: 'xstarter_0.5.0_x64_en-US.msi',
          size: 9_100_000,
          browser_download_url:
            'https://github.com/Tiane-ira/xstarter/releases/download/v0.5.0/xstarter_0.5.0_x64_en-US.msi',
        },
        {
          name: 'xstarter_0.5.0_aarch64.dmg',
          size: 11_200_000,
          browser_download_url:
            'https://github.com/Tiane-ira/xstarter/releases/download/v0.5.0/xstarter_0.5.0_aarch64.dmg',
        },
        {
          name: 'xstarter_0.5.0_amd64.deb',
          size: 7_500_000,
          browser_download_url:
            'https://github.com/Tiane-ira/xstarter/releases/download/v0.5.0/xstarter_0.5.0_amd64.deb',
        },
        {
          name: 'xstarter_0.5.0_x64-setup.exe',
          size: 8_400_000,
          browser_download_url:
            'https://github.com/Tiane-ira/xstarter/releases/download/v0.5.0/xstarter_0.5.0_x64-setup.exe',
        },
      ],
    };

    const mac = parseGitHubRelease(releasePayload, { os: 'macos', arch: 'aarch64' });
    expect(mac?.downloadUrl).toContain('aarch64.dmg');
    expect(mac?.assetName).toBe('xstarter_0.5.0_aarch64.dmg');
    expect(mac?.assetSize).toBe(11_200_000);

    const linux = parseGitHubRelease(releasePayload, { os: 'linux', arch: 'x86_64' });
    expect(linux?.downloadUrl).toContain('amd64.deb');
    expect(linux?.assetName).toBe('xstarter_0.5.0_amd64.deb');

    // Should prefer NSIS -setup.exe over .msi even when .msi appears earlier in assets
    const win = parseGitHubRelease(releasePayload, { os: 'windows', arch: 'x86_64' });
    expect(win?.downloadUrl).toContain('x64-setup.exe');
    expect(win?.assetName).toBe('xstarter_0.5.0_x64-setup.exe');
    expect(win?.assetSize).toBe(8_400_000);
  });

  it('fetches official GitHub Releases API and classifies 404, rate-limit, and invalid JSON', async () => {
    const mockFetch = vi
      .fn()
      .mockResolvedValue(new Response('', { status: 404, statusText: 'Not Found' }));
    vi.stubGlobal('fetch', mockFetch);

    const noRelease = await checkForUpdates('0.1.0');
    expect(mockFetch).toHaveBeenCalledWith(OFFICIAL_UPDATE_FEED_URL, expect.any(Object));
    expect(noRelease.status).toBe('error');
    if (noRelease.status === 'error') {
      expect(noRelease.code).toBe('no-release');
    }

    const futureReset = Math.floor(Date.now() / 1000) + 180;
    vi.stubGlobal(
      'fetch',
      vi.fn().mockResolvedValue(
        new Response('', {
          status: 403,
          statusText: 'Forbidden',
          headers: {
            'x-ratelimit-remaining': '0',
            'x-ratelimit-reset': String(futureReset),
          },
        }),
      ),
    );
    const rateLimited = await checkForUpdates('0.1.0');
    expect(rateLimited.status).toBe('error');
    if (rateLimited.status === 'error') {
      expect(rateLimited.code).toBe('rate-limit');
      expect(rateLimited.retryAfterSec).toBeGreaterThan(0);
    }

    vi.stubGlobal(
      'fetch',
      vi.fn().mockResolvedValue(
        new Response('<html>captive portal</html>', {
          status: 200,
          headers: { 'content-type': 'text/html' },
        }),
      ),
    );
    const nonJson = await checkForUpdates('0.1.0');
    expect(nonJson.status).toBe('error');
    if (nonJson.status === 'error') {
      expect(nonJson.code).toBe('parse');
    }
  });
});
