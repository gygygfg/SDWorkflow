//! 平台自动化：本机 Chrome/Edge + CDP（只实现登录/同步/发布用到的协议）。
//!
//! - 登录用**有头**浏览器，让用户自己扫码/填验证码；同步用无头；
//! - 复用 `$SDW_HOME/platforms/<id>/profile` 里的 Cookie，不把明文 token 落库；
//! - 找不到浏览器/没有图形界面时返回 `Unavailable`，不假装登录成功；
//! - 页面改版/选择器失配时返回 `NeedsUserAction` 或 `Failed`，不编造作品/指标。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio_tungstenite::tungstenite::Message;

use sdw_app::platform::PlatformSpec;
use sdw_app::ports::{
    BrowserError, BrowserResult, LoginOpen, LoginProbe, PlatformBrowser, PublishAttempt,
    PublishOutcome, PublishRequest, WorksFetch,
};

type BrowserResultAlias<T> = Result<T, String>;

const LOGIN_TEXTS: &[&str] = &[
    "扫码登录",
    "手机号登录",
    "验证码登录",
    "密码登录",
    "请登录",
    "登录后",
];

const VERIFY_TEXTS: &[&str] = &[
    "验证码",
    "安全验证",
    "滑块验证",
    "拖动滑块",
    "身份验证",
    "扫码验证",
    "请完成验证",
];

const EMPTY_HINTS: &[&str] = &[
    "还没有作品",
    "暂无作品",
    "还没有发布",
    "没有找到相关笔记",
    "暂无数据",
    "没有作品",
    "全部 0",
];

const REJECT_HINTS: &[&str] = &[
    "发布失败",
    "上传失败",
    "视频上传失败",
    "请先上传",
    "请上传视频",
    "标题不能为空",
    "请填写标题",
    "内容不能为空",
    "请填写内容",
    "网络异常",
    "操作频繁",
    "存在违规",
];

const SUCCESS_HINTS: &[&str] = &[
    "发布成功",
    "作品已发布",
    "发布完成",
    "已提交审核",
    "审核中",
    "作品已提交",
];

