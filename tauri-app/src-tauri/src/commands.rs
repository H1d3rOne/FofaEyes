//! Tauri 命令层：把核心库包装成前端可调用的 API。
//! 所有耗时请求都放进阻塞线程池，避免卡住 WebView 主线程。

use fofa_search::client::{extract_items, extract_page_info, FofaClient};
use fofa_search::config::{self, Account, AccountStore, Credentials};
use fofa_search::fingerprint::BrowserProfile;
use fofa_search::router::{self, RouteResult};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageInfo {
    pub page: Option<u32>,
    pub size: Option<u32>,
    pub total: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub total: Option<u64>,
    pub page_info: PageInfo,
    pub consumed_fpoint: Option<i64>,
    pub items: Vec<Value>,
    pub raw: Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchSearchResult {
    pub pages: Vec<SearchResult>,
    pub total: Option<u64>,
}

/// 最近一次批量搜索结果，供 MCP 的 fofa_get_last_result 使用
pub static LAST_BATCH: LazyLock<Mutex<Option<BatchSearchResult>>> =
    LazyLock::new(|| Mutex::new(None));

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigInfo {
    pub token_masked: String,
    pub cookie_masked: String,
    pub token_user: Option<String>,
    pub path: String,
    pub has_token: bool,
    pub has_cookie: bool,
    pub active_id: String,
    pub active_name: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    pub id: String,
    pub name: String,
    pub token_masked: String,
    pub cookie_masked: String,
    pub token_user: Option<String>,
    pub has_token: bool,
    pub has_cookie: bool,
    pub active: bool,
    /// 账号独立设置的指纹档位 ID（空表示继承全局兜底档）
    pub profile: String,
    /// 该账号实际生效的指纹档位名称（含全局兜底与内置默认）
    pub profile_label: String,
    /// 账号是否处于冷却期（Unix 秒时间戳 > 当前时间）
    pub cooling: bool,
    /// 冷却剩余秒数（0 表示不在冷却）
    pub cooldown_remaining: u64,
    /// 额度状态：true 表示上次检测时额度已用完（跨月自动重置）
    pub quota_exhausted: bool,
    /// 是否为默认账号（路由优先使用）
    pub is_default: bool,
    /// 是否可用：有 token 且不在冷却且额度未用完
    pub available: bool,
}

/// 路由配置（开关 + 冷却时长）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutingInfo {
    /// 路由开关是否开启
    pub enabled: bool,
    /// 冷却时长（秒）
    pub cooldown_seconds: u64,
}

/// 额度（分母来自 m/profile）+ 本月用量（分子来自 m/data_usage/month）
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuotaInfo {
    pub web_query_used: Option<i64>,
    pub web_query_limit: Option<i64>,
    pub web_data_used: Option<i64>,
    pub web_data_limit: Option<i64>,
    pub api_query_used: Option<i64>,
    pub api_query_limit: Option<i64>,
    pub api_data_used: Option<i64>,
    pub api_data_limit: Option<i64>,
    pub query_used: Option<i64>,
    pub query_limit: Option<i64>,
    pub data_used: Option<i64>,
    pub data_limit: Option<i64>,
}

fn json_i64(resp: &Value, pointer: &str) -> Option<i64> {
    resp.pointer(pointer)
        .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)))
}

fn build_client() -> Result<FofaClient, String> {
    let creds = config::load()?;
    let signer = fofa_search::default_signer()?;
    let token = config::resolve_token(None, &creds);
    let cookie = config::resolve_cookie(&creds);
    let proxy = config::load_proxy().ok().filter(|s| !s.is_empty());
    // 当前账号的独立档位优先，未设置时回退全局档位
    let profile = config::load_effective_profile().ok().filter(|s| !s.is_empty());
    FofaClient::new_with_options(signer, None, None, token, cookie, proxy, profile)
}

