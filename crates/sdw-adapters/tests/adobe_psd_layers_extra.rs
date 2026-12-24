//! PSD 图层解析补测：图层数量/通道数/签名/压缩校验，空图层跳过、图层组打平、
//! 剪贴蒙版警告、灰度图层解码、越界裁剪与未知通道。

use sdw_adapters::adobe::read_psd;

fn header(width: u32, height: u32, channels: u16, mode: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"8BPS");
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&[0u8; 6]);
    out.extend_from_slice(&channels.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&8u16.to_be_bytes());
    out.extend_from_slice(&mode.to_be_bytes());
    out
}

/// 组装带 layer_info 的 PSD（图层非空时不会读取合并图数据）。
fn assemble(width: u32, height: u32, channels: u16, mode: u16, layer_info: Vec<u8>) -> Vec<u8> {
    let mut layer_mask = Vec::new();
    layer_mask.extend_from_slice(&(layer_info.len() as u32).to_be_bytes());
    layer_mask.extend_from_slice(&layer_info);
    layer_mask.extend_from_slice(&0u32.to_be_bytes()); // 全局蒙版
    layer_mask.extend_from_slice(&0u32.to_be_bytes()); // 附加信息

    let mut out = header(width, height, channels, mode);
    out.extend_from_slice(&0u32.to_be_bytes()); // 颜色模式数据
    out.extend_from_slice(&0u32.to_be_bytes()); // 资源
    out.extend_from_slice(&(layer_mask.len() as u32).to_be_bytes());
    out.extend_from_slice(&layer_mask);
    out
}

#[derive(Clone, Copy)]
struct RecordOptions<'a> {
    sig: &'a [u8; 4],
    blend: &'a [u8; 4],
    opacity: u8,
    clipping: u8,
    flags: u8,
    extra: &'a [u8],
}

const DEFAULT_RECORD: RecordOptions<'static> = RecordOptions {
    sig: b"8BIM",
    blend: b"norm",
    opacity: 255,
    clipping: 0,
    flags: 0,
    extra: &[],
};

fn record(
    rect: (i32, i32, i32, i32),
    channels: &[(i16, u32)],
    options: RecordOptions<'_>,
) -> Vec<u8> {
    let mut r = Vec::new();
    for value in [rect.0, rect.1, rect.2, rect.3] {
        r.extend_from_slice(&value.to_be_bytes());
    }
    r.extend_from_slice(&(channels.len() as u16).to_be_bytes());
    for (id, len) in channels {
        r.extend_from_slice(&id.to_be_bytes());
        r.extend_from_slice(&len.to_be_bytes());
    }
    r.extend_from_slice(options.sig);
    r.extend_from_slice(options.blend);
    r.push(options.opacity);
    r.push(options.clipping);
    r.push(options.flags);
    r.push(0);
    r.extend_from_slice(&(options.extra.len() as u32).to_be_bytes());
    r.extend_from_slice(options.extra);
    r
}

struct Layer {
    rec: Vec<u8>,
    data: Vec<u8>,
}

fn layer_info(layers: &[Layer]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(layers.len() as i16).to_be_bytes());
    for layer in layers {
        out.extend_from_slice(&layer.rec);
    }
    for layer in layers {
        out.extend_from_slice(&layer.data);
    }
    out
}

fn group_extra() -> Vec<u8> {
    let mut extra = Vec::new();
    extra.extend_from_slice(&0u32.to_be_bytes()); // mask
    extra.extend_from_slice(&0u32.to_be_bytes()); // ranges
    let name = b"Group";
    extra.push(name.len() as u8);
    extra.extend_from_slice(name);
    let consumed = 1 + name.len();
    let pad = (4 - (consumed % 4)) % 4;
    extra.extend(std::iter::repeat_n(0u8, pad));
    extra.extend_from_slice(b"8BIM");
    extra.extend_from_slice(b"lsct");
    extra.extend_from_slice(&4u32.to_be_bytes());
    extra.extend_from_slice(&1u32.to_be_bytes()); // kind = 1 => group
    extra
}

fn valid_gray_layer(value: u8) -> Layer {
    // 1x1 灰度图层，channel id=0，raw 压缩，像素值 value。
    let rec = record((0, 0, 1, 1), &[(0, 3)], DEFAULT_RECORD);
    let mut data = Vec::new();
    data.extend_from_slice(&0u16.to_be_bytes()); // raw
    data.push(value);
    Layer { rec, data }
}