const LOGIN_URL_MARKERS: &[&str] = &["/login", "passport", "signin", "sign-in"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LoginVerdict {
    login_page: bool,
    verify_page: bool,
    excluded: bool,
    logged_in: bool,
}

fn classify_login_page(
    spec: &PlatformSpec,
    url: &str,
    text: &str,
    matched_cookies: &[String],
) -> LoginVerdict {
    let lower_url = url.to_ascii_lowercase();
    let strong_login_url = LOGIN_URL_MARKERS
        .iter()
        .any(|marker| lower_url.contains(marker));
    let url_marker = spec
        .content_url_markers
        .iter()
        .any(|marker| !marker.is_empty() && url.contains(marker));
    let text_marker = spec
        .content_text_markers
        .iter()
        .any(|marker| !marker.is_empty() && text.contains(marker));
    let login_text = LOGIN_TEXTS.iter().any(|marker| text.contains(marker));
    let verify_text = VERIFY_TEXTS.iter().any(|marker| text.contains(marker));
    let excluded_text = spec
        .exclude_text_markers
        .iter()
        .any(|marker| !marker.is_empty() && text.contains(marker));
    let strong_content_url = url_marker && !strong_login_url;
    let login_hint = login_text || verify_text || excluded_text;
    // A concrete management-page URL wins over generic footer/marketing words. Broad text
    // markers alone do not: login landing pages often mention the site's subject too.
    let content_evidence = strong_content_url || (text_marker && !login_hint);
    let login_page = strong_login_url || (!content_evidence && (login_text || excluded_text));
    // Creator dashboards can legitimately mention "验证码" (for example in account settings).
    // Explicit content markers win; otherwise a verification marker still means the login
    // browser is waiting for the user.
    let verify_page = !content_evidence && verify_text;
    let excluded = excluded_text && !strong_content_url;
    let logged_in = !strong_login_url
        && !login_page
        && !verify_page
        && !excluded
        && (content_evidence || (!matched_cookies.is_empty() && !login_hint));
    LoginVerdict {
        login_page,
        verify_page,
        excluded,
        logged_in,
    }
}

fn collect_cookie_names(result: &Value, out: &mut HashSet<String>) {
    if let Some(cookies) = result.get("cookies").and_then(Value::as_array) {
        for cookie in cookies {
            if let Some(name) = cookie.get("name").and_then(Value::as_str) {
                if !name.is_empty() {
                    out.insert(name.to_string());
                }
            }
        }
    }
}

/// 极简 CDP 客户端：请求/响应 + 事件缓冲。
pub struct Cdp {
    tx: mpsc::UnboundedSender<Message>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<BrowserResultAlias<Value>>>>>,
    events: Arc<Mutex<Vec<Value>>>,
    next_id: AtomicU64,
}

impl Cdp {
    async fn connect(ws_url: &str) -> BrowserResultAlias<Arc<Self>> {
        let (ws, _) = tokio_tungstenite::connect_async(ws_url)
            .await
            .map_err(|e| format!("连接 Chrome CDP 失败: {e}"))?;
        let (mut sink, mut stream) = ws.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<BrowserResultAlias<Value>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let pending2 = pending.clone();
        let events2 = events.clone();
        let tx2 = tx.clone();
        tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                if sink.send(msg).await.is_err() {
                    break;
                }
            }
        });
        tokio::spawn(async move {
            while let Some(item) = stream.next().await {
                let Ok(msg) = item else { break };
                match msg {
                    Message::Text(text) => {
                        let Ok(value) = serde_json::from_str::<Value>(&text) else {
                            continue;
                        };
                        if let Some(id) = value.get("id").and_then(Value::as_u64) {
                            if let Some(tx) = pending2.lock().await.remove(&id) {
                                let _ = tx.send(Ok(value));
                            }
                        } else if value.get("method").is_some() {
                            let mut events = events2.lock().await;
                            events.push(value);
                            if events.len() > 4000 {
                                let cut = events.len() - 4000;
                                events.drain(0..cut);
                            }
                        }
                    }
                    Message::Ping(payload) => {
                        let _ = tx2.send(Message::Pong(payload));
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            }
            let mut pending = pending2.lock().await;
            for (_, tx) in pending.drain() {
                let _ = tx.send(Err("Chrome CDP 连接已断开".into()));
            }
        });
        Ok(Arc::new(Self {
            tx,
            pending,
            events,
            next_id: AtomicU64::new(1),
        }))
    }

    async fn send(&self, method: &str, params: Value) -> BrowserResultAlias<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let payload = json!({"id": id, "method": method, "params": params});
        self.tx
            .send(Message::Text(payload.to_string()))
            .map_err(|_| "Chrome CDP 连接已关闭".to_string())?;
        match tokio::time::timeout(Duration::from_secs(30), rx).await {
            Ok(Ok(Ok(value))) => {
                if let Some(error) = value.get("error") {
                    let message = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("CDP 调用失败");
                    return Err(format!("{method}: {message}"));
                }
                Ok(value.get("result").cloned().unwrap_or(Value::Null))
            }
            Ok(Ok(Err(error))) => Err(error),
            Ok(Err(_)) => Err(format!("{method}: CDP 响应通道关闭")),
            Err(_) => Err(format!("{method}: CDP 调用超时")),
        }
    }

    async fn eval(&self, expression: &str) -> BrowserResultAlias<Value> {
        let result = self
            .send(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "returnByValue": true,
                    "awaitPromise": true,
                    "userGesture": true,
                }),
            )
            .await?;
        if let Some(details) = result.get("exceptionDetails") {
            let message = details
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("页面脚本执行失败");
            return Err(message.to_string());
        }
        Ok(result
            .get("result")
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(Value::Null))
    }

    async fn wait_ready(&self, seconds: u64) {
        for _ in 0..(seconds * 5) {
            if let Ok(value) = self.eval("document.readyState").await {
                if value.as_str().is_some_and(|s| s == "complete") {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    async fn navigate(&self, url: &str) -> BrowserResultAlias<()> {
        self.send("Page.navigate", json!({"url": url})).await?;
        self.wait_ready(15).await;
        Ok(())
    }

    async fn current_url(&self) -> String {
        self.eval("location.href")
            .await
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    }

    async fn body_text(&self) -> String {
        self.eval("document.body ? document.body.innerText : ''")
            .await
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    }

    async fn bring_to_front(&self) {
        let _ = self.send("Page.bringToFront", json!({})).await;
    }

    /// Wait until the document is complete and the top-level URL has been stable for a short
    /// window. Login pages commonly redirect once after their SPA bootstraps.
    async fn wait_for_stable_page(&self, timeout: Duration) -> String {
        const MIN_SETTLE: Duration = Duration::from_millis(900);
        let deadline = Instant::now() + timeout;
        let started = Instant::now();
        let mut last_url = String::new();
        let mut stable_since: Option<Instant> = None;
        loop {
            let url = self.current_url().await;
            let ready = self
                .eval("document.readyState")
                .await
                .ok()
                .and_then(|value| value.as_str().map(str::to_string))
                .unwrap_or_default();
            let has_body = self
                .eval("document.body ? document.body.innerText.trim().length > 0 : false")
                .await
                .ok()
                .and_then(|value| value.as_bool())
                .unwrap_or(false);
            if ready == "complete" && has_body && !url.is_empty() {
                if url == last_url {
                    if started.elapsed() >= MIN_SETTLE
                        && stable_since.is_some_and(|at| at.elapsed() >= Duration::from_millis(500))
                    {
                        return url;
                    }
                } else {
                    last_url = url;
                    stable_since = Some(Instant::now());
                }
            } else {
                stable_since = None;
            }
            if Instant::now() >= deadline {
                return last_url;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// 只返回 cookie 名，不返回值（不把登录 token 带回服务端/日志）。
    ///
    /// 同时按当前页面和整个浏览器上下文查询：登录页跳转后，目标站 cookie
    /// 可能已经写入 profile，但当前文档所在域名不一定能直接看到它。
    async fn cookie_names(&self, page_url: &str) -> Vec<String> {
        let mut names = HashSet::new();
        if !page_url.is_empty() {
            let target = json!({"urls": [page_url]});
            if let Ok(result) = self.send("Network.getCookies", target).await {
                collect_cookie_names(&result, &mut names);
            }
        }
        if let Ok(result) = self.send("Network.getAllCookies", json!({})).await {
            collect_cookie_names(&result, &mut names);
        }
        if names.is_empty() {
            if let Ok(result) = self.send("Storage.getCookies", json!({})).await {
                collect_cookie_names(&result, &mut names);
            }
        }
        let mut names: Vec<String> = names.into_iter().collect();
        names.sort();
        names
    }

    async fn clear_events(&self) {
        self.events.lock().await.clear();
    }

    /// 收集页面自己发出的、URL 命中 patterns 的 JSON 响应体。
    async fn json_responses(&self, patterns: &[String]) -> Vec<Value> {
        let events = self.events.lock().await.clone();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for event in events {
            if event.get("method").and_then(Value::as_str) != Some("Network.responseReceived") {
                continue;
            }
            let Some(params) = event.get("params") else {
                continue;
            };
            let Some(response) = params.get("response") else {
                continue;
            };
            let url = response.get("url").and_then(Value::as_str).unwrap_or("");
            let mime = response
                .get("mimeType")
                .and_then(Value::as_str)
                .unwrap_or("");
            if url.is_empty() {
                continue;
            }
            if !patterns.is_empty() && !patterns.iter().any(|p| url.contains(p.as_str())) {
                continue;
            }
            if patterns.is_empty() && !mime.contains("json") {
                continue;
            }
            let Some(request_id) = params.get("requestId").and_then(Value::as_str) else {
                continue;
            };
            if !seen.insert(request_id.to_string()) {
                continue;
            }
            let Ok(result) = self
                .send("Network.getResponseBody", json!({"requestId": request_id}))
                .await
            else {
                continue;
            };
            let Some(body) = result.get("body").and_then(Value::as_str) else {
                continue;
            };
            if body.len() > 8 * 1024 * 1024 {
                continue;
            }
            let text = if result
                .get("base64Encoded")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(body) else {
                    continue;
                };
                String::from_utf8_lossy(&raw).to_string()
            } else {
                body.to_string()
            };
            if let Ok(value) = serde_json::from_str::<Value>(&text) {
                out.push(value);
            }
            if out.len() >= 48 {
                break;
            }
        }
        out
    }

    async fn click_px(&self, x: f64, y: f64) -> BrowserResultAlias<()> {
        self.send(
            "Input.dispatchMouseEvent",
            json!({"type": "mousePressed", "x": x, "y": y, "button": "left", "clickCount": 1}),
        )
        .await?;
        tokio::time::sleep(Duration::from_millis(60)).await;
        self.send(
            "Input.dispatchMouseEvent",
            json!({"type": "mouseReleased", "x": x, "y": y, "button": "left", "clickCount": 1}),
        )
        .await?;
        Ok(())
    }

    /// 按文字找可见按钮并点真实鼠标坐标；避开导航/侧栏。
    async fn click_text(&self, label: &str) -> bool {
        let label = serde_json::to_string(label).unwrap_or_else(|_| "\"\"".into());
        let js = format!(
            r#"(() => {{
              const want = {label};
              const vis = (e) => {{
                const r = e.getBoundingClientRect();
                const cs = getComputedStyle(e);
                return r.width > 0 && r.height > 0 && cs.display !== 'none' && cs.visibility !== 'hidden';
              }};
              const inNav = (e) => !!e.closest('nav,aside,header,[class*=sidebar],[class*=side-bar],[class*=navbar],[class*=menu-item],[class*=nav-]');
              const clickable = (e) => e.closest('button,[role=button],[class*=publish],[class*=submit],[class*=btn]');
              const els = [...document.querySelectorAll('button,[role=button],div,span,a')].filter((e) => {{
                const t = (e.innerText || e.textContent || '').trim();
                if (t !== want) return false;
                if (!vis(e) || inNav(e)) return false;
                const c = clickable(e);
                return !!c && !inNav(c);
              }});
              if (!els.length) return null;
              const el = els[els.length - 1];
              el.scrollIntoView({{ block: 'center' }});
              const r = el.getBoundingClientRect();
              return {{ x: r.x + r.width / 2, y: r.y + r.height / 2 }};
            }})()"#
        );
        let Ok(Value::Object(pos)) = self.eval(&js).await else {
            return false;
        };
        let (Some(x), Some(y)) = (
            pos.get("x").and_then(Value::as_f64),
            pos.get("y").and_then(Value::as_f64),
        ) else {
            return false;
        };
        tokio::time::sleep(Duration::from_millis(250)).await;
        self.click_px(x, y).await.is_ok()
    }

    /// 受控 input/textarea 赋值：用原生 setter + input/change，React/Vue 才认。
    async fn set_input(&self, selector: &str, value: &str) -> bool {
        let selector = serde_json::to_string(selector).unwrap_or_default();
        let value = serde_json::to_string(value).unwrap_or_default();
        let js = format!(
            r#"(() => {{
              const el = document.querySelector({selector});
              if (!el) return false;
              const proto = el.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
              const setter = Object.getOwnPropertyDescriptor(proto, 'value')?.set;
              el.focus();
              if (setter) setter.call(el, {value}); else el.value = {value};
              el.dispatchEvent(new Event('input', {{ bubbles: true }}));
              el.dispatchEvent(new Event('change', {{ bubbles: true }}));
              el.blur();
              return true;
            }})()"#
        );
        self.eval(&js)
            .await
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    /// 富文本编辑器：先清空再真实输入，编辑器才会更新自身状态。
    async fn fill_editor(&self, selector: &str, text: &str) -> bool {
        let selector = serde_json::to_string(selector).unwrap_or_default();
        let js = format!(
            r#"(() => {{
              const el = document.querySelector({selector});
              if (!el) return false;
              el.focus();
              const sel = window.getSelection();
              const range = document.createRange();
              range.selectNodeContents(el);
              sel.removeAllRanges();
              sel.addRange(range);
              document.execCommand('delete', false);
              return true;
            }})()"#
        );
        let ok = self
            .eval(&js)
            .await
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if !ok {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let _ = self.send("Input.insertText", json!({"text": text})).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        // 兜底：编辑器没接住真实输入时直接写文本 + input 事件。
        let value = serde_json::to_string(text).unwrap_or_default();
        let js2 = format!(
            r#"(() => {{
              const el = document.querySelector({selector});
              if (!el) return;
              if (!(el.innerText || '').trim()) {{
                el.innerText = {value};
                el.dispatchEvent(new InputEvent('input', {{ bubbles: true, data: {value} }}));
              }}
            }})()"#
        );
        let _ = self.eval(&js2).await;
        true
    }

    async fn press_escape(&self) {
        for kind in ["keyDown", "keyUp"] {
            let _ = self
                .send(
                    "Input.dispatchKeyEvent",
                    json!({"type": kind, "key": "Escape", "code": "Escape", "windowsVirtualKeyCode": 27}),
                )
                .await;
        }
    }

    async fn has_selector(&self, selector: &str) -> bool {
        if selector.trim().is_empty() {
            return false;
        }
        let selector = serde_json::to_string(selector).unwrap_or_default();
        self.eval(&format!("(() => !!document.querySelector({selector}))()"))
            .await
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    async fn scroll_down(&self) {
        let _ = self
            .eval(
                "(() => { window.scrollTo(0, Math.min(document.body.scrollHeight, window.scrollY + 1200)); return true; })()",
            )
            .await;
    }
}

