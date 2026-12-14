//! Pembungkusan teks, format ala WhatsApp (*tebal*, _miring_, ~coret~, `kode`), dan tautan.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

type Cell = (String, Style);

fn boundary(c: Option<char>) -> bool {
    c.is_none_or(|c| !c.is_alphanumeric())
}

fn parse(line: &str, base: Style, link: Color) -> Vec<Cell> {
    let chars: Vec<char> = line.chars().collect();
    let mut styles = vec![base; chars.len()];
    let mut skip = vec![false; chars.len()];
    let mut i = 0;
    while i < chars.len() {
        let rest: String = chars[i..].iter().take(8).collect();
        if boundary(i.checked_sub(1).map(|p| chars[p]))
            && (rest.starts_with("https://") || rest.starts_with("http://"))
        {
            while i < chars.len() && !chars[i].is_whitespace() {
                styles[i] = styles[i].fg(link).add_modifier(Modifier::UNDERLINED);
                i += 1;
            }
            continue;
        }
        let m = match chars[i] {
            '*' => Modifier::BOLD,
            '_' => Modifier::ITALIC,
            '~' => Modifier::CROSSED_OUT,
            '`' => Modifier::DIM,
            _ => {
                i += 1;
                continue;
            }
        };
        let mark = chars[i];
        let opens = !skip[i]
            && boundary(i.checked_sub(1).map(|p| chars[p]))
            && chars
                .get(i + 1)
                .is_some_and(|c| !c.is_whitespace() && *c != mark);
        let close = opens
            .then(|| {
                (i + 2..chars.len()).find(|&j| {
                    chars[j] == mark
                        && !chars[j - 1].is_whitespace()
                        && boundary(chars.get(j + 1).copied())
                })
            })
            .flatten();
        if let Some(j) = close {
            (skip[i], skip[j]) = (true, true);
            for s in &mut styles[i + 1..j] {
                *s = s.add_modifier(m);
            }
            if mark == '`' {
                i = j;
            }
        }
        i += 1;
    }
    // Satukan lagi per grafem supaya emoji gabungan tidak terpotong.
    let mut out = vec![];
    let mut at = 0;
    for g in line.graphemes(true) {
        if !skip[at] {
            out.push((g.to_string(), styles[at]));
        }
        at += g.chars().count();
    }
    out
}

fn line(cells: &[Cell]) -> Line<'static> {
    let mut spans: Vec<Span> = vec![];
    for (g, s) in cells {
        match spans.last_mut() {
            Some(last) if last.style == *s => last.content.to_mut().push_str(g),
            _ => spans.push(Span::styled(g.clone(), *s)),
        }
    }
    Line::from(spans)
}

fn wrap_cells(cells: Vec<Cell>, width: usize, out: &mut Vec<Line<'static>>) {
    let width = width.max(2);
    let mut start = 0;
    let (mut used, mut space) = (0, None);
    let mut i = 0;
    while i < cells.len() {
        let w = cells[i].0.width();
        if used + w > width {
            if cells[i].0 == " " {
                // Spasi di ujung baris yang pas tidak perlu ikut turun.
                out.push(line(&cells[start..i]));
                i += 1;
                (start, used, space) = (i, 0, None);
                continue;
            }
            let end = space.unwrap_or(i);
            out.push(line(&cells[start..end]));
            start = space.map_or(i, |s: usize| s + 1);
            space = None;
            used = cells[start..i].iter().map(|c| c.0.width()).sum();
            continue;
        }
        if cells[i].0 == " " {
            space = Some(i);
        }
        used += w;
        i += 1;
    }
    out.push(line(&cells[start..]));
}

pub fn rich(text: &str, width: usize, base: Style, link: Color) -> Vec<Line<'static>> {
    let mut out = vec![];
    for l in text.split('\n') {
        wrap_cells(parse(l, base, link), width, &mut out);
    }
    out
}

pub fn plain(text: &str, width: usize, style: Style) -> Vec<Line<'static>> {
    let mut out = vec![];
    for l in text.split('\n') {
        let cells = l.graphemes(true).map(|g| (g.to_string(), style)).collect();
        wrap_cells(cells, width, &mut out);
    }
    out
}

/// Teks satu baris tanpa tanda format, untuk cuplikan.
pub fn strip(s: &str) -> String {
    let cells = parse(s, Style::new(), Color::Reset);
    cells.into_iter().map(|c| c.0).collect()
}

/// Potong sesuai lebar kolom, dengan elipsis.
pub fn fit(s: &str, width: usize) -> String {
    if s.width() <= width {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0;
    for g in s.graphemes(true) {
        if used + g.width() + 1 > width {
            break;
        }
        used += g.width();
        out.push_str(g);
    }
    if width > 0 {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(lines: &[Line]) -> Vec<String> {
        lines.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn wraps_on_words_and_splits_long_ones() {
        let l = plain("satu dua tiga", 8, Style::new());
        assert_eq!(show(&l), ["satu dua", "tiga"]);
        let l = plain("abcdefghij", 4, Style::new());
        assert_eq!(show(&l), ["abcd", "efgh", "ij"]);
        assert!(
            plain("日本語テキスト", 5, Style::new())
                .iter()
                .all(|l| l.width() <= 5)
        );
        assert_eq!(plain("", 5, Style::new()).len(), 1);
    }

    #[test]
    fn whatsapp_marks() {
        let l = &rich("ini *tebal* dan 2*3*4 a_b_c", 80, Style::new(), Color::Blue)[0];
        assert_eq!(l.to_string(), "ini tebal dan 2*3*4 a_b_c");
        let bold = l.spans.iter().find(|s| s.content == "tebal").unwrap();
        assert!(bold.style.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn links_keep_underscores() {
        let l = &rich("lihat https://a.id/x_y_z ya", 80, Style::new(), Color::Blue)[0];
        assert_eq!(l.to_string(), "lihat https://a.id/x_y_z ya");
    }

    #[test]
    fn fits() {
        assert_eq!(fit("halo dunia", 6), "halo …");
        assert_eq!(fit("halo", 4), "halo");
        assert_eq!(fit("halo", 0), "");
    }
}
