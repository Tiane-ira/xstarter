import { describe, expect, it } from 'vitest';
import { keyEventToShortcut } from './HotkeyRecorder';

function mockKey(init: Partial<KeyboardEvent>): KeyboardEvent {
  return {
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    metaKey: false,
    key: '',
    code: '',
    ...init,
  } as KeyboardEvent;
}

describe('keyEventToShortcut', () => {
  it('formats Ctrl+Shift+V and Alt+Space', () => {
    expect(
      keyEventToShortcut(mockKey({ ctrlKey: true, shiftKey: true, key: 'V', code: 'KeyV' })),
    ).toBe('Ctrl+Shift+V');
    expect(keyEventToShortcut(mockKey({ altKey: true, key: ' ', code: 'Space' }))).toBe(
      'Alt+Space',
    );
  });

  it('uses physical Digit/Key code when Shift/Alt alters e.key', () => {
    expect(
      keyEventToShortcut(mockKey({ ctrlKey: true, shiftKey: true, key: '!', code: 'Digit1' })),
    ).toBe('Ctrl+Shift+1');
    expect(keyEventToShortcut(mockKey({ altKey: true, key: '√', code: 'KeyV' }))).toBe('Alt+V');
  });

  it('supports standalone and modified function keys F1-F24', () => {
    expect(keyEventToShortcut(mockKey({ key: 'F2', code: 'F2' }))).toBe('F2');
    expect(keyEventToShortcut(mockKey({ key: 'Process', code: 'F2' }))).toBe('F2');
    expect(keyEventToShortcut(mockKey({ key: 'F12', code: 'F12' }))).toBe('F12');
    expect(keyEventToShortcut(mockKey({ ctrlKey: true, key: 'F2', code: 'F2' }))).toBe('Ctrl+F2');
  });

  it('ignores modifier-only, IME Process modifier, dead, or unmodified regular keys and maps physical codes', () => {
    expect(keyEventToShortcut(mockKey({ ctrlKey: true, key: 'Control', code: 'ControlLeft' }))).toBeNull();
    expect(keyEventToShortcut(mockKey({ ctrlKey: true, key: 'Process', code: 'ControlLeft' }))).toBeNull();
    expect(keyEventToShortcut(mockKey({ altKey: true, key: 'AltGraph', code: 'AltRight' }))).toBeNull();
    expect(keyEventToShortcut(mockKey({ altKey: true, key: 'Dead', code: 'Backquote' }))).toBeNull();
    expect(keyEventToShortcut(mockKey({ key: 'v', code: 'KeyV' }))).toBeNull();
    expect(
      keyEventToShortcut(mockKey({ altKey: true, key: '÷', code: 'Slash' })),
    ).toBe('Alt+Slash');
    expect(
      keyEventToShortcut(mockKey({ ctrlKey: true, key: '+', code: 'NumpadAdd' })),
    ).toBe('Ctrl+NumpadAdd');
  });
});
