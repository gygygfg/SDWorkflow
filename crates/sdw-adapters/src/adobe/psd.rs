//! PSD（Photoshop 文档）读写。
//!
//! 只处理 8 位 RGB / 灰度、未压缩或 RLE 压缩的图层；图层组会打平并给出提示，
//! 调整层/文字层/智能对象等没有像素的图层会被跳过（同样进 warnings）。
//!
//! 写入端生成 8 位 RGBA、RLE 压缩、带合并图的标准 PSD，Photoshop 可直接打开。

use sdw_app::adobe::{PsdDocument, PsdLayer};

const MAX_SIDE: u32 = 16_384;
const MAX_LAYERS: usize = 512;

/// 读取 PSD。成功时图层自底向上排列。
pub fn read_psd(bytes: &[u8]) -> Result<PsdDocument, String> {
    let mut cursor = Cursor::new(bytes);
    if cursor.take(4)? != b"8BPS" {
        return Err("不是 PSD 文件（缺少 8BPS 签名）".into());
    }
    let version = cursor.u16()?;
    if version != 1 {
        return Err(format!("不支持 PSD 版本 {version}（.psb 大文档暂不支持）"));
    }
    cursor.skip(6)?;
    let channels = cursor.u16()?;
    let height = cursor.u32()?;
    let width = cursor.u32()?;
    let depth = cursor.u16()?;
    let color_mode = cursor.u16()?;
    if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
        return Err(format!("PSD 尺寸不合法: {width}x{height}"));
    }
    if depth != 8 {
        return Err(format!("暂不支持 {depth} 位深的 PSD（只支持 8 位）"));
    }
    if color_mode != 3 && color_mode != 1 {
        return Err(format!(
            "暂不支持该色彩模式的 PSD（mode={color_mode}，只支持 RGB/灰度）"
        ));
    }
    if channels == 0 || channels > 56 {
        return Err(format!("PSD 通道数不合法: {channels}"));
    }

    let color_len = cursor.u32()? as usize;
    cursor.skip(color_len)?;
    let resources_len = cursor.u32()? as usize;
    cursor.skip(resources_len)?;
    let layer_mask_len = cursor.u32()? as usize;
    let layer_mask = cursor.take(layer_mask_len)?;

    let mut warnings = Vec::new();
    let layers = parse_layers(layer_mask, width, height, color_mode, &mut warnings)?;

    let mut doc = PsdDocument {
        width,
        height,
        layers,
        warnings,
    };

    if doc.layers.is_empty() {
        // 拼合后的 PSD 没有图层记录，用合并图数据当唯一背景层。
        let compression_cursor = &mut cursor;
        let merged = parse_merged(compression_cursor, width, height, channels, color_mode)?;
        if let Some(rgba) = merged {
            doc.layers.push(PsdLayer {
                name: "背景".into(),
                visible: true,
                opacity: 255,
                blend: "norm".into(),
                left: 0,
                top: 0,
                width,
                height,
                rgba,
            });
        } else {
            return Err("PSD 里没有可读取的像素图层".into());
        }
    }

    if doc.layers.len() > MAX_LAYERS {
        doc.warnings.push(format!(
            "图层过多（{}），只保留前 {MAX_LAYERS} 层",
            doc.layers.len()
        ));
        doc.layers.truncate(MAX_LAYERS);
    }
    Ok(doc)
}

