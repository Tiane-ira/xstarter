import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open as openDialog } from '@tauri-apps/plugin-dialog';
import type { PluginManifest } from '@xstarter/plugin-sdk';
import {
  DEFAULT_THEME_PRESET,
  normalizeThemePreset,
  type ColorSchemeMode,
  type ThemePresetId,
} from '../theme';

export interface AppSettings {
  hotkey: string;
  autostart: boolean;
  hideOnBlur: boolean;
  theme: ColorSchemeMode;
  themePreset: ThemePresetId;
  language: 'zh-CN' | 'en-US';
  registryUrls: string[];
  developerMode: boolean;
  downloadMirrorPrefix: string;
}

export interface AppInfo {
  name: string;
  version: string;
  os: string;
  arch: string;
  tauriVersion: string;
  dataDir: string;
  pluginsDir: string;
  sessionType?: string | null;
  globalShortcutsSupported: boolean;
  runtimePrefix?: string | null;
  initialView?: string | null;
}

export interface InstalledExternalPlugin {
  manifest: PluginManifest;
  installDir: string;
  iconUrl?: string | null;
  supportedOnCurrentPlatform: boolean;
  hostVersionCompatible: boolean;
  isDev: boolean;
  devUrl?: string | null;
}

export interface PluginStateRecord {
  pluginId: string;
  enabled: boolean;
  customKeywords: string[];
  config: Record<string, unknown>;
  sourceType: 'builtin' | 'external';
  installedAt: number;
}

export interface ClipboardItem {
  id: string;
  contentType: 'text' | 'image';
  textContent?: string | null;
  imagePath?: string | null;
  contentHash: string;
  preview: string;
  byteSize: number;
  pinned: boolean;
  createdAt: number;
  updatedAt: number;
}

export type AppEntrySource =
  | 'start_menu'
  | 'desktop'
  | 'registry'
  | 'uwp'
  | 'custom_dir'
  | 'manual';

export interface AppEntry {
  id: string;
  name: string;
  keywords: string;
  execPath: string;
  targetPath?: string | null;
  args?: string | null;
  workingDir?: string | null;
  iconPath?: string | null;
  source: AppEntrySource;
  rootDir?: string | null;
  hidden?: boolean;
  customized?: boolean;
  updatedAt: number;
}

export interface ManualAppInput {
  name: string;
  keywords?: string;
  execPath: string;
  args?: string;
  workingDir?: string;
}

export interface UpdateAppEntryInput {
  id: string;
  name: string;
  keywords?: string;
  execPath: string;
  args?: string;
  workingDir?: string;
  hidden?: boolean;
}

export interface UsageStat {
  itemKey: string;
  pluginId: string;
  launchCount: number;
  lastUsedAt: number;
}

export type SystemCommandKind = 'lock' | 'sleep' | 'restart' | 'shutdown' | 'empty_trash';

export const isTauriEnv = (): boolean =>
  typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

export const DEFAULT_SETTINGS: AppSettings = {
  hotkey: 'Alt+Space',
  autostart: false,
  hideOnBlur: true,
  theme: 'system',
  themePreset: DEFAULT_THEME_PRESET,
  language: 'zh-CN',
  registryUrls: [],
  developerMode: false,
  downloadMirrorPrefix: '',
};

