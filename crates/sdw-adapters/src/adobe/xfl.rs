//! XFL / FLA（Adobe Animate 工程）读写。
//!
//! `.fla`（CS6 以后）本质是包含 `DOMDocument.xml` 与 `LIBRARY/` 的 zip。
//! 这里只处理位图图层与逐帧摆放；矢量图形、元件（symbol）和声音会跳过并写进
//! warnings，不会假装已经完整支持。

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};

use sdw_app::adobe::{XflBitmap, XflClip, XflDocument};

use super::xml::{attr_f64, attr_u32, escape_xml, parse_xml, XNode};
use super::MAX_ARCHIVE_BYTES;

const MAX_ENTRIES: usize = 4096;
const DEFAULT_FPS: f64 = 24.0;

pub fn read_xfl(bytes: &[u8]) -> Result<XflDocument, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("不是合法的 .fla（zip）: {e}"))?;
    if archive.len() > MAX_ENTRIES {
        return Err(format!("FLA 内条目过多（{}）", archive.len()));
    }
    let mut entries: HashMap<String, Vec<u8>> = HashMap::new();
    let mut total = 0usize;
    for index in 0..archive.len() {
        let mut file = archive
            .by_index(index)
            .map_err(|e| format!("读取 FLA 条目失败: {e}"))?;
        if file.is_dir() {
            continue;
        }
        let name = file.name().replace('\\', "/");
        let mut data = Vec::new();
        file.read_to_end(&mut data)
            .map_err(|e| format!("读取 {name} 失败: {e}"))?;
        total += data.len();
        if total > MAX_ARCHIVE_BYTES {
            return Err("FLA 解包后体积过大".into());
        }
        entries.insert(name, data);
    }
    let dom = entries
        .get("DOMDocument.xml")
        .ok_or_else(|| "FLA 里缺少 DOMDocument.xml（不是 XFL 结构）".to_string())?;
    let dom = String::from_utf8_lossy(dom).to_string();
    let root = parse_xml(&dom)?;

    let width = attr_u32(&root, "width").unwrap_or(550).clamp(1, 8192);
    let height = attr_u32(&root, "height").unwrap_or(400).clamp(1, 8192);
    let fps = attr_f64(&root, "frameRate")
        .unwrap_or(DEFAULT_FPS)
        .clamp(1.0, 120.0);

    let mut warnings = Vec::new();
    // 库里的位图：name -> 解包出来的字节。
    let mut library: HashMap<String, Vec<u8>> = HashMap::new();
    let mut bitmaps = Vec::new();
    if let Some(library_node) = root.child("library") {
        for item in library_node.children_named("DOMBitmapItem") {
            let name = item.attr("name").unwrap_or_default().to_string();
            if name.is_empty() {
                continue;
            }
            let mut found = None;
            for key in ["href", "bitmapDataHRef", "name"] {
                if let Some(value) = item.attr(key) {
                    let normalized = value.replace('\\', "/");
                    if let Some(bytes) = entries.get(&normalized) {
                        found = Some(bytes.clone());
                        break;
                    }
                    let prefixed = format!("LIBRARY/{normalized}");
                    if let Some(bytes) = entries.get(&prefixed) {
                        found = Some(bytes.clone());
                        break;
                    }
                }
            }
            match found {
                Some(bytes) => {
                    let mime = sniff_image(&bytes).unwrap_or("image/png");
                    library.insert(name.clone(), bytes.clone());
                    bitmaps.push(XflBitmap {
                        name,
                        bytes,
                        mime: mime.into(),
                    });
                }
                None => warnings.push(format!("位图 {name} 引用了外部文件，未随 FLA 打包")),
            }
        }
    } else {
        warnings.push("FLA 没有库（library）节点".into());
    }

    let mut layers = Vec::new();
    let mut clips = Vec::new();
    let mut vector_shapes = 0usize;
    let mut symbols = 0usize;
    if let Some(timelines) = root.child("timelines") {
        if let Some(timeline) = timelines.children_named("DOMTimeline").into_iter().next() {
            if let Some(layer_container) = timeline.child("layers") {
                for (layer_index, layer) in layer_container
                    .children_named("DOMLayer")
                    .iter()
                    .enumerate()
                {
                    let layer_name = layer
                        .attr("name")
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("图层 {}", layer_index + 1));
                    layers.push(layer_name.clone());
                    let Some(frames) = layer.child("frames") else {
                        continue;
                    };
                    let mut frame_nodes: Vec<&XNode> = frames.children_named("DOMFrame");
                    frame_nodes.sort_by_key(|frame| attr_u32(frame, "index").unwrap_or(0));
                    let mut keyframes: Vec<u32> = frame_nodes
                        .iter()
                        .filter(|frame| {
                            attr_u32(frame, "keyMode").unwrap_or(9728) != 8192 // 8192 = 非关键帧
                        })
                        .map(|frame| attr_u32(frame, "index").unwrap_or(0))
                        .collect();
                    keyframes.sort_unstable();
                    keyframes.dedup();
                    for (position, keyframe) in keyframes.iter().enumerate() {
                        let next = keyframes.get(position + 1).copied().unwrap_or_else(|| {
                            frame_nodes
                                .iter()
                                .find(|f| attr_u32(f, "index") == Some(*keyframe))
                                .and_then(|f| attr_u32(f, "duration"))
                                .map(|duration| keyframe + duration.max(1))
                                .unwrap_or(keyframe + 1)
                        });
                        let span = next.saturating_sub(*keyframe).max(1);
                        let Some(frame) = frame_nodes
                            .iter()
                            .find(|f| attr_u32(f, "index") == Some(*keyframe))
                        else {
                            continue;
                        };
                        if let Some(elements) = frame.child("elements") {
                            let mut instances = Vec::new();
                            collect_bitmap_instances(elements, &mut instances);
                            for (library_name, x, y) in instances {
                                let bitmap = bitmaps
                                    .iter()
                                    .position(|bitmap| bitmap.name == library_name);
                                let clip_name = library_name
                                    .rsplit('/')
                                    .next()
                                    .unwrap_or(&library_name)
                                    .to_string();
                                clips.push(XflClip {
                                    layer: layer_index,
                                    start_frame: *keyframe,
                                    duration_frames: span,
                                    name: clip_name,
                                    bitmap,
                                    x,
                                    y,
                                });
                            }
                            for element in &elements.children {
                                match element.name.as_str() {
                                    "DOMShape" | "DOMGroup" => vector_shapes += 1,
                                    "DOMSymbolInstance" => symbols += 1,
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if vector_shapes > 0 {
        warnings.push(format!(
            "{vector_shapes} 个矢量图形未导入（本工具只支持位图图层）"
        ));
    }
    if symbols > 0 {
        warnings.push(format!("{symbols} 个元件实例未解析"));
    }
    if clips.is_empty() {
        warnings.push("FLA 时间轴上没有可用的位图帧".into());
    }

    // 库位图没有出现在时间轴上时也保留，便于用户当作素材使用。
    let _ = &library;

    Ok(XflDocument {
        width,
        height,
        fps,
        layers,
        bitmaps,
        clips,
        warnings,
    })
}

fn collect_bitmap_instances(node: &XNode, out: &mut Vec<(String, f64, f64)>) {
    for child in &node.children {
        if child.name == "DOMBitmapInstance" {
            if let Some(name) = child.attr("libraryItemName") {
                let mut x = 0.0;
                let mut y = 0.0;
                if let Some(matrix) = child.child("matrix") {
                    if let Some(inner) = matrix.child("Matrix") {
                        x = attr_f64(inner, "tx").unwrap_or(0.0);
                        y = attr_f64(inner, "ty").unwrap_or(0.0);
                    }
                }
                out.push((name.to_string(), x, y));
            }
        }
        // 元件实例内部不再展开，避免把别的符号内容算进当前图层。
        if child.name != "DOMSymbolInstance" {
            collect_bitmap_instances(child, out);
        }
    }
}

/// 把应用层的 XFL 文档写成 `.fla`（zip + DOMDocument.xml + LIBRARY/media）。
pub fn write_xfl(doc: &XflDocument) -> Result<Vec<u8>, String> {
    if !(1..=8192).contains(&doc.width) || !(1..=8192).contains(&doc.height) {
        return Err(format!("舞台尺寸不合法: {}x{}", doc.width, doc.height));
    }
    if !(1.0..=120.0).contains(&doc.fps) {
        return Err(format!("帧率不合法: {}", doc.fps));
    }
    if doc.bitmaps.is_empty() {
        return Err("没有可写入的位图资源".into());
    }
    if doc.layers.is_empty() {
        return Err("没有图层".into());
    }
    for (index, bitmap) in doc.bitmaps.iter().enumerate() {
        if bitmap.bytes.is_empty() {
            return Err(format!("第 {} 个位图为空", index + 1));
        }
    }

    let bitmap_names: Vec<String> = doc
        .bitmaps
        .iter()
        .enumerate()
        .map(|(index, bitmap)| {
            let file = sanitize_name(&bitmap.name);
            let file = if file.is_empty() {
                format!("bitmap{index}.png")
            } else {
                file
            };
            format!("LIBRARY/media/{file}")
        })
        .collect();

    let mut dom = String::new();
    dom.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    dom.push_str("<DOMDocument xmlns=\"http://ns.adobe.com/xfl/2008/\" ");
    dom.push_str("xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" ");
    dom.push_str(&format!(
        "xflVersion=\"2.971\" width=\"{}\" height=\"{}\" frameRate=\"{}\" ",
        doc.width,
        doc.height,
        format_number(doc.fps)
    ));
    dom.push_str("currentTimeline=\"1\" versionInfo=\"2.971\">\n");
    dom.push_str("  <timelines>\n");
    dom.push_str("    <DOMTimeline name=\"场景 1\">\n");
    dom.push_str("      <layers>\n");

    for (layer_index, layer_name) in doc.layers.iter().enumerate() {
        let mut layer_clips: Vec<&XflClip> = doc
            .clips
            .iter()
            .filter(|clip| clip.layer == layer_index && clip.bitmap.is_some())
            .collect();
        layer_clips.sort_by_key(|clip| (clip.start_frame, clip.name.clone()));
        dom.push_str(&format!(
            "        <DOMLayer name=\"{}\" color=\"#4F80FF\"{}>\n",
            escape_xml(layer_name),
            if layer_index == 0 {
                " current=\"true\""
            } else {
                ""
            }
        ));
        dom.push_str("          <frames>\n");
        let mut keyframes: Vec<u32> = layer_clips.iter().map(|clip| clip.start_frame).collect();
        if keyframes.first().copied() != Some(0) {
            keyframes.insert(0, 0);
        }
        keyframes.dedup();
        for (position, keyframe) in keyframes.iter().enumerate() {
            let next = keyframes
                .get(position + 1)
                .copied()
                .map(Some)
                .unwrap_or_else(|| {
                    layer_clips
                        .iter()
                        .filter(|clip| clip.start_frame == *keyframe)
                        .map(|clip| clip.start_frame + clip.duration_frames.max(1))
                        .max()
                })
                .unwrap_or(keyframe + 1)
                .max(keyframe + 1);
            let span = next - keyframe;
            dom.push_str(&format!(
                "            <DOMFrame index=\"{keyframe}\" duration=\"{span}\" keyMode=\"9728\">\n"
            ));
            dom.push_str("              <elements>\n");
            for clip in layer_clips
                .iter()
                .filter(|clip| clip.start_frame == *keyframe)
            {
                let Some(bitmap_index) = clip.bitmap else {
                    continue;
                };
                let Some(name) = bitmap_names.get(bitmap_index) else {
                    continue;
                };
                dom.push_str(&format!(
                    "                <DOMBitmapInstance libraryItemName=\"{}\">\n",
                    escape_xml(name)
                ));
                dom.push_str("                  <matrix>\n");
                dom.push_str(&format!(
                    "                    <Matrix a=\"1\" b=\"0\" c=\"0\" d=\"1\" tx=\"{}\" ty=\"{}\"/>\n",
                    format_number(clip.x),
                    format_number(clip.y)
                ));
                dom.push_str("                  </matrix>\n");
                dom.push_str("                </DOMBitmapInstance>\n");
            }
            dom.push_str("              </elements>\n");
            dom.push_str("            </DOMFrame>\n");
        }
        dom.push_str("          </frames>\n");
        dom.push_str("        </DOMLayer>\n");
    }
    dom.push_str("      </layers>\n");
    dom.push_str("    </DOMTimeline>\n");
    dom.push_str("  </timelines>\n");
    dom.push_str("  <library>\n");
    for (index, (bitmap, path)) in doc.bitmaps.iter().zip(bitmap_names.iter()).enumerate() {
        dom.push_str(&format!(
            "    <DOMBitmapItem name=\"{}\" itemID=\"bitmap-{}\" href=\"{}\" bitmapDataHRef=\"{}\" sourceExternalFilepath=\"\" sourcePlatform=\"PC\" frameRight=\"{}\" frameBottom=\"{}\" allowSmoothing=\"true\"/>\n",
            escape_xml(path),
            index + 1,
            escape_xml(path),
            escape_xml(path),
            bitmap_width(bitmap).unwrap_or(0) * 20,
            bitmap_height(bitmap).unwrap_or(0) * 20
        ));
    }
    dom.push_str("  </library>\n");
    dom.push_str("</DOMDocument>\n");

    let mut out = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(Cursor::new(&mut out));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("DOMDocument.xml", options)
            .map_err(|e| format!("写入 DOMDocument.xml 失败: {e}"))?;
        zip.write_all(dom.as_bytes())
            .map_err(|e| format!("写入 DOMDocument.xml 失败: {e}"))?;
        for (bitmap, path) in doc.bitmaps.iter().zip(bitmap_names.iter()) {
            zip.start_file(path, options)
                .map_err(|e| format!("写入 {path} 失败: {e}"))?;
            zip.write_all(&bitmap.bytes)
                .map_err(|e| format!("写入 {path} 失败: {e}"))?;
        }
        zip.finish().map_err(|e| format!("收尾 FLA 失败: {e}"))?;
    }
    Ok(out)
}

fn bitmap_width(bitmap: &XflBitmap) -> Option<u32> {
    image::ImageReader::new(Cursor::new(&bitmap.bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
        .map(|(w, _)| w)
}

fn bitmap_height(bitmap: &XflBitmap) -> Option<u32> {
    image::ImageReader::new(Cursor::new(&bitmap.bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
        .map(|(_, h)| h)
}

fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else {
        None
    }
}

fn sanitize_name(name: &str) -> String {
    name.replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or(name)
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            {
                '_'
            } else {
                ch
            }
        })
        .collect::<String>()
        .trim()
        .to_string()
}

fn format_number(value: f64) -> String {
    if (value - value.round()).abs() < 0.001 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.3}").trim_end_matches('0').to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sdw_app::adobe::XflClip;

    fn png() -> Vec<u8> {
        let mut bytes = Vec::new();
        let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
        image
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn roundtrips_bitmap_layers() {
        let doc = XflDocument {
            width: 320,
            height: 180,
            fps: 24.0,
            layers: vec!["背景".into(), "角色".into()],
            bitmaps: vec![XflBitmap {
                name: "bg.png".into(),
                bytes: png(),
                mime: "image/png".into(),
            }],
            clips: vec![
                XflClip {
                    layer: 0,
                    start_frame: 0,
                    duration_frames: 12,
                    name: "bg".into(),
                    bitmap: Some(0),
                    x: 0.0,
                    y: 0.0,
                },
                XflClip {
                    layer: 1,
                    start_frame: 6,
                    duration_frames: 6,
                    name: "bg".into(),
                    bitmap: Some(0),
                    x: 10.0,
                    y: 20.0,
                },
            ],
            warnings: Vec::new(),
        };
        let bytes = write_xfl(&doc).unwrap();
        let read = read_xfl(&bytes).unwrap();
        assert_eq!(read.width, 320);
        assert_eq!(read.height, 180);
        assert_eq!(read.layers.len(), 2);
        assert_eq!(read.bitmaps.len(), 1);
        assert_eq!(read.clips.len(), 2);
        assert_eq!(read.clips[1].start_frame, 6);
        assert_eq!(read.clips[1].duration_frames, 6);
    }

    #[test]
    fn escapes_layer_names() {
        let doc = XflDocument {
            width: 10,
            height: 10,
            fps: 12.0,
            layers: vec!["A&B <1>".into()],
            bitmaps: vec![XflBitmap {
                name: "a.png".into(),
                bytes: png(),
                mime: "image/png".into(),
            }],
            clips: vec![XflClip {
                layer: 0,
                start_frame: 0,
                duration_frames: 1,
                name: "a".into(),
                bitmap: Some(0),
                x: 0.0,
                y: 0.0,
            }],
            warnings: Vec::new(),
        };
        let bytes = write_xfl(&doc).unwrap();
        let read = read_xfl(&bytes).unwrap();
        assert_eq!(read.layers[0], "A&B <1>");
    }
}