fn parse_layers(
    section: &[u8],
    doc_width: u32,
    doc_height: u32,
    color_mode: u16,
    warnings: &mut Vec<String>,
) -> Result<Vec<PsdLayer>, String> {
    let mut cursor = Cursor::new(section);
    if section.len() < 4 {
        return Ok(Vec::new());
    }
    let layer_info_len = cursor.u32()? as usize;
    if layer_info_len == 0 || layer_info_len > section.len() {
        return Ok(Vec::new());
    }
    let layer_info = cursor.take(layer_info_len)?;
    let mut info = Cursor::new(layer_info);
    let count = info.i16()?;
    let layer_count = count.unsigned_abs() as usize;
    if layer_count > MAX_LAYERS {
        return Err(format!("PSD 图层太多（{layer_count}）"));
    }

    struct Record {
        rect: (i32, i32, i32, i32),
        channels: Vec<(i16, u32)>,
        blend: String,
        opacity: u8,
        visible: bool,
        clipping: u8,
        name: String,
        is_group: bool,
    }

    let mut records = Vec::with_capacity(layer_count);
    for index in 0..layer_count {
        let top = info.i32()?;
        let left = info.i32()?;
        let bottom = info.i32()?;
        let right = info.i32()?;
        let channel_count = info.u16()? as usize;
        if channel_count > 64 {
            return Err(format!("第 {} 层的通道数不合法", index + 1));
        }
        let mut channels = Vec::with_capacity(channel_count);
        for _ in 0..channel_count {
            let id = info.i16()?;
            let len = info.u32()?;
            channels.push((id, len));
        }
        let sig = info.take(4)?;
        if sig == b"8B64" {
            return Err("暂不支持 64 位 PSD 图层".into());
        }
        if sig != b"8BIM" {
            return Err(format!("第 {} 层的混合模式签名不合法", index + 1));
        }
        let blend = String::from_utf8_lossy(info.take(4)?).to_string();
        let opacity = info.u8()?;
        let clipping = info.u8()?;
        let flags = info.u8()?;
        info.skip(1)?;
        let extra_len = info.u32()? as usize;
        let extra = info.take(extra_len)?;

        let (name, is_group) = parse_extra(extra)?;
        let name = if name.is_empty() {
            format!("图层 {}", index + 1)
        } else {
            name
        };
        records.push(Record {
            rect: (top, left, bottom, right),
            channels,
            blend,
            opacity,
            visible: flags & 0x02 == 0,
            clipping,
            name,
            is_group,
        });
    }

    let mut layers = Vec::new();
    let mut skipped_groups = 0usize;
    let mut skipped_empty = Vec::new();
    let mut clipped = 0usize;
    for (index, record) in records.iter().enumerate() {
        let (top, left, bottom, right) = record.rect;
        let width = (right - left).max(0) as u32;
        let height = (bottom - top).max(0) as u32;
        let mut planes: Vec<Option<Vec<u8>>> = Vec::new();
        let mut rle_error: Option<String> = None;

        for (channel_id, len) in &record.channels {
            let compression = info.u16()?;
            if compression == 2 || compression == 3 {
                return Err(format!(
                    "第 {} 层的 ZIP 压缩暂不支持，请在 Photoshop 里用「最大兼容」或 RLE 保存",
                    index + 1
                ));
            }
            if width == 0 || height == 0 {
                if *len > 2 {
                    info.skip((*len as usize).saturating_sub(2))?;
                }
                planes.push(None);
                continue;
            }
            let needed = (width as usize) * (height as usize);
            let decoded = match compression {
                0 => {
                    let raw = info.take(needed)?;
                    raw.to_vec()
                }
                1 => {
                    let counts = info.take(height as usize * 2)?;
                    let mut counts_cursor = Cursor::new(counts);
                    let mut row_lengths = Vec::with_capacity(height as usize);
                    let mut total = 0usize;
                    for _ in 0..height {
                        let row = counts_cursor.u16()? as usize;
                        total += row;
                        row_lengths.push(row);
                    }
                    let packed = info.take(total)?;
                    let mut packed_cursor = Cursor::new(packed);
                    let mut out = Vec::with_capacity(needed);
                    for row_len in row_lengths {
                        let row = packed_cursor.take(row_len)?;
                        match decode_packbits(row, width as usize) {
                            Ok(decoded) => out.extend_from_slice(&decoded),
                            Err(error) => {
                                rle_error = Some(error);
                                break;
                            }
                        }
                    }
                    out
                }
                other => {
                    return Err(format!("不支持的通道压缩方式 {other}"));
                }
            };
            match *channel_id {
                -1 | 0 | 1 | 2 => planes.push(Some(pad_channel(decoded, needed))),
                _ => planes.push(None),
            }
        }
        if let Some(error) = rle_error {
            return Err(format!("第 {} 层 RLE 解码失败: {error}", index + 1));
        }
        let channel = |id: i16| -> Option<&Vec<u8>> {
            record
                .channels
                .iter()
                .position(|(channel_id, _)| *channel_id == id)
                .and_then(|position| planes.get(position))
                .and_then(|plane| plane.as_ref())
        };
        if record.is_group || width == 0 || height == 0 {
            if record.is_group {
                skipped_groups += 1;
            } else {
                skipped_empty.push(record.name.clone());
            }
            continue;
        }
        if record.clipping == 1 {
            clipped += 1;
        }
        let alpha = channel(-1);
        let needed = (width as usize) * (height as usize);
        let mut rgba = Vec::with_capacity(needed * 4);
        if color_mode == 1 {
            let gray = channel(0);
            for i in 0..needed {
                let value = gray.map(|plane| plane[i]).unwrap_or(0);
                rgba.extend_from_slice(&[value, value, value, alpha.map(|a| a[i]).unwrap_or(255)]);
            }
        } else {
            let red = channel(0);
            let green = channel(1);
            let blue = channel(2);
            for i in 0..needed {
                rgba.extend_from_slice(&[
                    red.map(|plane| plane[i]).unwrap_or(0),
                    green.map(|plane| plane[i]).unwrap_or(0),
                    blue.map(|plane| plane[i]).unwrap_or(0),
                    alpha.map(|a| a[i]).unwrap_or(255),
                ]);
            }
        }
        let layer_left = left.max(0).min(doc_width as i32);
        let layer_top = top.max(0).min(doc_height as i32);
        let layer_width = width.min(doc_width.saturating_sub(layer_left as u32));
        let layer_height = height.min(doc_height.saturating_sub(layer_top as u32));
        if layer_width == 0 || layer_height == 0 {
            skipped_empty.push(record.name.clone());
            continue;
        }
        if layer_width != width || layer_height != height {
            // 超出画布的部分裁掉（PSD 允许图层越界）。
            let mut clipped_rgba = Vec::with_capacity((layer_width * layer_height) as usize * 4);
            for row in 0..layer_height as usize {
                let start = row * width as usize * 4;
                clipped_rgba.extend_from_slice(&rgba[start..start + layer_width as usize * 4]);
            }
            rgba = clipped_rgba;
        }
        layers.push(PsdLayer {
            name: record.name.clone(),
            visible: record.visible,
            opacity: record.opacity,
            blend: normalize_blend(&record.blend),
            left: layer_left,
            top: layer_top,
            width: layer_width,
            height: layer_height,
            rgba,
        });
    }

    if skipped_groups > 0 {
        warnings.push(format!("已打平 {skipped_groups} 个图层组"));
    }
    if clipped > 0 {
        warnings.push(format!("{clipped} 个剪贴蒙版图层按普通图层导入"));
    }
    if !skipped_empty.is_empty() {
        let names: Vec<_> = skipped_empty.iter().take(5).cloned().collect();
        let suffix = if skipped_empty.len() > 5 { " 等" } else { "" };
        warnings.push(format!(
            "跳过 {} 个没有像素的图层（文字/调整层/智能对象）: {}{suffix}",
            skipped_empty.len(),
            names.join("、")
        ));
    }
    Ok(layers)
}

