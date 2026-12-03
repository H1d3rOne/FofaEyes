//! 分流集成测试：验证按页均匀分配、失败顺位、结果汇总。
//! 用隔离的配置目录，不访问真实网络。

use fofa_search::config::{self, Account, AccountStore};
use fofa_search::splitter::run_with_split;
use std::collections::HashMap;
use std::fs;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn isolated_config_dir(test_name: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("fofa_split_test_{}_{}", test_name, nanos));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn split_distributes_pages_evenly_and_summaries() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = isolated_config_dir("even");
    #[cfg(unix)]
    std::env::set_var("XDG_CONFIG_HOME", &dir);

    // 3 个账号，5 页（无默认账号，active=a）
    let store = AccountStore {
        version: 6,
        active: "a".into(),
        accounts: vec![
            Account { id: "a".into(), name: "A".into(), token: "tok-a".into(), ..Default::default() },
            Account { id: "b".into(), name: "B".into(), token: "tok-b".into(), ..Default::default() },
            Account { id: "c".into(), name: "C".into(), token: "tok-c".into(), ..Default::default() },
        ],
        split: true,
        ..Default::default()
    };
    config::save_store(&store).unwrap();

    // 记录每页由哪个账号处理
    let handled: Mutex<HashMap<u32, String>> = Mutex::new(HashMap::new());
    let result = run_with_split(5, Duration::from_millis(0), |_client, account, page| {
        handled.lock().unwrap().insert(page, account.id.clone());
        Ok(serde_json::json!({"code": 0, "page": page}))
    }).unwrap();

    assert_eq!(result.pages.len(), 5, "应汇总 5 页结果");
    assert!(result.pages.iter().all(|p| p.is_some()), "每页都应有结果");
    let handled = handled.lock().unwrap();
    // 均匀轮转：页1→a, 页2→b, 页3→c, 页4→a, 页5→b
    assert_eq!(handled.get(&1).map(String::as_str), Some("a"));
    assert_eq!(handled.get(&2).map(String::as_str), Some("b"));
    assert_eq!(handled.get(&3).map(String::as_str), Some("c"));
    assert_eq!(handled.get(&4).map(String::as_str), Some("a"));
    assert_eq!(handled.get(&5).map(String::as_str), Some("b"));
    // 验证汇总顺序正确
    for (i, p) in result.pages.iter().enumerate() {
        assert_eq!(p.as_ref().unwrap()["page"], (i + 1) as u64);
    }

    fs::remove_dir_all(&dir).ok();
}

#[test]
fn split_falls_back_to_next_account_on_failure() {
    let _guard = ENV_LOCK.lock().unwrap();
    let dir = isolated_config_dir("fallback");
    #[cfg(unix)]
    std::env::set_var("XDG_CONFIG_HOME", &dir);

    // 账号 a 永远失败，b/c 正常
    let store = AccountStore {
        version: 6,
        active: "a".into(),
        accounts: vec![
            Account { id: "a".into(), name: "A".into(), token: "tok-a".into(), ..Default::default() },
            Account { id: "b".into(), name: "B".into(), token: "tok-b".into(), ..Default::default() },
        ],
        split: true,
        ..Default::default()
    };
    config::save_store(&store).unwrap();

    let result = run_with_split(2, Duration::from_millis(0), |_client, account, page| {
        if account.id == "a" {
            Ok(serde_json::json!({"code": -3000, "message": "风控"}))
        } else {
            Ok(serde_json::json!({"code": 0, "page": page}))
        }
    }).unwrap();

    assert_eq!(result.pages.len(), 2);
    assert!(result.pages.iter().all(|p| p.is_some()), "失败账号应顺位到 b 成功");
    assert!(result.log.iter().any(|l| l.contains("冷却并顺位")), "日志应记录顺位");
    // a 被冷却后，账号池里只剩 b，第一页顺位到 b，第二页主分配也是 b
    for (i, p) in result.pages.iter().enumerate() {
        assert_eq!(p.as_ref().unwrap()["page"], (i + 1) as u64);
    }

    // 验证 a 已进入冷却
    let after = config::load_store().unwrap();
    let a = after.accounts.iter().find(|x| x.id == "a").unwrap();
    assert!(AccountStore::is_account_cooling(a), "失败账号 a 应被冷却");

    fs::remove_dir_all(&dir).ok();
}

static ENV_LOCK: Mutex<()> = Mutex::new(());
