import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { save } from '@tauri-apps/plugin-dialog';
import {
  api,
  errorMessage,
  type AccountInfo,
  type ConfigInfo,
  type McpStatus,
  type ProfileInfo,
  type QuotaInfo,
  type RawItem,
  type ModeInfo,
  type SearchResult,
} from './api';

const FILTERS = [
  { value: '', label: '全部时间' },
  { value: 'last_year', label: '近一年' },
  { value: 'half_year', label: '近半年' },
  { value: 'last_month', label: '近一月' },
  { value: 'last_week', label: '近一周' },
  { value: 'custom', label: '自定义范围' },
];

const SIZES = [10, 20, 30, 40, 50];

function RouteIcon() {
  return (
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M4 7h12" />
      <path d="m13 4 3 3-3 3" />
      <path d="M20 17H8" />
      <path d="m11 14-3 3 3 3" />
    </svg>
  );
}

function SplitIcon() {
  return (
    <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M4 12h5" />
      <path d="m9 12 7-7" />
      <path d="m9 12 7 7" />
      <path d="M16 5h4v4" />
      <path d="M16 19h4v-4" />
    </svg>
  );
}

function RefreshIcon() {
  return (
    <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M20 11a8 8 0 0 0-14-5L3 9" />
      <path d="M3 4v5h5" />
      <path d="M4 13a8 8 0 0 0 14 5l3-3" />
      <path d="M21 20v-5h-5" />
    </svg>
  );
}

function PlusIcon() {
  return (
    <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" aria-hidden="true">
      <path d="M12 5v14M5 12h14" />
    </svg>
  );
}

function StarIcon() {
  return (
    <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-3-5.6 3 1.1-6.2L3 9.6l6.2-.9L12 3Z" />
    </svg>
  );
}

function EditIcon() {
  return (
    <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M12 20h9" />
      <path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L8 18l-4 1 1-4Z" />
    </svg>
  );
}

function TrashIcon() {
  return (
    <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M3 6h18" />
      <path d="M8 6V4h8v2" />
      <path d="M19 6l-1 14H6L5 6" />
      <path d="M10 11v5M14 11v5" />
    </svg>
  );
}

function ShieldIcon() {
  return (
    <svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M12 3 4 6v6c0 5 3.5 8 8 9 4.5-1 8-4 8-9V6l-8-3Z" />
      <path d="m9 12 2 2 4-4" />
    </svg>
  );
}

function getAccountStatus(account: AccountInfo) {
  if (account.available) return { label: '可用', tone: 'ok' };
  if (account.quotaExhausted) return { label: '额度用完', tone: 'danger' };
  if (account.cooling) return { label: '冷却中', tone: 'warning' };
  return { label: '无凭证', tone: 'muted' };
}

function field(item: RawItem, key: string): string {
  const value = item[key];
  if (value === null || value === undefined) return '';
  return String(value);
}

function quota(value: number | null | undefined): string {
  if (value === null || value === undefined) return '-';
  if (value < 0) return '不限';
  return String(value);
}

type PageToken = number | '...';

function pageTokens(current: number, total: number): PageToken[] {
  if (total <= 0) return [];
  if (total <= 7) return Array.from({ length: total }, (_, i) => i + 1);
  const candidates = new Set<number>([1, total, current - 1, current, current + 1]);
  if (current <= 3) [2, 3, 4].forEach((p) => candidates.add(p));
  if (current >= total - 2) [total - 3, total - 2, total - 1].forEach((p) => candidates.add(p));
  const sorted = [...candidates].filter((p) => p >= 1 && p <= total).sort((a, b) => a - b);
  const tokens: PageToken[] = [];
  let previous = 0;
  for (const p of sorted) {
    if (previous > 0 && p - previous > 1) tokens.push('...');
    tokens.push(p);
    previous = p;
  }
  return tokens;
}

function csvCell(value: string): string {
  return `"${value.replace(/"/g, '""')}"`;
}

function serializeResults(results: SearchResult[], format: 'txt' | 'csv'): string {
  const headers = ['#', 'Host', 'IP:端口', '协议', '标题', '地区'];
  const seen = new Set<string>();
  const rows: string[][] = [];
  let index = 0;
  for (const page of results) {
    for (const item of page.items) {
      const host = field(item, 'host');
      const ip = field(item, 'ip');
      const port = field(item, 'port');
      const key = `${host}|${ip}|${port}`;
      if (seen.has(key)) continue;
      seen.add(key);
      index += 1;
      const ipPort = port ? `${ip}:${port}` : ip;
      const region = [field(item, 'country'), field(item, 'city')].filter(Boolean).join(' / ');
      rows.push([
        String(index),
        host,
        ipPort,
        field(item, 'protocol'),
        field(item, 'title'),
        region,
      ]);
    }
  }
  if (format === 'csv') {
    return [headers, ...rows].map((row) => row.map(csvCell).join(',')).join('\n');
  }
  return [headers.join('\t'), ...rows.map((row) => row.join('\t'))].join('\n');
}