fn parse_extra(extra: &[u8]) -> Result<(String, bool), String> {
    if extra.is_empty() {
        return Ok((String::new(), false));
    }
    let mut cursor = Cursor::new(extra);
    let mask_len = cursor.u32()? as usize;
    cursor.skip(mask_len)?;
    let ranges_len = cursor.u32()? as usize;
    cursor.skip(ranges_len)?;

    let mut pascal = String::new();
    if cursor.remaining() > 0 {
        let len = cursor.u8()? as usize;
        let bytes = cursor.take(len)?;
        pascal = String::from_utf8_lossy(bytes).to_string();
        let consumed = 1 + len;
        let pad = (4 - (consumed % 4)) % 4;
        cursor.skip(pad)?;
    }

    let mut unicode = String::new();
    let mut is_group = false;
    while cursor.remaining() >= 12 {
        let sig = cursor.take(4)?;
        if sig != b"8BIM" && sig != b"8B64" {
            break;
        }
        let key = cursor.take(4)?;
        let len = cursor.u32()? as usize;
        let data = cursor.take(len)?;
        match key {
            b"luni" => {
                let mut inner = Cursor::new(data);
                let count = inner.u32()? as usize;
                let byte_len = count.saturating_mul(2).min(inner.remaining());
                let raw = inner.take(byte_len)?;
                let mut units = Vec::with_capacity(count);
                for chunk in raw.chunks_exact(2) {
                    units.push(u16::from_be_bytes([chunk[0], chunk[1]]));
                }
                unicode = String::from_utf16_lossy(&units);
            }
            b"lsct" => {
                if data.len() >= 4 {
                    let kind = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                    is_group = matches!(kind, 1 | 2);
                }
            }
            _ => {}
        }
        if len % 2 == 1 {
            cursor.skip(1)?;
        }
    }
    let name = if unicode.trim().is_empty() {
        pascal.trim().to_string()
    } else {
        unicode.trim_end_matches('\u{0}').trim().to_string()
    };
    Ok((name, is_group))
}

