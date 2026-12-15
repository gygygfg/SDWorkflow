//! 原生 P 图：CPU 像素图层（底图 + 标注层）、笔刷/橡皮/矩形/文字/裁剪/调色，
//! 以及导出 PNG / 分层 PSD 所需的图层编码。
//!
//! 全部逻辑保持纯 Rust，Rune 视图只负责展示 `Pixels` 并转发拖拽坐标，
//! 因此可以在 headless 测试里直接验证像素变化。

use std::io::Cursor;

use image::{ImageFormat, RgbaImage, imageops};
use rune::Pixels;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider, GlyphId};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

const MAX_UNDO: usize = 4;
const MAX_EDIT_SIDE: u32 = 1280;

#[derive(Clone)]
struct Snapshot {
    base: Vec<u8>,
    ink: Vec<u8>,
}

pub struct PhotoDoc {
    pub asset_id: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    base: Vec<u8>,
    ink: Vec<u8>,
    pixels: Pixels,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    pub dirty: bool,
    pub version: u64,
}

impl PhotoDoc {
    /// 测试/管线用：从已知 RGBA 构造。
    pub fn from_rgba(asset_id: String, title: String, width: u32, height: u32, base: Vec<u8>) -> Self {
        let ink = vec![0u8; base.len()];
        let pixels = build_pixels(width, height, &base, &ink);
        Self {
            asset_id,
            title,
            width,
            height,
            base,
            ink,
            pixels,
            undo: Vec::new(),
            redo: Vec::new(),
            dirty: false,
            version: 1,
        }
    }

    pub fn pixels(&self) -> &Pixels {
        &self.pixels
    }

    pub fn has_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn has_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    fn push_undo(&mut self) {
        self.undo.push(Snapshot {
            base: self.base.clone(),
            ink: self.ink.clone(),
        });
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.dirty = true;
    }

    fn rebuild(&mut self) {
        self.pixels = build_pixels(self.width, self.height, &self.base, &self.ink);
        self.version = self.version.wrapping_add(1);
    }

