//! FOFA API 客户端：参数签名、鉴权、结果解析。
//!
//! 底层使用 wreq（BoringSSL + 自定义 HTTP/2 帧）并按 `fingerprint` 模块的档位
//! 模拟浏览器指纹，包括 TLS（JA3/JA4）、h2 SETTINGS/优先级帧、请求头集合与顺序。

use crate::fingerprint;
use crate::signer::Signer;
use base64::Engine;
use serde_json::Value;
use std::collections::BTreeMap;
use std::env;

pub const APP_ID: &str = "9e9fb94330d97833acfbc041ee1a76793f1bc691";
pub const DEFAULT_BASE: &str = "https://api.fofa.info/v1/";
pub const DEFAULT_LANG: &str = "zh-CN";

pub struct FofaClient {
    token: String,
    cookie: String,
    base: String,
    lang: String,
    signer: Signer,
    client: wreq::Client,
    profile: String,
}

impl FofaClient {
    pub fn new(
        signer: Signer,
        base: Option<String>,
        lang: Option<String>,
        token: Option<String>,
        cookie: Option<String>,
    ) -> Result<Self, String> {
        Self::new_with_options(signer, base, lang, token, cookie, None, None)
    }

    /// 与 new 相同，但允许显式指定代理（优先级高于环境变量）。
    pub fn new_with_proxy(
        signer: Signer,
        base: Option<String>,
        lang: Option<String>,
        token: Option<String>,
        cookie: Option<String>,
        proxy: Option<String>,
    ) -> Result<Self, String> {
        Self::new_with_options(signer, base, lang, token, cookie, proxy, None)
    }

    /// 完整构造：代理 + 浏览器指纹档位。
    ///
    /// - `proxy`：http:// / https:// / socks5://，为空则回退 HTTPS_PROXY 等环境变量
    /// - `profile`：`fingerprint::BrowserProfile::id()`，为空用默认档位
    pub fn new_with_options(
        signer: Signer,
        base: Option<String>,
        lang: Option<String>,
        token: Option<String>,
        cookie: Option<String>,
        proxy: Option<String>,
        profile: Option<String>,
    ) -> Result<Self, String> {
        let token = token.unwrap_or_default();
        let cookie = cookie.unwrap_or_default();
        let base = base
            .or_else(|| env::var("FOFA_BASE").ok())
            .unwrap_or_else(|| DEFAULT_BASE.to_string());
        let base = format!("{}/", base.trim_end_matches('/'));
        let lang = lang.unwrap_or_else(|| DEFAULT_LANG.to_string());

        let proxy = proxy
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .or_else(|| {
                env::var("HTTPS_PROXY")
                    .or_else(|_| env::var("https_proxy"))
                    .or_else(|_| env::var("HTTP_PROXY"))
                    .or_else(|_| env::var("http_proxy"))
                    .ok()
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
            });

        let profile = profile.unwrap_or_default();
        let client = fingerprint::build_client(&profile, proxy.as_deref())?;

        Ok(Self {
            token,
            cookie,
            base,
            lang,
            signer,
            client,
            profile,
        })
    }

