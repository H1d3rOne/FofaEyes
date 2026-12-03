//! 轻量本地 MCP 服务：HTTP JSON-RPC，供 Agent 调用本项目能力。
//! 默认关闭，只在用户显式开启后监听 127.0.0.1。

use crate::commands;
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    pub enabled: bool,
    pub port: u16,
    pub url: String,
}

pub struct McpState {
    enabled: Arc<AtomicBool>,
    port: Arc<Mutex<u16>>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl Default for McpState {
    fn default() -> Self {
        Self::new()
    }
}

impl McpState {
    pub fn new() -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(false)),
            port: Arc::new(Mutex::new(3333)),
            handle: Mutex::new(None),
        }
    }
}

fn status(state: &McpState) -> McpStatus {
    let enabled = state.enabled.load(Ordering::Relaxed);
    let port = *state.port.lock().unwrap_or_else(|e| e.into_inner());
    McpStatus {
        enabled,
        port,
        url: format!("http://127.0.0.1:{}/mcp", port),
    }
}

#[tauri::command]
pub fn mcp_status(state: tauri::State<'_, McpState>) -> McpStatus {
    status(&state)
}

#[tauri::command]
pub fn mcp_start(state: tauri::State<'_, McpState>, port: u16) -> Result<McpStatus, String> {
    if state.enabled.load(Ordering::Relaxed) {
        return Ok(status(&state));
    }
    if !(1024..=65535).contains(&port) {
        return Err("端口需在 1024 到 65535 之间".to_string());
    }

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = TcpListener::bind(addr)
        .map_err(|e| format!("监听 {}:{} 失败: {}", addr.ip(), port, e))?;
    listener.set_nonblocking(true).ok();

    let enabled = state.enabled.clone();
    enabled.store(true, Ordering::Relaxed);
    let handle = thread::spawn(move || serve(listener, enabled));

    if let Ok(mut guard) = state.handle.lock() {
        *guard = Some(handle);
    }
    if let Ok(mut guard) = state.port.lock() {
        *guard = port;
    }
    Ok(status(&state))
}

#[tauri::command]
pub fn mcp_stop(state: tauri::State<'_, McpState>) -> Result<McpStatus, String> {
    state.enabled.store(false, Ordering::Relaxed);
    let handle = state
        .handle
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(handle) = handle {
        let _ = handle.join();
    }
    Ok(status(&state))
}

fn serve(listener: TcpListener, enabled: Arc<AtomicBool>) {
    // 必须是非阻塞，否则 enabled=false 之后 accept() 仍会一直阻塞，join 无法返回。
    // 放在这里而不是只放在 mcp_start，任何调用方（含测试）都不会漏设。
    listener.set_nonblocking(true).ok();
    while enabled.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                handle_connection(&mut stream);
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(_) => break,
        }
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn handle_connection(stream: &mut std::net::TcpStream) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = find_bytes(&buf, b"\r\n\r\n") {
                    break pos + 4;
                }
                if buf.len() > 1024 * 1024 {
                    return;
                }
            }
        }
    };

    let headers = String::from_utf8_lossy(&buf[..header_end]).to_lowercase();
    let content_length = headers
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0);

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
        }
    }

    if headers.starts_with("options") {
        let _ = stream.write_all(
            b"HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: *\r\nAccess-Control-Allow-Methods: POST, OPTIONS\r\nConnection: close\r\n\r\n",
        );
        return;
    }

    let response = match serde_json::from_slice::<Value>(&body) {
        Ok(request) => dispatch(&request),
        Err(e) => json!({
            "jsonrpc": "2.0",
            "id": Value::Null,
            "error": { "code": -32700, "message": format!("解析 JSON 失败: {}", e) }
        }),
    };

    if response.is_null() {
        let _ = stream.write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }

    let text = serde_json::to_string(&response).unwrap_or_default();
    let reply = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        text.len(),
        text
    );
    let _ = stream.write_all(reply.as_bytes());
    let _ = stream.flush();
}

fn dispatch(request: &Value) -> Value {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    if id.is_null() {
        return Value::Null;
    }
    let method = request.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "fofaeyes", "version": "0.1.0" }
        })),
        "tools/list" => Ok(json!({ "tools": tool_definitions() })),
        "tools/call" => {
            let name = request
                .get("params")
                .and_then(|p| p.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let arguments = request
                .get("params")
                .and_then(|p| p.get("arguments"))
                .cloned()
                .unwrap_or_else(|| json!({}));
            call_tool(name, &arguments)
        }
        _ => Err(json!({ "code": -32601, "message": format!("未知方法: {}", method) })),
    };

    match result {
        Ok(value) => json!({ "jsonrpc": "2.0", "id": id, "result": value }),
        Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
    }
}

