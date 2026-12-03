//! 浏览器指纹：TLS（JA3/JA4）、HTTP/2 帧参数与请求头成套模拟。
//!
//! 分三层：
//! - **TLS / HTTP/2 指纹**：由 wreq（BoringSSL + 自定义 h2 SETTINGS/优先级帧）提供，
//!   通过 wreq-util 的内置 profile 选择具体浏览器版本。
//! - **请求头集合**：UA、`sec-ch-ua*`、`sec-fetch-*`、`priority`、`accept-encoding`
//!   全部按对应版本的真实值下发，不再手写单一 UA。
//! - **请求头顺序**：用 `OrigHeaderMap` 固定成 Chrome 的 fetch 顺序，
//!   避免被按字母序排列的“非浏览器特征”识别。

use crate::runtime::block_on;
use std::time::Duration;
use wreq::header::{HeaderMap, HeaderName, HeaderValue, OrigHeaderMap};
use wreq_util::{Emulation, Platform, Profile};

/// 可选指纹档位。字符串 ID 用于配置文件与前端，保持稳定不随枚举改名而变。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrowserProfile {
    Chrome131,
    #[default]
    Chrome136,
    Chrome142,
    Chrome149,
    Edge142,
    Firefox135,
    Firefox151,
    Safari18_5,
    Safari26_4,
    /// 按市场占有率加权随机，每次启动换一个档位
    Random,
    /// 只发浏览器请求头，不做 TLS / h2 指纹模拟（便于对比排查）
    HeadersOnly,
}