fn parse_merged(
    cursor: &mut Cursor<'_>,
    width: u32,
    height: u32,
    channels: u16,
    color_mode: u16,
) -> Result<Option<Vec<u8>>, String> {
    if cursor.remaining() < 2 {
        return Ok(None);
    }
    let compression = cursor.u16()?;
    let planes = match compression {
        0 => {
            let mut planes = Vec::with_capacity(channels as usize);
            for _ in 0..channels {
                planes.push(cursor.take((width * height) as usize)?.to_vec());
            }
            planes
        }
        1 => {
            let row_counts = cursor.take(height as usize * channels as usize * 2)?;
            let mut counts = Cursor::new(row_counts);
            let mut lengths = Vec::with_capacity(height as usize * channels as usize);
            for _ in 0..channels {
                for _ in 0..height {
                    lengths.push(counts.u16()? as usize);
                }
            }
            let mut planes = Vec::with_capacity(channels as usize);
            for _ in 0..channels {
                let mut plane = Vec::with_capacity((width * height) as usize);
                for _ in 0..height {
                    let row_len = lengths.remove(0);
                    let row = cursor.take(row_len)?;
                    plane.extend_from_slice(&decode_packbits(row, width as usize)?);
                }
                planes.push(plane);
            }
            planes
        }
        other => return Err(format!("合并图数据压缩方式 {other} 暂不支持")),
    };
    let needed = (width * height) as usize;
    let mut rgba = Vec::with_capacity(needed * 4);
    if color_mode == 1 {
        let gray = planes.first().map(|p| p.as_slice()).unwrap_or(&[]);
        let alpha = planes.get(1).map(|p| p.as_slice()).unwrap_or(&[]);
        for i in 0..needed {
            let value = gray.get(i).copied().unwrap_or(0);
            rgba.extend_from_slice(&[value, value, value, alpha.get(i).copied().unwrap_or(255)]);
        }
    } else {
        for i in 0..needed {
            rgba.extend_from_slice(&[
                planes.first().and_then(|p| p.get(i)).copied().unwrap_or(0),
                planes.get(1).and_then(|p| p.get(i)).copied().unwrap_or(0),
                planes.get(2).and_then(|p| p.get(i)).copied().unwrap_or(0),
                planes.get(3).and_then(|p| p.get(i)).copied().unwrap_or(255),
            ]);
        }
    }
    Ok(Some(rgba))
}