    pub fn undo(&mut self) -> bool {
        let Some(snap) = self.undo.pop() else {
            return false;
        };
        self.redo.push(Snapshot {
            base: self.base.clone(),
            ink: self.ink.clone(),
        });
        self.base = snap.base;
        self.ink = snap.ink;
        self.dirty = true;
        self.rebuild();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snap) = self.redo.pop() else {
            return false;
        };
        self.undo.push(Snapshot {
            base: self.base.clone(),
            ink: self.ink.clone(),
        });
        self.base = snap.base;
        self.ink = snap.ink;
        self.dirty = true;
        self.rebuild();
        true
    }

    pub fn reset(&mut self) {
        self.push_undo();
        self.ink.fill(0);
        self.rebuild();
    }

    fn stamp(&mut self, cx: f32, cy: f32, radius: f32, color: [u8; 4], erase: bool) {
        let w = self.width as i32;
        let h = self.height as i32;
        let r = radius.max(0.5);
        let x0 = (cx - r).floor() as i32;
        let x1 = (cx + r).ceil() as i32;
        let y0 = (cy - r).floor() as i32;
        let y1 = (cy + r).ceil() as i32;
        for y in y0.max(0)..=y1.min(h - 1) {
            for x in x0.max(0)..=x1.min(w - 1) {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let dist = (dx * dx + dy * dy).sqrt();
                if dist > r {
                    continue;
                }
                let coverage = (r - dist).clamp(0.0, 1.0);
                let idx = ((y as u32 * self.width + x as u32) * 4) as usize;
                if erase {
                    let a = self.ink[idx + 3] as f32 * (1.0 - coverage);
                    self.ink[idx + 3] = a.round().clamp(0.0, 255.0) as u8;
                } else {
                    let a = color[3] as f32 / 255.0 * coverage;
                    blend_over(&mut self.ink[idx..idx + 4], color, a);
                }
            }
        }
    }

    fn stroke_segment(
        &mut self,
        from: [f32; 2],
        to: [f32; 2],
        brush: f32,
        color: [u8; 4],
        erase: bool,
    ) {
        let dx = to[0] - from[0];
        let dy = to[1] - from[1];
        let dist = (dx * dx + dy * dy).sqrt();
        let step = (brush * 0.35).max(1.0);
        let steps = ((dist / step).ceil() as usize).max(1);
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            self.stamp(from[0] + dx * t, from[1] + dy * t, brush, color, erase);
        }
        self.rebuild();
    }

    /// 开始一笔拖动（只压一次撤销栈）。
    pub fn stroke_start(&mut self, at: [f32; 2], brush: f32, color: [u8; 4], erase: bool) {
        self.push_undo();
        self.stroke_segment(at, at, brush, color, erase);
    }

    /// 拖动过程中继续上一笔。
    pub fn stroke_continue(
        &mut self,
        from: [f32; 2],
        to: [f32; 2],
        brush: f32,
        color: [u8; 4],
        erase: bool,
    ) {
        self.stroke_segment(from, to, brush, color, erase);
    }

    /// 画一笔（两采样点之间插值，避免快速拖动出现断点）。
    #[cfg(test)]
    pub fn stroke(
        &mut self,
        from: [f32; 2],
        to: [f32; 2],
        brush: f32,
        color: [u8; 4],
        erase: bool,
    ) {
        self.push_undo();
        self.stroke_segment(from, to, brush, color, erase);
    }

    pub fn fill_rect(&mut self, a: [f32; 2], b: [f32; 2], color: [u8; 4]) {
        self.push_undo();
        let x0 = a[0].min(b[0]).floor().max(0.0) as u32;
        let x1 = a[0].max(b[0]).ceil().min(self.width as f32) as u32;
        let y0 = a[1].min(b[1]).floor().max(0.0) as u32;
        let y1 = a[1].max(b[1]).ceil().min(self.height as f32) as u32;
        let alpha = color[3] as f32 / 255.0;
        for y in y0..y1 {
            for x in x0..x1 {
                let idx = ((y * self.width + x) * 4) as usize;
                blend_over(&mut self.ink[idx..idx + 4], color, alpha);
            }
        }
        self.rebuild();
    }

    /// 把文字栅格化进标注层；坐标为图片像素坐标。
    pub fn draw_text(
        &mut self,
        text: &str,
        x: i32,
        y: i32,
        size: f32,
        color: [u8; 4],
    ) -> Result<(), String> {
        let value = text.trim();
        if value.is_empty() {
            return Err("字幕文字不能为空".into());
        }
        let (tw, th, rgba) = raster_text(value, size, color)?;
        self.push_undo();
        let x0 = x.max(0) as u32;
        let y0 = y.max(0) as u32;
        for ty in 0..th {
            for tx in 0..tw {
                let sx = x0 + tx;
                let sy = y0 + ty;
                if sx >= self.width || sy >= self.height {
                    continue;
                }
                let src = ((ty * tw + tx) * 4) as usize;
                let alpha = rgba[src + 3] as f32 / 255.0;
                if alpha <= 0.0 {
                    continue;
                }
                let dst = ((sy * self.width + sx) * 4) as usize;
                let c = [rgba[src], rgba[src + 1], rgba[src + 2], 255];
                blend_over(&mut self.ink[dst..dst + 4], c, alpha);
            }
        }
        self.rebuild();
        Ok(())
    }

    pub fn crop(&mut self, a: [f32; 2], b: [f32; 2]) -> Result<(), String> {
        let x0 = a[0].min(b[0]).floor().max(0.0) as u32;
        let x1 = a[0].max(b[0]).ceil().min(self.width as f32) as u32;
        let y0 = a[1].min(b[1]).floor().max(0.0) as u32;
        let y1 = a[1].max(b[1]).ceil().min(self.height as f32) as u32;
        let nw = x1.saturating_sub(x0);
        let nh = y1.saturating_sub(y0);
        if nw < 2 || nh < 2 {
            return Err("裁剪区域太小".into());
        }
        self.push_undo();
        let crop_layer = |data: &[u8]| -> Vec<u8> {
            let img = RgbaImage::from_raw(self.width, self.height, data.to_vec())
                .expect("layer size matches");
            imageops::crop_imm(&img, x0, y0, nw, nh).to_image().into_raw()
        };
        self.base = crop_layer(&self.base);
        self.ink = crop_layer(&self.ink);
        self.width = nw;
        self.height = nh;
        self.rebuild();
        Ok(())
    }

    pub fn adjust(&mut self, kind: Adjust) {
        self.push_undo();
        match kind {
            Adjust::Brighten(delta) => {
                for px in self.base.chunks_exact_mut(4) {
                    for c in &mut px[..3] {
                        *c = (*c as i32 + delta).clamp(0, 255) as u8;
                    }
                }
            }
            Adjust::Contrast(amount) => {
                let f = (259.0 * (amount as f64 + 255.0)) / (255.0 * (259.0 - amount as f64));
                for px in self.base.chunks_exact_mut(4) {
                    for c in &mut px[..3] {
                        let v = f * (*c as f64 - 128.0) + 128.0;
                        *c = v.round().clamp(0.0, 255.0) as u8;
                    }
                }
            }
            Adjust::Grayscale => {
                for px in self.base.chunks_exact_mut(4) {
                    let v = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32)
                        .round() as u8;
                    px[0] = v;
                    px[1] = v;
                    px[2] = v;
                }
            }
            Adjust::Invert => {
                for px in self.base.chunks_exact_mut(4) {
                    px[0] = 255 - px[0];
                    px[1] = 255 - px[1];
                    px[2] = 255 - px[2];
                }
            }
        }
        self.rebuild();
    }

    pub fn composite(&self) -> Vec<u8> {
        let mut out = self.base.clone();
        for (dst, src) in out.chunks_exact_mut(4).zip(self.ink.chunks_exact(4)) {
            let a = src[3] as f32 / 255.0;
            if a > 0.0 {
                blend_over(dst, [src[0], src[1], src[2], 255], a);
            }
        }
        out
    }

    pub fn to_png(&self) -> Result<Vec<u8>, String> {
        encode_png(self.width, self.height, &self.composite())
    }

    /// 图层：底图 + 标注层（若有像素）。保存为真正的分层 PSD。
    pub fn layer_pngs(&self) -> Result<Vec<(String, Vec<u8>)>, String> {
        let mut layers = Vec::new();
        layers.push(("底图".to_string(), encode_png(self.width, self.height, &self.base)?));
        let has_ink = self.ink.chunks_exact(4).any(|px| px[3] > 0);
        if has_ink {
            layers.push(("标注层".to_string(), encode_png(self.width, self.height, &self.ink)?));
        }
        Ok(layers)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adjust {
    Brighten(i32),
    Contrast(i32),
    Grayscale,
    Invert,
}

/// 后台线程解码图片并限制最大边，返回 RGBA。
pub fn decode_rgba(bytes: &[u8], max_side: u32) -> Result<(u32, u32, Vec<u8>), String> {
    let decoded = image::load_from_memory(bytes).map_err(|e| format!("图片解码失败：{e}"))?;
    let mut rgba = decoded.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w.max(h) > max_side {
        let scale = max_side as f64 / w.max(h) as f64;
        let nw = ((w as f64 * scale).round() as u32).max(1);
        let nh = ((h as f64 * scale).round() as u32).max(1);
        rgba = imageops::resize(&rgba, nw, nh, imageops::FilterType::Triangle);
    }
    let (width, height) = rgba.dimensions();
    Ok((width, height, rgba.into_raw()))
}

pub const PHOTO_MAX_SIDE: u32 = MAX_EDIT_SIDE;

fn build_pixels(width: u32, height: u32, base: &[u8], ink: &[u8]) -> Pixels {
    let mut out = base.to_vec();
    for (dst, src) in out.chunks_exact_mut(4).zip(ink.chunks_exact(4)) {
        let a = src[3] as f32 / 255.0;
        if a > 0.0 {
            blend_over(dst, [src[0], src[1], src[2], 255], a);
        }
    }
    Pixels::from_rgba(width, height, out)
}

fn blend_over(dst: &mut [u8], color: [u8; 4], alpha: f32) {
    let sa = (color[3] as f32 / 255.0 * alpha).clamp(0.0, 1.0);
    let da = dst[3] as f32 / 255.0;
    let oa = sa + da * (1.0 - sa);
    if oa <= 1e-6 {
        dst[0] = 0;
        dst[1] = 0;
        dst[2] = 0;
        dst[3] = 0;
        return;
    }
    for i in 0..3 {
        let out = (color[i] as f32 * sa + dst[i] as f32 * da * (1.0 - sa)) / oa;
        dst[i] = out.round().clamp(0.0, 255.0) as u8;
    }
    dst[3] = (oa * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn encode_png(width: u32, height: u32, raw: &[u8]) -> Result<Vec<u8>, String> {
    let img = RgbaImage::from_raw(width, height, raw.to_vec())
        .ok_or_else(|| "图片缓冲区大小不匹配".to_string())?;
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png)
        .map_err(|e| format!("PNG 编码失败：{e}"))?;
    Ok(cursor.into_inner())
}

pub fn parse_hex(color: &str) -> Option<[u8; 4]> {
    let s = color.trim().trim_start_matches('#');
    if s.len() == 6 {
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        Some([r, g, b, 255])
    } else if s.len() == 8 {
        let r = u8::from_str_radix(&s[0..2], 16).ok()?;
        let g = u8::from_str_radix(&s[2..4], 16).ok()?;
        let b = u8::from_str_radix(&s[4..6], 16).ok()?;
        let a = u8::from_str_radix(&s[6..8], 16).ok()?;
        Some([r, g, b, a])
    } else {
        None
    }
}

// ---------------------------------------------------------------- 字体栅格化

fn font_candidates() -> Vec<String> {
    let mut list = Vec::new();
    if let Ok(p) = std::env::var("SDW_FONT_PATH") {
        if !p.trim().is_empty() {
            list.push(p);
        }
    }
    if cfg!(windows) {
        let win = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
        for name in [
            "msyh.ttc",
            "msyhbd.ttc",
            "simhei.ttf",
            "simsun.ttc",
            "Deng.ttf",
            "segoeui.ttf",
            "arial.ttf",
        ] {
            list.push(format!("{win}\\Fonts\\{name}"));
        }
    } else if cfg!(target_os = "macos") {
        for path in [
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/STHeiti Medium.ttc",
            "/Library/Fonts/Arial Unicode.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
        ] {
            list.push(path.into());
        }
    } else {
        for path in [
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
            "/usr/share/fonts/truetype/arphic/uming.ttc",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
        ] {
            list.push(path.into());
        }
    }
    list
}

fn load_font() -> Result<Vec<u8>, String> {
    for path in font_candidates() {
        if let Ok(bytes) = std::fs::read(&path) {
            if !bytes.is_empty() {
                return Ok(bytes);
            }
        }
    }
    Err("没有找到可用的系统字体（可用 SDW_FONT_PATH 指定 .ttf/.ttc/.otf）".into())
}

struct SkiaPen<'a> {
    builder: &'a mut PathBuilder,
    ox: f32,
    oy: f32,
}

impl OutlinePen for SkiaPen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.builder.move_to(self.ox + x, self.oy - y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.builder.line_to(self.ox + x, self.oy - y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.builder
            .quad_to(self.ox + cx, self.oy - cy, self.ox + x, self.oy - y);
    }
    fn curve_to(&mut self, c0x: f32, c0y: f32, c1x: f32, c1y: f32, x: f32, y: f32) {
        self.builder.cubic_to(
            self.ox + c0x,
            self.oy - c0y,
            self.ox + c1x,
            self.oy - c1y,
            self.ox + x,
            self.oy - y,
        );
    }
    fn close(&mut self) {
        self.builder.close();
    }
}

/// 返回 (宽, 高, 非预乘 RGBA)。
pub fn raster_text(text: &str, px: f32, color: [u8; 4]) -> Result<(u32, u32, Vec<u8>), String> {
    let bytes = load_font()?;
    let font = FontRef::from_index(&bytes, 0).map_err(|e| format!("字体解析失败：{e}"))?;
    let size = px.clamp(8.0, 512.0);
    let size_sk = Size::new(size);
    let location = LocationRef::default();
    let charmap = font.charmap();
    let outlines = font.outline_glyphs();
    let metrics = font.glyph_metrics(size_sk, location);
    let line_height = (size * 1.25).ceil();

    let lines: Vec<&str> = text.lines().collect();
    let lines = if lines.is_empty() { vec![text] } else { lines };
    let mut max_width = 1.0_f32;
    for line in &lines {
        let mut width = 0.0_f32;
        for ch in line.chars() {
            let gid = charmap.map(ch).unwrap_or(GlyphId::new(0));
            width += metrics.advance_width(gid).unwrap_or(size * 0.5);
        }
        max_width = max_width.max(width);
    }
    let out_w = (max_width.ceil() as u32 + 4).max(1);
    let out_h = ((line_height * lines.len() as f32).ceil() as u32 + 4).max(1);
    let mut pixmap = Pixmap::new(out_w, out_h).ok_or_else(|| "创建文字画布失败".to_string())?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(color[0], color[1], color[2], color[3]);
    paint.anti_alias = true;

    for (line_idx, line) in lines.iter().enumerate() {
        let mut pen_x = 2.0_f32;
        let baseline = 2.0 + size + line_idx as f32 * line_height;
        for ch in line.chars() {
            let gid = charmap.map(ch).unwrap_or(GlyphId::new(0));
            if let Some(glyph) = outlines.get(gid) {
                let mut builder = PathBuilder::new();
                let mut pen = SkiaPen {
                    builder: &mut builder,
                    ox: pen_x,
                    oy: baseline,
                };
                let _ = glyph.draw(DrawSettings::unhinted(size_sk, location), &mut pen);
                if let Some(path) = builder.finish() {
                    pixmap.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
            pen_x += metrics.advance_width(gid).unwrap_or(size * 0.5);
        }
    }

    // tiny-skia 输出预乘 RGBA；转换为非预乘供标注层 alpha 混合。
    let mut raw = pixmap.take();
    for px in raw.chunks_exact_mut(4) {
        let a = px[3];
        if a > 0 && a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
            }
        }
    }
    Ok((out_w, out_h, raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brush_rect_undo_and_crop_change_pixels() {
        let base = vec![20u8, 22, 28, 255].repeat(64 * 64);
        let mut doc = PhotoDoc::from_rgba("a1".into(), "test.png".into(), 64, 64, base);
        let before = doc.composite();
        doc.stroke([10.0, 10.0], [40.0, 20.0], 4.0, [255, 0, 0, 255], false);
        assert_ne!(before, doc.composite());
        assert!(doc.has_undo());
        doc.undo();
        assert_eq!(before, doc.composite());
        doc.redo();
        assert_ne!(before, doc.composite());
        doc.fill_rect([2.0, 2.0], [12.0, 12.0], [0, 255, 0, 128]);
        let cropped_before = doc.width;
        doc.crop([0.0, 0.0], [32.0, 32.0]).unwrap();
        assert!(doc.width < cropped_before);
        assert_eq!(doc.width, 32);
        let png = doc.to_png().unwrap();
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
        let layers = doc.layer_pngs().unwrap();
        assert!(layers.len() >= 1);
    }

    #[test]
    fn raster_text_produces_non_empty_alpha_when_font_available() {
        match raster_text("测试 SD", 32.0, [255, 255, 255, 255]) {
            Ok((w, h, rgba)) => {
                assert!(w > 8 && h > 8);
                assert!(rgba.chunks_exact(4).any(|px| px[3] > 0));
            }
            Err(err) if err.contains("没有找到") => {}
            Err(err) => panic!("raster_text failed: {err}"),
        }
    }

    #[test]
    fn adjust_grayscale_sets_channels_equal() {
        let base = vec![200u8, 100, 50, 255].repeat(16 * 16);
        let mut doc = PhotoDoc::from_rgba("a1".into(), "t".into(), 16, 16, base);
        doc.adjust(Adjust::Grayscale);
        let out = doc.composite();
        assert_eq!(out[0], out[1]);
        assert_eq!(out[1], out[2]);
    }
}
