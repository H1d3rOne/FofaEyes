//! FofaEyes Rust 客户端
//!
//! 用法：
//!   fofa-search config set-token '<JWT>'        # 保存凭证到本地配置
//!   fofa-search config set-cookie '<Cookie>'    # 保存完整 Cookie（可选）
//!   fofa-search config show                     # 查看凭证（脱敏）
//!   fofa-search config clear                    # 清空凭证
//!   fofa-search config path                     # 显示配置文件路径
//!   fofa-search -q 'app="nginx"' -p 1 -s 10     # 搜索结果列表
//!   fofa-search -i                              # 交互模式

use fofa_search::client::{extract_items, extract_total, FofaClient};
use fofa_search::config::{self, AccountStore, Credentials};
use fofa_search::fingerprint::BrowserProfile;
use fofa_search::signer::Signer;
use serde_json::Value;
use std::env;
use std::io::{self, Write};
use std::path::PathBuf;

const DEFAULT_QUERY: &str = "app=\"nginx\"";

struct Args {
    query: String,
    page: u32,
    size: u32,
    filter_type: Option<String>,
    filter_start_time: Option<String>,
    filter_end_time: Option<String>,
    interactive: bool,
    json: bool,
    key_path: Option<PathBuf>,
    base: Option<String>,
    lang: Option<String>,
    token: Option<String>,
    cookie: Option<String>,
    profile: Option<String>,
    verify_sign: bool,
}

/// 解析搜索参数（跳过第一个 config 子命令的情况由 main 处理）
fn parse_args(argv: &[String]) -> Result<Args, String> {
    let mut a = Args {
        query: DEFAULT_QUERY.to_string(),
        page: 1,
        size: 10,
        filter_type: None,
        filter_start_time: None,
        filter_end_time: None,
        interactive: false,
        json: false,
        key_path: None,
        base: None,
        lang: None,
        token: None,
        cookie: None,
        profile: None,
        verify_sign: false,
    };
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        let mut next = || -> Result<String, String> {
            i += 1;
            argv.get(i).cloned().ok_or_else(|| format!("参数 {} 缺少值", arg))
        };
        match arg.as_str() {
            "-q" | "--query" => a.query = next()?,
            "-p" | "--page" => a.page = next()?.parse().map_err(|_| "page 必须是数字".to_string())?,
            "-s" | "--size" => a.size = next()?.parse().map_err(|_| "size 必须是数字".to_string())?,
            "-f" | "--filter" => a.filter_type = Some(next()?),
            "--filter-start" => a.filter_start_time = Some(next()?),
            "--filter-end" => a.filter_end_time = Some(next()?),
            "-i" | "--interactive" => a.interactive = true,
            "--json" => a.json = true,
            "--key" => a.key_path = Some(PathBuf::from(next()?)),
            "--base" => a.base = Some(next()?),
            "--lang" => a.lang = Some(next()?),
            "--token" => a.token = Some(next()?),
            "--cookie" => a.cookie = Some(next()?),
            "--profile" => a.profile = Some(next()?),
            "--profiles" => {
                for p in BrowserProfile::ALL {
                    println!("{:<12} {}", p.id(), p.label());
                }
                std::process::exit(0);
            }
            "--verify-sign" => a.verify_sign = true,
            "-h" | "--help" => {
                print_help();
                std::process::exit(0);
            }
            _ => return Err(format!("未知参数: {}", arg)),
        }
        i += 1;
    }
    if (a.filter_start_time.is_some() || a.filter_end_time.is_some()) && a.filter_type.is_none() {
        a.filter_type = Some("custom".to_string());
    }
    Ok(a)
}