fn to_search_result(resp: Value, query: &str) -> Result<SearchResult, String> {
    if let Some(code) = resp.get("code").and_then(|v| v.as_i64()) {
        if code != 0 {
            let msg = resp.get("message").and_then(|v| v.as_str()).unwrap_or("未知错误");
            return Err(format!("API 错误 {}: {}（实际查询: {}）", code, msg, query));
        }
    }
    let (p, s, t) = extract_page_info(&resp);
    Ok(SearchResult {
        total: t,
        page_info: PageInfo {
            page: p,
            size: s,
            total: t,
        },
        consumed_fpoint: json_i64(&resp, "/data/consumed_fpoint"),
        items: extract_items(&resp),
        raw: resp,
    })
}

/// 把常见的中文全角标点归一化为 FOFA 语法所需的半角字符。
fn normalize_query(raw: &str) -> String {
    raw.trim()
        .replace('\u{201C}', "\"")
        .replace('\u{201D}', "\"")
        .replace('\u{2018}', "'")
        .replace('\u{2019}', "'")
        .replace('\u{FF08}', "(")
        .replace('\u{FF09}', ")")
        .replace('\u{3000}', " ")
}

/// 带账号路由的搜索：路由开启时遍历整个账号池，失败/风控的账号冷却后切换下一个。
/// 限流重试策略统一由核心库 router 层处理（最多重试 1 次），GUI 与 CLI 行为一致。
fn search_page_routed(
    query: &str,
    filter_type: Option<&str>,
    filter_start_time: Option<&str>,
    filter_end_time: Option<&str>,
    page: u32,
    size: u32,
) -> Result<RouteResult<Value>, String> {
    router::run_with_routing(|client, _account| {
        client.search_with_time(query, filter_type, filter_start_time, filter_end_time, page, size)
    })
}

