# xstarter

一款基于 **Tauri v2 (Rust + React/TypeScript)** 的跨平台效率启动器与插件底座（类 uTools + Raycast）。

## 核心特性

- **轻量跨平台底座（Windows / macOS arm64 / Linux `.deb`）**：Rust 后端 + React 前端，采用 `PlatformAdapter` trait 抽象三端能力，默认主唤醒快捷键 `Alt+Space`（macOS 展示为 `⌥Space`），支持自定义快捷键、开机自启、系统托盘与失焦自动隐藏。
  - **macOS (Apple Silicon)**：菜单栏 Accessory 启动器模式（隐藏 Dock / Cmd+Tab）、支持全屏 Space 悬浮、读取 `Info.plist` 中英文名并通过 AppKit 提取真实应用图标。
  - **Linux (Debian/Ubuntu `.deb` & 用户空间 Runtime)**：支持 XDG / Flatpak / Snap、用户空间 `apt-local` / `runtime` 前缀自动探测（兼顾宿主机与用户空间 `.desktop` / 图标扫描、前缀重映射、进程环境隔离与开机自启兼容）及多桌面环境系统命令回退；X11 原生全局快捷键与剪贴板持久化，Wayland 支持 `wayland-data-control` 剪贴板及单实例 CLI 唤醒命令（`xstarter --toggle` / `xstarter --clipboard`）。
- **双模式插件系统与自主平台控制**：
  - **搜索列表模式（Inline）**：在主搜索框实时聚合返回结果项并回车执行。
  - **自定义视图模式（Custom View）**：进入插件后在主窗口渲染独立面板。
  - **插件平台声明**：插件可在 `manifest.json` 中通过可选字段 `"platforms": ["windows", "macos", "linux"]` 自主声明支持的平台（缺省表示全平台），宿主自动拦截不兼容安装并在设置页标记置灰，同时 SDK 提供 `platform.getInfo()` 运行时查询接口。
  - **沙箱与权限校验**：外部插件以标准化 Web 包（`manifest.json` + HTML/JS/CSS）形式通过 `xplugin://` 自定义协议加载至沙箱 `iframe` / Web Worker，调用 `@xstarter/plugin-sdk` 经前端与 Rust 双重权限校验。
- **5 大内置插件 + 设置与插件管理中心**：
  1. `builtin.application`：扫描开始菜单 `.lnk`、UWP 商店应用、自定义额外目录与手动脚本入口；真实图标缓存 + 英文模糊与中文拼音/首字母搜索 + Frecency 频次排序。
  2. `builtin.calculator`：安全 AST 数学表达式求值、科学函数、进制与单位换算，回车复制结果。
  3. `builtin.clipboard`：后台监听文本与图片剪贴板历史，SQLite 本地持久化，支持搜索、筛选、置顶、删除与一键写回剪贴板。
  4. `builtin.system-commands`：锁屏、睡眠、重启、关机、清空回收站（危险命令默认二次确认）。
  5. `builtin.web-search`：短前缀（`g`/`b`/`gh`/`bd`/`tr`）网页搜索，支持自定义搜索引擎模板。

## 快速开始

```bash
# 1. 安装依赖
pnpm install

# 2. 启动桌面开发模式（自动编译 Rust 后端与前端热更新）
pnpm dev

# 3. 打包示例外部插件 (examples/json-formatter/dist/json-formatter.xplugin)
pnpm build:example

# 4. 运行类型检查、前端构建与全部单元测试
pnpm typecheck
pnpm build
pnpm test
```

## 外置插件与在线插件市场

- **内置插件**（应用启动、计算器、剪贴板、系统命令、网页搜索）随 `xstarter` 主程序一起打包发布。
- **官方外置插件**已迁移至独立仓库 [Tiane-ira/xstarter-plugin](https://github.com/Tiane-ira/xstarter-plugin) 开发与自动发版（如 `JSON 格式化`）。
- 在 `xstarter` 中打开 **设置 → 插件 → 插件商店** 即可一键在线安装与更新官方外置插件（内置 SHA-256 校验与 `minHostVersion` 兼容检查）；如需本地联调，可在 **设置 → 常规** 开启 **开发者模式** 并热挂载插件构建目录。