fn tool_definitions() -> Value {
    json!([
        {
            "name": "fofa_search",
            "description": "按 FOFA 语法查询，可按页数批量请求并返回每页结果",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "FOFA 查询语法" },
                    "pages": { "type": "integer", "description": "查询页数，默认 1，最多 50" },
                    "size": { "type": "integer", "description": "每页条数，默认 10" },
                    "filter_type": { "type": "string", "description": "时间过滤，如 last_year；自定义时为 custom" },
                    "filter_start_time": { "type": "string", "description": "自定义开始日期 YYYY-MM-DD" },
                    "filter_end_time": { "type": "string", "description": "自定义结束日期 YYYY-MM-DD" }
                },
                "required": ["query"]
            }
        },
        {
            "name": "fofa_get_quota",
            "description": "获取当前账号的额度与本月用量",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "fofa_list_accounts",
            "description": "列出已配置的账号（脱敏）",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "fofa_get_last_result",
            "description": "获取最近一次批量查询的结果",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "fofa_fingerprint",
            "description": "查看当前浏览器指纹档位，或自检服务端看到的 JA3/JA4 与请求头顺序",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "probe": { "type": "boolean", "description": "true 时请求 tls.peet.ws 回显真实指纹，需要网络可达" }
                }
            }
        },
        {
            "name": "fofa_set_profile",
            "description": "切换浏览器指纹档位。不传 account 时作用于当前账号；传账号 id 时作用于指定账号。传空字符串表示清除该账号的独立设置（回退全局兜底档）",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "profile": { "type": "string", "description": "档位 ID，如 chrome136 / firefox151 / safari26.4 / random / headers；空字符串表示清除账号级设置" },
                    "account": { "type": "string", "description": "可选：目标账号 id（见 fofa_list_accounts）；不传则作用于当前账号" }
                },
                "required": ["profile"]
            }
        },
        {
            "name": "fofa_get_routing",
            "description": "查看账号路由配置（开关状态与冷却时长）及各账号冷却状态",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "fofa_set_routing",
            "description": "设置账号路由开关与冷却时长；也可解除账号冷却。开启后查询报错或风控会自动切换到下一个可用账号",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "enabled": { "type": "boolean", "description": "是否开启路由" },
                    "cooldown_seconds": { "type": "integer", "description": "可选：冷却时长（秒），需为正整数" },
                    "clear_cooldown": { "type": "string", "description": "可选：解除指定账号 id 的冷却；传 \"all\" 解除所有账号冷却" }
                },
                "required": ["enabled"]
            }
        },
        {
            "name": "fofa_set_mode",
            "description": "设置账号调度模式：路由或分流（互斥）。mode 传 routing/split/none 之一",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mode": { "type": "string", "description": "routing=自动路由；split=按页分流；none=都关闭" }
                },
                "required": ["mode"]
            }
        },
        {
            "name": "fofa_set_default_account",
            "description": "设置默认账号（路由优先使用）；不传 account 表示清除默认账号设置",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "account": { "type": "string", "description": "账号 id；不传或空字符串表示清除默认账号" }
                }
            }
        },
        {
            "name": "fofa_refresh_account_status",
            "description": "刷新所有账号的额度状态并列出账号（可用/额度用完/冷却）",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "fofa_verify_signature",
            "description": "检查内置 RSA 签名是否与抓包样本一致",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

fn tool_result(value: Value, is_error: bool) -> Result<Value, Value> {
    let text = serde_json::to_string_pretty(&value)
        .unwrap_or_else(|_| "结果序列化失败".to_string());
    Ok(json!({
        "content": [{ "type": "text", "text": text }],
        "isError": is_error
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialize_and_tools_list() {
        let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
        let response = dispatch(&init);
        assert_eq!(response["result"]["serverInfo"]["name"], "fofaeyes");

        let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}});
        let response = dispatch(&list);
        let tools = response["result"]["tools"].as_array().expect("tools array");
        let names: Vec<&str> = tools
            .iter()
            .filter_map(|t| t.get("name").and_then(|v| v.as_str()))
            .collect();
        assert!(names.contains(&"fofa_search"));
        assert!(names.contains(&"fofa_fingerprint"));
        assert!(names.contains(&"fofa_set_profile"));

        // fofa_set_profile 必须支持可选的 account 参数（按账号设置指纹）
        let set_profile = tools
            .iter()
            .find(|t| t.get("name").and_then(|v| v.as_str()) == Some("fofa_set_profile"))
            .expect("fofa_set_profile tool");
        let props = set_profile["inputSchema"]["properties"]
            .as_object()
            .expect("inputSchema.properties");
        assert!(props.contains_key("profile"));
        assert!(props.contains_key("account"));

        assert!(tools.len() >= 7);
    }

    #[test]
    fn http_server_responds_on_localhost() {
        use std::io::Write;
        use std::net::TcpStream;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind localhost");
        let port = listener.local_addr().expect("local addr").port();
        let enabled = Arc::new(AtomicBool::new(true));
        let flag = enabled.clone();
        let handle = thread::spawn(move || serve(listener, flag));

        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect localhost");
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .expect("set timeout");
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
        write!(
            stream,
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .expect("write request");

        let mut buf = [0u8; 8192];
        let n = stream.read(&mut buf).expect("read response");
        let response = String::from_utf8_lossy(&buf[..n]);
        assert!(response.contains("HTTP/1.1 200 OK"), "{}", response);
        assert!(response.contains("fofaeyes"), "{}", response);

        enabled.store(false, Ordering::Relaxed);
        let _ = handle.join();
    }

    #[test]
    fn unknown_tool_returns_error() {
        let call = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "nope", "arguments": {} }
        });
        let response = dispatch(&call);
        assert_eq!(response["error"]["code"], -32602);
    }
}

