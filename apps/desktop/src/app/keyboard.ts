export type ActiveViewKind = 'launcher' | 'settings' | 'plugin';

export interface GlobalKeyContext {
  key: string;
  ctrlKey: boolean;
  metaKey: boolean;
  isComposing: boolean;
  keyCode: number;
  defaultPrevented: boolean;
  activeViewKind: ActiveViewKind;
  queryLength: number;
  hasOpenDialog: boolean;
  hasOpenPopover: boolean;
  isRecordingHotkey: boolean;
  inHeaderAction: boolean;
  selectedKind?: 'execute' | 'enter-view' | null;
}

export type GlobalKeyAction =
  | { type: 'none' }
  | { type: 'toggle-settings' }
  | { type: 'close-popover' }
  | { type: 'clear-query' }
  | { type: 'return-launcher' }
  | { type: 'hide-window' }
  | { type: 'move-selection'; delta: 1 | -1 }
  | { type: 'execute-selected' };

/**
 * Pure decision table for window-level launcher keyboard interactions.
 * Keeps Esc layering, Ctrl/Cmd+, settings toggle, and launcher navigation aligned across views.
 */
export function resolveGlobalKeyAction(ctx: GlobalKeyContext): GlobalKeyAction {
  if (
    ctx.defaultPrevented ||
    ctx.isComposing ||
    ctx.keyCode === 229 ||
    ctx.hasOpenDialog ||
    ctx.isRecordingHotkey
  ) {
    return { type: 'none' };
  }

  if ((ctx.ctrlKey || ctx.metaKey) && ctx.key === ',') {
    return { type: 'toggle-settings' };
  }

  if (ctx.key === 'Escape') {
    if (ctx.hasOpenPopover) {
      return { type: 'close-popover' };
    }
    if (ctx.activeViewKind === 'settings') {
      return { type: 'return-launcher' };
    }
    if (ctx.activeViewKind === 'plugin') {
      return ctx.queryLength > 0 ? { type: 'clear-query' } : { type: 'return-launcher' };
    }
    return ctx.queryLength > 0 ? { type: 'clear-query' } : { type: 'hide-window' };
  }

  if (ctx.activeViewKind !== 'launcher') {
    return { type: 'none' };
  }

  if (ctx.key === 'ArrowDown') {
    return { type: 'move-selection', delta: 1 };
  }
  if (ctx.key === 'ArrowUp') {
    return { type: 'move-selection', delta: -1 };
  }
  if ((ctx.key === 'Enter' || ctx.key === 'Tab') && !ctx.inHeaderAction && ctx.selectedKind) {
    if (ctx.key === 'Tab' && ctx.selectedKind !== 'enter-view') {
      return { type: 'none' };
    }
    return { type: 'execute-selected' };
  }

  return { type: 'none' };
}

/** Finds an open native or polyfilled popover element, if any. */
export function findOpenPopover(root: Document = document): HTMLElement | null {
  try {
    const nativeOpen = root.querySelector<HTMLElement>('[popover]:popover-open');
    if (nativeOpen) return nativeOpen;
  } catch {
    // Fallback for engines without :popover-open selector support
  }
  return root.querySelector<HTMLElement>('[popover].\\:popover-open');
}

/** True when a keyboard event should not trigger Enter/Esc shortcuts due to IME composition. */
export function isImeComposingEvent(e: { isComposing?: boolean; keyCode?: number }): boolean {
  return Boolean(e.isComposing || e.keyCode === 229);
}
