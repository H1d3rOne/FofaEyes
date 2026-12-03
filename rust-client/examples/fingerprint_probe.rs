//! 指纹自检：向 tls.peet.ws 发一次请求，回显实际被服务端看到的
//! TLS（JA3/JA4）、HTTP/2（Akamai 指纹）与请求头顺序。
//!
//! 用法：
//!   cargo run --example fingerprint_probe            # 逐个档位自检
//!   cargo run --example fingerprint_probe -- chrome142
//!
//! 会读取配置里的代理设置，因此需要网络可达。

use fofa_search::fingerprint::{build_client, get_text, BrowserProfile};

fn probe(profile: &str) -> Result<(), String> {
    let client = build_client(profile, None)?;
    let (status, body) = get_text(
        &client,
        "https://tls.peet.ws/api/all",
        vec![("accept".into(), "application/json".into())],
    )?;
    if status >= 400 {
        return Err(format!("HTTP {}", status));
    }
    let value: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("解析失败: {}", e))?;

    let ja3 = value.pointer("/tls/ja3_hash").and_then(|v| v.as_str()).unwrap_or("-");
    let ja4 = value.pointer("/tls/ja4").and_then(|v| v.as_str()).unwrap_or("-");
    let akamai = value
        .pointer("/http2/akamai_fingerprint_hash")
        .and_then(|v| v.as_str())
        .unwrap_or("-");
    let ua = value.get("user_agent").and_then(|v| v.as_str()).unwrap_or("-");

    println!("档位: {}", profile);
    println!("  JA3    : {}", ja3);
    println!("  JA4    : {}", ja4);
    println!("  h2 指纹: {}", akamai);
    println!("  UA     : {}", ua);

    if let Some(frames) = value.pointer("/http2/sent_frames").and_then(|v| v.as_array()) {
        if let Some(headers) = frames
            .iter()
            .find_map(|f| f.get("headers").and_then(|h| h.as_array()))
        {
            let names: Vec<String> = headers
                .iter()
                .filter_map(|h| h.as_str())
                .filter_map(|h| h.split(':').next().map(|s| s.to_string()))
                .collect();
            println!("  头顺序 : {}", names.join(" → "));
        }
    }
    println!();
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let targets: Vec<String> = if args.is_empty() {
        BrowserProfile::ALL.iter().map(|p| p.id().to_string()).collect()
    } else {
        args
    };

    let mut failed = 0;
    for profile in targets {
        if let Err(e) = probe(&profile) {
            eprintln!("{} 失败: {}", profile, e);
            failed += 1;
        }
    }
    if failed > 0 {
        std::process::exit(1);
    }
}
