//! 素材源搜索适配器：只访问各站固定的官方接口。
//!
//! 不做通用网页抓取；没有 key 的站由上层直接标 `missing_key`，这里只负责
//! 「请求 + 解析 + 归一化」。搜索只产生候选条目，不下载、不入库。

use std::time::Duration;

use async_trait::async_trait;
use serde_json::Value;
use url::Url;

use sdw_app::ports::{SourceHit, SourceSearcher};

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(14))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

fn text_field(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn u32_field(value: &Value, key: &str) -> Option<u32> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
}

/// 从 extmetadata 这类 HTML 字段里剥掉标签，避免把 `<a>` 原样显示给用户。
fn strip_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for c in raw.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .trim()
        .to_string()
}

fn strip_prefix<'a>(value: &'a str, prefix: &str) -> &'a str {
    value.strip_prefix(prefix).unwrap_or(value)
}

// ---------------------------------------------------------------------------
// Openverse（免 key；官方聚合 API）
// ---------------------------------------------------------------------------

pub struct OpenverseSearcher {
    http: reqwest::Client,
    base: String,
}

impl Default for OpenverseSearcher {
    fn default() -> Self {
        Self::new()
    }
}

impl OpenverseSearcher {
    pub fn new() -> Self {
        Self::with_base("https://api.openverse.org/v1")
    }

    pub fn with_base(base: impl Into<String>) -> Self {
        Self {
            http: client(),
            base: base.into().trim_end_matches('/').to_string(),
        }
    }
}

#[async_trait]
impl SourceSearcher for OpenverseSearcher {
    fn site_id(&self) -> &'static str {
        "openverse"
    }

    async fn search(
        &self,
        q: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SourceHit>, String> {
        let path = match kind.unwrap_or("image") {
            "image" => "images",
            "audio" => "audio",
            _ => return Ok(Vec::new()),
        };
        let mut url = Url::parse(&format!("{}/{path}/", self.base))
            .map_err(|e| format!("Openverse 地址不合法: {e}"))?;
        url.query_pairs_mut()
            .append_pair("q", q)
            .append_pair("page_size", &limit.to_string())
            .append_pair("license_type", "commercial");
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("Openverse 请求失败: {e}"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("Openverse HTTP {status}"));
        }
        let value: Value = response
            .json()
            .await
            .map_err(|e| format!("Openverse 响应不是 JSON: {e}"))?;
        Ok(parse_openverse(&value, path))
    }
}

