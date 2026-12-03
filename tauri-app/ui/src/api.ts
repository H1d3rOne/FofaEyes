import { invoke } from '@tauri-apps/api/core';

export type RawItem = Record<string, unknown>;

export interface PageInfo {
  page: number | null;
  size: number | null;
  total: number | null;
}

export interface SearchResult {
  total: number | null;
  pageInfo: PageInfo;
  consumedFpoint: number | null;
  items: RawItem[];
  raw: unknown;
}

export interface BatchSearchResult {
  pages: SearchResult[];
  total: number | null;
}

export interface McpStatus {
  enabled: boolean;
  port: number;
  url: string;
}

export interface ProfileOption {
  id: string;
  label: string;
}

export interface ProfileInfo {
  id: string;
  label: string;
  configured: boolean;
  /** 档位来源：account / global / default */
  scope: 'account' | 'global' | 'default';
  /** 当前账号独立设置的档位 ID（空表示未设置） */
  accountProfile: string;
  /** 全局兜底档位 ID（空表示未设置） */
  globalProfile: string;
  /** 当前账号名称 */
  accountName: string;
  options: ProfileOption[];
}

export interface QuotaInfo {
  webQueryUsed: number | null;
  webQueryLimit: number | null;
  webDataUsed: number | null;
  webDataLimit: number | null;
  apiQueryUsed: number | null;
  apiQueryLimit: number | null;
  apiDataUsed: number | null;
  apiDataLimit: number | null;
  queryUsed: number | null;
  queryLimit: number | null;
  dataUsed: number | null;
  dataLimit: number | null;
}

export interface ConfigInfo {
  tokenMasked: string;
  cookieMasked: string;
  tokenUser: string | null;
  path: string;
  hasToken: boolean;
  hasCookie: boolean;
  activeId: string;
  activeName: string;
}

export interface AccountInfo {
  id: string;
  name: string;
  tokenMasked: string;
  cookieMasked: string;
  tokenUser: string | null;
  hasToken: boolean;
  hasCookie: boolean;
  active: boolean;
  /** 账号独立设置的指纹档位 ID（空表示继承全局兜底档） */
  profile: string;
  /** 该账号实际生效的档位名称 */
  profileLabel: string;
  /** 是否处于冷却期 */
  cooling: boolean;
  /** 冷却剩余秒数（0 表示不在冷却） */
  cooldownRemaining: number;
  /** 上次检测时额度是否用完（跨月自动重置） */
  quotaExhausted: boolean;
  /** 是否为默认账号（路由优先使用） */
  isDefault: boolean;
  /** 是否可用：有 token 且不在冷却且额度未用完 */
  available: boolean;
}

/** 路由配置 */
export interface RoutingInfo {
  enabled: boolean;
  cooldownSeconds: number;
}

/** 路由/分流模式（互斥） */
export interface ModeInfo {
  routing: boolean;
  split: boolean;
}

export interface SearchArgs {
  query: string;
  page: number;
  size: number;
  filterType: string | null;
  filterStartTime: string | null;
  filterEndTime: string | null;
}

export interface BatchSearchArgs {
  query: string;
  pages: number;
  size: number;
  filterType: string | null;
  filterStartTime: string | null;
  filterEndTime: string | null;
}

export const api = {
  search: (args: SearchArgs) => invoke<SearchResult>('search', { ...args }),
  searchBatch: (args: BatchSearchArgs) => invoke<BatchSearchResult>('search_batch', { ...args }),
  saveTextFile: (path: string, content: string) =>
    invoke<void>('save_text_file', { path, content }),
  getConfig: () => invoke<ConfigInfo>('get_config'),
  saveConfig: (token: string | null, cookie: string | null) =>
    invoke<ConfigInfo>('save_config', { token, cookie }),
  clearConfig: () => invoke<ConfigInfo>('clear_config'),
  listAccounts: () => invoke<AccountInfo[]>('list_accounts'),
  addAccount: (name: string, token: string | null, cookie: string | null, profile: string) =>
    invoke<AccountInfo[]>('add_account', { name, token, cookie, profile }),
  updateAccount: (
    id: string,
    name: string,
    token: string | null,
    cookie: string | null,
    profile: string,
  ) => invoke<AccountInfo[]>('update_account', { id, name, token, cookie, profile }),
  deleteAccount: (id: string) => invoke<AccountInfo[]>('delete_account', { id }),
  setActiveAccount: (id: string) => invoke<AccountInfo[]>('set_active_account', { id }),
  setDefaultAccount: (id: string) => invoke<AccountInfo[]>('set_default_account', { id }),
  clearDefaultAccount: () => invoke<AccountInfo[]>('clear_default_account'),
  refreshAccountStatus: () => invoke<AccountInfo[]>('refresh_account_status'),
  getMode: () => invoke<ModeInfo>('get_mode'),
  setModeRouting: (enabled: boolean) => invoke<ModeInfo>('set_mode_routing', { enabled }),
  setModeSplit: (enabled: boolean) => invoke<ModeInfo>('set_mode_split', { enabled }),
  getRouting: () => invoke<RoutingInfo>('get_routing'),
  setCooldown: (seconds: number) => invoke<RoutingInfo>('set_cooldown', { cooldownSeconds: seconds }),
  setRouting: (enabled: boolean, cooldownSeconds: number | null) =>
    invoke<RoutingInfo>('set_routing', { enabled, cooldownSeconds }),
  clearCooldown: (id: string | null) => invoke<AccountInfo[]>('clear_cooldown', { id }),
  getQuota: () => invoke<QuotaInfo>('get_quota'),
  getProxy: () => invoke<string>('get_proxy'),
  setProxy: (proxy: string) => invoke<string>('set_proxy', { proxy }),
  getProfile: () => invoke<ProfileInfo>('get_profile'),
  setProfile: (id: string) => invoke<ProfileInfo>('set_profile', { id }),
  setAccountProfile: (id: string, profile: string) =>
    invoke<AccountInfo[]>('set_account_profile', { id, profile }),
  probeFingerprint: () => invoke<string>('probe_fingerprint'),
  getMcpStatus: () => invoke<McpStatus>('mcp_status'),
  startMcp: (port: number) => invoke<McpStatus>('mcp_start', { port }),
  stopMcp: () => invoke<McpStatus>('mcp_stop'),
  verifySignature: () => invoke<string>('verify_signature'),
};

export function errorMessage(err: unknown): string {
  if (typeof err === 'string') return err;
  if (err instanceof Error) return err.message;
  return String(err);
}