pub struct Browser {
    child: Child,
    pub cdp: Arc<Cdp>,
    pub profile: PathBuf,
    pub port: u16,
    pub headless: bool,
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Browser {
    /// 让 Chrome 自己退出（会 flush profile/cookie），超时再强杀。
    async fn shutdown(mut self) {
        let _ = self.cdp.send("Browser.close", json!({})).await;
        for _ in 0..30 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    async fn launch(profile: &Path, headless: bool) -> BrowserResultAlias<Self> {
        let bin = chrome_bin().ok_or_else(|| {
            "没有找到 Chrome/Edge。设置 SDW_CHROME 指向浏览器，或安装 Chrome / 使用 Windows 自带 Edge"
                .to_string()
        })?;
        std::fs::create_dir_all(profile).map_err(|e| format!("创建浏览器 profile 失败: {e}"))?;
        let port = free_port()?;
        let mut cmd = Command::new(&bin);
        cmd.arg(format!("--remote-debugging-port={port}"))
            .arg(format!("--user-data-dir={}", profile.to_string_lossy()))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-networking",
                "--disable-sync",
                "--disable-default-apps",
                "--disable-extensions",
                "--disable-component-update",
                "--disable-features=Translate",
                "--disable-dev-shm-usage",
                "--disable-background-timer-throttling",
                "--disable-backgrounding-occluded-windows",
                "--disable-renderer-backgrounding",
                "--disable-ipc-flooding-protection",
                "--window-size=1440,900",
            ]);
        if headless {
            cmd.args(["--headless=new", "--disable-gpu"]);
        }
        #[cfg(unix)]
        if unsafe { libc::geteuid() } == 0 {
            cmd.arg("--no-sandbox");
        }
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Chrome 是 GUI 程序，但从 GUI 子系统进程里启动子进程时仍统一禁止控制台窗口。
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().map_err(|e| format!("启动浏览器失败: {e}"))?;

        let base = format!("http://127.0.0.1:{port}");
        let client = reqwest::Client::new();
        let mut version = Value::Null;
        for _ in 0..80 {
            tokio::time::sleep(Duration::from_millis(250)).await;
            if let Ok(resp) = client.get(format!("{base}/json/version")).send().await {
                if let Ok(value) = resp.json::<Value>().await {
                    version = value;
                    break;
                }
            }
            if let Ok(Some(_)) = child.try_wait() {
                return Err(format!(
                    "浏览器启动后立即退出（{}）。没有图形界面时可以设置 SDW_PLATFORM_HEADLESS=1",
                    bin.to_string_lossy()
                ));
            }
        }
        if version.is_null() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "浏览器没有在 20 秒内打开调试端口（{}）",
                bin.to_string_lossy()
            ));
        }

        let mut page_ws: Option<String> = None;
        let mut page_target: Option<String> = None;
        if let Ok(resp) = client
            .put(format!("{base}/json/new?about:blank"))
            .send()
            .await
        {
            if let Ok(value) = resp.json::<Value>().await {
                page_ws = value
                    .get("webSocketDebuggerUrl")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                page_target = value.get("id").and_then(Value::as_str).map(str::to_string);
            }
        }
        let page_ws = if let Some(ws) = page_ws {
            ws
        } else {
            let list = client
                .get(format!("{base}/json/list"))
                .send()
                .await
                .map_err(|e| format!("读取浏览器标签失败: {e}"))?
                .json::<Value>()
                .await
                .map_err(|e| format!("解析浏览器标签失败: {e}"))?;
            let page = list
                .as_array()
                .and_then(|items| {
                    items
                        .iter()
                        .find(|x| x.get("type").and_then(Value::as_str) == Some("page"))
                })
                .cloned()
                .ok_or_else(|| "浏览器没有可用页面".to_string())?;
            page_target = page.get("id").and_then(Value::as_str).map(str::to_string);
            page.get("webSocketDebuggerUrl")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| "浏览器没有可用页面".to_string())?
        };
        if let Some(id) = page_target {
            let _ = client
                .get(format!("{base}/json/activate/{id}"))
                .send()
                .await;
        }
        let cdp = Cdp::connect(&page_ws).await?;
        let _ = cdp.send("Page.enable", json!({})).await;
        let _ = cdp.send("Page.bringToFront", json!({})).await;
        let _ = cdp.send("Runtime.enable", json!({})).await;
        let _ = cdp.send("Network.enable", json!({})).await;
        let _ = cdp
            .send(
                "Emulation.setDeviceMetricsOverride",
                json!({"width":1440,"height":900,"deviceScaleFactor":1,"mobile":false}),
            )
            .await;
        Ok(Self {
            child,
            cdp,
            profile: profile.to_path_buf(),
            port,
            headless,
        })
    }
}

