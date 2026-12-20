import { createElement } from 'react';
import type { BuiltinPluginDefinition } from '../../core/registry/types';
import { ClipboardSettings } from './ClipboardSettings';
import { ClipboardView } from './ClipboardView';

export const clipboardPlugin: BuiltinPluginDefinition = {
  manifest: {
    id: 'builtin.clipboard',
    name: '剪贴板历史',
    version: '1.0.0',
    apiVersion: '1',
    description: '文本与图片剪贴板历史，支持搜索与置顶',
    author: 'xstarter',
    platforms: ['windows', 'macos', 'linux'],
    modes: ['view'],
    triggers: [
      {
        id: 'history',
        label: '剪贴板历史',
        keywords: ['cb', 'clip', 'clipboard', '剪贴板', '剪切板'],
        mode: 'view',
      },
    ],
    permissions: ['clipboard.read', 'clipboard.write'],
    settingsSchema: [],
  },
  iconType: 'clipboard',
  defaultEnabled: true,
  defaultConfig: {
    maxItems: 500,
  },
  renderView: (props) => createElement(ClipboardView, props),
  renderSettings: (props) => createElement(ClipboardSettings, props),
};
