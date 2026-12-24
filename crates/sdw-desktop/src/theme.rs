//! SDWorkflow V1 配色 + 紫色副强调色。
//!
//! 与 `ui/src/app/styles.css` 的最终 V1 色板保持一致：
//! 深色底、圆角矩形、平涂（组件不叠渐变）、紫色作为副强调与层次阴影。

use rune::Color;
use rune::tok::{TextStyle, type_};

fn c(r: u8, g: u8, b: u8) -> Color {
    Color::srgb_u8(r, g, b)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color,
    pub panel: Color,
    pub panel2: Color,
    pub card: Color,
    pub card2: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub accent_alt: Color,
    pub accent_alt_strong: Color,
    pub ok: Color,
    pub warn: Color,
    pub danger: Color,
    pub hover: Color,
    pub press: Color,
    pub input: Color,
    pub button: Color,
    pub button_hover: Color,
    pub button_ghost: Color,
    pub button_primary: Color,
    pub button_primary_hover: Color,
    pub button_primary_border: Color,
    pub button_primary_text: Color,
    pub button_danger: Color,
    pub button_danger_hover: Color,
    pub button_danger_border: Color,
    pub button_shadow: Color,
    pub shadow: Color,
    pub shadow_alt: Color,
}

pub fn palette() -> Palette {
    Palette {
        bg: c(0x12, 0x14, 0x1a),
        panel: c(0x19, 0x1c, 0x24),
        panel2: c(0x1f, 0x23, 0x2d),
        card: c(0x15, 0x18, 0x21),
        card2: c(0x17, 0x1b, 0x24),
        border: c(0x2a, 0x2f, 0x3a),
        text: c(0xd7, 0xdb, 0xe3),
        muted: c(0x82, 0x8a, 0x99),
        accent: c(0x7a, 0xa2, 0xf7),
        accent_alt: c(0x9d, 0x7c, 0xd8),
        accent_alt_strong: c(0xbb, 0x9a, 0xf7),
        ok: c(0x7b, 0xd8, 0x8f),
        warn: c(0xe0, 0xaf, 0x68),
        danger: c(0xf7, 0x76, 0x8e),
        hover: c(0x23, 0x2a, 0x38),
        press: c(0x1b, 0x20, 0x2c),
        input: c(0x11, 0x14, 0x1c),
        button: c(0x1b, 0x20, 0x2a),
        button_hover: c(0x1f, 0x23, 0x2d),
        button_ghost: c(0x15, 0x19, 0x22),
        button_primary: c(0x22, 0x30, 0x52),
        button_primary_hover: c(0x28, 0x39, 0x5f),
        button_primary_border: c(0x3d, 0x5a, 0x8a),
        button_primary_text: c(0xdc, 0xe6, 0xff),
        button_danger: c(0x1c, 0x14, 0x1a),
        button_danger_hover: c(0x28, 0x19, 0x20),
        button_danger_border: c(0x5a, 0x2f, 0x38),
        button_shadow: c(0x9d, 0x7c, 0xd8).alpha(0.16),
        shadow: Color::BLACK.alpha(0.38),
        shadow_alt: Color::srgb_u8(0x9d, 0x7c, 0xd8).alpha(0.20),
    }
}

pub const TITLE: TextStyle = type_::TITLE;
pub const BODY: TextStyle = type_::BODY;
pub const LABEL: TextStyle = type_::LABEL;
pub const SECTION: TextStyle = type_::SECTION;
pub const MONO: TextStyle = type_::BODY.mono();

pub fn heading() -> TextStyle {
    TextStyle::new(17.0, 700.0)
}

pub fn small() -> TextStyle {
    TextStyle::new(11.0, 500.0)
}