export default function App() {
  const [query, setQuery] = useState('');
  const [filterType, setFilterType] = useState('');
  const [startDate, setStartDate] = useState('');
  const [endDate, setEndDate] = useState('');
  const [pageCount, setPageCount] = useState(1);
  const [size, setSize] = useState(10);
  const [page, setPage] = useState(1);
  const [result, setResult] = useState<SearchResult | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [config, setConfig] = useState<ConfigInfo | null>(null);
  const [accounts, setAccounts] = useState<AccountInfo[]>([]);
  const [usage, setUsage] = useState<QuotaInfo | null>(null);
  const [consumed, setConsumed] = useState<number | null>(null);
  const [mcp, setMcp] = useState<McpStatus | null>(null);
  const [mcpPort, setMcpPort] = useState('3333');
  const [proxy, setProxy] = useState('');
  const [proxyInput, setProxyInput] = useState('');
  const [profile, setProfile] = useState<ProfileInfo | null>(null);
  const [profileChoice, setProfileChoice] = useState('');
  const [mode, setMode] = useState<ModeInfo | null>(null);
  const [cooldownInput, setCooldownInput] = useState('60');
  const [profileProbe, setProfileProbe] = useState('');
  const [probing, setProbing] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState<'account' | 'mcp' | 'proxy' | 'fingerprint'>(
    'account',
  );
  const [editingId, setEditingId] = useState<string | null>(null);
  const [formOpen, setFormOpen] = useState(false);
  const [routingDetailOpen, setRoutingDetailOpen] = useState(false);
  const [refreshingStatus, setRefreshingStatus] = useState(false);
  const [accountName, setAccountName] = useState('');
  const [tokenInput, setTokenInput] = useState('');
  const [cookieInput, setCookieInput] = useState('');
  const [accountProfile, setAccountProfile] = useState('');
  const [jumpPage, setJumpPage] = useState('');
  const resultCache = useRef<Map<string, SearchResult>>(new Map());

  const refreshConfig = useCallback(async () => {
    try {
      const [info, list] = await Promise.all([api.getConfig(), api.listAccounts()]);
      setConfig(info);
      setAccounts(list);
    } catch (e) {
      setError(errorMessage(e));
    }
  }, []);

  const refreshUsage = useCallback(async () => {
    try {
      setUsage(await api.getQuota());
    } catch {
      // 额度刷新失败不影响查询结果
    }
  }, []);

  const refreshMcp = useCallback(async () => {
    try {
      setMcp(await api.getMcpStatus());
    } catch {
      // MCP 状态读取失败不影响主界面
    }
  }, []);

  const refreshProxy = useCallback(async () => {
    try {
      const value = await api.getProxy();
      setProxy(value);
      setProxyInput(value);
    } catch {
      // 代理设置读取失败不影响主界面
    }
  }, []);

  const refreshProfile = useCallback(async () => {
    try {
      const info = await api.getProfile();
      setProfile(info);
      // 下拉框反映账号是否独立设置；继承全局/默认时显示空值
      setProfileChoice(info.accountProfile);
    } catch {
      // 指纹设置读取失败不影响主界面
    }
  }, []);

  const refreshRouting = useCallback(async () => {
    try {
      const [info, modeInfo] = await Promise.all([api.getRouting(), api.getMode()]);
      setMode(modeInfo);
      setCooldownInput(String(info.cooldownSeconds));
    } catch {
      // 路由配置读取失败不影响主界面
    }
  }, []);

  useEffect(() => {
    void refreshConfig();
    void refreshUsage();
    void refreshMcp();
    void refreshProxy();
    void refreshProfile();
    void refreshRouting();
  }, [refreshConfig, refreshUsage, refreshMcp, refreshProxy, refreshProfile, refreshRouting]);

  const buildQuery = useCallback(() => {
    const base = query.trim();
    if (!base) throw new Error('查询语法不能为空');
    if (filterType === 'custom' && !startDate && !endDate) {
      throw new Error('请选择开始或结束日期');
    }
    if (filterType === 'custom' && startDate && endDate && startDate > endDate) {
      throw new Error('开始日期不能晚于结束日期');
    }
    return base;
  }, [query, filterType, startDate, endDate]);

  const filterParams = useCallback(
    () => ({
      filterType: filterType === 'custom' ? null : filterType || null,
      filterStartTime: filterType === 'custom' ? startDate || null : null,
      filterEndTime: filterType === 'custom' ? endDate || null : null,
    }),
    [filterType, startDate, endDate],
  );

  const makeKey = useCallback(
    (finalQuery: string, targetPage: number) =>
      JSON.stringify([
        config?.activeId ?? '',
        finalQuery,
        filterType === 'custom' ? 'custom' : filterType || '',
        filterType === 'custom' ? startDate : '',
        filterType === 'custom' ? endDate : '',
        size,
        targetPage,
      ]),
    [config?.activeId, filterType, startDate, endDate, size],
  );

  const fetchBatch = useCallback(async (): Promise<SearchResult[] | null> => {
    let finalQuery: string;
    try {
      finalQuery = buildQuery();
    } catch (e) {
      setError(errorMessage(e));
      return null;
    }
    setLoading(true);
    setError('');
    setNotice('');
    try {
      const batch = await api.searchBatch({
        query: finalQuery,
        pages: pageCount,
        size,
        ...filterParams(),
      });
      batch.pages.forEach((pageResult, index) => {
        resultCache.current.set(makeKey(finalQuery, index + 1), pageResult);
      });
      const totalConsumed = batch.pages.reduce(
        (sum, p) => sum + (p.consumedFpoint ?? 0),
        0,
      );
      setConsumed(totalConsumed > 0 ? totalConsumed : null);
      setResult(batch.pages[0] ?? null);
      setPage(1);
      void refreshUsage();
      if (batch.pages.every((p) => p.items.length === 0)) {
        setNotice('查询结果为空');
      }
      return batch.pages;
    } catch (e) {
      setError(errorMessage(e));
      return null;
    } finally {
      setLoading(false);
    }
  }, [buildQuery, pageCount, size, filterParams, makeKey, refreshUsage]);

  const goToPage = useCallback(
    async (targetPage: number) => {
      let finalQuery: string;
      try {
        finalQuery = buildQuery();
      } catch (e) {
        setError(errorMessage(e));
        return;
      }
      const key = makeKey(finalQuery, targetPage);
      const cached = resultCache.current.get(key);
      if (cached) {
        setResult(cached);
        setPage(targetPage);
        setConsumed(null);
        setError('');
        return;
      }
      setLoading(true);
      setError('');
      try {
        const data = await api.search({
          query: finalQuery,
          page: targetPage,
          size,
          ...filterParams(),
        });
        resultCache.current.set(key, data);
        setResult(data);
        setPage(targetPage);
        setConsumed(data.consumedFpoint);
        void refreshUsage();
      } catch (e) {
        setError(errorMessage(e));
      } finally {
        setLoading(false);
      }
    },
    [buildQuery, makeKey, size, filterParams, refreshUsage],
  );

  const saveResults = useCallback(async (results: SearchResult[], defaultName: string) => {
    if (results.length === 0 || results.every((r) => r.items.length === 0)) {
      setError('没有可导出的结果');
      return;
    }
    try {
      const path = await save({
        defaultPath: defaultName,
        filters: [
          { name: '文本文件', extensions: ['txt'] },
          { name: 'CSV 文件', extensions: ['csv'] },
        ],
      });
      if (!path) return;
      const format = path.toLowerCase().endsWith('.csv') ? 'csv' : 'txt';
      await api.saveTextFile(path, serializeResults(results, format));
      setNotice(`已保存 ${results.length} 页结果到 ${path}`);
    } catch (e) {
      setError(errorMessage(e));
    }
  }, []);

  const downloadQuery = useCallback(async () => {
    const pages = await fetchBatch();
    if (pages) await saveResults(pages, `fofa_results_${Date.now()}.txt`);
  }, [fetchBatch, saveResults]);

  const downloadCache = useCallback(async () => {
    await saveResults(Array.from(resultCache.current.values()), `fofa_cache_${Date.now()}.txt`);
  }, [saveResults]);

  const total = result?.pageInfo.total ?? result?.total ?? 0;
  const apiSize = result?.pageInfo.size;
  const effectiveSize = apiSize && apiSize > 0 ? apiSize : size;
  const totalPages = useMemo(
    () => (total > 0 && effectiveSize > 0 ? Math.ceil(total / effectiveSize) : 0),
    [total, effectiveSize],
  );
  const visiblePages = useMemo(() => pageTokens(page, totalPages), [page, totalPages]);

  const switchAccount = async (id: string) => {
    setError('');
    try {
      await api.setActiveAccount(id);
      resultCache.current.clear();
      await refreshConfig();
      void refreshUsage();
      void refreshProfile();
      setNotice('已切换账号，凭证与浏览器指纹均已切换到该账号');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const setDefault = async (id: string) => {
    setError('');
    try {
      await api.setDefaultAccount(id);
      await refreshConfig();
      setNotice('已设为默认账号，路由查询将优先使用');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const clearDefault = async () => {
    setError('');
    try {
      await api.clearDefaultAccount();
      await refreshConfig();
      setNotice('已清除默认账号，路由将按当前账号优先');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const refreshStatus = async () => {
    if (refreshingStatus) return;
    setError('');
    setNotice('正在检测各账号额度状态…');
    setRefreshingStatus(true);
    try {
      await api.refreshAccountStatus();
      await refreshConfig();
      setNotice('账号状态已刷新');
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setRefreshingStatus(false);
    }
  };

  const saveAccount = async () => {
    setError('');
    setNotice('');
    try {
      const list = editingId
        ? await api.updateAccount(editingId, accountName, tokenInput || null, cookieInput || null, accountProfile)
        : await api.addAccount(accountName, tokenInput || null, cookieInput || null, accountProfile);
      setAccounts(list);
      await refreshConfig();
      // 若改的是当前账号，刷新指纹页签显示
      void refreshProfile();
      setEditingId(null);
      setFormOpen(false);
      setAccountName('');
      setTokenInput('');
      setCookieInput('');
      setAccountProfile('');
      setNotice(editingId ? '账号已更新' : '账号已添加并启用');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const deleteAccount = async (id: string) => {
    if (!window.confirm('确定删除这个账号及其凭证？')) return;
    setError('');
    try {
      const list = await api.deleteAccount(id);
      setAccounts(list);
      await refreshConfig();
      if (editingId === id) {
        setEditingId(null);
        setAccountName('');
        setTokenInput('');
        setCookieInput('');
        setAccountProfile('');
      }
      void refreshProfile();
      setNotice('账号已删除');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const startNewAccount = () => {
    setEditingId(null);
    setAccountName('');
    setTokenInput('');
    setCookieInput('');
    setAccountProfile('');
    setFormOpen(true);
  };

  const editAccount = (account: AccountInfo) => {
    setEditingId(account.id);
    setAccountName(account.name);
    setTokenInput('');
    setCookieInput('');
    setAccountProfile(account.profile);
    setFormOpen(true);
  };

  const cancelForm = () => {
    setFormOpen(false);
    setEditingId(null);
  };

  const clearCurrentCredentials = async () => {
    if (!window.confirm('确定清空当前账号的 token 和 Cookie？')) return;
    setError('');
    try {
      await api.clearConfig();
      await refreshConfig();
      setNotice('当前账号凭证已清空');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const saveRouting = async (enabled: boolean) => {
    setError('');
    setNotice('');
    try {
      const modeInfo = await api.setModeRouting(enabled);
      setMode(modeInfo);
      await refreshRouting();
      setNotice(enabled
        ? '账号路由已开启：查询失败或风控时自动冷却并切换账号（分流已自动关闭）'
        : '账号路由已关闭');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const saveSplit = async (enabled: boolean) => {
    setError('');
    setNotice('');
    try {
      const modeInfo = await api.setModeSplit(enabled);
      setMode(modeInfo);
      await refreshRouting();
      setNotice(enabled
        ? '分流已开启：批量查询时按页数均匀分给各账号，结果汇总展示（路由已自动关闭）'
        : '分流已关闭');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const saveCooldown = async () => {
    setError('');
    try {
      const seconds = Number.parseInt(cooldownInput, 10);
      if (!Number.isFinite(seconds) || seconds <= 0) {
        setError('冷却时长需为正整数秒');
        return;
      }
      const info = await api.setCooldown(seconds);
      setCooldownInput(String(info.cooldownSeconds));
      setNotice(`冷却时长已设为 ${info.cooldownSeconds} 秒`);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const resetCooldown = async (id: string | null) => {
    setError('');
    try {
      await api.clearCooldown(id);
      await refreshConfig();
      setNotice(id ? '已解除该账号冷却' : '已解除所有账号冷却');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const checkSignature = async () => {
    setError('');
    setNotice('');
    try {
      setNotice(await api.verifySignature());
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const startMcp = async () => {
    setError('');
    setNotice('');
    try {
      const port = Number(mcpPort);
      if (!Number.isInteger(port) || port < 1024 || port > 65535) {
        setError('端口需在 1024 到 65535 之间');
        return;
      }
      setMcp(await api.startMcp(port));
      setNotice('MCP 服务已开启');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const stopMcp = async () => {
    setError('');
    setNotice('');
    try {
      setMcp(await api.stopMcp());
      setNotice('MCP 服务已关闭');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const saveProxy = async () => {
    setError('');
    setNotice('');
    try {
      const value = await api.setProxy(proxyInput.trim());
      setProxy(value);
      setProxyInput(value);
      setNotice(value ? '代理已保存' : '代理已关闭');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const clearProxy = async () => {
    setError('');
    setNotice('');
    try {
      const value = await api.setProxy('');
      setProxy(value);
      setProxyInput(value);
      setNotice('代理已清空');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const testProxy = async () => {
    setError('');
    setNotice('');
    try {
      await api.getQuota();
      setNotice('代理可用：已通过当前代理读取额度');
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const saveProfile = async () => {
    setError('');
    setNotice('');
    try {
      const info = await api.setProfile(profileChoice);
      setProfile(info);
      setProfileChoice(info.accountProfile);
      await refreshConfig();
      setNotice(`${info.accountName} 的指纹已设为 ${info.label}，下一次请求立即生效`);
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const probeProfile = async () => {
    setError('');
    setNotice('');
    setProbing(true);
    setProfileProbe('');
    try {
      setProfileProbe(await api.probeFingerprint());
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setProbing(false);
    }
  };

  const toggleMcp = () => {
    if (mcp?.enabled) {
      void stopMcp();
    } else {
      void startMcp();
    }
  };

  const jumpToPage = () => {
    const target = Number(jumpPage);
    if (!Number.isInteger(target) || target < 1 || (totalPages > 0 && target > totalPages)) {
      setError(`页码需在 1 到 ${totalPages || 1} 之间`);
      return;
    }
    void goToPage(target);
  };

  const mcpEndpoint = mcp?.url ?? `http://127.0.0.1:${mcpPort || '3333'}/mcp`;
  const mcpConfigText = JSON.stringify(
    { mcpServers: { fofaeyes: { url: mcpEndpoint } } },
    null,
    2,
  );
  const mcpRequestText = JSON.stringify(
    {
      jsonrpc: '2.0',
      id: 1,
      method: 'tools/call',
      params: {
        name: 'fofa_search',
        arguments: { query: 'app="nginx"', pages: 1, size: 10 },
      },
    },
    null,
    2,
  );
  const mcpCurlText = `curl -X POST ${mcpEndpoint} -H "Content-Type: application/json" -d '${mcpRequestText}'`;
  const availableAccountCount = accounts.filter((account) => account.available).length;
  const defaultAccount = accounts.find((account) => account.isDefault);

  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">
          <span className="brand-mark" />
          FofaEyes
          <span className="brand-sub">桌面版</span>
        </div>
        <div className="topbar-actions">
          <span className={config?.hasToken ? 'status-dot ok' : 'status-dot warn'} />
          <select
            aria-label="切换账号"
            className="account-switch"
            value={config?.activeId ?? ''}
            onChange={(e) => void switchAccount(e.target.value)}
          >
            {accounts.length === 0 && <option value="">未配置账号</option>}
            {accounts.map((account) => (
              <option key={account.id} value={account.id}>
                {account.name}
                {account.tokenUser ? ` (${account.tokenUser})` : ''}
              </option>
            ))}
          </select>
          <label className="mcp-toggle" title={mcp?.enabled ? '关闭 MCP 服务' : '开启 MCP 服务'}>
            <span>MCP</span>
            <input type="checkbox" checked={!!mcp?.enabled} onChange={toggleMcp} />
            <span className="toggle-track"><span className="toggle-thumb" /></span>
          </label>
          <button
            type="button"
            className="gear-btn"
            aria-label="设置"
            title="设置"
            onClick={() => setSettingsOpen(true)}
          >
            <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
              <circle cx="12" cy="12" r="3" />
              <path d="M19.4 15a1.7 1.7 0 0 0 .34 1.87l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06A1.7 1.7 0 0 0 15 19.4a1.7 1.7 0 0 0-1 1.56V21a2 2 0 1 1-4 0v-.09A1.7 1.7 0 0 0 9 19.4a1.7 1.7 0 0 0-1.87.34l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06A1.7 1.7 0 0 0 4.6 15a1.7 1.7 0 0 0-1.56-1H3a2 2 0 1 1 0-4h.09A1.7 1.7 0 0 0 4.6 9a1.7 1.7 0 0 0-.34-1.87l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06A1.7 1.7 0 0 0 9 4.6a1.7 1.7 0 0 0 1-1.56V3a2 2 0 1 1 4 0v.09A1.7 1.7 0 0 0 15 4.6a1.7 1.7 0 0 0 1.87-.34l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06A1.7 1.7 0 0 0 19.4 9v.09a1.7 1.7 0 0 0 1.56 1H21a2 2 0 1 1 0 4h-.09a1.7 1.7 0 0 0-1.51 1z" />
            </svg>
          </button>
        </div>
      </header>

      <main>
        <section className="quota-bar">
          <span className="quota-user">本月额度</span>
          <span>网页查询 {quota(usage?.webQueryUsed)} / {quota(usage?.webQueryLimit)} 次</span>
          <span>网页数据 {quota(usage?.webDataUsed)} / {quota(usage?.webDataLimit)} 条</span>
          <span>API 查询 {quota(usage?.apiQueryUsed)} / {quota(usage?.apiQueryLimit)} 次</span>
          <span>API 数据 {quota(usage?.apiDataUsed)} / {quota(usage?.apiDataLimit)} 条</span>
          {consumed !== null && <span className="quota-consumed">本次消耗 {consumed} F点</span>}
        </section>

        <section className="card query-card">
          <div className="query-row">
            <input
              aria-label="FOFA 查询语法"
              value={query}
              placeholder='例如 app="nginx" && country="CN"'
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') void fetchBatch();
              }}
            />
            <button
              type="button"
              className="primary"
              disabled={loading || !query.trim()}
              onClick={() => void fetchBatch()}
            >
              {loading ? '查询中…' : '搜索'}
            </button>
            <button
              type="button"
              className="download-btn"
              disabled={loading || !query.trim()}
              onClick={() => void downloadQuery()}
            >
              下载
            </button>
          </div>
          <div className="filters">
            <label>
              时间过滤
              <select value={filterType} onChange={(e) => setFilterType(e.target.value)}>
                {FILTERS.map((f) => (
                  <option key={f.value} value={f.value}>
                    {f.label}
                  </option>
                ))}
              </select>
            </label>
            {filterType === 'custom' && (
              <span className="date-range">
                <input type="date" aria-label="开始日期" value={startDate} onChange={(e) => setStartDate(e.target.value)} />
                <span>至</span>
                <input type="date" aria-label="结束日期" value={endDate} onChange={(e) => setEndDate(e.target.value)} />
                <span className="hint">通过 filter_start_time / filter_end_time 参数传递</span>
              </span>
            )}
            <label className="number-filter">
              页数
              <input
                type="number"
                min={1}
                max={50}
                value={pageCount}
                onChange={(e) =>
                  setPageCount(Math.min(50, Math.max(1, Number(e.target.value) || 1)))
                }
              />
            </label>
            <label>
              每页条数
              <select value={size} onChange={(e) => setSize(Number(e.target.value))}>
                {SIZES.map((s) => (
                  <option key={s} value={s}>
                    {s}
                  </option>
                ))}
              </select>
            </label>
            <span className="hint">搜索会按页数与每页条数批量请求并缓存</span>
          </div>
        </section>

        {error && <div className="banner error">{error}</div>}
        {notice && <div className="banner">{notice}</div>}

        <section className="card result-card">
          <div className="result-head">
            <div className="summary">
              本页 <strong>{result?.items.length ?? 0}</strong> 条
              {total > 0 ? <> · 总计 <strong>{total}</strong> 条</> : null}
              <button type="button" className="export-cache" onClick={() => void downloadCache()}>
                导出缓存
              </button>
            </div>
            <div className="pager">
              <button type="button" disabled={loading || page <= 1} onClick={() => void goToPage(page - 1)}>
                上一页
              </button>
              <div className="page-numbers">
                {visiblePages.map((token, index) =>
                  token === '...' ? (
                    <span className="page-gap" key={`gap-${index}`}>
                      ...
                    </span>
                  ) : (
                    <button
                      key={token}
                      type="button"
                      className={token === page ? 'page-btn current' : 'page-btn'}
                      disabled={loading || token === page}
                      onClick={() => void goToPage(token)}
                    >
                      {token}
                    </button>
                  ),
                )}
              </div>
              <button
                type="button"
                disabled={loading || (totalPages > 0 && page >= totalPages)}
                onClick={() => void goToPage(page + 1)}
              >
                下一页
              </button>
              <span className="page-total">共 {totalPages} 页</span>
              <input
                aria-label="跳转页码"
                className="page-jump"
                type="number"
                min={1}
                value={jumpPage}
                placeholder="页码"
                onChange={(e) => setJumpPage(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') jumpToPage();
                }}
              />
              <button type="button" disabled={loading || !jumpPage} onClick={jumpToPage}>
                跳转
              </button>
            </div>
          </div>

          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th className="col-index">#</th>
                  <th>Host</th>
                  <th>IP:端口</th>
                  <th>协议</th>
                  <th>标题</th>
                  <th>地区</th>
                </tr>
              </thead>
              <tbody>
                {result?.items.map((item, i) => (
                  <tr key={`${field(item, 'host')}-${i}`}>
                    <td className="col-index">{(page - 1) * effectiveSize + i + 1}</td>
                    <td className="host">{field(item, 'host')}</td>
                    <td>
                      {field(item, 'ip')}
                      {field(item, 'port') ? `:${field(item, 'port')}` : ''}
                    </td>
                    <td>{field(item, 'protocol')}</td>
                    <td className="title-cell" title={field(item, 'title')}>
                      {field(item, 'title')}
                    </td>
                    <td>
                      {[field(item, 'country'), field(item, 'city')].filter(Boolean).join(' / ')}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            {!result && !loading && <div className="empty">输入查询语法开始搜索</div>}
            {loading && <div className="empty">正在查询…</div>}
          </div>
        </section>
      </main>

      <footer>
        <span>配置文件：{config?.path ?? '读取中…'}</span>
        <span>当前账号：{config?.activeName ?? '读取中…'}</span>
      </footer>

      {settingsOpen && (
        <div className="overlay" onClick={() => setSettingsOpen(false)}>
          <div
            className={`dialog wide ${settingsTab === 'account' ? 'account-settings-dialog' : ''}`}
            onClick={(e) => e.stopPropagation()}
          >
            <div className="dialog-head">
              <h2>设置</h2>
              <button type="button" className="icon-btn" onClick={() => setSettingsOpen(false)}>
                关闭
              </button>
            </div>
            <div className="settings-tabs">
              <button
                type="button"
                className={settingsTab === 'account' ? 'active' : ''}
                onClick={() => setSettingsTab('account')}
              >
                账号管理
              </button>
              <button
                type="button"
                className={settingsTab === 'mcp' ? 'active' : ''}
                onClick={() => setSettingsTab('mcp')}
              >
                MCP
              </button>
              <button
                type="button"
                className={settingsTab === 'proxy' ? 'active' : ''}
                onClick={() => setSettingsTab('proxy')}
              >
                网络代理
              </button>
              <button
                type="button"
                className={settingsTab === 'fingerprint' ? 'active' : ''}
                onClick={() => setSettingsTab('fingerprint')}
              >
                浏览器指纹
              </button>
            </div>

            <div className="settings-body">
              {settingsTab === 'account' ? (
                <div className="account-manage">
                  {/* 账号调度：顶部主操作区 */}
                  <section className="dispatch-section">
                    <div className="dispatch-head">
                      <div className="dispatch-heading">
                        <span className="dispatch-head-icon"><ShieldIcon /></span>
                        <div>
                          <strong>账号调度</strong>
                          <span>选择一种调度方式，自动使用账号池</span>
                        </div>
                      </div>
                      <span className={`dispatch-state ${mode?.routing || mode?.split ? 'active' : ''}`}>
                        <i />
                        {mode?.routing ? '自动路由中' : mode?.split ? '分流中' : '未启用'}
                      </span>
                    </div>

                    <div className="dispatch-modes">
                      <div className={`dispatch-mode ${mode?.routing ? 'on' : ''}`}>
                        <span className="dispatch-icon"><RouteIcon /></span>
                        <div className="dispatch-copy">
                          <strong>自动路由</strong>
                          <span>失败冷却，顺位切换下一个可用账号</span>
                        </div>
                        <label className="mcp-toggle dispatch-switch" title="切换自动路由">
                          <input
                            type="checkbox"
                            checked={mode?.routing ?? false}
                            onChange={(e) => void saveRouting(e.target.checked)}
                          />
                          <span className="toggle-track"><span className="toggle-thumb" /></span>
                        </label>
                      </div>
                      <div className={`dispatch-mode ${mode?.split ? 'on' : ''}`}>
                        <span className="dispatch-icon"><SplitIcon /></span>
                        <div className="dispatch-copy">
                          <strong>账号分流</strong>
                          <span>按页均匀分配，失败顺位，汇总结果</span>
                        </div>
                        <label className="mcp-toggle dispatch-switch" title="切换账号分流">
                          <input
                            type="checkbox"
                            checked={mode?.split ?? false}
                            onChange={(e) => void saveSplit(e.target.checked)}
                          />
                          <span className="toggle-track"><span className="toggle-thumb" /></span>
                        </label>
                      </div>
                    </div>

                    <div className="dispatch-foot">
                      <span>路由与分流互斥，只能开启其一</span>
                      <button
                        type="button"
                        className="routing-banner-more"
                        onClick={() => setRoutingDetailOpen((v) => !v)}
                      >
                        高级设置 <span className={routingDetailOpen ? 'chevron open' : 'chevron'}>⌄</span>
                      </button>
                    </div>
                    {routingDetailOpen && (
                      <div className="routing-banner-detail">
                        <label className="routing-detail-row">
                          <span>失败冷却时长（秒）</span>
                          <span className="routing-cooldown">
                            <input
                              type="number"
                              min="1"
                              value={cooldownInput}
                              onChange={(e) => setCooldownInput(e.target.value)}
                            />
                            <button type="button" onClick={() => void saveCooldown()}>保存</button>
                          </span>
                        </label>
                        <p className="dialog-note">
                          候选顺序：默认账号 → 当前账号 → 其余账号。冷却中、额度用完、无凭证的账号会被跳过。
                        </p>
                        <div className="routing-actions">
                          <button type="button" onClick={() => void resetCooldown(null)}>解除所有冷却</button>
                          <button type="button" onClick={() => void clearDefault()}>清除默认账号</button>
                        </div>
                      </div>
                    )}
                  </section>

                  {/* 账号池 */}
                  <section className="accounts-section">
                    <div className="accounts-head">
                      <div>
                        <div className="accounts-title">
                          <h3>账号池</h3>
                          <span className="count-pill">{accounts.length}</span>
                        </div>
                        <p>
                          {accounts.length > 0
                            ? `${availableAccountCount} 个账号当前可用${defaultAccount ? ` · 默认 ${defaultAccount.name}` : ''}`
                            : '添加账号后即可配置路由或分流'}
                        </p>
                      </div>
                      <div className="account-toolbar-actions">
                        <button
                          type="button"
                          className="subtle"
                          onClick={() => void refreshStatus()}
                          disabled={refreshingStatus}
                        >
                          <RefreshIcon />
                          {refreshingStatus ? '检测中…' : '刷新状态'}
                        </button>
                        <button type="button" className="primary" onClick={startNewAccount}>
                          <PlusIcon />
                          新建账号
                        </button>
                      </div>
                    </div>

                    {/* 新建/编辑表单：仅点击后显示 */}
                    {formOpen && (
                      <div className="account-form-panel">
                        <div className="form-panel-head">
                          <div className="form-panel-title">
                            <span className="form-panel-icon">{editingId ? <EditIcon /> : <PlusIcon />}</span>
                            <div>
                              <h3>{editingId ? '编辑账号' : '新建账号'}</h3>
                              <p>{editingId ? '修改账号信息，凭证留空表示保持原值' : '添加一个账号到账号池，保存后会自动启用'}</p>
                            </div>
                          </div>
                          <button type="button" className="icon-btn" onClick={cancelForm} title="关闭表单">✕</button>
                        </div>
                        <div className="form-grid">
                          <label className="field-label">
                            账号名称
                            <input
                              value={accountName}
                              placeholder="例如：工作账号"
                              onChange={(e) => setAccountName(e.target.value)}
                            />
                          </label>
                          <label className="field-label">
                            浏览器指纹
                            <select
                              value={accountProfile}
                              onChange={(e) => setAccountProfile(e.target.value)}
                            >
                              <option value="">继承全局档（{profile?.globalProfile ? profile.globalProfile : '默认'}）</option>
                              {(profile?.options ?? []).map((option) => (
                                <option key={option.id} value={option.id}>{option.label}</option>
                              ))}
                            </select>
                          </label>
                          <label className="field-label">
                            FOFA Token
                            <input
                              type="password"
                              value={tokenInput}
                              placeholder={editingId ? '留空保持原值' : '粘贴 JWT token'}
                              onChange={(e) => setTokenInput(e.target.value)}
                            />
                          </label>
                          <label className="field-label">
                            Cookie（可选）
                            <input
                              type="password"
                              value={cookieInput}
                              placeholder={editingId ? '留空保持原值' : '粘贴完整 Cookie'}
                              onChange={(e) => setCookieInput(e.target.value)}
                            />
                          </label>
                        </div>
                        <div className="form-panel-actions">
                          <button type="button" className="primary" onClick={() => void saveAccount()}>保存账号</button>
                          <button type="button" onClick={cancelForm}>取消</button>
                        </div>
                      </div>
                    )}

                    {accounts.length === 0 ? (
                      <div className="account-empty">
                        <span className="account-empty-icon"><PlusIcon /></span>
                        <strong>账号池还是空的</strong>
                        <span>点击右上角「新建账号」添加第一个账号</span>
                      </div>
                    ) : (
                      <div className="account-list">
                        {accounts.map((account) => {
                          const status = getAccountStatus(account);
                          return (
                            <div
                              key={account.id}
                              className={`account-item ${account.active ? 'active' : ''} ${account.isDefault ? 'default' : ''}`}
                            >
                              <div className={`account-avatar tone-${status.tone}`}>
                                {account.name.trim().charAt(0).toUpperCase() || '?'}
                              </div>
                              <div className="account-row-main">
                                <div className="account-name">
                                  <span className="account-title">{account.name}</span>
                                  {account.active && <span className="badge current">当前</span>}
                                  {account.isDefault && <span className="badge default"><StarIcon />默认</span>}
                                  <span className={`status-badge ${status.tone}`}><i />{status.label}</span>
                                </div>
                                <div className="account-meta">
                                  <span className="account-user">{account.tokenUser ?? account.tokenMasked}</span>
                                  <span className="meta-separator" />
                                  <span>
                                    指纹 {account.profileLabel}
                                    {!account.profile && <span className="account-inherit">继承</span>}
                                  </span>
                                  {account.cooling && (
                                    <>
                                      <span className="meta-separator" />
                                      <span className="account-cooling-inline">冷却剩余 {account.cooldownRemaining}s</span>
                                    </>
                                  )}
                                </div>
                              </div>
                              <div className="account-row-actions">
                                {!account.active && (
                                  <button type="button" className="account-action enable" onClick={() => void switchAccount(account.id)}>启用</button>
                                )}
                                {account.cooling && (
                                  <button type="button" className="account-action" onClick={() => void resetCooldown(account.id)}>解除冷却</button>
                                )}
                                <button
                                  type="button"
                                  className={`account-action ${account.isDefault ? 'is-set' : ''}`}
                                  onClick={() => void setDefault(account.id)}
                                  disabled={account.isDefault}
                                  title={account.isDefault ? '当前默认账号' : '设为默认账号'}
                                >
                                  <StarIcon />
                                  {account.isDefault ? '默认' : '设为默认'}
                                </button>
                                <button type="button" className="account-action" onClick={() => editAccount(account)} title="编辑账号">
                                  <EditIcon />
                                  编辑
                                </button>
                                <button type="button" className="account-action danger" onClick={() => void deleteAccount(account.id)} title="删除账号">
                                  <TrashIcon />
                                  删除
                                </button>
                              </div>
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </section>

                  <div className="account-footer">
                    <div className="account-footer-actions">
                      <button type="button" onClick={() => void checkSignature()}><ShieldIcon />签名自检</button>
                      <button type="button" onClick={() => void clearCurrentCredentials()}>清空当前凭证</button>
                    </div>
                    {!config?.hasToken && (
                      <p className="warning">当前账号未配置 token，匿名请求可能触发 FOFA 风控。</p>
                    )}
                    <p className="dialog-note">凭证保存在本机用户配置目录（Unix 权限 0600），实际路径见窗口底部状态栏。</p>
                  </div>
                </div>
              ) : settingsTab === 'mcp' ? (
              <div className="mcp-section">
                <h3>MCP 服务</h3>
                <p className="dialog-note">
                  状态：{mcp?.enabled ? '已开启' : '已关闭'} · 地址：<code>{mcpEndpoint}</code>
                </p>
                <div className="mcp-controls">
                  <label className="field-label">
                    端口
                    <input
                      type="number"
                      min={1024}
                      max={65535}
                      value={mcpPort}
                      disabled={mcp?.enabled}
                      onChange={(e) => setMcpPort(e.target.value)}
                    />
                  </label>
                  <button type="button" className="primary" disabled={mcp?.enabled} onClick={() => void startMcp()}>
                    开启
                  </button>
                  <button type="button" disabled={!mcp?.enabled} onClick={() => void stopMcp()}>
                    关闭
                  </button>
                </div>

                <h4>配置方法</h4>
                <p className="dialog-note">
                  在 Agent 的 MCP 配置中加入下面内容（HTTP / Streamable HTTP 方式）：
                </p>
                <pre className="code-block">{mcpConfigText}</pre>

                <h4>调用方法</h4>
                <p className="dialog-note">
                  端点只接受 POST JSON-RPC 2.0，需设置 <code>Content-Type: application/json</code>。
                  先用 <code>initialize</code> 握手，再用 <code>tools/list</code> 获取工具，最后 <code>tools/call</code> 调用。
                </p>
                <pre className="code-block">{mcpCurlText}</pre>

                <h4>可用工具</h4>
                <ul className="mcp-tools">
                  <li><code>fofa_search</code>：参数 <code>query</code>（必填）、<code>pages</code>、<code>size</code>、<code>filter_type</code>、<code>filter_start_time</code>、<code>filter_end_time</code></li>
                  <li><code>fofa_get_quota</code>：获取当前账号额度与本月用量</li>
                  <li><code>fofa_list_accounts</code>：列出已配置账号（脱敏）</li>
                  <li><code>fofa_get_last_result</code>：获取最近一次批量查询结果</li>
                  <li><code>fofa_verify_signature</code>：签名自检</li>
                </ul>
                <p className="dialog-note">
                  服务仅监听 127.0.0.1，无鉴权；不要把端口暴露给不可信网络。
                </p>
              </div>
            ) : settingsTab === 'proxy' ? (
              <div className="proxy-section">
                <h3>网络代理</h3>
                <p className="dialog-note">
                  当前状态：{proxy ? <><code>{proxy}</code></> : '未启用（直连）'}
                </p>
                <label className="field-label">
                  代理地址
                  <input
                    value={proxyInput}
                    placeholder="http://127.0.0.1:7890 或 socks5://127.0.0.1:1080"
                    onChange={(e) => setProxyInput(e.target.value)}
                  />
                </label>
                <div className="dialog-actions">
                  <button type="button" className="primary" onClick={() => void saveProxy()}>
                    保存
                  </button>
                  <button type="button" onClick={() => void clearProxy()}>
                    清空
                  </button>
                  <button type="button" onClick={() => void testProxy()}>
                    测试连接
                  </button>
                </div>
                <p className="dialog-note">
                  支持 http://、https://、socks5:// 代理；代理对搜索、额度、账号等所有 FOFA 请求生效。
                  保存后下一次请求立即生效，无需重启。
                </p>
              </div>
            ) : (
              <div className="profile-section">
                <h3>浏览器指纹（当前账号：{profile?.accountName ?? '读取中…'}）</h3>
                <p className="dialog-note">
                  生效档位：<strong>{profile?.label ?? '读取中…'}</strong>
                  {profile?.scope === 'account' && '（该账号独立设置）'}
                  {profile?.scope === 'global' && `（继承全局档 ${profile.globalProfile}）`}
                  {profile?.scope === 'default' && '（内置默认档）'}
                </p>
                <label className="field-label">
                  指纹档位（仅对当前账号生效）
                  <select
                    value={profileChoice}
                    onChange={(e) => setProfileChoice(e.target.value)}
                  >
                    <option value="">继承全局档（{profile?.globalProfile ? profile.globalProfile : '默认'}）</option>
                    {(profile?.options ?? []).map((option) => (
                      <option key={option.id} value={option.id}>
                        {option.label}
                      </option>
                    ))}
                  </select>
                </label>
                <div className="dialog-actions">
                  <button type="button" className="primary" onClick={() => void saveProfile()}>
                    保存
                  </button>
                  <button type="button" disabled={probing} onClick={() => void probeProfile()}>
                    {probing ? '检测中…' : '自检指纹'}
                  </button>
                </div>

                <h4>模拟内容</h4>
                <ul className="mcp-tools">
                  <li><strong>TLS 指纹</strong>：BoringSSL，按档位下发密码套件/扩展/曲线顺序（JA3、JA4 与真实浏览器一致）</li>
                  <li><strong>HTTP/2 指纹</strong>：自定义 SETTINGS 帧、WINDOW_UPDATE、首部优先级树与伪首部顺序</li>
                  <li><strong>请求头集合</strong>：UA、<code>sec-ch-ua*</code>、<code>sec-fetch-*</code>、<code>priority</code>、<code>accept-encoding</code> 按版本成套下发</li>
                  <li><strong>请求头顺序</strong>：固定为 Chrome/Firefox 的实际上报顺序（<code>sec-ch-ua</code> 与 <code>user-agent</code> 在 <code>accept</code> 之前）</li>
                  <li><strong>协议协商</strong>：ALPN 优先 h2，与浏览器一致</li>
                </ul>

                {profileProbe && (
                  <>
                    <h4>自检结果</h4>
                    <pre className="code-block">{profileProbe}</pre>
                  </>
                )}

                <p className="dialog-note">
                  每个账号可单独设置指纹：切换账号时自动使用该账号的档位。选择「继承全局档」则回退到全局设置（或内置默认档）。
                  切换档位后下一次请求立即生效，无需重启。自检会请求 tls.peet.ws 回显服务端看到的指纹，
                  需要网络可达（走当前代理）。仍不执行 JS，因此 canvas / WebGL 等 JS 层指纹不存在。
                </p>
              </div>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
