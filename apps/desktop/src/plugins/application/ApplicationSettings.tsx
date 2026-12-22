import { useCallback, useEffect, useState } from 'react';
import { FolderOpen, Plus, RefreshCw, Trash2 } from 'lucide-react';
import { ipc, type AppEntry } from '../../core/ipc/client';
import type { BuiltinPluginSettingsProps } from '../../core/registry/types';

export function ApplicationSettings({
  language,
  pluginState,
  onUpdatePluginState,
  showToast,
}: BuiltinPluginSettingsProps) {
  const isZh = language === 'zh-CN';
  const [apps, setApps] = useState<AppEntry[]>([]);
  const [refreshing, setRefreshing] = useState(false);

  const [manualName, setManualName] = useState('');
  const [manualKeywords, setManualKeywords] = useState('');
  const [manualExec, setManualExec] = useState('');
  const [manualArgs, setManualArgs] = useState('');
  const [manualWorkDir, setManualWorkDir] = useState('');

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
  const manualApps = apps.filter((a) => a.source === 'manual');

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

  const handleAddManual = async () => {
    if (!manualName.trim() || !manualExec.trim()) {
      showToast(isZh ? '请填写名称与路径' : 'Name and path are required');
      return;
    }
    try {
      await ipc.addManualApp({
        name: manualName.trim(),
        keywords: manualKeywords.trim(),
        execPath: manualExec.trim(),
        args: manualArgs.trim() || undefined,
        workingDir: manualWorkDir.trim() || undefined,
      });
      setManualName('');
      setManualKeywords('');
      setManualExec('');
      setManualArgs('');
      setManualWorkDir('');
      await loadApps();
      showToast(isZh ? '已添加入口' : 'Shortcut added');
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
                ? `已索引 ${apps.length} 项 · 自动刷新`
                : `${apps.length} items indexed · Auto-refresh`}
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

      {manualApps.length > 0 && (
        <div className="settings-group">
          <div className="group-header-label">{isZh ? '自定义入口' : 'Custom Shortcuts'}</div>
          {manualApps.map((m) => (
            <div key={m.id} className="group-row">
              <div className="group-row-info">
                <div className="setting-label">{m.name}</div>
                <div className="mono-text muted-text">{m.execPath}</div>
              </div>
              <button
                type="button"
                className="btn-icon danger row-reveal-action"
                aria-label={isZh ? '删除入口' : 'Delete shortcut'}
                onClick={async () => {
                  await ipc.deleteManualApp(m.id);
                  await loadApps();
                }}
              >
                <Trash2 size={13} />
              </button>
            </div>
          ))}
        </div>
      )}

      <details className="xs-disclosure">
        <summary>{isZh ? '添加自定义入口 / 脚本' : 'Add Custom Shortcut / Script'}</summary>
        <div className="xs-disclosure-body">
          <div className="manual-form-grid">
            <input
              type="text"
              className="text-input"
              value={manualName}
              placeholder={isZh ? '名称' : 'Name'}
              onChange={(e) => setManualName(e.target.value)}
            />
            <input
              type="text"
              className="text-input"
              value={manualKeywords}
              placeholder={isZh ? '别名（可选）' : 'Aliases (optional)'}
              onChange={(e) => setManualKeywords(e.target.value)}
            />
            <div className="inline-form-row span-2">
              <input
                type="text"
                className="text-input"
                value={manualExec}
                placeholder={isZh ? '程序或脚本路径' : 'Executable or script path'}
                onChange={(e) => setManualExec(e.target.value)}
              />
              <button
                type="button"
                className="btn-secondary btn-sm"
                aria-label={isZh ? '浏览文件' : 'Browse file'}
                onClick={async () => {
                  const picked = await ipc.pickFile(isZh ? '选择程序或脚本' : 'Select file');
                  if (picked) setManualExec(picked);
                }}
              >
                <FolderOpen size={14} />
              </button>
            </div>
            <input
              type="text"
              className="text-input"
              value={manualArgs}
              placeholder={isZh ? '参数（可选）' : 'Arguments (optional)'}
              onChange={(e) => setManualArgs(e.target.value)}
            />
            <input
              type="text"
              className="text-input"
              value={manualWorkDir}
              placeholder={isZh ? '工作目录（可选）' : 'Working dir (optional)'}
              onChange={(e) => setManualWorkDir(e.target.value)}
            />
          </div>
          <div className="form-footer-right">
            <button type="button" className="btn-primary btn-sm" onClick={() => void handleAddManual()}>
              <Plus size={13} />
              <span>{isZh ? '添加' : 'Add'}</span>
            </button>
          </div>
        </div>
      </details>
    </div>
  );
}