fn print_help() {
    println!("FofaEyes Rust 客户端\n\
        用法:\n\
          fofa-search [搜索选项]\n\
          fofa-search config <子命令> [参数]\n\
        \n\
        搜索选项:\n\
          -q, --query <语法>     FOFA 搜索语法（默认 app=\"nginx\"）\n\
          -p, --page <n>         页码，默认 1\n\
          -s, --size <n>         每页条数（10/20/30/40/50），默认 10\n\
          -f, --filter <type>    时间过滤：all/last_year/last_month/last_week/half_year/custom\n\
          --filter-start <date>  自定义开始日期 YYYY-MM-DD（自动启用 custom）\n\
          --filter-end <date>    自定义结束日期 YYYY-MM-DD（自动启用 custom）\n\
          -i, --interactive      交互式模式\n\
          --json                 输出原始 JSON\n\
          --key <path>           签名密钥路径（默认项目根目录 signing_key.pem）\n\
          --base <url>           API 根地址\n\
          --lang <lang>          语言，默认 zh-CN\n\
          --token <jwt>          FOFA token（临时覆盖，优先级最高）\n\
          --cookie <str>         FOFA Cookie（临时覆盖）\n\
          --profile <id>         浏览器指纹档位（默认 chrome136），--profiles 可列出全部\n\
          --profiles             列出可选指纹档位后退出\n\
          --verify-sign          自检：验证 RSA 签名是否正确\n\
        \n\
        凭证配置（持久化到用户配置目录下的 fofa-search/credentials.json）:\n\
          config set-token <jwt>      保存 token\n\
          config set-cookie <cookie>  保存完整 Cookie（可选）\n\
          config show                 查看已保存凭证（脱敏）\n\
          config clear                清空凭证\n\
          config path                 显示配置文件路径\n\
          config status               列出账号状态（可用/额度用完/冷却）\n\
          config default [id|clear]   查看/设置默认账号\n\
          config routing on|off       账号路由开关（与分流互斥）\n\
          config split on|off         账号分流开关（与路由互斥）\n\
          config cooldown <秒>        冷却时长\n\
          config clear-cooldown [id]  解除账号冷却\n\
        \n\
        优先级: 命令行参数 > 环境变量 FOFA_TOKEN/FOFA_COOKIE > 配置文件");
}

