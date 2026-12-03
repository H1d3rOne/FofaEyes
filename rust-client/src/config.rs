//! 本地凭证配置：持久化保存 FOFA token / cookie。
//!
//! 存储位置（按平台标准配置目录，路径由 `config_path()` 决定）：
//! - Windows：`%APPDATA%\fofa-search\credentials.json`
//! - macOS / Linux：`$XDG_CONFIG_HOME/fofa-search/credentials.json`（默认 `~/.config/...`）
//!
//! 文件权限：Unix 上为 0600（仅当前用户可读）；Windows 由用户目录 ACL 保护。
//! 格式：v2 支持多账号；旧版单账号文件会自动迁移为「默认账号」。
//! 加载优先级：命令行参数 > 环境变量 FOFA_TOKEN/FOFA_COOKIE > 当前启用账号

use base64::Engine;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Default, Serialize, Deserialize, Clone)]
pub struct Credentials {
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub cookie: String,
}

#[derive(Debug, Default, Serialize, Deserialize, Clone)]
pub struct Account {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub cookie: String,
    /// 账号级浏览器指纹档位 ID（见 fingerprint::BrowserProfile）。
    /// 为空表示该账号未单独设置，回退到全局 profile，再回退内置默认档。
    #[serde(default)]
    pub profile: String,
    /// 路由冷却截止时间戳（Unix 秒）。0 或已过期表示可正常使用。
    /// 仅当全局 routing 开关开启时有意义。
    #[serde(default)]
    pub cooldown_until: u64,
    /// 额度状态：true 表示上次检测时额度已用完，路由会跳过该账号。
    /// 新账号默认 false（满额度）；状态在查询后刷新，跨月自动重置。
    #[serde(default)]
    pub quota_exhausted: bool,
    /// 额度状态对应的月份（YYYY-MM）。跨月时视为满额度并重置 quota_exhausted。
    #[serde(default)]
    pub quota_month: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AccountStore {
    #[serde(default = "default_version")]
    pub version: u8,
    #[serde(default)]
    pub active: String,
    #[serde(default)]
    pub accounts: Vec<Account>,
    /// 全局网络代理地址；为空表示不使用代理
    #[serde(default)]
    pub proxy: String,
    /// 全局浏览器指纹档位 ID；作为账号未单独设置时的兜底。为空使用内置默认档。
    #[serde(default)]
    pub profile: String,
    /// 账号路由开关：开启后查询失败/风控的账号进入冷却，自动切换到下一个可用账号。
    /// 与分流开关互斥，二者不能同时开启。
    #[serde(default)]
    pub routing: bool,
    /// 分流开关：开启后按页数把请求均匀分给每个账号，汇总结果；失败顺位到下一个账号。
    /// 与路由开关互斥，二者不能同时开启。
    #[serde(default)]
    pub split: bool,
    /// 冷却时长（秒）。账号报错或风控后被置入冷却的时长，默认 60 秒。
    #[serde(default = "default_cooldown_seconds")]
    pub cooldown_seconds: u64,
    /// 默认账号 ID：路由时优先使用；未设置时回退到 active。
    #[serde(default)]
    pub default_id: String,
}

fn default_version() -> u8 {
    6
}

fn default_cooldown_seconds() -> u64 {
    60
}

impl Default for AccountStore {
    fn default() -> Self {
        Self {
            version: 6,
            active: String::new(),
            accounts: Vec::new(),
            proxy: String::new(),
            profile: String::new(),
            routing: false,
            split: false,
            cooldown_seconds: default_cooldown_seconds(),
            default_id: String::new(),
        }
    }
}

impl AccountStore {
    pub fn active_account(&self) -> Option<&Account> {
        self.accounts.iter().find(|a| a.id == self.active)
    }

    pub fn active_account_mut(&mut self) -> Option<&mut Account> {
        let active = self.active.clone();
        self.accounts.iter_mut().find(|a| a.id == active)
    }