/// 把 PSD 图层合成为一张 RGBA 图（用于预览）。
pub fn flatten(doc: &PsdDocument) -> Vec<u8> {
    let width = doc.width as usize;
    let height = doc.height as usize;
    let mut out = vec![0f32; width * height * 4];
    for layer in &doc.layers {
        if !layer.visible || layer.opacity == 0 {
            continue;
        }
        let opacity = layer.opacity as f32 / 255.0;
        for row in 0..layer.height as usize {
            let cy = layer.top + row as i32;
            if cy < 0 || cy >= height as i32 {
                continue;
            }
            for column in 0..layer.width as usize {
                let cx = layer.left + column as i32;
                if cx < 0 || cx >= width as i32 {
                    continue;
                }
                let source = (row * layer.width as usize + column) * 4;
                let alpha = layer.rgba[source + 3] as f32 / 255.0 * opacity;
                if alpha <= 0.0 {
                    continue;
                }
                let target = (cy as usize * width + cx as usize) * 4;
                let source_color = [
                    layer.rgba[source] as f32 / 255.0,
                    layer.rgba[source + 1] as f32 / 255.0,
                    layer.rgba[source + 2] as f32 / 255.0,
                ];
                let backdrop = [out[target], out[target + 1], out[target + 2]];
                let backdrop_alpha = out[target + 3];
                let blended = blend(backdrop, source_color, layer.blend.trim());
                let out_alpha = alpha + backdrop_alpha * (1.0 - alpha);
                if out_alpha <= 0.0 {
                    continue;
                }
                for channel in 0..3 {
                    let mixed = (1.0 - alpha) * backdrop_alpha * backdrop[channel]
                        + alpha
                            * ((1.0 - backdrop_alpha) * source_color[channel]
                                + backdrop_alpha * blended[channel]);
                    out[target + channel] = (mixed / out_alpha).clamp(0.0, 1.0);
                }
                out[target + 3] = out_alpha;
            }
        }
    }
    let mut rgba = Vec::with_capacity(width * height * 4);
    for value in out {
        rgba.push((value * 255.0).round().clamp(0.0, 255.0) as u8);
    }
    rgba
}

fn blend(backdrop: [f32; 3], source: [f32; 3], mode: &str) -> [f32; 3] {
    let per = |f: &dyn Fn(f32, f32) -> f32| {
        [
            f(backdrop[0], source[0]),
            f(backdrop[1], source[1]),
            f(backdrop[2], source[2]),
        ]
    };
    match mode {
        "mul" => per(&|b, s| b * s),
        "scrn" => per(&|b, s| 1.0 - (1.0 - b) * (1.0 - s)),
        "over" => per(&|b, s| {
            if b <= 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        }),
        "dark" => per(&|b, s| b.min(s)),
        "lite" => per(&|b, s| b.max(s)),
        "diff" => per(&|b, s| (b - s).abs()),
        "hLit" => per(&|b, s| {
            if s <= 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        }),
        "sLit" => per(&|b, s| {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                b + (2.0 * s - 1.0)
                    * ((if b <= 0.25 {
                        ((16.0 * b - 12.0) * b + 4.0) * b
                    } else {
                        b.sqrt()
                    }) - b)
            }
        }),
        "div" => per(&|b, s| {
            if s >= 1.0 {
                1.0
            } else {
                (b / (1.0 - s)).min(1.0)
            }
        }),
        "idiv" => per(&|b, s| {
            if s <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - b) / s).min(1.0)
            }
        }),
        "lbrn" => per(&|b, s| (b + s - 1.0).max(0.0)),
        "lddg" => per(&|b, s| (b + s).min(1.0)),
        "smud" => per(&|b, s| b + s - 2.0 * b * s),
        _ => source,
    }
}

fn normalize_blend(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed {
        "norm" | "pass" => "norm".into(),
        "mul" | "scrn" | "over" | "dark" | "lite" | "diff" | "hLit" | "sLit" | "div" | "idiv"
        | "lbrn" | "lddg" | "smud" => trimmed.into(),
        _ => "norm".into(),
    }
}