fn account_info(account: &Account, active_id: &str, default_id: &str, global_profile: &str) -> AccountInfo {
    // 该账号实际生效的档位：账号级 > 全局 > 内置默认
    let effective = if account.profile.trim().is_empty() {
        global_profile.trim().to_string()
    } else {
        account.profile.trim().to_string()
    };
    let effective_profile = if effective.is_empty() {
        BrowserProfile::default()
    } else {
        BrowserProfile::from_id(&effective)
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let cooldown_remaining = account.cooldown_until.saturating_sub(now);
    let quota_exhausted = AccountStore::is_quota_exhausted(account);
    let cooling = cooldown_remaining > 0;
    let has_token = !account.token.is_empty();
    let available = has_token && !cooling && !quota_exhausted;
    AccountInfo {
        id: account.id.clone(),
        name: if account.name.trim().is_empty() {
            "未命名账号".to_string()
        } else {
            account.name.clone()
        },
        token_masked: config::mask(&account.token),
        cookie_masked: config::mask(&account.cookie),
        token_user: if account.token.is_empty() {
            None
        } else {
            config::jwt_username(&account.token)
        },
        has_token,
        has_cookie: !account.cookie.is_empty(),
        active: account.id == active_id,
        profile: account.profile.trim().to_string(),
        profile_label: effective_profile.label().to_string(),
        cooling,
        cooldown_remaining,
        quota_exhausted,
        is_default: account.id == default_id,
        available,
    }
}

pub fn current_accounts() -> Result<Vec<AccountInfo>, String> {
    let store = config::load_store()?;
    Ok(store
        .accounts
        .iter()
        .map(|a| account_info(a, &store.active, &store.default_id, &store.profile))
        .collect())
}

/// 执行 FOFA 搜索。filter_type 传 null 表示不附加时间过滤。
#[tauri::command]
pub async fn search(
    query: String,
    page: u32,
    size: u32,
    filter_type: Option<String>,
    filter_start_time: Option<String>,
    filter_end_time: Option<String>,
) -> Result<SearchResult, String> {
    let query = normalize_query(&query);
    if query.is_empty() {
        return Err("查询语法不能为空".to_string());
    }

    let filter_type = if filter_type.as_deref() == Some("custom")
        || filter_start_time.as_deref().map(|s| !s.is_empty()).unwrap_or(false)
        || filter_end_time.as_deref().map(|s| !s.is_empty()).unwrap_or(false)
    {
        Some("custom".to_string())
    } else {
        filter_type
    };

    tauri::async_runtime::spawn_blocking(move || {
        let routed = search_page_routed(
            &query,
            filter_type.as_deref(),
            filter_start_time.as_deref(),
            filter_end_time.as_deref(),
            page,
            size,
        )?;
        let resp = routed.value.ok_or_else(|| {
            format!("所有账号均不可用或处于冷却，路由日志: {}", routed.log.join(" | "))
        })?;
        to_search_result(resp, &query)
    })
    .await
    .map_err(|e| format!("搜索任务执行失败: {}", e))?
}

/// 按指定页数连续请求并汇总结果，页间短暂等待以降低风控概率。
pub fn search_batch_core(
    query: String,
    pages: u32,
    size: u32,
    filter_type: Option<String>,
    filter_start_time: Option<String>,
    filter_end_time: Option<String>,
) -> Result<BatchSearchResult, String> {
    let query = normalize_query(&query);
    if query.is_empty() {
        return Err("查询语法不能为空".to_string());
    }
    if pages == 0 || pages > 50 {
        return Err("页数需在 1 到 50 之间".to_string());
    }

    let filter_type = if filter_type.as_deref() == Some("custom")
        || filter_start_time.as_deref().map(|s| !s.is_empty()).unwrap_or(false)
        || filter_end_time.as_deref().map(|s| !s.is_empty()).unwrap_or(false)
    {
        Some("custom".to_string())
    } else {
        filter_type
    };

    // 分流模式：按页均匀分配请求到账号池，汇总结果；失败顺位到其他账号
    if config::load_split().unwrap_or(false) {
        let split_result = fofa_search::splitter::run_with_split(
            pages,
            Duration::from_millis(2000),
            |client, _account, page| {
                client.search_with_time(
                    &query,
                    filter_type.as_deref(),
                    filter_start_time.as_deref(),
                    filter_end_time.as_deref(),
                    page,
                    size,
                )
            },
        ).map_err(|e| format!("分流失败: {}", e))?;

        let mut results = Vec::with_capacity(pages as usize);
        for (i, page_resp) in split_result.pages.into_iter().enumerate() {
            if let Some(resp) = page_resp {
                results.push(to_search_result(resp, &query)
                    .map_err(|e| format!("第 {} 页: {}", i + 1, e))?);
            }
        }
        // 分流日志写入 LAST_BATCH 前的临时说明（通过结果 raw 带出给前端展示）
        let batch = BatchSearchResult {
            total: results.first().and_then(|r| r.total),
            pages: results,
        };
        if let Ok(mut guard) = LAST_BATCH.lock() {
            *guard = Some(batch.clone());
        }
        return Ok(batch);
    }

    let mut results = Vec::with_capacity(pages as usize);
    for index in 0..pages {
        let page = index + 1;
        let routed = search_page_routed(
            &query,
            filter_type.as_deref(),
            filter_start_time.as_deref(),
            filter_end_time.as_deref(),
            page,
            size,
        ).map_err(|e| format!("第 {} 页请求失败: {}", page, e))?;
        let resp = routed.value.ok_or_else(|| {
            format!("第 {} 页：所有账号均不可用或处于冷却，{}", page, routed.log.join(" | "))
        })?;
        results.push(to_search_result(resp, &query).map_err(|e| format!("第 {} 页: {}", page, e))?);
        if index + 1 < pages {
            thread::sleep(Duration::from_millis(2000));
        }
    }

    let batch = BatchSearchResult {
        total: results.first().and_then(|r| r.total),
        pages: results,
    };
    if let Ok(mut guard) = LAST_BATCH.lock() {
        *guard = Some(batch.clone());
    }
    Ok(batch)
}

#[tauri::command]
pub async fn search_batch(
    query: String,
    pages: u32,
    size: u32,
    filter_type: Option<String>,
    filter_start_time: Option<String>,
    filter_end_time: Option<String>,
) -> Result<BatchSearchResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        search_batch_core(query, pages, size, filter_type, filter_start_time, filter_end_time)
    })
    .await
    .map_err(|e| format!("批量搜索任务执行失败: {}", e))?
}

