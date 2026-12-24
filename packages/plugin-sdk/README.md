# @xstarter/plugin-sdk

TypeScript SDK, manifest & registry types, and `postMessage` sandbox bridge client for [xstarter](https://github.com/Tiane-ira/xstarter) plugins.

## 打包为 Lib 包（无需发布 npm）

```bash
# 在 xstarter 根目录构建并打包 .tgz 库文件至 dist-sdk/
pnpm pack:sdk
```

打包产物为标准的 `.tgz` 库包（包含编译后的 ESM JS 与 `.d.ts` 类型声明），可直接复制到 `xstarter-plugin/libs/xstarter-plugin-sdk.tgz`（或在 `xstarter-plugin` 中执行 `pnpm sync:sdk` 自动同步）。

## Quick Usage

```ts
import { createPluginClient } from '@xstarter/plugin-sdk';

const sdk = createPluginClient();

sdk.onThemeChange((theme) => {
  document.documentElement.style.colorScheme = theme;
});

sdk.onTriggerInput(({ query }) => {
  console.log('Triggered with:', query);
});

const text = await sdk.clipboard.readText();
```
