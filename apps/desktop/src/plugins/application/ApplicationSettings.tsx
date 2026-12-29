import { useCallback, useEffect, useId, useMemo, useRef, useState, type FormEvent } from 'react';
import {
  Check,
  Eye,
  EyeOff,
  FolderOpen,
  Pencil,
  Plus,
  RefreshCw,
  RotateCcw,
  Search,
  SlidersHorizontal,
  Trash2,
  X,
} from 'lucide-react';
import { ActionIcon } from '../../components/ActionIcon';
import { isImeComposingEvent } from '../../app/keyboard';
import { ipc, type AppEntry } from '../../core/ipc/client';
import type { BuiltinPluginSettingsProps } from '../../core/registry/types';
import { extractFileStem, groupAppsByTopLevelDir } from './grouping';

interface EditDraft {
  id: string;
  name: string;
  keywords: string;
  execPath: string;
  args: string;
  workingDir: string;
  hidden: boolean;
}

export function ApplicationSettings({
  language,
  pluginState,
  onUpdatePluginState,
  showToast,
}: BuiltinPluginSettingsProps) {
  const isZh = language === 'zh-CN';
  const idPrefix = useId();
  const [apps, setApps] = useState<AppEntry[]>([]);
  const [refreshing, setRefreshing] = useState(false);
  const [showIndexedSection, setShowIndexedSection] = useState(false);
  const [filterQuery, setFilterQuery] = useState('');
  const [openGroups, setOpenGroups] = useState<Set<string>>(() => new Set());
  const [editDraft, setEditDraft] = useState<EditDraft | null>(null);
  const [savingEdit, setSavingEdit] = useState(false);

  const [manualName, setManualName] = useState('');
  const [manualKeywords, setManualKeywords] = useState('');
  const [manualExec, setManualExec] = useState('');
  const [manualArgs, setManualArgs] = useState('');
  const [manualWorkDir, setManualWorkDir] = useState('');
  const [showManualAdvanced, setShowManualAdvanced] = useState(false);
  const lastAutoStemRef = useRef('');

  const loadApps = useCallback(async () => {
    const list = await ipc.listApps();
    setApps(list);
  }, []);

  useEffect(() => {
    void loadApps();
    let active = true;
    let unlisten: (() => void) | undefined;
    void ipc
      .listenEvent('xstarter://apps-updated', () => {
        if (active) void loadApps();
      })
      .then((fn) => {
        if (active) {
          unlisten = fn;
        } else {
          fn();
        }
      });
    return () => {
      active = false;
      unlisten?.();
    };
  }, [loadApps]);

  const customDirs: string[] = Array.isArray(pluginState.config.customDirs)
    ? (pluginState.config.customDirs as string[])
    : [];

  const isFiltering = filterQuery.trim().length > 0;
  const groups = useMemo(
    () => groupAppsByTopLevelDir(apps, filterQuery, isZh),
    [apps, filterQuery, isZh],
  );
  const visibleCount = useMemo(() => apps.filter((a) => !a.hidden).length, [apps]);

  const rebuildIndex = async () => {
    setRefreshing(true);
    try {
      const latest = await ipc.refreshApps();
      setApps(latest);
      showToast(isZh ? '索引已刷新' : 'Index refreshed');
    } finally {
      setRefreshing(false);
    }
  };

  const saveCustomDirs = async (nextDirs: string[]) => {
    await onUpdatePluginState({
      ...pluginState,
      config: { ...pluginState.config, customDirs: nextDirs },
    });
    await rebuildIndex();
  };

  const handlePickDir = async () => {
    const picked = await ipc.pickDirectory(isZh ? '选择扫描目录' : 'Select scan folder');
    if (!picked || customDirs.includes(picked)) return;
    await saveCustomDirs([...customDirs, picked]);
  };

  const startEdit = (app: AppEntry) => {
    setEditDraft({
      id: app.id,
      name: app.name,
      keywords: app.keywords,
      execPath: app.execPath,
      args: app.args ?? '',
      workingDir: app.workingDir ?? '',
      hidden: Boolean(app.hidden),
    });
  };

  const handleSaveEdit = async (e: FormEvent) => {
    e.preventDefault();
    if (!editDraft) return;
    if (!editDraft.name.trim() || !editDraft.execPath.trim()) {
      showToast(isZh ? '请填写名称与启动路径' : 'Name and executable path are required');
      return;
    }
    setSavingEdit(true);
    try {
      await ipc.updateAppEntry({
        id: editDraft.id,
        name: editDraft.name.trim(),
        keywords: editDraft.keywords.trim(),
        execPath: editDraft.execPath.trim(),
        args: editDraft.args.trim() || undefined,
        workingDir: editDraft.workingDir.trim() || undefined,
        hidden: editDraft.hidden,
      });
      setEditDraft(null);
      await loadApps();
      showToast(isZh ? '条目已保存' : 'Entry saved');
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    } finally {
      setSavingEdit(false);
    }
  };

  const handleToggleHidden = async (app: AppEntry) => {
    try {
      await ipc.updateAppEntry({
        id: app.id,
        name: app.name,
        keywords: app.keywords,
        execPath: app.execPath,
        args: app.args ?? undefined,
        workingDir: app.workingDir ?? undefined,
        hidden: !app.hidden,
      });
      await loadApps();
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const handleResetEntry = async (id: string) => {
    try {
      await ipc.resetAppEntry(id);
      if (editDraft?.id === id) setEditDraft(null);
      await loadApps();
      showToast(isZh ? '已恢复默认识别信息' : 'Reset to scanned defaults');
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const applyManualExecPath = (nextPath: string) => {
    setManualExec(nextPath);
    const stem = extractFileStem(nextPath);
    const prevStem = lastAutoStemRef.current;
    if (stem) {
      setManualName((curr) => (!curr.trim() || curr === prevStem ? stem : curr));
      setManualKeywords((curr) =>
        !curr.trim() || curr.toLowerCase() === prevStem.toLowerCase() ? stem.toLowerCase() : curr,
      );
    }
    lastAutoStemRef.current = stem;
  };

  const handleAddManual = async (e: FormEvent) => {
    e.preventDefault();
    const execPath = manualExec.trim();
    if (!execPath) {
      showToast(isZh ? '请先选择或输入程序/脚本路径' : 'Please select or enter a path');
      return;
    }
    const autoStem = extractFileStem(execPath);
    const resolvedName = manualName.trim() || autoStem;
    if (!resolvedName) {
      showToast(isZh ? '请填写名称' : 'Name is required');
      return;
    }
    const resolvedKeywords = manualKeywords.trim() || autoStem.toLowerCase();
    try {
      await ipc.addManualApp({
        name: resolvedName,
        keywords: resolvedKeywords,
        execPath,
        args: manualArgs.trim() || undefined,
        workingDir: manualWorkDir.trim() || undefined,
      });
      setManualName('');
      setManualKeywords('');
      setManualExec('');
      setManualArgs('');
      setManualWorkDir('');
      setShowManualAdvanced(false);
      lastAutoStemRef.current = '';
      await loadApps();
      showToast(isZh ? `已添加「${resolvedName}」` : `Added "${resolvedName}"`);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  return (
    <div className="plugin-own-settings">
      <div className="settings-group">
        <div className="group-row">
          <div className="group-row-info">
            <div className="setting-label">{isZh ? '应用索引' : 'App Index'}</div>
            <div className="setting-desc tabular-nums">
              {isZh
                ? `已索引 ${visibleCount}/${apps.length} 项 · 自动识别开始菜单、桌面、注册表与自定义目录`
                : `${visibleCount}/${apps.length} active · Auto-scans Start Menu, Desktop, Registry & custom folders`}
            </div>
          </div>
          <button
            type="button"
            className="btn-secondary btn-sm"
            disabled={refreshing}
            onClick={() => void rebuildIndex()}
          >
            <RefreshCw size={13} className={refreshing ? 'spin' : ''} />
            <span>{isZh ? '重建索引' : 'Rebuild'}</span>
          </button>
        </div>

        <div className="group-row">
          <div className="group-row-info">
            <div className="setting-label">{isZh ? '额外扫描目录' : 'Extra Scan Folders'}</div>
            {customDirs.length > 0 && (
              <div className="setting-desc tabular-nums">
                {isZh ? `${customDirs.length} 个目录` : `${customDirs.length} folders`}
              </div>
            )}
          </div>
          <button type="button" className="btn-secondary btn-sm" onClick={() => void handlePickDir()}>
            <FolderOpen size={13} />
            <span>{isZh ? '添加目录' : 'Add Folder'}</span>
          </button>
        </div>

        {customDirs.map((dir) => (
          <div key={dir} className="group-row group-sub-row">
            <span className="mono-text muted-text">{dir}</span>
            <button
              type="button"
              className="btn-icon danger row-reveal-action"
              aria-label={isZh ? '移除目录' : 'Remove folder'}
              onClick={() => void saveCustomDirs(customDirs.filter((d) => d !== dir))}
            >
              <Trash2 size={13} />
            </button>
          </div>
        ))}
      </div>

      <details
        className="xs-disclosure"
        open={showIndexedSection}
        onToggle={(e) => setShowIndexedSection(e.currentTarget.open)}
      >
        <summary className="app-dir-summary">
          <span className="app-section-summary-title">
            {isZh ? '已识别条目（按顶级目录分类）' : 'Indexed Entries by Top-Level Folder'}
          </span>
          <span className="app-dir-meta">
            <span className="app-count-pill tabular-nums">
              {isZh
                ? `${groups.length} 个目录 · ${visibleCount} 项`
                : `${groups.length} folders · ${visibleCount}`}
            </span>
          </span>
        </summary>

        {showIndexedSection && (
          <div className="xs-disclosure-body app-directory-section">
            <div className="app-directory-toolbar">
              <span className="setting-desc">
                {isZh
                  ? '展开目录查看条目，支持编辑别名、路径或隐藏'
                  : 'Expand a folder to inspect, edit aliases, or hide'}
              </span>
              <div className="app-filter-wrap">
                <Search size={13} className="app-filter-icon" aria-hidden="true" />
                <input
                  type="search"
                  className="text-input app-filter-input"
                  value={filterQuery}
                  aria-label={isZh ? '筛选已识别应用' : 'Filter indexed apps'}
                  placeholder={isZh ? '筛选名称 / 拼音 / 路径...' : 'Filter by name or path...'}
                  onChange={(e) => setFilterQuery(e.target.value)}
                  onKeyDown={(e) => {
                    if (isImeComposingEvent(e.nativeEvent)) return;
                    if (e.key === 'Enter') {
                      e.preventDefault();
                    } else if (e.key === 'Escape' && filterQuery) {
                      e.preventDefault();
                      e.stopPropagation();
                      setFilterQuery('');
                    }
                  }}
                />
                {filterQuery && (
                  <button
                    type="button"
                    className="btn-icon app-filter-clear"
                    aria-label={isZh ? '清空筛选' : 'Clear filter'}
                    onClick={() => setFilterQuery('')}
                  >
                    <X size={12} />
                  </button>
                )}
              </div>
            </div>

            {groups.length === 0 ? (
              <div className="market-empty">
                {isFiltering
                  ? isZh
                    ? '没有匹配的识别条目'
                    : 'No matching entries'
                  : isZh
                    ? '暂未识别到应用，请点击上方「重建索引」'
                    : 'No apps indexed yet. Click Rebuild above.'}
              </div>
            ) : (
              <div className="app-dir-groups">
            {groups.map((group) => {
              const isOpen = isFiltering || openGroups.has(group.key);
              return (
                <details
                  key={group.key}
                  className="xs-disclosure app-dir-group"
                  open={isOpen}
                  onToggle={(e) => {
                    if (isFiltering) return;
                    const nextOpen = e.currentTarget.open;
                    setOpenGroups((prev) => {
                      if (prev.has(group.key) === nextOpen) return prev;
                      const next = new Set(prev);
                      if (nextOpen) next.add(group.key);
                      else next.delete(group.key);
                      return next;
                    });
                  }}
                >
                  <summary className="app-dir-summary">
                    <span className="app-dir-path" title={group.displayPath}>
                      {group.displayPath}
                    </span>
                    <span className="app-dir-meta">
                      <span className="app-source-pill">{group.badge}</span>
                      <span className="app-count-pill tabular-nums">
                        {isFiltering && group.entries.length !== group.totalCount
                          ? `${group.entries.length}/${group.totalCount}`
                          : group.totalCount}
                      </span>
                    </span>
                  </summary>

                  {isOpen && (
                    <div className="app-dir-list scroller">
                      {group.entries.map((app) => {
                        const isEditing = editDraft?.id === app.id;
                        if (isEditing && editDraft) {
                          const fPrefix = `${idPrefix}-edit-${app.id}`;
                          return (
                            <form
                              key={app.id}
                              className="app-edit-form"
                              onSubmit={(e) => void handleSaveEdit(e)}
                              onKeyDown={(e) => {
                                if (e.key === 'Escape' && !isImeComposingEvent(e.nativeEvent)) {
                                  e.preventDefault();
                                  e.stopPropagation();
                                  setEditDraft(null);
                                }
                              }}
                            >
                              <div className="manual-form-grid">
                                <label className="config-field" htmlFor={`${fPrefix}-name`}>
                                  <span>{isZh ? '显示名称' : 'Display Name'}</span>
                                  <input
                                    id={`${fPrefix}-name`}
                                    type="text"
                                    className="text-input"
                                    required
                                    value={editDraft.name}
                                    onChange={(e) =>
                                      setEditDraft({ ...editDraft, name: e.target.value })
                                    }
                                  />
                                </label>
                                <label className="config-field" htmlFor={`${fPrefix}-kw`}>
                                  <span>{isZh ? '别名 / 关键词' : 'Aliases / Keywords'}</span>
                                  <input
                                    id={`${fPrefix}-kw`}
                                    type="text"
                                    className="text-input"
                                    placeholder={isZh ? '空格分隔，如 wx code' : 'Space-separated'}
                                    value={editDraft.keywords}
                                    onChange={(e) =>
                                      setEditDraft({ ...editDraft, keywords: e.target.value })
                                    }
                                  />
                                </label>
                                <div className="config-field span-2">
                                  <label htmlFor={`${fPrefix}-exec`}>
                                    {isZh ? '启动路径' : 'Launch Path'}
                                  </label>
                                  <div className="inline-form-row">
                                    <input
                                      id={`${fPrefix}-exec`}
                                      type="text"
                                      className="text-input mono-text"
                                      required
                                      value={editDraft.execPath}
                                      onChange={(e) =>
                                        setEditDraft({ ...editDraft, execPath: e.target.value })
                                      }
                                    />
                                    <button
                                      type="button"
                                      className="btn-secondary btn-sm"
                                      aria-label={isZh ? '浏览文件' : 'Browse file'}
                                      onClick={async () => {
                                        const picked = await ipc.pickFile(
                                          isZh ? '选择程序或脚本' : 'Select file',
                                        );
                                        if (picked) {
                                          setEditDraft((prev) =>
                                            prev ? { ...prev, execPath: picked } : null,
                                          );
                                        }
                                      }}
                                    >
                                      <FolderOpen size={14} />
                                    </button>
                                  </div>
                                </div>
                                <label className="config-field" htmlFor={`${fPrefix}-args`}>
                                  <span>{isZh ? '启动参数（可选）' : 'Arguments (optional)'}</span>
                                  <input
                                    id={`${fPrefix}-args`}
                                    type="text"
                                    className="text-input mono-text"
                                    value={editDraft.args}
                                    onChange={(e) =>
                                      setEditDraft({ ...editDraft, args: e.target.value })
                                    }
                                  />
                                </label>
                                <label className="config-field" htmlFor={`${fPrefix}-wd`}>
                                  <span>{isZh ? '工作目录（可选）' : 'Working Dir (optional)'}</span>
                                  <input
                                    id={`${fPrefix}-wd`}
                                    type="text"
                                    className="text-input mono-text"
                                    value={editDraft.workingDir}
                                    onChange={(e) =>
                                      setEditDraft({ ...editDraft, workingDir: e.target.value })
                                    }
                                  />
                                </label>
                              </div>

                              <div className="app-edit-footer">
                                <label className="app-edit-checkbox" htmlFor={`${fPrefix}-hidden`}>
                                  <input
                                    id={`${fPrefix}-hidden`}
                                    type="checkbox"
                                    checked={editDraft.hidden}
                                    onChange={(e) =>
                                      setEditDraft({ ...editDraft, hidden: e.target.checked })
                                    }
                                  />
                                  <span>
                                    {isZh ? '在搜索结果中隐藏此条目' : 'Hide from search results'}
                                  </span>
                                </label>

                                <div className="btn-row">
                                  {app.customized && app.source !== 'manual' && (
                                    <button
                                      type="button"
                                      className="btn-ghost-danger btn-xs"
                                      onClick={() => void handleResetEntry(app.id)}
                                    >
                                      <RotateCcw size={12} />
                                      <span>{isZh ? '恢复默认' : 'Reset'}</span>
                                    </button>
                                  )}
                                  <button
                                    type="button"
                                    className="btn-secondary btn-xs"
                                    onClick={() => setEditDraft(null)}
                                  >
                                    <span>{isZh ? '取消' : 'Cancel'}</span>
                                  </button>
                                  <button
                                    type="submit"
                                    className="btn-primary btn-xs"
                                    disabled={savingEdit}
                                  >
                                    <Check size={12} />
                                    <span>{isZh ? '保存' : 'Save'}</span>
                                  </button>
                                </div>
                              </div>
                            </form>
                          );
                        }

                        const displayPath = app.targetPath?.trim() || app.execPath;
                        return (
                          <div
                            key={app.id}
                            className={`app-entry-row${app.hidden ? ' is-hidden' : ''}`}
                          >
                            <ActionIcon iconType="app" iconPath={app.iconPath} />
                            <div className="app-entry-info">
                              <div className="app-entry-title-row">
                                <span className="app-entry-name">{app.name}</span>
                                {app.customized && app.source !== 'manual' && (
                                  <span className="source-badge dev">
                                    {isZh ? '已编辑' : 'Edited'}
                                  </span>
                                )}
                                {app.hidden && (
                                  <span className="source-badge unsupported">
                                    {isZh ? '已隐藏' : 'Hidden'}
                                  </span>
                                )}
                              </div>
                              {app.keywords && (
                                <div className="app-entry-keywords" title={app.keywords}>
                                  {app.keywords}
                                </div>
                              )}
                              <div className="mono-text muted-text app-entry-path" title={displayPath}>
                                {displayPath}
                              </div>
                            </div>
                            <div className="app-entry-actions">
                              <button
                                type="button"
                                className="btn-icon row-reveal-action"
                                title={isZh ? '编辑条目' : 'Edit entry'}
                                aria-label={isZh ? `编辑 ${app.name}` : `Edit ${app.name}`}
                                onClick={() => startEdit(app)}
                              >
                                <Pencil size={13} />
                              </button>
                              <button
                                type="button"
                                className="btn-icon row-reveal-action"
                                title={
                                  app.hidden
                                    ? isZh
                                      ? '恢复显示'
                                      : 'Show in search'
                                    : isZh
                                      ? '从搜索隐藏'
                                      : 'Hide from search'
                                }
                                aria-label={
                                  app.hidden
                                    ? isZh
                                      ? `显示 ${app.name}`
                                      : `Show ${app.name}`
                                    : isZh
                                      ? `隐藏 ${app.name}`
                                      : `Hide ${app.name}`
                                }
                                onClick={() => void handleToggleHidden(app)}
                              >
                                {app.hidden ? <Eye size={13} /> : <EyeOff size={13} />}
                              </button>
                              {app.customized && app.source !== 'manual' && (
                                <button
                                  type="button"
                                  className="btn-icon row-reveal-action"
                                  title={isZh ? '恢复默认' : 'Reset to default'}
                                  aria-label={
                                    isZh ? `恢复默认 ${app.name}` : `Reset ${app.name}`
                                  }
                                  onClick={() => void handleResetEntry(app.id)}
                                >
                                  <RotateCcw size={13} />
                                </button>
                              )}
                              {app.source === 'manual' && (
                                <button
                                  type="button"
                                  className="btn-icon danger row-reveal-action"
                                  title={isZh ? '删除入口' : 'Delete shortcut'}
                                  aria-label={
                                    isZh ? `删除 ${app.name}` : `Delete ${app.name}`
                                  }
                                  onClick={async () => {
                                    await ipc.deleteManualApp(app.id);
                                    await loadApps();
                                  }}
                                >
                                  <Trash2 size={13} />
                                </button>
                              )}
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </details>
              );
            })}
              </div>
            )}
          </div>
        )}
      </details>

      <details className="xs-disclosure">
        <summary>{isZh ? '添加自定义入口 / 脚本' : 'Add Custom Shortcut / Script'}</summary>
        <form className="xs-disclosure-body" onSubmit={(e) => void handleAddManual(e)}>
          <div className="manual-form-grid">
            <div className="inline-form-row span-2">
              <input
                type="text"
                className="text-input mono-text"
                value={manualExec}
                aria-label={isZh ? '程序或脚本路径' : 'Executable or script path'}
                placeholder={
                  isZh ? '选择或输入 exe / 脚本路径（自动提取名称与关键字）' : 'Pick or enter executable / script path'
                }
                onChange={(e) => applyManualExecPath(e.target.value)}
              />
              <button
                type="button"
                className="btn-secondary btn-sm"
                onClick={async () => {
                  const picked = await ipc.pickFile(isZh ? '选择程序或脚本' : 'Select file');
                  if (picked) applyManualExecPath(picked);
                }}
              >
                <FolderOpen size={13} />
                <span>{isZh ? '选择文件' : 'Browse'}</span>
              </button>
            </div>
            <input
              type="text"
              className="text-input"
              value={manualName}
              aria-label={isZh ? '名称' : 'Name'}
              placeholder={isZh ? '显示名称（留空默认文件名）' : 'Display name (auto from file)'}
              onChange={(e) => setManualName(e.target.value)}
            />
            <input
              type="text"
              className="text-input"
              value={manualKeywords}
              aria-label={isZh ? '触发关键字' : 'Trigger keyword'}
              placeholder={isZh ? '触发关键字（自动提取文件名）' : 'Trigger keyword (auto from file)'}
              onChange={(e) => setManualKeywords(e.target.value)}
            />
            {showManualAdvanced && (
              <>
                <input
                  type="text"
                  className="text-input mono-text"
                  value={manualArgs}
                  aria-label={isZh ? '启动参数' : 'Arguments'}
                  placeholder={isZh ? '启动参数（可选）' : 'Arguments (optional)'}
                  onChange={(e) => setManualArgs(e.target.value)}
                />
                <input
                  type="text"
                  className="text-input mono-text"
                  value={manualWorkDir}
                  aria-label={isZh ? '工作目录' : 'Working directory'}
                  placeholder={isZh ? '工作目录（可选）' : 'Working dir (optional)'}
                  onChange={(e) => setManualWorkDir(e.target.value)}
                />
              </>
            )}
          </div>
          <div className="app-edit-footer">
            <button
              type="button"
              className="btn-secondary btn-xs"
              aria-expanded={showManualAdvanced}
              onClick={() => setShowManualAdvanced((v) => !v)}
            >
              <SlidersHorizontal size={12} />
              <span>
                {showManualAdvanced
                  ? isZh
                    ? '收起参数/目录'
                    : 'Hide args/dir'
                  : isZh
                    ? '参数 / 工作目录'
                    : 'Args / Working dir'}
              </span>
            </button>
            <button type="submit" className="btn-primary btn-sm">
              <Plus size={13} />
              <span>{isZh ? '添加' : 'Add'}</span>
            </button>
          </div>
        </form>
      </details>
    </div>
  );
}
