//! PSD 适配器补测：错误分支、合并图（灰度）、RLE 异常、图层名校验。

use sdw_adapters::adobe::{read_psd, write_psd};
use sdw_app::adobe::{PsdDocument, PsdLayer};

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

fn header(width: u32, height: u32, channels: u16, depth: u16, mode: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"8BPS");
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&[0u8; 6]);
    out.extend_from_slice(&channels.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&depth.to_be_bytes());
    out.extend_from_slice(&mode.to_be_bytes());
    out
}

/// 无图层记录、只有合并图的 PSD（灰度或 RGB），compression=0（raw）。
fn merged_doc(width: u32, height: u32, channels: u16, mode: u16, planes: &[Vec<u8>]) -> Vec<u8> {
    let mut out = header(width, height, channels, 8, mode);
    out.extend_from_slice(&0u32.to_be_bytes()); // color mode data
    out.extend_from_slice(&0u32.to_be_bytes()); // resources
    out.extend_from_slice(&0u32.to_be_bytes()); // layer & mask
    out.extend_from_slice(&0u16.to_be_bytes()); // compression = raw
    for plane in planes {
        out.extend_from_slice(plane);
    }
    out
}

/// 一层 1x1 RGB 的 RLE PSD，packed 为单行的 RLE 字节。
fn rle_single_pixel_doc(packed: &[u8]) -> Vec<u8> {
    let mut layer_info = Vec::new();
    layer_info.extend_from_slice(&1i16.to_be_bytes()); // layer count
                                                       // rect top,left,bottom,right
    for value in [0i32, 0, 1, 1] {
        layer_info.extend_from_slice(&value.to_be_bytes());
    }
    layer_info.extend_from_slice(&1u16.to_be_bytes()); // channel count
    let channel_len = 2 + 2 + packed.len();
    layer_info.extend_from_slice(&0i16.to_be_bytes()); // channel id = 0
    layer_info.extend_from_slice(&(channel_len as u32).to_be_bytes());
    layer_info.extend_from_slice(b"8BIM");
    layer_info.extend_from_slice(b"norm");
    layer_info.push(255); // opacity
    layer_info.push(0); // clipping
    layer_info.push(0); // flags
    layer_info.push(0); // filler
    layer_info.extend_from_slice(&0u32.to_be_bytes()); // extra len = 0
                                                       // channel data: RLE compression + 1 row count + packed row
    layer_info.extend_from_slice(&1u16.to_be_bytes());
    layer_info.extend_from_slice(&(packed.len() as u16).to_be_bytes());
    layer_info.extend_from_slice(packed);

    let mut layer_mask = Vec::new();
    layer_mask.extend_from_slice(&(layer_info.len() as u32).to_be_bytes());
    layer_mask.extend_from_slice(&layer_info);

    let mut out = header(1, 1, 3, 8, 3);
    out.extend_from_slice(&0u32.to_be_bytes()); // color mode data
    out.extend_from_slice(&0u32.to_be_bytes()); // resources
    out.extend_from_slice(&(layer_mask.len() as u32).to_be_bytes());
    out.extend_from_slice(&layer_mask);
    // 合并图部分给一个最小的 raw 数据，因为图层非空不会被读。
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&[0u8; 3]);
    out
}

#[test]
fn read_psd_rejects_invalid_dimensions_psd_rs_33() {
    let mut bytes = header(0, 4, 3, 8, 3);
    bytes.extend_from_slice(&0u32.to_be_bytes());
    let error = read_psd(&bytes).unwrap_err();
    assert!(error.contains("尺寸不合法"), "{error}");
}

#[test]
fn read_psd_rejects_unsupported_depth_and_mode_and_channels() {
    let mut deep = header(4, 4, 3, 16, 3);
    deep.extend_from_slice(&[0u8; 8]);
    assert!(read_psd(&deep).unwrap_err().contains("位深"));

    let mut cmyk = header(4, 4, 3, 8, 4);
    cmyk.extend_from_slice(&[0u8; 8]);
    assert!(read_psd(&cmyk).unwrap_err().contains("色彩模式"));

    let mut no_channels = header(4, 4, 0, 8, 3);
    no_channels.extend_from_slice(&[0u8; 8]);
    assert!(read_psd(&no_channels).unwrap_err().contains("通道数"));
}

#[test]
fn read_psd_cursor_take_truncation_psd_rs_836() {
    // 只有 8BPS + version，随后 skip(6) 会先触发截断。
    let error = read_psd(b"8BPS\x00\x01").unwrap_err();
    assert!(error.contains("PSD 数据截断"), "{error}");
    assert!(error.contains("剩余 0"), "{error}");
}

#[test]
fn read_psd_merged_grayscale_without_alpha_psd_rs_440() {
    // 1 通道灰度、合并图 raw：planes.get(1) 为空，alpha 走 unwrap_or(255)。
    let bytes = merged_doc(2, 1, 1, 1, &[vec![10, 200]]);
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers.len(), 1);
    let bg = &doc.layers[0];
    assert_eq!(bg.name, "背景");
    assert_eq!(bg.width, 2);
    assert_eq!(bg.height, 1);
    assert_eq!(bg.rgba, vec![10, 10, 10, 255, 200, 200, 200, 255]);
}