#[test]
fn rejects_layer_count_over_max_psd_rs_112() {
    let layer_info = 513i16.to_be_bytes().to_vec();
    let bytes = assemble(1, 1, 3, 3, layer_info);
    let error = read_psd(&bytes).unwrap_err();
    assert!(error.contains("PSD 图层太多（513）"), "{error}");
}

#[test]
fn rejects_channel_count_over_64_psd_rs_134() {
    let mut rec = Vec::new();
    for value in [0i32, 0, 1, 1] {
        rec.extend_from_slice(&value.to_be_bytes());
    }
    rec.extend_from_slice(&65u16.to_be_bytes());
    let layer_info = layer_info(&[Layer {
        rec,
        data: Vec::new(),
    }]);
    let bytes = assemble(1, 1, 3, 3, layer_info);
    let error = read_psd(&bytes).unwrap_err();
    assert!(error.contains("第 1 层的通道数不合法"), "{error}");
}

#[test]
fn rejects_64bit_and_invalid_blend_signature_psd_rs_144() {
    let rec_64 = record(
        (0, 0, 1, 1),
        &[(0, 3)],
        RecordOptions {
            sig: b"8B64",
            ..DEFAULT_RECORD
        },
    );
    let bytes = assemble(
        1,
        1,
        3,
        3,
        layer_info(&[Layer {
            rec: rec_64,
            data: Vec::new(),
        }]),
    );
    let error = read_psd(&bytes).unwrap_err();
    assert!(error.contains("暂不支持 64 位 PSD 图层"), "{error}");

    let rec_bad = record(
        (0, 0, 1, 1),
        &[(0, 3)],
        RecordOptions {
            sig: b"8BAD",
            ..DEFAULT_RECORD
        },
    );
    let bytes = assemble(
        1,
        1,
        3,
        3,
        layer_info(&[Layer {
            rec: rec_bad,
            data: Vec::new(),
        }]),
    );
    let error = read_psd(&bytes).unwrap_err();
    assert!(error.contains("第 1 层的混合模式签名不合法"), "{error}");
}

#[test]
fn rejects_zip_compressed_channel_psd_rs_189() {
    let rec = record((0, 0, 1, 1), &[(0, 2)], DEFAULT_RECORD);
    let data = 2u16.to_be_bytes().to_vec(); // compression = 2 (ZIP)
    let bytes = assemble(1, 1, 3, 3, layer_info(&[Layer { rec, data }]));
    let error = read_psd(&bytes).unwrap_err();
    assert!(error.contains("ZIP 压缩暂不支持"), "{error}");
}

#[test]
fn zero_size_layer_is_skipped_with_warning_psd_rs_196() {
    // 零尺寸图层：通道数据走 0 宽高跳过分支，随后进 skipped_empty。
    let zero_rec = record((0, 0, 0, 0), &[(0, 3)], DEFAULT_RECORD);
    let mut zero_data = Vec::new();
    zero_data.extend_from_slice(&0u16.to_be_bytes()); // compression
    zero_data.push(0); // len=3，压缩字段外再跳过 1 字节
    let bytes = assemble(
        1,
        1,
        1,
        1,
        layer_info(&[
            Layer {
                rec: zero_rec,
                data: zero_data,
            },
            valid_gray_layer(42),
        ]),
    );
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].rgba, vec![42, 42, 42, 255]);
    assert!(
        doc.warnings
            .iter()
            .any(|w| w.contains("跳过 1 个没有像素的图层")),
        "{:?}",
        doc.warnings
    );
}

#[test]
fn grayscale_layer_decoded_with_alpha_default_psd_rs_267() {
    // 灰度色彩模式（mode=1），仅有 channel 0，alpha 走 unwrap_or(255)。
    let bytes = assemble(1, 1, 1, 1, layer_info(&[valid_gray_layer(77)]));
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].rgba, vec![77, 77, 77, 255]);
}

