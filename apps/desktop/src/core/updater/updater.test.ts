import { describe, expect, it } from 'vitest';
import { compareSemver, parseUpdateManifest } from './index';

describe('updater semver and manifest parsing', () => {
  it('compares semantic versions accurately', () => {
    expect(compareSemver('0.2.0', '0.1.0')).toBeGreaterThan(0);
    expect(compareSemver('v1.0.0', '1.0.0')).toBe(0);
    expect(compareSemver('1.0.0', '1.0.0-beta.1')).toBeGreaterThan(0);
    expect(compareSemver('0.1.9', '0.1.10')).toBeLessThan(0);
  });

  it('parses both GitHub Releases API and custom update manifests', () => {
    const gh = parseUpdateManifest({
      tag_name: 'v0.3.0',
      body: 'Bug fixes and improvements',
      html_url: 'https://github.com/example/xstarter/releases/tag/v0.3.0',
      published_at: '2026-12-20T00:00:00Z',
    });
    expect(gh).toEqual({
      version: '0.3.0',
      notes: 'Bug fixes and improvements',
      downloadUrl: 'https://github.com/example/xstarter/releases/tag/v0.3.0',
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

  it('picks matching GitHub Release asset for macOS arm64 and Linux deb', () => {
    const releasePayload = {
      tag_name: 'v0.5.0',
      body: 'Cross-platform release',
      html_url: 'https://github.com/example/xstarter/releases/tag/v0.5.0',
      assets: [
        {
          name: 'xstarter_0.5.0_aarch64.dmg',
          browser_download_url: 'https://github.com/example/xstarter/releases/download/v0.5.0/xstarter_0.5.0_aarch64.dmg',
        },
        {
          name: 'xstarter_0.5.0_amd64.deb',
          browser_download_url: 'https://github.com/example/xstarter/releases/download/v0.5.0/xstarter_0.5.0_amd64.deb',
        },
        {
          name: 'xstarter_0.5.0_x64-setup.exe',
          browser_download_url: 'https://github.com/example/xstarter/releases/download/v0.5.0/xstarter_0.5.0_x64-setup.exe',
        },
      ],
    };

    expect(
      parseUpdateManifest(releasePayload, { os: 'macos', arch: 'aarch64' })?.downloadUrl,
    ).toContain('aarch64.dmg');
    expect(
      parseUpdateManifest(releasePayload, { os: 'linux', arch: 'x86_64' })?.downloadUrl,
    ).toContain('amd64.deb');
    expect(
      parseUpdateManifest(releasePayload, { os: 'windows', arch: 'x86_64' })?.downloadUrl,
    ).toContain('setup.exe');
  });
});