    pub fn active_credentials(&self) -> Credentials {
        self.active_account()
            .map(|a| Credentials {
                token: a.token.clone(),
                cookie: a.cookie.clone(),
            })
            .unwrap_or_default()
    }

    pub fn ensure_active(&mut self) -> &mut Account {
        if self.active_account().is_none() {
            let id = new_id();
            self.accounts.push(Account {
                id: id.clone(),
                name: "默认账号".to_string(),
                token: String::new(),
                cookie: String::new(),
                profile: String::new(),
                cooldown_until: 0,
                quota_exhausted: false,
                quota_month: String::new(),
            });
            self.active = id;
        }
        let active = self.active.clone();
        self.accounts
            .iter_mut()
            .find(|a| a.id == active)
            .expect("active account must exist")
    }

    /// 账号是否处于冷却期（cooldown_until 在未来）
    pub fn is_account_cooling(account: &Account) -> bool {
        if account.cooldown_until == 0 {
            return false;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        account.cooldown_until > now
    }

    /// 把账号置入冷却期（时长取 store.cooldown_seconds），并写回配置文件
    pub fn cool_down(&mut self, id: &str) -> Result<(), String> {
        let seconds = self.cooldown_seconds.max(1);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if let Some(account) = self.accounts.iter_mut().find(|a| a.id == id) {
            account.cooldown_until = now + seconds;
            save_store(self)?;
            Ok(())
        } else {
            Err(format!("账号不存在: {}", id))
        }
    }

    /// 清除账号冷却状态
    pub fn clear_cooldown(&mut self, id: &str) -> Result<(), String> {
        if let Some(account) = self.accounts.iter_mut().find(|a| a.id == id) {
            account.cooldown_until = 0;
            save_store(self)?;
            Ok(())
        } else {
            Err(format!("账号不存在: {}", id))
        }
    }

    /// 账号的额度是否用完（仅同月状态有效；跨月视为满额度自动重置）
    pub fn is_quota_exhausted(account: &Account) -> bool {
        if !account.quota_exhausted {
            return false;
        }
        // 状态是上个月的记录 → 本月视为满额度
        account.quota_month == current_month()
    }

    /// 刷新某账号的额度状态并写回配置
    pub fn update_quota(&mut self, id: &str, exhausted: bool) -> Result<(), String> {
        let month = current_month();
        if let Some(account) = self.accounts.iter_mut().find(|a| a.id == id) {
            account.quota_exhausted = exhausted;
            account.quota_month = month;
            save_store(self)?;
            Ok(())
        } else {
            Err(format!("账号不存在: {}", id))
        }
    }

    /// 设置默认账号（路由优先使用）
    pub fn set_default(&mut self, id: &str) -> Result<PathBuf, String> {
        if !self.accounts.iter().any(|a| a.id == id) {
            return Err(format!("账号不存在: {}", id));
        }
        self.default_id = id.to_string();
        save_store(self)
    }

    /// 清除默认账号设置
    pub fn clear_default(&mut self) -> Result<PathBuf, String> {
        self.default_id.clear();
        save_store(self)
    }

    /// 默认账号是否有效存在
    pub fn has_default(&self) -> bool {
        !self.default_id.is_empty()
            && self.accounts.iter().any(|a| a.id == self.default_id)
    }

    /// 路由候选账号顺序：默认账号 > 当前 active > 其余，去重后按配置顺序排列。
    /// 过滤条件：有 token、不在冷却期、额度未用完（账号池可含任意多个账号）。
    pub fn route_candidates(&self) -> Vec<Account> {
        let mut ordered: Vec<Account> = Vec::new();
        let mut pushed = std::collections::HashSet::new();
        // 1. 默认账号优先
        if let Some(default) = self.accounts.iter().find(|a| a.id == self.default_id) {
            ordered.push(default.clone());
            pushed.insert(default.id.clone());
        }
        // 2. 当前 active
        if let Some(active) = self.active_account() {
            if pushed.insert(active.id.clone()) {
                ordered.push(active.clone());
            }
        }
        // 3. 其余账号按配置顺序
        for account in &self.accounts {
            if pushed.insert(account.id.clone()) {
                ordered.push(account.clone());
            }
        }
        ordered
            .into_iter()
            .filter(|a| {
                !a.token.trim().is_empty()
                    && !Self::is_account_cooling(a)
                    && !Self::is_quota_exhausted(a)
            })
            .collect()
    }

    /// 当前账号生效的指纹档位 ID：账号级优先，为空回退全局 profile。
    ///
    /// 注意这里只做「配置解析」，不校验 ID 是否合法（由 `BrowserProfile::from_id` 兜底）。
    pub fn effective_profile(&self) -> String {
        let account_profile = self
            .active_account()
            .map(|a| a.profile.trim())
            .unwrap_or("");
        if !account_profile.is_empty() {
            return account_profile.to_string();
        }
        self.profile.trim().to_string()
    }
}

fn new_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("acct_{}", nanos)
}

/// 当前月份字符串（YYYY-MM，UTC），用于额度状态跨月自动重置
pub fn current_month() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    // Unix 秒转 UTC 日历：days -> (year, month, day)，用 Howard Hinnant 算法
    let days = (secs / 86400) as i64;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if month <= 2 { 1 } else { 0 };
    format!("{:04}-{:02}", year, month)
}