#[test]
fn unknown_channel_id_is_ignored_psd_rs_238() {
    // RGB 图层只有 channel id=3（未知通道），red/green/blue 缺失时填 0。
    let rec = record((0, 0, 1, 1), &[(3, 3)], DEFAULT_RECORD);
    let mut data = Vec::new();
    data.extend_from_slice(&0u16.to_be_bytes());
    data.push(9);
    let bytes = assemble(1, 1, 3, 3, layer_info(&[Layer { rec, data }]));
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].rgba, vec![0, 0, 0, 255]);
}

#[test]
fn group_layer_is_flattened_with_warning_psd_rs_254() {
    let group_extra = group_extra();
    let group = record(
        (0, 0, 0, 0),
        &[(0, 3)],
        RecordOptions {
            extra: &group_extra,
            ..DEFAULT_RECORD
        },
    );
    let mut group_data = Vec::new();
    group_data.extend_from_slice(&0u16.to_be_bytes());
    group_data.push(0);
    let bytes = assemble(
        1,
        1,
        1,
        1,
        layer_info(&[
            Layer {
                rec: group,
                data: group_data,
            },
            valid_gray_layer(5),
        ]),
    );
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].name, "图层 2");
    assert!(
        doc.warnings.iter().any(|w| w.contains("已打平 1 个图层组")),
        "{:?}",
        doc.warnings
    );
}

#[test]
fn clipping_layer_warns_clipped_mask_psd_rs_261() {
    let clipped_rec = record(
        (0, 0, 1, 1),
        &[(0, 3)],
        RecordOptions {
            clipping: 1,
            ..DEFAULT_RECORD
        },
    );
    let mut data = Vec::new();
    data.extend_from_slice(&0u16.to_be_bytes());
    data.push(11);
    let bytes = assemble(
        1,
        1,
        1,
        1,
        layer_info(&[
            Layer {
                rec: clipped_rec,
                data,
            },
            valid_gray_layer(6),
        ]),
    );
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers.len(), 2);
    assert!(
        doc.warnings
            .iter()
            .any(|w| w.contains("1 个剪贴蒙版图层按普通图层导入")),
        "{:?}",
        doc.warnings
    );
}

#[test]
fn layer_beyond_canvas_is_cropped_psd_rs_295() {
    // 文档 1x1，图层 2x2：只保留画布内左上角一个像素。
    let rec = record((0, 0, 2, 2), &[(0, 6)], DEFAULT_RECORD);
    let mut data = Vec::new();
    data.extend_from_slice(&0u16.to_be_bytes());
    data.extend_from_slice(&[1, 2, 3, 4]);
    let bytes = assemble(1, 1, 1, 1, layer_info(&[Layer { rec, data }]));
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers.len(), 1);
    let layer = &doc.layers[0];
    assert_eq!((layer.width, layer.height), (1, 1));
    assert_eq!(layer.rgba, vec![1, 1, 1, 255]);
}

#[test]
fn layer_fully_outside_canvas_is_skipped_psd_rs_290() {
    // 文档 1x1，图层 left=5 -> 完全在画布外，进 skipped_empty。
    let outside_rec = record((0, 5, 1, 6), &[(0, 3)], DEFAULT_RECORD);
    let mut outside_data = Vec::new();
    outside_data.extend_from_slice(&0u16.to_be_bytes());
    outside_data.push(1);
    let bytes = assemble(
        1,
        1,
        1,
        1,
        layer_info(&[
            Layer {
                rec: outside_rec,
                data: outside_data,
            },
            valid_gray_layer(7),
        ]),
    );
    let doc = read_psd(&bytes).unwrap();
    assert_eq!(doc.layers.len(), 1);
    assert_eq!(doc.layers[0].rgba, vec![7, 7, 7, 255]);
    assert!(
        doc.warnings
            .iter()
            .any(|w| w.contains("跳过 1 个没有像素的图层")),
        "{:?}",
        doc.warnings
    );
}

#[test]
fn no_layers_and_no_merged_pixels_is_error_psd_rs_78() {
    // 空图层 + 没有合并图剩余数据 -> 没有可读取像素图层。
    let layer_info = 0i16.to_be_bytes().to_vec();
    let bytes = assemble(1, 1, 3, 3, layer_info);
    let error = read_psd(&bytes).unwrap_err();
    assert!(error.contains("PSD 里没有可读取的像素图层"), "{error}");
}
