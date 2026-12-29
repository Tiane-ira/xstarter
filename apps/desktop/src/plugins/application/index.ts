import { createElement } from 'react';
import { ipc } from '../../core/ipc/client';
import { computeFrecencyBoost, scoreTextMatch } from '../../core/matching/fuzzy';
import type { BuiltinPluginDefinition, LauncherActionItem } from '../../core/registry/types';
import { ApplicationSettings } from './ApplicationSettings';

export const applicationPlugin: BuiltinPluginDefinition = {
  manifest: {
    id: 'builtin.application',
    name: '应用启动器',
    version: '1.0.0',
    apiVersion: '1',
    description: '快速搜索与启动本地应用和脚本',
    author: 'xstarter',
    platforms: ['windows', 'macos', 'linux'],
    modes: ['inline'],
    triggers: [
      {
        id: 'apps',
        label: '应用启动器',
        keywords: ['app', 'apps', '应用'],
        mode: 'inline',
      },
    ],
    permissions: [],
    settingsSchema: [
      {
        key: 'customDirs',
        type: 'string-list',
        label: '额外扫描目录',
        description: '',
        default: [],
      },
    ],
  },
  iconType: 'app',
  defaultEnabled: true,
  defaultConfig: {
    customDirs: [],
  },
  renderSettings: (props) => createElement(ApplicationSettings, props),
  queryInline(ctx) {
    const q = ctx.query.trim();
    if (!q) return [];
    const isZh = ctx.settings.language === 'zh-CN';
    const items: LauncherActionItem[] = [];

    for (const app of ctx.apps) {
      if (app.hidden) continue;
      const baseScore = scoreTextMatch(q, app.name, app.keywords);
      if (baseScore < 36) continue;

      const stat = ctx.usageMap.get(`app:${app.id}`);
      const boost = stat ? computeFrecencyBoost(stat.launchCount, stat.lastUsedAt) : 0;

      const sourceLabel =
        app.source === 'manual'
          ? isZh
            ? '脚本'
            : 'Script'
          : app.source === 'custom_dir'
            ? isZh
              ? '目录'
              : 'Folder'
            : app.source === 'desktop'
              ? isZh
                ? '桌面'
                : 'Desktop'
              : app.source === 'uwp'
                ? 'UWP'
                : isZh
                  ? '应用'
                  : 'App';

      const launchPath = app.targetPath?.trim() || app.execPath;
      const compactSubtitle =
        app.source === 'manual' || app.source === 'custom_dir' ? launchPath : undefined;

      items.push({
        id: `app:${app.id}`,
        pluginId: 'builtin.application',
        title: app.name,
        subtitle: compactSubtitle,
        tooltip: launchPath,
        badge: sourceLabel,
        iconType: 'app',
        iconPath: app.iconPath,
        score: baseScore + boost,
        kind: 'execute',
        usageKey: `app:${app.id}`,
        execute: async () => {
          await ipc.launchApp(app.execPath, app.args, app.workingDir);
          await ctx.hideWindow();
        },
      });
    }

    return items.sort((a, b) => b.score - a.score).slice(0, 12);
  },
};
