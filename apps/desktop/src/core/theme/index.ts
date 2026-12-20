import type { Language } from '../i18n';

export type ColorSchemeMode = 'system' | 'light' | 'dark';

export type ThemePresetId =
  | 'indigo'
  | 'ocean'
  | 'emerald'
  | 'amber'
  | 'rose'
  | 'graphite';

export interface ThemePresetDefinition {
  id: ThemePresetId;
  labelZh: string;
  labelEn: string;
  /** Preview swatch colors [lightAccent, darkAccent] */
  swatchLight: string;
  swatchDark: string;
}

export const DEFAULT_THEME_PRESET: ThemePresetId = 'indigo';

export const THEME_PRESETS: readonly ThemePresetDefinition[] = [
  {
    id: 'indigo',
    labelZh: '靛蓝',
    labelEn: 'Indigo',
    swatchLight: '#4f46e5',
    swatchDark: '#818cf8',
  },
  {
    id: 'ocean',
    labelZh: '海蓝',
    labelEn: 'Ocean',
    swatchLight: '#0284c7',
    swatchDark: '#38bdf8',
  },
  {
    id: 'emerald',
    labelZh: '青翠',
    labelEn: 'Emerald',
    swatchLight: '#059669',
    swatchDark: '#34d399',
  },
  {
    id: 'amber',
    labelZh: '琥珀',
    labelEn: 'Amber',
    swatchLight: '#d97706',
    swatchDark: '#fbbf24',
  },
  {
    id: 'rose',
    labelZh: '绯红',
    labelEn: 'Rose',
    swatchLight: '#e11d48',
    swatchDark: '#fb7185',
  },
  {
    id: 'graphite',
    labelZh: '极简灰',
    labelEn: 'Graphite',
    swatchLight: '#374151',
    swatchDark: '#d1d5db',
  },
] as const;

export const COLOR_SCHEME_STORAGE_KEY = 'xstarter:color-scheme';
export const THEME_PRESET_STORAGE_KEY = 'xstarter:theme-preset';

export function isValidThemePreset(value: unknown): value is ThemePresetId {
  return typeof value === 'string' && THEME_PRESETS.some((t) => t.id === value);
}

export function normalizeThemePreset(value: unknown): ThemePresetId {
  return isValidThemePreset(value) ? value : DEFAULT_THEME_PRESET;
}

export function getThemePresetLabel(preset: ThemePresetDefinition, lang: Language): string {
  return lang === 'zh-CN' ? preset.labelZh : preset.labelEn;
}

export function applyThemeToDocument(mode: ColorSchemeMode, presetInput?: string): void {
  if (typeof document === 'undefined') return;
  const preset = normalizeThemePreset(presetInput);

  const meta = document.querySelector<HTMLMetaElement>('meta[name="color-scheme"]');
  const content = mode === 'system' ? 'light dark' : mode;
  if (meta) {
    meta.content = content;
  }

  document.documentElement.dataset.theme = preset;

  try {
    if (mode === 'system') {
      localStorage.removeItem(COLOR_SCHEME_STORAGE_KEY);
    } else {
      localStorage.setItem(COLOR_SCHEME_STORAGE_KEY, mode);
    }
    localStorage.setItem(THEME_PRESET_STORAGE_KEY, preset);
  } catch {
    // Storage unavailable; DOM attributes and meta remain updated
  }
}