struct LiveBrowser {
    browser: Browser,
}

fn alive(browser: &mut Browser) -> bool {
    !matches!(browser.child.try_wait(), Ok(Some(_)))
}

pub struct PlatformCdp {
    sessions: Mutex<HashMap<String, LiveBrowser>>,
}

impl Default for PlatformCdp {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformCdp {
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
        }
    }

    async fn ensure<'a>(
        &self,
        sessions: &'a mut HashMap<String, LiveBrowser>,
        platform: &str,
        profile_dir: &Path,
        headless: bool,
    ) -> BrowserResult<&'a mut Browser> {
        let reuse = sessions
            .get_mut(platform)
            .map(|live| alive(&mut live.browser))
            .unwrap_or(false);
        if !reuse {
            sessions.remove(platform);
            let browser = Browser::launch(profile_dir, headless)
                .await
                .map_err(BrowserError::Unavailable)?;
            sessions.insert(platform.to_string(), LiveBrowser { browser });
        }
        Ok(&mut sessions.get_mut(platform).expect("刚插入的会话").browser)
    }

    async fn probe(spec: &PlatformSpec, cdp: &Cdp) -> BrowserResultAlias<LoginProbe> {
        let url = cdp.current_url().await;
        let text = cdp.body_text().await;
        let cookies = cdp.cookie_names(&url).await;
        let matched: Vec<String> = cookies
            .iter()
            .filter(|name| {
                spec.cookie_names
                    .iter()
                    .any(|want| want.eq_ignore_ascii_case(name))
            })
            .cloned()
            .collect();
        let verdict = classify_login_page(spec, &url, &text, &matched);
        let message = if verdict.logged_in {
            "已检测到登录态".to_string()
        } else if verdict.login_page {
            "还在登录/验证页，请在浏览器里完成扫码或验证码".to_string()
        } else if verdict.verify_page {
            "平台要求安全验证，请在浏览器里完成滑块或验证码".to_string()
        } else if verdict.excluded {
            "页面出现登录/营销提示，尚未进入作品管理页".to_string()
        } else if url.is_empty() {
            "登录窗口还没有加载出页面".to_string()
        } else {
            format!(
                "未检测到登录态（当前页面 {}）；如果已经扫码，等页面跳转后再刷新",
                short_url(&url)
            )
        };
        Ok(LoginProbe {
            logged_in: verdict.logged_in,
            url,
            cookie_count: cookies.len() as i64,
            matched_cookies: matched,
            message,
        })
    }
}

