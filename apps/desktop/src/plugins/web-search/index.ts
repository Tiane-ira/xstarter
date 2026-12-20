import { createElement } from 'react';
import { ipc } from '../../core/ipc/client';
import type { BuiltinPluginDefinition, LauncherActionItem } from '../../core/registry/types';
import { WebSearchSettings } from './WebSearchSettings';

export interface WebSearchEngine {
  id: string;
  name: string;
  keyword: string;
  urlTemplate: string;
}

export const DEFAULT_SEARCH_ENGINES: WebSearchEngine[] = [
  {
    id: 'google',
    name: 'Google',
    keyword: 'g',
    urlTemplate: 'https://www.google.com/search?q={query}',
  },
  {
    id: 'bing',
    name: 'Bing',
    keyword: 'b',
    urlTemplate: 'https://www.bing.com/search?q={query}',
  },
  {
    id: 'github',
    name: 'GitHub',
    keyword: 'gh',
    urlTemplate: 'https://github.com/search?q={query}',
  },
  {
    id: 'baidu',
    name: '百度',
    keyword: 'bd',
    urlTemplate: 'https://www.baidu.com/s?wd={query}',
  },
  {
    id: 'translate',
    name: 'Google 翻译',
    keyword: 'tr',
    urlTemplate: 'https://translate.google.com/?sl=auto&tl=zh-CN&text={query}&op=translate',
  },
];

export function getConfiguredEngines(config: Record<string, unknown>): WebSearchEngine[] {
  const raw = config.engines;
  if (Array.isArray(raw) && raw.length > 0) {
    return raw.filter(
      (e): e is WebSearchEngine =>
        Boolean(e) &&
        typeof e === 'object' &&
        typeof (e as WebSearchEngine).keyword === 'string' &&
        typeof (e as WebSearchEngine).urlTemplate === 'string',
    );
  }
  return DEFAULT_SEARCH_ENGINES;
}

export const webSearchPlugin: BuiltinPluginDefinition = {
  manifest: {
    id: 'builtin.web-search',
    name: '快捷网页搜索',
    version: '1.0.0',
    apiVersion: '1',
    description: '前缀触发快捷网页搜索',
    author: 'xstarter',
    platforms: ['windows', 'macos', 'linux'],
    modes: ['inline'],
    triggers: [
      {
        id: 'web',
        label: '快捷网页搜索',
        keywords: ['g', 'b', 'gh', 'bd', 'tr'],
        mode: 'inline',
      },
    ],
    permissions: ['shell.open'],
    settingsSchema: [],
  },
  iconType: 'web',
  defaultEnabled: true,
  defaultConfig: {
    engines: DEFAULT_SEARCH_ENGINES,
  },
  renderSettings: (props) => createElement(WebSearchSettings, props),
  queryInline(ctx) {
    const raw = ctx.query.trim();
    const spaceIdx = raw.indexOf(' ');
    if (spaceIdx <= 0) return [];

    const prefix = raw.slice(0, spaceIdx).toLowerCase();
    const searchTerm = raw.slice(spaceIdx + 1).trim();
    if (!searchTerm) return [];

    const engines = getConfiguredEngines(ctx.pluginState.config);
    const isZh = ctx.settings.language === 'zh-CN';
    const items: LauncherActionItem[] = [];

    for (const eng of engines) {
      if (eng.keyword.toLowerCase() !== prefix) continue;
      const targetUrl = eng.urlTemplate.replace('{query}', encodeURIComponent(searchTerm));
      let hostHint: string | undefined;
      try {
        hostHint = new URL(targetUrl).hostname.replace(/^www\./, '');
      } catch {
        hostHint = undefined;
      }
      items.push({
        id: `web:${eng.id}:${searchTerm}`,
        pluginId: 'builtin.web-search',
        title: isZh ? `在 ${eng.name} 搜索 “${searchTerm}”` : `Search ${eng.name} for "${searchTerm}"`,
        subtitle: hostHint,
        badge: isZh ? '搜索' : 'Web',
        iconType: 'web',
        score: 205,
        kind: 'execute',
        usageKey: `web:${eng.id}`,
        execute: async () => {
          await ipc.openExternalUrl(targetUrl);
          await ctx.hideWindow();
        },
      });
    }
    return items;
  },
};
