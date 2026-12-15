//! Adobe 工程格式适配器：PSD / XFL(FLA) / prproj。
//!
//! 应用层通过 `sdw_app::ports::AdobeCodec` 调用，这里只做纯字节 ↔ 文档转换。

mod prproj;
mod psd;
mod xfl;
mod xml;

pub use prproj::read_prproj;
pub use psd::flatten as flatten_psd;
pub use psd::read_psd;
pub use psd::write_psd;
pub use xfl::read_xfl;
pub use xfl::write_xfl;

/// zip 解包后的总字节上限（FLA）。
pub(crate) const MAX_ARCHIVE_BYTES: usize = 256 * 1024 * 1024;
/// prproj 解压后的 XML 上限。
pub(crate) const MAX_XML_BYTES: usize = 256 * 1024 * 1024;

use sdw_app::adobe::{PrProject, PsdDocument, XflDocument};
use sdw_app::ports::AdobeCodec;

/// 本地实现：全部走纯 Rust，不依赖 Photoshop/Premiere/Animate。
#[derive(Default)]
pub struct NativeAdobeCodec;

impl NativeAdobeCodec {
    pub fn new() -> Self {
        Self
    }
}

impl AdobeCodec for NativeAdobeCodec {
    fn read_psd(&self, bytes: &[u8]) -> Result<PsdDocument, String> {
        read_psd(bytes)
    }

    fn write_psd(&self, doc: &PsdDocument) -> Result<Vec<u8>, String> {
        write_psd(doc)
    }

    fn read_xfl(&self, bytes: &[u8]) -> Result<XflDocument, String> {
        read_xfl(bytes)
    }

    fn write_xfl(&self, doc: &XflDocument) -> Result<Vec<u8>, String> {
        write_xfl(doc)
    }

    fn read_prproj(&self, bytes: &[u8]) -> Result<PrProject, String> {
        read_prproj(bytes)
    }
}