/// 把前端生成的文本内容写到用户选择的文件路径
#[tauri::command]
pub fn save_text_file(path: String, content: String) -> Result<(), String> {
    if path.is_empty() {
        return Err("文件路径不能为空".to_string());
    }
    std::fs::write(&path, content).map_err(|e| format!("写入文件 {} 失败: {}", path, e))
}

/// 读取当前启用账号的凭证状态（只返回脱敏信息）
#[tauri::command]
pub fn get_config() -> Result<ConfigInfo, String> {
    let store = config::load_store()?;
    let creds = store.active_credentials();
    let active = store.active_account();
    Ok(ConfigInfo {
        token_masked: config::mask(&creds.token),
        cookie_masked: config::mask(&creds.cookie),
        token_user: if creds.token.is_empty() {
            None
        } else {
            config::jwt_username(&creds.token)
        },
        path: config::config_path()?.to_string_lossy().to_string(),
        has_token: !creds.token.is_empty(),
        has_cookie: !creds.cookie.is_empty(),
        active_id: store.active.clone(),
        active_name: active
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "未配置账号".to_string()),
    })
}

/// 保存凭证到当前启用账号；传 null 或空字符串表示保持原值不变。
#[tauri::command]
pub fn save_config(token: Option<String>, cookie: Option<String>) -> Result<ConfigInfo, String> {
    let mut creds: Credentials = config::load()?;
    if let Some(value) = token {
        let value = value.trim().to_string();
        if !value.is_empty() {
            creds.token = value;
        }
    }
    if let Some(value) = cookie {
        let value = value.trim().to_string();
        if !value.is_empty() {
            creds.cookie = value;
        }
    }
    config::save(&creds)?;
    get_config()
}

/// 清空当前启用账号的凭证
#[tauri::command]
pub fn clear_config() -> Result<ConfigInfo, String> {
    config::clear()?;
    get_config()
}

/// 读取全局网络代理地址
#[tauri::command]
pub fn get_proxy() -> Result<String, String> {
    config::load_proxy()
}

/// 保存全局网络代理地址；传空字符串表示关闭代理
#[tauri::command]
pub fn set_proxy(proxy: String) -> Result<String, String> {
    config::save_proxy(&proxy)?;
    config::load_proxy()
}

