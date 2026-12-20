import { normalizePlatformName, type PluginPlatform } from '@xstarter/plugin-sdk';

export type HostPlatform = PluginPlatform;

export function detectRuntimePlatform(os?: string | null): HostPlatform {
  const normalized = normalizePlatformName(os);
  if (normalized) return normalized;

  if (typeof navigator !== 'undefined') {
    const ua = navigator.userAgent.toLowerCase();
    if (ua.includes('mac os') || ua.includes('macintosh') || ua.includes('darwin')) {
      return 'macos';
    }
    if (ua.includes('linux') && !ua.includes('android')) {
      return 'linux';
    }
  }
  return 'windows';
}

export function isMacOs(os?: string | null): boolean {
  return detectRuntimePlatform(os) === 'macos';
}

export function getDefaultClipboardHotkey(os?: string | null): string {
  return isMacOs(os) ? 'Alt+Shift+V' : 'Ctrl+Shift+V';
}

export function formatShortcutForDisplay(shortcut: string, os?: string | null): string {
  const trimmed = shortcut.trim();
  if (!trimmed) return '';
  if (!isMacOs(os)) return trimmed;

  const parts = trimmed.split('+').map((p) => p.trim()).filter(Boolean);
  const mapped = parts.map((part) => {
    switch (part.toLowerCase()) {
      case 'ctrl':
      case 'control':
        return '⌃';
      case 'alt':
      case 'option':
        return '⌥';
      case 'shift':
        return '⇧';
      case 'super':
      case 'meta':
      case 'cmd':
      case 'command':
        return '⌘';
      case 'space':
        return 'Space';
      default:
        return part;
    }
  });
  return mapped.join('');
}

export function formatPlatformDisplayName(platform: string): string {
  switch (normalizePlatformName(platform)) {
    case 'windows':
      return 'Windows';
    case 'macos':
      return 'macOS';
    case 'linux':
      return 'Linux';
    default:
      return platform;
  }
}
