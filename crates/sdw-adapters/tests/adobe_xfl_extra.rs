//! XFL / FLA 适配器补测：写入校验、库位图查找、MIME 嗅探、XML 文本/转义。

use std::io::{Cursor, Write};

use sdw_adapters::adobe::{read_xfl, write_xfl};
use sdw_app::adobe::{XflBitmap, XflClip, XflDocument};

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(Cursor::new(&mut out));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }
    out
}

fn doc_with_dom(dom: &str) -> Vec<u8> {
    zip_of(&[("DOMDocument.xml", dom.as_bytes())])
}

fn base_doc() -> XflDocument {
    XflDocument {
        width: 320,
        height: 180,
        fps: 24.0,
        layers: vec!["L1".into()],
        bitmaps: vec![XflBitmap {
            name: "a.png".into(),
            bytes: b"fakepng".to_vec(),
            mime: "image/png".into(),
        }],
        clips: vec![XflClip {
            layer: 0,
            start_frame: 0,
            duration_frames: 4,
            name: "bg".into(),
            bitmap: Some(0),
            x: 0.0,
            y: 0.0,
        }],
        warnings: Vec::new(),
    }
}

#[test]
fn write_xfl_rejects_invalid_stage_size_xfl_rs_230() {
    let mut doc = base_doc();
    doc.width = 0;
    let error = write_xfl(&doc).unwrap_err();
    assert!(error.contains("舞台尺寸不合法"), "{error}");
}

#[test]
fn write_xfl_rejects_invalid_fps_xfl_rs_233() {
    let mut doc = base_doc();
    doc.fps = 0.0;
    let error = write_xfl(&doc).unwrap_err();
    assert!(error.contains("帧率不合法"), "{error}");

    let mut doc2 = base_doc();
    doc2.fps = 121.0;
    assert!(write_xfl(&doc2).unwrap_err().contains("帧率不合法"));
}

#[test]
fn write_xfl_rejects_missing_bitmaps_and_layers_xfl_rs_236() {
    let mut no_bitmaps = base_doc();
    no_bitmaps.bitmaps.clear();
    no_bitmaps.clips.clear();
    let error = write_xfl(&no_bitmaps).unwrap_err();
    assert!(error.contains("没有可写入的位图资源"), "{error}");

    let mut no_layers = base_doc();
    no_layers.layers.clear();
    let error = write_xfl(&no_layers).unwrap_err();
    assert!(error.contains("没有图层"), "{error}");
}

#[test]
fn write_xfl_rejects_empty_bitmap_xfl_rs_243() {
    let mut doc = base_doc();
    doc.bitmaps[0].bytes.clear();
    let error = write_xfl(&doc).unwrap_err();
    assert!(error.contains("第 1 个位图为空"), "{error}");
}

#[test]
fn write_xfl_formats_fractional_fps_and_coords_xfl_rs_438() {
    let mut doc = base_doc();
    doc.fps = 23.976;
    doc.clips[0].x = 10.5;
    doc.clips[0].y = -2.25;
    let bytes = write_xfl(&doc).unwrap();
    let read = read_xfl(&bytes).unwrap();
    assert!((read.fps - 23.976).abs() < 1e-6, "{}", read.fps);
    assert_eq!(read.clips.len(), 1);
    assert!((read.clips[0].x - 10.5).abs() < 1e-6, "{}", read.clips[0].x);
    assert!(
        (read.clips[0].y - -2.25).abs() < 1e-6,
        "{}",
        read.clips[0].y
    );
}

#[test]
fn write_xfl_escapes_quotes_and_apostrophes_xml_rs_135() {
    let mut doc = base_doc();
    doc.layers = vec!["A\"B'C & <tag>".into()];
    let bytes = write_xfl(&doc).unwrap();
    let read = read_xfl(&bytes).unwrap();
    assert_eq!(read.layers[0], "A\"B'C & <tag>");
}

#[test]
fn read_xfl_missing_dom_document_xml_is_error() {
    let bytes = zip_of(&[("LIBRARY/media/a.png", b"x")]);
    let error = read_xfl(&bytes).unwrap_err();
    assert!(error.contains("DOMDocument.xml"), "{error}");
}

#[test]
fn read_xfl_no_root_node_xml_rs_93() {
    // 只有 XML 注释，没有任何元素 -> parse_xml 返回「XML 没有根节点」。
    let bytes = doc_with_dom("<?xml version=\"1.0\"?>\n<!-- only comment -->\n");
    let error = read_xfl(&bytes).unwrap_err();
    assert!(error.contains("XML 没有根节点"), "{error}");
}

