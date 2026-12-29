import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  ArrowLeft,
  ArrowUpCircle,
  ChevronRight,
  Code2,
  Download,
  FolderOpen,
  Info,
  Moon,
  PackagePlus,
  Plus,
  Puzzle,
  RefreshCw,
  SlidersHorizontal,
  Store,
  Sun,
  Trash2,
} from 'lucide-react';
import type { PluginRegistryEntry, PluginRegistryIndex } from '@xstarter/plugin-sdk';
import { ipc, type AppInfo, type AppSettings, type PluginStateRecord } from '../core/ipc/client';
import { t } from '../core/i18n';
import {
  buildDownloadUrls,
  diffNewPermissions,
  fetchPluginRegistry,
  getMarketplaceItemStatus,
} from '../core/marketplace';
import { formatPlatformDisplayName, formatShortcutForDisplay } from '../core/platform';
import { getThemePresetLabel, THEME_PRESETS } from '../core/theme';
import { formatFileSize, type UpdateCheckOutcome } from '../core/updater';
import type { UnifiedPluginRecord } from '../core/registry/types';
import { ActionIcon } from '../components/ActionIcon';
import { ConfirmDialog, type ConfirmDialogRequest } from '../components/ConfirmDialog';
import { HotkeyRecorder } from '../components/HotkeyRecorder';
import { findOpenPopover, isImeComposingEvent } from '../app/keyboard';
import { AboutSection } from './AboutSection';

export type SettingsTab = 'plugins' | 'general' | 'about';

interface SettingsViewProps {
  initialTab?: SettingsTab;
  settings: AppSettings;
  appInfo: AppInfo | null;
  platformOs: string;
  globalShortcutsSupported: boolean;
  plugins: UnifiedPluginRecord[];
  systemPrefersDark: boolean;
  onUpdateSettings: (next: AppSettings) => Promise<void>;
  onUpdateHotkey: (hotkey: string) => Promise<void>;
  onTogglePlugin: (plugin: UnifiedPluginRecord, enabled: boolean) => Promise<void>;
  onUpdatePluginState: (record: PluginStateRecord) => Promise<void>;
  onReloadPlugins: () => Promise<void>;
  updateOutcome: UpdateCheckOutcome | null;
  checkingUpdate: boolean;
  onCheckUpdates: () => Promise<UpdateCheckOutcome>;
  showToast: (msg: string) => void;
}

