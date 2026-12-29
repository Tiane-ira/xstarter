import { useCallback, useEffect, useRef, useState } from 'react';
import { Copy, Image as ImageIcon, Pin, Settings2, Trash2, Type } from 'lucide-react';
import { ipc, type ClipboardItem } from '../../core/ipc/client';
import type { BuiltinPluginViewProps } from '../../core/registry/types';
import { ConfirmDialog, type ConfirmDialogRequest } from '../../components/ConfirmDialog';
import { isImeComposingEvent } from '../../app/keyboard';
import { ClipboardSettings } from './ClipboardSettings';

type FilterTab = 'all' | 'text' | 'image' | 'pinned';
const FILTER_TABS: readonly FilterTab[] = ['all', 'text', 'image', 'pinned'];

export function ClipboardView({
  query,
  settings,
  pluginState,
  platformOs,
  globalShortcutsSupported,
  onUpdatePluginState,
  showToast,
  hideWindow,
}: BuiltinPluginViewProps) {
  const isZh = settings.language === 'zh-CN';
  const [filter, setFilter] = useState<FilterTab>('all');
  const [showSettings, setShowSettings] = useState(false);
  const [items, setItems] = useState<ClipboardItem[]>([]);
  const [selectedIdx, setSelectedIdx] = useState(0);
  const [previewDataUrl, setPreviewDataUrl] = useState<string | null>(null);
  const [confirmReq, setConfirmReq] = useState<ConfirmDialogRequest | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);

  const loadItems = useCallback(async () => {
    const contentType = filter === 'all' ? undefined : filter;
    const list = await ipc.listClipboardItems(query, contentType, 200);
    setItems(list);
    setSelectedIdx((idx) => (list.length === 0 ? 0 : Math.min(idx, list.length - 1)));
  }, [query, filter]);

  useEffect(() => {
    setSelectedIdx(0);
  }, [query, filter]);

  useEffect(() => {
    void loadItems();
  }, [loadItems]);

  useEffect(() => {
    const row = listRef.current?.querySelector<HTMLElement>(`[data-cb-idx="${selectedIdx}"]`);
    row?.scrollIntoView({ block: 'nearest' });
  }, [selectedIdx]);

  useEffect(() => {
    const unlisteners: Array<() => void> = [];
    void Promise.all([
      ipc.listenEvent('xstarter://clipboard-updated', () => {
        void loadItems();
      }),
      ipc.listenEvent<boolean>('xstarter://open-clipboard', (allowToggleHide) => {
        if (!allowToggleHide) {
          setShowSettings(false);
          void loadItems();
        }
      }),
    ]).then((fns) => unlisteners.push(...fns));
    return () => {
      unlisteners.forEach((fn) => fn());
    };
  }, [loadItems]);

  const activeItem = items[selectedIdx] ?? null;

  useEffect(() => {
    let cancelled = false;
    if (activeItem?.contentType === 'image' && activeItem.imagePath) {
      void ipc
        .readImageDataUrl(activeItem.imagePath)
        .then((url) => {
          if (!cancelled) setPreviewDataUrl(url);
        })
        .catch(() => {
          if (!cancelled) setPreviewDataUrl(null);
        });
    } else {
      setPreviewDataUrl(null);
    }
    return () => {
      cancelled = true;
    };
  }, [activeItem?.id, activeItem?.contentType, activeItem?.imagePath]);

  const handleSelectCopy = useCallback(
    async (item: ClipboardItem) => {
      await ipc.selectClipboardItem(item.id);
      showToast(isZh ? '已复制' : 'Copied');
      await hideWindow();
    },
    [hideWindow, isZh, showToast],
  );

  // Keyboard navigation inside clipboard panel (IME-safe)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (confirmReq || document.querySelector('dialog[open]') || isImeComposingEvent(e)) {
        return;
      }
      if (showSettings) {
        if (e.key === 'Escape') {
          if (document.querySelector('.hotkey-trigger.is-recording')) return;
          e.preventDefault();
          e.stopPropagation();
          setShowSettings(false);
          void loadItems();
          setTimeout(() => document.querySelector<HTMLInputElement>('.search-input')?.focus(), 20);
        }
        return;
      }
      const target = e.target instanceof HTMLElement ? e.target : null;
      const onInteractiveControl = Boolean(
        target?.closest('button:not(.clipboard-row), a, select, input:not(.search-input), textarea'),
      );
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        setSelectedIdx((prev) => (items.length ? (prev + 1) % items.length : 0));
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        setSelectedIdx((prev) => (items.length ? (prev - 1 + items.length) % items.length : 0));
      } else if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
        // Keep Left/Right free for caret movement when user has text in the search input
        const active = document.activeElement;
        const editingText =
          (active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement) &&
          active.value.length > 0;
        if (editingText) return;
        e.preventDefault();
        const delta = e.key === 'ArrowRight' ? 1 : -1;
        setFilter((curr) => {
          const idx = FILTER_TABS.indexOf(curr);
          return FILTER_TABS[(idx + delta + FILTER_TABS.length) % FILTER_TABS.length] ?? 'all';
        });
      } else if (e.key === 'Enter' && activeItem && !onInteractiveControl) {
        e.preventDefault();
        void handleSelectCopy(activeItem);
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [items, activeItem, handleSelectCopy, confirmReq, showSettings, loadItems]);

  const handleTogglePin = async (item: ClipboardItem) => {
    await ipc.togglePinClipboardItem(item.id);
    await loadItems();
  };

  const handleDelete = async (item: ClipboardItem) => {
    await ipc.deleteClipboardItem(item.id);
    await loadItems();
  };

  const formatTime = (ms: number) => {
    const d = new Date(ms);
    return d.toLocaleString(isZh ? 'zh-CN' : 'en-US', {
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
    });
  };

  const formatBytes = (bytes: number) => {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  };

  return (
    <div className="clipboard-view">
      <div className="clipboard-toolbar">
        <div className="segmented-tabs" role="tablist">
          {(
            [
              ['all', isZh ? '全部' : 'All'],
              ['text', isZh ? '文本' : 'Text'],
              ['image', isZh ? '图片' : 'Image'],
              ['pinned', isZh ? '置顶' : 'Pinned'],
            ] as const
          ).map(([tab, label]) => (
            <button
              key={tab}
              type="button"
              role="tab"
              aria-selected={filter === tab}
              className={`seg-btn ${filter === tab ? 'active' : ''}`}
              onClick={() => {
                setShowSettings(false);
                setFilter(tab);
              }}
            >
              {label}
            </button>
          ))}
        </div>

        <div className="btn-row">
          {!showSettings && items.length > 0 && (
            <button
              type="button"
              className="btn-icon danger"
              title={isZh ? '清空未置顶' : 'Clear unpinned'}
              aria-label={isZh ? '清空未置顶' : 'Clear unpinned'}
              onClick={() =>
                setConfirmReq({
                  title: isZh ? '清空未置顶历史？' : 'Clear unpinned history?',
                  message: isZh ? '已置顶项目会保留。' : 'Pinned items will be kept.',
                  confirmLabel: isZh ? '清空' : 'Clear',
                  cancelLabel: isZh ? '取消' : 'Cancel',
                  destructive: true,
                  onConfirm: async () => {
                    await ipc.clearClipboardHistory();
                    await loadItems();
                    showToast(isZh ? '已清空' : 'Cleared');
                  },
                })
              }
            >
              <Trash2 size={14} />
            </button>
          )}
          <button
            type="button"
            className={`btn-icon ${showSettings ? 'active' : ''}`}
            title={showSettings ? (isZh ? '返回列表' : 'Back') : isZh ? '配置' : 'Settings'}
            aria-label={showSettings ? (isZh ? '返回列表' : 'Back') : isZh ? '配置' : 'Settings'}
            onClick={() => {
              setShowSettings((v) => !v);
              if (showSettings) void loadItems();
            }}
          >
            <Settings2 size={15} />
          </button>
        </div>
      </div>

      {showSettings ? (
        <div className="clipboard-settings-pane scroller">
          <ClipboardSettings
            language={settings.language}
            pluginState={pluginState}
            platformOs={platformOs}
            globalShortcutsSupported={globalShortcutsSupported}
            onUpdatePluginState={onUpdatePluginState}
            showToast={showToast}
          />
        </div>
      ) : (
        <div className="clipboard-body">
          <div ref={listRef} className="clipboard-list scroller" role="listbox">
            {items.length === 0 ? (
              <div className="empty-state">{isZh ? '暂无记录' : 'No items'}</div>
            ) : (
              items.map((item, idx) => (
                <button
                  key={item.id}
                  type="button"
                  role="option"
                  aria-selected={idx === selectedIdx}
                  data-cb-idx={idx}
                  className={`clipboard-row ${idx === selectedIdx ? 'selected' : ''}`}
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => setSelectedIdx(idx)}
                  onDoubleClick={() => void handleSelectCopy(item)}
                >
                  <div className="clipboard-row-icon">
                    {item.contentType === 'image' ? <ImageIcon size={14} /> : <Type size={14} />}
                  </div>
                  <div className="clipboard-row-main">
                    <div className="clipboard-row-preview">{item.preview || '(空)'}</div>
                    <div className="clipboard-row-meta">
                      <span>{formatTime(item.updatedAt)}</span>
                      <span>·</span>
                      <span>{formatBytes(item.byteSize)}</span>
                    </div>
                  </div>
                  {item.pinned && (
                    <span className="pin-indicator" title={isZh ? '已置顶' : 'Pinned'}>
                      <Pin size={12} />
                    </span>
                  )}
                </button>
              ))
            )}
          </div>

          <div className="clipboard-preview-pane scroller">
            {activeItem ? (
              <>
                <div className="clipboard-preview-header">
                  <span className="clipboard-preview-meta">
                    {activeItem.contentType === 'image'
                      ? isZh
                        ? '图片'
                        : 'Image'
                      : isZh
                        ? '文本'
                        : 'Text'}{' '}
                    · {formatBytes(activeItem.byteSize)}
                  </span>
                  <div className="clipboard-preview-actions">
                    <button
                      type="button"
                      className="btn-primary btn-sm"
                      onClick={() => void handleSelectCopy(activeItem)}
                    >
                      <Copy size={13} />
                      <span>{isZh ? '复制' : 'Copy'}</span>
                    </button>
                    <button
                      type="button"
                      className={`btn-icon ${activeItem.pinned ? 'active' : ''}`}
                      title={
                        activeItem.pinned
                          ? isZh
                            ? '取消置顶'
                            : 'Unpin'
                          : isZh
                            ? '置顶'
                            : 'Pin'
                      }
                      aria-label={
                        activeItem.pinned
                          ? isZh
                            ? '取消置顶'
                            : 'Unpin'
                          : isZh
                            ? '置顶'
                            : 'Pin'
                      }
                      onClick={() => void handleTogglePin(activeItem)}
                    >
                      <Pin size={14} />
                    </button>
                    <button
                      type="button"
                      className="btn-icon danger"
                      title={isZh ? '删除' : 'Delete'}
                      aria-label={isZh ? '删除' : 'Delete'}
                      onClick={() => void handleDelete(activeItem)}
                    >
                      <Trash2 size={14} />
                    </button>
                  </div>
                </div>
                <div className="clipboard-preview-content">
                  {activeItem.contentType === 'image' ? (
                    previewDataUrl ? (
                      <img
                        src={previewDataUrl}
                        alt={activeItem.preview}
                        className="clipboard-preview-image"
                      />
                    ) : (
                      <div className="empty-state">{isZh ? '加载中…' : 'Loading…'}</div>
                    )
                  ) : (
                    <pre className="clipboard-preview-text">{activeItem.textContent}</pre>
                  )}
                </div>
              </>
            ) : (
              <div className="empty-state">{isZh ? '选择记录预览' : 'Select an item'}</div>
            )}
          </div>
        </div>
      )}

      <ConfirmDialog request={confirmReq} onDismiss={() => setConfirmReq(null)} />
    </div>
  );
}