/// 把 PSD 文档写成 8 位 RGBA、RLE 压缩的标准 PSD。
pub fn write_psd(doc: &PsdDocument) -> Result<Vec<u8>, String> {
    if !(1..=MAX_SIDE).contains(&doc.width) || !(1..=MAX_SIDE).contains(&doc.height) {
        return Err(format!("PSD 尺寸不合法: {}x{}", doc.width, doc.height));
    }
    if doc.layers.len() > MAX_LAYERS {
        return Err(format!("图层不能超过 {MAX_LAYERS} 个"));
    }

    let mut records = Vec::with_capacity(doc.layers.len());
    for (index, layer) in doc.layers.iter().enumerate() {
        if layer.width == 0 || layer.height == 0 {
            return Err(format!("第 {} 层尺寸为 0", index + 1));
        }
        let expected = layer.width as usize * layer.height as usize * 4;
        if layer.rgba.len() != expected {
            return Err(format!(
                "第 {} 层像素长度不对（{} != {expected}）",
                index + 1,
                layer.rgba.len()
            ));
        }
        let mut channels = Vec::with_capacity(4);
        for channel in 0..4usize {
            let mut plane = Vec::with_capacity(layer.width as usize * layer.height as usize);
            for pixel in layer.rgba.chunks_exact(4) {
                plane.push(pixel[channel]);
            }
            let encoded = rle_channel(&plane, layer.width, layer.height);
            channels.push(encoded);
        }
        records.push((layer.clone(), channels));
    }

    let mut out = Vec::new();
    out.extend_from_slice(b"8BPS");
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&[0u8; 6]);
    out.extend_from_slice(&4u16.to_be_bytes());
    out.extend_from_slice(&doc.height.to_be_bytes());
    out.extend_from_slice(&doc.width.to_be_bytes());
    out.extend_from_slice(&8u16.to_be_bytes());
    out.extend_from_slice(&3u16.to_be_bytes()); // RGB
    out.extend_from_slice(&0u32.to_be_bytes()); // 颜色模式数据
    out.extend_from_slice(&0u32.to_be_bytes()); // 图像资源

    let mut layer_info = Vec::new();
    layer_info.extend_from_slice(&(doc.layers.len() as i16).to_be_bytes());
    for (layer, channels) in &records {
        let top = layer.top;
        let left = layer.left;
        let bottom = layer.top + layer.height as i32;
        let right = layer.left + layer.width as i32;
        for value in [top, left, bottom, right] {
            layer_info.extend_from_slice(&value.to_be_bytes());
        }
        layer_info.extend_from_slice(&4u16.to_be_bytes());
        for (index, encoded) in channels.iter().enumerate() {
            let id: i16 = match index {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => -1,
            };
            layer_info.extend_from_slice(&id.to_be_bytes());
            layer_info.extend_from_slice(&((encoded.len() + 2) as u32).to_be_bytes());
        }
        layer_info.extend_from_slice(b"8BIM");
        layer_info.extend_from_slice(&blend_key(&layer.blend));
        layer_info.push(layer.opacity);
        layer_info.push(0); // clipping
        layer_info.push(if layer.visible { 0 } else { 0x02 });
        layer_info.push(0); // filler
        let mut extra = Vec::new();
        extra.extend_from_slice(&0u32.to_be_bytes()); // mask
        extra.extend_from_slice(&0u32.to_be_bytes()); // blending ranges
        let name_bytes = layer.name.as_bytes();
        let mut name_len = name_bytes.len().min(255);
        while name_len > 0 && !layer.name.is_char_boundary(name_len) {
            name_len -= 1;
        }
        extra.push(name_len as u8);
        extra.extend_from_slice(&name_bytes[..name_len]);
        let consumed = 1 + name_len;
        let pad = (4 - (consumed % 4)) % 4;
        extra.extend(std::iter::repeat_n(0u8, pad));
        // Unicode 图层名（Photoshop CS 以后优先读这个）。
        let utf16: Vec<u16> = layer.name.encode_utf16().collect();
        let mut luni = Vec::new();
        luni.extend_from_slice(&(utf16.len() as u32).to_be_bytes());
        for unit in &utf16 {
            luni.extend_from_slice(&unit.to_be_bytes());
        }
        extra.extend_from_slice(b"8BIM");
        extra.extend_from_slice(b"luni");
        extra.extend_from_slice(&(luni.len() as u32).to_be_bytes());
        extra.extend_from_slice(&luni);
        if luni.len() % 2 == 1 {
            extra.push(0);
        }
        layer_info.extend_from_slice(&(extra.len() as u32).to_be_bytes());
        layer_info.extend_from_slice(&extra);
    }
    for (_, channels) in &records {
        for encoded in channels {
            layer_info.extend_from_slice(&1u16.to_be_bytes()); // RLE
            layer_info.extend_from_slice(encoded);
        }
    }
    if layer_info.len() % 2 == 1 {
        layer_info.push(0);
    }

    let mut layer_mask = Vec::new();
    layer_mask.extend_from_slice(&(layer_info.len() as u32).to_be_bytes());
    layer_mask.extend_from_slice(&layer_info);
    layer_mask.extend_from_slice(&0u32.to_be_bytes()); // 全局图层蒙版
    layer_mask.extend_from_slice(&0u32.to_be_bytes()); // 附加图层信息

    out.extend_from_slice(&(layer_mask.len() as u32).to_be_bytes());
    out.extend_from_slice(&layer_mask);

    let merged = flatten(doc);
    out.extend_from_slice(&1u16.to_be_bytes()); // RLE
                                                // PSD 合并图数据布局：所有通道的行长度表先连续写出，再写各通道的 PackBits 数据。
    let mut merged_counts = Vec::new();
    let mut merged_packed = Vec::new();
    let rows_bytes = doc.height as usize * 2;
    for channel in 0..4usize {
        let mut plane = Vec::with_capacity(doc.width as usize * doc.height as usize);
        for pixel in merged.chunks_exact(4) {
            plane.push(pixel[channel]);
        }
        let encoded = rle_channel(&plane, doc.width, doc.height);
        merged_counts.extend_from_slice(&encoded[..rows_bytes]);
        merged_packed.extend_from_slice(&encoded[rows_bytes..]);
    }
    out.extend_from_slice(&merged_counts);
    out.extend_from_slice(&merged_packed);
    Ok(out)
}

