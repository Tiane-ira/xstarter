export type PluginPermission =
  | 'clipboard.read'
  | 'clipboard.write'
  | 'storage'
  | 'shell.open'
  | 'network.read'
  | 'network.fetch';

export type PluginMode = 'inline' | 'view';

export type PluginPlatform = 'windows' | 'macos' | 'linux';

export interface HostPlatformInfo {
  os: PluginPlatform | string;
  arch: string;
}

export interface NetworkIpv4Address {
  address: string;
  netmask: string | null;
  prefixLength: number | null;
}

export interface NetworkIpv6Address {
  address: string;
  netmask: string | null;
  prefixLength: number | null;
  isLinkLocal: boolean;
}

export interface NetworkInterfaceInfo {
  name: string;
  mac: string | null;
  isLoopback: boolean;
  isVirtual: boolean;
  ipv4: NetworkIpv4Address[];
  ipv6: NetworkIpv6Address[];
}

export interface HostNetworkInfo {
  hostname: string;
  primaryIpv4: string | null;
  primaryIpv6: string | null;
  interfaces: NetworkInterfaceInfo[];
}

export interface NetworkFetchOptions {
  method?: 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE' | 'HEAD';
  headers?: Record<string, string>;
  body?: string;
  timeoutMs?: number;
}

export interface NetworkFetchResponse {
  status: number;
  statusText: string;
  ok: boolean;
  url: string;
  headers: Record<string, string>;
  body: string;
}

export interface PluginEntry {
  view?: string | null;
  worker?: string | null;
}

export interface PluginTrigger {
  id: string;
  label: string;
  keywords: string[];
  regex?: string | null;
  mode: PluginMode;
}

export interface PluginSettingSchema {
  key: string;
  type: 'string' | 'number' | 'boolean' | 'select' | 'string-list';
  label: string;
  description?: string | null;
  default?: unknown;
  options?: unknown[] | null;
}

export interface PluginManifest {
  id: string;
  name: string;
  version: string;
  apiVersion: string;
  /** Optional minimum xstarter host version (SemVer) required by this plugin. */
  minHostVersion?: string | null;
  description: string;
  author: string;
  icon?: string | null;
  /** Optional marketplace categories (e.g. "developer", "productivity"). */
  categories?: string[];
  /** Optional search tags for marketplace discovery. */
  tags?: string[];
  /** Optional plugin documentation or repository homepage URL. */
  homepage?: string | null;
  /** Supported host OSes. Omitted or empty means all platforms are supported. */
  platforms?: PluginPlatform[];
  modes: PluginMode[];
  entry?: PluginEntry | null;
  triggers: PluginTrigger[];
  permissions: PluginPermission[] | string[];
  settingsSchema: PluginSettingSchema[];
}

export interface PluginRegistryEntry {
  id: string;
  slug: string;
  name: string;
  description: string;
  author: string;
  version: string;
  apiVersion: string;
  minHostVersion?: string | null;
  platforms?: PluginPlatform[];
  modes: PluginMode[];
  permissions: PluginPermission[] | string[];
  categories?: string[];
  tags?: string[];
  homepage?: string | null;
  iconUrl?: string | null;
  downloadUrl: string;
  sha256: string;
  size: number;
  publishedAt: string;
  changelog?: string;
}

export interface PluginRegistryIndex {
  schemaVersion: 1;
  generatedAt: string;
  repository: string;
  plugins: PluginRegistryEntry[];
}

export interface InlineResultItem {
  id: string;
  title: string;
  subtitle?: string;
  icon?: string;
  badge?: string;
  score?: number;
  copyText?: string;
  actionPayload?: unknown;
  enterView?: boolean;
}

export interface TriggerInputPayload {
  query: string;
  triggerId?: string;
}

export interface BridgeRequestMessage {
  channel: 'xstarter:bridge:req';
  id: string;
  method: string;
  params: Record<string, unknown>;
}

export interface BridgeResponseMessage {
  channel: 'xstarter:bridge:res';
  id: string;
  ok: boolean;
  result?: unknown;
  error?: string;
}

export interface HostEventMessage {
  channel: 'xstarter:host:event';
  event: 'trigger-input' | 'theme-change' | 'language-change' | 'query-change';
  payload: unknown;
}

export interface PluginReadyMessage {
  channel: 'xstarter:plugin:ready';
}

export interface PluginEscapeMessage {
  channel: 'xstarter:plugin:escape';
}

export interface XStarterSDK {
  clipboard: {
    readText(): Promise<string>;
    writeText(text: string): Promise<void>;
  };
  storage: {
    get<T = unknown>(key: string): Promise<T | null>;
    set<T = unknown>(key: string, value: T): Promise<void>;
    remove(key: string): Promise<void>;
  };
  shell: {
    openUrl(url: string): Promise<void>;
  };
  ui: {
    hideWindow(): Promise<void>;
  };
  plugin: {
    getConfig<T = Record<string, unknown>>(): Promise<T>;
  };
  platform: {
    getInfo(): Promise<HostPlatformInfo>;
  };
  network: {
    getInfo(): Promise<HostNetworkInfo>;
    fetch(url: string, options?: NetworkFetchOptions): Promise<NetworkFetchResponse>;
  };
  onTriggerInput(cb: (payload: TriggerInputPayload) => void): () => void;
  onQueryChange(cb: (query: string) => void): () => void;
  onThemeChange(cb: (theme: 'light' | 'dark') => void): () => void;
  onLanguageChange(cb: (lang: 'zh-CN' | 'en-US') => void): () => void;
  destroy(): void;
}