/// 处理 config 子命令，返回 true 表示已处理（无需继续搜索）
fn handle_config(args: &[String]) -> Result<bool, String> {
    if args.first().map(|s| s.as_str()) != Some("config") {
        return Ok(false);
    }
    let sub = args.get(1).map(|s| s.as_str()).unwrap_or("show");
    match sub {
        "set-token" => {
            let token = args.get(2)
                .ok_or_else(|| "用法: config set-token <JWT>".to_string())?
                .trim().to_string();
            if token.is_empty() {
                return Err("token 不能为空".to_string());
            }
            let mut creds = config::load()?;
            creds.token = token.clone();
            let path = config::save(&creds)?;
            let user = config::jwt_username(&token).unwrap_or_else(|| "未知".to_string());
            println!("✅ token 已保存: {}", path.display());
            println!("   用户: {}", user);
            println!("   {}", config::mask(&token));
        }
        "set-cookie" => {
            let cookie = args.get(2)
                .ok_or_else(|| "用法: config set-cookie <Cookie>".to_string())?
                .trim().to_string();
            if cookie.is_empty() {
                return Err("cookie 不能为空".to_string());
            }
            let mut creds = config::load()?;
            creds.cookie = cookie.clone();
            let path = config::save(&creds)?;
            println!("✅ Cookie 已保存: {}", path.display());
            println!("   {}", config::mask(&cookie));
        }
        "show" => {
            let creds = config::load()?;
            let path = config::config_path()?;
            println!("配置文件: {}", path.display());
            if path.exists() {
                // 权限位只在 Unix 上有意义；Windows 用 ACL，没有对应的八进制表示。
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Ok(meta) = std::fs::metadata(&path) {
                        println!("权限: {:o}", meta.permissions().mode() & 0o777);
                    }
                }
            }
            println!("token : {}", config::mask(&creds.token));
            println!("cookie: {}", config::mask(&creds.cookie));
            if !creds.token.is_empty() {
                if let Some(u) = config::jwt_username(&creds.token) {
                    println!("token 用户: {}", u);
                }
            }
        }
        "clear" => {
            match config::clear()? {
                Some(p) => println!("✅ 凭证已清空: {}", p.display()),
                None => println!("无凭证文件，无需清空"),
            }
        }
        "path" => {
            println!("{}", config::config_path()?.display());
        }
        "routing" => {
            let action = args.get(2).map(|s| s.as_str()).unwrap_or("show");
            match action {
                "on" | "off" => {
                    let enabled = action == "on";
                    config::save_routing(enabled)?;
                    println!("✅ 账号路由已{}", if enabled { "开启" } else { "关闭" });
                    if enabled {
                        println!("   查询失败或风控的账号将自动进入冷却并切换到下一个账号");
                    }
                }
                _ => {
                    let store = config::load_store()?;
                    println!("账号路由: {}", if store.routing { "开启" } else { "关闭" });
                    println!("账号分流: {}", if store.split { "开启" } else { "关闭" });
                    println!("冷却时长: {} 秒", store.cooldown_seconds);
                    println!("账号数: {}", store.accounts.len());
                }
            }
        }
        "split" => {
            let action = args.get(2).map(|s| s.as_str()).unwrap_or("show");
            match action {
                "on" | "off" => {
                    let enabled = action == "on";
                    config::save_split(enabled)?;
                    println!("✅ 账号分流已{}", if enabled { "开启" } else { "关闭" });
                    if enabled {
                        println!("   批量查询时按页数均匀分给各账号，汇总结果；失败顺位到其他账号（路由已自动关闭）");
                    }
                }
                _ => {
                    let store = config::load_store()?;
                    println!("账号分流: {}", if store.split { "开启" } else { "关闭" });
                    println!("账号路由: {}", if store.routing { "开启" } else { "关闭" });
                    println!("账号数: {}", store.accounts.len());
                }
            }
        }
        "cooldown" => {
            let seconds: u64 = args.get(2)
                .ok_or_else(|| "用法: config cooldown <秒>".to_string())?
                .parse()
                .map_err(|_| "冷却时长必须是正整数秒".to_string())?;
            config::save_cooldown_seconds(seconds)?;
            println!("✅ 冷却时长已设为 {} 秒", config::load_cooldown_seconds()?);
        }
        "clear-cooldown" => {
            let mut store = config::load_store()?;
            match args.get(2) {
                Some(id) => {
                    store.clear_cooldown(id)?;
                    println!("✅ 账号 {} 冷却已解除", id);
                }
                None => {
                    for account in &mut store.accounts {
                        account.cooldown_until = 0;
                    }
                    config::save_store(&store)?;
                    println!("✅ 所有账号冷却已解除");
                }
            }
        }
        "default" => {
            let mut store = config::load_store()?;
            match args.get(2).map(|s| s.as_str()) {
                Some("clear") => {
                    store.clear_default()?;
                    println!("✅ 已清除默认账号");
                }
                Some(id) => {
                    store.set_default(id)?;
                    let name = store.accounts.iter().find(|a| a.id == id)
                        .map(|a| a.name.clone()).unwrap_or_default();
                    println!("✅ 已设默认账号: {} ({})", name, id);
                }
                None => {
                    println!("默认账号: {}", if store.default_id.is_empty() {
                        "未设置（按当前账号优先）".to_string()
                    } else {
                        store.accounts.iter().find(|a| a.id == store.default_id)
                            .map(|a| format!("{} ({})", a.name, a.id))
                            .unwrap_or_else(|| store.default_id.clone())
                    });
                }
            }
        }
        "status" => {
            let store = config::load_store()?;
            println!("{:<20} {:<12} {:<10} {:<10} {}", "账号", "状态", "默认", "当前", "ID");
            for account in &store.accounts {
                let status = if !account.token.trim().is_empty() && !AccountStore::is_account_cooling(account) && !AccountStore::is_quota_exhausted(account) {
                    "可用"
                } else if AccountStore::is_quota_exhausted(account) {
                    "额度用完"
                } else if AccountStore::is_account_cooling(account) {
                    "冷却中"
                } else {
                    "无凭证"
                };
                println!("{:<20} {:<12} {:<10} {:<10} {}",
                    trunc(&account.name, 18), status,
                    if account.id == store.default_id { "是" } else { "-" },
                    if account.id == store.active { "是" } else { "-" },
                    account.id);
            }
        }
        _ => return Err(format!("未知 config 子命令: {}（可用: set-token/set-cookie/show/clear/path/routing/split/cooldown/clear-cooldown/default/status）", sub)),
    }
    Ok(true)
}