fn call_tool(name: &str, args: &Value) -> Result<Value, Value> {
    let result = match name {
        "fofa_search" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let pages = args.get("pages").and_then(|v| v.as_u64()).unwrap_or(1) as u32;
            let size = args.get("size").and_then(|v| v.as_u64()).unwrap_or(10) as u32;
            let filter_type = args.get("filter_type").and_then(|v| v.as_str()).map(|s| s.to_string());
            let start = args.get("filter_start_time").and_then(|v| v.as_str()).map(|s| s.to_string());
            let end = args.get("filter_end_time").and_then(|v| v.as_str()).map(|s| s.to_string());
            commands::search_batch_core(query, pages, size, filter_type, start, end)
                .and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()))
        }
        "fofa_get_quota" => commands::get_quota_core()
            .and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string())),
        "fofa_list_accounts" => commands::current_accounts()
            .and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string())),
        "fofa_get_last_result" => {
            let guard = commands::LAST_BATCH
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard
                .clone()
                .map(|v| serde_json::to_value(v).map_err(|e| e.to_string()))
                .unwrap_or_else(|| Ok(json!({ "message": "暂无查询结果" })))
        }
        "fofa_fingerprint" => {
            let probe = args.get("probe").and_then(|v| v.as_bool()).unwrap_or(false);
            if probe {
                commands::probe_fingerprint_sync().map(Value::String)
            } else {
                commands::get_profile()
                    .and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()))
            }
        }
        "fofa_set_profile" => {
            let profile = args
                .get("profile")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let account = args
                .get("account")
                .and_then(|v| v.as_str())
                .map(str::to_string);
            match account {
                Some(id) => commands::set_account_profile(id, profile)
                    .and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string())),
                None => commands::set_profile(profile)
                    .and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string())),
            }
        }
        "fofa_get_routing" => {
            let routing = commands::get_routing()
                .and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()))?;
            let accounts = commands::current_accounts()
                .and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()))?;
            let mode = commands::get_mode()
                .and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()))?;
            Ok(json!({ "routing": routing, "mode": mode, "accounts": accounts }))
        }
        "fofa_set_routing" => {
            let enabled = args.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
            let seconds = args.get("cooldown_seconds").and_then(|v| v.as_u64());
            let info = commands::set_routing(enabled, seconds)
                .and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()))?;
            // 可选：同时解除冷却
            if let Some(target) = args.get("clear_cooldown").and_then(|v| v.as_str()) {
                let id = if target == "all" { None } else { Some(target.to_string()) };
                let _ = commands::clear_cooldown(id);
            }
            Ok(info)
        }
        "fofa_set_mode" => {
            let mode = args.get("mode").and_then(|v| v.as_str()).unwrap_or("");
            let result = match mode {
                "routing" => commands::set_mode_routing(true),
                "split" => commands::set_mode_split(true),
                "none" => commands::set_mode_routing(false),
                _ => Err(format!("未知模式: {}（可用 routing/split/none）", mode)),
            };
            result.and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()))
        }
        "fofa_set_default_account" => {
            let account = args.get("account").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let result = if account.is_empty() {
                commands::clear_default_account()
            } else {
                commands::set_default_account(account)
            };
            result.and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string()))
        }
        "fofa_refresh_account_status" => commands::refresh_account_status_sync()
            .and_then(|v| serde_json::to_value(v).map_err(|e| e.to_string())),
        "fofa_verify_signature" => commands::verify_signature().map(Value::String),
        _ => return Err(json!({ "code": -32602, "message": format!("未知工具: {}", name) })),
    };

    match result {
        Ok(value) => tool_result(value, false),
        Err(message) => tool_result(json!({ "error": message }), true),
    }
}
