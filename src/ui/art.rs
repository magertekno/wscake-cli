//! Gambar piksel: dua piksel per sel terminal memakai setengah blok.

use super::theme::Theme;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};

// . kosong, r ceri, g tangkai, c krim, a glasir, s bolu, d selai, p piring, w lilin
const CAKE: [&str; 17] = [
    ".......w.....w.....w.......",
    ".......a.....a.....a.......",
    ".......w.....w.....w.......",
    ".......a.....a.....a.......",
    "....ccccccccccccccccccc....",
    "..ccccccccccccccccccccccc..",
    ".ccccccccccccccccccccccccc.",
    ".caaccccaacccaaccccaaacccc.",
    ".aaaaccaaaacaaaaccaaaaacaa.",
    ".aaaaaaaaaaaaaaaaaaaaaaaaa.",
    ".saassssaasssaassssaaassss.",
    ".sssssssssssssssssssssssss.",
    ".ddddddddddddddddddddddddd.",
    ".sssssssssssssssssssssssss.",
    ".sssssssssssssssssssssssss.",
    "ppppppppppppppppppppppppppp",
    "..ppppppppppppppppppppppp..",
];

// Nyala api bergantian; o luar, y dalam.
const FLAMES: [[&str; 4]; 3] = [
    ["..o..", ".oo..", ".oyo.", "..y.."],
    ["..o..", "..oo.", ".oyo.", "..y.."],
    [".....", "..o..", ".oyo.", "..y.."],
];

const LETTERS: [[&str; 5]; 6] = [
    ["#...#", "#...#", "#.#.#", "#.#.#", ".#.#."],
    [".###", "#...", ".##.", "...#", "###."],
    [".###", "#...", "#...", "#...", ".###"],
    [".##.", "#..#", "####", "#..#", "#..#"],
    ["#..#", "#.#.", "##..", "#.#.", "#..#"],
    ["####", "#...", "###.", "#...", "####"],
];

pub type Pixels = Vec<Vec<Option<Color>>>;

pub fn blocks(px: &Pixels) -> Vec<Line<'static>> {
    px.chunks(2)
        .map(|pair| {
            let spans = (0..pair[0].len()).map(|x| {
                let top = pair[0][x];
                let bottom = pair.get(1).and_then(|r| r[x]);
                match (top, bottom) {
                    (None, None) => Span::raw(" "),
                    (Some(t), None) => Span::styled("▀", Style::new().fg(t)),
                    (None, Some(b)) => Span::styled("▄", Style::new().fg(b)),
                    (Some(t), Some(b)) => Span::styled("▀", Style::new().fg(t).bg(b)),
                }
            });
            Line::from(spans.collect::<Vec<_>>())
        })
        .collect()
}

/// `tick` memilih bentuk api; tiap lilin berkedip dengan irama sendiri.
pub fn cake(t: &Theme, tick: usize) -> Vec<Line<'static>> {
    let width = CAKE[0].len();
    let mut px: Pixels = vec![vec![None; width]; 5];
    for (candle, x) in [7usize, 13, 19].into_iter().enumerate() {
        let frame = &FLAMES[(tick + candle * 2) % FLAMES.len()];
        for (y, row) in frame.iter().enumerate() {
            for (dx, ch) in row.chars().enumerate() {
                let color = match ch {
                    'o' => Color::Rgb(0xFF, 0x9A, 0x3C),
                    'y' => Color::Rgb(0xFF, 0xE2, 0x7A),
                    _ => continue,
                };
                px[y + 1][x + dx - 2] = Some(color);
            }
        }
    }
    px.extend(CAKE.iter().map(|row| {
        row.chars()
            .map(|ch| match ch {
                'w' | 'c' => Some(t.cream),
                'a' | 'd' => Some(t.accent),
                's' => Some(t.sponge),
                'p' => Some(t.dim),
                _ => None,
            })
            .collect()
    }));
    blocks(&px)
}

/// "wscake" dalam huruf piksel. `shown` huruf pertama tampil (untuk animasi pembuka).
pub fn wordmark(t: &Theme, shown: usize) -> Vec<Line<'static>> {
    let mut px: Pixels = vec![vec![]; 5];
    for (i, letter) in LETTERS.iter().enumerate() {
        let color = if i < 2 { t.text } else { t.accent };
        for (row, bits) in px.iter_mut().zip(letter) {
            row.extend(
                bits.chars()
                    .map(|b| (b == '#' && i < shown).then_some(color)),
            );
            if i + 1 < LETTERS.len() {
                row.push(None);
            }
        }
    }
    blocks(&px)
}

pub const LETTER_COUNT: usize = LETTERS.len();

/// QR selalu hitam di atas putih, apa pun temanya, supaya mudah dipindai.
pub fn qr(data: &str) -> Option<Vec<Line<'static>>> {
    let code = qrcode::QrCode::with_error_correction_level(data, qrcode::EcLevel::L).ok()?;
    let n = code.width();
    let (dark, light) = (Color::Rgb(0, 0, 0), Color::Rgb(255, 255, 255));
    let px: Pixels = (0..n + 4)
        .map(|y| {
            (0..n + 4)
                .map(|x| {
                    let inside = (2..n + 2).contains(&x) && (2..n + 2).contains(&y);
                    let on = inside && code[(x - 2, y - 2)] == qrcode::Color::Dark;
                    Some(if on { dark } else { light })
                })
                .collect()
        })
        .collect();
    Some(blocks(&px))
}

/// Pratinjau kecil di dalam bubble.
pub fn picture(img: &image::RgbImage, max_w: u16, max_h: u16) -> Vec<Line<'static>> {
    let (w, h) = (img.width().max(1) as f32, img.height().max(1) as f32);
    let k = (f32::from(max_w) / w).min(f32::from(max_h) * 2.0 / h);
    let (w, h) = (((w * k) as u32).max(1), ((h * k) as u32).max(2));
    let small = image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle);
    let px: Pixels = small
        .rows()
        .map(|r| r.map(|p| Some(Color::Rgb(p[0], p[1], p[2]))).collect())
        .collect();
    blocks(&px)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::THEMES;

    #[test]
    fn sprites_are_rectangular() {
        assert!(CAKE.iter().all(|r| r.len() == CAKE[0].len()));
        for tick in 0..6 {
            let c = cake(&THEMES[0], tick);
            assert!(c.iter().all(|l| l.width() == c[0].width()));
        }
        let w = wordmark(&THEMES[0], LETTER_COUNT);
        assert!(w.iter().all(|l| l.width() == w[0].width()));
    }

    #[test]
    fn qr_has_quiet_zone() {
        let q = qr("2@contoh,data,untuk,uji").unwrap();
        assert!(q.len() > 10);
        assert!(qr(&"x".repeat(5000)).is_none());
    }
}