#[async_trait]
impl PlatformBrowser for PlatformCdp {
    async fn open_login(
        &self,
        spec: &PlatformSpec,
        profile_dir: &Path,
        login_script: Option<&Path>,
    ) -> BrowserResult<LoginOpen> {
        let force_headless = std::env::var("SDW_PLATFORM_HEADLESS")
            .map(|v| v.trim() == "1")
            .unwrap_or(false);
        if !force_headless && !has_display() {
            return Err(BrowserError::Unavailable(
                "没有可用的图形界面（DISPLAY 为空），无法打开人工登录窗口。请在有桌面的机器上登录，或设置 SDW_PLATFORM_HEADLESS=1 只做流程联调（无法扫码）"
                    .into(),
            ));
        }
        let headless = force_headless;

        let mut sessions = self.sessions.lock().await;
        let reused = sessions
            .get_mut(&spec.id)
            .map(|live| alive(&mut live.browser))
            .unwrap_or(false);
        let (cdp, message) = if reused {
            let browser = &mut sessions.get_mut(&spec.id).expect("会话存在").browser;
            (browser.cdp.clone(), "复用已打开的登录窗口".to_string())
        } else {
            sessions.remove(&spec.id);
            let browser = Browser::launch(profile_dir, headless)
                .await
                .map_err(BrowserError::Unavailable)?;
            let cdp = browser.cdp.clone();
            sessions.insert(spec.id.clone(), LiveBrowser { browser });
            let message = if headless {
                "已打开无头登录窗口（SDW_PLATFORM_HEADLESS=1）：无法扫码，只用于流程联调"
                    .to_string()
            } else {
                "登录窗口已打开：请在浏览器里扫码或填验证码".to_string()
            };
            (cdp, message)
        };

        cdp.navigate(&spec.login_url)
            .await
            .map_err(BrowserError::Failed)?;
        cdp.wait_for_stable_page(Duration::from_secs(5)).await;
        cdp.bring_to_front().await;
        if let Some(path) = login_script {
            let source = tokio::fs::read_to_string(path).await.map_err(|error| {
                BrowserError::Failed(format!("读取登录脚本失败（{}）：{error}", path.display()))
            })?;
            if !source.trim().is_empty() {
                cdp.eval(&source).await.map_err(|error| {
                    BrowserError::Failed(format!("执行登录脚本失败（{}）：{error}", path.display()))
                })?;
            }
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
        cdp.bring_to_front().await;
        let url = cdp.current_url().await;
        Ok(LoginOpen {
            url,
            reused,
            headed: !headless,
            message,
        })
    }

    async fn probe_login(&self, spec: &PlatformSpec) -> BrowserResult<LoginProbe> {
        let mut sessions = self.sessions.lock().await;
        let Some(live) = sessions.get_mut(&spec.id) else {
            return Err(BrowserError::Failed(
                "当前没有打开的登录窗口，先发起登录".into(),
            ));
        };
        if !alive(&mut live.browser) {
            sessions.remove(&spec.id);
            return Err(BrowserError::Failed(
                "登录浏览器已退出，请重新发起登录".into(),
            ));
        }
        let probe = Self::probe(spec, &live.browser.cdp)
            .await
            .map_err(BrowserError::Failed)?;
        Ok(probe)
    }

    async fn close(&self, platform: &str) -> BrowserResult<()> {
        let mut sessions = self.sessions.lock().await;
        if let Some(live) = sessions.remove(platform) {
            live.browser.shutdown().await;
        }
        Ok(())
    }

    async fn fetch_works(
        &self,
        spec: &PlatformSpec,
        profile_dir: &Path,
    ) -> BrowserResult<WorksFetch> {
        let mut sessions = self.sessions.lock().await;
        let browser = self
            .ensure(&mut sessions, &spec.id, profile_dir, true)
            .await?;
        let cdp = browser.cdp.clone();
        cdp.clear_events().await;
        cdp.navigate(&spec.data_url)
            .await
            .map_err(BrowserError::Failed)?;
        tokio::time::sleep(Duration::from_secs(4)).await;
        for _ in 0..2 {
            cdp.scroll_down().await;
            tokio::time::sleep(Duration::from_millis(1600)).await;
        }
        let api_bodies = cdp.json_responses(&spec.data_url_patterns).await;
        let url = cdp.current_url().await;
        let text = cdp.body_text().await;
        if url.contains("/login")
            || url.contains("passport")
            || LOGIN_TEXTS.iter().any(|marker| text.contains(marker))
        {
            return Err(BrowserError::NeedsLogin(format!(
                "{} 的登录态已失效，重新登录后再同步",
                spec.label
            )));
        }
        let data_url_ok = url.contains(&spec.data_url)
            || spec
                .content_url_markers
                .iter()
                .any(|marker| !marker.is_empty() && url.contains(marker));
        let text_ok = spec
            .content_text_markers
            .iter()
            .any(|marker| !marker.is_empty() && text.contains(marker));
        if !data_url_ok && !text_ok {
            return Err(BrowserError::Failed(format!(
                "没有进入 {} 的作品管理页（当前 {}）；页面可能改版或需要重新登录",
                spec.label,
                short_url(&url)
            )));
        }

        let dom_items = match cdp.eval(DOM_WORKS_JS).await {
            Ok(Value::Array(items)) => items,
            _ => Vec::new(),
        };
        let empty_confirmed = EMPTY_HINTS.iter().any(|hint| text.contains(hint));
        if api_bodies.is_empty() && dom_items.is_empty() {
            if empty_confirmed {
                return Ok(WorksFetch {
                    url,
                    source: "none".into(),
                    api_bodies,
                    dom_items,
                    note: "账号下还没有已发布的作品".into(),
                });
            }
            return Err(BrowserError::Failed(format!(
                "没有抓到 {} 的作品列表接口响应，页面里也没有作品节点；可能页面改版或未开通数据权限",
                spec.label
            )));
        }
        let source = if !api_bodies.is_empty() { "api" } else { "dom" };
        Ok(WorksFetch {
            url,
            source: source.into(),
            api_bodies,
            dom_items,
            note: String::new(),
        })
    }

    async fn publish(
        &self,
        spec: &PlatformSpec,
        profile_dir: &Path,
        request: &PublishRequest,
    ) -> BrowserResult<PublishAttempt> {
        let mut sessions = self.sessions.lock().await;
        let headless = !has_display();
        let browser = self
            .ensure(&mut sessions, &spec.id, profile_dir, headless)
            .await?;
        let cdp = browser.cdp.clone();
        cdp.navigate(&request.publish_url)
            .await
            .map_err(BrowserError::Failed)?;
        tokio::time::sleep(Duration::from_secs(3)).await;

        // 平台会把上次没发完的内容存成草稿；这次从素材库重新发，先放弃旧草稿。
        let text = cdp.body_text().await;
        if text.contains("继续编辑") && text.contains("放弃") {
            let _ = cdp.click_text("放弃").await;
            tokio::time::sleep(Duration::from_millis(700)).await;
        }

        if !cdp.has_selector(&request.selectors.file_input).await {
            for label in &request.selectors.upload_entry_labels {
                if cdp.click_text(label).await {
                    tokio::time::sleep(Duration::from_millis(800)).await;
                    break;
                }
            }
        }
        if let Err(message) =
            set_file_input(&cdp, &request.selectors.file_input, &request.file_path).await
        {
            return Ok(PublishAttempt {
                outcome: PublishOutcome::NeedsUserAction,
                message,
                remote_id: None,
                url: None,
            });
        }

        let ready_selector = if !request.selectors.title.is_empty() {
            request.selectors.title.clone()
        } else {
            request.selectors.desc.clone()
        };
        let mut ready = false;
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let body = cdp.body_text().await;
            if let Some(verify) = verify_hint(&body) {
                return Ok(PublishAttempt {
                    outcome: PublishOutcome::NeedsUserAction,
                    message: format!("发布页要求人工验证：{verify}"),
                    remote_id: None,
                    url: Some(cdp.current_url().await),
                });
            }
            if let Some(reason) = reject_hint(&body) {
                return Ok(PublishAttempt {
                    outcome: PublishOutcome::Failed,
                    message: reason,
                    remote_id: None,
                    url: Some(cdp.current_url().await),
                });
            }
            if cdp.has_selector(&ready_selector).await {
                ready = true;
                break;
            }
        }
        if !ready {
            return Ok(PublishAttempt {
                outcome: PublishOutcome::NeedsUserAction,
                message: "上传后没有等到发布表单（视频可能还在上传或页面改版）；请在打开的浏览器里人工确认"
                    .into(),
                remote_id: None,
                url: Some(cdp.current_url().await),
            });
        }

        if !request.selectors.title.is_empty() && !request.title.is_empty() {
            let _ = cdp
                .set_input(&request.selectors.title, &request.title)
                .await;
        }
        let tags_text = request
            .tags
            .iter()
            .map(|tag| format!("#{tag}"))
            .collect::<Vec<_>>()
            .join(" ");
        let desc = match (request.desc.trim().is_empty(), tags_text.is_empty()) {
            (true, true) => String::new(),
            (true, false) => tags_text,
            (false, true) => request.desc.trim().to_string(),
            (false, false) => format!("{}\n{}", request.desc.trim(), tags_text),
        };
        if !desc.is_empty() && !request.selectors.desc.is_empty() {
            let _ = cdp.fill_editor(&request.selectors.desc, &desc).await;
        }
        if let Some(cover) = &request.cover_path {
            // 封面输入框各平台不一样；找不到就跳过，不假装设置成功。
            let _ = set_file_input(&cdp, "input[type=file][accept*=\"image\"]", cover).await;
        }
        cdp.press_escape().await;

        // 等上传完成：发布按钮可点，或页面出现「上传成功」。
        let mut uploaded = false;
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let body = cdp.body_text().await;
            if let Some(verify) = verify_hint(&body) {
                return Ok(PublishAttempt {
                    outcome: PublishOutcome::NeedsUserAction,
                    message: format!("发布页要求人工验证：{verify}"),
                    remote_id: None,
                    url: Some(cdp.current_url().await),
                });
            }
            if body.contains("上传成功") || body.contains("上传完成") || body.contains("重新上传")
            {
                uploaded = true;
                break;
            }
            let disabled = cdp
                .eval(
                    "(() => { const b=[...document.querySelectorAll('button')].find(x=>/^发布$/.test((x.innerText||'').trim())); return b ? !!b.disabled : null; })()",
                )
                .await
                .ok();
            if disabled == Some(json!(false)) {
                uploaded = true;
                break;
            }
        }
        if !uploaded {
            return Ok(PublishAttempt {
                outcome: PublishOutcome::NeedsUserAction,
                message: "表单已填写，但还没检测到上传完成；请等进度条走完再在浏览器里点发布"
                    .into(),
                remote_id: None,
                url: Some(cdp.current_url().await),
            });
        }

