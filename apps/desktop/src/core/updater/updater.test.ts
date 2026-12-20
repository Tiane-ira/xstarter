import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  checkForUpdates,
  compareSemver,
  DEFAULT_UPDATE_FEED_URL,
  parseUpdateManifest,
  resolveUpdateFeedUrl,
} from './index';

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('updater semver and manifest parsing', () => {
  it('compares semantic versions accurately', () => {
    expect(compareSemver('0.2.0', '0.1.0')).toBeGreaterThan(0);
    expect(compareSemver('v1.0.0', '1.0.0')).toBe(0);
    expect(compareSemver('1.0.0', '1.0.0-beta.1')).toBeGreaterThan(0);
    expect(compareSemver('0.1.9', '0.1.10')).toBeLessThan(0);
  });

  it('falls back to official GitHub Releases feed when feed URL is blank', () => {
    expect(resolveUpdateFeedUrl('')).toBe(DEFAULT_UPDATE_FEED_URL);
    expect(resolveUpdateFeedUrl('   ')).toBe(DEFAULT_UPDATE_FEED_URL);
    expect(resolveUpdateFeedUrl(undefined)).toBe(DEFAULT_UPDATE_FEED_URL);
    expect(resolveUpdateFeedUrl('https://custom.example/latest.json')).toBe(
      'https://custom.example/latest.json',
    );
  });

  it('parses both GitHub Releases API and custom update manifests', () => {
    const gh = parseUpdateManifest({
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

    const custom = parseUpdateManifest({
      version: '0.4.0',
      notes: 'New plugin API',
      url: 'https://downloads.example.com/xstarter-0.4.0.msi',
    });
    expect(custom?.version).toBe('0.4.0');
    expect(custom?.downloadUrl).toBe('https://downloads.example.com/xstarter-0.4.0.msi');
  });

  it('picks matching GitHub Release asset for Windows, macOS arm64, and Linux deb', () => {
    const releasePayload = {
      tag_name: 'v0.5.0',
      body: 'Cross-platform release',
      html_url: 'https://github.com/Tiane-ira/xstarter/releases/tag/v0.5.0',
      assets: [
        {
          name: 'xstarter_0.5.0_x64_en-US.msi',
          browser_download_url:
            'https://github.com/Tiane-ira/xstarter/releases/download/v0.5.0/xstarter_0.5.0_x64_en-US.msi',
        },
        {
          name: 'xstarter_0.5.0_aarch64.dmg',
          browser_download_url:
            'https://github.com/Tiane-ira/xstarter/releases/download/v0.5.0/xstarter_0.5.0_aarch64.dmg',
        },
        {
          name: 'xstarter_0.5.0_amd64.deb',
          browser_download_url:
            'https://github.com/Tiane-ira/xstarter/releases/download/v0.5.0/xstarter_0.5.0_amd64.deb',
        },
        {
          name: 'xstarter_0.5.0_x64-setup.exe',
          browser_download_url:
            'https://github.com/Tiane-ira/xstarter/releases/download/v0.5.0/xstarter_0.5.0_x64-setup.exe',
        },
      ],
    };

    const mac = parseUpdateManifest(releasePayload, { os: 'macos', arch: 'aarch64' });
    expect(mac?.downloadUrl).toContain('aarch64.dmg');
    expect(mac?.assetName).toBe('xstarter_0.5.0_aarch64.dmg');
    expect(mac?.releasePageUrl).toBe('https://github.com/Tiane-ira/xstarter/releases/tag/v0.5.0');

    const linux = parseUpdateManifest(releasePayload, { os: 'linux', arch: 'x86_64' });
    expect(linux?.downloadUrl).toContain('amd64.deb');
    expect(linux?.assetName).toBe('xstarter_0.5.0_amd64.deb');

    // Should prefer NSIS -setup.exe over .msi even when .msi appears earlier in assets
    const win = parseUpdateManifest(releasePayload, { os: 'windows', arch: 'x86_64' });
    expect(win?.downloadUrl).toContain('x64-setup.exe');
    expect(win?.assetName).toBe('xstarter_0.5.0_x64-setup.exe');
  });

  it('classifies HTTP 404 as no-release and rate-limit 403 as rate-limit', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn().mockResolvedValue(new Response('', { status: 404, statusText: 'Not Found' })),
    );
    const noRelease = await checkForUpdates('0.1.0', '');
    expect(noRelease.status).toBe('error');
    if (noRelease.status === 'error') {
      expect(noRelease.code).toBe('no-release');
    }

    vi.stubGlobal(
      'fetch',
      vi.fn().mockResolvedValue(
        new Response('', {
          status: 403,
          statusText: 'Forbidden',
          headers: { 'x-ratelimit-remaining': '0' },
        }),
      ),
    );
    const rateLimited = await checkForUpdates('0.1.0', '');
    expect(rateLimited.status).toBe('error');
    if (rateLimited.status === 'error') {
      expect(rateLimited.code).toBe('rate-limit');
    }
  });
});