export function SettingsView({
  initialTab = 'plugins',
  settings,
  appInfo,
  platformOs,
  globalShortcutsSupported,
  plugins,
  systemPrefersDark,
  onUpdateSettings,
  onUpdateHotkey,
  onTogglePlugin,
  onUpdatePluginState,
  onReloadPlugins,
  updateOutcome,
  checkingUpdate,
  onCheckUpdates,
  showToast,
}: SettingsViewProps) {
  const lang = settings.language;
  const isZh = lang === 'zh-CN';
  const isDarkActive =
    settings.theme === 'dark' || (settings.theme === 'system' && systemPrefersDark);
  const [activeTab, setActiveTab] = useState<SettingsTab>(initialTab);
  const [pluginSubTab, setPluginSubTab] = useState<'installed' | 'marketplace'>('installed');
  const [configuringPluginId, setConfiguringPluginId] = useState<string | null>(null);
  const [hotkeyError, setHotkeyError] = useState<string | null>(null);
  const [confirmReq, setConfirmReq] = useState<ConfirmDialogRequest | null>(null);
  const [registryUrlInput, setRegistryUrlInput] = useState('');
  const [mirrorPrefixInput, setMirrorPrefixInput] = useState(settings.downloadMirrorPrefix ?? '');
  const [marketIndex, setMarketIndex] = useState<PluginRegistryIndex | null>(null);
  const [marketLoading, setMarketLoading] = useState(false);
  const [marketError, setMarketError] = useState<string | null>(null);
  const [marketQuery, setMarketQuery] = useState('');
  const [installingId, setInstallingId] = useState<string | null>(null);

  useEffect(() => {
    setMirrorPrefixInput(settings.downloadMirrorPrefix ?? '');
  }, [settings.downloadMirrorPrefix]);

  const loadRegistry = useCallback(
    async (forceRefresh = false) => {
      setMarketLoading(true);
      setMarketError(null);
      try {
        const res = await fetchPluginRegistry({
          forceRefresh,
          customUrls: settings.registryUrls,
        });
        setMarketIndex(res.index);
      } catch (err) {
        setMarketError(err instanceof Error ? err.message : String(err));
      } finally {
        setMarketLoading(false);
      }
    },
    [settings.registryUrls],
  );

  // Auto-fetch plugin registry with local TTL cache when opening Settings -> Plugins
  useEffect(() => {
    if (activeTab !== 'plugins') return;
    void loadRegistry(false);
  }, [activeTab, loadRegistry]);

  const installedById = useMemo(() => {
    const map = new Map<string, UnifiedPluginRecord>();
    for (const p of plugins) map.set(p.id, p);
    return map;
  }, [plugins]);

  const updatesById = useMemo(() => {
    const map = new Map<string, PluginRegistryEntry>();
    for (const entry of marketIndex?.plugins ?? []) {
      const installed = installedById.get(entry.id);
      if (!installed || installed.sourceType !== 'external') continue;
      const status = getMarketplaceItemStatus(
        entry,
        installed.manifest.version,
        platformOs,
        appInfo?.version,
      );
      if (status === 'update-available') {
        map.set(entry.id, entry);
      }
    }
    return map;
  }, [marketIndex, installedById, platformOs, appInfo?.version]);

  const filteredMarketPlugins = useMemo(() => {
    const list = marketIndex?.plugins ?? [];
    const q = marketQuery.trim().toLowerCase();
    if (!q) return list;
    return list.filter((item) => {
      const haystack = [
        item.name,
        item.id,
        item.slug,
        item.description,
        ...(item.categories ?? []),
        ...(item.tags ?? []),
      ]
        .join(' ')
        .toLowerCase();
      return haystack.includes(q);
    });
  }, [marketIndex, marketQuery]);

  const performRemoteInstall = async (entry: PluginRegistryEntry, isUpdate: boolean) => {
    setInstallingId(entry.id);
    try {
      const urls = buildDownloadUrls(entry.downloadUrl, settings.downloadMirrorPrefix);
      const [primary, ...fallbacks] = urls;
      if (!primary) throw new Error('Missing download URL');
      const installed = await ipc.installRemotePlugin(primary, entry.sha256, fallbacks);
      await onReloadPlugins();
      showToast(
        isZh
          ? `${isUpdate ? '已更新' : '已安装'} ${installed.manifest.name} v${installed.manifest.version}`
          : `${isUpdate ? 'Updated' : 'Installed'} ${installed.manifest.name} v${installed.manifest.version}`,
      );
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      setInstallingId(null);
    }
  };

  const requestInstallOrUpdate = (entry: PluginRegistryEntry) => {
    const existing = installedById.get(entry.id);
    const isUpdate = Boolean(existing);
    const newPerms = isUpdate
      ? diffNewPermissions(existing?.manifest.permissions, entry.permissions)
      : [...entry.permissions];

    const lines: string[] = [];
    if (isUpdate && existing) {
      lines.push(
        isZh
          ? `版本：v${existing.manifest.version} → v${entry.version}`
          : `Version: v${existing.manifest.version} → v${entry.version}`,
      );
    } else {
      lines.push(isZh ? `版本：v${entry.version}` : `Version: v${entry.version}`);
    }
    if (newPerms.length > 0) {
      lines.push(
        isZh
          ? `${isUpdate ? '新增权限' : '声明权限'}：${newPerms.join(', ')}`
          : `${isUpdate ? 'New permissions' : 'Permissions'}: ${newPerms.join(', ')}`,
      );
    }
    if (entry.changelog) {
      lines.push('');
      lines.push(entry.changelog);
    }

    setConfirmReq({
      title: isUpdate
        ? isZh
          ? `更新「${entry.name}」`
          : `Update "${entry.name}"`
        : isZh
          ? `安装「${entry.name}」`
          : `Install "${entry.name}"`,
      message: lines.join('\n'),
      confirmLabel: isUpdate ? (isZh ? '立即更新' : 'Update') : isZh ? '安装' : 'Install',
      cancelLabel: t(lang, 'cancel'),
      destructive: false,
      onConfirm: () => performRemoteInstall(entry, isUpdate),
    });
  };

  const importMenuId = useId();
  const importTriggerRef = useRef<HTMLButtonElement | null>(null);
  const importMenuRef = useRef<HTMLDivElement | null>(null);
  const sidebarRef = useRef<HTMLElement | null>(null);
  const pluginListRef = useRef<HTMLDivElement | null>(null);
  const lastConfiguredPluginIdRef = useRef<string | null>(null);

  const openPluginDetail = useCallback((pluginId: string) => {
    lastConfiguredPluginIdRef.current = pluginId;
    setConfiguringPluginId(pluginId);
  }, []);

  const exitPluginDetail = useCallback(() => {
    const prevId = lastConfiguredPluginIdRef.current;
    setConfiguringPluginId(null);
    if (prevId) {
      setTimeout(() => {
        pluginListRef.current
          ?.querySelector<HTMLButtonElement>(`button[data-plugin-id="${CSS.escape(prevId)}"]`)
          ?.focus();
      }, 0);
    }
  }, []);

  useEffect(() => {
    setActiveTab(initialTab);
    setConfiguringPluginId(null);
  }, [initialTab]);

  // Keep keyboard focus inside Settings when entering from Launcher or tray
  useEffect(() => {
    const active = document.activeElement;
    if (!active || active === document.body) {
      sidebarRef.current?.querySelector<HTMLButtonElement>('.settings-nav-item.active')?.focus({
        preventScroll: true,
      });
    }
  }, [activeTab]);

  // Step back from plugin detail page to plugin list on Escape
  useEffect(() => {
    if (!configuringPluginId) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || isImeComposingEvent(e)) return;
      const target = e.target instanceof HTMLElement ? e.target : null;
      if (
        document.querySelector('dialog[open]') ||
        findOpenPopover() ||
        document.querySelector('.hotkey-trigger.is-recording') ||
        target?.closest('.app-edit-form') ||
        (target instanceof HTMLInputElement && target.type === 'search' && target.value.length > 0)
      ) {
        return;
      }
      e.preventDefault();
      e.stopPropagation();
      exitPluginDetail();
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [configuringPluginId, exitPluginDetail]);

  const handleSegmentedArrowKey = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return;
    const buttons = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));
    const idx = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (idx < 0 || buttons.length < 2) return;
    e.preventDefault();
    const next = buttons[(idx + (e.key === 'ArrowRight' ? 1 : -1) + buttons.length) % buttons.length];
    next?.focus();
    next?.click();
  };

  const handleSidebarArrowKey = (e: React.KeyboardEvent<HTMLElement>) => {
    const isNext = e.key === 'ArrowDown' || e.key === 'ArrowRight';
    const isPrev = e.key === 'ArrowUp' || e.key === 'ArrowLeft';
    if (!isNext && !isPrev) return;
    const buttons = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));
    const idx = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (idx < 0 || buttons.length < 2) return;
    e.preventDefault();
    const next = buttons[(idx + (isNext ? 1 : -1) + buttons.length) % buttons.length];
    next?.focus();
    next?.click();
  };

  const handleMenuArrowKey = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
    const items = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)'));
    if (items.length === 0) return;
    e.preventDefault();
    const idx = items.indexOf(document.activeElement as HTMLButtonElement);
    const delta = e.key === 'ArrowDown' ? 1 : -1;
    const nextIdx = idx < 0 ? (delta > 0 ? 0 : items.length - 1) : (idx + delta + items.length) % items.length;
    items[nextIdx]?.focus();
  };

  // Anchor positioning fallback when CSS position-area is unsupported
  useEffect(() => {
    const menu = importMenuRef.current;
    if (!menu) return;
    const onBeforeToggle = (event: Event) => {
      const toggleEvent = event as ToggleEvent;
      if (toggleEvent.newState !== 'open') return;
      if (typeof CSS !== 'undefined' && CSS.supports('position-area: bottom')) return;
      const trigger = importTriggerRef.current;
      if (!trigger) return;
      const rect = trigger.getBoundingClientRect();
      menu.style.top = `${rect.bottom + 6}px`;
      menu.style.left = `${Math.max(12, rect.right - 200)}px`;
    };
    menu.addEventListener('beforetoggle', onBeforeToggle);
    return () => menu.removeEventListener('beforetoggle', onBeforeToggle);
  }, [activeTab, configuringPluginId]);

  const closeImportMenu = () => {
    const menu = importMenuRef.current as (HTMLDivElement & { hidePopover?: () => void }) | null;
    menu?.hidePopover?.();
  };

  const handleImportDir = async () => {
    closeImportMenu();
    try {
      const dir = await ipc.pickDirectory(
        isZh ? '选择插件目录（含 manifest.json）' : 'Select plugin folder',
      );
      if (!dir) return;
      const installed = await ipc.importPluginDir(dir);
      await onReloadPlugins();
      showToast(
        isZh ? `已安装 ${installed.manifest.name}` : `Installed ${installed.manifest.name}`,
      );
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const handleMountDevDir = async () => {
    closeImportMenu();
    try {
      const dir = await ipc.pickDirectory(
        isZh ? '选择插件构建输出目录（如 plugins/<slug>/dist）' : 'Select plugin dist folder to mount',
      );
      if (!dir) return;
      const mounted = await ipc.mountDevPlugin(dir);
      await onReloadPlugins();
      showToast(
        isZh
          ? `已热挂载开发插件 ${mounted.manifest.name}`
          : `Mounted dev plugin ${mounted.manifest.name}`,
      );
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const handleImportArchive = async () => {
    closeImportMenu();
    try {
      const file = await ipc.pickFile(
        isZh ? '选择 .xplugin 或 .zip 插件包' : 'Select .xplugin or .zip archive',
        [{ name: 'xstarter Plugin', extensions: ['xplugin', 'zip'] }],
      );
      if (!file) return;
      const installed = await ipc.importPluginArchive(file);
      await onReloadPlugins();
      showToast(
        isZh ? `已安装 ${installed.manifest.name}` : `Installed ${installed.manifest.name}`,
      );
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const configuringPlugin = configuringPluginId
    ? plugins.find((p) => p.id === configuringPluginId) ?? null
    : null;

  const schemaFields = configuringPlugin
    ? configuringPlugin.manifest.settingsSchema.filter(
        (f) => f.type === 'boolean' || f.type === 'select',
      )
    : [];

  return (
    <div className="settings-view">
      <aside
        ref={sidebarRef}
        className="settings-sidebar"
        aria-label={t(lang, 'settingsTitle')}
        onKeyDown={handleSidebarArrowKey}
      >
        <button
          type="button"
          className={`settings-nav-item ${activeTab === 'plugins' ? 'active' : ''}`}
          aria-current={activeTab === 'plugins' ? 'page' : undefined}
          onClick={() => {
            setActiveTab('plugins');
            setConfiguringPluginId(null);
          }}
        >
          <Puzzle size={15} />
          <span>{t(lang, 'tabPlugins')}</span>
        </button>
        <button
          type="button"
          className={`settings-nav-item ${activeTab === 'general' ? 'active' : ''}`}
          aria-current={activeTab === 'general' ? 'page' : undefined}
          onClick={() => {
            setActiveTab('general');
            setConfiguringPluginId(null);
          }}
        >
          <SlidersHorizontal size={15} />
          <span>{t(lang, 'tabGeneral')}</span>
        </button>
        <button
          type="button"
          className={`settings-nav-item ${activeTab === 'about' ? 'active' : ''}`}
          aria-current={activeTab === 'about' ? 'page' : undefined}
          onClick={() => {
            setActiveTab('about');
            setConfiguringPluginId(null);
          }}
        >
          <Info size={15} aria-hidden="true" />
          <span>{t(lang, 'tabAbout')}</span>
          {updateOutcome?.status === 'available' && (
            <>
              <span className="update-dot inline" aria-hidden="true" />
              <span className="visually-hidden">
                {isZh
                  ? `（发现新版本 v${updateOutcome.release.version}）`
                  : ` (v${updateOutcome.release.version} available)`}
              </span>
            </>
          )}
        </button>
      </aside>

      <section className="settings-content scroller">
        {/* Tab 1: Plugin List & Online Marketplace */}
        {activeTab === 'plugins' && !configuringPlugin && (
          <div className="settings-section">
            <div className="section-header-row">
              <div
                className="segmented-tabs"
                role="tablist"
                aria-label={t(lang, 'tabPlugins')}
                onKeyDown={handleSegmentedArrowKey}
              >
                <button
                  type="button"
                  role="tab"
                  aria-selected={pluginSubTab === 'installed'}
                  className={`seg-btn ${pluginSubTab === 'installed' ? 'active' : ''}`}
                  onClick={() => setPluginSubTab('installed')}
                >
                  <span>{t(lang, 'pluginsInstalledTab')}</span>
                  {updatesById.size > 0 && (
                    <span className="update-dot inline" aria-hidden="true" />
                  )}
                </button>
                <button
                  type="button"
                  role="tab"
                  aria-selected={pluginSubTab === 'marketplace'}
                  className={`seg-btn ${pluginSubTab === 'marketplace' ? 'active' : ''}`}
                  onClick={() => setPluginSubTab('marketplace')}
                >
                  <Store size={12} aria-hidden="true" />
                  <span>{t(lang, 'pluginsMarketTab')}</span>
                </button>
              </div>
              <div className="btn-row">
                {pluginSubTab === 'installed' && (
                  <>
                    <button
                      ref={importTriggerRef}
                      type="button"
                      className="btn-primary btn-sm"
                      {...({ popoverTarget: importMenuId } as Record<string, unknown>)}
                    >
                      <Plus size={14} />
                      <span>{isZh ? '导入插件' : 'Import'}</span>
                    </button>
                    <div
                      ref={importMenuRef}
                      id={importMenuId}
                      popover="auto"
                      className="xs-popover-menu"
                      role="menu"
                      onKeyDown={handleMenuArrowKey}
                    >
                      <button
                        type="button"
                        role="menuitem"
                        className="xs-popover-item"
                        onClick={() => void handleImportArchive()}
                      >
                        <PackagePlus size={14} />
                        <span>{t(lang, 'installFromArchive')}</span>
                      </button>
                      <button
                        type="button"
                        role="menuitem"
                        className="xs-popover-item"
                        onClick={() => void handleImportDir()}
                      >
                        <FolderOpen size={14} />
                        <span>{t(lang, 'installFromDir')}</span>
                      </button>
                      {settings.developerMode && (
                        <button
                          type="button"
                          role="menuitem"
                          className="xs-popover-item"
                          onClick={() => void handleMountDevDir()}
                        >
                          <Code2 size={14} />
                          <span>{t(lang, 'mountDevDir')}</span>
                        </button>
                      )}
                    </div>
                  </>
                )}
                <button
                  type="button"
                  className="btn-icon"
                  title={
                    pluginSubTab === 'marketplace'
                      ? isZh
                        ? '刷新插件商店'
                        : 'Refresh Marketplace'
                      : t(lang, 'reloadPlugins')
                  }
                  aria-label={t(lang, 'reloadPlugins')}
                  onClick={() => {
                    if (pluginSubTab === 'marketplace') {
                      void loadRegistry(true).then(() =>
                        showToast(isZh ? '已刷新插件商店' : 'Marketplace refreshed'),
                      );
                    } else {
                      void Promise.all([onReloadPlugins(), loadRegistry(true)]).then(() =>
                        showToast(isZh ? '已重载插件' : 'Plugins reloaded'),
                      );
                    }
                  }}
                >
                  <RefreshCw size={14} />
                </button>
              </div>
            </div>

            {pluginSubTab === 'installed' && (
              <div ref={pluginListRef} className="settings-group">
                {plugins.map((plugin) => {
                  const availableUpdate = updatesById.get(plugin.id);
                  return (
                    <div
                      key={plugin.id}
                      className={`plugin-row ${plugin.state.enabled && plugin.supportedOnCurrentPlatform ? '' : 'is-disabled'} ${plugin.supportedOnCurrentPlatform ? '' : 'is-unsupported'}`}
                    >
                      <button
                        type="button"
                        data-plugin-id={plugin.id}
                        className="plugin-row-main"
                        onClick={() => openPluginDetail(plugin.id)}
                      >
                        <ActionIcon
                          iconType={plugin.builtin?.iconType ?? 'plugin'}
                          iconUrl={plugin.iconUrl}
                          pluginId={plugin.id}
                        />
                        <div className="plugin-meta">
                          <div className="plugin-title-row">
                            <span className="plugin-name">{plugin.manifest.name}</span>
                            {plugin.sourceType === 'external' && (
                              <span className="source-badge external">
                                {t(lang, 'externalBadge')}
                              </span>
                            )}
                            {plugin.isDev && (
                              <span className="source-badge dev">{t(lang, 'devBadge')}</span>
                            )}
                            {plugin.hostVersionCompatible === false && (
                              <span className="source-badge unsupported">
                                {isZh
                                  ? `需要 xstarter ≥ v${plugin.manifest.minHostVersion}`
                                  : `Requires xstarter ≥ v${plugin.manifest.minHostVersion}`}
                              </span>
                            )}
                            {!plugin.supportedOnCurrentPlatform &&
                              plugin.hostVersionCompatible !== false && (
                                <span className="source-badge unsupported">
                                  {t(lang, 'unsupportedPlatformBadge')}
                                </span>
                              )}
                          </div>
                          {plugin.manifest.description && (
                            <p className="plugin-desc">{plugin.manifest.description}</p>
                          )}
                        </div>
                      </button>

                      <div className="plugin-row-controls">
                        {availableUpdate && !plugin.isDev && (
                          <button
                            type="button"
                            className="btn-secondary btn-xs"
                            disabled={installingId === plugin.id}
                            onClick={() => requestInstallOrUpdate(availableUpdate)}
                          >
                            <ArrowUpCircle size={12} />
                            <span>
                              {installingId === plugin.id
                                ? isZh
                                  ? '更新中…'
                                  : 'Updating…'
                                : `v${availableUpdate.version}`}
                            </span>
                          </button>
                        )}
                        {plugin.sourceType === 'external' && (
                          <button
                            type="button"
                            className="btn-icon danger row-reveal-action"
                            title={plugin.isDev ? (isZh ? '取消挂载' : 'Unmount') : t(lang, 'uninstall')}
                            aria-label={t(lang, 'uninstall')}
                            onClick={() =>
                              setConfirmReq({
                                title: plugin.isDev
                                  ? isZh
                                    ? '取消开发挂载'
                                    : 'Unmount Dev Plugin'
                                  : t(lang, 'confirmUninstallTitle'),
                                message: plugin.isDev
                                  ? isZh
                                    ? `取消挂载「${plugin.manifest.name}」？（不会删除本地源码目录）`
                                    : `Unmount "${plugin.manifest.name}"? (Local source folder will not be deleted.)`
                                  : isZh
                                    ? `卸载「${plugin.manifest.name}」并清除本地数据？`
                                    : `Uninstall "${plugin.manifest.name}" and delete its local data?`,
                                confirmLabel: plugin.isDev
                                  ? isZh
                                    ? '取消挂载'
                                    : 'Unmount'
                                  : t(lang, 'uninstall'),
                                cancelLabel: t(lang, 'cancel'),
                                destructive: !plugin.isDev,
                                onConfirm: async () => {
                                  if (plugin.isDev) {
                                    await ipc.unmountDevPlugin(plugin.id);
                                  } else {
                                    await ipc.uninstallExternalPlugin(plugin.id);
                                  }
                                  await onReloadPlugins();
                                  showToast(
                                    plugin.isDev
                                      ? isZh
                                        ? '已取消挂载'
                                        : 'Unmounted'
                                      : isZh
                                        ? '已卸载'
                                        : 'Uninstalled',
                                  );
                                },
                              })
                            }
                          >
                            <Trash2 size={14} />
                          </button>
                        )}
                        <input
                          type="checkbox"
                          role="switch"
                          className="toggle-switch"
                          aria-label={plugin.manifest.name}
                          disabled={!plugin.supportedOnCurrentPlatform}
                          checked={plugin.supportedOnCurrentPlatform && plugin.state.enabled}
                          onChange={(e) => void onTogglePlugin(plugin, e.target.checked)}
                        />
                        <button
                          type="button"
                          className="btn-icon plugin-chevron"
                          title={t(lang, 'configure')}
                          aria-label={`${t(lang, 'configure')} ${plugin.manifest.name}`}
                          onClick={() => openPluginDetail(plugin.id)}
                        >
                          <ChevronRight size={15} />
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}

            {pluginSubTab === 'marketplace' && (
              <div className="market-pane">
                <div className="market-search-row">
                  <input
                    type="search"
                    className="text-input"
                    aria-label={isZh ? '搜索插件市场' : 'Search plugin marketplace'}
                    placeholder={
                      isZh ? '搜索官方外置插件名称、标签或描述…' : 'Search official plugins…'
                    }
                    value={marketQuery}
                    onChange={(e) => setMarketQuery(e.target.value)}
                    onKeyDown={(e) => {
                      if (isImeComposingEvent(e.nativeEvent)) return;
                      if (e.key === 'Enter') {
                        e.preventDefault();
                      } else if (e.key === 'Escape' && marketQuery) {
                        e.preventDefault();
                        e.stopPropagation();
                        setMarketQuery('');
                      }
                    }}
                  />
                </div>

                {marketLoading && !marketIndex && (
                  <div className="market-empty">
                    {isZh ? '正在拉取插件市场索引…' : 'Loading plugin marketplace…'}
                  </div>
                )}

                {marketError && !marketIndex && (
                  <div className="update-banner error">
                    <Info size={15} />
                    <span>{marketError}</span>
                  </div>
                )}

                {marketIndex && filteredMarketPlugins.length === 0 && (
                  <div className="market-empty">
                    {isZh ? '暂无匹配的插件' : 'No matching plugins found'}
                  </div>
                )}

                {filteredMarketPlugins.length > 0 && (
                  <div className="settings-group">
                    {filteredMarketPlugins.map((entry) => {
                      const installed = installedById.get(entry.id);
                      const status = getMarketplaceItemStatus(
                        entry,
                        installed?.manifest.version,
                        platformOs,
                        appInfo?.version,
                      );
                      const isBusy = installingId === entry.id;
                      const sizeLabel = formatFileSize(entry.size);
                      return (
                        <div key={entry.id} className="market-row">
                          <ActionIcon
                            iconType="plugin"
                            iconUrl={entry.iconUrl}
                            pluginId={entry.id}
                          />
                          <div className="plugin-meta">
                            <div className="plugin-title-row">
                              <span className="plugin-name">{entry.name}</span>
                              <span className="version-tag">v{entry.version}</span>
                              {sizeLabel && <span className="muted-text">{sizeLabel}</span>}
                            </div>
                            <p className="plugin-desc">{entry.description}</p>
                            <div className="market-meta-row">
                              <span>{entry.author}</span>
                              {entry.permissions.length > 0 && (
                                <span>
                                  {isZh ? '权限' : 'Perms'}: {entry.permissions.join(', ')}
                                </span>
                              )}
                            </div>
                          </div>
                          <div className="plugin-row-controls">
                            {status === 'not-installed' && (
                              <button
                                type="button"
                                className="btn-primary btn-sm"
                                disabled={isBusy}
                                onClick={() => requestInstallOrUpdate(entry)}
                              >
                                <Download size={13} />
                                <span>
                                  {isBusy ? (isZh ? '安装中…' : 'Installing…') : isZh ? '安装' : 'Install'}
                                </span>
                              </button>
                            )}
                            {status === 'update-available' && (
                              <button
                                type="button"
                                className="btn-primary btn-sm"
                                disabled={isBusy}
                                onClick={() => requestInstallOrUpdate(entry)}
                              >
                                <ArrowUpCircle size={13} />
                                <span>
                                  {isBusy ? (isZh ? '更新中…' : 'Updating…') : isZh ? '更新' : 'Update'}
                                </span>
                              </button>
                            )}
                            {status === 'installed' && (
                              <span className="source-badge external">
                                {isZh ? '已安装' : 'Installed'}
                              </span>
                            )}
                            {status === 'incompatible-platform' && (
                              <span className="source-badge unsupported">
                                {t(lang, 'unsupportedPlatformBadge')}
                              </span>
                            )}
                            {status === 'incompatible-host' && (
                              <span className="source-badge unsupported">
                                {isZh
                                  ? `需 ≥ v${entry.minHostVersion}`
                                  : `Requires ≥ v${entry.minHostVersion}`}
                              </span>
                            )}
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
            )}
          </div>
        )}

        {/* Drill-down: Plugin Detail Configuration */}
        {activeTab === 'plugins' && configuringPlugin && (
          <div className="settings-section">
            <div className="plugin-detail-header">
              <button
                type="button"
                className="btn-icon"
                title={isZh ? '返回插件列表 (Esc)' : 'Back to Plugins (Esc)'}
                aria-label={isZh ? '返回插件列表' : 'Back to Plugins'}
                onClick={exitPluginDetail}
              >
                <ArrowLeft size={16} />
              </button>
              <ActionIcon
                iconType={configuringPlugin.builtin?.iconType ?? 'plugin'}
                iconUrl={configuringPlugin.iconUrl}
                pluginId={configuringPlugin.id}
              />
              <div className="plugin-detail-meta">
                <div className="plugin-detail-title">
                  <h2 className="section-title">{configuringPlugin.manifest.name}</h2>
                  <span className="version-tag">v{configuringPlugin.manifest.version}</span>
                </div>
                {configuringPlugin.manifest.description && (
                  <p className="section-desc">{configuringPlugin.manifest.description}</p>
                )}
              </div>
              <input
                type="checkbox"
                role="switch"
                className="toggle-switch"
                aria-label={configuringPlugin.manifest.name}
                disabled={!configuringPlugin.supportedOnCurrentPlatform}
                checked={
                  configuringPlugin.supportedOnCurrentPlatform && configuringPlugin.state.enabled
                }
                onChange={(e) => void onTogglePlugin(configuringPlugin, e.target.checked)}
              />
            </div>

            {!configuringPlugin.supportedOnCurrentPlatform && (
              <div className="update-banner error">
                <Info size={15} />
                <span>
                  {isZh
                    ? `此插件仅支持 ${(configuringPlugin.manifest.platforms ?? []).map(formatPlatformDisplayName).join(' / ')}，当前系统（${formatPlatformDisplayName(platformOs)}）不可启用。`
                    : `This plugin only supports ${(configuringPlugin.manifest.platforms ?? []).map(formatPlatformDisplayName).join(' / ')} and cannot be enabled on ${formatPlatformDisplayName(platformOs)}.`}
                </span>
              </div>
            )}

            {configuringPlugin.builtin?.renderSettings?.({
              language: lang,
              pluginState: configuringPlugin.state,
              platformOs,
              globalShortcutsSupported,
              onUpdatePluginState,
              showToast,
            })}

            {schemaFields.length > 0 && (
              <div className="settings-group">
                {schemaFields.map((field) => {
                  if (field.type === 'boolean') {
                    const checked =
                      (configuringPlugin.state.config[field.key] as boolean | undefined) ??
                      Boolean(field.default);
                    return (
                      <div key={field.key} className="group-row">
                        <div className="group-row-info">
                          <div className="setting-label">{field.label}</div>
                          {field.description && (
                            <div className="setting-desc">{field.description}</div>
                          )}
                        </div>
                        <input
                          type="checkbox"
                          role="switch"
                          className="toggle-switch"
                          aria-label={field.label}
                          checked={checked}
                          onChange={(e) =>
                            void onUpdatePluginState({
                              ...configuringPlugin.state,
                              config: {
                                ...configuringPlugin.state.config,
                                [field.key]: e.target.checked,
                              },
                            })
                          }
                        />
                      </div>
                    );
                  }
                  if (field.type === 'select' && Array.isArray(field.options)) {
                    const currentVal = String(
                      configuringPlugin.state.config[field.key] ?? field.default ?? '',
                    );
                    return (
                      <div key={field.key} className="group-row">
                        <div className="group-row-info">
                          <div className="setting-label">{field.label}</div>
                          {field.description && (
                            <div className="setting-desc">{field.description}</div>
                          )}
                        </div>
                        <select
                          className="select-input"
                          aria-label={field.label}
                          value={currentVal}
                          onChange={(e) => {
                            const matched = field.options?.find(
                              (o) => String(o) === e.target.value,
                            );
                            void onUpdatePluginState({
                              ...configuringPlugin.state,
                              config: {
                                ...configuringPlugin.state.config,
                                [field.key]: matched ?? e.target.value,
                              },
                            });
                          }}
                        >
                          {field.options.map((opt) => (
                            <option key={String(opt)} value={String(opt)}>
                              {String(opt)}
                            </option>
                          ))}
                        </select>
                      </div>
                    );
                  }
                  return null;
                })}
              </div>
            )}

            <details className="xs-disclosure">
              <summary>{isZh ? '触发别名与权限' : 'Aliases & Permissions'}</summary>
              <div className="xs-disclosure-body">
                <div className="config-field">
                  <label htmlFor={`aliases-${configuringPlugin.id}`}>
                    {t(lang, 'customAliases')}
                  </label>
                  <input
                    id={`aliases-${configuringPlugin.id}`}
                    key={configuringPlugin.id}
                    type="text"
                    className="text-input"
                    defaultValue={(configuringPlugin.state.customKeywords ?? []).join(', ')}
                    placeholder={isZh ? '逗号分隔，如 fmt, json' : 'Comma-separated, e.g. fmt, json'}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter' && !isImeComposingEvent(e.nativeEvent)) {
                        e.preventDefault();
                        e.currentTarget.blur();
                      }
                    }}
                    onBlur={(e) => {
                      const nextAliases = e.target.value
                        .split(/[,，]/)
                        .map((s) => s.trim())
                        .filter(Boolean);
                      void onUpdatePluginState({
                        ...configuringPlugin.state,
                        customKeywords: nextAliases,
                      });
                    }}
                  />
                </div>

                <div className="perm-row">
                  <span className="perm-label">{t(lang, 'supportedPlatforms')}</span>
                  {!configuringPlugin.manifest.platforms ||
                  configuringPlugin.manifest.platforms.length === 0 ? (
                    <span className="muted-text">{t(lang, 'allPlatforms')}</span>
                  ) : (
                    configuringPlugin.manifest.platforms.map((plat) => (
                      <span key={plat} className="perm-badge">
                        {formatPlatformDisplayName(plat)}
                      </span>
                    ))
                  )}
                </div>

                <div className="perm-row">
                  <span className="perm-label">{t(lang, 'permissions')}</span>
                  {configuringPlugin.manifest.permissions.length === 0 ? (
                    <span className="muted-text">{t(lang, 'noPermissions')}</span>
                  ) : (
                    configuringPlugin.manifest.permissions.map((perm) => (
                      <span key={perm} className="perm-badge">
                        {perm}
                      </span>
                    ))
                  )}
                </div>
              </div>
            </details>
          </div>
        )}

        {/* Tab 2: General Settings */}
        {activeTab === 'general' && (
          <div className="settings-section">
            <h2 className="section-title">{t(lang, 'tabGeneral')}</h2>

            <div className="settings-group">
              <div className="group-row">
                <div className="group-row-info">
                  <div className="setting-label">{t(lang, 'hotkeyLabel')}</div>
                  {!globalShortcutsSupported && (
                    <div className="setting-desc">
                      {isZh
                        ? '检测到 Wayland 会话：请在系统快捷键中绑定命令 '
                        : 'Wayland session detected: bind in system shortcuts: '}
                      <code>xstarter --toggle</code>
                    </div>
                  )}
                  {hotkeyError && <div className="error-text">{hotkeyError}</div>}
                </div>
                <HotkeyRecorder
                  value={settings.hotkey}
                  language={lang}
                  platformOs={platformOs}
                  disabled={!globalShortcutsSupported}
                  defaultValue="Alt+Space"
                  onError={setHotkeyError}
                  onChange={async (combo) => {
                    await onUpdateHotkey(combo);
                    const label = formatShortcutForDisplay(combo, platformOs);
                    showToast(isZh ? `快捷键已设为 ${label}` : `Shortcut set to ${label}`);
                  }}
                />
              </div>

              <div className="group-row">
                <div className="group-row-info">
                  <div className="setting-label">{t(lang, 'autostartLabel')}</div>
                </div>
                <input
                  type="checkbox"
                  role="switch"
                  className="toggle-switch"
                  aria-label={t(lang, 'autostartLabel')}
                  checked={settings.autostart}
                  onChange={(e) =>
                    void onUpdateSettings({ ...settings, autostart: e.target.checked })
                  }
                />
              </div>

              <div className="group-row">
                <div className="group-row-info">
                  <div className="setting-label">{t(lang, 'hideOnBlurLabel')}</div>
                </div>
                <input
                  type="checkbox"
                  role="switch"
                  className="toggle-switch"
                  aria-label={t(lang, 'hideOnBlurLabel')}
                  checked={settings.hideOnBlur}
                  onChange={(e) =>
                    void onUpdateSettings({ ...settings, hideOnBlur: e.target.checked })
                  }
                />
              </div>

              <div className="group-row">
                <div className="group-row-info">
                  <div className="setting-label">{t(lang, 'themeLabel')}</div>
                </div>
                <div
                  className="segmented-tabs"
                  role="radiogroup"
                  aria-label={t(lang, 'themeLabel')}
                  onKeyDown={handleSegmentedArrowKey}
                >
                  <button
                    type="button"
                    role="radio"
                    aria-checked={settings.theme === 'system'}
                    className={`seg-btn ${settings.theme === 'system' ? 'active' : ''}`}
                    title={
                      isZh
                        ? `跟随系统（当前${systemPrefersDark ? '深色' : '浅色'}）`
                        : `System (currently ${systemPrefersDark ? 'Dark' : 'Light'})`
                    }
                    onClick={() => void onUpdateSettings({ ...settings, theme: 'system' })}
                  >
                    <span>{t(lang, 'themeSystem')}</span>
                    <span className="seg-os-icon" aria-hidden="true">
                      {systemPrefersDark ? <Moon size={11} /> : <Sun size={11} />}
                    </span>
                  </button>
                  <button
                    type="button"
                    role="radio"
                    aria-checked={settings.theme === 'light'}
                    className={`seg-btn ${settings.theme === 'light' ? 'active' : ''}`}
                    onClick={() => void onUpdateSettings({ ...settings, theme: 'light' })}
                  >
                    {t(lang, 'themeLight')}
                  </button>
                  <button
                    type="button"
                    role="radio"
                    aria-checked={settings.theme === 'dark'}
                    className={`seg-btn ${settings.theme === 'dark' ? 'active' : ''}`}
                    onClick={() => void onUpdateSettings({ ...settings, theme: 'dark' })}
                  >
                    {t(lang, 'themeDark')}
                  </button>
                </div>
              </div>

              <div className="group-row group-row-stack">
                <div className="group-row-info">
                  <div className="setting-label">{t(lang, 'themePresetLabel')}</div>
                </div>
                <div
                  className="theme-preset-grid"
                  role="radiogroup"
                  aria-label={t(lang, 'themePresetLabel')}
                  onKeyDown={handleSegmentedArrowKey}
                >
                  {THEME_PRESETS.map((preset) => {
                    const active = settings.themePreset === preset.id;
                    return (
                      <button
                        key={preset.id}
                        type="button"
                        role="radio"
                        aria-checked={active}
                        className={`theme-preset-chip ${active ? 'active' : ''}`}
                        onClick={() =>
                          void onUpdateSettings({ ...settings, themePreset: preset.id })
                        }
                      >
                        <span
                          className="theme-dot"
                          aria-hidden="true"
                          style={{
                            backgroundColor: isDarkActive
                              ? preset.swatchDark
                              : preset.swatchLight,
                          }}
                        />
                        <span>{getThemePresetLabel(preset, lang)}</span>
                      </button>
                    );
                  })}
                </div>
              </div>

              <div className="group-row">
                <div className="group-row-info">
                  <div className="setting-label">{t(lang, 'languageLabel')}</div>
                </div>
                <select
                  className="select-input"
                  aria-label={t(lang, 'languageLabel')}
                  value={settings.language}
                  onChange={(e) =>
                    void onUpdateSettings({
                      ...settings,
                      language: e.target.value as 'zh-CN' | 'en-US',
                    })
                  }
                >
                  <option value="zh-CN">简体中文</option>
                  <option value="en-US">English</option>
                </select>
              </div>

              <div className="group-row">
                <div className="group-row-info">
                  <div className="setting-label">{t(lang, 'developerModeLabel')}</div>
                  <div className="setting-desc">{t(lang, 'developerModeDesc')}</div>
                </div>
                <input
                  type="checkbox"
                  role="switch"
                  className="toggle-switch"
                  aria-label={t(lang, 'developerModeLabel')}
                  checked={Boolean(settings.developerMode)}
                  onChange={(e) =>
                    void onUpdateSettings({ ...settings, developerMode: e.target.checked })
                  }
                />
              </div>
            </div>

            <details className="xs-disclosure">
              <summary>{t(lang, 'registryReserved')}</summary>
              <div className="xs-disclosure-body">
                <div className="config-field">
                  <label htmlFor="mirror-prefix-input">{t(lang, 'mirrorPrefixLabel')}</label>
                  <div className="inline-form-row">
                    <input
                      id="mirror-prefix-input"
                      type="url"
                      className="text-input"
                      value={mirrorPrefixInput}
                      placeholder={t(lang, 'mirrorPrefixPlaceholder')}
                      onChange={(e) => setMirrorPrefixInput(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter' && !isImeComposingEvent(e.nativeEvent)) {
                          e.preventDefault();
                          e.currentTarget.blur();
                        }
                      }}
                      onBlur={() => {
                        const nextPrefix = mirrorPrefixInput.trim();
                        if (nextPrefix !== (settings.downloadMirrorPrefix ?? '')) {
                          void onUpdateSettings({
                            ...settings,
                            downloadMirrorPrefix: nextPrefix,
                          });
                        }
                      }}
                    />
                  </div>
                </div>
                <form
                  className="inline-form-row"
                  onSubmit={(e) => {
                    e.preventDefault();
                    const u = registryUrlInput.trim();
                    if (!u) return;
                    if (!settings.registryUrls.includes(u)) {
                      void onUpdateSettings({
                        ...settings,
                        registryUrls: [...settings.registryUrls, u],
                      });
                    }
                    setRegistryUrlInput('');
                  }}
                >
                  <input
                    type="url"
                    className="text-input"
                    aria-label={t(lang, 'registryReserved')}
                    value={registryUrlInput}
                    placeholder="https://example.com/registry/index.json"
                    onChange={(e) => setRegistryUrlInput(e.target.value)}
                  />
                  <button
                    type="submit"
                    className="btn-secondary"
                    aria-label={isZh ? '添加源' : 'Add registry'}
                  >
                    <Plus size={14} />
                  </button>
                </form>
                {settings.registryUrls.length > 0 && (
                  <ul className="simple-list">
                    {settings.registryUrls.map((url) => (
                      <li key={url}>
                        <span className="mono-text">{url}</span>
                        <button
                          type="button"
                          className="btn-icon danger row-reveal-action"
                          aria-label={t(lang, 'delete')}
                          onClick={() =>
                            void onUpdateSettings({
                              ...settings,
                              registryUrls: settings.registryUrls.filter((x) => x !== url),
                            })
                          }
                        >
                          <Trash2 size={13} />
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            </details>
          </div>
        )}

        {/* Tab 3: About & Updates */}
        {activeTab === 'about' && (
          <AboutSection
            settings={settings}
            appInfo={appInfo}
            updateOutcome={updateOutcome}
            checkingUpdate={checkingUpdate}
            onCheckUpdates={onCheckUpdates}
            showToast={showToast}
          />
        )}
      </section>

      <ConfirmDialog request={confirmReq} onDismiss={() => setConfirmReq(null)} />
    </div>
  );
}