/// 指纹档位选项，供前端渲染下拉框
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileOption {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileInfo {
    /// 当前账号生效档位 ID（配置为空时为默认档）
    pub id: String,
    /// 当前档位的中文名称
    pub label: String,
    /// 账号是否显式设置了独立档位（false 表示继承全局或默认档）
    pub configured: bool,
    /// 档位来源：account（当前账号独立设置）/ global（全局兜底）/ default（内置默认）
    pub scope: String,
    /// 当前账号的独立档位 ID（空表示未设置）
    pub account_profile: String,
    /// 全局兜底档位 ID（空表示未设置）
    pub global_profile: String,
    /// 当前账号名称，供界面提示
    pub account_name: String,
    pub options: Vec<ProfileOption>,
}

/// 校验并规范化档位 ID；空字符串合法（表示清除/继承）
fn normalize_profile_id(id: String) -> Result<String, String> {
    let id = id.trim().to_ascii_lowercase();
    if id.is_empty() {
        return Ok(id);
    }
    if !BrowserProfile::ALL.iter().any(|p| p.id() == id) {
        return Err(format!("未知的指纹档位: {}", id));
    }
    Ok(id)
}

fn profile_info_from_store(store: &config::AccountStore) -> ProfileInfo {
    let account_profile = store
        .active_account()
        .map(|a| a.profile.trim().to_string())
        .unwrap_or_default();
    let global_profile = store.profile.trim().to_string();
    let (stored, scope) = if !account_profile.is_empty() {
        (account_profile.clone(), "account")
    } else if !global_profile.is_empty() {
        (global_profile.clone(), "global")
    } else {
        (String::new(), "default")
    };
    let current = if stored.is_empty() {
        BrowserProfile::default()
    } else {
        BrowserProfile::from_id(&stored)
    };
    ProfileInfo {
        id: current.id().to_string(),
        label: current.label().to_string(),
        configured: !account_profile.is_empty(),
        scope: scope.to_string(),
        account_profile,
        global_profile,
        account_name: store
            .active_account()
            .map(|a| a.name.clone())
            .unwrap_or_else(|| "未配置账号".to_string()),
        options: BrowserProfile::ALL
            .iter()
            .map(|p| ProfileOption {
                id: p.id().to_string(),
                label: p.label().to_string(),
            })
            .collect(),
    }
}

fn profile_info() -> Result<ProfileInfo, String> {
    Ok(profile_info_from_store(&config::load_store()?))
}

/// 读取当前账号的指纹档位、来源与可选列表
#[tauri::command]
pub fn get_profile() -> Result<ProfileInfo, String> {
    profile_info()
}

/// 设置当前账号的指纹档位；传空字符串表示清除该账号的独立设置（回退全局兜底档）
#[tauri::command]
pub fn set_profile(id: String) -> Result<ProfileInfo, String> {
    let id = normalize_profile_id(id)?;
    config::save_active_account_profile(&id)?;
    profile_info()
}

/// 设置指定账号的指纹档位；传空字符串表示清除该账号的独立设置
#[tauri::command]
pub fn set_account_profile(id: String, profile: String) -> Result<Vec<AccountInfo>, String> {
    let profile = normalize_profile_id(profile)?;
    config::save_account_profile(&id, &profile)?;
    current_accounts()
}

/// 指纹自检（同步版）：请求 tls.peet.ws，回显服务端看到的 JA3/JA4 与头顺序。
/// GUI 命令与 MCP 工具共用。
pub fn probe_fingerprint_sync() -> Result<String, String> {
    use fofa_search::fingerprint::{build_client as build_probe_client, get_text};

    // 自检当前账号实际生效的档位（账号级 > 全局 > 默认）
    let stored = config::load_effective_profile().unwrap_or_default();
    let profile = if stored.trim().is_empty() {
        BrowserProfile::default().id().to_string()
    } else {
        BrowserProfile::from_id(&stored).id().to_string()
    };
    let proxy = config::load_proxy().ok().filter(|s| !s.is_empty());
    let client = build_probe_client(&profile, proxy.as_deref())?;
    let (status, body) = get_text(
        &client,
        "https://tls.peet.ws/api/all",
        vec![("accept".to_string(), "application/json".to_string())],
    )?;
    if status >= 400 {
        return Err(format!("探测服务返回 HTTP {}", status));
    }
    let value: Value = serde_json::from_str(&body).map_err(|e| format!("解析探测结果失败: {}", e))?;

    let ja3 = value.pointer("/tls/ja3_hash").and_then(|v| v.as_str()).unwrap_or("-");
    let ja4 = value.pointer("/tls/ja4").and_then(|v| v.as_str()).unwrap_or("-");
    let akamai = value
        .pointer("/http2/akamai_fingerprint_hash")
        .and_then(|v| v.as_str())
        .unwrap_or("-");
    let ua = value.get("user_agent").and_then(|v| v.as_str()).unwrap_or("-");

    let order = value
        .pointer("/http2/sent_frames")
        .and_then(|v| v.as_array())
        .and_then(|frames| {
            frames
                .iter()
                .find_map(|f| f.get("headers").and_then(|h| h.as_array()))
        })
        .map(|headers| {
            headers
                .iter()
                .filter_map(|h| h.as_str())
                .filter(|h| !h.starts_with(':'))
                .filter_map(|h| h.split(':').next())
                .collect::<Vec<_>>()
                .join(" → ")
        })
        .unwrap_or_else(|| "-".to_string());

    Ok(format!(
        "档位: {}\nJA3: {}\nJA4: {}\nh2 指纹: {}\nUA: {}\n头顺序: {}",
        fofa_search::fingerprint::describe(&profile),
        ja3,
        ja4,
        akamai,
        ua,
        order
    ))
}

/// 指纹自检：请求 tls.peet.ws，回显服务端看到的 JA3/JA4 与头顺序
#[tauri::command]
pub async fn probe_fingerprint() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(probe_fingerprint_sync)
        .await
        .map_err(|e| format!("指纹自检任务失败: {}", e))?
}