/// 默认密钥路径。
///
/// 注意：`CARGO_MANIFEST_DIR` 是**编译期**常量，指向构建机上的源码目录。
/// 用户从发布包运行 CLI 时该目录通常不存在，此时由调用方回退到内置密钥，
/// 不要把这个路径当成运行时一定可访问的相对路径。
fn default_key_path() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap_or(&manifest).join("signing_key.pem")
}

/// 加载签名器：优先用磁盘上的密钥（便于自定义），找不到时回退到内置密钥。
///
/// 这样 CLI 打包后脱离源码目录也能运行，与 GUI 的行为一致。
fn load_signer(explicit: Option<&PathBuf>) -> Result<Signer, String> {
    if let Some(path) = explicit {
        return Signer::from_pem(path);
    }
    let fallback = default_key_path();
    if fallback.exists() {
        return Signer::from_pem(&fallback);
    }
    fofa_search::default_signer()
}

fn field(v: &Value, name: &str) -> String {
    v.get(name)
        .map(|x| match x {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => String::new(),
        })
        .unwrap_or_default()
}

fn trunc(s: &str, max: usize) -> String {
    let count = s.chars().count();
    if count <= max {
        s.to_string()
    } else {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{}…", cut)
    }
}

fn width(s: &str) -> usize {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

fn pad(s: &str, w: usize) -> String {
    let cur = width(s);
    if cur >= w {
        s.to_string()
    } else {
        format!("{}{}", s, " ".repeat(w - cur))
    }
}

fn print_table(items: &[Value], total: Option<u64>) {
    if items.is_empty() {
        println!("（没有结果）");
        return;
    }
    let headers = ["#", "Host", "IP:端口", "协议", "标题", "地区"];
    let rows: Vec<Vec<String>> = items
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let ip = field(v, "ip");
            let port = field(v, "port");
            let ipport = if port.is_empty() { ip.clone() } else { format!("{}:{}", ip, port) };
            let country = field(v, "country");
            let city = field(v, "city");
            let region = match (country.is_empty(), city.is_empty()) {
                (false, false) => format!("{}/{}", country, city),
                (false, true) => country,
                _ => city,
            };
            vec![
                (i + 1).to_string(),
                trunc(&field(v, "host"), 34),
                trunc(&ipport, 22),
                trunc(&field(v, "protocol"), 10),
                trunc(&field(v, "title"), 32),
                trunc(&region, 16),
            ]
        })
        .collect();
    let mut widths = vec![0usize; headers.len()];
    for (j, h) in headers.iter().enumerate() {
        widths[j] = width(h);
    }
    for row in &rows {
        for (j, cell) in row.iter().enumerate() {
            widths[j] = widths[j].max(width(cell));
        }
    }
    let sep = widths.iter().map(|w| "-".repeat(*w)).collect::<Vec<_>>().join("-+-");
    println!("{}", headers.iter().enumerate().map(|(j, h)| pad(h, widths[j])).collect::<Vec<_>>().join(" | "));
    println!("{}", sep);
    for row in &rows {
        println!("{}", row.iter().enumerate().map(|(j, c)| pad(c, widths[j])).collect::<Vec<_>>().join(" | "));
    }
    if let Some(t) = total {
        println!("\n本页 {} 条，总计 {} 条", items.len(), t);
    } else {
        println!("\n本页 {} 条", items.len());
    }
}

