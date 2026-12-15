//! PSD 适配器更多补测：版本拒绝、空图层段返回空、合并图 RGB 通道缺失、
//! parse_extra 奇数长度块跳过、多字节名截断字符边界回退。

use sdw_adapters::adobe::{read_psd, write_psd};
use sdw_app::adobe::{PsdDocument, PsdLayer};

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

/// 带自定义 layer_mask 段与合并图 raw planes 的 PSD。
fn psd_with_mask(
    width: u32,
    height: u32,
    channels: u16,
    mode: u16,
    layer_mask: &[u8],
    planes: &[Vec<u8>],
) -> Vec<u8> {
    let mut out = header(width, height, channels, 8, mode);
    out.extend_from_slice(&0u32.to_be_bytes()); // 颜色模式数据
    out.extend_from_slice(&0u32.to_be_bytes()); // 资源
    out.extend_from_slice(&(layer_mask.len() as u32).to_be_bytes());
    out.extend_from_slice(layer_mask);
    out.extend_from_slice(&0u16.to_be_bytes()); // 合并图 raw
    for plane in planes {
        out.extend_from_slice(plane);
    }
    out
}

#[test]
fn read_psd_rejects_unsupported_version_psd_rs_21() {
    let mut bytes = header(4, 4, 3, 8, 3);
    bytes[4..6].copy_from_slice(&2u16.to_be_bytes()); // version = 2 (.psb)
    let error = read_psd(&bytes).unwrap_err();
    assert!(error.contains("不支持 PSD 版本 2"), "{error}");
}

#[test]
fn parse_layers_returns_empty_when_layer_info_len_zero_psd_rs_105() {
    // layer_mask 段恰好 4 字节，layer_info_len = 0 -> parse_layers 返回空。
    let layer_mask = 0u32.to_be_bytes();
    let bytes = psd_with_mask(1, 1, 3, 3, &layer_mask, &[vec![1], vec![2], vec![3]]);
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].rgba, vec![1, 2, 3, 255]);
}

#[test]
fn parse_layers_returns_empty_when_section_too_short_psd_rs_105() {
    // layer_mask_len = 0 -> section 长度为 0，parse_layers 直接返回空。
    let bytes = psd_with_mask(1, 1, 3, 3, &[], &[vec![7], vec![8], vec![9]]);
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].rgba, vec![7, 8, 9, 255]);
}

#[test]
fn read_merged_rgb_uses_missing_channel_defaults_psd_rs_448() {
    // RGB 合并图仅给 2 个通道：blue 缺失填 0，alpha 缺失填 255。
    let bytes = psd_with_mask(1, 1, 2, 3, &[], &[vec![11], vec![22]]);
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers[0].rgba, vec![11, 22, 0, 255]);
}

#[test]
fn parse_extra_skips_padding_after_odd_block_psd_rs_384() {
    // extra: mask 0, ranges 0, Pascal 名 "Hello"（6 字节 + 2 填充），
    // 再带一个长度为 1 的未知附加块（奇数长度触发 skip(1) 填充）。
    let mut extra = Vec::new();
    extra.extend_from_slice(&0u32.to_be_bytes()); // mask
    extra.extend_from_slice(&0u32.to_be_bytes()); // ranges
    let name = b"Hello";
    extra.push(name.len() as u8);
    extra.extend_from_slice(name);
    extra.extend_from_slice(&[0u8; 2]); // Pascal 名填充到 4 字节边界
    extra.extend_from_slice(b"8BIM");
    extra.extend_from_slice(b"abcd");
    extra.extend_from_slice(&1u32.to_be_bytes());
    extra.push(0x5A); // data 1 字节
    extra.push(0x00); // 奇数长度后的填充字节

    let mut layer_info = Vec::new();
    layer_info.extend_from_slice(&1i16.to_be_bytes());
    for value in [0i32, 0, 1, 1] {
        layer_info.extend_from_slice(&value.to_be_bytes());
    }
    layer_info.extend_from_slice(&1u16.to_be_bytes());
    layer_info.extend_from_slice(&0i16.to_be_bytes()); // channel 0
    layer_info.extend_from_slice(&3u32.to_be_bytes()); // len = 2 + 1
    layer_info.extend_from_slice(b"8BIM");
    layer_info.extend_from_slice(b"norm");
    layer_info.push(255);
    layer_info.push(0);
    layer_info.push(0);
    layer_info.push(0);
    layer_info.extend_from_slice(&(extra.len() as u32).to_be_bytes());
    layer_info.extend_from_slice(&extra);
    // 图层像素数据（灰度 raw 1x1 = 99）
    layer_info.extend_from_slice(&0u16.to_be_bytes());
    layer_info.push(99);

    let mut layer_mask = Vec::new();
    layer_mask.extend_from_slice(&(layer_info.len() as u32).to_be_bytes());
    layer_mask.extend_from_slice(&layer_info);

    let bytes = psd_with_mask(1, 1, 1, 1, &layer_mask, &[vec![0]]);
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].name, "Hello");
    assert_eq!(doc.layers[0].rgba, vec![99, 99, 99, 255]);
}

#[test]
fn write_psd_multibyte_name_backtracks_to_char_boundary_psd_rs_665() {
    // 70 个 4 字节 emoji = 280 字节；255 不是字符边界，需要回退到 252。
    let name = "😀".repeat(70);
    assert_eq!(name.len(), 280);
    let doc = PsdDocument {
        width: 2,
        height: 2,
        layers: vec![layer(&name, 2, 2, [1, 2, 3, 255])],
        warnings: Vec::new(),
    };
    let bytes = write_psd(&doc).unwrap();
    let read = read_psd(&bytes).unwrap();
    // Unicode luni 块保留完整名称。
    assert_eq!(read.layers[0].name, name);
}
