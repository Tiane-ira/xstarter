import { useEffect, useId, useState } from 'react';
import {
  CheckCircle2,
  Copy,
  Download,
  ExternalLink,
  Info,
  RefreshCw,
  RotateCcw,
  Sparkles,
} from 'lucide-react';
import { ipc, type AppInfo, type AppSettings } from '../core/ipc/client';
import {
  checkForUpdates,
  DEFAULT_RELEASES_PAGE_URL,
  DEFAULT_UPDATE_FEED_URL,
  resolveUpdateFeedUrl,
  type UpdateCheckOutcome,
} from '../core/updater';

interface AboutSectionProps {
  settings: AppSettings;
  appInfo?: AppInfo | null;
  updateOutcome?: UpdateCheckOutcome | null;
  checkingUpdate?: boolean;
  onCheckUpdates?: (overrideFeedUrl?: string) => Promise<UpdateCheckOutcome>;
  onUpdateSettings: (next: AppSettings) => Promise<void>;
  showToast: (msg: string) => void;
}

function formatErrorMessage(
  outcome: Extract<UpdateCheckOutcome, { status: 'error' }>,
  isZh: boolean,
): string {
  switch (outcome.code) {
    case 'no-release':
      return isZh
        ? '暂未检测到已发布的正式版本，请稍后再试或前往 GitHub Releases 查看'
        : 'No published release found yet. Try again later or check GitHub Releases.';
    case 'rate-limit':
      return isZh
        ? 'GitHub API 访问频率受限，请稍后再试'
        : 'GitHub API rate limit exceeded. Please try again later.';
    case 'invalid-url':
      return isZh
        ? '更新源地址格式无效，需以 https:// 或 http:// 开头'
        : 'Invalid update feed URL: must start with https:// or http://';
    case 'network':
      return isZh
        ? `网络连接失败，请检查网络或代理设置（${outcome.message}）`
        : `Network error: check your connection or proxy (${outcome.message})`;
    default:
      return isZh ? `检查失败：${outcome.message}` : `Check failed: ${outcome.message}`;
  }
}

function formatPublishedDate(raw?: string, locale?: string): string | null {
  if (!raw) return null;
  const date = new Date(raw);
  if (Number.isNaN(date.getTime())) return null;
  try {
    return new Intl.DateTimeFormat(locale || undefined, {
      year: 'numeric',
      month: 'short',
      day: 'numeric',
    }).format(date);
  } catch {
    return date.toISOString().slice(0, 10);
  }
}

