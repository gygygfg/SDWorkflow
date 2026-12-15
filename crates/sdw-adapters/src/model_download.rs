//! 模型文件下载适配器：ModelScope / hf-mirror 的 HTTP 下载。
//!
//! 只负责把字节追加到调用方给的 `.part` 文件；体积/sha256 校验和应用层改名
//! 由 `sdw-app::models` 完成。支持 Range 续传、响应头与正文停顿超时。

use std::path::Path;
use std::time::Duration;

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;

use sdw_app::models::ModelFetcher;

/// 单次连接的超时；大文件下载本身不设总时长上限。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const HEADER_TIMEOUT: Duration = Duration::from_secs(60);
const CHUNK_TIMEOUT: Duration = Duration::from_secs(60);

pub struct HttpModelFetcher {
    client: reqwest::Client,
}

impl HttpModelFetcher {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .user_agent("SDWorkflow/2.0 (local model installer)")
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { client }
    }

    fn request(&self, url: &str, existing: u64) -> reqwest::RequestBuilder {
        let mut request = self.client.get(url);
        // 部分 CDN 会拒绝没有 Referer 的热链。
        if url.contains("modelscope") {
            request = request.header(reqwest::header::REFERER, "https://modelscope.cn/");
        } else if url.contains("hf-mirror") || url.contains("huggingface") {
            request = request.header(reqwest::header::REFERER, "https://hf-mirror.com/");
        }
        if existing > 0 {
            request = request.header(reqwest::header::RANGE, format!("bytes={existing}-"));
        }
        request
    }
}

impl Default for HttpModelFetcher {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl ModelFetcher for HttpModelFetcher {
    async fn fetch(&self, url: &str, dest: &Path, expected_size: u64) -> Result<u64, String> {
        let mut existing = std::fs::metadata(dest)
            .map(|metadata| metadata.len())
            .unwrap_or(0);
        if existing > expected_size {
            std::fs::remove_file(dest)
                .map_err(|error| format!("清理超大的 .part 失败：{error}"))?;
            existing = 0;
        }

        let request = self.request(url, existing);
        let response = tokio::time::timeout(HEADER_TIMEOUT, request.send())
            .await
            .map_err(|_| format!("{} 秒内没有返回响应头（{url}）", HEADER_TIMEOUT.as_secs()))?
            .map_err(|error| format!("请求 {url} 失败：{error}"))?;

        let status = response.status();
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && existing == expected_size {
            return Ok(existing);
        }
        if !status.is_success() {
            return Err(format!("HTTP {status}（{url}）"));
        }

        // 服务端不支持续传时会回 200 + 全量内容，此时必须从头写。
        let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT && existing > 0;
        let written_start = if resumed { existing } else { 0 };
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(dest)
            .await
            .map_err(|error| format!("打开 .part 失败：{error}"))?;

        let mut written = written_start;
        let mut stream = response.bytes_stream();
        loop {
            let next = tokio::time::timeout(CHUNK_TIMEOUT, stream.next())
                .await
                .map_err(|_| {
                    format!(
                        "{} 秒没有收到数据（{url}）；已写入 {written} 字节，可下次续传",
                        CHUNK_TIMEOUT.as_secs()
                    )
                })?;
            let Some(chunk) = next else {
                break;
            };
            let chunk = chunk.map_err(|error| format!("读取响应失败：{error}"))?;
            file.write_all(&chunk)
                .await
                .map_err(|error| format!("写入 .part 失败：{error}"))?;
            written += chunk.len() as u64;
            if written > expected_size {
                return Err(format!(
                    "下载超过清单体积：{written} > {expected_size}（{url}）"
                ));
            }
        }
        file.flush()
            .await
            .map_err(|error| format!("刷新 .part 失败：{error}"))?;
        Ok(written)
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use axum::body::Body;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use axum::Router;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("sdw-model-download-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }

    fn file_response(range: Option<String>, body: &'static [u8]) -> Response {
        let total = body.len();
        if let Some(range) = range {
            let start: usize = range
                .strip_prefix("bytes=")
                .and_then(|value| value.strip_suffix('-'))
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let slice = body[start..].to_vec();
            let mut response = (StatusCode::PARTIAL_CONTENT, Body::from(slice)).into_response();
            response.headers_mut().insert(
                axum::http::header::CONTENT_RANGE,
                format!("bytes {start}-{}/{total}", total - 1)
                    .parse()
                    .unwrap(),
            );
            response
        } else {
            (StatusCode::OK, Body::from(body)).into_response()
        }
    }

    #[tokio::test]
    async fn downloads_full_file() {
        async fn handler() -> Response {
            file_response(None, b"abcd")
        }
        let app = Router::new().route("/file", get(handler));
        let base = serve(app).await;
        let dir = TempDir::new();
        let dest = dir.path().join("model.part");
        let fetcher = HttpModelFetcher::new();
        let bytes = fetcher
            .fetch(&format!("{base}/file"), &dest, 4)
            .await
            .unwrap();
        assert_eq!(bytes, 4);
        assert_eq!(std::fs::read(&dest).unwrap(), b"abcd");
    }

    #[tokio::test]
    async fn resumes_with_range() {
        #[derive(Clone)]
        struct Seen(Arc<AtomicBool>);
        async fn handler(State(seen): State<Seen>, headers: HeaderMap) -> Response {
            let range = headers
                .get(axum::http::header::RANGE)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            if range.as_deref() == Some("bytes=2-") {
                seen.0.store(true, Ordering::SeqCst);
                file_response(range, b"abcd")
            } else {
                (StatusCode::BAD_REQUEST, "缺少 Range").into_response()
            }
        }
        let seen = Seen(Arc::new(AtomicBool::new(false)));
        let app = Router::new()
            .route("/file", get(handler))
            .with_state(seen.clone());
        let base = serve(app).await;
        let dir = TempDir::new();
        let dest = dir.path().join("model.part");
        std::fs::write(&dest, b"ab").unwrap();
        let fetcher = HttpModelFetcher::new();
        let bytes = fetcher
            .fetch(&format!("{base}/file"), &dest, 4)
            .await
            .unwrap();
        assert_eq!(bytes, 4);
        assert_eq!(std::fs::read(&dest).unwrap(), b"abcd");
        assert!(seen.0.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn server_without_range_restarts_from_zero() {
        async fn handler() -> Response {
            file_response(None, b"abcd")
        }
        let app = Router::new().route("/file", get(handler));
        let base = serve(app).await;
        let dir = TempDir::new();
        let dest = dir.path().join("model.part");
        std::fs::write(&dest, b"xx").unwrap();
        let fetcher = HttpModelFetcher::new();
        let bytes = fetcher
            .fetch(&format!("{base}/file"), &dest, 4)
            .await
            .unwrap();
        assert_eq!(bytes, 4);
        assert_eq!(std::fs::read(&dest).unwrap(), b"abcd");
    }

    #[tokio::test]
    async fn http_error_is_reported() {
        async fn handler() -> StatusCode {
            StatusCode::NOT_FOUND
        }
        let app = Router::new().route("/file", get(handler));
        let base = serve(app).await;
        let dir = TempDir::new();
        let fetcher = HttpModelFetcher::new();
        let error = fetcher
            .fetch(&format!("{base}/file"), &dir.path().join("x.part"), 4)
            .await
            .unwrap_err();
        assert!(error.contains("404"), "{error}");
    }
}