export const ipc = {
  async getAppInfo(): Promise<AppInfo> {
    if (!isTauriEnv()) {
      return {
        name: 'xstarter',
        version: '0.0.3',
        os: 'web',
        arch: 'browser',
        tauriVersion: '2.x',
        dataDir: '',
        pluginsDir: '',
        sessionType: null,
        globalShortcutsSupported: true,
        runtimePrefix: null,
        initialView: null,
      };
    }
    return invoke<AppInfo>('get_app_info');
  },

  async getSettings(): Promise<AppSettings> {
    if (!isTauriEnv()) return DEFAULT_SETTINGS;
    const raw = await invoke<AppSettings>('get_settings');
    return {
      ...DEFAULT_SETTINGS,
      ...raw,
      themePreset: normalizeThemePreset(raw.themePreset),
    };
  },

  async updateSettings(settings: AppSettings): Promise<AppSettings> {
    if (!isTauriEnv()) return settings;
    const saved = await invoke<AppSettings>('update_settings', { settings });
    return {
      ...DEFAULT_SETTINGS,
      ...saved,
      themePreset: normalizeThemePreset(saved.themePreset),
    };
  },

  async updateGlobalShortcut(hotkey: string): Promise<AppSettings> {
    if (!isTauriEnv()) return { ...DEFAULT_SETTINGS, hotkey };
    return invoke<AppSettings>('update_global_shortcut', { hotkey });
  },

  async setWindowSize(width: number, height: number): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('set_window_size', { width, height });
  },

  async hideMainWindow(): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('hide_main_window');
  },

  async setSuppressBlurHide(suppress: boolean): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('set_suppress_blur_hide', { suppress });
  },

  async listExternalPlugins(): Promise<InstalledExternalPlugin[]> {
    if (!isTauriEnv()) return [];
    return invoke<InstalledExternalPlugin[]>('list_external_plugins');
  },

  async reloadExternalPlugins(): Promise<InstalledExternalPlugin[]> {
    if (!isTauriEnv()) return [];
    return invoke<InstalledExternalPlugin[]>('reload_external_plugins');
  },

  async getPluginStates(): Promise<PluginStateRecord[]> {
    if (!isTauriEnv()) return [];
    return invoke<PluginStateRecord[]>('get_plugin_states');
  },

  async setPluginEnabled(
    pluginId: string,
    enabled: boolean,
    sourceType: 'builtin' | 'external',
  ): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('set_plugin_enabled', { pluginId, enabled, sourceType });
  },

  async updatePluginState(record: PluginStateRecord): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('update_plugin_state', { record });
  },

  async importPluginDir(dirPath: string): Promise<InstalledExternalPlugin> {
    return invoke<InstalledExternalPlugin>('import_plugin_dir', { dirPath });
  },

  async importPluginArchive(archivePath: string): Promise<InstalledExternalPlugin> {
    return invoke<InstalledExternalPlugin>('import_plugin_archive', { archivePath });
  },

  async installRemotePlugin(
    downloadUrl: string,
    expectedSha256?: string | null,
    fallbackUrls?: string[],
  ): Promise<InstalledExternalPlugin> {
    return invoke<InstalledExternalPlugin>('install_remote_plugin', {
      downloadUrl,
      expectedSha256: expectedSha256 ?? null,
      fallbackUrls: fallbackUrls ?? null,
    });
  },

  async mountDevPlugin(dirPath: string, devUrl?: string | null): Promise<InstalledExternalPlugin> {
    return invoke<InstalledExternalPlugin>('mount_dev_plugin', {
      dirPath,
      devUrl: devUrl ?? null,
    });
  },

  async unmountDevPlugin(pluginId: string): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('unmount_dev_plugin', { pluginId });
  },

  async uninstallExternalPlugin(pluginId: string): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('uninstall_external_plugin', { pluginId });
  },

  async readPluginWorkerScript(pluginId: string): Promise<string> {
    return invoke<string>('read_plugin_worker_script', { pluginId });
  },

  async pluginBridgeCall(
    pluginId: string,
    method: string,
    params: Record<string, unknown>,
  ): Promise<unknown> {
    return invoke('plugin_bridge_call', { pluginId, method, params });
  },

  async listApps(): Promise<AppEntry[]> {
    if (!isTauriEnv()) return [];
    return invoke<AppEntry[]>('list_apps');
  },

  async refreshApps(): Promise<AppEntry[]> {
    if (!isTauriEnv()) return [];
    return invoke<AppEntry[]>('refresh_apps');
  },

  async launchApp(execPath: string, args?: string | null, workingDir?: string | null): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('launch_app', { execPath, args: args ?? null, workingDir: workingDir ?? null });
  },

  async addManualApp(input: ManualAppInput): Promise<AppEntry> {
    return invoke<AppEntry>('add_manual_app', { input });
  },

  async updateAppEntry(input: UpdateAppEntryInput): Promise<AppEntry> {
    return invoke<AppEntry>('update_app_entry', { input });
  },

  async resetAppEntry(id: string): Promise<AppEntry | null> {
    if (!isTauriEnv()) return null;
    return invoke<AppEntry | null>('reset_app_entry', { id });
  },

  async deleteManualApp(id: string): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('delete_manual_app', { id });
  },

  async readImageDataUrl(filePath: string): Promise<string> {
    return invoke<string>('read_image_data_url', { filePath });
  },

  async listClipboardItems(
    query?: string,
    contentType?: string,
    limit?: number,
  ): Promise<ClipboardItem[]> {
    if (!isTauriEnv()) return [];
    return invoke<ClipboardItem[]>('list_clipboard_items', {
      query: query ?? null,
      contentType: contentType ?? null,
      limit: limit ?? 200,
    });
  },

  async selectClipboardItem(id: string): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('select_clipboard_item', { id });
  },

  async togglePinClipboardItem(id: string): Promise<boolean> {
    return invoke<boolean>('toggle_pin_clipboard_item', { id });
  },

  async deleteClipboardItem(id: string): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('delete_clipboard_item', { id });
  },

  async clearClipboardHistory(): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('clear_clipboard_history');
  },

  async writeClipboardText(text: string): Promise<void> {
    if (!isTauriEnv()) {
      await navigator.clipboard?.writeText(text);
      return;
    }
    await invoke('write_clipboard_text', { text });
  },

  async executeSystemCommand(command: SystemCommandKind): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('execute_system_command', { command });
  },

  async openExternalUrl(url: string): Promise<void> {
    if (!isTauriEnv()) {
      window.open(url, '_blank', 'noopener,noreferrer');
      return;
    }
    await invoke('open_external_url', { url });
  },

  async openAppDir(kind: 'data' | 'plugins'): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('open_app_dir', { kind });
  },

  async recordUsage(itemKey: string, pluginId: string): Promise<void> {
    if (!isTauriEnv()) return;
    await invoke('record_usage', { itemKey, pluginId });
  },

  async getUsageStats(): Promise<UsageStat[]> {
    if (!isTauriEnv()) return [];
    return invoke<UsageStat[]>('get_usage_stats');
  },

  async pickDirectory(title: string): Promise<string | null> {
    if (!isTauriEnv()) return null;
    await ipc.setSuppressBlurHide(true);
    try {
      const selected = await openDialog({ directory: true, multiple: false, title });
      return typeof selected === 'string' ? selected : null;
    } finally {
      setTimeout(() => {
        void ipc.setSuppressBlurHide(false);
      }, 250);
    }
  },

  async pickFile(
    title: string,
    filters?: Array<{ name: string; extensions: string[] }>,
  ): Promise<string | null> {
    if (!isTauriEnv()) return null;
    await ipc.setSuppressBlurHide(true);
    try {
      const selected = await openDialog({
        directory: false,
        multiple: false,
        title,
        filters,
      });
      return typeof selected === 'string' ? selected : null;
    } finally {
      setTimeout(() => {
        void ipc.setSuppressBlurHide(false);
      }, 250);
    }
  },

  async listenEvent<T = unknown>(eventName: string, handler: (payload: T) => void): Promise<UnlistenFn> {
    if (!isTauriEnv()) return () => {};
    return listen<T>(eventName, (event) => handler(event.payload));
  },
};