/// 配置目录名（各平台通用）
const APP_DIR: &str = "fofa-search";
/// 配置文件名
const FILE_NAME: &str = "credentials.json";

/// 各平台的标准用户配置根目录。
///
/// - Windows：`%APPDATA%`（`C:\Users\<name>\AppData\Roaming`），
///   回退 `USERPROFILE\.config`（兼容 Git Bash / MSYS 环境）
/// - macOS / Linux：`$XDG_CONFIG_HOME`，回退 `~/.config`
///
/// 注意：Windows 上 `HOME` 通常未设置（只有 `USERPROFILE`），
/// 且路径分隔符是 `\`，因此一律用 `PathBuf::join` 拼接，不手写 `/`。
fn config_root() -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        if let Ok(appdata) = env::var("APPDATA") {
            if !appdata.trim().is_empty() {
                return Ok(PathBuf::from(appdata));
            }
        }
        if let Ok(profile) = env::var("USERPROFILE") {
            if !profile.trim().is_empty() {
                return Ok(PathBuf::from(profile).join(".config"));
            }
        }
        Err("无法确定用户配置目录（APPDATA / USERPROFILE 均未设置）".to_string())
    }

    #[cfg(not(windows))]
    {
        if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
            if !xdg.trim().is_empty() {
                return Ok(PathBuf::from(xdg));
            }
        }
        let home = env::var("HOME")
            .map_err(|_| "无法确定用户主目录（HOME 未设置）".to_string())?;
        if home.trim().is_empty() {
            return Err("用户主目录为空（HOME 设置为空）".to_string());
        }
        Ok(PathBuf::from(home).join(".config"))
    }
}

/// 配置文件路径（按平台选择标准配置目录）
pub fn config_path() -> Result<PathBuf, String> {
    Ok(config_root()?.join(APP_DIR).join(FILE_NAME))
}

/// 旧版固定路径 `~/.config/fofa-search/credentials.json`。
///
/// Windows 早期版本（以及从 macOS 迁移过来的配置）可能留在这里，
/// 首次读取时若新路径不存在会自动迁移，避免用户重填 token。
fn legacy_config_path() -> Option<PathBuf> {
    let home = env::var("HOME").or_else(|_| env::var("USERPROFILE")).ok()?;
    if home.trim().is_empty() {
        return None;
    }
    let legacy = PathBuf::from(home).join(".config").join(APP_DIR).join(FILE_NAME);
    Some(legacy)
}