        let mut clicked = false;
        for label in &request.selectors.submit_labels {
            if cdp.click_text(label).await {
                clicked = true;
                break;
            }
        }
        if !clicked {
            return Ok(PublishAttempt {
                outcome: PublishOutcome::NeedsUserAction,
                message: "表单已填好，但没有找到「发布」按钮（页面可能改版）；请人工点发布".into(),
                remote_id: None,
                url: Some(cdp.current_url().await),
            });
        }

        for _ in 0..20 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let body = cdp.body_text().await;
            if let Some(verify) = second_confirm_hint(&body) {
                return Ok(PublishAttempt {
                    outcome: PublishOutcome::NeedsUserAction,
                    message: format!("发布后出现二次确认：{verify}；已停下，请人工确认"),
                    remote_id: None,
                    url: Some(cdp.current_url().await),
                });
            }
            if let Some(reason) = reject_hint(&body) {
                return Ok(PublishAttempt {
                    outcome: PublishOutcome::Failed,
                    message: reason,
                    remote_id: None,
                    url: Some(cdp.current_url().await),
                });
            }
            if SUCCESS_HINTS.iter().any(|hint| body.contains(hint)) {
                let url = cdp.current_url().await;
                let remote_id = remote_id_from_url(&url);
                return Ok(PublishAttempt {
                    outcome: PublishOutcome::Published,
                    message: "平台页面出现发布成功提示".into(),
                    remote_id,
                    url: Some(url),
                });
            }
        }
        let url = cdp.current_url().await;
        if !url.contains("/upload") && !url.contains("/publish") && !url.contains("book-manage") {
            return Ok(PublishAttempt {
                outcome: PublishOutcome::Published,
                message: "已离开发布页，平台没有给出明确拒绝文案".into(),
                remote_id: remote_id_from_url(&url),
                url: Some(url),
            });
        }
        Ok(PublishAttempt {
            outcome: PublishOutcome::NeedsUserAction,
            message: "点了发布，但没有看到明确的成功/失败提示；请到平台后台确认".into(),
            remote_id: None,
            url: Some(url),
        })
    }
}

