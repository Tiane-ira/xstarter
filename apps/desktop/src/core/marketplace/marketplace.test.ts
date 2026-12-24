import { describe, expect, it } from 'vitest';
import type { PluginRegistryEntry } from '@xstarter/plugin-sdk';
import {
  buildDownloadUrls,
  diffNewPermissions,
  getMarketplaceItemStatus,
  isValidRegistryIndex,
} from './index';

const sampleEntry: PluginRegistryEntry = {
  id: 'com.xstarter.json-formatter',
  slug: 'json-formatter',
  name: 'JSON Formatter',
  description: 'Format JSON',
  author: 'Tiane-ira',
  version: '1.2.0',
  apiVersion: '1',
  minHostVersion: '0.1.0',
  platforms: ['windows', 'macos', 'linux'],
  modes: ['view'],
  permissions: ['clipboard.read', 'clipboard.write', 'storage'],
  downloadUrl: 'https://github.com/Tiane-ira/xstarter-plugin/releases/download/json-formatter@1.2.0/json-formatter-1.2.0.xplugin',
  sha256: 'a'.repeat(64),
  size: 12345,
  publishedAt: '2026-12-24T00:00:00Z',
};

describe('marketplace helpers', () => {
  it('validates registry schema v1', () => {
    expect(
      isValidRegistryIndex({
        schemaVersion: 1,
        generatedAt: '2026-12-24T00:00:00Z',
        repository: 'https://github.com/Tiane-ira/xstarter-plugin',
        plugins: [sampleEntry],
      }),
    ).toBe(true);
    expect(isValidRegistryIndex({ schemaVersion: 2, plugins: [] })).toBe(false);
  });

  it('builds mirrored primary URL with original fallback', () => {
    expect(buildDownloadUrls('https://github.com/a/b.xplugin', '')).toEqual([
      'https://github.com/a/b.xplugin',
    ]);
    expect(buildDownloadUrls('https://github.com/a/b.xplugin', 'https://ghproxy.net')).toEqual([
      'https://ghproxy.net/https://github.com/a/b.xplugin',
      'https://github.com/a/b.xplugin',
    ]);
  });

  it('computes newly requested permissions for upgrades', () => {
    expect(diffNewPermissions(['storage'], ['storage', 'clipboard.read', 'shell.open'])).toEqual([
      'clipboard.read',
      'shell.open',
    ]);
    expect(diffNewPermissions(['storage', 'clipboard.read'], ['storage'])).toEqual([]);
  });

  it('evaluates installation, update, platform, and minHostVersion status', () => {
    expect(getMarketplaceItemStatus(sampleEntry, null, 'windows', '0.2.0')).toBe('not-installed');
    expect(getMarketplaceItemStatus(sampleEntry, '1.2.0', 'windows', '0.2.0')).toBe('installed');
    expect(getMarketplaceItemStatus(sampleEntry, '1.1.0', 'windows', '0.2.0')).toBe('update-available');
    expect(getMarketplaceItemStatus(sampleEntry, null, 'windows', '0.0.1')).toBe('incompatible-host');
    expect(
      getMarketplaceItemStatus({ ...sampleEntry, platforms: ['macos'] }, null, 'windows', '0.2.0'),
    ).toBe('incompatible-platform');
  });
});