impl BrowserProfile {
    pub const ALL: [BrowserProfile; 11] = [
        Self::Chrome136,
        Self::Chrome142,
        Self::Chrome149,
        Self::Chrome131,
        Self::Edge142,
        Self::Firefox151,
        Self::Firefox135,
        Self::Safari26_4,
        Self::Safari18_5,
        Self::Random,
        Self::HeadersOnly,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Chrome131 => "chrome131",
            Self::Chrome136 => "chrome136",
            Self::Chrome142 => "chrome142",
            Self::Chrome149 => "chrome149",
            Self::Edge142 => "edge142",
            Self::Firefox135 => "firefox135",
            Self::Firefox151 => "firefox151",
            Self::Safari18_5 => "safari18.5",
            Self::Safari26_4 => "safari26.4",
            Self::Random => "random",
            Self::HeadersOnly => "headers",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Chrome131 => "Chrome 131",
            Self::Chrome136 => "Chrome 136",
            Self::Chrome142 => "Chrome 142",
            Self::Chrome149 => "Chrome 149",
            Self::Edge142 => "Edge 142",
            Self::Firefox135 => "Firefox 135",
            Self::Firefox151 => "Firefox 151",
            Self::Safari18_5 => "Safari 18.5",
            Self::Safari26_4 => "Safari 26.4",
            Self::Random => "随机（按市占加权）",
            Self::HeadersOnly => "仅请求头（不模拟 TLS）",
        }
    }

    /// 从配置字符串解析；未知值回退默认档位
    pub fn from_id(id: &str) -> Self {
        let id = id.trim().to_ascii_lowercase();
        Self::ALL
            .iter()
            .copied()
            .find(|p| p.id() == id)
            .unwrap_or_default()
    }

    fn profile(self) -> Profile {
        match self {
            Self::Chrome131 => Profile::Chrome131,
            Self::Chrome136 => Profile::Chrome136,
            Self::Chrome142 => Profile::Chrome142,
            Self::Chrome149 => Profile::Chrome149,
            Self::Edge142 => Profile::Edge142,
            Self::Firefox135 => Profile::Firefox135,
            Self::Firefox151 => Profile::Firefox151,
            Self::Safari18_5 => Profile::Safari18_5,
            Self::Safari26_4 => Profile::Safari26_4,
            // 以下分支在 profile() 里不会被调用，兜底给 Chrome136
            Self::Random | Self::HeadersOnly => Profile::Chrome136,
        }
    }

    fn platform(self) -> Platform {
        match self {
            Self::Firefox135 | Self::Firefox151 => Platform::MacOS,
            _ => {
                #[cfg(target_os = "macos")]
                {
                    Platform::MacOS
                }
                #[cfg(target_os = "windows")]
                {
                    Platform::Windows
                }
                #[cfg(all(unix, not(target_os = "macos")))]
                {
                    Platform::Linux
                }
            }
        }
    }

    /// 该档位对应的 wreq emulation；HeadersOnly 返回 None
    fn emulation(self) -> Option<Emulation> {
        let profile = match self {
            Self::Random => return Some(Emulation::weighted_random()),
            Self::HeadersOnly => return None,
            other => other.profile(),
        };
        Some(
            Emulation::builder()
                .profile(profile)
                .platform(self.platform())
                .http2(true)
                .headers(true)
                .build(),
        )
    }

    /// 补充请求头。
    ///
    /// **关键**：只有 `HeadersOnly` 档位需要自己补 UA / `sec-ch-ua*`，
    /// 其余档位的这几行由 wreq-util 的 emulation 按「版本 + 平台」给出
    /// 准确值（例如 Chrome142 就给 `Chrome/142.x`）。如果这里再插一次固定值，
    /// 会把 emulation 的正确 UA 覆盖成写死的 Chrome 136，
    /// 造成「TLS 声称 142、UA 却是 136」的自我矛盾——这本身就是指纹破绽。
    fn fallback_headers(self) -> HeaderMap {
        let mut headers = api_headers(self);
        if self != Self::HeadersOnly {
            return headers;
        }

        // HeadersOnly：无 emulation，需要手工补齐一套自洽的浏览器头。
        let (ua, sec_ch_ua, platform) = self.static_identity();
        headers.insert(
            HeaderName::from_static("user-agent"),
            HeaderValue::from_static(ua),
        );
        headers.insert(
            HeaderName::from_static("sec-ch-ua"),
            HeaderValue::from_static(sec_ch_ua),
        );
        headers.insert(
            HeaderName::from_static("sec-ch-ua-mobile"),
            HeaderValue::from_static("?0"),
        );
        headers.insert(
            HeaderName::from_static("sec-ch-ua-platform"),
            HeaderValue::from_static(platform),
        );
        headers
    }

    /// 静态身份三元组（UA / sec-ch-ua / sec-ch-ua-platform），按本机平台给出。
    /// 仅 `HeadersOnly` 档位使用，保证 UA 与 `sec-ch-ua-platform` 不互相矛盾。
    fn static_identity(self) -> (&'static str, &'static str, &'static str) {
        let windows = matches!(self.platform(), Platform::Windows);
        let (ua, sec_ch_ua, platform) = if self.is_firefox() {
            (
                if windows {
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:151.0) Gecko/20100101 Firefox/151.0"
                } else {
                    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:151.0) Gecko/20100101 Firefox/151.0"
                },
                "",
                if windows { "\"Windows\"" } else { "\"macOS\"" },
            )
        } else if self.is_safari() {
            // Safari 只存在于 Apple 平台，无 Windows 版本
            (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.4 Safari/605.1.15",
                "",
                "\"macOS\"",
            )
        } else if windows {
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36",
                "\"Chromium\";v=\"136\", \"Google Chrome\";v=\"136\", \"Not.A/Brand\";v=\"99\"",
                "\"Windows\"",
            )
        } else {
            (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36",
                "\"Chromium\";v=\"136\", \"Google Chrome\";v=\"136\", \"Not.A/Brand\";v=\"99\"",
                "\"macOS\"",
            )
        };
        (ua, sec_ch_ua, platform)
    }

    pub fn is_firefox(self) -> bool {
        matches!(self, Self::Firefox135 | Self::Firefox151)
    }

    pub fn is_safari(self) -> bool {
        matches!(self, Self::Safari18_5 | Self::Safari26_4)
    }
}

