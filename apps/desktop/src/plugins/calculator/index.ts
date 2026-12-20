import { ipc } from '../../core/ipc/client';
import type { BuiltinPluginDefinition } from '../../core/registry/types';
import { evaluateCalculator } from './evaluator';

export const calculatorPlugin: BuiltinPluginDefinition = {
  manifest: {
    id: 'builtin.calculator',
    name: '计算器',
    version: '1.0.0',
    apiVersion: '1',
    description: '实时计算表达式、进制与单位换算',
    author: 'xstarter',
    platforms: ['windows', 'macos', 'linux'],
    modes: ['inline'],
    triggers: [
      {
        id: 'calc',
        label: '计算器',
        keywords: ['calc', '=', '计算器'],
        mode: 'inline',
      },
    ],
    permissions: ['clipboard.write'],
    settingsSchema: [],
  },
  iconType: 'calculator',
  defaultEnabled: true,
  defaultConfig: {},
  queryInline(ctx) {
    const raw = ctx.query.trim();
    const expr = raw.startsWith('=') ? raw.slice(1).trim() : raw;
    const res = evaluateCalculator(expr);
    if (!res) return [];

    const isZh = ctx.settings.language === 'zh-CN';
    return [
      {
        id: `calc:${res.formatted}`,
        pluginId: 'builtin.calculator',
        title: `= ${res.formatted}`,
        subtitle: res.detail,
        badge: isZh ? '复制' : 'Copy',
        iconType: 'calculator',
        score: 210,
        kind: 'execute',
        execute: async () => {
          await ipc.writeClipboardText(res.formatted);
          ctx.showToast(isZh ? `已复制 ${res.formatted}` : `Copied ${res.formatted}`);
          await ctx.hideWindow();
        },
      },
    ];
  },
};
