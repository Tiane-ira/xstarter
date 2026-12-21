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

  it('ignores modifier-only, dead, or unmodified keys and maps physical punctuation codes', () => {
    expect(keyEventToShortcut(mockKey({ ctrlKey: true, key: 'Control', code: 'ControlLeft' }))).toBeNull();
    expect(keyEventToShortcut(mockKey({ altKey: true, key: 'AltGraph', code: 'AltRight' }))).toBeNull();
    expect(keyEventToShortcut(mockKey({ altKey: true, key: 'Dead', code: 'Backquote' }))).toBeNull();
    expect(keyEventToShortcut(mockKey({ key: 'v', code: 'KeyV' }))).toBeNull();
    expect(
      keyEventToShortcut(mockKey({ altKey: true, key: '÷', code: 'Slash' })),
    ).toBe('Alt+Slash');
  });
});
