import { useCallback, useEffect, useId, useMemo, useRef, useState } from 'react';
import {
  ArrowLeft,
  ArrowUpCircle,
  CornerDownLeft,
  Search,
  Settings as SettingsIcon,
  X,
} from 'lucide-react';
import { isPluginSupportedOnPlatform } from '@xstarter/plugin-sdk';
import {
  DEFAULT_SETTINGS,
  ipc,
  type AppEntry,
  type AppInfo,
  type AppSettings,
  type InstalledExternalPlugin,
  type PluginStateRecord,
  type UsageStat,
} from '../core/ipc/client';
import { t } from '../core/i18n';
import { detectRuntimePlatform, isMacOs } from '../core/platform';
import {
  applyThemeToDocument,
  COLOR_SCHEME_STORAGE_KEY,
  normalizeThemePreset,
  THEME_PRESET_STORAGE_KEY,
} from '../core/theme';
import type { LauncherActionItem, UnifiedPluginRecord } from '../core/registry/types';
import { routeSearchQuery } from '../core/router/engine';
import { checkForUpdates, type UpdateCheckOutcome } from '../core/updater';
import {
  queryExternalPluginWorker,
  terminateExternalPluginWorker,
} from '../core/sandbox/ExternalPluginWorker';
import { PluginSandboxFrame } from '../core/sandbox/PluginSandboxFrame';
import { BUILTIN_PLUGINS } from '../plugins';
import { ActionIcon } from '../components/ActionIcon';
import { ConfirmDialog, type ConfirmDialogRequest } from '../components/ConfirmDialog';
import { wireHintTooltips } from '../core/tooltip';
import { SettingsView, type SettingsTab } from '../views/SettingsView';
import { findOpenPopover, resolveGlobalKeyAction } from './keyboard';

type ActiveViewState =
  | { kind: 'launcher' }
  | { kind: 'settings'; tab: SettingsTab }
  | { kind: 'plugin'; pluginId: string; initialQuery?: string; triggerId?: string };