/// 列出全部账号（脱敏）
#[tauri::command]
pub fn list_accounts() -> Result<Vec<AccountInfo>, String> {
    current_accounts()
}

/// 新增账号；创建后自动设为当前账号
#[tauri::command]
pub fn add_account(
    name: String,
    token: Option<String>,
    cookie: Option<String>,
    profile: Option<String>,
) -> Result<Vec<AccountInfo>, String> {
    let mut store = config::load_store()?;
    let id = format!("acct_{}", std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos());
    let index = store.accounts.len() + 1;
    store.accounts.push(Account {
        id: id.clone(),
        name: if name.trim().is_empty() {
            format!("账号 {}", index)
        } else {
            name.trim().to_string()
        },
        token: token.unwrap_or_default().trim().to_string(),
        cookie: cookie.unwrap_or_default().trim().to_string(),
        profile: normalize_profile_id(profile.unwrap_or_default())?,
        cooldown_until: 0,
        quota_exhausted: false,
        quota_month: String::new(),
    });
    store.active = id;
    config::save_store(&store)?;
    current_accounts()
}

/// 更新账号；token / cookie 传 null 或空字符串表示保持原值不变。
#[tauri::command]
pub fn update_account(
    id: String,
    name: String,
    token: Option<String>,
    cookie: Option<String>,
    profile: Option<String>,
) -> Result<Vec<AccountInfo>, String> {
    let mut store = config::load_store()?;
    // 先校验档位，避免写坏配置
    let profile_value = match profile {
        Some(value) => Some(normalize_profile_id(value)?),
        None => None,
    };
    let account = store
        .accounts
        .iter_mut()
        .find(|a| a.id == id)
        .ok_or_else(|| "账号不存在".to_string())?;
    if !name.trim().is_empty() {
        account.name = name.trim().to_string();
    }
    if let Some(value) = token {
        let value = value.trim().to_string();
        if !value.is_empty() {
            account.token = value;
        }
    }
    if let Some(value) = cookie {
        let value = value.trim().to_string();
        if !value.is_empty() {
            account.cookie = value;
        }
    }
    if let Some(value) = profile_value {
        // 传空字符串表示清除账号级设置，回退全局兜底档
        account.profile = value;
    }
    config::save_store(&store)?;
    current_accounts()
}

/// 删除账号；若删除的是当前账号，自动切换到第一个剩余账号。
#[tauri::command]
pub fn delete_account(id: String) -> Result<Vec<AccountInfo>, String> {
    let mut store = config::load_store()?;
    store.accounts.retain(|a| a.id != id);
    if store.active == id || store.active.is_empty() {
        store.active = store.accounts.first().map(|a| a.id.clone()).unwrap_or_default();
    }
    if store.default_id == id {
        store.default_id.clear();
    }
    config::save_store(&store)?;
    current_accounts()
}

/// 切换当前账号
#[tauri::command]
pub fn set_active_account(id: String) -> Result<Vec<AccountInfo>, String> {
    let mut store = config::load_store()?;
    if !store.accounts.iter().any(|a| a.id == id) {
        return Err("账号不存在".to_string());
    }
    store.active = id;
    config::save_store(&store)?;
    current_accounts()
}

