import { useEffect, useState } from 'react';
import {
  CheckCircle2,
  Copy,
  Download,
  ExternalLink,
  Info,
  RefreshCw,
  Sparkles,
} from 'lucide-react';
import { ipc, type AppInfo, type AppSettings } from '../core/ipc/client';
import { checkForUpdates, type UpdateCheckOutcome } from '../core/updater';

interface AboutSectionProps {
  settings: AppSettings;
  appInfo?: AppInfo | null;
  onUpdateSettings: (next: AppSettings) => Promise<void>;
  showToast: (msg: string) => void;
}

export function AboutSection({
  settings,
  appInfo: initialAppInfo,
  onUpdateSettings,
  showToast,
}: AboutSectionProps) {
  const isZh = settings.language === 'zh-CN';
  const [appInfo, setAppInfo] = useState<AppInfo | null>(initialAppInfo ?? null);
  const [feedUrl, setFeedUrl] = useState(settings.updateFeedUrl ?? '');
  const [checking, setChecking] = useState(false);
  const [outcome, setOutcome] = useState<UpdateCheckOutcome | null>(null);
  const [feedOpen, setFeedOpen] = useState(false);

  useEffect(() => {
    setFeedUrl(settings.updateFeedUrl ?? '');
  }, [settings.updateFeedUrl]);

  useEffect(() => {
    if (initialAppInfo) {
      setAppInfo(initialAppInfo);
      return;
    }
    void ipc.getAppInfo().then(setAppInfo);
  }, [initialAppInfo]);

  const handleSaveFeedUrl = async () => {
    const trimmed = feedUrl.trim();
    if (trimmed === (settings.updateFeedUrl ?? '')) return;
    await onUpdateSettings({ ...settings, updateFeedUrl: trimmed });
    showToast(isZh ? '已保存更新源' : 'Update feed saved');
  };

  const handleCheckUpdate = async () => {
    const currentVersion = appInfo?.version ?? '0.1.0';
    const trimmed = feedUrl.trim();
    if (trimmed !== (settings.updateFeedUrl ?? '')) {
      await onUpdateSettings({ ...settings, updateFeedUrl: trimmed });
    }
    setChecking(true);
    try {
      const res = await checkForUpdates(
        currentVersion,
        trimmed,
        appInfo ? { os: appInfo.os, arch: appInfo.arch } : undefined,
      );
      setOutcome(res);
      if (res.status === 'unconfigured') {
        setFeedOpen(true);
      }
    } finally {
      setChecking(false);
    }
  };

  const copyPath = async (val?: string) => {
    if (!val) return;
    await ipc.writeClipboardText(val);
    showToast(isZh ? '已复制路径' : 'Path copied');
  };

  return (
    <div className="settings-section">
      <div className="about-hero">
        <div className="about-logo">
          <Sparkles size={22} />
        </div>
        <div className="about-hero-text">
          <div className="about-title-row">
            <h2 className="section-title">{appInfo?.name ?? 'xstarter'}</h2>
            <span className="version-pill">v{appInfo?.version ?? '0.1.0'}</span>
          </div>
          <p className="section-desc">
            {isZh ? '轻量级效率启动器' : 'Lightweight extensible launcher'}
          </p>
        </div>
        <button
          type="button"
          className="btn-primary btn-sm"
          disabled={checking}
          onClick={() => void handleCheckUpdate()}
        >
          <RefreshCw size={13} className={checking ? 'spin' : ''} />
          <span>
            {checking ? (isZh ? '检查中…' : 'Checking…') : isZh ? '检查更新' : 'Check Updates'}
          </span>
        </button>
      </div>

      {outcome?.status === 'unconfigured' && (
        <div className="update-banner info">
          <Info size={15} />
          <span>{isZh ? '请先在下方配置更新源地址' : 'Configure an update feed URL below'}</span>
        </div>
      )}

      {outcome?.status === 'up-to-date' && (
        <div className="update-banner success">
          <CheckCircle2 size={15} />
          <span>
            {isZh
              ? `已是最新版本 v${outcome.currentVersion}`
              : `Up to date (v${outcome.currentVersion})`}
          </span>
        </div>
      )}

      {outcome?.status === 'available' && (
        <div className="update-banner available">
          <div className="update-available-top">
            <div className="update-available-title">
              <Download size={15} />
              <strong>
                {isZh
                  ? `发现新版本 v${outcome.release.version}`
                  : `v${outcome.release.version} available`}
              </strong>
            </div>
            {outcome.release.downloadUrl && (
              <button
                type="button"
                className="btn-primary btn-sm"
                onClick={() => void ipc.openExternalUrl(outcome.release.downloadUrl)}
              >
                <ExternalLink size={13} />
                <span>{isZh ? '下载' : 'Download'}</span>
              </button>
            )}
          </div>
          {outcome.release.notes && <pre className="update-notes">{outcome.release.notes}</pre>}
        </div>
      )}

      {outcome?.status === 'error' && (
        <div className="update-banner error">
          <Info size={15} />
          <span>{isZh ? `检查失败：${outcome.message}` : `Check failed: ${outcome.message}`}</span>
        </div>
      )}

      <details
        className="xs-disclosure"
        open={feedOpen}
        onToggle={(e) => setFeedOpen(e.currentTarget.open)}
      >
        <summary>{isZh ? '更新源设置' : 'Update Feed'}</summary>
        <div className="xs-disclosure-body">
          <div className="inline-form-row">
            <input
              type="url"
              className="text-input"
              aria-label={isZh ? '更新源地址' : 'Update feed URL'}
              value={feedUrl}
              placeholder="https://api.github.com/repos/<owner>/xstarter/releases/latest"
              onChange={(e) => setFeedUrl(e.target.value)}
              onBlur={() => void handleSaveFeedUrl()}
            />
            <button
              type="button"
              className="btn-secondary btn-sm"
              onClick={() => void handleSaveFeedUrl()}
            >
              {isZh ? '保存' : 'Save'}
            </button>
          </div>
        </div>
      </details>

      <details className="xs-disclosure">
        <summary>{isZh ? '环境与目录' : 'Environment & Paths'}</summary>
        <div className="xs-disclosure-body">
          <dl className="info-grid">
            <dt>{isZh ? '平台' : 'Platform'}</dt>
            <dd className="mono-text">
              {appInfo
                ? `${appInfo.os} (${appInfo.arch})${appInfo.sessionType ? ` · ${appInfo.sessionType}` : ''}`
                : '—'}
            </dd>

            <dt>Tauri</dt>
            <dd className="mono-text">v{appInfo?.tauriVersion ?? '2.x'}</dd>

            <dt>{isZh ? '数据目录' : 'Data'}</dt>
            <dd className="info-path-row">
              <span className="mono-text">{appInfo?.dataDir || '—'}</span>
              {appInfo?.dataDir && (
                <button
                  type="button"
                  className="btn-icon row-reveal-action"
                  title={isZh ? '复制路径' : 'Copy path'}
                  aria-label={isZh ? '复制数据目录路径' : 'Copy data directory path'}
                  onClick={() => void copyPath(appInfo.dataDir)}
                >
                  <Copy size={12} />
                </button>
              )}
            </dd>

            <dt>{isZh ? '插件目录' : 'Plugins'}</dt>
            <dd className="info-path-row">
              <span className="mono-text">{appInfo?.pluginsDir || '—'}</span>
              {appInfo?.pluginsDir && (
                <button
                  type="button"
                  className="btn-icon row-reveal-action"
                  title={isZh ? '复制路径' : 'Copy path'}
                  aria-label={isZh ? '复制插件目录路径' : 'Copy plugins directory path'}
                  onClick={() => void copyPath(appInfo.pluginsDir)}
                >
                  <Copy size={12} />
                </button>
              )}
            </dd>
          </dl>
        </div>
      </details>
    </div>
  );
}