export function AboutSection({
  settings,
  appInfo: initialAppInfo,
  updateOutcome: sharedOutcome,
  checkingUpdate: sharedChecking,
  onCheckUpdates,
  onUpdateSettings,
  showToast,
}: AboutSectionProps) {
  const isZh = settings.language === 'zh-CN';
  const [appInfo, setAppInfo] = useState<AppInfo | null>(initialAppInfo ?? null);
  const [feedUrl, setFeedUrl] = useState(resolveUpdateFeedUrl(settings.updateFeedUrl));
  const [localChecking, setLocalChecking] = useState(false);
  const [localOutcome, setLocalOutcome] = useState<UpdateCheckOutcome | null>(null);
  const [feedOpen, setFeedOpen] = useState(false);

  const feedInputId = useId();
  const feedHintId = useId();

  const checking = sharedChecking ?? localChecking;
  const outcome = sharedOutcome !== undefined ? sharedOutcome : localOutcome;

  useEffect(() => {
    setFeedUrl(resolveUpdateFeedUrl(settings.updateFeedUrl));
  }, [settings.updateFeedUrl]);

  useEffect(() => {
    if (initialAppInfo) {
      setAppInfo(initialAppInfo);
      return;
    }
    void ipc.getAppInfo().then(setAppInfo);
  }, [initialAppInfo]);

  const effectiveFeedUrl = resolveUpdateFeedUrl(feedUrl);
  const isCustomFeed = effectiveFeedUrl !== DEFAULT_UPDATE_FEED_URL;

  const handleSaveFeedUrl = async () => {
    const nextUrl = resolveUpdateFeedUrl(feedUrl);
    setFeedUrl(nextUrl);
    if (nextUrl === resolveUpdateFeedUrl(settings.updateFeedUrl) && settings.updateFeedUrl.trim()) {
      return;
    }
    await onUpdateSettings({ ...settings, updateFeedUrl: nextUrl });
    showToast(isZh ? '已保存更新源' : 'Update feed saved');
  };

  const handleResetFeedUrl = async () => {
    setFeedUrl(DEFAULT_UPDATE_FEED_URL);
    await onUpdateSettings({ ...settings, updateFeedUrl: DEFAULT_UPDATE_FEED_URL });
    showToast(isZh ? '已恢复官方默认更新源' : 'Reset to official update feed');
  };

  const handleCheckUpdate = async () => {
    const nextUrl = resolveUpdateFeedUrl(feedUrl);
    setFeedUrl(nextUrl);
    if (nextUrl !== settings.updateFeedUrl.trim()) {
      await onUpdateSettings({ ...settings, updateFeedUrl: nextUrl });
    }

    if (onCheckUpdates) {
      const res = await onCheckUpdates(nextUrl);
      if (res.status === 'error' && res.code === 'invalid-url') {
        setFeedOpen(true);
      }
      return;
    }

    const currentVersion = appInfo?.version ?? '0.1.0';
    setLocalChecking(true);
    try {
      const res = await checkForUpdates(
        currentVersion,
        nextUrl,
        appInfo ? { os: appInfo.os, arch: appInfo.arch } : undefined,
      );
      setLocalOutcome(res);
      if (res.status === 'error' && res.code === 'invalid-url') {
        setFeedOpen(true);
      }
    } finally {
      setLocalChecking(false);
    }
  };

  const copyPath = async (val?: string) => {
    if (!val) return;
    await ipc.writeClipboardText(val);
    showToast(isZh ? '已复制路径' : 'Path copied');
  };

  const publishedDateLabel =
    outcome?.status === 'available'
      ? formatPublishedDate(outcome.release.publishedAt, settings.language)
      : null;

  return (
    <div className="settings-section">
      <div className="about-hero">
        <div className="about-logo" aria-hidden="true">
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
          <RefreshCw size={13} className={checking ? 'spin' : ''} aria-hidden="true" />
          <span>
            {checking ? (isZh ? '检查中…' : 'Checking…') : isZh ? '检查更新' : 'Check Updates'}
          </span>
        </button>
      </div>

      {outcome?.status === 'up-to-date' && (
        <div className="update-banner success" role="status" aria-live="polite">
          <CheckCircle2 size={15} aria-hidden="true" />
          <span className="update-banner-text">
            {isZh
              ? `已是最新版本 v${outcome.currentVersion}`
              : `Up to date (v${outcome.currentVersion})`}
          </span>
          <button
            type="button"
            className="btn-secondary btn-sm"
            onClick={() =>
              void ipc.openExternalUrl(outcome.releasePageUrl || DEFAULT_RELEASES_PAGE_URL)
            }
          >
            <ExternalLink size={12} aria-hidden="true" />
            <span>{isZh ? '发布页' : 'Releases'}</span>
          </button>
        </div>
      )}

      {outcome?.status === 'available' && (
        <div className="update-banner available" role="status" aria-live="polite">
          <div className="update-available-top">
            <div className="update-available-heading">
              <div className="update-available-title">
                <Download size={15} aria-hidden="true" />
                <strong>
                  {isZh
                    ? `发现新版本 v${outcome.release.version}`
                    : `v${outcome.release.version} available`}
                </strong>
              </div>
              {(outcome.release.assetName || publishedDateLabel) && (
                <span className="update-meta">
                  {[outcome.release.assetName, publishedDateLabel].filter(Boolean).join(' · ')}
                </span>
              )}
            </div>
            <div className="update-actions">
              {outcome.release.releasePageUrl &&
                outcome.release.releasePageUrl !== outcome.release.downloadUrl && (
                  <button
                    type="button"
                    className="btn-secondary btn-sm"
                    onClick={() => void ipc.openExternalUrl(outcome.release.releasePageUrl!)}
                  >
                    <ExternalLink size={13} aria-hidden="true" />
                    <span>{isZh ? '更新日志' : 'Release Notes'}</span>
                  </button>
                )}
              {outcome.release.downloadUrl && (
                <button
                  type="button"
                  className="btn-primary btn-sm"
                  onClick={() => void ipc.openExternalUrl(outcome.release.downloadUrl)}
                >
                  <Download size={13} aria-hidden="true" />
                  <span>{isZh ? '下载安装包' : 'Download'}</span>
                </button>
              )}
            </div>
          </div>
          {outcome.release.notes && <pre className="update-notes">{outcome.release.notes}</pre>}
        </div>
      )}

      {outcome?.status === 'error' && (
        <div className="update-banner error" role="alert">
          <Info size={15} aria-hidden="true" />
          <span className="update-banner-text">{formatErrorMessage(outcome, isZh)}</span>
          {outcome.code === 'no-release' && (
            <button
              type="button"
              className="btn-secondary btn-sm"
              onClick={() => void ipc.openExternalUrl(DEFAULT_RELEASES_PAGE_URL)}
            >
              <ExternalLink size={12} aria-hidden="true" />
              <span>GitHub</span>
            </button>
          )}
        </div>
      )}

      <details
        className="xs-disclosure"
        open={feedOpen}
        onToggle={(e) => setFeedOpen(e.currentTarget.open)}
      >
        <summary>{isZh ? '更新源设置' : 'Update Feed'}</summary>
        <div className="xs-disclosure-body">
          <label htmlFor={feedInputId} className="feed-field-label">
            {isZh ? '更新检查地址（GitHub Releases API 或自定义 JSON）' : 'Update Feed URL'}
          </label>
          <p id={feedHintId} className="feed-field-hint">
            {isZh
              ? '默认连接官方 GitHub Releases；留空保存将自动恢复默认地址。'
              : 'Defaults to the official GitHub Releases API; save empty to restore default.'}
          </p>
          <div className="inline-form-row">
            <input
              id={feedInputId}
              type="url"
              className="text-input"
              aria-describedby={feedHintId}
              value={feedUrl}
              placeholder={DEFAULT_UPDATE_FEED_URL}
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
            {isCustomFeed && (
              <button
                type="button"
                className="btn-secondary btn-sm"
                title={isZh ? '恢复官方默认更新源' : 'Reset to default'}
                onClick={() => void handleResetFeedUrl()}
              >
                <RotateCcw size={12} aria-hidden="true" />
                <span>{isZh ? '默认' : 'Reset'}</span>
              </button>
            )}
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

            <dt>{isZh ? '发布页' : 'Releases'}</dt>
            <dd className="info-path-row">
              <span className="mono-text">{DEFAULT_RELEASES_PAGE_URL}</span>
              <button
                type="button"
                className="btn-icon row-reveal-action"
                title={isZh ? '打开 GitHub Releases' : 'Open GitHub Releases'}
                aria-label={isZh ? '打开 GitHub Releases 页面' : 'Open GitHub Releases page'}
                onClick={() => void ipc.openExternalUrl(DEFAULT_RELEASES_PAGE_URL)}
              >
                <ExternalLink size={12} aria-hidden="true" />
              </button>
            </dd>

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
                  <Copy size={12} aria-hidden="true" />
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
                  <Copy size={12} aria-hidden="true" />
                </button>
              )}
            </dd>
          </dl>
        </div>
      </details>
    </div>
  );
}
