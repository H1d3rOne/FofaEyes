//! 路由切换集成测试：用隔离的配置目录验证"失败账号进冷却 → 切换下一个账号"。
//! 不访问真实网络，不污染用户配置。

use fofa_search::config::{self, Account, AccountStore};
use fofa_search::router::{self, RouteResult};
use fofa_search::signer::Signer;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// 串行化环境变量修改，避免测试间相互干扰
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn isolated_config_dir(test_name: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("fofa_routing_test_{}_{}", test_name, nanos));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn signer() -> Signer {
    Signer::from_pem_str(fofa_search::DEFAULT_SIGNING_KEY_PEM).unwrap()
}

#[test]
fn routing_switches_to_next_account_on_business_error() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = isolated_config_dir("switch");
    // 用 XDG_CONFIG_HOME 隔离配置文件路径（Unix）
    #[cfg(unix)]
    std::env::set_var("XDG_CONFIG_HOME", &dir);

    let store = AccountStore {
        version: 6,
        active: "a".into(),
        accounts: vec![
            Account { id: "a".into(), name: "坏账号".into(), token: "bad".into(), ..Default::default() },
            Account { id: "b".into(), name: "好账号".into(), token: "good".into(), ..Default::default() },
        ],
        routing: true,
        ..Default::default()
    };
    config::save_store(&store).unwrap();

    let calls = AtomicUsize::new(0);
    let result: Result<RouteResult<serde_json::Value>, String> =
        router::run_with_routing_signer(
            |_client, account| {
                calls.fetch_add(1, Ordering::SeqCst);
                if account.id == "a" {
                    // 模拟风控响应
                    Ok(serde_json::json!({"code": -3000, "message": "IP访问异常"}))
                } else {
                    Ok(serde_json::json!({"code": 0, "data": {"ok": true}}))
                }
            },
            signer(),
        );

    let result = result.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2, "应尝试了两个账号");
    assert_eq!(result.account_id, "b", "应切换到第二个账号");
    assert!(result.value.is_some(), "应拿到成功结果");
    assert!(result.log.iter().any(|l| l.contains("置入冷却")), "日志应记录冷却");

    // 验证坏账号确实被写入冷却
    let after = config::load_store().unwrap();
    let bad = after.accounts.iter().find(|a| a.id == "a").unwrap();
    assert!(AccountStore::is_account_cooling(bad), "坏账号应处于冷却期");

    fs::remove_dir_all(&dir).ok();
}

#[test]
fn routing_disabled_uses_only_active_account() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = isolated_config_dir("disabled");
    #[cfg(unix)]
    std::env::set_var("XDG_CONFIG_HOME", &dir);

    let store = AccountStore {
        version: 6,
        active: "a".into(),
        accounts: vec![
            Account { id: "a".into(), name: "A".into(), token: "tok".into(), ..Default::default() },
            Account { id: "b".into(), name: "B".into(), token: "tok".into(), ..Default::default() },
        ],
        routing: false,
        ..Default::default()
    };
    config::save_store(&store).unwrap();

    let calls = AtomicUsize::new(0);
    let result: Result<RouteResult<serde_json::Value>, String> =
        router::run_with_routing_signer(|_c, _a| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(serde_json::json!({"code": 0, "data": {}}))
        }, signer());

    let result = result.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1, "路由关闭时只调用一次");
    assert_eq!(result.account_id, "a", "路由关闭时用当前账号");

    fs::remove_dir_all(&dir).ok();
}

#[test]
fn routing_uses_full_account_pool_and_default_first() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = isolated_config_dir("pool");
    #[cfg(unix)]
    std::env::set_var("XDG_CONFIG_HOME", &dir);

    // 4 个账号：a 冷却、b 额度用完、c 正常（默认）、d 正常（active）
    // 预期路由顺序：c（默认优先）→ d，跳过 a 和 b
    let store = AccountStore {
        version: 6,
        active: "d".into(),
        default_id: "c".into(),
        accounts: vec![
            Account { id: "a".into(), token: "tok-a".into(), cooldown_until: u64::MAX, ..Default::default() },
            Account { id: "b".into(), token: "tok-b".into(), quota_exhausted: true, quota_month: fofa_search::config::current_month(), ..Default::default() },
            Account { id: "c".into(), token: "tok-c".into(), ..Default::default() },
            Account { id: "d".into(), token: "tok-d".into(), ..Default::default() },
        ],
        routing: true,
        ..Default::default()
    };
    config::save_store(&store).unwrap();

    let tried = std::sync::Mutex::new(Vec::new());
    let result: Result<RouteResult<serde_json::Value>, String> =
        router::run_with_routing_signer(|_c, account| {
            tried.lock().unwrap().push(account.id.clone());
            if account.id == "c" {
                Ok(serde_json::json!({"code": -3000, "message": "风控"}))
            } else {
                Ok(serde_json::json!({"code": 0, "data": {}}))
            }
        }, signer());

    let result = result.unwrap();
    let tried = tried.lock().unwrap().clone();
    assert_eq!(tried, vec!["c", "d"], "应遍历账号池：默认账号 c 失败后切到 d");
    assert_eq!(result.account_id, "d", "最终使用账号 d");

    fs::remove_dir_all(&dir).ok();
}
