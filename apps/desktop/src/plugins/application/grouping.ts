import type { AppEntry, AppEntrySource } from '../../core/ipc/client';
import { scoreTextMatch } from '../../core/matching/fuzzy';

export interface AppDirGroup {
  key: string;
  displayPath: string;
  sourceKind: AppEntrySource;
  badge: string;
  totalCount: number;
  entries: AppEntry[];
}

const SOURCE_PRIORITY: Record<AppEntrySource, number> = {
  manual: 0,
  custom_dir: 1,
  start_menu: 2,
  desktop: 3,
  registry: 4,
  uwp: 5,
};

export function sourceBadgeLabel(source: AppEntrySource, isZh: boolean): string {
  switch (source) {
    case 'manual':
      return isZh ? '自定义入口' : 'Custom';
    case 'custom_dir':
      return isZh ? '自定义目录' : 'Custom Folder';
    case 'start_menu':
      return isZh ? '开始菜单' : 'Start Menu';
    case 'desktop':
      return isZh ? '桌面' : 'Desktop';
    case 'registry':
      return isZh ? '已安装' : 'Installed';
    case 'uwp':
      return 'UWP';
  }
}

export function extractFileStem(filePath: string): string {
  const cleaned = filePath.trim().replace(/^"+|"+$/g, '').replace(/[\\/]+$/, '');
  if (!cleaned) return '';
  const base = cleaned.split(/[\\/]/).pop() ?? '';
  const dot = base.lastIndexOf('.');
  return dot > 0 ? base.slice(0, dot).trim() : base.trim();
}

export function inferTopLevelDir(entry: AppEntry): string {
  if (entry.source === 'manual') return '__manual__';
  if (entry.source === 'uwp') return 'shell:AppsFolder';
  const explicit = entry.rootDir?.trim();
  if (explicit) return explicit;

  const raw = (entry.targetPath || entry.execPath).trim().replace(/^"+|"+$/g, '');
  if (!raw) return '__other__';

  // Windows path fallback: <Drive>:\<TopFolder> or <Drive>:\
  const winMatch = /^([A-Za-z]:)[\\/]([^\\/]+)?/.exec(raw);
  if (winMatch) {
    return winMatch[2] ? `${winMatch[1]}\\${winMatch[2]}` : `${winMatch[1]}\\`;
  }
  // POSIX path fallback: /<top>
  const posixMatch = /^\/([^/]+)/.exec(raw);
  if (posixMatch) {
    return `/${posixMatch[1]}`;
  }
  return raw;
}

function matchesFilter(entry: AppEntry, groupPath: string, query: string): boolean {
  const lower = query.toLowerCase();
  if (
    entry.name.toLowerCase().includes(lower) ||
    entry.keywords.toLowerCase().includes(lower) ||
    entry.execPath.toLowerCase().includes(lower) ||
    (entry.targetPath?.toLowerCase().includes(lower) ?? false) ||
    groupPath.toLowerCase().includes(lower)
  ) {
    return true;
  }
  return scoreTextMatch(query, entry.name, entry.keywords) >= 42;
}

export function groupAppsByTopLevelDir(
  apps: AppEntry[],
  filterQuery: string,
  isZh: boolean,
): AppDirGroup[] {
  const q = filterQuery.trim();
  const map = new Map<
    string,
    {
      key: string;
      displayPath: string;
      sourceKind: AppEntrySource;
      totalCount: number;
      entries: AppEntry[];
    }
  >();

  for (const app of apps) {
    const rawDir = inferTopLevelDir(app);
    const key = rawDir === '__manual__' ? '__manual__' : rawDir.toLowerCase();
    const displayPath =
      rawDir === '__manual__'
        ? isZh
          ? '手动添加的入口与脚本'
          : 'Manually added shortcuts & scripts'
        : rawDir === 'shell:AppsFolder'
          ? isZh
            ? 'Microsoft Store / UWP 应用'
            : 'Microsoft Store / UWP Apps'
          : rawDir;

    let group = map.get(key);
    if (!group) {
      group = {
        key,
        displayPath,
        sourceKind: app.source,
        totalCount: 0,
        entries: [],
      };
      map.set(key, group);
    } else if (SOURCE_PRIORITY[app.source] < SOURCE_PRIORITY[group.sourceKind]) {
      group.sourceKind = app.source;
    }

    group.totalCount += 1;
    if (!q || matchesFilter(app, displayPath, q)) {
      group.entries.push(app);
    }
  }

  const groups: AppDirGroup[] = [];
  for (const g of map.values()) {
    if (q && g.entries.length === 0) continue;
    g.entries.sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }));
    groups.push({
      key: g.key,
      displayPath: g.displayPath,
      sourceKind: g.sourceKind,
      badge: sourceBadgeLabel(g.sourceKind, isZh),
      totalCount: g.totalCount,
      entries: g.entries,
    });
  }

  groups.sort((a, b) => {
    const prioDiff = SOURCE_PRIORITY[a.sourceKind] - SOURCE_PRIORITY[b.sourceKind];
    if (prioDiff !== 0) return prioDiff;
    return a.displayPath.localeCompare(b.displayPath, undefined, { sensitivity: 'base' });
  });

  return groups;
}
