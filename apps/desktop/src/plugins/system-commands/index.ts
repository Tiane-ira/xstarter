import { ipc, type SystemCommandKind } from '../../core/ipc/client';
import { scoreTextMatch } from '../../core/matching/fuzzy';
import { detectRuntimePlatform } from '../../core/platform';
import type { BuiltinPluginDefinition, LauncherActionItem } from '../../core/registry/types';

interface SystemActionDef {
  kind: SystemCommandKind;
  titleZh: string;
  titleEn: string;
  macTitleZh?: string;
  macTitleEn?: string;
  descZh: string;
  descEn: string;
  macDescZh?: string;
  macDescEn?: string;
  keywords: string;
  destructive: boolean;
}

const SYSTEM_ACTIONS: SystemActionDef[] = [
  {
    kind: 'lock',
    titleZh: '锁定屏幕',
    titleEn: 'Lock Screen',
    descZh: '立即锁定当前系统会话',
    descEn: 'Lock the current workstation immediately',
    keywords: 'lock suoping 锁屏 锁定',
    destructive: false,
  },
  {
    kind: 'sleep',
    titleZh: '系统睡眠',
    titleEn: 'Sleep',
    descZh: '将计算机挂起进入睡眠状态',
    descEn: 'Put the computer into sleep mode',
    keywords: 'sleep suspend shuimian 睡眠 休眠',
    destructive: false,
  },
  {
    kind: 'restart',
    titleZh: '重新启动',
    titleEn: 'Restart Computer',
    descZh: '立即重启操作系统',
    descEn: 'Restart the operating system immediately',
    keywords: 'restart reboot chongqi 重启 重新启动',
    destructive: true,
  },
  {
    kind: 'shutdown',
    titleZh: '关闭计算机',
    titleEn: 'Shut Down Computer',
    descZh: '立即关闭计算机电源',
    descEn: 'Power off the computer immediately',
    keywords: 'shutdown poweroff guanji 关机 关闭电源',
    destructive: true,
  },
  {
    kind: 'empty_trash',
    titleZh: '清空回收站',
    titleEn: 'Empty Recycle Bin',
    macTitleZh: '清倒废纸篓',
    macTitleEn: 'Empty Trash',
    descZh: '永久清空系统回收站中的全部文件',
    descEn: 'Permanently empty all items in the system trash',
    macDescZh: '永久清空 macOS 废纸篓中的全部文件',
    macDescEn: 'Permanently empty all items in macOS Trash',
    keywords: 'trash recycle empty qingkong huishouzhan feizhilou 清空回收站 废纸篓 垃圾桶',
    destructive: true,
  },
];

export const systemCommandsPlugin: BuiltinPluginDefinition = {
  manifest: {
    id: 'builtin.system-commands',
    name: '系统命令',
    version: '1.0.0',
    apiVersion: '1',
    description: '锁屏、睡眠、重启、关机与清空回收站/废纸篓',
    author: 'xstarter',
    platforms: ['windows', 'macos', 'linux'],
    modes: ['inline'],
    triggers: [
      {
        id: 'sys',
        label: '系统命令',
        keywords: ['lock', 'sleep', 'restart', 'shutdown', 'trash', '锁屏', '睡眠', '重启', '关机', '回收站', '废纸篓'],
        mode: 'inline',
      },
    ],
    permissions: [],
    settingsSchema: [
      {
        key: 'confirmDestructive',
        type: 'boolean',
        label: '危险操作二次确认',
        description: '重启、关机或清空回收站/废纸篓前确认',
        default: true,
      },
    ],
  },
  iconType: 'system',
  defaultEnabled: true,
  defaultConfig: {
    confirmDestructive: true,
  },
  queryInline(ctx) {
    const q = ctx.query.trim();
    if (!q) return [];

    const isZh = ctx.settings.language === 'zh-CN';
    const platform = detectRuntimePlatform(ctx.platformOs);
    const onMac = platform === 'macos';
    const useTrashWordEn = platform === 'macos' || platform === 'linux';
    const confirmDestructive = ctx.pluginState.config.confirmDestructive !== false;
    const items: LauncherActionItem[] = [];

    for (const action of SYSTEM_ACTIONS) {
      const title = isZh
        ? (onMac && action.macTitleZh ? action.macTitleZh : action.titleZh)
        : (useTrashWordEn && action.macTitleEn ? action.macTitleEn : action.titleEn);
      const confirmDesc = isZh
        ? (onMac && action.macDescZh ? action.macDescZh : action.descZh)
        : (onMac && action.macDescEn ? action.macDescEn : action.descEn);
      const score = scoreTextMatch(q, title, action.keywords);
      if (score < 52) continue;

      items.push({
        id: `sys:${action.kind}`,
        pluginId: 'builtin.system-commands',
        title,
        badge: isZh ? '系统' : 'System',
        iconType: 'system',
        score: score + 10,
        kind: 'execute',
        usageKey: `sys:${action.kind}`,
        requiresConfirmation:
          action.destructive && confirmDestructive
            ? {
                title: isZh ? `确认${title}？` : `Confirm ${title}?`,
                message: confirmDesc,
                confirmLabel: isZh ? '确认' : 'Confirm',
              }
            : undefined,
        execute: async () => {
          await ipc.executeSystemCommand(action.kind);
          if (action.kind === 'empty_trash') {
            ctx.showToast(
              isZh
                ? onMac
                  ? '废纸篓已清倒'
                  : '回收站已清空'
                : useTrashWordEn
                  ? 'Trash emptied'
                  : 'Recycle bin emptied',
            );
          }
          await ctx.hideWindow();
        },
      });
    }

    return items;
  },
};
