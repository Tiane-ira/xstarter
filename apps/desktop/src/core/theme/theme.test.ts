import { describe, expect, it } from 'vitest';
import {
  DEFAULT_THEME_PRESET,
  getThemePresetLabel,
  isValidThemePreset,
  normalizeThemePreset,
  THEME_PRESETS,
} from './index';

describe('theme config registry', () => {
  it('validates and normalizes theme presets safely', () => {
    for (const preset of THEME_PRESETS) {
      expect(isValidThemePreset(preset.id)).toBe(true);
      expect(normalizeThemePreset(preset.id)).toBe(preset.id);
      expect(getThemePresetLabel(preset, 'zh-CN')).toBeTruthy();
      expect(getThemePresetLabel(preset, 'en-US')).toBeTruthy();
    }
    expect(isValidThemePreset('unknown-theme')).toBe(false);
    expect(normalizeThemePreset('unknown-theme')).toBe(DEFAULT_THEME_PRESET);
    expect(normalizeThemePreset(undefined)).toBe(DEFAULT_THEME_PRESET);
  });
});