fn blend_key(mode: &str) -> [u8; 4] {
    let mut key = *b"norm";
    let bytes = mode.as_bytes();
    for (index, byte) in bytes.iter().take(4).enumerate() {
        key[index] = *byte;
    }
    for byte in key.iter_mut().take(4).skip(bytes.len().min(4)) {
        *byte = b' ';
    }
    key
}

fn rle_channel(plane: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut rows = Vec::with_capacity(height as usize * 2);
    let mut packed = Vec::new();
    for row in 0..height as usize {
        let start = row * width as usize;
        let end = start + width as usize;
        let encoded = encode_packbits(&plane[start..end]);
        rows.extend_from_slice(&(encoded.len() as u16).to_be_bytes());
        packed.extend_from_slice(&encoded);
    }
    rows.extend_from_slice(&packed);
    rows
}

fn encode_packbits(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < data.len() {
        let mut run = 1;
        while index + run < data.len() && data[index + run] == data[index] && run < 128 {
            run += 1;
        }
        if run >= 3 {
            out.push((257 - run) as u8);
            out.push(data[index]);
            index += run;
        } else {
            let mut literal = 1;
            while index + literal < data.len() && literal < 128 {
                let mut next = 1;
                while index + literal + next < data.len()
                    && data[index + literal + next] == data[index + literal]
                    && next < 3
                {
                    next += 1;
                }
                if next >= 3 {
                    break;
                }
                literal += 1;
            }
            out.push((literal - 1) as u8);
            out.extend_from_slice(&data[index..index + literal]);
            index += literal;
        }
    }
    out
}

