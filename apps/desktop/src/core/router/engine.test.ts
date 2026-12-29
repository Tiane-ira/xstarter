import { describe, expect, it, vi } from 'vitest';
import { DEFAULT_SETTINGS, type AppEntry } from '../ipc/client';
import type { UnifiedPluginRecord } from '../registry/types';
import { BUILTIN_PLUGINS } from '../../plugins';
import { routeSearchQuery } from './engine';

function makePlugins(
  overrides: Partial<Record<string, boolean>> = {},
  unsupportedIds: Set<string> = new Set(),
): UnifiedPluginRecord[] {
  const builtins: UnifiedPluginRecord[] = BUILTIN_PLUGINS.map((bp) => ({
    id: bp.manifest.id,
    sourceType: 'builtin',
    manifest: bp.manifest,
    builtin: bp,
    supportedOnCurrentPlatform: !unsupportedIds.has(bp.manifest.id),
    state: {
      pluginId: bp.manifest.id,
      enabled: overrides[bp.manifest.id] ?? true,
      customKeywords: [],
      config: { ...bp.defaultConfig },
      sourceType: 'builtin',
      installedAt: 0,
    },
  }));

  builtins.push({
    id: 'com.xstarter.json-formatter',
    sourceType: 'external',
    supportedOnCurrentPlatform: !unsupportedIds.has('com.xstarter.json-formatter'),
    manifest: {
      id: 'com.xstarter.json-formatter',
      name: 'JSON 格式化',
      version: '1.0.0',
      apiVersion: '1',
      description: '格式化 JSON',
      author: 'xstarter',
      platforms: ['windows', 'macos', 'linux'],
      modes: ['view'],
      entry: { view: 'index.html' },
      triggers: [
        {
          id: 'format',
          label: 'JSON 格式化',
          keywords: ['json'],
          regex: '^\\s*[{\\[][\\s\\S]*[}\\]]\\s*$',
          mode: 'view',
        },
      ],
      permissions: ['clipboard.write', 'storage'],
      settingsSchema: [],
    },
    state: {
      pluginId: 'com.xstarter.json-formatter',
      enabled: overrides['com.xstarter.json-formatter'] ?? true,
      customKeywords: ['fmt'],
      config: {},
      sourceType: 'external',
      installedAt: 1,
    },
  });

  return builtins;
}

const sampleApps: AppEntry[] = [
  {
    id: 'a1',
    name: '微信',
    keywords: 'wechat',
    execPath: 'C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\WeChat.lnk',
    targetPath: 'C:\\WeChat\\WeChat.exe',
    iconPath: 'C:\\Users\\demo\\AppData\\Local\\com.xstarter.app\\icons\\v2_wechat.png',
    source: 'start_menu',
    updatedAt: 0,
  },
  {
    id: 'a2',
    name: 'xstarter',
    keywords: 'launcher',
    execPath: 'E:\\app\\xstarter\\xstarter.exe',
    iconPath: 'C:\\Users\\demo\\AppData\\Local\\com.xstarter.app\\icons\\v2_xstarter.png',
    source: 'custom_dir',
    updatedAt: 0,
  },
];

