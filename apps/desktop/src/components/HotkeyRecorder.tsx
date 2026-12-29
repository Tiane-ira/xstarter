import { useEffect, useState } from 'react';
import { Keyboard, RotateCcw, X } from 'lucide-react';
import { t, type Language } from '../core/i18n';
import { formatShortcutForDisplay } from '../core/platform';

const MODIFIER_KEYS = new Set(['Control', 'Alt', 'AltGraph', 'Shift', 'Meta', 'OS', 'Dead']);
const MODIFIER_CODES = new Set([
  'ControlLeft',
  'ControlRight',
  'AltLeft',
  'AltRight',
  'ShiftLeft',
  'ShiftRight',
  'MetaLeft',
  'MetaRight',
  'OSLeft',
  'OSRight',
]);
const FUNCTION_KEY_RE = /^F([1-9]|1\d|2[0-4])$/;

const PHYSICAL_CODE_MAP: Record<string, string> = {
  Backquote: 'Backquote',
  Minus: 'Minus',
  Equal: 'Equal',
  BracketLeft: 'BracketLeft',
  BracketRight: 'BracketRight',
  Backslash: 'Backslash',
  Semicolon: 'Semicolon',
  Quote: 'Quote',
  Comma: 'Comma',
  Period: 'Period',
  Slash: 'Slash',
  Numpad0: 'Numpad0',
  Numpad1: 'Numpad1',
  Numpad2: 'Numpad2',
  Numpad3: 'Numpad3',
  Numpad4: 'Numpad4',
  Numpad5: 'Numpad5',
  Numpad6: 'Numpad6',
  Numpad7: 'Numpad7',
  Numpad8: 'Numpad8',
  Numpad9: 'Numpad9',
  NumpadAdd: 'NumpadAdd',
  NumpadSubtract: 'NumpadSubtract',
  NumpadMultiply: 'NumpadMultiply',
  NumpadDivide: 'NumpadDivide',
  NumpadDecimal: 'NumpadDecimal',
  NumpadEnter: 'NumpadEnter',
};

function isModifierOnlyKey(e: KeyboardEvent): boolean {
  return MODIFIER_KEYS.has(e.key) || MODIFIER_CODES.has(e.code);
}

export function keyEventToShortcut(e: KeyboardEvent): string | null {
  if (isModifierOnlyKey(e)) return null;

  const mods: string[] = [];
  if (e.ctrlKey) mods.push('Ctrl');
  if (e.altKey) mods.push('Alt');
  if (e.shiftKey) mods.push('Shift');
  if (e.metaKey) mods.push('Super');

  let key = e.key;
  if (e.code === 'Space' || key === ' ') key = 'Space';
  else if (FUNCTION_KEY_RE.test(e.code)) key = e.code;
  else if (FUNCTION_KEY_RE.test(key)) key = key;
  else if (e.code.startsWith('Key')) key = e.code.slice(3);
  else if (e.code.startsWith('Digit')) key = e.code.slice(5);
  else if (e.code in PHYSICAL_CODE_MAP) key = PHYSICAL_CODE_MAP[e.code];
  else if (key === 'Process' || key === 'Unidentified' || !key) return null;
  else if (key.length === 1) key = key.toUpperCase();

  if (mods.length === 0 && !FUNCTION_KEY_RE.test(key)) return null;

  return [...mods, key].join('+');
}

interface HotkeyRecorderProps {
  value: string;
  language: Language;
  platformOs?: string;
  disabled?: boolean;
  allowEmpty?: boolean;
  defaultValue?: string;
  onChange: (hotkey: string) => Promise<void>;
  onError?: (error: string | null) => void;
}

export function HotkeyRecorder({
  value,
  language,
  platformOs,
  disabled = false,
  allowEmpty = false,
  defaultValue,
  onChange,
  onError,
}: HotkeyRecorderProps) {
  const isZh = language === 'zh-CN';
  const [recording, setRecording] = useState(false);
  const displayValue = value ? formatShortcutForDisplay(value, platformOs) : '';
  const displayDefault = defaultValue ? formatShortcutForDisplay(defaultValue, platformOs) : '';

  const commit = (next: string) => {
    onError?.(null);
    void onChange(next).catch((err) => {
      onError?.(err instanceof Error ? err.message : String(err));
    });
  };

  useEffect(() => {
    if (!recording || disabled) return;
    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === 'Escape') {
        onError?.(null);
        setRecording(false);
        return;
      }
      if (isModifierOnlyKey(e)) return;
      const combo = keyEventToShortcut(e);
      if (!combo) {
        onError?.(
          isZh
            ? '普通按键需搭配 Ctrl / Alt / Shift 等修饰键，或直接使用 F1–F24'
            : 'Combine regular keys with Ctrl/Alt/Shift, or use F1–F24 directly',
        );
        return;
      }
      setRecording(false);
      commit(combo);
    };
    const onWindowBlur = () => setRecording(false);
    window.addEventListener('keydown', onKeyDown, true);
    window.addEventListener('blur', onWindowBlur);
    return () => {
      window.removeEventListener('keydown', onKeyDown, true);
      window.removeEventListener('blur', onWindowBlur);
    };
  }, [recording, disabled, isZh, onChange, onError]);

  return (
    <div className="hotkey-control">
      <button
        type="button"
        disabled={disabled}
        className={`hotkey-trigger ${recording ? 'is-recording' : ''} ${!value ? 'is-empty' : ''}`}
        title={
          disabled
            ? isZh
              ? '当前会话不支持应用内注册全局快捷键'
              : 'Global shortcut registration unavailable in current session'
            : isZh
              ? '点击录制快捷键'
              : 'Click to record shortcut'
        }
        onClick={() => {
          if (disabled) return;
          onError?.(null);
          setRecording((v) => !v);
        }}
        onBlur={() => setRecording(false)}
      >
        <Keyboard size={13} />
        <span>
          {recording
            ? t(language, 'hotkeyRecording')
            : displayValue || (isZh ? '未设置' : 'Not set')}
        </span>
      </button>
      {!disabled && defaultValue && value !== defaultValue && (
        <button
          type="button"
          className="btn-icon"
          title={isZh ? `恢复默认 (${displayDefault})` : `Reset (${displayDefault})`}
          aria-label={isZh ? `恢复默认 (${displayDefault})` : `Reset (${displayDefault})`}
          onClick={() => {
            setRecording(false);
            commit(defaultValue);
          }}
        >
          <RotateCcw size={13} />
        </button>
      )}
      {!disabled && allowEmpty && value && (
        <button
          type="button"
          className="btn-icon danger"
          title={isZh ? '清除' : 'Clear'}
          aria-label={isZh ? '清除快捷键' : 'Clear shortcut'}
          onClick={() => {
            setRecording(false);
            commit('');
          }}
        >
          <X size={13} />
        </button>
      )}
    </div>
  );
}
