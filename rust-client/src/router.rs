//! 账号路由：开启后按账号顺序查询，遇到报错/风控的账号自动置入冷却并切换下一个。
//!
//! 设计：
//! - 路由开关与冷却时长由 `config::AccountStore` 持久化管理。
//! - 本模块只负责「账号选择 + 冷却标记 + 风控识别」；具体 HTTP 调用由调用方通过闭包注入，
//!   这样 GUI 已有的限次退避（429/45012）等逻辑可以复用。
//! - 路由关闭时退化为单账号查询（当前 active 账号），行为与之前完全一致。

use crate::client::FofaClient;
use crate::config::{self, Account};
use std::sync::Mutex;

/// 一次路由查询的结果
#[derive(Debug)]
pub struct RouteResult<T> {
    /// 成功的结果（None 表示所有账号都失败）
    pub value: Option<T>,
    /// 实际使用的账号 ID
    pub account_id: String,
    /// 实际使用的账号名
    pub account_name: String,
    /// 实际使用的指纹档位 ID（CLI 展示用）
    pub profile: String,
    /// 路由过程日志（每一步一行，便于 GUI/CLI 展示）
    pub log: Vec<String>,
}

/// 判断一个错误响应/错误消息是否属于「风控/限流/账号异常」，应当让账号进入冷却。
///
/// 识别范围：
/// - JSON 响应中的 `code != 0`（FOFA 业务错误，含 -3000 IP 异常、45012 限次等）
/// - 错误消息中包含 429 / -3000 / 45012 / 403 / 风控 / 异常 等关键字
pub fn is_routable_error(resp: &serde_json::Value, err: Option<&str>) -> bool {
    if let Some(code) = resp.get("code").and_then(|v| v.as_i64()) {
        if code != 0 {
            return true;
        }
    }
    if let Some(e) = err {
        let lower = e.to_ascii_lowercase();
        return ["429", "-3000", "45012", "403", "风控", "异常", "禁止", "forbidden", "限次", "受限"]
            .iter()
            .any(|kw| lower.contains(kw));
    }
    false
}

/// 为指定账号构建 FofaClient（复用全局代理，账号独立指纹档位优先）。
pub fn client_for_account(
    account: &Account,
    signer: crate::signer::Signer,
    proxy: Option<String>,
    global_profile: &str,
) -> Result<FofaClient, String> {
    let profile = if account.profile.trim().is_empty() {
        global_profile
    } else {
        account.profile.trim()
    };
    FofaClient::new_with_options(
        signer,
        None,
        None,
        Some(account.token.clone()),
        Some(account.cookie.clone()),
        proxy,
        Some(profile.to_string()),
    )
}

/// 单次账号调用的最大重试次数（首次失败后只重试 1 次）
pub const MAX_RETRIES: u32 = 1;
/// 重试前的固定等待时长
pub const RETRY_DELAY: std::time::Duration = std::time::Duration::from_secs(2);

/// 是否属于可重试的限流错误（429 / 45012）
fn is_limited(resp: &serde_json::Value, err: Option<&str>) -> bool {
    if resp.get("code").and_then(|v| v.as_i64()) == Some(45012) {
        return true;
    }
    err.map(|e| e.contains("429") || e.contains("45012"))
        .unwrap_or(false)
}

/// 对单个账号执行调用：限流时最多重试 1 次（等待 2 秒），其他错误原样返回。
/// 重试耗尽后仍返回失败结果，由路由层决定是否冷却并切换账号。
pub fn call_with_retry<F>(call: &F, client: &FofaClient, account: &Account) -> Result<serde_json::Value, String>
where
    F: Fn(&FofaClient, &Account) -> Result<serde_json::Value, String>,
{
    let mut attempt = 0u32;
    loop {
        match call(client, account) {
            Ok(resp) => {
                if is_limited(&resp, None) && attempt < MAX_RETRIES {
                    attempt += 1;
                    std::thread::sleep(RETRY_DELAY);
                    continue;
                }
                return Ok(resp);
            }
            Err(e) => {
                if is_limited(&serde_json::Value::Null, Some(&e)) && attempt < MAX_RETRIES {
                    attempt += 1;
                    std::thread::sleep(RETRY_DELAY);
                    continue;
                }
                return Err(e);
            }
        }
    }
}

/// 查询成功后刷新账号额度状态：检测失败时保留原状态，不影响主流程。
pub fn refresh_quota_state(client: &FofaClient, store: &mut config::AccountStore, account_id: &str, log: &mut Vec<String>) {
    if let Some(exhausted) = client.is_quota_exhausted() {
        let _ = store.update_quota(account_id, exhausted);
        if exhausted {
            log.push(format!("  账号 {} 额度已用完，后续路由将跳过", account_id));
        }
    }
}

/// 执行路由查询。
///
/// `call` 闭包接收为当前账号构建好的 client 与账号信息，返回原始响应 `Value`。
/// 若返回 Err 或响应中 `code != 0`，该账号被置入冷却，切换到下一个候选账号重试。
/// 路由关闭时只用当前 active 账号，失败不会冷却、不会切换。
pub fn run_with_routing<T, F>(call: F) -> Result<RouteResult<T>, String>
where
    F: Fn(&FofaClient, &Account) -> Result<serde_json::Value, String>,
    T: TryFromResponse,
{
    run_with_routing_signer(call, crate::default_signer()?)
}

