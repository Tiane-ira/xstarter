import { describe, expect, it } from 'vitest';
import { isImeComposingEvent, resolveGlobalKeyAction, type GlobalKeyContext } from './keyboard';

function baseCtx(overrides: Partial<GlobalKeyContext> = {}): GlobalKeyContext {
  return {
    key: '',
    ctrlKey: false,
    metaKey: false,
    isComposing: false,
    keyCode: 0,
    defaultPrevented: false,
    activeViewKind: 'launcher',
    queryLength: 0,
    hasOpenDialog: false,
    hasOpenPopover: false,
    isRecordingHotkey: false,
    inHeaderAction: false,
    selectedKind: 'execute',
    ...overrides,
  };
}

describe('resolveGlobalKeyAction', () => {
  it('routes Escape consistently across settings, plugin, launcher, and overlays', () => {
    expect(resolveGlobalKeyAction(baseCtx({ key: 'Escape', activeViewKind: 'settings' }))).toEqual({
      type: 'return-launcher',
    });

    // Open popover closes before leaving settings or launcher
    expect(
      resolveGlobalKeyAction(
        baseCtx({ key: 'Escape', activeViewKind: 'settings', hasOpenPopover: true }),
      ),
    ).toEqual({ type: 'close-popover' });

    // Plugin view clears non-empty query first, then returns to launcher
    expect(
      resolveGlobalKeyAction(baseCtx({ key: 'Escape', activeViewKind: 'plugin', queryLength: 3 })),
    ).toEqual({ type: 'clear-query' });
    expect(
      resolveGlobalKeyAction(baseCtx({ key: 'Escape', activeViewKind: 'plugin', queryLength: 0 })),
    ).toEqual({ type: 'return-launcher' });

    // Launcher clears query first, then hides window
    expect(
      resolveGlobalKeyAction(baseCtx({ key: 'Escape', activeViewKind: 'launcher', queryLength: 2 })),
    ).toEqual({ type: 'clear-query' });
    expect(
      resolveGlobalKeyAction(baseCtx({ key: 'Escape', activeViewKind: 'launcher', queryLength: 0 })),
    ).toEqual({ type: 'hide-window' });
  });

  it('ignores shortcuts while dialog, hotkey recording, IME, or defaultPrevented is active', () => {
    expect(resolveGlobalKeyAction(baseCtx({ key: 'Escape', hasOpenDialog: true }))).toEqual({
      type: 'none',
    });
    expect(resolveGlobalKeyAction(baseCtx({ key: 'Escape', isRecordingHotkey: true }))).toEqual({
      type: 'none',
    });
    expect(resolveGlobalKeyAction(baseCtx({ key: 'Escape', isComposing: true }))).toEqual({
      type: 'none',
    });
    expect(resolveGlobalKeyAction(baseCtx({ key: 'Escape', keyCode: 229 }))).toEqual({
      type: 'none',
    });
    expect(
      resolveGlobalKeyAction(
        baseCtx({ key: 'Escape', activeViewKind: 'settings', defaultPrevented: true }),
      ),
    ).toEqual({ type: 'none' });
  });

  it('toggles settings on Ctrl+, / Cmd+, across views', () => {
    expect(resolveGlobalKeyAction(baseCtx({ key: ',', ctrlKey: true }))).toEqual({
      type: 'toggle-settings',
    });
    expect(
      resolveGlobalKeyAction(baseCtx({ key: ',', metaKey: true, activeViewKind: 'settings' })),
    ).toEqual({ type: 'toggle-settings' });
  });

  it('does not hijack Enter or Tab when focus is on header action buttons', () => {
    expect(
      resolveGlobalKeyAction(baseCtx({ key: 'Enter', inHeaderAction: true })),
    ).toEqual({ type: 'none' });
    expect(
      resolveGlobalKeyAction(baseCtx({ key: 'Enter', inHeaderAction: false })),
    ).toEqual({ type: 'execute-selected' });
    expect(
      resolveGlobalKeyAction(
        baseCtx({ key: 'Tab', selectedKind: 'enter-view', inHeaderAction: false }),
      ),
    ).toEqual({ type: 'execute-selected' });
    expect(
      resolveGlobalKeyAction(
        baseCtx({ key: 'Tab', selectedKind: 'execute', inHeaderAction: false }),
      ),
    ).toEqual({ type: 'none' });
    expect(
      resolveGlobalKeyAction(baseCtx({ key: 'ArrowDown', activeViewKind: 'settings' })),
    ).toEqual({ type: 'none' });
  });
});

describe('isImeComposingEvent', () => {
  it('detects both standard isComposing and Safari keyCode 229 fallback', () => {
    expect(isImeComposingEvent({ isComposing: true, keyCode: 13 })).toBe(true);
    expect(isImeComposingEvent({ isComposing: false, keyCode: 229 })).toBe(true);
    expect(isImeComposingEvent({ isComposing: false, keyCode: 27 })).toBe(false);
  });
});