fn do_search(
    client: &FofaClient,
    args: &Args,
    query: &str,
    page: u32,
    routed: Option<fofa_search::router::RouteResult<serde_json::Value>>,
) -> Result<(), String> {
    let (resp, profile_id, account_label) = if let Some(r) = routed {
        let resp = r.value.ok_or_else(|| {
            format!("所有账号均不可用或处于冷却，路由日志: {}", r.log.join(" | "))
        })?;
        // 打印路由日志（除最后一行成功信息外）
        for line in &r.log {
            println!("  {}", line);
        }
        (resp, r.profile, format!("账号 {}", r.account_name))
    } else {
        let resp = client.search_with_time(
            query,
            args.filter_type.as_deref(),
            args.filter_start_time.as_deref(),
            args.filter_end_time.as_deref(),
            page,
            args.size,
        )?;
        (resp, client.profile().to_string(), String::new())
    };
    if args.json {
        println!("{}", serde_json::to_string_pretty(&resp).unwrap_or_default());
        return Ok(());
    }
    if let Some(code) = resp.get("code").and_then(|v| v.as_i64()) {
        if code != 0 {
            let msg = resp.get("message").and_then(|v| v.as_str()).unwrap_or("未知错误");
            return Err(format!("API 错误 {}: {}", code, msg));
        }
    }
    let items = extract_items(&resp);
    println!("查询: {}  |  页码: {}  |  每页: {}", query, page, args.size);
    if !account_label.is_empty() {
        println!("路由: {}", account_label);
    }
    println!("指纹: {}", fofa_search::fingerprint::describe(&profile_id));
    if let Some(ft) = &args.filter_type {
        println!("时间过滤: {}", ft);
    }
    if let Some(s) = &args.filter_start_time {
        println!("开始时间: {}", s);
    }
    if let Some(e) = &args.filter_end_time {
        println!("结束时间: {}", e);
    }
    println!();
    print_table(&items, extract_total(&resp));
    Ok(())
}

fn interactive(
    client: &FofaClient,
    args: &Args,
    query: &str,
    routing_enabled: bool,
    signer: fofa_search::signer::Signer,
) -> Result<(), String> {
    let mut query = query.to_string();
    let mut page = args.page;
    println!("交互模式：输入搜索语法回车查询；n 下一页；p 上一页；q 退出。");
    loop {
        print!("fofa> ");
        io::stdout().flush().ok();
        let mut line = String::new();
        if io::stdin().read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            break;
        }
        let input = line.trim();
        if input.eq_ignore_ascii_case("q") || input.eq_ignore_ascii_case("quit") {
            break;
        }
        match input {
            "n" | "next" => page += 1,
            "p" | "prev" => page = page.saturating_sub(1).max(1),
            "" => {}
            _ => {
                query = input.to_string();
                page = 1;
            }
        }
        let routed = if routing_enabled {
            let filter_type = args.filter_type.as_deref();
            let start = args.filter_start_time.as_deref();
            let end = args.filter_end_time.as_deref();
            let size = args.size;
            match fofa_search::router::run_with_routing_signer::<serde_json::Value, _>(
                |c, _acc| c.search_with_time(&query, filter_type, start, end, page, size),
                signer.clone(),
            ) {
                Ok(r) => Some(r),
                Err(e) => {
                    eprintln!("错误: {}", e);
                    continue;
                }
            }
        } else {
            None
        };
        if let Err(e) = do_search(client, args, &query, page, routed) {
            eprintln!("错误: {}", e);
        }
    }
    Ok(())
}