    /// 当前指纹档位 ID
    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// 发起带签名的 GET 请求。path 如 "/search" 或 "search"。
    pub fn request(&self, path: &str, params: &mut BTreeMap<String, String>) -> Result<Value, String> {
        // 统一 ts / lang
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .to_string();
        params.entry("ts".to_string()).or_insert(ts);
        params.entry("lang".to_string()).or_insert_with(|| self.lang.clone());

        // 签名（app_id 不参与签名，最后追加）
        let sign = self.signer.sign(params);
        params.insert("sign".to_string(), sign);
        params.insert("app_id".to_string(), APP_ID.to_string());

        let path = path.trim_start_matches('/');
        let query = params
            .iter()
            .map(|(k, v)| format!("{}={}", url_encode(k), url_encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        let url = format!("{}{}?{}", self.base, path, query);

        let headers = self.auth_headers();
        let (status, body) = fingerprint::get_text(&self.client, &url, headers)?;
        if status >= 400 {
            return Err(format!("HTTP {}: {}", status, truncate(&body, 500)));
        }

        serde_json::from_str(&body)
            .map_err(|_| format!("响应不是 JSON: {}", truncate(&body, 500)))
    }

    /// 鉴权头。随请求下发，便于切换账号后立即生效。
    fn auth_headers(&self) -> Vec<(String, String)> {
        let mut headers = Vec::new();
        if !self.token.is_empty() {
            headers.push(("authorization".to_string(), self.token.clone()));
        }
        if !self.cookie.is_empty() {
            headers.push(("cookie".to_string(), self.cookie.clone()));
        }
        headers
    }

    /// 搜索结果列表：GET /search?qbase64=...&page=...&size=...
    pub fn search(
        &self,
        query: &str,
        filter_type: Option<&str>,
        page: u32,
        size: u32,
    ) -> Result<Value, String> {
        self.search_with_time(query, filter_type, None, None, page, size)
    }

    /// 搜索结果列表，支持自定义时间范围 API 参数：
    /// filter_type=custom&filter_start_time=YYYY-MM-DD&filter_end_time=YYYY-MM-DD
    pub fn search_with_time(
        &self,
        query: &str,
        filter_type: Option<&str>,
        filter_start_time: Option<&str>,
        filter_end_time: Option<&str>,
        page: u32,
        size: u32,
    ) -> Result<Value, String> {
        let qbase64 = base64::engine::general_purpose::STANDARD.encode(query.as_bytes());
        let mut params = BTreeMap::new();
        params.insert("qbase64".to_string(), qbase64);
        if let Some(ft) = filter_type {
            params.insert("filter_type".to_string(), ft.to_string());
        }
        if let Some(start) = filter_start_time.filter(|s| !s.is_empty()) {
            params.insert("filter_start_time".to_string(), start.to_string());
        }
        if let Some(end) = filter_end_time.filter(|s| !s.is_empty()) {
            params.insert("filter_end_time".to_string(), end.to_string());
        }
        params.insert("page".to_string(), page.to_string());
        params.insert("size".to_string(), size.to_string());
        self.request("search", &mut params)
    }

    /// 检测当前账号额度是否用完。
    /// 口径：查询次数(web_query)或数据条数(web_data)任一 used >= limit 且 limit > 0 即视为用完；
    /// limit <= 0（如 -1）表示不限。
    /// 返回 None 表示检测失败（不影响主流程，保留上次状态）。
    pub fn is_quota_exhausted(&self) -> Option<bool> {
        let profile = self.request("m/profile", &mut BTreeMap::new()).ok()?;
        let usage = self.request("m/data_usage/month", &mut BTreeMap::new()).ok()?;
        // 业务码非 0 视为检测失败
        if profile.get("code").and_then(|v| v.as_i64()).unwrap_or(-1) != 0
            || usage.get("code").and_then(|v| v.as_i64()).unwrap_or(-1) != 0
        {
            return None;
        }
        let dim = |name: &str| -> Option<(i64, i64)> {
            let used = usage.pointer(&format!("/data/{}", name))
                .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)))?;
            let limit = profile.pointer(&format!("/data/info/data_limit/{}", name))
                .and_then(|v| v.as_i64().or_else(|| v.as_u64().map(|n| n as i64)))?;
            Some((used, limit))
        };
        for name in ["web_query", "web_data"] {
            if let Some((used, limit)) = dim(name) {
                if limit > 0 && used >= limit {
                    return Some(true);
                }
            }
        }
        Some(false)
    }
}

/// 解析结果列表：兼容 data 为数组或 { data: [...] } 两种结构
pub fn extract_items(resp: &Value) -> Vec<Value> {
    let data = resp.get("data").unwrap_or(resp);
    if let Some(arr) = data.as_array() {
        return arr.clone();
    }
    for key in ["assets", "items", "results", "all", "data", "list"] {
        if let Some(arr) = data.get(key).and_then(|v| v.as_array()) {
            return arr.clone();
        }
    }
    Vec::new()
}

/// 从响应中提取分页信息。注意 `/data/size` 是每页条数，不是结果总数。
pub fn extract_page_info(resp: &Value) -> (Option<u32>, Option<u32>, Option<u64>) {
    let page = resp.pointer("/data/page/num").and_then(|v| v.as_u64()).map(|v| v as u32)
        .or_else(|| resp.pointer("/data/page/page").and_then(|v| v.as_u64()).map(|v| v as u32))
        .or_else(|| resp.get("page").and_then(|v| v.as_u64()).map(|v| v as u32));
    let size = resp.pointer("/data/page/size").and_then(|v| v.as_u64()).map(|v| v as u32)
        .or_else(|| resp.get("size").and_then(|v| v.as_u64()).map(|v| v as u32));
    let total = resp.pointer("/data/page/total").and_then(|v| v.as_u64())
        .or_else(|| resp.pointer("/data/total").and_then(|v| v.as_u64()))
        .or_else(|| resp.get("total").and_then(|v| v.as_u64()))
        .or_else(|| resp.pointer("/data/count").and_then(|v| v.as_u64()));
    (page, size, total)
}

/// 从响应中提取总数
pub fn extract_total(resp: &Value) -> Option<u64> {
    extract_page_info(resp).2
}

fn url_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn truncate(s: &str, max: usize) -> &str {
    if s.chars().count() <= max {
        s
    } else {
        &s[..s.char_indices().nth(max).map(|(i, _)| i).unwrap_or(s.len())]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_items_from_data_array() {
        let resp: Value = serde_json::from_str(r#"{"code":0,"data":["a","b"]}"#).unwrap();
        assert_eq!(extract_items(&resp).len(), 2);
    }

    #[test]
    fn extracts_items_from_nested_results() {
        let resp: Value =
            serde_json::from_str(r#"{"code":0,"data":{"results":[{"host":"a"}]}}"#).unwrap();
        assert_eq!(extract_items(&resp).len(), 1);
    }

    #[test]
    fn extracts_page_info() {
        let resp: Value =
            serde_json::from_str(r#"{"data":{"page":{"num":2,"size":20,"total":99}}}"#).unwrap();
        assert_eq!(extract_page_info(&resp), (Some(2), Some(20), Some(99)));
    }

    #[test]
    fn url_encoding_matches_rfc3986() {
        assert_eq!(url_encode("a b"), "a%20b");
        assert_eq!(url_encode("含中文"), "%E5%90%AB%E4%B8%AD%E6%96%87");
    }
}