/// 若新路径不存在但旧路径存在，把旧配置搬到新路径。
/// 只复制不删除，保留原文件以免回退到旧版本时丢配置。
fn migrate_legacy_config(target: &std::path::Path) -> Option<PathBuf> {
    if target.exists() {
        return None;
    }
    let legacy = legacy_config_path()?;
    if !legacy.exists() || legacy == target {
        return None;
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).ok()?;
    }
    fs::copy(&legacy, target).ok()?;
    set_private_perm(target);
    Some(legacy)
}

/// 强制路由与分流互斥：若两者同时开启，以路由为准关闭分流。
pub fn enforce_exclusive(store: &mut AccountStore) {
    if store.routing && store.split {
        store.split = false;
    }
}

/// 读取完整账号库；文件不存在时返回空账号库
pub fn load_store() -> Result<AccountStore, String> {
    let path = config_path()?;
    // 其他平台的旧路径可能留有配置，首次读取时自动迁移
    migrate_legacy_config(&path);
    if !path.exists() {
        return Ok(AccountStore::default());
    }
    let text = fs::read_to_string(&path)
        .map_err(|e| format!("读取凭证文件 {} 失败: {}", path.display(), e))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("解析凭证文件 {} 失败: {}", path.display(), e))?;

    // 兼容旧版 {"token": "...", "cookie": "..."}
    if value.get("accounts").is_none() {
        let token = value.get("token").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let cookie = value.get("cookie").and_then(|v| v.as_str()).unwrap_or("").to_string();
        return Ok(AccountStore {
            version: 6,
            active: "default".to_string(),
            accounts: vec![Account {
                id: "default".to_string(),
                name: "默认账号".to_string(),
                token,
                cookie,
                profile: String::new(),
                cooldown_until: 0,
                quota_exhausted: false,
                quota_month: String::new(),
            }],
            proxy: String::new(),
            profile: String::new(),
            routing: false,
            split: false,
            cooldown_seconds: default_cooldown_seconds(),
            default_id: String::new(),
        });
    }

    let mut store: AccountStore =
        serde_json::from_value(value).map_err(|e| format!("解析账号配置失败: {}", e))?;
    store.version = 6;
    if store.cooldown_seconds == 0 {
        store.cooldown_seconds = default_cooldown_seconds();
    }
    enforce_exclusive(&mut store);
    Ok(store)
}

/// 原子写入账号库（权限 0600）
pub fn save_store(store: &AccountStore) -> Result<PathBuf, String> {
    let path = config_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {}", e))?;
    }
    let json = serde_json::to_string_pretty(store)
        .map_err(|e| format!("序列化凭证失败: {}", e))?;

    let tmp = path.with_extension("json.tmp");
    {
        let mut file = fs::File::create(&tmp).map_err(|e| format!("创建临时文件失败: {}", e))?;
        file.write_all(json.as_bytes()).map_err(|e| format!("写入凭证失败: {}", e))?;
        file.flush().ok();
    }
    set_private_perm(&tmp);
    fs::rename(&tmp, &path).map_err(|e| format!("重命名凭证文件失败: {}", e))?;
    set_private_perm(&path);
    Ok(path)
}

/// 读取当前启用账号的凭证（CLI 与 GUI 共用）
pub fn load() -> Result<Credentials, String> {
    Ok(load_store()?.active_credentials())
}

/// 保存凭证到当前启用账号
pub fn save(creds: &Credentials) -> Result<PathBuf, String> {
    let mut store = load_store()?;
    {
        let active = store.ensure_active();
        active.token = creds.token.clone();
        active.cookie = creds.cookie.clone();
    }
    save_store(&store)
}

/// 清空当前启用账号的凭证；没有账号时删除配置文件
pub fn clear() -> Result<Option<PathBuf>, String> {
    let mut store = load_store()?;
    if store.accounts.is_empty() {
        let path = config_path()?;
        if path.exists() {
            fs::remove_file(&path).map_err(|e| format!("删除凭证文件失败: {}", e))?;
        }
        return Ok(Some(path));
    }
    if let Some(active) = store.active_account_mut() {
        active.token.clear();
        active.cookie.clear();
    }
    let path = save_store(&store)?;
    Ok(Some(path))
}