describe('routeSearchQuery', () => {
  const baseArgs = () => ({
    apps: sampleApps,
    usageMap: new Map(),
    settings: DEFAULT_SETTINGS,
    showToast: vi.fn(),
    hideWindow: vi.fn(async () => {}),
    openPluginView: vi.fn(),
    openSettings: vi.fn(),
  });

  it('routes math expressions to calculator inline result', () => {
    const res = routeSearchQuery({
      ...baseArgs(),
      query: '12 * 8',
      plugins: makePlugins(),
    });
    expect(res[0]?.pluginId).toBe('builtin.calculator');
    expect(res[0]?.title).toBe('= 96');
  });

  it('respects disabled plugins', () => {
    const res = routeSearchQuery({
      ...baseArgs(),
      query: '12 * 8',
      plugins: makePlugins({ 'builtin.calculator': false }),
    });
    expect(res.some((r) => r.pluginId === 'builtin.calculator')).toBe(false);
  });

  it('triggers external plugin via manifest regex and custom alias', () => {
    const regexRes = routeSearchQuery({
      ...baseArgs(),
      query: '{"hello": "world"}',
      plugins: makePlugins(),
    });
    expect(regexRes[0]?.pluginId).toBe('com.xstarter.json-formatter');
    expect(regexRes[0]?.kind).toBe('enter-view');

    const aliasRes = routeSearchQuery({
      ...baseArgs(),
      query: 'fmt',
      plugins: makePlugins(),
    });
    expect(aliasRes.some((r) => r.pluginId === 'com.xstarter.json-formatter')).toBe(true);
  });

  it('routes Chinese Pinyin initials to Application plugin and web search prefixes', () => {
    const appRes = routeSearchQuery({
      ...baseArgs(),
      query: 'wx',
      plugins: makePlugins(),
    });
    expect(appRes[0]?.title).toBe('微信');

    const webRes = routeSearchQuery({
      ...baseArgs(),
      query: 'gh tauri',
      plugins: makePlugins(),
    });
    expect(webRes[0]?.pluginId).toBe('builtin.web-search');
  });

  it('never routes plugins marked unsupported on the current platform', () => {
    const res = routeSearchQuery({
      ...baseArgs(),
      query: '{"hello": "world"}',
      plugins: makePlugins({}, new Set(['com.xstarter.json-formatter'])),
    });
    expect(res.some((r) => r.pluginId === 'com.xstarter.json-formatter')).toBe(false);
  });

  it('uses macOS Trash terminology when platformOs is macos', () => {
    const macRes = routeSearchQuery({
      ...baseArgs(),
      platformOs: 'macos',
      query: 'trash',
      plugins: makePlugins(),
    });
    expect(macRes.find((r) => r.id === 'sys:empty_trash')?.title).toBe('清倒废纸篓');
  });

  it('exposes iconPath and hover launch path tooltip for application items', () => {
    const lnkRes = routeSearchQuery({
      ...baseArgs(),
      query: 'wx',
      plugins: makePlugins(),
    });
    expect(lnkRes[0]?.iconPath).toBe(
      'C:\\Users\\demo\\AppData\\Local\\com.xstarter.app\\icons\\v2_wechat.png',
    );
    expect(lnkRes[0]?.tooltip).toBe('C:\\WeChat\\WeChat.exe');

    const exeRes = routeSearchQuery({
      ...baseArgs(),
      query: 'xstarter',
      plugins: makePlugins(),
    });
    expect(exeRes[0]?.iconPath).toBe(
      'C:\\Users\\demo\\AppData\\Local\\com.xstarter.app\\icons\\v2_xstarter.png',
    );
    expect(exeRes[0]?.tooltip).toBe('E:\\app\\xstarter\\xstarter.exe');
  });

  it('excludes hidden application entries from search and frequent lists', () => {
    const appsWithHidden: AppEntry[] = [
      { ...sampleApps[0]!, hidden: true },
      sampleApps[1]!,
    ];
    const searchRes = routeSearchQuery({
      ...baseArgs(),
      apps: appsWithHidden,
      query: 'wx',
      plugins: makePlugins(),
    });
    expect(searchRes.some((r) => r.id === 'app:a1')).toBe(false);

    const recentRes = routeSearchQuery({
      ...baseArgs(),
      apps: appsWithHidden,
      usageMap: new Map([
        ['app:a1', { itemKey: 'app:a1', pluginId: 'builtin.application', launchCount: 10, lastUsedAt: Date.now() }],
      ]),
      query: '',
      plugins: makePlugins(),
    });
    expect(recentRes.some((r) => r.id === 'recent:a1')).toBe(false);
  });
});
