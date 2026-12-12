use gpui::{Rgba, rgb};

pub fn bg() -> Rgba { rgb(0x16181d) }
pub fn panel() -> Rgba { rgb(0x1d2026) }
pub fn panel_alt() -> Rgba { rgb(0x242830) }
pub fn hover() -> Rgba { rgb(0x2b303a) }
pub fn selected() -> Rgba { rgb(0x2a3b5c) }
pub fn border() -> Rgba { rgb(0x2f3440) }
pub fn text() -> Rgba { rgb(0xd5d9e0) }
pub fn dim() -> Rgba { rgb(0x8a92a3) }
pub fn faint() -> Rgba { rgb(0x5d6475) }
pub fn accent() -> Rgba { rgb(0x4f8cff) }
pub fn green() -> Rgba { rgb(0x5fb760) }
pub fn red() -> Rgba { rgb(0xe5534b) }
pub fn yellow() -> Rgba { rgb(0xe3b341) }
pub fn purple() -> Rgba { rgb(0xb072e6) }

pub fn add_bg() -> Rgba { rgb(0x16301f) }
pub fn del_bg() -> Rgba { rgb(0x3a1c1f) }
pub fn hunk_bg() -> Rgba { rgb(0x22304a) }

const LANES: [u32; crate::graph::PALETTE_LEN] = [
    0x4f8cff, 0xe5534b, 0x5fb760, 0xe3b341, 0xb072e6, 0x2dc7c7, 0xf0803c, 0xe56bb0,
];

pub fn lane(i: usize) -> Rgba {
    rgb(LANES[i % LANES.len()])
}