fn main() {
    let argv: Vec<String> = env::args().skip(1).collect();

    // config 子命令优先处理
    match handle_config(&argv) {
        Ok(true) => return,
        Ok(false) => {}
        Err(e) => {
            eprintln!("配置错误: {}", e);
            std::process::exit(1);
        }
    }

    let args = match parse_args(&argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("参数错误: {}", e);
            std::process::exit(1);
        }
    };

    let signer = match load_signer(args.key_path.as_ref()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };

    // 自检：验证签名链路
    if args.verify_sign {
        let mut params = std::collections::BTreeMap::new();
        params.insert("filter_type".to_string(), "last_year".to_string());
        params.insert("lang".to_string(), "zh-CN".to_string());
        params.insert("qbase64".to_string(), "YXBwPSJTdWIyQVBJIg==".to_string());
        params.insert("ts".to_string(), "1796222332173".to_string());
        let expected = "e5vDqayozhup629lD/urXg6/eU6cRznr4m/fiHqJf+rOH64T0HoBL5MxtZZowCMnv5pJ9L+4JkXtk17IWUtSCG5Zx2oGguDYkDh5ckHJA13EqEnRHhD1Q8VQclA28KnC2wApUjtpt0P16YlC4Cd4/mf96AJ0SlGyMUaYHUnHoMVV0cGlReu9fbHclZvYvYjtQ9+bhzfs+vK2elpWiZVX5MNyIYfrK0x+K4g33HwSb3It55FAa4vKA2Aer3Y5SyRdhLR7Mv50IOqFNbzNZ1SdXO/oMyDM3LUzXTlEoiG+wQZGUq8DzctnXlFq5DJpLapem35ZUa5OcfBx97i2zJ6dNA==";
        let actual = signer.sign(&params);
        println!("Rust 签名: {}", actual);
        println!("抓包签名: {}", expected);
        if actual == expected {
            println!("✅ 签名逐字节一致（{} 字符）", actual.len());
            return;
        } else {
            eprintln!("❌ 签名不一致！");
            std::process::exit(1);
        }
    }

    // 凭证解析：命令行 > 环境变量 > 配置文件
    let file_creds: Credentials = match config::load() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("警告: 读取凭证配置失败: {}", e);
            Credentials::default()
        }
    };
    let token = config::resolve_token(args.token.clone(), &file_creds);
    let cookie = args.cookie.clone()
        .filter(|s| !s.is_empty())
        .or_else(|| config::resolve_cookie(&file_creds));

    if token.is_none() {
        eprintln!("提示: 未找到凭证。使用 `fofa-search config set-token <JWT>` 保存，");
        eprintln!("      或设置 FOFA_TOKEN 环境变量。匿名请求可能触发风控。");
    }

    let proxy = config::load_proxy().ok().filter(|s| !s.is_empty());
    // 优先级：命令行 --profile > 当前账号独立档位 > 全局兜底档位 > 内置默认
    let profile = args
        .profile
        .clone()
        .or_else(|| config::load_effective_profile().ok().filter(|s| !s.is_empty()));

    // 路由是否生效：配置开启 + 没有命令行凭证覆盖（覆盖意味着用户明确指定单一身份）
    let routing_enabled = config::load_routing().unwrap_or(false)
        && args.token.is_none()
        && args.cookie.is_none();

    let client = match FofaClient::new_with_options(
        signer.clone(),
        args.base.clone(),
        args.lang.clone(),
        token,
        cookie,
        proxy,
        profile,
    ) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };

    let result = if args.interactive {
        interactive(&client, &args, &args.query, routing_enabled, signer)
    } else {
        let routed = if routing_enabled {
            let filter_type = args.filter_type.as_deref();
            let start = args.filter_start_time.as_deref();
            let end = args.filter_end_time.as_deref();
            let size = args.size;
            let page = args.page;
            let query = args.query.clone();
            match fofa_search::router::run_with_routing_signer::<serde_json::Value, _>(
                |c, _acc| c.search_with_time(&query, filter_type, start, end, page, size),
                signer,
            ) {
                Ok(r) => Some(r),
                Err(e) => {
                    eprintln!("错误: {}", e);
                    std::process::exit(1);
                }
            }
        } else {
            None
        };
        do_search(&client, &args, &args.query, args.page, routed)
    };

    if let Err(e) = result {
        eprintln!("错误: {}", e);
        std::process::exit(1);
    }
}