fn verify_hint(text: &str) -> Option<String> {
    VERIFY_TEXTS
        .iter()
        .find(|marker| text.contains(*marker))
        .map(|marker| (*marker).to_string())
}

fn second_confirm_hint(text: &str) -> Option<String> {
    ["确认发布", "确定发布", "继续发布", "确认上传"]
        .iter()
        .find(|marker| text.contains(*marker))
        .map(|marker| (*marker).to_string())
}

fn reject_hint(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.chars().count() > 60 {
            continue;
        }
        if REJECT_HINTS.iter().any(|marker| line.contains(*marker)) {
            return Some(line.to_string());
        }
    }
    None
}

fn remote_id_from_url(url: &str) -> Option<String> {
    const NOT_IDS: &[&str] = &[
        "publish",
        "upload",
        "manage",
        "content",
        "notemanage",
        "login",
        "home",
        "index",
    ];
    let trimmed = url.split(['?', '#']).next().unwrap_or(url);
    let candidate = trimmed.rsplit('/').find(|part| {
        part.chars().count() >= 6
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            && !NOT_IDS.contains(&part.to_ascii_lowercase().as_str())
    })?;
    Some(candidate.to_string())
}

fn short_url(url: &str) -> String {
    url.chars().take(120).collect()
}

async fn set_file_input(cdp: &Cdp, selector: &str, path: &Path) -> Result<(), String> {
    let _ = cdp.send("DOM.enable", json!({})).await;
    let doc = cdp
        .send("DOM.getDocument", json!({"depth": 1}))
        .await
        .map_err(|e| format!("读取 DOM 失败: {e}"))?;
    let root = doc
        .get("root")
        .and_then(|r| r.get("nodeId"))
        .and_then(Value::as_i64)
        .ok_or("DOM 没有 root")?;
    let candidates = [
        selector.to_string(),
        "input[type=file]".to_string(),
        "input[type=file][accept*=\"video\"]".to_string(),
    ];
    for candidate in candidates {
        if candidate.trim().is_empty() {
            continue;
        }
        let query = cdp
            .send(
                "DOM.querySelector",
                json!({"nodeId": root, "selector": candidate}),
            )
            .await
            .map_err(|e| format!("查找文件输入框失败: {e}"))?;
        let node = query.get("nodeId").and_then(Value::as_i64).unwrap_or(0);
        if node == 0 {
            continue;
        }
        cdp.send(
            "DOM.setFileInputFiles",
            json!({"nodeId": node, "files": [path.to_string_lossy()]}),
        )
        .await
        .map_err(|e| format!("设置上传文件失败: {e}"))?;
        return Ok(());
    }
    Err("发布页没有文件输入框（可能需要先点「上传视频」，或页面改版）；请在浏览器里人工上传".into())
}

const DOM_WORKS_JS: &str = r#"(() => {
  const seen = new Set();
  const out = [];
  const anchors = [...document.querySelectorAll('a[href]')];
  for (const a of anchors) {
    const href = a.href || '';
    if (!/\/video\/|\/note\/|\/short-video\/|\/explore\/|\/work\/|\/playlet\//i.test(href)) continue;
    if (seen.has(href)) continue;
    seen.add(href);
    const card = a.closest('li,article,[class*=item],[class*=card],[class*=work]') || a;
    const text = (card.innerText || a.innerText || '').trim().split('\n')[0].slice(0, 120);
    const img = card.querySelector('img');
    const idMatch = href.match(/(?:video|note|explore|short-video|work|playlet)\/([0-9a-zA-Z_-]+)/);
    const id = idMatch ? idMatch[1] : '';
    if (!text && !img) continue;
    out.push({
      platform_work_id: id,
      title: text,
      url: href,
      cover_url: img ? (img.currentSrc || img.src || '') : ''
    });
    if (out.length >= 100) break;
  }
  return out;
})()"#;

fn free_port() -> BrowserResultAlias<u16> {
    let listener =
        std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| format!("分配调试端口失败: {e}"))?;
    Ok(listener.local_addr().map_err(|e| e.to_string())?.port())
}

