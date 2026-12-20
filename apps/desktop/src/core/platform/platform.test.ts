import { describe, expect, it } from 'vitest';
import {
  detectRuntimePlatform,
  formatPlatformDisplayName,
  formatShortcutForDisplay,
  getDefaultClipboardHotkey,
} from './index';

describe('platform helpers', () => {
  it('normalizes OS identifiers and computes platform default clipboard shortcut', () => {
    expect(detectRuntimePlatform('macos')).toBe('macos');
    expect(detectRuntimePlatform('darwin')).toBe('macos');
    expect(detectRuntimePlatform('linux')).toBe('linux');
    expect(detectRuntimePlatform('windows')).toBe('windows');

    expect(getDefaultClipboardHotkey('macos')).toBe('Alt+Shift+V');
    expect(getDefaultClipboardHotkey('windows')).toBe('Ctrl+Shift+V');
    expect(getDefaultClipboardHotkey('linux')).toBe('Ctrl+Shift+V');
  });

  it('formats shortcuts with macOS modifier symbols only on macOS', () => {
    expect(formatShortcutForDisplay('Alt+Space', 'macos')).toBe('⌥Space');
    expect(formatShortcutForDisplay('Alt+Shift+V', 'macos')).toBe('⌥⇧V');
    expect(formatShortcutForDisplay('Super+Ctrl+K', 'macos')).toBe('⌘⌃K');
    expect(formatShortcutForDisplay('Alt+Space', 'windows')).toBe('Alt+Space');
    expect(formatShortcutForDisplay('Ctrl+Shift+V', 'linux')).toBe('Ctrl+Shift+V');
  });

  it('formats platform display names', () => {
    expect(formatPlatformDisplayName('macos')).toBe('macOS');
    expect(formatPlatformDisplayName('windows')).toBe('Windows');
    expect(formatPlatformDisplayName('linux')).toBe('Linux');
  });
});
