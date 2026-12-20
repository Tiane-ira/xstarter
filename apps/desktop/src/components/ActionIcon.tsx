import { useEffect, useState } from 'react';
import {
  AppWindow,
  Calculator,
  ClipboardList,
  Globe,
  Power,
  Puzzle,
  Settings,
} from 'lucide-react';
import { ipc } from '../core/ipc/client';
import type { LauncherActionItem } from '../core/registry/types';
import { buildExternalPluginUrl } from '../core/sandbox/PluginSandboxFrame';

interface ActionIconProps {
  iconType?: LauncherActionItem['iconType'];
  iconPath?: string | null;
  iconUrl?: string | null;
  pluginId?: string;
}

const iconDataUrlCache = new Map<string, string | null>();

export function ActionIcon({ iconType, iconPath, iconUrl, pluginId }: ActionIconProps) {
  const [dataUrl, setDataUrl] = useState<string | null>(() =>
    iconPath && iconDataUrlCache.has(iconPath) ? iconDataUrlCache.get(iconPath) ?? null : null,
  );
  const [imgFailed, setImgFailed] = useState(false);

  useEffect(() => {
    setImgFailed(false);
    if (!iconPath) {
      setDataUrl(null);
      return;
    }
    if (iconDataUrlCache.has(iconPath)) {
      setDataUrl(iconDataUrlCache.get(iconPath) ?? null);
      return;
    }
    let cancelled = false;
    void ipc
      .readImageDataUrl(iconPath)
      .then((url) => {
        iconDataUrlCache.set(iconPath, url);
        if (!cancelled) setDataUrl(url);
      })
      .catch(() => {
        iconDataUrlCache.set(iconPath, null);
        if (!cancelled) setDataUrl(null);
      });
    return () => {
      cancelled = true;
    };
  }, [iconPath]);

  const resolvedExternalUrl =
    iconUrl && pluginId && iconUrl.startsWith('xplugin://')
      ? buildExternalPluginUrl(
          pluginId,
          iconUrl.replace(`xplugin://${pluginId}/`, ''),
        )
      : iconUrl;

  if (dataUrl && !imgFailed) {
    return (
      <span className="action-icon-box">
        <img src={dataUrl} alt="" className="action-icon-img" onError={() => setImgFailed(true)} />
      </span>
    );
  }

  if (resolvedExternalUrl && !imgFailed) {
    return (
      <span className="action-icon-box">
        <img
          src={resolvedExternalUrl}
          alt=""
          className="action-icon-img"
          onError={() => setImgFailed(true)}
        />
      </span>
    );
  }

  const iconClass = `action-icon-box tone-${iconType ?? 'plugin'}`;
  switch (iconType) {
    case 'app':
      return (
        <span className={iconClass}>
          <AppWindow size={18} />
        </span>
      );
    case 'calculator':
      return (
        <span className={iconClass}>
          <Calculator size={18} />
        </span>
      );
    case 'clipboard':
      return (
        <span className={iconClass}>
          <ClipboardList size={18} />
        </span>
      );
    case 'system':
      return (
        <span className={iconClass}>
          <Power size={18} />
        </span>
      );
    case 'web':
      return (
        <span className={iconClass}>
          <Globe size={18} />
        </span>
      );
    case 'settings':
      return (
        <span className={iconClass}>
          <Settings size={18} />
        </span>
      );
    default:
      return (
        <span className={iconClass}>
          <Puzzle size={18} />
        </span>
      );
  }
}
