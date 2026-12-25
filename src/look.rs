//! The window's looks: each genre's two colours (the window takes them on as
//! its music comes in), what is mixed from them, and the transport's icons.

use crate::music;

pub const BG: u32 = 0x0E1116;
pub const TEXT: u32 = 0xEBEEF5;

/// Each genre's colour, and the one its equalizer turns to at the top, in
/// `music::GENRES`' order.
const COLORS: [(u32, u32); music::GENRES.len()] = [
    (0x7FB2F0, 0xC9BCFF), // ambient
    (0x35D0E8, 0xF25CC8), // techno
    (0xD873F0, 0xFF8A5C), // synthwave
    (0xB9A2E8, 0xF0B9A0), // lo-fi
    (0xF07A6A, 0xFFE08A), // polka
    (0xCF956E, 0xF0D2A0), // tavern
    (0xA8D860, 0xF4F6FA), // ska
    (0xF26464, 0xFFC45C), // mariachi
    (0xE0925A, 0xFFDC82), // gamelan
    (0x5C9DFF, 0xFF6B5F), // starconflict
    (0x52C77E, 0xDDEB80), // celtic
    (0xDC7F58, 0xF2C58A), // western
    (0xAFC0DA, 0xF1E3B8), // classical
    (0xD8708A, 0xE8B98A), // orchestra
    (0xF0604F, 0xFFB347), // rock
    (0xE879B0, 0x8FE3C0), // 60s
    (0xB4BC5E, 0xF0A050), // 70s
    (0xFF6FB5, 0x5CE1FF), // 80s
    (0x988AF5, 0x5FE0B0), // 90s
    (0x6FB7FF, 0xE6F3FF), // 2000s
    (0x4ED6B0, 0xFFD36B), // 2010s
    (0xB58CFF, 0x7FF0D8), // 2020s
    (0x6CCB5F, 0xF2806C), // kenyan
    (0x8CCFB0, 0xF3C9D8), // yoga
    (0x9FB8C8, 0xE8D9B0), // elevator
    (0x62A0EA, 0xBFE0FF), // corporate
    (0xA9A0F5, 0xFFE9A8), // worship
    (0xF59AC0, 0xFFE27A), // praise
];

/// `a` turned `k` (0 to 1) of the way to `b`.
pub fn mix(a: u32, b: u32, k: f32) -> u32 {
    let k = k.clamp(0.0, 1.0);
    let ch = |s: u32| ((a >> s & 0xFF) as f32 * (1.0 - k) + (b >> s & 0xFF) as f32 * k + 0.5) as u32;
    ch(16) << 16 | ch(8) << 8 | ch(0)
}

/// How much `a` and `b` stand apart (WCAG's contrast ratio, 1 to 21).
pub fn contrast(a: u32, b: u32) -> f32 {
    let lum = |c: u32| {
        let ch = |s: u32| {
            let v = (c >> s & 0xFF) as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
    };
    let (a, b) = (lum(a), lum(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Genre `g`'s colour.
pub fn color(g: usize) -> u32 {
    COLORS[g].0
}

/// The colour genre `g`'s equalizer turns to at the top.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn hot(g: usize) -> u32 {
    COLORS[g].1
}

/// A chosen button's colour, and under the mouse, made from `c`: as much of
/// it as the button's white name still reads on.
pub fn deep(c: u32) -> (u32, u32) {
    let at = |least: f32| {
        (0..20).map(|i| mix(c, BG, 0.25 + 0.03 * i as f32)).find(|&d| contrast(d, TEXT) >= least).unwrap_or(BG)
    };
    (at(5.0), at(4.0))
}

/// The window's colours as they stand, on their way to the genre's playing.
#[derive(Default)]
pub struct Tint {
    now: Option<[[f32; 3]; 2]>,
}

impl Tint {
    /// Moved on `dt` seconds towards genre `g`'s (there at once the first
    /// time): its colour, and the equalizer's top.
    pub fn step(&mut self, g: usize, dt: f32) -> (u32, u32) {
        let parts = |c: u32| [16, 8, 0].map(|s| (c >> s & 0xFF) as f32);
        let to = [parts(COLORS[g].0), parts(COLORS[g].1)];
        let now = self.now.get_or_insert(to);
        let k = 1.0 - (-dt * 7.0).exp();
        for (n, t) in now.iter_mut().flatten().zip(to.iter().flatten()) {
            *n += (t - *n) * k;
            // (there, within what shows: the picture stops changing)
            if (t - *n).abs() < 0.6 {
                *n = *t;
            }
        }
        let whole = |c: [f32; 3]| (c[0] + 0.5) as u32 * 0x10000 + (c[1] + 0.5) as u32 * 0x100 + (c[2] + 0.5) as u32;
        (whole(now[0]), whole(now[1]))
    }
}

/// The transport's icons, 7 x 7; bit 6 is the leftmost column.
#[derive(Clone, Copy)]
pub enum Icon {
    Back,
    Stop,
    Start,
    Next,
}

pub fn icon(i: Icon) -> [u8; 7] {
    match i {
        Icon::Back => [0b1100001, 0b1100011, 0b1100111, 0b1101111, 0b1100111, 0b1100011, 0b1100001],
        Icon::Stop => [0, 0b0111110, 0b0111110, 0b0111110, 0b0111110, 0b0111110, 0],
        Icon::Start => [0b0100000, 0b0111000, 0b0111110, 0b0111111, 0b0111110, 0b0111000, 0b0100000],
        Icon::Next => [0b1000011, 0b1100011, 0b1110011, 0b1111011, 0b1110011, 0b1100011, 0b1000011],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_genres_colour_reads() {
        for (g, name) in music::GENRES.iter().enumerate() {
            let c = color(g);
            assert!(contrast(c, BG) >= 5.0, "{name}'s on the window: {}", contrast(c, BG));
            let (d, over) = deep(c);
            assert!(contrast(d, TEXT) >= 4.5, "{name}'s button: {}", contrast(d, TEXT));
            assert!(contrast(over, TEXT) >= 3.5, "{name}'s button under the mouse: {}", contrast(over, TEXT));
            // (and is told from one not chosen)
            assert!(contrast(d, BG) >= 1.9, "{name}'s button on the window: {}", contrast(d, BG));
        }
    }

    /// The small text is told from what it is on.
    #[test]
    fn faint_text_reads() {
        for on in [BG, crate::gui::PANEL] {
            assert!(contrast(crate::gui::FAINT, on) >= 4.5, "{on:06x}: {}", contrast(crate::gui::FAINT, on));
        }
    }

    #[test]
    fn the_tint_gets_there_and_stays() {
        let mut t = Tint::default();
        assert_eq!(t.step(0, 0.0).0, color(0));
        assert_ne!(t.step(3, 0.016).0, color(3));
        for _ in 0..200 {
            t.step(3, 0.016);
        }
        assert_eq!(t.step(3, 0.016), COLORS[3]);
    }
}
