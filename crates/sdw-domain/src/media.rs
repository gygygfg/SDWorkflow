//! 媒体格式识别。纯函数，不读文件系统。

use crate::asset::AssetKind;

/// 通过魔数识别素材类型。识别不了就当 `Other`，由调用方决定是否接受。
pub fn detect_kind(bytes: &[u8]) -> AssetKind {
    if bytes.len() < 4 {
        return AssetKind::Other;
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        return AssetKind::Image;
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return AssetKind::Image;
    }
    if bytes.starts_with(b"GIF8") {
        return AssetKind::Image;
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return AssetKind::Image;
    }
    if bytes.starts_with(b"BM") {
        return AssetKind::Image;
    }

    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return AssetKind::Video;
    }
    if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return AssetKind::Video;
    }

    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return AssetKind::Audio;
    }
    if bytes.starts_with(b"ID3") {
        return AssetKind::Audio;
    }
    if bytes.starts_with(b"OggS") {
        return AssetKind::Audio;
    }
    if bytes.len() >= 2 && bytes[0] == 0xFF && (bytes[1] & 0xE0) == 0xE0 {
        return AssetKind::Audio;
    }

    if looks_like_text(bytes) {
        return AssetKind::Text;
    }
    AssetKind::Other
}

/// 文件名里的扩展名不可信，只接受短、字母数字的形式；否则用类型默认扩展名。
pub fn safe_extension(filename: &str, kind: AssetKind) -> String {
    let raw = filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.trim().to_ascii_lowercase())
        .unwrap_or_default();
    if !raw.is_empty() && raw.len() <= 8 && raw.chars().all(|c| c.is_ascii_alphanumeric()) {
        return raw;
    }
    default_extension(kind).to_string()
}

pub fn default_extension(kind: AssetKind) -> &'static str {
    match kind {
        AssetKind::Image => "png",
        AssetKind::Video => "mp4",
        AssetKind::Audio => "wav",
        AssetKind::Text => "txt",
        AssetKind::Other => "bin",
    }
}

/// 文件响应用的 MIME。优先看扩展名，再看类型兜底。
pub fn mime_for(kind: AssetKind, path: &str) -> &'static str {
    let ext = path
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "txt" | "md" => "text/plain; charset=utf-8",
        _ => match kind {
            AssetKind::Image => "image/png",
            AssetKind::Video => "video/mp4",
            AssetKind::Audio => "audio/wav",
            AssetKind::Text => "text/plain; charset=utf-8",
            AssetKind::Other => "application/octet-stream",
        },
    }
}

fn looks_like_text(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.contains(&0) {
        return false;
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text
            .chars()
            .all(|c| !c.is_control() || c == '\n' || c == '\r' || c == '\t'),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF, 0xE0];
    const MP4: &[u8] = b"\x00\x00\x00\x18ftypisom";
    const WAV: &[u8] = b"RIFF\x24\x00\x00\x00WAVEfmt ";
    const MP3: &[u8] = b"ID3\x04\x00\x00";

    #[test]
    fn detects_common_formats() {
        assert_eq!(detect_kind(PNG), AssetKind::Image);
        assert_eq!(detect_kind(JPEG), AssetKind::Image);
        assert_eq!(detect_kind(b"GIF89a"), AssetKind::Image);
        assert_eq!(
            detect_kind(b"RIFF\x00\x00\x00\x00WEBPVP8 "),
            AssetKind::Image
        );
        assert_eq!(detect_kind(MP4), AssetKind::Video);
        assert_eq!(detect_kind(WAV), AssetKind::Audio);
        assert_eq!(detect_kind(MP3), AssetKind::Audio);
    }

    #[test]
    fn detects_text_and_unknown() {
        assert_eq!(detect_kind("你好\nworld".as_bytes()), AssetKind::Text);
        assert_eq!(detect_kind(&[0, 1, 2, 3]), AssetKind::Other);
        assert_eq!(detect_kind(b""), AssetKind::Other);
    }

    #[test]
    fn extension_is_sanitized() {
        assert_eq!(safe_extension("a.PNG", AssetKind::Image), "png");
        assert_eq!(safe_extension("a.tar.gz", AssetKind::Other), "gz");
        assert_eq!(safe_extension("noext", AssetKind::Image), "png");
        assert_eq!(safe_extension("../../etc/passwd", AssetKind::Other), "bin");
        assert_eq!(
            safe_extension("a.verylongextension", AssetKind::Image),
            "png"
        );
    }

    #[test]
    fn mime_prefers_extension_and_falls_back_to_kind() {
        assert_eq!(mime_for(AssetKind::Image, "a.png"), "image/png");
        assert_eq!(mime_for(AssetKind::Image, "a.jpeg"), "image/jpeg");
        assert_eq!(mime_for(AssetKind::Video, "a.webm"), "video/webm");
        assert_eq!(mime_for(AssetKind::Audio, "a.mp3"), "audio/mpeg");
        assert_eq!(
            mime_for(AssetKind::Text, "a.txt"),
            "text/plain; charset=utf-8"
        );
        assert_eq!(
            mime_for(AssetKind::Other, "a.bin"),
            "application/octet-stream"
        );
        assert_eq!(mime_for(AssetKind::Image, "a.unknown"), "image/png");
    }
}
