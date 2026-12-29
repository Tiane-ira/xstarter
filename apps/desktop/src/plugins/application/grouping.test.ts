import { describe, expect, it } from 'vitest';
import type { AppEntry } from '../../core/ipc/client';
import { extractFileStem, groupAppsByTopLevelDir, inferTopLevelDir } from './grouping';

const makeEntry = (overrides: Partial<AppEntry>): AppEntry => ({
  id: 'id-1',
  name: 'App',
  keywords: '',
  execPath: 'C:\\Program Files\\App\\app.exe',
  source: 'registry',
  rootDir: 'C:\\Program Files',
  updatedAt: 0,
  ...overrides,
});

describe('groupAppsByTopLevelDir', () => {
  it('groups recognized entries by top-level directory case-insensitively and orders by source priority', () => {
    const apps: AppEntry[] = [
      makeEntry({
        id: 'reg-1',
        name: '7-Zip',
        execPath: 'C:\\Program Files\\7-Zip\\7zFM.exe',
        source: 'registry',
        rootDir: 'C:\\Program Files',
      }),
      makeEntry({
        id: 'reg-2',
        name: 'Git',
        execPath: 'c:\\program files\\Git\\git-bash.exe',
        source: 'registry',
        rootDir: 'c:\\program files',
      }),
      makeEntry({
        id: 'start-1',
        name: '微信',
        keywords: 'WeChat',
        execPath: 'C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\微信.lnk',
        source: 'start_menu',
        rootDir: 'C:\\ProgramData\\Microsoft\\Windows\\Start Menu',
      }),
      makeEntry({
        id: 'desk-1',
        name: 'Steam',
        execPath: 'C:\\Users\\Public\\Desktop\\Steam.lnk',
        source: 'desktop',
        rootDir: 'C:\\Users\\Public\\Desktop',
      }),
      makeEntry({
        id: 'custom-1',
        name: 'MyTool',
        execPath: 'D:\\Tools\\MyTool.exe',
        source: 'custom_dir',
        rootDir: 'D:\\Tools',
      }),
      makeEntry({
        id: 'manual-1',
        name: 'Deploy',
        execPath: 'D:\\scripts\\deploy.ps1',
        source: 'manual',
        rootDir: null,
      }),
    ];

    const groups = groupAppsByTopLevelDir(apps, '', true);
    expect(groups.map((g) => g.sourceKind)).toEqual([
      'manual',
      'custom_dir',
      'start_menu',
      'desktop',
      'registry',
    ]);

    const regGroup = groups.find((g) => g.sourceKind === 'registry');
    expect(regGroup?.totalCount).toBe(2);
    expect(regGroup?.entries.map((e) => e.name)).toEqual(['7-Zip', 'Git']);
  });

  it('filters entries by name, pinyin, keywords, and path', () => {
    const apps: AppEntry[] = [
      makeEntry({
        id: 'start-1',
        name: '微信',
        keywords: 'WeChat',
        execPath: 'C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\微信.lnk',
        source: 'start_menu',
        rootDir: 'C:\\ProgramData\\Microsoft\\Windows\\Start Menu',
      }),
      makeEntry({
        id: 'reg-1',
        name: '7-Zip',
        execPath: 'C:\\Program Files\\7-Zip\\7zFM.exe',
        source: 'registry',
        rootDir: 'C:\\Program Files',
      }),
    ];

    const pinyinMatch = groupAppsByTopLevelDir(apps, 'wx', true);
    expect(pinyinMatch).toHaveLength(1);
    expect(pinyinMatch[0]?.entries[0]?.name).toBe('微信');

    const pathMatch = groupAppsByTopLevelDir(apps, '7zfm', true);
    expect(pathMatch).toHaveLength(1);
    expect(pathMatch[0]?.entries[0]?.name).toBe('7-Zip');
  });

  it('infers fallback top-level directory when rootDir is absent', () => {
    expect(
      inferTopLevelDir(
        makeEntry({
          rootDir: undefined,
          execPath: 'D:\\Software\\Everything\\Everything.exe',
        }),
      ),
    ).toBe('D:\\Software');
  });

  it('extracts file stem cleanly across Windows/POSIX paths and quoted inputs', () => {
    expect(extractFileStem('"D:\\Tools\\MyApp.exe"')).toBe('MyApp');
    expect(extractFileStem('C:\\scripts\\deploy.prod.ps1')).toBe('deploy.prod');
    expect(extractFileStem('/usr/local/bin/mytool')).toBe('mytool');
    expect(extractFileStem('   ')).toBe('');
  });
});