/// 与 `run_with_routing` 相同，但允许指定签名器（CLI 的 --key 自定义密钥场景）。
pub fn run_with_routing_signer<T, F>(
    call: F,
    signer: crate::signer::Signer,
) -> Result<RouteResult<T>, String>
where
    F: Fn(&FofaClient, &Account) -> Result<serde_json::Value, String>,
    T: TryFromResponse,
{
    let mut store = config::load_store()?;
    let proxy = {
        let p = store.proxy.clone();
        if p.trim().is_empty() { None } else { Some(p) }
    };
    let global_profile = store.profile.clone();

    if !store.routing {
        // 路由关闭：只用当前 active 账号，结果直接交给调用方解析
        let account = store
            .active_account()
            .cloned()
            .ok_or_else(|| "没有可用账号，请先在设置中添加账号".to_string())?;
        let client = client_for_account(&account, signer.clone(), proxy, &global_profile)?;
        let resp = call_with_retry(&call, &client, &account)?;
        let value = T::try_from_response(&resp)?;
        let mut log = vec![format!("使用账号 {}（路由未开启）", account.name)];
        // 查询成功后刷新额度状态（失败不影响主流程）
        refresh_quota_state(&client, &mut store, &account.id, &mut log);
        let effective_profile = if account.profile.trim().is_empty() {
            global_profile.clone()
        } else {
            account.profile.trim().to_string()
        };
        return Ok(RouteResult {
            value: Some(value),
            account_id: account.id.clone(),
            account_name: account.name.clone(),
            profile: effective_profile,
            log,
        });
    }

    let candidates = store.route_candidates();
    if candidates.is_empty() {
        return Err("所有账号都在冷却期或未配置 token，请稍后再试或关闭路由".to_string());
    }

    // 冷却标记写回时需要可变的 store，用 Mutex 包一层（闭包不捕获 store）
    let store_mutex = Mutex::new(store);
    let mut log = Vec::new();
    let total = candidates.len();

    for (index, account) in candidates.iter().enumerate() {
        let client = client_for_account(account, signer.clone(), proxy.clone(), &global_profile)?;
        log.push(format!(
            "[{}/{}] 使用账号 {} ({})",
            index + 1,
            total,
            account.name,
            account.id
        ));

        match call_with_retry(&call, &client, account) {
            Ok(resp) => {
                if is_routable_error(&resp, None) {
                    let code = resp.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
                    let msg = resp.get("message").and_then(|v| v.as_str()).unwrap_or("未知错误");
                    log.push(format!("  失败 code={} {} → 置入冷却", code, msg));
                    let mut guard = store_mutex.lock().map_err(|e| e.to_string())?;
                    guard.cool_down(&account.id)?;
                    continue;
                }
                let value = T::try_from_response(&resp)?;
                log.push(format!("  成功，使用账号 {}", account.name));
                // 成功后刷新该账号额度状态（用于账号列表显示与后续路由跳过）
                if let Ok(mut guard) = store_mutex.lock() {
                    refresh_quota_state(&client, &mut guard, &account.id, &mut log);
                }
                let effective_profile = if account.profile.trim().is_empty() {
                    global_profile.clone()
                } else {
                    account.profile.trim().to_string()
                };
                return Ok(RouteResult {
                    value: Some(value),
                    account_id: account.id.clone(),
                    account_name: account.name.clone(),
                    profile: effective_profile,
                    log,
                });
            }
            Err(e) => {
                log.push(format!("  请求错误: {} → 置入冷却", e));
                let mut guard = store_mutex.lock().map_err(|e| e.to_string())?;
                guard.cool_down(&account.id)?;
                continue;
            }
        }
    }

    log.push("所有账号均失败或处于冷却，已用尽候选账号".to_string());
    Ok(RouteResult {
        value: None,
        account_id: String::new(),
        account_name: String::new(),
        profile: String::new(),
        log,
    })
}

/// 把原始响应转换为业务结果。由调用方实现（GUI 的 SearchResult / CLI 的 Value 等）。
pub trait TryFromResponse: Sized {
    fn try_from_response(resp: &serde_json::Value) -> Result<Self, String>;
}

impl TryFromResponse for serde_json::Value {
    fn try_from_response(resp: &serde_json::Value) -> Result<Self, String> {
        Ok(resp.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_business_error_codes() {
        let ok = serde_json::json!({"code": 0, "data": {}});
        let risk = serde_json::json!({"code": -3000, "message": "IP访问异常"});
        let limited = serde_json::json!({"code": 45012, "message": "限次"});
        assert!(!is_routable_error(&ok, None));
        assert!(is_routable_error(&risk, None));
        assert!(is_routable_error(&limited, None));
    }

    #[test]
    fn detects_risky_error_strings() {
        assert!(is_routable_error(&serde_json::json!({}), Some("HTTP 429: too many")));
        assert!(is_routable_error(&serde_json::json!({}), Some("疑似为爬虫被暂时禁止访问")));
        assert!(!is_routable_error(&serde_json::json!({}), Some("普通网络超时")));
    }
}