/// 读取路由配置（开关 + 冷却时长）
#[tauri::command]
pub fn get_routing() -> Result<RoutingInfo, String> {
    let store = config::load_store()?;
    Ok(RoutingInfo {
        enabled: store.routing,
        cooldown_seconds: store.cooldown_seconds,
    })
}

/// 仅设置冷却时长（不改变路由/分流开关）
#[tauri::command]
pub fn set_cooldown(cooldown_seconds: u64) -> Result<RoutingInfo, String> {
    let mut store = config::load_store()?;
    store.cooldown_seconds = if cooldown_seconds == 0 { 60 } else { cooldown_seconds };
    config::save_store(&store)?;
    Ok(RoutingInfo {
        enabled: store.routing,
        cooldown_seconds: store.cooldown_seconds,
    })
}

/// 设置路由开关与冷却时长
#[tauri::command]
pub fn set_routing(enabled: bool, cooldown_seconds: Option<u64>) -> Result<RoutingInfo, String> {
    let mut store = config::load_store()?;
    store.routing = enabled;
    if let Some(seconds) = cooldown_seconds {
        store.cooldown_seconds = if seconds == 0 { 60 } else { seconds };
    }
    config::save_store(&store)?;
    Ok(RoutingInfo {
        enabled: store.routing,
        cooldown_seconds: store.cooldown_seconds,
    })
}

/// 获取路由/分流模式（用于 GUI 互斥开关）
#[tauri::command]
pub fn get_mode() -> Result<serde_json::Value, String> {
    let store = config::load_store()?;
    Ok(serde_json::json!({
        "routing": store.routing,
        "split": store.split,
    }))
}

/// 设置路由开关（开启时自动关闭分流）
#[tauri::command]
pub fn set_mode_routing(enabled: bool) -> Result<serde_json::Value, String> {
    config::save_routing(enabled)?;
    get_mode()
}

/// 设置分流开关（开启时自动关闭路由）
#[tauri::command]
pub fn set_mode_split(enabled: bool) -> Result<serde_json::Value, String> {
    config::save_split(enabled)?;
    get_mode()
}

/// 手动解除某账号的冷却（id 为空表示清除所有账号冷却）
#[tauri::command]
pub fn clear_cooldown(id: Option<String>) -> Result<Vec<AccountInfo>, String> {
    let mut store = config::load_store()?;
    match id {
        Some(id) if !id.is_empty() => {
            store.clear_cooldown(&id)?;
        }
        _ => {
            for account in &mut store.accounts {
                account.cooldown_until = 0;
            }
            config::save_store(&store)?;
        }
    }
    current_accounts()
}

/// 设置默认账号（路由时优先使用）
#[tauri::command]
pub fn set_default_account(id: String) -> Result<Vec<AccountInfo>, String> {
    let mut store = config::load_store()?;
    store.set_default(&id)?;
    current_accounts()
}

/// 清除默认账号设置（路由时回退到 active 优先）
#[tauri::command]
pub fn clear_default_account() -> Result<Vec<AccountInfo>, String> {
    let mut store = config::load_store()?;
    store.clear_default()?;
    current_accounts()
}

/// 刷新所有账号的额度状态（逐账号查询，可能较慢，前端应显示加载中）
#[tauri::command]
pub async fn refresh_account_status() -> Result<Vec<AccountInfo>, String> {
    tauri::async_runtime::spawn_blocking(refresh_account_status_sync)
        .await
        .map_err(|e| format!("刷新账号状态失败: {}", e))?
}

pub fn refresh_account_status_sync() -> Result<Vec<AccountInfo>, String> {
    let mut store = config::load_store()?;
    let proxy = {
        let p = store.proxy.clone();
        if p.trim().is_empty() { None } else { Some(p) }
    };
    let global_profile = store.profile.clone();
    let signer = fofa_search::default_signer()?;
    // 逐个账号查额度，检测失败的保留原状态
    let ids: Vec<String> = store.accounts.iter().map(|a| a.id.clone()).collect();
    for id in ids {
        let account = match store.accounts.iter().find(|a| a.id == id) {
            Some(a) => a.clone(),
            None => continue,
        };
        if account.token.trim().is_empty() {
            continue;
        }
        if let Ok(client) = router::client_for_account(&account, signer.clone(), proxy.clone(), &global_profile) {
            if let Some(exhausted) = client.is_quota_exhausted() {
                let _ = store.update_quota(&id, exhausted);
            }
        }
    }
    current_accounts()
}

