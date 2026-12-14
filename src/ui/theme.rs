use ratatui::style::{Color, Style};

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub id: &'static str,
    pub name: &'static str,
    pub bg: Color,
    pub panel: Color,
    pub raised: Color,
    pub text: Color,
    pub dim: Color,
    pub accent: Color,
    /// Warna teks di atas `accent`.
    pub on_accent: Color,
    pub mine: Color,
    pub theirs: Color,
    pub read: Color,
    pub error: Color,
    pub cream: Color,
    pub sponge: Color,
    pub people: [Color; 7],
}

const fn c(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const PASTEL: [Color; 7] = [
    c(0xFFA8A8),
    c(0xFFC078),
    c(0xF2DA6B),
    c(0x9BE08A),
    c(0x7FDDD2),
    c(0x8FC7FF),
    c(0xD5AFFF),
];

pub const THEMES: [Theme; 5] = [
    Theme {
        id: "stroberi",
        name: "Stroberi",
        bg: c(0x211319),
        panel: c(0x2B1A21),
        raised: c(0x422833),
        text: c(0xFFF0F2),
        dim: c(0xBE9AA5),
        accent: c(0xFF7A93),
        on_accent: c(0x2B0A14),
        mine: c(0x8A2B47),
        theirs: c(0x3B2630),
        read: c(0x8FD9FF),
        error: c(0xFFB454),
        cream: c(0xFFF3E0),
        sponge: c(0xF2B56B),
        people: PASTEL,
    },
    Theme {
        id: "matcha",
        name: "Matcha",
        bg: c(0x121A14),
        panel: c(0x19241C),
        raised: c(0x29392D),
        text: c(0xF0F7EA),
        dim: c(0x9DB39F),
        accent: c(0xA8D672),
        on_accent: c(0x12200A),
        mine: c(0x3A6335),
        theirs: c(0x263529),
        read: c(0x86DCFF),
        error: c(0xFF9D85),
        cream: c(0xF6F3DC),
        sponge: c(0x8DB861),
        people: PASTEL,
    },
    Theme {
        id: "cokelat",
        name: "Cokelat",
        bg: c(0x1C1411),
        panel: c(0x261B16),
        raised: c(0x3C2B23),
        text: c(0xFBEFE3),
        dim: c(0xBBA08E),
        accent: c(0xF0A868),
        on_accent: c(0x2A1407),
        mine: c(0x74432A),
        theirs: c(0x35271F),
        read: c(0x8FD6F5),
        error: c(0xFF8F80),
        cream: c(0xFFF1DC),
        sponge: c(0x8C5634),
        people: PASTEL,
    },
    Theme {
        id: "bluberi",
        name: "Bluberi",
        bg: c(0x12142B),
        panel: c(0x1A1D3A),
        raised: c(0x2B2F58),
        text: c(0xEFF0FF),
        dim: c(0x9DA2CE),
        accent: c(0xA9A4FF),
        on_accent: c(0x14113A),
        mine: c(0x46439A),
        theirs: c(0x272B50),
        read: c(0x7FE3F0),
        error: c(0xFFA58C),
        cream: c(0xF4F0FF),
        sponge: c(0xE8B678),
        people: PASTEL,
    },
    Theme {
        id: "vanila",
        name: "Vanila",
        bg: c(0xFFFAEE),
        panel: c(0xFBF0D9),
        raised: c(0xF0DFBC),
        text: c(0x35261C),
        dim: c(0x6F5A49),
        accent: c(0xB8324F),
        on_accent: c(0xFFFFFF),
        mine: c(0xFFD3D6),
        theirs: c(0xF3E6CC),
        read: c(0x0A6FA8),
        error: c(0xA34700),
        cream: c(0xFFFFFF),
        sponge: c(0xE0A04E),
        people: [
            c(0xB3261E),
            c(0x9A4B00),
            c(0x6F5A00),
            c(0x2E6B1F),
            c(0x00695F),
            c(0x1A5AA8),
            c(0x7A3AA8),
        ],
    },
];

impl Theme {
    pub fn index(id: &str) -> usize {
        THEMES.iter().position(|t| t.id == id).unwrap_or(0)
    }

    pub fn person(&self, jid: &str) -> Color {
        let h = jid
            .bytes()
            .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
        self.people[h as usize % self.people.len()]
    }

    pub fn on(&self, bg: Color) -> Style {
        Style::new().fg(self.text).bg(bg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: Color) -> f64 {
        let Color::Rgb(r, g, b) = c else { panic!() };
        let f = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
    }

    fn contrast(a: Color, b: Color) -> f64 {
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_theme_is_readable() {
        for t in THEMES {
            for (what, fg, bg) in [
                ("teks", t.text, t.bg),
                ("teks di bubble sendiri", t.text, t.mine),
                ("teks di bubble lawan", t.text, t.theirs),
                ("redup di panel", t.dim, t.panel),
                ("redup di terpilih", t.dim, t.raised),
                ("aksen", t.accent, t.bg),
                ("di atas aksen", t.on_accent, t.accent),
                ("galat", t.error, t.bg),
            ] {
                let r = contrast(fg, bg);
                assert!(r >= 4.5, "{}: {what} hanya {r:.2}", t.name);
            }
            assert!(contrast(t.read, t.mine) >= 3.0, "{}: centang biru", t.name);
        }
    }
}