fn parse_openverse(value: &Value, path: &str) -> Vec<SourceHit> {
    let kind = if path == "audio" { "audio" } else { "image" };
    value
        .get("results")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let id = text_field(item, "id")?;
                    let download_url = text_field(item, "url")?;
                    let title = text_field(item, "title").unwrap_or_else(|| id.clone());
                    let license = match (
                        text_field(item, "license"),
                        text_field(item, "license_version"),
                    ) {
                        (Some(name), Some(version)) => format!("{name} {version}"),
                        (Some(name), None) => name,
                        _ => "按条目".into(),
                    };
                    Some(SourceHit {
                        site: "openverse".into(),
                        id,
                        title,
                        kind: kind.into(),
                        page_url: text_field(item, "foreign_landing_url")
                            .unwrap_or_else(|| download_url.clone()),
                        download_url,
                        preview_url: text_field(item, "thumbnail"),
                        license,
                        author: text_field(item, "creator"),
                        width: u32_field(item, "width"),
                        height: u32_field(item, "height"),
                        // 请求时已带 license_type=commercial，仍提醒按条目核对。
                        commercial_ok: true,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Wikimedia Commons（免 key；官方 MediaWiki API）
// ---------------------------------------------------------------------------

pub struct WikimediaSearcher {
    http: reqwest::Client,
    base: String,
}

impl Default for WikimediaSearcher {
    fn default() -> Self {
        Self::new()
    }
}

impl WikimediaSearcher {
    pub fn new() -> Self {
        Self::with_base("https://commons.wikimedia.org/w/api.php")
    }

    pub fn with_base(base: impl Into<String>) -> Self {
        Self {
            http: client(),
            base: base.into(),
        }
    }
}

#[async_trait]
impl SourceSearcher for WikimediaSearcher {
    fn site_id(&self) -> &'static str {
        "wikimedia"
    }

    async fn search(
        &self,
        q: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SourceHit>, String> {
        let mut url = Url::parse(&self.base).map_err(|e| format!("Wikimedia 地址不合法: {e}"))?;
        url.query_pairs_mut()
            .append_pair("action", "query")
            .append_pair("generator", "search")
            .append_pair("gsrsearch", q)
            .append_pair("gsrnamespace", "6")
            .append_pair("gsrlimit", &limit.to_string())
            .append_pair("prop", "imageinfo")
            .append_pair("iiprop", "url|mime|size|extmetadata")
            .append_pair("format", "json")
            .append_pair("origin", "*");
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("Wikimedia 请求失败: {e}"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("Wikimedia HTTP {status}"));
        }
        let value: Value = response
            .json()
            .await
            .map_err(|e| format!("Wikimedia 响应不是 JSON: {e}"))?;
        Ok(parse_wikimedia(&value, kind))
    }
}

fn parse_wikimedia(value: &Value, kind: Option<&str>) -> Vec<SourceHit> {
    let Some(pages) = value
        .get("query")
        .and_then(|query| query.get("pages"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut hits: Vec<SourceHit> = pages
        .values()
        .filter_map(|page| {
            let info = page.get("imageinfo")?.get(0)?;
            let download_url = info.get("url").and_then(Value::as_str)?.to_string();
            let mime = info.get("mime").and_then(Value::as_str).unwrap_or_default();
            let media_kind = if mime.starts_with("image/") {
                "image"
            } else if mime.starts_with("video/") {
                "video"
            } else if mime.starts_with("audio/") {
                "audio"
            } else {
                return None;
            };
            if kind.is_some_and(|wanted| wanted != media_kind) {
                return None;
            }
            let raw_title = page
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("未命名");
            let title = strip_prefix(raw_title, "File:").to_string();
            let meta = info.get("extmetadata");
            let license = meta
                .and_then(|m| m.get("LicenseShortName"))
                .and_then(|m| m.get("value"))
                .and_then(Value::as_str)
                .map(strip_html)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "按条目".into());
            let author = meta
                .and_then(|m| m.get("Artist"))
                .and_then(|m| m.get("value"))
                .and_then(Value::as_str)
                .map(strip_html)
                .filter(|s| !s.is_empty());
            let page_url = format!(
                "https://commons.wikimedia.org/wiki/{}",
                raw_title.replace(' ', "_")
            );
            Some(SourceHit {
                site: "wikimedia".into(),
                id: raw_title.to_string(),
                title,
                kind: media_kind.into(),
                page_url,
                download_url,
                preview_url: info
                    .get("thumburl")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                license,
                author,
                width: u32_field(info, "width"),
                height: u32_field(info, "height"),
                // CC 条目要逐条核对，默认不算可商用。
                commercial_ok: false,
            })
        })
        .collect();
    hits.sort_by(|a, b| a.title.cmp(&b.title));
    hits
}

// ---------------------------------------------------------------------------
// Pexels（需要 key）
// ---------------------------------------------------------------------------

pub struct PexelsSearcher {
    http: reqwest::Client,
    base: String,
    api_key: String,
}

impl PexelsSearcher {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self::with_base("https://api.pexels.com", api_key)
    }

    pub fn with_base(base: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            http: client(),
            base: base.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
        }
    }
}

#[async_trait]
impl SourceSearcher for PexelsSearcher {
    fn site_id(&self) -> &'static str {
        "pexels"
    }

    async fn search(
        &self,
        q: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SourceHit>, String> {
        let (path, mode) = match kind.unwrap_or("image") {
            "image" => ("/v1/search", "image"),
            "video" => ("/videos/search", "video"),
            _ => return Ok(Vec::new()),
        };
        let mut url = Url::parse(&format!("{}{path}", self.base))
            .map_err(|e| format!("Pexels 地址不合法: {e}"))?;
        url.query_pairs_mut()
            .append_pair("query", q)
            .append_pair("per_page", &limit.to_string())
            .append_pair("page", "1");
        let response = self
            .http
            .get(url)
            .header("Authorization", &self.api_key)
            .send()
            .await
            .map_err(|e| format!("Pexels 请求失败: {e}"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("Pexels HTTP {status}"));
        }
        let value: Value = response
            .json()
            .await
            .map_err(|e| format!("Pexels 响应不是 JSON: {e}"))?;
        Ok(if mode == "video" {
            parse_pexels_videos(&value)
        } else {
            parse_pexels_photos(&value)
        })
    }
}

fn parse_pexels_photos(value: &Value) -> Vec<SourceHit> {
    value
        .get("photos")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let id = item.get("id")?.to_string();
                    let src = item.get("src")?;
                    let download_url = text_field(src, "original")?;
                    Some(SourceHit {
                        site: "pexels".into(),
                        id,
                        title: format!(
                            "Pexels 图片 {}",
                            text_field(item, "alt").unwrap_or_default()
                        )
                        .trim()
                        .to_string(),
                        kind: "image".into(),
                        page_url: text_field(item, "url").unwrap_or(download_url.clone()),
                        download_url,
                        preview_url: text_field(src, "medium"),
                        license: "Pexels License".into(),
                        author: text_field(item, "photographer"),
                        width: u32_field(item, "width"),
                        height: u32_field(item, "height"),
                        commercial_ok: true,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_pexels_videos(value: &Value) -> Vec<SourceHit> {
    value
        .get("videos")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let id = item.get("id")?.to_string();
                    let files = item.get("video_files").and_then(Value::as_array)?;
                    let file = files
                        .iter()
                        .max_by_key(|file| u32_field(file, "width").unwrap_or(0))?;
                    let download_url = text_field(file, "link")?;
                    let title = format!("Pexels 视频 {id}");
                    Some(SourceHit {
                        site: "pexels".into(),
                        id,
                        title,
                        kind: "video".into(),
                        page_url: text_field(item, "url").unwrap_or(download_url.clone()),
                        download_url,
                        preview_url: text_field(item, "image"),
                        license: "Pexels License".into(),
                        author: item.get("user").and_then(|user| text_field(user, "name")),
                        width: u32_field(file, "width"),
                        height: u32_field(file, "height"),
                        commercial_ok: true,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Pixabay（需要 key）
// ---------------------------------------------------------------------------

pub struct PixabaySearcher {
    http: reqwest::Client,
    base: String,
    api_key: String,
}

impl PixabaySearcher {
    pub fn new(api_key: impl Into<String>) -> Self {
        Self::with_base("https://pixabay.com/api", api_key)
    }

    pub fn with_base(base: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            http: client(),
            base: base.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
        }
    }
}

#[async_trait]
impl SourceSearcher for PixabaySearcher {
    fn site_id(&self) -> &'static str {
        "pixabay"
    }

    async fn search(
        &self,
        q: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SourceHit>, String> {
        let (path, mode) = match kind.unwrap_or("image") {
            "image" => ("/", "image"),
            "video" => ("/videos/", "video"),
            _ => return Ok(Vec::new()),
        };
        let mut url = Url::parse(&format!("{}{path}", self.base))
            .map_err(|e| format!("Pixabay 地址不合法: {e}"))?;
        url.query_pairs_mut()
            .append_pair("key", &self.api_key)
            .append_pair("q", q)
            .append_pair("per_page", &limit.to_string())
            .append_pair("safesearch", "true");
        if mode == "image" {
            url.query_pairs_mut().append_pair("image_type", "photo");
        }
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("Pixabay 请求失败: {e}"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("Pixabay HTTP {status}"));
        }
        let value: Value = response
            .json()
            .await
            .map_err(|e| format!("Pixabay 响应不是 JSON: {e}"))?;
        Ok(if mode == "video" {
            parse_pixabay_videos(&value)
        } else {
            parse_pixabay_images(&value)
        })
    }
}

fn parse_pixabay_images(value: &Value) -> Vec<SourceHit> {
    value
        .get("hits")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let id = item.get("id")?.to_string();
                    let download_url = text_field(item, "largeImageURL")
                        .or_else(|| text_field(item, "webformatURL"))?;
                    Some(SourceHit {
                        site: "pixabay".into(),
                        id,
                        title: text_field(item, "tags").unwrap_or_else(|| "Pixabay 图片".into()),
                        kind: "image".into(),
                        page_url: text_field(item, "pageURL").unwrap_or(download_url.clone()),
                        download_url,
                        preview_url: text_field(item, "previewURL"),
                        license: "Pixabay Content License".into(),
                        author: text_field(item, "user"),
                        width: u32_field(item, "imageWidth"),
                        height: u32_field(item, "imageHeight"),
                        commercial_ok: true,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_pixabay_videos(value: &Value) -> Vec<SourceHit> {
    value
        .get("hits")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let id = item.get("id")?.to_string();
                    let videos = item.get("videos")?;
                    let file = videos.get("large").or_else(|| videos.get("medium"))?;
                    let download_url = text_field(file, "url")?;
                    Some(SourceHit {
                        site: "pixabay".into(),
                        id,
                        title: text_field(item, "tags").unwrap_or_else(|| "Pixabay 视频".into()),
                        kind: "video".into(),
                        page_url: text_field(item, "pageURL").unwrap_or(download_url.clone()),
                        download_url,
                        preview_url: None,
                        license: "Pixabay Content License".into(),
                        author: text_field(item, "user"),
                        width: u32_field(file, "width"),
                        height: u32_field(file, "height"),
                        commercial_ok: true,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_openverse_results() {
        let value = json!({
            "results": [{
                "id": "abc",
                "title": "Sunset",
                "url": "https://cdn.example/sunset.jpg",
                "thumbnail": "https://cdn.example/thumb.jpg",
                "foreign_landing_url": "https://openverse.org/i/abc",
                "creator": "Jane",
                "license": "cc0",
                "license_version": "1.0",
                "width": 1200,
                "height": 800
            }]
        });
        let hits = parse_openverse(&value, "images");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].site, "openverse");
        assert_eq!(hits[0].kind, "image");
        assert_eq!(hits[0].license, "cc0 1.0");
        assert_eq!(hits[0].width, Some(1200));
        assert!(hits[0].commercial_ok);
    }

    #[test]
    fn parses_wikimedia_and_filters_kind() {
        let value = json!({
            "query": {"pages": {
                "1": {
                    "title": "File:Beach.jpg",
                    "imageinfo": [{
                        "url": "https://upload.example/beach.jpg",
                        "thumburl": "https://upload.example/beach-thumb.jpg",
                        "mime": "image/jpeg",
                        "width": 640,
                        "height": 480,
                        "extmetadata": {
                            "LicenseShortName": {"value": "CC BY-SA 4.0"},
                            "Artist": {"value": "<a href=\"#\">Bob</a>"}
                        }
                    }]
                },
                "2": {
                    "title": "File:Clip.webm",
                    "imageinfo": [{
                        "url": "https://upload.example/clip.webm",
                        "mime": "video/webm"
                    }]
                }
            }}
        });
        let images = parse_wikimedia(&value, Some("image"));
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].title, "Beach.jpg");
        assert_eq!(images[0].license, "CC BY-SA 4.0");
        assert_eq!(images[0].author.as_deref(), Some("Bob"));
        assert_eq!(
            images[0].page_url,
            "https://commons.wikimedia.org/wiki/File:Beach.jpg"
        );
        assert!(!images[0].commercial_ok);
        assert_eq!(parse_wikimedia(&value, Some("video")).len(), 1);
    }

    #[test]
    fn parses_pexels_photos_and_videos() {
        let photos = json!({"photos": [{
            "id": 7,
            "url": "https://pexels.com/p/7",
            "photographer": "Ann",
            "width": 2000,
            "height": 1000,
            "alt": "sea",
            "src": {
                "original": "https://cdn.example/7.jpg",
                "medium": "https://cdn.example/7-m.jpg"
            }
        }]});
        let hits = parse_pexels_photos(&photos);
        assert_eq!(hits[0].download_url, "https://cdn.example/7.jpg");
        assert_eq!(hits[0].author.as_deref(), Some("Ann"));

        let videos = json!({"videos": [{
            "id": 9,
            "url": "https://pexels.com/v/9",
            "image": "https://cdn.example/9.jpg",
            "user": {"name": "Ben"},
            "video_files": [
                {"link": "https://cdn.example/9-sd.mp4", "width": 640, "height": 360},
                {"link": "https://cdn.example/9-hd.mp4", "width": 1920, "height": 1080}
            ]
        }]});
        let hits = parse_pexels_videos(&videos);
        assert_eq!(hits[0].kind, "video");
        assert_eq!(hits[0].download_url, "https://cdn.example/9-hd.mp4");
        assert_eq!(hits[0].width, Some(1920));
    }

    #[test]
    fn parses_pixabay_images_and_videos() {
        let images = json!({"hits": [{
            "id": 3,
            "tags": "sea, sunset",
            "pageURL": "https://pixabay.com/i/3",
            "previewURL": "https://cdn.example/3-p.jpg",
            "largeImageURL": "https://cdn.example/3.jpg",
            "imageWidth": 1280,
            "imageHeight": 720,
            "user": "Cara"
        }]});
        let hits = parse_pixabay_images(&images);
        assert_eq!(hits[0].title, "sea, sunset");
        assert_eq!(hits[0].download_url, "https://cdn.example/3.jpg");

        let videos = json!({"hits": [{
            "id": 4,
            "tags": "waves",
            "pageURL": "https://pixabay.com/v/4",
            "user": "Dan",
            "videos": {
                "large": {"url": "https://cdn.example/4.mp4", "width": 1920, "height": 1080},
                "medium": {"url": "https://cdn.example/4-m.mp4", "width": 1280, "height": 720}
            }
        }]});
        let hits = parse_pixabay_videos(&videos);
        assert_eq!(hits[0].kind, "video");
        assert_eq!(hits[0].download_url, "https://cdn.example/4.mp4");
    }

    #[test]
    fn strips_html_entities() {
        assert_eq!(
            strip_html("<a href=\"x\">A &amp; B</a>"),
            "A & B".to_string()
        );
    }
}
