//! 公网 P2P 验收探针：拿一个 ticket 连上去，发一条 HTTP 请求。
//!
//! ```bash
//! cargo run -p sdwd --example p2p_probe -- '<ticket json>' /api/v1/health
//! SDW_P2P_RELAY=<relay-url> cargo run -p sdwd --example p2p_probe -- ticket.json
//! ```
//!
//! 输出：
//! - 连接用了哪条路（直连/relay）；
//! - HTTP 状态行和响应体前 2KB。

use std::time::Duration;

use iroh::endpoint::presets;
use iroh::{Endpoint, EndpointAddr, RelayConfig, RelayMap, RelayMode};

const ALPN: &[u8] = b"sdw/tcp/1";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let raw = args.next().unwrap_or_else(|| usage());
    let path = args.next().unwrap_or_else(|| "/api/v1/health".to_string());
    let raw = if std::path::Path::new(&raw).is_file() {
        std::fs::read_to_string(&raw)?
    } else {
        raw
    };
    let ticket: EndpointAddr = serde_json::from_str(&raw)?;

    let relay = std::env::var("SDW_P2P_RELAY").unwrap_or_default();
    let mut builder = Endpoint::builder(presets::Minimal).alpns(vec![ALPN.to_vec()]);
    if !relay.trim().eq_ignore_ascii_case("off") {
        let map = RelayMap::empty();
        for part in relay.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let url = if part.ends_with('/') {
                part.to_string()
            } else {
                format!("{part}/")
            };
            let parsed: iroh::RelayUrl = url.parse()?;
            map.insert(
                parsed.clone(),
                std::sync::Arc::new(RelayConfig::new(parsed, None)),
            );
        }
        builder = builder.relay_mode(RelayMode::Custom(map));
    }
    let endpoint = builder.bind().await?;
    endpoint.online().await;
    eprintln!("client endpoint: {}", endpoint.id());

    let started = std::time::Instant::now();
    let conn =
        tokio::time::timeout(Duration::from_secs(20), endpoint.connect(ticket, ALPN)).await??;
    eprintln!(
        "connected in {} ms, path={:?}",
        started.elapsed().as_millis(),
        conn.paths()
            .iter()
            .map(|p| {
                format!(
                    "{}{}",
                    p.remote_addr(),
                    if p.is_selected() { "*" } else { "" }
                )
            })
            .collect::<Vec<_>>()
    );
    let (mut send, mut recv) = conn.open_bi().await?;
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: p2p\r\nConnection: close\r\nAccept: */*\r\n\r\n");
    send.write_all(request.as_bytes()).await?;
    // 模拟真实客户端：先等响应，再结束发送方向（WebView 也不会先 FIN）。
    let mut body = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match tokio::time::timeout(
            Duration::from_secs(5),
            tokio::io::AsyncReadExt::read(&mut recv, &mut buf),
        )
        .await
        {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(n)) => {
                body.extend_from_slice(&buf[..n]);
                if body.len() > 256 * 1024 {
                    break;
                }
                // 头 + content-length 都到齐就停。
                if let Some(pos) = body.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&body[..pos]);
                    let len = head
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|v| v.trim().parse::<usize>().ok())
                        })
                        .unwrap_or(0);
                    if body.len() >= pos + 4 + len {
                        break;
                    }
                }
            }
            Ok(Err(error)) => return Err(error.into()),
        }
    }
    send.finish()?;
    let text = String::from_utf8_lossy(&body);
    println!("{}", text.chars().take(2048).collect::<String>());
    Ok(())
}

fn usage() -> String {
    eprintln!("用法: p2p_probe <ticket.json|ticket-json> [path]");
    std::process::exit(2);
}