/// API 请求（XHR/fetch）固定下发的一组头，覆盖 emulation 里给「文档导航」用的值。
///
/// emulation 默认给的是 `sec-fetch-dest: document` / `mode: navigate`，
/// 那是地址栏直接打开网页的特征；FOFA 前端调用 `/v1/search` 用的是 XHR，
/// 两者不一致本身就是一种可被识别的破绽，所以这里统一改成 fetch 语义。
fn api_headers(profile: BrowserProfile) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let insert = |headers: &mut HeaderMap, name: &'static str, value: &'static str| {
        headers.insert(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    };

    insert(
        &mut headers,
        "accept",
        "application/json, text/plain, */*",
    );
    insert(&mut headers, "accept-language", "zh-CN,zh;q=0.9");
    if profile.is_firefox() {
        insert(&mut headers, "accept-encoding", "gzip, deflate, br, zstd");
        insert(&mut headers, "te", "trailers");
    } else if profile.is_safari() {
        insert(&mut headers, "accept-encoding", "gzip, deflate, br");
    } else {
        insert(
            &mut headers,
            "accept-encoding",
            "gzip, deflate, br, zstd",
        );
        insert(&mut headers, "priority", "u=1, i");
    }
    insert(&mut headers, "sec-fetch-dest", "empty");
    insert(&mut headers, "sec-fetch-mode", "cors");
    insert(&mut headers, "sec-fetch-site", "same-site");
    insert(&mut headers, "x-fofa-timezone", "Asia/Shanghai");
    headers
}

/// Chrome / Edge 的 h2 请求头顺序（取自 Chrome 实测抓包）。
///
/// 关键点：`sec-ch-ua*` 与 `user-agent` 在 `accept` **之前**，
/// `accept-encoding` / `accept-language` 在 `sec-fetch-*` **之后**。
/// 顺序一旦错位（例如 accept 排最前、user-agent 排最后），
/// 就是典型的“非浏览器客户端”特征。
const CHROME_ORDER: &[&str] = &[
    "sec-ch-ua",
    "sec-ch-ua-mobile",
    "sec-ch-ua-platform",
    "user-agent",
    "accept",
    "sec-fetch-site",
    "sec-fetch-mode",
    "sec-fetch-dest",
    "accept-encoding",
    "accept-language",
    "priority",
    "authorization",
    "cookie",
    "referer",
    "origin",
    "x-fofa-timezone",
];

/// Firefox 的请求头顺序：user-agent → accept → accept-language →
/// accept-encoding → sec-fetch-* → te → authorization → cookie
const FIREFOX_ORDER: &[&str] = &[
    "user-agent",
    "accept",
    "accept-language",
    "accept-encoding",
    "sec-fetch-dest",
    "sec-fetch-mode",
    "sec-fetch-site",
    "te",
    "authorization",
    "cookie",
    "referer",
    "origin",
    "x-fofa-timezone",
];

fn header_order(profile: BrowserProfile) -> OrigHeaderMap {
    let names = if profile.is_firefox() {
        FIREFOX_ORDER
    } else {
        CHROME_ORDER
    };
    let mut map = OrigHeaderMap::with_capacity(names.len());
    for name in names {
        map.insert(*name);
    }
    map
}

/// 构造带指纹的 HTTP 客户端。
///
/// - `profile` 为空或无法识别时使用默认档位
/// - `proxy` 非空时显式指定代理（http/https/socks5），为空则沿用环境变量
pub fn build_client(profile: &str, proxy: Option<&str>) -> Result<wreq::Client, String> {
    let profile = BrowserProfile::from_id(profile);

    let mut builder = wreq::Client::builder()
        .timeout(Duration::from_secs(120))
        .redirect(wreq::redirect::Policy::limited(5));

    if let Some(emulation) = profile.emulation() {
        builder = builder.emulation(emulation);
    }

    builder = builder
        .default_headers(profile.fallback_headers())
        .orig_headers(header_order(profile));

    if let Some(proxy) = proxy.map(str::trim).filter(|p| !p.is_empty()) {
        let proxy = wreq::Proxy::all(proxy).map_err(|e| format!("代理配置无效: {}", e))?;
        builder = builder.proxy(proxy);
    }

    builder.build().map_err(|e| format!("初始化 HTTP 客户端失败: {}", e))
}