export function App() {
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [appInfo, setAppInfo] = useState<AppInfo | null>(null);
  const [externalPlugins, setExternalPlugins] = useState<InstalledExternalPlugin[]>([]);
  const [pluginStates, setPluginStates] = useState<PluginStateRecord[]>([]);
  const [apps, setApps] = useState<AppEntry[]>([]);
  const [usageStats, setUsageStats] = useState<UsageStat[]>([]);
  const [query, setQuery] = useState('');
  const [activeView, setActiveView] = useState<ActiveViewState>({ kind: 'launcher' });
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [externalInlineItems, setExternalInlineItems] = useState<LauncherActionItem[]>([]);
  const [toast, setToast] = useState<string | null>(null);
  const [confirmReq, setConfirmReq] = useState<ConfirmDialogRequest | null>(null);
  const [updateOutcome, setUpdateOutcome] = useState<UpdateCheckOutcome | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [systemPrefersDark, setSystemPrefersDark] = useState(() =>
    typeof window !== 'undefined'
      ? window.matchMedia('(prefers-color-scheme: dark)').matches
      : false,
  );

  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const toastTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const listContainerRef = useRef<HTMLDivElement | null>(null);
  const tooltipBaseId = `xs-tip-${useId().replace(/[^a-zA-Z0-9_-]/g, '')}`;
  const startupUpdateCheckedRef = useRef(false);
  const updateCheckSeqRef = useRef(0);
  const updateAbortRef = useRef<AbortController | null>(null);
  const updateOutcomeRef = useRef<UpdateCheckOutcome | null>(updateOutcome);
  updateOutcomeRef.current = updateOutcome;
  const checkingUpdateRef = useRef(checkingUpdate);
  checkingUpdateRef.current = checkingUpdate;
  const activeViewRef = useRef<ActiveViewState>(activeView);
  activeViewRef.current = activeView;

  const showToast = useCallback((msg: string) => {
    setToast(msg);
    if (toastTimerRef.current) clearTimeout(toastTimerRef.current);
    toastTimerRef.current = setTimeout(() => setToast(null), 2600);
  }, []);

  const hideWindow = useCallback(async () => {
    await ipc.hideMainWindow();
  }, []);

  // Track OS color scheme & cross-tab storage sync for theme settings
  useEffect(() => {
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = (e: MediaQueryListEvent) => setSystemPrefersDark(e.matches);
    mq.addEventListener('change', onChange);

    const onStorage = (e: StorageEvent) => {
      if (e.key === COLOR_SCHEME_STORAGE_KEY) {
        const nextMode =
          e.newValue === 'light' || e.newValue === 'dark' ? e.newValue : 'system';
        setSettings((prev) => (prev.theme === nextMode ? prev : { ...prev, theme: nextMode }));
      } else if (e.key === THEME_PRESET_STORAGE_KEY) {
        const nextPreset = normalizeThemePreset(e.newValue);
        setSettings((prev) =>
          prev.themePreset === nextPreset ? prev : { ...prev, themePreset: nextPreset },
        );
      }
    };
    window.addEventListener('storage', onStorage);
    return () => {
      mq.removeEventListener('change', onChange);
      window.removeEventListener('storage', onStorage);
    };
  }, []);

  useEffect(() => {
    applyThemeToDocument(settings.theme, settings.themePreset);
  }, [settings.theme, settings.themePreset]);

  const resolvedTheme: 'light' | 'dark' =
    settings.theme === 'system' ? (systemPrefersDark ? 'dark' : 'light') : settings.theme;

  // Bootstrap initial data from Rust backend
  const loadBootstrap = useCallback(async () => {
    const [info, s, ext, states, appList, stats] = await Promise.all([
      ipc.getAppInfo(),
      ipc.getSettings(),
      ipc.listExternalPlugins(),
      ipc.getPluginStates(),
      ipc.listApps(),
      ipc.getUsageStats(),
    ]);
    setAppInfo(info);
    setSettings(s);
    setExternalPlugins(ext);
    setPluginStates(states);
    setApps(appList);
    setUsageStats(stats);
    if (info.initialView === 'clipboard') {
      setActiveView({ kind: 'plugin', pluginId: 'builtin.clipboard' });
    } else if (info.initialView === 'settings') {
      setActiveView({ kind: 'settings', tab: 'plugins' });
    }
  }, []);

  useEffect(() => {
    void loadBootstrap();
  }, [loadBootstrap]);

  const handleCheckUpdates = useCallback(async (): Promise<UpdateCheckOutcome> => {
    const currentVersion = appInfo?.version ?? '0.0.3';
    updateAbortRef.current?.abort();
    const controller = new AbortController();
    updateAbortRef.current = controller;
    const seq = ++updateCheckSeqRef.current;
    setCheckingUpdate(true);
    try {
      const res = await checkForUpdates(
        currentVersion,
        appInfo ? { os: appInfo.os, arch: appInfo.arch } : undefined,
        controller.signal,
      );
      if (seq === updateCheckSeqRef.current) {
        setUpdateOutcome(res);
      }
      return res;
    } finally {
      if (seq === updateCheckSeqRef.current) {
        setCheckingUpdate(false);
      }
    }
  }, [appInfo]);

  const handleCheckUpdatesRef = useRef(handleCheckUpdates);
  handleCheckUpdatesRef.current = handleCheckUpdates;

  // Silent startup check once app info is ready; records available/up-to-date silently and ignores errors
  useEffect(() => {
    if (!appInfo || startupUpdateCheckedRef.current) return;
    let cancelled = false;
    const controller = new AbortController();
    const timer = window.setTimeout(() => {
      if (cancelled || startupUpdateCheckedRef.current) return;
      startupUpdateCheckedRef.current = true;
      const seqAtStart = updateCheckSeqRef.current;
      void checkForUpdates(
        appInfo.version,
        { os: appInfo.os, arch: appInfo.arch },
        controller.signal,
      ).then((res) => {
        if (cancelled || seqAtStart !== updateCheckSeqRef.current) return;
        if (res.status === 'available' || res.status === 'up-to-date') {
          setUpdateOutcome((prev) => prev ?? res);
        }
      });
    }, 2500);
    return () => {
      cancelled = true;
      controller.abort();
      window.clearTimeout(timer);
    };
  }, [appInfo]);

  // Listen to backend Tauri events (global shortcut show, tray settings, apps refreshed)
  useEffect(() => {
    const unlisteners: Array<() => void> = [];
    void Promise.all([
      ipc.listenEvent('xstarter://window-shown', () => {
        setTimeout(() => {
          searchInputRef.current?.focus();
          searchInputRef.current?.select();
        }, 20);
      }),
      ipc.listenEvent('xstarter://open-settings', () => {
        setActiveView({ kind: 'settings', tab: 'plugins' });
        setQuery('');
      }),
      ipc.listenEvent('xstarter://open-about', () => {
        setActiveView({ kind: 'settings', tab: 'about' });
        setQuery('');
        if (!updateOutcomeRef.current && !checkingUpdateRef.current) {
          void handleCheckUpdatesRef.current();
        }
      }),
      ipc.listenEvent<boolean>('xstarter://open-clipboard', (allowToggleHide) => {
        const current = activeViewRef.current;
        if (
          allowToggleHide &&
          current.kind === 'plugin' &&
          current.pluginId === 'builtin.clipboard'
        ) {
          void ipc.hideMainWindow();
          return;
        }
        setActiveView({ kind: 'plugin', pluginId: 'builtin.clipboard' });
        setQuery('');
        setTimeout(() => {
          searchInputRef.current?.focus();
        }, 20);
      }),
      ipc.listenEvent('xstarter://apps-updated', async () => {
        const latest = await ipc.listApps();
        setApps(latest);
      }),
    ]).then((fns) => unlisteners.push(...fns));

    return () => {
      unlisteners.forEach((u) => u());
    };
  }, []);

  const currentOs = useMemo(() => detectRuntimePlatform(appInfo?.os), [appInfo?.os]);
  const globalShortcutsSupported = appInfo?.globalShortcutsSupported ?? true;

  // Build unified plugin registry (built-in + external + persisted states)
  const plugins = useMemo<UnifiedPluginRecord[]>(() => {
    const stateMap = new Map<string, PluginStateRecord>();
    for (const rec of pluginStates) {
      stateMap.set(rec.pluginId, rec);
    }

    const builtinRecords: UnifiedPluginRecord[] = BUILTIN_PLUGINS.map((bp) => {
      const saved = stateMap.get(bp.manifest.id);
      const mergedConfig = { ...bp.defaultConfig, ...(saved?.config ?? {}) };
      const supported = isPluginSupportedOnPlatform(bp.manifest, currentOs);
      const state: PluginStateRecord = saved
        ? { ...saved, enabled: supported && saved.enabled, config: mergedConfig }
        : {
            pluginId: bp.manifest.id,
            enabled: supported && bp.defaultEnabled,
            customKeywords: [],
            config: mergedConfig,
            sourceType: 'builtin',
            installedAt: 0,
          };
      return {
        id: bp.manifest.id,
        sourceType: 'builtin',
        manifest: bp.manifest,
        state,
        supportedOnCurrentPlatform: supported,
        builtin: bp,
      };
    });

    const externalRecords: UnifiedPluginRecord[] = externalPlugins.map((ext) => {
      const saved = stateMap.get(ext.manifest.id);
      const hostCompatible = ext.hostVersionCompatible ?? true;
      const supported =
        ext.supportedOnCurrentPlatform &&
        hostCompatible &&
        isPluginSupportedOnPlatform(ext.manifest, currentOs);
      const state: PluginStateRecord = saved
        ? { ...saved, enabled: supported && saved.enabled }
        : {
            pluginId: ext.manifest.id,
            enabled: supported,
            customKeywords: [],
            config: {},
            sourceType: 'external',
            installedAt: Date.now(),
          };
      return {
        id: ext.manifest.id,
        sourceType: 'external',
        manifest: ext.manifest,
        state,
        supportedOnCurrentPlatform: supported,
        hostVersionCompatible: hostCompatible,
        isDev: ext.isDev ?? false,
        devUrl: ext.devUrl ?? null,
        iconUrl: ext.iconUrl,
      };
    });

    return [...builtinRecords, ...externalRecords];
  }, [pluginStates, externalPlugins, currentOs]);

  const usageMap = useMemo(() => {
    const m = new Map<string, UsageStat>();
    for (const stat of usageStats) m.set(stat.itemKey, stat);
    return m;
  }, [usageStats]);

  const openPluginView = useCallback((pluginId: string, initialQuery?: string, triggerId?: string) => {
    setActiveView({ kind: 'plugin', pluginId, initialQuery, triggerId });
    setQuery(initialQuery ?? '');
    setTimeout(() => searchInputRef.current?.focus(), 20);
  }, []);

  const openSettings = useCallback((tab: SettingsTab = 'plugins') => {
    setActiveView({ kind: 'settings', tab });
    setQuery('');
  }, []);

  const returnToLauncher = useCallback(() => {
    setActiveView({ kind: 'launcher' });
    setQuery('');
    setTimeout(() => searchInputRef.current?.focus(), 20);
  }, []);

  // Synchronous hybrid route evaluation
  const syncResults = useMemo(() => {
    if (activeView.kind !== 'launcher') return [];
    return routeSearchQuery({
      query,
      plugins,
      apps,
      usageMap,
      settings,
      platformOs: currentOs,
      showToast,
      hideWindow,
      openPluginView,
      openSettings,
    });
  }, [
    activeView.kind,
    query,
    plugins,
    apps,
    usageMap,
    settings,
    currentOs,
    showToast,
    hideWindow,
    openPluginView,
    openSettings,
  ]);

  // Asynchronous external Worker inline queries (with debounce & timeout fuse)
  useEffect(() => {
    if (activeView.kind !== 'launcher' || !query.trim()) {
      setExternalInlineItems([]);
      return;
    }
    const workerPlugins = plugins.filter(
      (p) =>
        p.sourceType === 'external' &&
        p.supportedOnCurrentPlatform &&
        p.state.enabled &&
        p.manifest.modes.includes('inline') &&
        Boolean(p.manifest.entry?.worker),
    );
    if (workerPlugins.length === 0) {
      setExternalInlineItems([]);
      return;
    }

    let cancelled = false;
    const timer = setTimeout(async () => {
      const batches = await Promise.all(
        workerPlugins.map(async (p) => {
          const items = await queryExternalPluginWorker(p.manifest, query.trim());
          return items.map<LauncherActionItem>((it) => ({
            id: `ext:${p.id}:${it.id}`,
            pluginId: p.id,
            title: it.title,
            subtitle: it.subtitle,
            badge: it.badge || p.manifest.name,
            iconType: 'plugin',
            iconUrl: p.iconUrl,
            score: it.score ?? 85,
            kind: it.enterView ? 'enter-view' : 'execute',
            execute: async () => {
              if (it.enterView) {
                openPluginView(p.id, query.trim());
              } else if (it.copyText) {
                await ipc.writeClipboardText(it.copyText);
                showToast(t(settings.language, 'copied'));
                await hideWindow();
              }
            },
          }));
        }),
      );
      if (!cancelled) {
        setExternalInlineItems(batches.flat());
      }
    }, 60);

    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [activeView.kind, query, plugins, openPluginView, showToast, hideWindow, settings.language]);

  const results = useMemo(() => {
    if (externalInlineItems.length === 0) return syncResults;
    return [...syncResults, ...externalInlineItems].sort((a, b) => b.score - a.score).slice(0, 24);
  }, [syncResults, externalInlineItems]);

  useEffect(() => {
    setSelectedIndex(0);
  }, [query, activeView.kind]);

  // Keep selected row visible during keyboard navigation
  useEffect(() => {
    const row = listContainerRef.current?.querySelector<HTMLElement>(`[data-idx="${selectedIndex}"]`);
    row?.scrollIntoView({ block: 'nearest' });
  }, [selectedIndex]);

  // Wire ARIA semantics for dynamically rendered hover path tooltips
  useEffect(() => {
    if (activeView.kind === 'launcher' && results.length > 0) {
      wireHintTooltips(listContainerRef.current);
    }
  }, [activeView.kind, results]);

  // Dynamically resize Tauri window to match launcher content or plugin panel
  useEffect(() => {
    if (activeView.kind === 'settings' || activeView.kind === 'plugin') {
      void ipc.setWindowSize(780, 560);
      return;
    }
    const headerHeight = 56;
    const footerHeight = results.length > 0 ? 32 : 0;
    const rowHeight = 48;
    const listPadding = results.length > 0 ? 12 : 0;
    const visibleRows = Math.min(results.length, 8);
    const totalHeight =
      results.length === 0 && query.trim()
        ? headerHeight + 76
        : headerHeight + visibleRows * rowHeight + listPadding + footerHeight;
    void ipc.setWindowSize(720, Math.max(60, Math.min(500, totalHeight)));
  }, [activeView.kind, results.length, query]);

  const executeItem = useCallback(
    async (item: LauncherActionItem) => {
      const run = async () => {
        try {
          if (item.usageKey) {
            void ipc.recordUsage(item.usageKey, item.pluginId).then(async () => {
              const stats = await ipc.getUsageStats();
              setUsageStats(stats);
            });
          }
          await item.execute?.();
        } catch (err) {
          showToast(err instanceof Error ? err.message : String(err));
        }
      };

      if (item.requiresConfirmation) {
        setConfirmReq({
          title: item.requiresConfirmation.title,
          message: item.requiresConfirmation.message,
          confirmLabel: item.requiresConfirmation.confirmLabel,
          cancelLabel: t(settings.language, 'cancel'),
          destructive: true,
          onConfirm: run,
        });
        return;
      }
      await run();
    },
    [settings.language, showToast],
  );

  // Global window-level keyboard shortcuts (works even when focus falls to document.body, e.g. Settings)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target instanceof HTMLElement ? e.target : null;
      const openPopover = findOpenPopover();
      const selected = results[selectedIndex];

      const action = resolveGlobalKeyAction({
        key: e.key,
        ctrlKey: e.ctrlKey,
        metaKey: e.metaKey,
        isComposing: e.isComposing,
        keyCode: e.keyCode,
        defaultPrevented: e.defaultPrevented,
        activeViewKind: activeView.kind,
        queryLength: query.length,
        hasOpenDialog: Boolean(confirmReq || document.querySelector('dialog[open]')),
        hasOpenPopover: Boolean(openPopover),
        isRecordingHotkey: Boolean(document.querySelector('.hotkey-trigger.is-recording')),
        inHeaderAction: Boolean(target?.closest('.search-bar-right, .plugin-chip')),
        selectedKind: selected?.kind ?? null,
      });

      switch (action.type) {
        case 'none':
          return;
        case 'toggle-settings':
          e.preventDefault();
          if (activeView.kind === 'settings') {
            returnToLauncher();
          } else {
            openSettings('plugins');
          }
          return;
        case 'close-popover':
          e.preventDefault();
          (openPopover as (HTMLElement & { hidePopover?: () => void }) | null)?.hidePopover?.();
          return;
        case 'clear-query':
          e.preventDefault();
          setQuery('');
          searchInputRef.current?.focus();
          return;
        case 'return-launcher':
          e.preventDefault();
          returnToLauncher();
          return;
        case 'hide-window':
          e.preventDefault();
          void hideWindow();
          return;
        case 'move-selection':
          e.preventDefault();
          setSelectedIndex((prev) =>
            results.length ? (prev + action.delta + results.length) % results.length : 0,
          );
          return;
        case 'execute-selected':
          if (!selected) return;
          e.preventDefault();
          void executeItem(selected);
          return;
      }
    };

    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [
    activeView.kind,
    confirmReq,
    executeItem,
    hideWindow,
    openSettings,
    query.length,
    results,
    returnToLauncher,
    selectedIndex,
  ]);

  // Settings & plugin mutations
  const handleUpdateSettings = async (next: AppSettings) => {
    try {
      const saved = await ipc.updateSettings(next);
      setSettings(saved);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const handleUpdateHotkey = async (hotkey: string) => {
    const saved = await ipc.updateGlobalShortcut(hotkey);
    setSettings(saved);
  };

  const handleTogglePlugin = async (plugin: UnifiedPluginRecord, enabled: boolean) => {
    if (enabled && !plugin.supportedOnCurrentPlatform) {
      showToast(t(settings.language, 'unsupportedPlatformBadge'));
      return;
    }
    await ipc.setPluginEnabled(plugin.id, enabled, plugin.sourceType);
    if (!enabled && plugin.sourceType === 'external') {
      terminateExternalPluginWorker(plugin.id);
    }
    const latestStates = await ipc.getPluginStates();
    setPluginStates(latestStates);
  };

  const handleUpdatePluginState = async (record: PluginStateRecord) => {
    await ipc.updatePluginState(record);
    const latestStates = await ipc.getPluginStates();
    setPluginStates(latestStates);
  };

  const handleReloadPlugins = async () => {
    const [ext, states] = await Promise.all([
      ipc.reloadExternalPlugins(),
      ipc.getPluginStates(),
    ]);
    setExternalPlugins(ext);
    setPluginStates(states);
  };

  const activePlugin =
    activeView.kind === 'plugin'
      ? plugins.find((p) => p.id === activeView.pluginId) ?? null
      : null;
  const selectedItem = results[selectedIndex] ?? null;
  const availableUpdateVersion =
    updateOutcome?.status === 'available' ? updateOutcome.release.version : null;

  return (
    <div className="launcher-shell">
      {/* Top Search & Navigation Bar */}
      <header className="search-bar" data-tauri-drag-region>
        {activeView.kind !== 'launcher' ? (
          <button
            type="button"
            className="plugin-chip"
            onClick={returnToLauncher}
            title={`${t(settings.language, 'escBack')} (Esc)`}
          >
            <ArrowLeft size={14} />
            <span>
              {activeView.kind === 'settings'
                ? t(settings.language, 'settingsTitle')
                : activePlugin?.manifest.name ?? activeView.pluginId}
            </span>
          </button>
        ) : (
          <span className="search-icon" aria-hidden="true">
            <Search size={17} />
          </span>
        )}

        {activeView.kind === 'settings' ? (
          <div className="settings-bar-spacer" data-tauri-drag-region />
        ) : (
          <input
            ref={searchInputRef}
            type="text"
            className="search-input"
            aria-label={
              activeView.kind === 'plugin'
                ? t(settings.language, 'pluginSearchPlaceholder')
                : t(settings.language, 'searchPlaceholder')
            }
            autoFocus
            spellCheck={false}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={
              activeView.kind === 'plugin'
                ? t(settings.language, 'pluginSearchPlaceholder')
                : t(settings.language, 'searchPlaceholder')
            }
          />
        )}

        <div className="search-bar-right">
          {activeView.kind === 'settings' && (
            <span className="header-esc-hint" aria-hidden="true">
              <kbd>Esc</kbd> {t(settings.language, 'escBack')}
            </span>
          )}
          {activeView.kind !== 'settings' && query.length > 0 && (
            <button
              type="button"
              className="btn-icon btn-clear-query"
              aria-label={settings.language === 'zh-CN' ? '清空' : 'Clear'}
              onClick={() => {
                setQuery('');
                searchInputRef.current?.focus();
              }}
            >
              <X size={14} />
            </button>
          )}
          {activeView.kind !== 'settings' && availableUpdateVersion && (
            <button
              type="button"
              className="btn-icon btn-update-available"
              title={
                settings.language === 'zh-CN'
                  ? `发现新版本 v${availableUpdateVersion}（点击查看）`
                  : `v${availableUpdateVersion} available (click to view)`
              }
              aria-label={
                settings.language === 'zh-CN'
                  ? `发现新版本 v${availableUpdateVersion}`
                  : `Update v${availableUpdateVersion} available`
              }
              onClick={() => openSettings('about')}
            >
              <ArrowUpCircle size={16} aria-hidden="true" />
              <span className="update-dot" aria-hidden="true" />
            </button>
          )}
          {activeView.kind !== 'settings' && (
            <button
              type="button"
              className="btn-icon"
              title={`${t(settings.language, 'settingsTitle')} (${isMacOs(currentOs) ? '⌘,' : 'Ctrl+,'})`}
              aria-label={t(settings.language, 'settingsTitle')}
              onClick={() => openSettings('plugins')}
            >
              <SettingsIcon size={16} aria-hidden="true" />
            </button>
          )}
        </div>
      </header>

      {/* Main Dynamic Body */}
      {activeView.kind === 'launcher' && (
        <>
          {results.length > 0 && (
            <>
              <div ref={listContainerRef} className="results-list scroller" role="listbox">
                {results.map((item, idx) => {
                  const tooltipId = item.tooltip ? `${tooltipBaseId}-${idx}` : undefined;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      role="option"
                      aria-selected={idx === selectedIndex}
                      data-idx={idx}
                      className={`result-row ${idx === selectedIndex ? 'selected' : ''}`}
                      {...(tooltipId ? ({ interestfor: tooltipId } as Record<string, unknown>) : {})}
                      onMouseDown={(e) => e.preventDefault()}
                      onMouseEnter={() => setSelectedIndex(idx)}
                      onClick={() => void executeItem(item)}
                    >
                      <ActionIcon
                        iconType={item.iconType}
                        iconPath={item.iconPath}
                        iconUrl={item.iconUrl}
                        pluginId={item.pluginId}
                      />
                      <div className="result-text">
                        <span className="result-title">{item.title}</span>
                        {item.subtitle && <span className="result-subtitle">{item.subtitle}</span>}
                      </div>
                      <div className="result-right">
                        {item.badge && <span className="result-badge">{item.badge}</span>}
                        {idx === selectedIndex && (
                          <span className="enter-hint" aria-hidden="true">
                            <CornerDownLeft size={11} />
                          </span>
                        )}
                      </div>
                    </button>
                  );
                })}
              </div>
              {results.map((item, idx) =>
                item.tooltip ? (
                  <div
                    key={`tip:${item.id}`}
                    id={`${tooltipBaseId}-${idx}`}
                    {...({ popover: 'hint' } as Record<string, unknown>)}
                    className="result-path-tooltip"
                  >
                    <span className="result-path-tooltip-text">{item.tooltip}</span>
                  </div>
                ) : null,
              )}
            </>
          )}

          {results.length === 0 && query.trim().length > 0 && (
            <div className="empty-launcher">{t(settings.language, 'noResults')}</div>
          )}

          {results.length > 0 && (
            <footer className="launcher-footer">
              <div className="footer-hints">
                <span>
                  <kbd>↑</kbd>
                  <kbd>↓</kbd>
                </span>
                <span>
                  <kbd>Esc</kbd>{' '}
                  {query.length > 0
                    ? settings.language === 'zh-CN'
                      ? '清空'
                      : 'Clear'
                    : t(settings.language, 'escHide')}
                </span>
              </div>
              <div className="footer-action">
                {selectedItem && (
                  <span>
                    <kbd>↵</kbd>{' '}
                    {selectedItem.kind === 'enter-view'
                      ? t(settings.language, 'enterPlugin')
                      : selectedItem.pluginId === 'builtin.calculator'
                        ? t(settings.language, 'enterToCopy')
                        : selectedItem.pluginId === 'builtin.application'
                          ? t(settings.language, 'enterToOpen')
                          : t(settings.language, 'enterToRun')}
                  </span>
                )}
              </div>
            </footer>
          )}
        </>
      )}

      {activeView.kind === 'settings' && (
        <SettingsView
          initialTab={activeView.tab}
          settings={settings}
          appInfo={appInfo}
          platformOs={currentOs}
          globalShortcutsSupported={globalShortcutsSupported}
          plugins={plugins}
          systemPrefersDark={systemPrefersDark}
          onUpdateSettings={handleUpdateSettings}
          onUpdateHotkey={handleUpdateHotkey}
          onTogglePlugin={handleTogglePlugin}
          onUpdatePluginState={handleUpdatePluginState}
          onReloadPlugins={handleReloadPlugins}
          updateOutcome={updateOutcome}
          checkingUpdate={checkingUpdate}
          onCheckUpdates={handleCheckUpdates}
          showToast={showToast}
        />
      )}

      {activeView.kind === 'plugin' && activePlugin && (
        <main className="plugin-view-container">
          {activePlugin.sourceType === 'builtin' && activePlugin.builtin?.renderView ? (
            activePlugin.builtin.renderView({
              query,
              initialQuery: activeView.initialQuery,
              triggerId: activeView.triggerId,
              settings,
              pluginState: activePlugin.state,
              platformOs: currentOs,
              globalShortcutsSupported,
              onUpdateSettings: handleUpdateSettings,
              onUpdatePluginState: handleUpdatePluginState,
              onCloseView: returnToLauncher,
              showToast,
              hideWindow,
            })
          ) : (
            <PluginSandboxFrame
              manifest={activePlugin.manifest}
              devUrl={activePlugin.devUrl}
              developerMode={settings.developerMode}
              initialQuery={activeView.initialQuery}
              triggerId={activeView.triggerId}
              liveQuery={query}
              resolvedTheme={resolvedTheme}
              language={settings.language}
              onRequestClose={returnToLauncher}
              onToast={showToast}
            />
          )}
        </main>
      )}

      {toast && (
        <div className="toast-banner" role="status" aria-live="polite">
          {toast}
        </div>
      )}

      <ConfirmDialog request={confirmReq} onDismiss={() => setConfirmReq(null)} />
    </div>
  );
}