#[test]
fn read_psd_merged_grayscale_with_alpha_channel_psd_rs_441() {
    // 2 通道灰度：planes[0] 是灰度，planes[1] 是 alpha（覆盖 alpha.get(i) 分支）。
    let bytes = merged_doc(2, 1, 2, 1, &[vec![10, 200], vec![0, 128]]);
    let doc = read_psd(&bytes).unwrap();
    let bg = &doc.layers[0];
    assert_eq!(bg.rgba, vec![10, 10, 10, 0, 200, 200, 200, 128]);
}

#[test]
fn read_psd_rle_early_end_psd_rs_786() {
    // 行长度为 0，decode_packbits 立刻发现数据提前结束。
    let bytes = rle_single_pixel_doc(&[]);
    let error = read_psd(&bytes).unwrap_err();
    assert!(error.contains("RLE 解码失败"), "{error}");
    assert!(error.contains("RLE 数据提前结束"), "{error}");
}

#[test]
fn read_psd_rle_literal_overflow_psd_rs_778() {
    // 控制字节 0x01：字面量 2 字节，但实际只有 1 字节数据。
    let bytes = rle_single_pixel_doc(&[0x01]);
    let error = read_psd(&bytes).unwrap_err();
    assert!(error.contains("RLE 字面量越界"), "{error}");
}

#[test]
fn read_psd_rle_repeat_overflow_psd_rs_801() {
    // 控制字节 0xFF（-1）：重复需要再读 1 个值字节，但数据已结束。
    let bytes = rle_single_pixel_doc(&[0xFF]);
    let error = read_psd(&bytes).unwrap_err();
    assert!(error.contains("RLE 重复字越界"), "{error}");
}

#[test]
fn write_psd_rejects_invalid_size_psd_rs_589() {
    let doc = PsdDocument {
        width: 0,
        height: 4,
        layers: vec![layer("a", 1, 1, [0, 0, 0, 255])],
        warnings: Vec::new(),
    };
    let error = write_psd(&doc).unwrap_err();
    assert!(error.contains("尺寸不合法"), "{error}");
}

#[test]
fn write_psd_rejects_too_many_layers_psd_rs_592() {
    let doc = PsdDocument {
        width: 1,
        height: 1,
        layers: (0..513)
            .map(|i| layer(&format!("l{i}"), 1, 1, [0, 0, 0, 255]))
            .collect(),
        warnings: Vec::new(),
    };
    let error = write_psd(&doc).unwrap_err();
    assert!(error.contains("图层不能超过 512"), "{error}");
}

#[test]
fn write_psd_rejects_zero_layer_size_psd_rs_598() {
    let doc = PsdDocument {
        width: 4,
        height: 4,
        layers: vec![PsdLayer {
            width: 0,
            height: 2,
            rgba: Vec::new(),
            ..layer("bad", 1, 1, [0, 0, 0, 255])
        }],
        warnings: Vec::new(),
    };
    let error = write_psd(&doc).unwrap_err();
    assert!(error.contains("第 1 层尺寸为 0"), "{error}");
}

#[test]
fn write_psd_rejects_rgba_length_mismatch_psd_rs_602() {
    let doc = PsdDocument {
        width: 4,
        height: 4,
        layers: vec![PsdLayer {
            rgba: vec![0u8; 3],
            ..layer("bad", 2, 2, [0, 0, 0, 255])
        }],
        warnings: Vec::new(),
    };
    let error = write_psd(&doc).unwrap_err();
    assert!(error.contains("像素长度不对"), "{error}");
    assert!(error.contains("3 != 16"), "{error}");
}

#[test]
fn write_psd_unknown_blend_normalizes_to_norm_psd_rs_582() {
    let mut custom = layer("x", 2, 2, [9, 8, 7, 255]);
    custom.blend = "weird".into();
    let doc = PsdDocument {
        width: 2,
        height: 2,
        layers: vec![custom],
        warnings: Vec::new(),
    };
    let bytes = write_psd(&doc).unwrap();
    let read = read_psd(&bytes).unwrap();
    assert_eq!(read.layers[0].blend, "norm");

    let mut pass = layer("p", 2, 2, [9, 8, 7, 255]);
    pass.blend = "pass".into();
    let doc2 = PsdDocument {
        width: 2,
        height: 2,
        layers: vec![pass],
        warnings: Vec::new(),
    };
    let bytes2 = write_psd(&doc2).unwrap();
    let read2 = read_psd(&bytes2).unwrap();
    assert_eq!(read2.layers[0].blend, "norm");
}

#[test]
fn write_psd_truncates_multibyte_name_on_char_boundary_psd_rs_665() {
    // 100 个汉字 = 300 字节；按 255 截断会落在字符中间，需要回退到 252。
    let name = "汉".repeat(100);
    let doc = PsdDocument {
        width: 2,
        height: 2,
        layers: vec![layer(&name, 2, 2, [1, 2, 3, 255])],
        warnings: Vec::new(),
    };
    let bytes = write_psd(&doc).unwrap();
    let read = read_psd(&bytes).unwrap();
    // Unicode 的 luni 块保存完整名称。
    assert_eq!(read.layers[0].name, name);
}
