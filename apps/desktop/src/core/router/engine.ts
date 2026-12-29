import {
  ipc,
  type AppEntry,
  type AppSettings,
  type UsageStat,
} from '../ipc/client';
import { computeFrecencyBoost, scoreTextMatch } from '../matching/fuzzy';
import type { LauncherActionItem, UnifiedPluginRecord } from '../registry/types';

export interface RouteQueryParams {
  query: string;
  plugins: UnifiedPluginRecord[];
  apps: AppEntry[];
  usageMap: Map<string, UsageStat>;
  settings: AppSettings;
  platformOs?: string;
  showToast: (msg: string) => void;
  hideWindow: () => Promise<void>;
  openPluginView: (pluginId: string, initialQuery?: string, triggerId?: string) => void;
  openSettings: (tab?: 'plugins' | 'general' | 'about') => void;
}

const regexCache = new Map<string, RegExp | null>();

function compileRegexSafe(pattern: string): RegExp | null {
  if (regexCache.has(pattern)) {
    return regexCache.get(pattern) ?? null;
  }
  try {
    const re = new RegExp(pattern);
    regexCache.set(pattern, re);
    return re;
  } catch {
    regexCache.set(pattern, null);
    return null;
  }
}

export function routeSearchQuery(params: RouteQueryParams): LauncherActionItem[] {
  const {
    query,
    plugins,
    apps,
    usageMap,
    settings,
    platformOs,
    showToast,
    hideWindow,
    openPluginView,
    openSettings,
  } = params;

  const trimmed = query.trim();
  const results: LauncherActionItem[] = [];

  // Empty query -> show top frequently used apps + quick access to settings
  if (!trimmed) {
    const appPlugin = plugins.find(
      (p) => p.id === 'builtin.application' && p.state.enabled && p.supportedOnCurrentPlatform,
    );
    if (appPlugin && apps.length > 0) {
      const recentApps = apps
        .filter((app) => !app.hidden)
        .map((app) => {
          const stat = usageMap.get(`app:${app.id}`);
          const boost = stat ? computeFrecencyBoost(stat.launchCount, stat.lastUsedAt) : 0;
          return { app, boost };
        })
        .filter((x) => x.boost > 0)
        .sort((a, b) => b.boost - a.boost)
        .slice(0, 6);

      for (const { app, boost } of recentApps) {
        results.push({
          id: `recent:${app.id}`,
          pluginId: 'builtin.application',
          title: app.name,
          subtitle: app.source === 'manual' ? app.execPath : undefined,
          badge: settings.language === 'zh-CN' ? '常用' : 'Frequent',
          iconType: 'app',
          iconPath: app.iconPath,
          score: 100 + boost,
          kind: 'execute',
          usageKey: `app:${app.id}`,
          execute: async () => {
            await ipc.launchApp(app.execPath, app.args, app.workingDir);
            await hideWindow();
          },
        });
      }
    }
    return results;
  }

  // 0. Always allow reaching Settings & Plugin Manager / About via keywords
  const settingsScore = scoreTextMatch(
    trimmed,
    settings.language === 'zh-CN' ? '设置' : 'Settings',
    'settings config preferences plugins 设置 插件 偏好 快捷键 开机自启',
  );
  if (settingsScore > 55) {
    results.push({
      id: 'host:settings',
      pluginId: 'host.settings',
      title: settings.language === 'zh-CN' ? '设置' : 'Settings',
      subtitle: settings.language === 'zh-CN' ? '偏好与插件' : 'Preferences & plugins',
      badge: settings.language === 'zh-CN' ? '系统' : 'Core',
      iconType: 'settings',
      score: settingsScore + 35,
      kind: 'enter-view',
      execute: () => openSettings('plugins'),
    });
  }

  const aboutScore = scoreTextMatch(
    trimmed,
    settings.language === 'zh-CN' ? '关于与更新' : 'About & Updates',
    'about version update check 关于 版本 更新 检查更新',
  );
  if (aboutScore > 58) {
    results.push({
      id: 'host:about',
      pluginId: 'host.about',
      title: settings.language === 'zh-CN' ? '关于与更新' : 'About & Updates',
      subtitle: settings.language === 'zh-CN' ? '版本与更新检查' : 'Version & updates',
      badge: settings.language === 'zh-CN' ? '系统' : 'Core',
      iconType: 'settings',
      score: aboutScore + 30,
      kind: 'enter-view',
      execute: () => openSettings('about'),
    });
  }

  const enabledPlugins = plugins.filter((p) => p.state.enabled && p.supportedOnCurrentPlatform);

  for (const plugin of enabledPlugins) {
    const manifest = plugin.manifest;
    const customAliases = plugin.state.customKeywords ?? [];

    // 1. Evaluate inline search providers (for built-in plugins)
    if (plugin.builtin?.queryInline) {
      const inlineItems = plugin.builtin.queryInline({
        query,
        apps,
        usageMap,
        pluginState: plugin.state,
        settings,
        platformOs,
        showToast,
        hideWindow,
        openPluginView,
      });
      results.push(...inlineItems);
    }

    // 2. Evaluate view triggers: keywords + custom aliases + regex content triggers
    if (manifest.modes.includes('view')) {
      for (const trigger of manifest.triggers) {
        if (trigger.mode !== 'view') continue;

        let matchedScore = 0;
        let matchReason = '';

        // 2a. Regex trigger (e.g. pasting JSON, URL, color hex)
        if (trigger.regex) {
          const re = compileRegexSafe(trigger.regex);
          if (re && re.test(trimmed)) {
            matchedScore = Math.max(matchedScore, 155);
            matchReason = settings.language === 'zh-CN' ? '智能匹配' : 'Auto Match';
          }
        }

        // 2b. Keyword / alias trigger (supports "<kw>" or "<kw> <arg>")
        const allKeywords = [...(trigger.keywords ?? []), ...customAliases].filter(Boolean);
        const firstToken = trimmed.split(/\s+/)[0]?.toLowerCase() ?? '';
        const exactKw = allKeywords.some((kw) => kw.toLowerCase() === firstToken);
        if (exactKw) {
          matchedScore = Math.max(matchedScore, 150);
          matchReason = matchReason || (settings.language === 'zh-CN' ? '插件' : 'Plugin');
        } else {
          const kwScore = scoreTextMatch(
            trimmed,
            trigger.label || manifest.name,
            [manifest.name, ...allKeywords].join(' '),
          );
          if (kwScore >= 60) {
            matchedScore = Math.max(matchedScore, kwScore + 15);
            matchReason = matchReason || (settings.language === 'zh-CN' ? '插件' : 'Plugin');
          }
        }

        if (matchedScore > 0) {
          const stat = usageMap.get(`plugin:${plugin.id}:${trigger.id}`);
          const boost = stat ? computeFrecencyBoost(stat.launchCount, stat.lastUsedAt) : 0;

          // Strip trigger keyword prefix if user typed "<kw> <rest>"
          let initialPayload = trimmed;
          if (exactKw && trimmed.includes(' ')) {
            initialPayload = trimmed.slice(firstToken.length).trim();
          } else if (exactKw) {
            initialPayload = '';
          }

          results.push({
            id: `trigger:${plugin.id}:${trigger.id}`,
            pluginId: plugin.id,
            title: trigger.label || manifest.name,
            subtitle: manifest.description,
            badge: matchReason,
            iconType: plugin.builtin?.iconType ?? 'plugin',
            iconUrl: plugin.iconUrl,
            score: matchedScore + boost,
            kind: 'enter-view',
            viewTriggerId: trigger.id,
            viewInitialQuery: initialPayload,
            usageKey: `plugin:${plugin.id}:${trigger.id}`,
            execute: () => openPluginView(plugin.id, initialPayload, trigger.id),
          });
        }
      }
    }
  }

  // Deduplicate by id and rank descending
  const seen = new Set<string>();
  const deduped = results.filter((item) => {
    if (seen.has(item.id)) return false;
    seen.add(item.id);
    return true;
  });

  deduped.sort((a, b) => b.score - a.score);
  return deduped.slice(0, 24);
}