fn has_display() -> bool {
    #[cfg(target_os = "linux")]
    {
        let display = std::env::var("DISPLAY").unwrap_or_default();
        let wayland = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
        !display.trim().is_empty() || !wayland.trim().is_empty()
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

fn chrome_bin() -> Option<PathBuf> {
    if let Ok(value) = std::env::var("SDW_CHROME") {
        let path = PathBuf::from(value.trim());
        if path.is_file() {
            return Some(path);
        }
    }
    #[cfg(windows)]
    {
        let prefer_edge = std::env::var("SDW_BROWSER")
            .map(|v| !v.trim().eq_ignore_ascii_case("chrome"))
            .unwrap_or(true);
        let mut chrome = Vec::new();
        let mut edge = Vec::new();
        for base in [
            std::env::var("PROGRAMFILES").ok(),
            std::env::var("PROGRAMFILES(X86)").ok(),
            std::env::var("LOCALAPPDATA").ok(),
        ]
        .into_iter()
        .flatten()
        {
            chrome.push(PathBuf::from(&base).join("Google/Chrome/Application/chrome.exe"));
            edge.push(PathBuf::from(&base).join("Microsoft/Edge/Application/msedge.exe"));
        }
        let mut candidates = Vec::new();
        if prefer_edge {
            candidates.extend(edge);
            candidates.extend(chrome);
        } else {
            candidates.extend(chrome);
            candidates.extend(edge);
        }
        return candidates.into_iter().find(|p| p.is_file());
    }
    #[cfg(target_os = "macos")]
    {
        return [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file());
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        [
            "/usr/bin/google-chrome",
            "/usr/bin/google-chrome-stable",
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
            "/usr/bin/microsoft-edge",
        ]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn serve(html: &str, api_json: &str) -> std::net::SocketAddr {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let html = html.to_string();
        let api_json = api_json.to_string();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(12) {
                let Ok(mut stream) = stream else { continue };
                let mut buf = [0u8; 4096];
                let read = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..read]);
                let path = request
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                let (kind, body) = if path.starts_with("/api/") {
                    ("application/json", api_json.as_str())
                } else {
                    ("text/html; charset=utf-8", html.as_str())
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        addr
    }

    #[tokio::test]
    async fn headless_chrome_reads_page_markers_and_file_input() {
        if chrome_bin().is_none() {
            eprintln!("skip: 本机没有 Chrome/Edge");
            return;
        }
        let addr = serve(
            "<html><head><title>SDW 平台测试</title></head><body>\
             <h1>作品管理</h1><p id=mark>已登录示例页</p>\
             <input type=file id=f accept=video/*>\
             <a href=\"/video/741234567890\">示例作品</a>\
             <script>fetch('/api/works').then(r=>r.json()).then(j=>{window.__works=j});</script>\
             </body></html>",
            "{\"photoList\":[{\"photoId\":\"741234567890\",\"caption\":\"本地示例\"}]}",
        );
        let dir = std::env::temp_dir().join(format!("sdw-platform-cdp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let browser = match Browser::launch(&dir, true).await {
            Ok(browser) => browser,
            Err(error) => {
                eprintln!("skip: {error}");
                return;
            }
        };
        browser
            .cdp
            .navigate(&format!("http://{addr}/creator/content"))
            .await
            .unwrap();
        let text = browser.cdp.body_text().await;
        assert!(text.contains("作品管理"), "{text}");
        let url = browser.cdp.current_url().await;
        assert!(url.contains("/creator/content"), "{url}");

        // 真实 CDP 设置文件：造一个临时视频文件，DOM.setFileInputFiles 后 files.length 应为 1。
        let video = dir.join("sample.mp4");
        std::fs::write(&video, b"not-a-real-video-but-enough-for-input").unwrap();
        set_file_input(&browser.cdp, "input[type=file]", &video)
            .await
            .unwrap();
        let files = browser
            .cdp
            .eval("document.querySelector('input[type=file]').files.length")
            .await
            .unwrap();
        assert_eq!(files.as_i64(), Some(1));

        // 页面自己的 fetch 响应能被网络缓冲按 URL 片段抓到。
        let bodies = browser.cdp.json_responses(&["/api/".into()]).await;
        assert_eq!(bodies.len(), 1, "{bodies:?}");
        assert_eq!(bodies[0]["photoList"][0]["caption"], "本地示例");

        // 登录态按 URL/文案标记判定：本页命中 content_url_markers + 正文标记。
        let mut spec =
            sdw_app::platform::PlatformCatalog::from_yaml(sdw_app::platform::EMBEDDED_PLATFORMS)
                .unwrap()
                .get("douyin")
                .unwrap()
                .clone();
        spec.content_url_markers = vec!["/creator/content".into()];
        spec.content_text_markers = vec!["作品管理".into()];
        spec.exclude_text_markers = vec!["扫码登录".into()];
        let probe = PlatformCdp::probe(&spec, &browser.cdp).await.unwrap();
        assert!(probe.logged_in, "{probe:?}");
        assert!(probe.cookie_count >= 0);
        drop(browser);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_id_is_read_from_work_url() {
        assert_eq!(
            remote_id_from_url("https://www.douyin.com/video/741234567890?x=1"),
            Some("741234567890".into())
        );
        assert_eq!(
            remote_id_from_url("https://creator.xiaohongshu.com/publish"),
            None
        );
    }

    #[test]
    fn creator_dashboard_with_verification_word_still_counts_as_logged_in() {
        let mut spec =
            sdw_app::platform::PlatformCatalog::from_yaml(sdw_app::platform::EMBEDDED_PLATFORMS)
                .unwrap()
                .get("douyin")
                .unwrap()
                .clone();
        spec.content_url_markers = vec!["/creator/content".into()];
        let verdict = classify_login_page(
            &spec,
            "https://creator.douyin.com/creator/content",
            "作品管理 · 账号安全验证码设置",
            &[],
        );
        assert!(verdict.logged_in, "{verdict:?}");
        assert!(!verdict.verify_page);
    }

    #[test]
    fn login_and_verification_pages_are_not_misread_as_logged_in() {
        let spec =
            sdw_app::platform::PlatformCatalog::from_yaml(sdw_app::platform::EMBEDDED_PLATFORMS)
                .unwrap()
                .get("shortdramas")
                .unwrap()
                .clone();
        let login = classify_login_page(
            &spec,
            "https://www.shortdramas.com/page/login",
            "扫码登录 短剧 数据",
            &[],
        );
        assert!(!login.logged_in, "{login:?}");
        assert!(login.login_page);

        let verify = classify_login_page(
            &spec,
            "https://www.shortdramas.com/",
            "请完成安全验证 滑块验证",
            &[],
        );
        assert!(!verify.logged_in, "{verify:?}");
        assert!(verify.verify_page);
    }

    #[test]
    fn management_url_wins_over_generic_marketing_footer() {
        let spec =
            sdw_app::platform::PlatformCatalog::from_yaml(sdw_app::platform::EMBEDDED_PLATFORMS)
                .unwrap()
                .get("kuaishou")
                .unwrap()
                .clone();
        let verdict = classify_login_page(
            &spec,
            "https://cp.kuaishou.com/article/manage/video",
            "作品管理 素材库",
            &[],
        );
        assert!(verdict.logged_in, "{verdict:?}");
    }

    #[test]
    fn hints_do_not_misread_success_as_failure() {
        assert_eq!(verify_hint("请完成安全验证"), Some("安全验证".into()));
        assert_eq!(
            reject_hint("发布失败：标题不能为空"),
            Some("发布失败：标题不能为空".into())
        );
        assert_eq!(reject_hint("审核中"), None);
        assert_eq!(second_confirm_hint("确定发布"), Some("确定发布".into()));
    }
}
