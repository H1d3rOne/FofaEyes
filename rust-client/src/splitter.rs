//! 账号分流：按页数把请求均匀轮转分给账号池，汇总结果。
//!
//! 与 router（路由）互斥：路由是「一个账号失败才切换」，分流是「一开始就按页分摊」。
//! - 第 i 页（0-based）优先分配给 accounts[i % N]（N = 可用账号数）
//! - 若该账号请求失败/风控，顺位到下一个可用账号重试该页，并冷却失败账号
//! - 所有页结果按页号顺序汇总；某页所有账号都失败时该页为 None
//! - 账号池顺序与路由一致：默认账号 > 当前 active > 其余

use crate::client::FofaClient;
use crate::config::Account;
use crate::router;
use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

/// 分流查询结果
#[derive(Debug)]
pub struct SplitResult {
    /// 每页的原始响应，按页号 1..=pages 顺序；None 表示该页所有账号都失败
    pub pages: Vec<Option<serde_json::Value>>,
    /// 分流过程日志
    pub log: Vec<String>,
}

/// 执行分流查询。
///
/// `call` 闭包接收「为当前账号构建的 client、账号、页码」，返回原始响应。
/// 每页按 i % N 选优先账号，失败则顺位重试其余账号；失败账号按路由策略冷却。
/// `page_delay` 为每页完成后的等待时长（降低风控概率）。
pub fn run_with_split<F>(
    pages: u32,
    page_delay: Duration,
    call: F,
) -> Result<SplitResult, String>
where
    F: Fn(&FofaClient, &Account, u32) -> Result<serde_json::Value, String>,
{
    let store = crate::config::load_store()?;
    if !store.split {
        return Err("分流未开启".to_string());
    }
    if store.routing {
        return Err("路由与分流互斥，不能同时开启".to_string());
    }

    let proxy = {
        let p = store.proxy.clone();
        if p.trim().is_empty() { None } else { Some(p) }
    };
    let global_profile = store.profile.clone();
    let signer = crate::default_signer()?;

    let candidates: Vec<Account> = store.route_candidates();
    if candidates.is_empty() {
        return Err("没有可用账号（冷却中/额度用完/无 token），无法分流".to_string());
    }

    let mut log = Vec::new();
    log.push(format!(
        "分流开始：{} 页 / {} 个账号（{}）",
        pages,
        candidates.len(),
        candidates.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
    ));

    let store_mutex = Mutex::new(store);
    let mut page_results: Vec<Option<serde_json::Value>> = Vec::with_capacity(pages as usize);
    let mut quota_refreshed: HashSet<String> = HashSet::new();
    let mut failed: HashSet<String> = HashSet::new(); // 本批次内失败的账号，后续页跳过
    let n = candidates.len();

    for index in 0..pages as usize {
        let page = (index + 1) as u32;
        let primary = index % n; // 均匀轮转分配
        let mut page_result: Option<serde_json::Value> = None;

        // 从优先账号开始顺位尝试所有账号（跳过本批次已失败的）
        for offset in 0..n {
            let account = &candidates[(primary + offset) % n];
            if failed.contains(&account.id) {
                continue;
            }
            let client = router::client_for_account(
                account,
                signer.clone(),
                proxy.clone(),
                &global_profile,
            )?;
            let tag = format!("第{}页/{}", page, account.name);

            let resp = router::call_with_retry(
                &|c, a| call(c, a, page),
                &client,
                account,
            );

            match resp {
                Ok(value) => {
                    if router::is_routable_error(&value, None) {
                        let code = value.get("code").and_then(|v| v.as_i64()).unwrap_or(-1);
                        let msg = value.get("message").and_then(|v| v.as_str()).unwrap_or("未知错误");
                        log.push(format!("[{}] 失败 code={} {} → 冷却并顺位", tag, code, msg));
                        if let Ok(mut guard) = store_mutex.lock() {
                            let _ = guard.cool_down(&account.id);
                        }
                        failed.insert(account.id.clone());
                        continue;
                    }
                    // 成功：每个账号只刷新一次额度，避免过多请求
                    if !quota_refreshed.contains(&account.id) {
                        if let Ok(mut guard) = store_mutex.lock() {
                            router::refresh_quota_state(&client, &mut guard, &account.id, &mut log);
                        }
                        quota_refreshed.insert(account.id.clone());
                    }
                    log.push(format!("[{}] 成功", tag));
                    page_result = Some(value);
                    break;
                }
                Err(e) => {
                    log.push(format!("[{}] 请求错误: {} → 冷却并顺位", tag, e));
                    if let Ok(mut guard) = store_mutex.lock() {
                        let _ = guard.cool_down(&account.id);
                    }
                    failed.insert(account.id.clone());
                    continue;
                }
            }
        }

        if page_result.is_none() {
            log.push(format!("第{}页所有账号均失败，该页无结果", page));
        }
        page_results.push(page_result);

        if index + 1 < pages as usize {
            std::thread::sleep(page_delay);
        }
    }

    Ok(SplitResult {
        pages: page_results,
        log,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_result_keeps_page_order() {
        let r = SplitResult {
            pages: vec![
                Some(serde_json::json!({"page": 1})),
                None,
                Some(serde_json::json!({"page": 3})),
            ],
            log: Vec::new(),
        };
        assert_eq!(r.pages.len(), 3);
        assert!(r.pages[0].is_some());
        assert!(r.pages[1].is_none());
        assert_eq!(r.pages[2].as_ref().unwrap()["page"], 3);
    }
}