fn decode_packbits(data: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(expected);
    let mut index = 0;
    while out.len() < expected {
        if index >= data.len() {
            return Err("RLE 数据提前结束".into());
        }
        let control = data[index] as i8;
        index += 1;
        if control >= 0 {
            let count = control as usize + 1;
            if index + count > data.len() {
                return Err("RLE 字面量越界".into());
            }
            out.extend_from_slice(&data[index..index + count]);
            index += count;
        } else if control != -128 {
            let count = 1 - control as isize;
            let count = count as usize;
            if index >= data.len() {
                return Err("RLE 重复字越界".into());
            }
            let value = data[index];
            index += 1;
            out.extend(std::iter::repeat_n(value, count));
        }
    }
    out.truncate(expected);
    Ok(out)
}

fn pad_channel(mut plane: Vec<u8>, needed: usize) -> Vec<u8> {
    if plane.len() < needed {
        plane.resize(needed, 0);
    }
    plane.truncate(needed);
    plane
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], String> {
        if self.pos + len > self.data.len() {
            return Err(format!(
                "PSD 数据截断（需要 {len} 字节，剩余 {}）",
                self.remaining()
            ));
        }
        let slice = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    fn skip(&mut self, len: usize) -> Result<(), String> {
        self.take(len).map(|_| ())
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, String> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn i16(&mut self) -> Result<i16, String> {
        Ok(self.u16()? as i16)
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(self.u32()? as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(name: &str, width: u32, height: u32, rgba: [u8; 4]) -> PsdLayer {
        PsdLayer {
            name: name.into(),
            visible: true,
            opacity: 255,
            blend: "norm".into(),
            left: 0,
            top: 0,
            width,
            height,
            rgba: rgba
                .iter()
                .copied()
                .cycle()
                .take(width as usize * height as usize * 4)
                .collect(),
        }
    }

    #[test]
    fn roundtrips_layers_and_names() {
        let doc = PsdDocument {
            width: 8,
            height: 4,
            layers: vec![
                layer("底图", 8, 4, [200, 30, 40, 255]),
                layer("高光 · 中文名", 8, 4, [10, 20, 30, 128]),
            ],
            warnings: Vec::new(),
        };
        let bytes = write_psd(&doc).unwrap();
        let read = read_psd(&bytes).unwrap();
        assert_eq!(read.width, 8);
        assert_eq!(read.height, 4);
        assert_eq!(read.layers.len(), 2);
        assert_eq!(read.layers[0].name, "底图");
        assert_eq!(read.layers[1].name, "高光 · 中文名");
        assert_eq!(read.layers[1].rgba[..4], [10, 20, 30, 128]);
    }

    #[test]
    fn roundtrips_visibility_and_opacity() {
        let mut top = layer("上", 2, 2, [1, 2, 3, 255]);
        top.visible = false;
        top.opacity = 77;
        top.blend = "mul".into();
        let doc = PsdDocument {
            width: 2,
            height: 2,
            layers: vec![layer("下", 2, 2, [9, 9, 9, 255]), top],
            warnings: Vec::new(),
        };
        let bytes = write_psd(&doc).unwrap();
        let read = read_psd(&bytes).unwrap();
        assert!(!read.layers[1].visible);
        assert_eq!(read.layers[1].opacity, 77);
        assert_eq!(read.layers[1].blend, "mul");
    }

    #[test]
    fn packbits_roundtrip() {
        let data = [0u8, 1, 1, 1, 2, 3, 4, 4, 4, 4, 5, 6, 7, 8, 9, 9, 9];
        let encoded = encode_packbits(&data);
        assert_eq!(decode_packbits(&encoded, data.len()).unwrap(), data);
    }

    #[test]
    fn rejects_non_psd() {
        let error = read_psd(b"not a psd").unwrap_err();
        assert!(error.contains("8BPS"));
    }

    #[test]
    fn flatten_uses_opacity() {
        let doc = PsdDocument {
            width: 1,
            height: 1,
            layers: vec![
                layer("下", 1, 1, [0, 0, 0, 255]),
                PsdLayer {
                    opacity: 128,
                    ..layer("上", 1, 1, [255, 255, 255, 255])
                },
            ],
            warnings: Vec::new(),
        };
        let rgba = flatten(&doc);
        assert!(rgba[0] > 120 && rgba[0] < 136, "{}", rgba[0]);
    }
}
