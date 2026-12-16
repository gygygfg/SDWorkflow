//! PSD 补测：write_psd 中 layer_info 奇数长度补零分支（psd.rs:696）、
//! parse_layers 图层数上限守卫（psd.rs:75 附近），以及无法通过公开 API
//! 触达的防御性分支的 ignore 记录。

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

/// width=4 / height=1：RGB 三通道逐像素不同（packbits 每通道 5 字节，奇），
/// alpha 全 255（packbits 2 字节，偶）。加上每个通道 2 字节压缩标记后，
/// 整个 layer_info 长度为奇数，触发 write_psd 的 `layer_info.push(0)`。
fn odd_layer_info_doc() -> PsdDocument {
    let rgba: Vec<u8> = [0u8, 1, 2, 3]
        .iter()
        .flat_map(|value| [*value, *value, *value, 255])
        .collect();
    PsdDocument {
        width: 4,
        height: 1,
        layers: vec![PsdLayer {
            name: "odd".into(),
            visible: true,
            opacity: 255,
            blend: "norm".into(),
            left: 0,
            top: 0,
            width: 4,
            height: 1,
            rgba,
        }],
        warnings: Vec::new(),
    }
}

#[test]
fn write_psd_odd_layer_info_padding_psd_rs_696() {
    let doc = odd_layer_info_doc();
    let bytes = write_psd(&doc).unwrap();
    assert_eq!(&bytes[..4], b"8BPS");

    let read = read_psd(&bytes).unwrap();
    assert_eq!(read.width, 4);
    assert_eq!(read.height, 1);
    assert_eq!(read.layers.len(), 1);
    assert_eq!(read.layers[0].name, "odd");
    assert_eq!(read.layers[0].width, 4);
    assert_eq!(read.layers[0].height, 1);
    assert_eq!(read.layers[0].rgba, doc.layers[0].rgba);
}

#[test]
fn read_psd_rejects_more_than_max_layers_guard_psd_rs_75() {
    // layer_info 只有 2 字节图层计数 513，parse_layers 在读取任何记录前直接拒绝。
    let mut bytes = header(1, 1, 1, 8, 1);
    bytes.extend_from_slice(&0u32.to_be_bytes()); // 颜色模式数据
    bytes.extend_from_slice(&0u32.to_be_bytes()); // 资源
    let mut layer_mask = Vec::new();
    layer_mask.extend_from_slice(&2u32.to_be_bytes()); // layer_info_len = 2
    layer_mask.extend_from_slice(&513i16.to_be_bytes()); // 图层数
    bytes.extend_from_slice(&(layer_mask.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&layer_mask);

    let error = read_psd(&bytes).unwrap_err();
    assert!(error.contains("图层太多"), "{error}");
    assert!(error.contains("513"), "{error}");
}

#[test]
#[ignore = "unreachable via public read_psd: parse_layers rejects layer_count > MAX_LAYERS before truncation"]
fn read_psd_truncates_over_limit_psd_rs_83_87() {
    // 要执行 psd.rs:83/87 需要 parse_layers 返回 >512 层，但 parse_layers 开头
    // 已用 `layer_count > MAX_LAYERS` 拒绝，公开 API 无法构造该输入。
    let mut bytes = header(1, 1, 1, 8, 1);
    bytes.extend_from_slice(&0u32.to_be_bytes());
    bytes.extend_from_slice(&0u32.to_be_bytes());
    let mut layer_mask = Vec::new();
    layer_mask.extend_from_slice(&2u32.to_be_bytes());
    layer_mask.extend_from_slice(&513i16.to_be_bytes());
    bytes.extend_from_slice(&(layer_mask.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&layer_mask);
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers.len(), 512);
    assert!(doc.warnings.iter().any(|w| w.contains("图层过多")));
}

#[test]
#[ignore = "unreachable: luni block is 4 + 2*N bytes, always even, so luni.len() % 2 == 1 is never true"]
fn write_psd_odd_luni_padding_psd_rs_684() {
    // luni = 4 字节长度 + 每个 UTF-16 码元 2 字节，长度恒为偶数，
    // psd.rs:684 的 `if luni.len() % 2 == 1 { extra.push(0); }` 不可达。
    let doc = odd_layer_info_doc();
    let bytes = write_psd(&doc).unwrap();
    assert!(!bytes.is_empty());
}