fn ensure_api_ok(resp: &Value, endpoint: &str) -> Result<(), String> {
    if let Some(code) = resp.get("code").and_then(|v| v.as_i64()) {
        if code != 0 {
            let msg = resp.get("message").and_then(|v| v.as_str()).unwrap_or("未知错误");
            return Err(format!("{} API 错误 {}: {}", endpoint, code, msg));
        }
    }
    Ok(())
}

/// 读取额度与本月用量：m/profile 提供分母，m/data_usage/month 提供分子。
pub fn get_quota_core() -> Result<QuotaInfo, String> {
    let client = build_client()?;

    let profile = client.request("m/profile", &mut BTreeMap::new())?;
    ensure_api_ok(&profile, "m/profile")?;
    let usage = client.request("m/data_usage/month", &mut BTreeMap::new())?;
    ensure_api_ok(&usage, "m/data_usage/month")?;

    Ok(QuotaInfo {
        web_query_used: json_i64(&usage, "/data/web_query"),
        web_query_limit: json_i64(&profile, "/data/info/data_limit/web_query"),
        web_data_used: json_i64(&usage, "/data/web_data"),
        web_data_limit: json_i64(&profile, "/data/info/data_limit/web_data"),
        api_query_used: json_i64(&usage, "/data/api_query"),
        api_query_limit: json_i64(&profile, "/data/info/data_limit/api_query"),
        api_data_used: json_i64(&usage, "/data/api_data"),
        api_data_limit: json_i64(&profile, "/data/info/data_limit/api_data"),
        query_used: json_i64(&usage, "/data/query"),
        query_limit: json_i64(&profile, "/data/info/data_limit/query"),
        data_used: json_i64(&usage, "/data/data"),
        data_limit: json_i64(&profile, "/data/info/data_limit/data"),
    })
}

#[tauri::command]
pub fn get_quota() -> Result<QuotaInfo, String> {
    get_quota_core()
}

/// 签名自检：与抓包结果逐字节比对
#[tauri::command]
pub fn verify_signature() -> Result<String, String> {
    let mut params = BTreeMap::new();
    params.insert("filter_type".to_string(), "last_year".to_string());
    params.insert("lang".to_string(), "zh-CN".to_string());
    params.insert("qbase64".to_string(), "YXBwPSJTdWIyQVBJIg==".to_string());
    params.insert("ts".to_string(), "1796222332173".to_string());

    let expected = "e5vDqayozhup629lD/urXg6/eU6cRznr4m/fiHqJf+rOH64T0HoBL5MxtZZowCMnv5pJ9L+4JkXtk17IWUtSCG5Zx2oGguDYkDh5ckHJA13EqEnRHhD1Q8VQclA28KnC2wApUjtpt0P16YlC4Cd4/mf96AJ0SlGyMUaYHUnHoMVV0cGlReu9fbHclZvYvYjtQ9+bhzfs+vK2elpWiZVX5MNyIYfrK0x+K4g33HwSb3It55FAa4vKA2Aer3Y5SyRdhLR7Mv50IOqFNbzNZ1SdXO/oMyDM3LUzXTlEoiG+wQZGUq8DzctnXlFq5DJpLapem35ZUa5OcfBx97i2zJ6dNA==";
    let actual = fofa_search::default_signer()?.sign(&params);

    if actual == expected {
        Ok(format!("签名逐字节一致（{} 字符）", actual.len()))
    } else {
        Err("签名不一致，请检查 signing_key.pem".to_string())
    }
}
