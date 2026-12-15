//! NativeAdobeCodec 补测：通过 AdobeCodec 端口调用 XFL 编解码。

use sdw_adapters::adobe::NativeAdobeCodec;
use sdw_app::adobe::{XflBitmap, XflClip, XflDocument};
use sdw_app::ports::AdobeCodec;

#[test]
fn native_codec_read_xfl_through_port_adobe_mod_rs_45() {
    let codec = NativeAdobeCodec::new();
    let doc = XflDocument {
        width: 200,
        height: 100,
        fps: 12.0,
        layers: vec!["L1".into()],
        bitmaps: vec![XflBitmap {
            name: "a.png".into(),
            bytes: b"fake-png".to_vec(),
            mime: "image/png".into(),
        }],
        clips: vec![XflClip {
            layer: 0,
            start_frame: 0,
            duration_frames: 2,
            name: "bg".into(),
            bitmap: Some(0),
            x: 0.0,
            y: 0.0,
        }],
        warnings: Vec::new(),
    };
    let bytes = codec.write_xfl(&doc).unwrap();
    let read = codec.read_xfl(&bytes).unwrap();
    assert_eq!((read.width, read.height), (200, 100));
    assert_eq!(read.layers, vec!["L1".to_string()]);
    assert_eq!(read.bitmaps.len(), 1);
    assert_eq!(read.clips.len(), 1);
}