/// 读取全局网络代理地址
pub fn load_proxy() -> Result<String, String> {
    Ok(load_store()?.proxy)
}

/// 保存全局网络代理地址；传空字符串表示关闭代理
pub fn save_proxy(proxy: &str) -> Result<PathBuf, String> {
    let mut store = load_store()?;
    store.proxy = proxy.trim().to_string();
    save_store(&store)
}

/// 读取全局浏览器指纹档位 ID（空表示账号未设置时用默认档）
pub fn load_profile() -> Result<String, String> {
    Ok(load_store()?.profile)
}

/// 保存全局浏览器指纹档位（兜底档）；传空字符串表示使用默认档
pub fn save_profile(profile: &str) -> Result<PathBuf, String> {
    let mut store = load_store()?;
    store.profile = profile.trim().to_string();
    save_store(&store)
}

/// 读取路由开关
pub fn load_routing() -> Result<bool, String> {
    Ok(load_store()?.routing)
}

/// 保存路由开关。开启路由时自动关闭分流（互斥）。
pub fn save_routing(enabled: bool) -> Result<PathBuf, String> {
    let mut store = load_store()?;
    store.routing = enabled;
    if enabled {
        store.split = false;
    }
    save_store(&store)
}

/// 读取分流开关
pub fn load_split() -> Result<bool, String> {
    Ok(load_store()?.split)
}

/// 保存分流开关。开启分流时自动关闭路由（互斥）。
pub fn save_split(enabled: bool) -> Result<PathBuf, String> {
    let mut store = load_store()?;
    store.split = enabled;
    if enabled {
        store.routing = false;
    }
    save_store(&store)
}

/// 读取冷却时长（秒）
pub fn load_cooldown_seconds() -> Result<u64, String> {
    Ok(load_store()?.cooldown_seconds)
}

/// 保存冷却时长（秒）；传 0 时回退默认值 60
pub fn save_cooldown_seconds(seconds: u64) -> Result<PathBuf, String> {
    let mut store = load_store()?;
    store.cooldown_seconds = if seconds == 0 { default_cooldown_seconds() } else { seconds };
    save_store(&store)
}

/// 读取当前账号实际生效的指纹档位：账号级 > 全局 > 空（调用方用默认档）
pub fn load_effective_profile() -> Result<String, String> {
    Ok(load_store()?.effective_profile())
}

/// 读取某个账号的指纹档位（不含兜底）；账号不存在返回错误
pub fn load_account_profile(id: &str) -> Result<String, String> {
    let store = load_store()?;
    store
        .accounts
        .iter()
        .find(|a| a.id == id)
        .map(|a| a.profile.clone())
        .ok_or_else(|| format!("账号不存在: {}", id))
}

/// 保存当前账号的指纹档位；传空字符串表示清除账号级设置（回退全局/默认）
pub fn save_active_account_profile(profile: &str) -> Result<PathBuf, String> {
    let mut store = load_store()?;
    store.ensure_active().profile = profile.trim().to_string();
    save_store(&store)
}

/// 保存指定账号的指纹档位；传空字符串表示清除该账号的独立设置
pub fn save_account_profile(id: &str, profile: &str) -> Result<PathBuf, String> {
    let mut store = load_store()?;
    let account = store
        .accounts
        .iter_mut()
        .find(|a| a.id == id)
        .ok_or_else(|| format!("账号不存在: {}", id))?;
    account.profile = profile.trim().to_string();
    save_store(&store)
}

