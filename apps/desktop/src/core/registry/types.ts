import type { ReactNode } from 'react';
import type { PluginManifest } from '@xstarter/plugin-sdk';
import type { AppEntry, AppSettings, PluginStateRecord, UsageStat } from '../ipc/client';

export interface LauncherActionItem {
  id: string;
  pluginId: string;
  title: string;
  subtitle?: string;
  tooltip?: string;
  badge?: string;
  iconType?: 'app' | 'calculator' | 'clipboard' | 'system' | 'web' | 'settings' | 'plugin';
  iconPath?: string | null;
  iconUrl?: string | null;
  score: number;
  kind: 'execute' | 'enter-view';
  viewTriggerId?: string;
  viewInitialQuery?: string;
  requiresConfirmation?: {
    title: string;
    message: string;
    confirmLabel?: string;
  };
  usageKey?: string;
  execute?: () => Promise<void> | void;
}

export interface PluginQueryContext {
  query: string;
  apps: AppEntry[];
  usageMap: Map<string, UsageStat>;
  pluginState: PluginStateRecord;
  settings: AppSettings;
  platformOs?: string;
  showToast: (msg: string) => void;
  hideWindow: () => Promise<void>;
  openPluginView: (pluginId: string, initialQuery?: string, triggerId?: string) => void;
}

export interface BuiltinPluginViewProps {
  query: string;
  initialQuery?: string;
  triggerId?: string;
  settings: AppSettings;
  pluginState: PluginStateRecord;
  platformOs?: string;
  globalShortcutsSupported?: boolean;
  onUpdateSettings: (next: AppSettings) => Promise<void>;
  onUpdatePluginState: (next: PluginStateRecord) => Promise<void>;
  onCloseView: () => void;
  showToast: (msg: string) => void;
  hideWindow: () => Promise<void>;
}

export interface BuiltinPluginSettingsProps {
  language: 'zh-CN' | 'en-US';
  pluginState: PluginStateRecord;
  platformOs?: string;
  globalShortcutsSupported?: boolean;
  onUpdatePluginState: (next: PluginStateRecord) => Promise<void>;
  showToast: (msg: string) => void;
}

export interface BuiltinPluginDefinition {
  manifest: PluginManifest;
  iconType: LauncherActionItem['iconType'];
  defaultEnabled: boolean;
  defaultConfig: Record<string, unknown>;
  /** Always-on inline search handler when user types in main search bar */
  queryInline?: (ctx: PluginQueryContext) => LauncherActionItem[];
  /** Optional custom view React renderer */
  renderView?: (props: BuiltinPluginViewProps) => ReactNode;
  /** Optional cohesive plugin-owned settings UI rendered when configuring this plugin */
  renderSettings?: (props: BuiltinPluginSettingsProps) => ReactNode;
}

export interface UnifiedPluginRecord {
  id: string;
  sourceType: 'builtin' | 'external';
  manifest: PluginManifest;
  state: PluginStateRecord;
  supportedOnCurrentPlatform: boolean;
  hostVersionCompatible?: boolean;
  isDev?: boolean;
  devUrl?: string | null;
  iconUrl?: string | null;
  builtin?: BuiltinPluginDefinition;
}