#[test]
fn read_xfl_missing_library_node_warns_xfl_rs_94() {
    let dom = "<DOMDocument width=\"100\" height=\"80\" frameRate=\"24\"></DOMDocument>";
    let doc = read_xfl(&doc_with_dom(dom)).unwrap();
    assert_eq!(doc.width, 100);
    assert_eq!(doc.height, 80);
    assert!(
        doc.warnings
            .iter()
            .any(|w| w.contains("没有库（library）节点")),
        "{:?}",
        doc.warnings
    );
}

#[test]
fn read_xfl_external_bitmap_reference_warns_xfl_rs_90() {
    let dom = r#"<DOMDocument width="100" height="80" frameRate="24">
      <library>
        <DOMBitmapItem name="missing.png" href="missing.png"/>
      </library>
    </DOMDocument>"#;
    let doc = read_xfl(&doc_with_dom(dom)).unwrap();
    assert!(doc.bitmaps.is_empty());
    assert!(
        doc.warnings
            .iter()
            .any(|w| w.contains("missing.png") && w.contains("引用了外部文件")),
        "{:?}",
        doc.warnings
    );
}

#[test]
fn read_xfl_library_prefixed_lookup_and_sniff_image_rs_407() {
    // a.jpg 用 href="media/a.jpg" 命中 LIBRARY/ 前缀；b.gif 直接命中完整路径；
    // c.bin 无法识别格式时 sniff_image 返回 None -> 默认 image/png。
    let dom = r#"<DOMDocument width="100" height="80" frameRate="24">
      <library>
        <DOMBitmapItem name="a.jpg" href="media/a.jpg"/>
        <DOMBitmapItem name="b.gif" href="LIBRARY/media/b.gif"/>
        <DOMBitmapItem name="c.bin" href="media/c.bin"/>
      </library>
    </DOMDocument>"#;
    let bytes = zip_of(&[
        ("DOMDocument.xml", dom.as_bytes()),
        ("LIBRARY/media/a.jpg", &[0xFF, 0xD8, 0xFF, 0xE0]),
        ("LIBRARY/media/b.gif", b"GIF89a"),
        ("LIBRARY/media/c.bin", b"rawbytes"),
    ]);
    let doc = read_xfl(&bytes).unwrap();
    assert_eq!(doc.bitmaps.len(), 3);
    assert_eq!(doc.bitmaps[0].mime, "image/jpeg");
    assert_eq!(doc.bitmaps[1].mime, "image/gif");
    assert_eq!(doc.bitmaps[2].mime, "image/png");
    assert_eq!(doc.bitmaps[0].bytes, vec![0xFF, 0xD8, 0xFF, 0xE0]);
}

#[test]
fn read_xfl_unimported_shapes_symbols_and_empty_timeline_warns_xfl_rs_180() {
    let dom = r#"<DOMDocument width="100" height="80" frameRate="24">
      <library></library>
      <timelines>
        <DOMTimeline name="Scene 1">
          <layers>
            <DOMLayer name="L1">
              <frames>
                <DOMFrame index="0" duration="2">
                  <elements>
                    <DOMShape/>
                    <DOMGroup/>
                    <DOMSymbolInstance/>
                    <DOMSymbolInstance/>
                  </elements>
                </DOMFrame>
              </frames>
            </DOMLayer>
          </layers>
        </DOMTimeline>
      </timelines>
    </DOMDocument>"#;
    let doc = read_xfl(&doc_with_dom(dom)).unwrap();
    assert!(doc.clips.is_empty());
    assert!(
        doc.warnings
            .iter()
            .any(|w| w.contains("2 个矢量图形未导入")),
        "{:?}",
        doc.warnings
    );
    assert!(
        doc.warnings
            .iter()
            .any(|w| w.contains("2 个元件实例未解析")),
        "{:?}",
        doc.warnings
    );
    assert!(
        doc.warnings
            .iter()
            .any(|w| w.contains("时间轴上没有可用的位图帧")),
        "{:?}",
        doc.warnings
    );
}

#[test]
fn read_xfl_parses_text_and_cdata_nodes_xml_rs_80() {
    // 文本/CData 节点在解析时要被拼进 XNode.text，同时不能破坏属性与图层读取。
    let dom = r#"<DOMDocument width="120" height="90" frameRate="30">
      <meta>plain text<![CDATA[ and cdata ]]></meta>
      <library></library>
      <timelines>
        <DOMTimeline name="Scene 1">
          <layers>
            <DOMLayer name="图层A">
              <frames>
                <DOMFrame index="0" duration="1" keyMode="9728">
                  <elements></elements>
                </DOMFrame>
              </frames>
            </DOMLayer>
          </layers>
        </DOMTimeline>
      </timelines>
    </DOMDocument>"#;
    let doc = read_xfl(&doc_with_dom(dom)).unwrap();
    assert_eq!(doc.width, 120);
    assert_eq!(doc.height, 90);
    assert!((doc.fps - 30.0).abs() < 1e-6);
    assert_eq!(doc.layers, vec!["图层A".to_string()]);
}
