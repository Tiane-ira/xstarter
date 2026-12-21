import { Fragment, useEffect, useRef, useState, type ReactNode } from 'react';
import {
  AlertCircle,
  Bug,
  Check,
  CheckCircle2,
  ClipboardList,
  Copy,
  Download,
  ExternalLink,
  FolderOpen,
  GitBranch,
  RefreshCw,
  Tag,
} from 'lucide-react';
import appIconUrl from '../../src-tauri/icons/128x128.png';
import { ipc, type AppInfo, type AppSettings } from '../core/ipc/client';
import { formatPlatformDisplayName } from '../core/platform';
import {
  checkForUpdates,
  DEFAULT_ISSUES_URL,
  DEFAULT_RELEASES_PAGE_URL,
  DEFAULT_REPO_URL,
  formatFileSize,
  type UpdateCheckOutcome,
} from '../core/updater';

interface AboutSectionProps {
  settings: AppSettings;
  appInfo?: AppInfo | null;
  updateOutcome?: UpdateCheckOutcome | null;
  checkingUpdate?: boolean;
  onCheckUpdates?: () => Promise<UpdateCheckOutcome>;
  showToast: (msg: string) => void;
}

function formatErrorMessage(
  outcome: Extract<UpdateCheckOutcome, { status: 'error' }>,
  isZh: boolean,
): string {
  switch (outcome.code) {
    case 'no-release':
      return isZh
        ? '暂未检测到已发布的正式版本，请稍后再试或前往 GitHub Releases 查看。'
        : 'No published release found yet. Try again later or check GitHub Releases.';
    case 'rate-limit': {
      const mins = outcome.retryAfterSec ? Math.max(1, Math.ceil(outcome.retryAfterSec / 60)) : null;
      if (mins) {
        return isZh
          ? `GitHub API 访问频率受限，约 ${mins} 分钟后再试，或直接前往 Releases 查看。`
          : `GitHub API rate limit reached. Try again in ~${mins} min or open GitHub Releases.`;
      }
      return isZh
        ? 'GitHub API 访问频率受限，请稍后再试或直接前往 Releases 查看。'
        : 'GitHub API rate limit exceeded. Try again later or open GitHub Releases.';
    }
    case 'timeout':
      return isZh
        ? '检查更新超时，请检查网络连接或代理设置后重试。'
        : 'Update check timed out. Check your network or proxy and try again.';
    case 'parse':
      return isZh
        ? 'GitHub Releases 返回的数据格式异常，请稍后重试。'
        : 'Unexpected response from GitHub Releases. Please try again later.';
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

function formatCheckedTime(timestamp?: number, locale?: string): string | null {
  if (!timestamp) return null;
  const date = new Date(timestamp);
  if (Number.isNaN(date.getTime())) return null;
  try {
    return new Intl.DateTimeFormat(locale || undefined, {
      hour: '2-digit',
      minute: '2-digit',
    }).format(date);
  } catch {
    return date.toTimeString().slice(0, 5);
  }
}

function renderInlineMarkdown(text: string): ReactNode[] {
  const parts = text.split(/(`[^`]+`|\*\*[^*]+\*\*)/g);
  return parts.map((part, idx) => {
    if (part.startsWith('`') && part.endsWith('`') && part.length > 2) {
      return <code key={idx}>{part.slice(1, -1)}</code>;
    }
    if (part.startsWith('**') && part.endsWith('**') && part.length > 4) {
      return <strong key={idx}>{part.slice(2, -2)}</strong>;
    }
    return <Fragment key={idx}>{part}</Fragment>;
  });
}

function ReleaseNotes({ notes }: { notes: string }) {
  const lines = notes.replace(/\r\n/g, '\n').trim().split('\n');
  const blocks: ReactNode[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i] ?? '';
    const trimmed = line.trim();
    if (!trimmed) {
      i++;
      continue;
    }
    if (trimmed.startsWith('```')) {
      const codeLines: string[] = [];
      i++;
      while (i < lines.length && !(lines[i] ?? '').trim().startsWith('```')) {
        codeLines.push(lines[i] ?? '');
        i++;
      }
      i++; // skip closing fence
      blocks.push(
        <pre key={`code-${i}`} className="release-notes-code">
          <code>{codeLines.join('\n')}</code>
        </pre>,
      );
      continue;
    }
    const heading = trimmed.match(/^#{1,4}\s+(.+)$/);
    if (heading) {
      blocks.push(
        <h4 key={`h-${i}`} className="release-notes-heading">
          {renderInlineMarkdown(heading[1])}
        </h4>,
      );
      i++;
      continue;
    }
    if (/^[-*]\s+/.test(trimmed)) {
      const items: ReactNode[] = [];
      while (i < lines.length && /^[-*]\s+/.test((lines[i] ?? '').trim())) {
        const content = (lines[i] ?? '').trim().replace(/^[-*]\s+/, '');
        items.push(<li key={`li-${i}`}>{renderInlineMarkdown(content)}</li>);
        i++;
      }
      blocks.push(
        <ul key={`ul-${i}`} className="release-notes-list">
          {items}
        </ul>,
      );
      continue;
    }
    blocks.push(
      <p key={`p-${i}`} className="release-notes-para">
        {renderInlineMarkdown(trimmed)}
      </p>,
    );
    i++;
  }

  return <div className="update-notes">{blocks}</div>;
}

export function AboutSection({
  settings,
  appInfo: initialAppInfo,
  updateOutcome: sharedOutcome,
  checkingUpdate: sharedChecking,
  onCheckUpdates,
  showToast,
}: AboutSectionProps) {
  const isZh = settings.language === 'zh-CN';
  const [appInfo, setAppInfo] = useState<AppInfo | null>(initialAppInfo ?? null);
  const [localChecking, setLocalChecking] = useState(false);
  const [localOutcome, setLocalOutcome] = useState<UpdateCheckOutcome | null>(null);
  const [copiedKey, setCopiedKey] = useState<string | null>(null);

  const copyTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const checking = sharedChecking ?? localChecking;
  const outcome = sharedOutcome !== undefined ? sharedOutcome : localOutcome;

  useEffect(() => {
    if (initialAppInfo) {
      setAppInfo(initialAppInfo);
      return;
    }
    void ipc.getAppInfo().then(setAppInfo);
  }, [initialAppInfo]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
    };
  }, []);

  const handleCheckUpdate = async () => {
    let res: UpdateCheckOutcome;
    if (onCheckUpdates) {
      res = await onCheckUpdates();
    } else {
      const currentVersion = appInfo?.version ?? '0.0.1';
      setLocalChecking(true);
      try {
        res = await checkForUpdates(
          currentVersion,
          appInfo ? { os: appInfo.os, arch: appInfo.arch } : undefined,
        );
        setLocalOutcome(res);
      } finally {
        setLocalChecking(false);
      }
    }

    if (res.status === 'up-to-date') {
      showToast(isZh ? `已是最新版本 v${res.currentVersion}` : `Up to date (v${res.currentVersion})`);
    }
  };

  const triggerCopy = async (key: string, text: string | undefined, okMsg: string) => {
    if (!text) return;
    try {
      await ipc.writeClipboardText(text);
      setCopiedKey(key);
      if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
      copyTimerRef.current = setTimeout(() => setCopiedKey(null), 1800);
      showToast(okMsg);
    } catch {
      showToast(isZh ? '复制失败' : 'Copy failed');
    }
  };

  const handleOpenDir = async (kind: 'data' | 'plugins') => {
    try {
      await ipc.openAppDir(kind);
    } catch (err) {
      showToast(err instanceof Error ? err.message : String(err));
    }
  };

  const formatSessionLabel = (session?: string | null) => {
    if (!session) return null;
    if (session.toLowerCase() === 'wayland') return 'Wayland';
    if (session.toLowerCase() === 'x11') return 'X11';
    return session;
  };

  const platformDisplay = appInfo
    ? [
        `${formatPlatformDisplayName(appInfo.os)} (${appInfo.arch})`,
        formatSessionLabel(appInfo.sessionType),
      ]
        .filter(Boolean)
        .join(' · ')
    : '—';

  const copyDiagnostics = () => {
    const lines = [
      `xstarter: v${appInfo?.version ?? '0.0.1'}`,
      `Platform: ${platformDisplay}`,
      `Tauri: v${appInfo?.tauriVersion ?? '2.x'}`,
      ...(appInfo?.runtimePrefix ? [`Runtime: ${appInfo.runtimePrefix}`] : []),
    ];
    void triggerCopy(
      'diagnostics',
      lines.join('\n'),
      isZh ? '已复制环境诊断信息' : 'Diagnostics copied',
    );
  };

  const publishedDateLabel =
    outcome?.status === 'available'
      ? formatPublishedDate(outcome.release.publishedAt, settings.language)
      : null;
  const assetSizeLabel =
    outcome?.status === 'available' ? formatFileSize(outcome.release.assetSize) : null;
  const checkedTimeLabel = outcome ? formatCheckedTime(outcome.checkedAt, settings.language) : null;

  return (
    <div className="settings-section">
      {/* Hero & Primary Update Action */}
      <div className="about-hero">
        <img
          src={appIconUrl}
          alt=""
          aria-hidden="true"
          className="about-logo"
          width={46}
          height={46}
          draggable={false}
        />
        <div className="about-hero-text">
          <div className="about-title-row">
            <h2 className="section-title">{appInfo?.name ?? 'xstarter'}</h2>
            <span className="version-pill">v{appInfo?.version ?? '0.0.1'}</span>
          </div>
          <p className="section-desc">
            {isZh ? '轻量级跨平台效率启动器' : 'Lightweight extensible desktop launcher'}
            {checkedTimeLabel && (
              <span className="about-checked-time">
                {' · '}
                {isZh ? `上次检查 ${checkedTimeLabel}` : `Checked at ${checkedTimeLabel}`}
              </span>
            )}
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

      {/* Update Outcome Banners */}
      {outcome?.status === 'up-to-date' && (
        <div className="update-banner success" role="status" aria-live="polite">
          <CheckCircle2 size={15} aria-hidden="true" />
          <span className="update-banner-text">
            {isZh
              ? `当前已是最新版本 v${outcome.currentVersion}`
              : `You're up to date (v${outcome.currentVersion})`}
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
                <span className="update-version-diff">
                  v{outcome.currentVersion} → v{outcome.release.version}
                </span>
              </div>
              {(outcome.release.assetName || assetSizeLabel || publishedDateLabel) && (
                <span className="update-meta">
                  {[outcome.release.assetName, assetSizeLabel, publishedDateLabel]
                    .filter(Boolean)
                    .join(' · ')}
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
                    <span>{isZh ? '发布页' : 'Release Page'}</span>
                  </button>
                )}
              {(outcome.release.downloadUrl || outcome.release.releasePageUrl) && (
                <button
                  type="button"
                  className="btn-primary btn-sm"
                  onClick={() =>
                    void ipc.openExternalUrl(
                      outcome.release.downloadUrl || outcome.release.releasePageUrl!,
                    )
                  }
                >
                  <Download size={13} aria-hidden="true" />
                  <span>
                    {outcome.release.assetName
                      ? isZh
                        ? '下载安装包'
                        : 'Download'
                      : isZh
                        ? '前往下载'
                        : 'Open Download'}
                  </span>
                </button>
              )}
            </div>
          </div>
          {outcome.release.notes.trim() && <ReleaseNotes notes={outcome.release.notes} />}
        </div>
      )}

      {outcome?.status === 'error' && (
        <div className="update-banner error" role="alert">
          <AlertCircle size={15} aria-hidden="true" className="update-banner-icon" />
          <span className="update-banner-text">{formatErrorMessage(outcome, isZh)}</span>
          <div className="update-actions">
            <button
              type="button"
              className="btn-secondary btn-sm"
              disabled={checking}
              onClick={() => void handleCheckUpdate()}
            >
              <RefreshCw size={12} className={checking ? 'spin' : ''} aria-hidden="true" />
              <span>{isZh ? '重试' : 'Retry'}</span>
            </button>
            <button
              type="button"
              className="btn-secondary btn-sm"
              onClick={() => void ipc.openExternalUrl(DEFAULT_RELEASES_PAGE_URL)}
            >
              <ExternalLink size={12} aria-hidden="true" />
              <span>Releases</span>
            </button>
          </div>
        </div>
      )}

      {/* Quick External Links */}
      <div className="about-links" aria-label={isZh ? '项目链接' : 'Project links'}>
        <button
          type="button"
          className="about-link-btn"
          onClick={() => void ipc.openExternalUrl(DEFAULT_REPO_URL)}
        >
          <GitBranch size={13} aria-hidden="true" />
          <span>GitHub</span>
          <ExternalLink size={11} className="about-link-ext" aria-hidden="true" />
        </button>
        <button
          type="button"
          className="about-link-btn"
          onClick={() => void ipc.openExternalUrl(DEFAULT_RELEASES_PAGE_URL)}
        >
          <Tag size={13} aria-hidden="true" />
          <span>{isZh ? '版本发布' : 'Releases'}</span>
          <ExternalLink size={11} className="about-link-ext" aria-hidden="true" />
        </button>
        <button
          type="button"
          className="about-link-btn"
          onClick={() => void ipc.openExternalUrl(DEFAULT_ISSUES_URL)}
        >
          <Bug size={13} aria-hidden="true" />
          <span>{isZh ? '反馈问题' : 'Report Issue'}</span>
          <ExternalLink size={11} className="about-link-ext" aria-hidden="true" />
        </button>
      </div>

      {/* Environment & Local Directories */}
      <details className="xs-disclosure" open>
        <summary>{isZh ? '环境与目录' : 'Environment & Paths'}</summary>
        <div className="xs-disclosure-body">
          <dl className="info-grid">
            <dt>{isZh ? '运行平台' : 'Platform'}</dt>
            <dd className="info-path-row">
              <span className="mono-text">{platformDisplay}</span>
              <button
                type="button"
                className="btn-secondary btn-sm copy-feedback-btn"
                data-copied={copiedKey === 'diagnostics' ? '' : undefined}
                onClick={copyDiagnostics}
              >
                {copiedKey === 'diagnostics' ? (
                  <Check size={12} aria-hidden="true" />
                ) : (
                  <ClipboardList size={12} aria-hidden="true" />
                )}
                <span>
                  {copiedKey === 'diagnostics'
                    ? isZh
                      ? '已复制'
                      : 'Copied'
                    : isZh
                      ? '复制诊断信息'
                      : 'Copy Info'}
                </span>
              </button>
            </dd>

            <dt>Tauri</dt>
            <dd className="mono-text">v{appInfo?.tauriVersion ?? '2.x'}</dd>

            {appInfo?.runtimePrefix && (
              <>
                <dt>{isZh ? '用户空间' : 'Runtime'}</dt>
                <dd className="info-path-row">
                  <span className="mono-text">{appInfo.runtimePrefix}</span>
                  <div className="info-row-actions">
                    <button
                      type="button"
                      className="btn-icon row-reveal-action"
                      data-copied={copiedKey === 'runtimePrefix' ? '' : undefined}
                      title={isZh ? '复制路径' : 'Copy path'}
                      aria-label={isZh ? '复制用户空间路径' : 'Copy runtime prefix path'}
                      onClick={() =>
                        void triggerCopy(
                          'runtimePrefix',
                          appInfo.runtimePrefix ?? undefined,
                          isZh ? '已复制用户空间路径' : 'Runtime path copied',
                        )
                      }
                    >
                      {copiedKey === 'runtimePrefix' ? (
                        <Check size={13} aria-hidden="true" />
                      ) : (
                        <Copy size={12} aria-hidden="true" />
                      )}
                    </button>
                  </div>
                </dd>
              </>
            )}

            <dt>{isZh ? '数据目录' : 'Data'}</dt>
            <dd className="info-path-row">
              <span className="mono-text">{appInfo?.dataDir || '—'}</span>
              {appInfo?.dataDir && (
                <div className="info-row-actions">
                  <button
                    type="button"
                    className="btn-icon row-reveal-action"
                    title={isZh ? '打开数据目录' : 'Open data folder'}
                    aria-label={isZh ? '打开数据目录' : 'Open data folder'}
                    onClick={() => void handleOpenDir('data')}
                  >
                    <FolderOpen size={13} aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    className="btn-icon row-reveal-action"
                    data-copied={copiedKey === 'dataDir' ? '' : undefined}
                    title={isZh ? '复制路径' : 'Copy path'}
                    aria-label={isZh ? '复制数据目录路径' : 'Copy data directory path'}
                    onClick={() =>
                      void triggerCopy(
                        'dataDir',
                        appInfo.dataDir,
                        isZh ? '已复制数据目录路径' : 'Data path copied',
                      )
                    }
                  >
                    {copiedKey === 'dataDir' ? (
                      <Check size={13} aria-hidden="true" />
                    ) : (
                      <Copy size={12} aria-hidden="true" />
                    )}
                  </button>
                </div>
              )}
            </dd>

            <dt>{isZh ? '插件目录' : 'Plugins'}</dt>
            <dd className="info-path-row">
              <span className="mono-text">{appInfo?.pluginsDir || '—'}</span>
              {appInfo?.pluginsDir && (
                <div className="info-row-actions">
                  <button
                    type="button"
                    className="btn-icon row-reveal-action"
                    title={isZh ? '打开插件目录' : 'Open plugins folder'}
                    aria-label={isZh ? '打开插件目录' : 'Open plugins folder'}
                    onClick={() => void handleOpenDir('plugins')}
                  >
                    <FolderOpen size={13} aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    className="btn-icon row-reveal-action"
                    data-copied={copiedKey === 'pluginsDir' ? '' : undefined}
                    title={isZh ? '复制路径' : 'Copy path'}
                    aria-label={isZh ? '复制插件目录路径' : 'Copy plugins directory path'}
                    onClick={() =>
                      void triggerCopy(
                        'pluginsDir',
                        appInfo.pluginsDir,
                        isZh ? '已复制插件目录路径' : 'Plugins path copied',
                      )
                    }
                  >
                    {copiedKey === 'pluginsDir' ? (
                      <Check size={13} aria-hidden="true" />
                    ) : (
                      <Copy size={12} aria-hidden="true" />
                    )}
                  </button>
                </div>
              )}
            </dd>
          </dl>
        </div>
      </details>
    </div>
  );
}