/// 脱敏显示：用户名/ID 部分可见，其余用 * 代替
pub fn mask(s: &str) -> String {
    if s.is_empty() {
        return "（未设置）".to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    if n <= 12 {
        return format!("{}…{} ({} 字符)", chars.first().unwrap(), chars.last().unwrap(), n);
    }
    let head: String = chars[..6].iter().collect();
    let tail: String = chars[n - 4..].iter().collect();
    format!("{}…{} ({} 字符)", head, tail, n)
}

/// 从 JWT 中提取用户名（payload 里的 username 字段）
pub fn jwt_username(token: &str) -> Option<String> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() < 2 {
        return None;
    }
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(parts[1])
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(parts[1]))
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&payload).ok()?;
    value.get("username")?.as_str().map(|s| s.to_string())
}

/// 设置 Unix 文件权限为 0600
#[cfg(unix)]
fn set_private_perm(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn set_private_perm(_path: &std::path::Path) {}

/// 按优先级解析 token：命令行 > 环境变量 > 当前账号
pub fn resolve_token(cli: Option<String>, file: &Credentials) -> Option<String> {
    let non_empty = |s: String| if s.is_empty() { None } else { Some(s) };
    cli.and_then(non_empty)
        .or_else(|| env::var("FOFA_TOKEN").ok().and_then(non_empty))
        .or_else(|| non_empty(file.token.clone()))
}

/// 按优先级解析 cookie：环境变量 > 当前账号
pub fn resolve_cookie(file: &Credentials) -> Option<String> {
    let non_empty = |s: String| if s.is_empty() { None } else { Some(s) };
    env::var("FOFA_COOKIE").ok().and_then(non_empty)
        .or_else(|| non_empty(file.cookie.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_without_profile_field_deserializes() {
        // 旧配置文件没有 profile 字段，靠 serde(default) 兜底
        let json = r#"{"version":3,"active":"a","proxy":"","accounts":[{"id":"a","name":"n","token":"","cookie":""}]}"#;
        let store: AccountStore = serde_json::from_str(json).unwrap();
        assert!(store.profile.is_empty());
        assert_eq!(store.active_credentials().token, "");
    }

    #[test]
    fn account_profile_falls_back_to_global_then_empty() {
        let store: AccountStore = serde_json::from_str(
            r#"{"version":3,"active":"a","profile":"chrome131","accounts":[
                {"id":"a","name":"A","token":"","cookie":"","profile":"firefox151"},
                {"id":"b","name":"B","token":"","cookie":""}
            ]}"#,
        )
        .unwrap();
        // 当前账号 a 有独立档位 → 优先
        assert_eq!(store.effective_profile(), "firefox151");

        // 切到账号 b，无独立档位 → 回退全局
        let mut store_b: AccountStore = serde_json::from_str(
            r#"{"version":3,"active":"b","profile":"chrome131","accounts":[
                {"id":"a","name":"A","token":"","cookie":"","profile":"firefox151"},
                {"id":"b","name":"B","token":"","cookie":""}
            ]}"#,
        )
        .unwrap();
        assert_eq!(store_b.effective_profile(), "chrome131");

        // 全局也为空 → 空字符串（调用方用内置默认档）
        store_b.profile.clear();
        assert_eq!(store_b.effective_profile(), "");
    }

    #[test]
    fn old_account_without_profile_deserializes() {
        let store: AccountStore = serde_json::from_str(
            r#"{"version":3,"active":"a","accounts":[{"id":"a","name":"n","token":"","cookie":""}]}"#,
        )
        .unwrap();
        assert!(store.active_account().unwrap().profile.is_empty());
    }

    #[test]
    fn mask_hides_middle() {
        assert_eq!(mask(""), "（未设置）");
        assert!(mask("abcdefghijklmnop").contains('…'));
    }

    #[test]
    fn v3_config_gets_routing_defaults() {
        // 旧版 v3 配置（无 routing / cooldown_seconds / cooldown_until）应能反序列化并填默认值
        let json = r#"{"version":3,"active":"a","accounts":[
            {"id":"a","name":"A","token":"tok","cookie":""},
            {"id":"b","name":"B","token":"","cookie":""}
        ]}"#;
        let store: AccountStore = serde_json::from_str(json).unwrap();
        assert!(!store.routing);
        assert!(!store.split);
        assert_eq!(store.cooldown_seconds, 60);
        assert_eq!(store.accounts[0].cooldown_until, 0);
    }

    #[test]
    fn routing_and_split_are_mutually_exclusive_on_load() {
        // 损坏配置里两个开关都为 true 时，加载后只保留路由
        let json = r#"{"version":6,"active":"a","routing":true,"split":true,"accounts":[
            {"id":"a","name":"A","token":"tok"}
        ]}"#;
        let mut store: AccountStore = serde_json::from_str(json).unwrap();
        assert!(store.routing);
        assert!(store.split, "反序列化的原始值应保留两个开关");
        enforce_exclusive(&mut store);
        assert!(store.routing);
        assert!(!store.split, "互斥处理后分流应被关闭");
    }

    #[test]
    fn route_candidates_prefers_active_and_skips_cooling_or_no_token() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let store = AccountStore {
            version: 6,
            active: "b".to_string(),
            default_id: "a".to_string(),
            accounts: vec![
                Account { id: "a".into(), name: "A".into(), token: "tok-a".into(), ..Default::default() },
                Account { id: "b".into(), name: "B".into(), token: "tok-b".into(), ..Default::default() },
                Account { id: "c".into(), name: "C".into(), token: "tok-c".into(), cooldown_until: now + 60, ..Default::default() },
                Account { id: "d".into(), name: "D".into(), token: "".into(), ..Default::default() },
            ],
            proxy: "".into(),
            profile: "".into(),
            routing: true,
            split: false,
            cooldown_seconds: 60,
        };
        let candidates = store.route_candidates();
        let ids: Vec<&str> = candidates.iter().map(|a| a.id.as_str()).collect();
        // default=a 排第一，active=b 次之；c 冷却中、d 无 token 都被跳过
        assert_eq!(ids, vec!["a", "b"]);
    }

    #[test]
    fn route_candidates_skips_quota_exhausted_this_month() {
        let month = current_month();
        let store = AccountStore {
            version: 6,
            active: "a".into(),
            accounts: vec![
                Account { id: "a".into(), token: "tok-a".into(), quota_exhausted: true, quota_month: month.clone(), ..Default::default() },
                Account { id: "b".into(), token: "tok-b".into(), quota_exhausted: true, quota_month: "2020-01".into(), ..Default::default() },
                Account { id: "c".into(), token: "tok-c".into(), ..Default::default() },
            ],
            ..Default::default()
        };
        let candidates = store.route_candidates();
        let ids: Vec<&str> = candidates.iter().map(|a| a.id.as_str()).collect();
        // a 本月额度用完被跳过；b 是旧月份记录视为满额度；c 正常
        assert_eq!(ids, vec!["b", "c"]);
    }

    #[test]
    fn is_account_cooling_checks_future_timestamp() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let cooling = Account { cooldown_until: now + 60, ..Default::default() };
        let expired = Account { cooldown_until: now - 1, ..Default::default() };
        assert!(AccountStore::is_account_cooling(&cooling));
        assert!(!AccountStore::is_account_cooling(&expired));
    }

    #[test]
    fn config_path_uses_platform_dir_and_native_separator() {
        let path = config_path().expect("config_path");
        assert!(path.ends_with(FILE_NAME), "{}", path.display());
        // 必须位于名为 fofa-search 的目录下，且用平台原生分隔符
        let parent = path.parent().expect("parent").file_name().unwrap();
        assert_eq!(parent, APP_DIR);
        let text = path.to_string_lossy().to_string();
        #[cfg(windows)]
        assert!(text.contains('\\'), "Windows 路径应使用反斜杠: {}", text);
        #[cfg(not(windows))]
        assert!(text.contains('/'), "Unix 路径应使用斜杠: {}", text);
    }

    #[test]
    fn config_path_is_absolute() {
        let path = config_path().expect("config_path");
        assert!(path.is_absolute(), "配置路径必须是绝对路径: {}", path.display());
    }
}