/// 同步执行一次 GET（内部用共享 tokio 运行时）。
pub fn get_text(client: &wreq::Client, url: &str, headers: Vec<(String, String)>) -> Result<(u16, String), String> {
    let client = client.clone();
    let url = url.to_string();
    block_on(async move {
        let mut req = client.get(&url);
        for (name, value) in headers {
            req = req.header(name, value);
        }
        let resp = req.send().await.map_err(|e| format!("请求失败: {}", e))?;
        let status = resp.status().as_u16();
        let body = resp
            .text()
            .await
            .map_err(|e| format!("读取响应失败: {}", e))?;
        Ok((status, body))
    })
}

/// 打印当前档位的说明（CLI 自检用）
pub fn describe(profile: &str) -> String {
    let profile = BrowserProfile::from_id(profile);
    format!(
        "{} ({}) · TLS/JA3 + HTTP2 帧 + 请求头顺序",
        profile.label(),
        profile.id()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_ids_round_trip() {
        for p in BrowserProfile::ALL {
            assert_eq!(BrowserProfile::from_id(p.id()), p);
        }
    }

    #[test]
    fn unknown_id_falls_back_to_default() {
        assert_eq!(BrowserProfile::from_id("nope"), BrowserProfile::default());
        assert_eq!(BrowserProfile::from_id(""), BrowserProfile::default());
    }

    #[test]
    fn client_builds_for_every_profile() {
        for p in BrowserProfile::ALL {
            build_client(p.id(), None).unwrap_or_else(|e| panic!("{} 构建失败: {}", p.id(), e));
        }
    }

    #[test]
    fn proxy_schemes_parse() {
        for url in [
            "http://127.0.0.1:8080",
            "https://proxy.example.com:443",
            "socks5://127.0.0.1:1080",
        ] {
            assert!(wreq::Proxy::all(url).is_ok(), "{} 不被支持", url);
        }
    }

    #[test]
    fn emulation_keeps_version_accurate_ua() {
        // 回归：fallback_headers 曾写死 Chrome/136 UA，覆盖了 emulation
        // 按版本给出的正确 UA，导致「TLS 声称 142、UA 却是 136」的自我矛盾。
        // 现在非 HeadersOnly 档位不能插入任何 user-agent，由 emulation 提供。
        for p in BrowserProfile::ALL {
            if p == BrowserProfile::HeadersOnly {
                continue;
            }
            let headers = p.fallback_headers();
            assert!(
                !headers.contains_key("user-agent"),
                "{} 不应由 fallback 覆盖 UA",
                p.id()
            );
            assert!(
                !headers.contains_key("sec-ch-ua"),
                "{} 不应由 fallback 覆盖 sec-ch-ua",
                p.id()
            );
        }
    }

    #[test]
    fn headers_only_identity_is_self_consistent() {
        let p = BrowserProfile::HeadersOnly;
        let headers = p.fallback_headers();
        let ua = headers
            .get("user-agent")
            .and_then(|v| v.to_str().ok())
            .expect("HeadersOnly 必须有 UA");
        let platform = headers
            .get("sec-ch-ua-platform")
            .and_then(|v| v.to_str().ok())
            .expect("HeadersOnly 必须有 sec-ch-ua-platform");
        // UA 与 sec-ch-ua-platform 必须指向同一平台
        let ua_windows = ua.contains("Windows NT");
        let hints_windows = platform.contains("Windows");
        assert_eq!(
            ua_windows, hints_windows,
            "UA 与 sec-ch-ua-platform 平台不一致: {} / {}",
            ua, platform
        );
    }
}
