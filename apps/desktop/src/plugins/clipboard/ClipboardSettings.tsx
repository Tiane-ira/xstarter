import { useEffect, useState } from 'react';
import { Trash2 } from 'lucide-react';
import { isImeComposingEvent } from '../../app/keyboard';
import { ipc } from '../../core/ipc/client';
import { formatShortcutForDisplay, getDefaultClipboardHotkey } from '../../core/platform';
import type { BuiltinPluginSettingsProps } from '../../core/registry/types';
import { ConfirmDialog, type ConfirmDialogRequest } from '../../components/ConfirmDialog';
import { HotkeyRecorder } from '../../components/HotkeyRecorder';

export const DEFAULT_CLIPBOARD_HOTKEY = 'Ctrl+Shift+V';

export function ClipboardSettings({
  language,
  pluginState,
  platformOs,
  globalShortcutsSupported = true,
  onUpdatePluginState,
  showToast,
}: BuiltinPluginSettingsProps) {
  const isZh = language === 'zh-CN';
  const defaultHotkey = getDefaultClipboardHotkey(platformOs);
  const currentMax =
    typeof pluginState.config.maxItems === 'number' ? pluginState.config.maxItems : 500;
  const currentHotkey =
    typeof pluginState.config.hotkey === 'string' ? pluginState.config.hotkey : defaultHotkey;
  const [maxItems, setMaxItems] = useState(currentMax);
  const [hotkeyError, setHotkeyError] = useState<string | null>(null);
  const [confirmReq, setConfirmReq] = useState<ConfirmDialogRequest | null>(null);

  useEffect(() => {
    setMaxItems(currentMax);
  }, [currentMax]);

  const commitHotkey = async (next: string) => {
    await onUpdatePluginState({
      ...pluginState,
      config: { ...pluginState.config, hotkey: next },
    });
    const label = next ? formatShortcutForDisplay(next, platformOs) : '';
    showToast(
      next
        ? isZh
          ? `快捷键已设为 ${label}`
          : `Shortcut set to ${label}`
        : isZh
          ? '已禁用快捷键'
          : 'Shortcut disabled',
    );
  };

  const commitMaxItems = async (raw: number) => {
    const clamped = Math.max(20, Math.min(5000, Math.round(raw) || 500));
    setMaxItems(clamped);
    await onUpdatePluginState({
      ...pluginState,
      config: { ...pluginState.config, maxItems: clamped },
    });
    showToast(isZh ? `上限已更新为 ${clamped}` : `Limit set to ${clamped}`);
  };

  return (
    <div className="plugin-own-settings">
      <div className="settings-group">
        <div className="group-row">
          <div className="group-row-info">
            <div className="setting-label">{isZh ? '唤醒快捷键' : 'Shortcut'}</div>
            {!globalShortcutsSupported && (
              <div className="setting-desc">
                {isZh
                  ? 'Wayland 会话请在系统快捷键中绑定：'
                  : 'On Wayland, bind in system shortcuts: '}
                <code>xstarter --clipboard</code>
              </div>
            )}
            {hotkeyError && <div className="error-text">{hotkeyError}</div>}
          </div>
          <HotkeyRecorder
            value={currentHotkey}
            language={language}
            platformOs={platformOs}
            disabled={!globalShortcutsSupported}
            allowEmpty
            defaultValue={defaultHotkey}
            onChange={commitHotkey}
            onError={setHotkeyError}
          />
        </div>

        <div className="group-row">
          <div className="group-row-info">
            <div className="setting-label">{isZh ? '保留上限' : 'History Limit'}</div>
            <div className="setting-desc">{isZh ? '20–5000 条（不含置顶）' : '20–5000 unpinned'}</div>
          </div>
          <input
            type="number"
            min={20}
            max={5000}
            step={50}
            aria-label={isZh ? '保留上限' : 'History Limit'}
            className="text-input num-input"
            value={maxItems}
            onChange={(e) => setMaxItems(Number(e.target.value))}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && !isImeComposingEvent(e.nativeEvent)) {
                e.preventDefault();
                e.currentTarget.blur();
              }
            }}
            onBlur={() => void commitMaxItems(maxItems)}
          />
        </div>

        <div className="group-row">
          <div className="group-row-info">
            <div className="setting-label">{isZh ? '清理历史' : 'Clear History'}</div>
          </div>
          <button
            type="button"
            className="btn-ghost-danger btn-sm"
            onClick={() =>
              setConfirmReq({
                title: isZh ? '清空未置顶历史？' : 'Clear unpinned history?',
                message: isZh ? '已置顶项目会保留。' : 'Pinned items will be kept.',
                confirmLabel: isZh ? '清空' : 'Clear',
                cancelLabel: isZh ? '取消' : 'Cancel',
                destructive: true,
                onConfirm: async () => {
                  await ipc.clearClipboardHistory();
                  showToast(isZh ? '已清空' : 'Cleared');
                },
              })
            }
          >
            <Trash2 size={13} />
            <span>{isZh ? '清空未置顶' : 'Clear Unpinned'}</span>
          </button>
        </div>
      </div>

      <ConfirmDialog request={confirmReq} onDismiss={() => setConfirmReq(null)} />
    </div>
  );
}
