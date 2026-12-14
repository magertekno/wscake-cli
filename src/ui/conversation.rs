//! Percakapan: pesan menjadi baris-baris bubble yang bisa digulung.

use super::{art, text, theme::Theme};
use crate::app::{App, Focus, Hit};
use crate::lang;
use crate::model::*;
use chrono::{DateTime, Datelike, Local, TimeZone};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use std::collections::HashMap;

#[derive(Default)]
pub struct Conversation {
    /// Jarak dari bawah, dalam baris. 0 berarti menempel di pesan terbaru.
    pub scroll: usize,
    /// Minta pesan terpilih digulung ke dalam layar.
    pub reveal: bool,
    key: (u64, u16, usize),
    lines: Vec<Line<'static>>,
    /// Rentang baris tiap pesan.
    rows: Vec<(String, usize, usize)>,
    height: usize,
    thumbs: HashMap<String, Option<image::RgbImage>>,
}

impl Conversation {
    pub fn at_top(&self) -> bool {
        self.scroll + self.height >= self.lines.len()
    }
}

pub fn local(ts: i64) -> DateTime<Local> {
    Local.timestamp_opt(ts, 0).single().unwrap_or_default()
}

const MONTHS: [&str; 12] = [
    mark!("Jan"),
    mark!("Feb"),
    mark!("Mar"),
    mark!("Apr"),
    mark!("Mei"),
    mark!("Jun"),
    mark!("Jul"),
    mark!("Agu"),
    mark!("Sep"),
    mark!("Okt"),
    mark!("Nov"),
    mark!("Des"),
];
const DAYS: [&str; 7] = [
    mark!("Senin"),
    mark!("Selasa"),
    mark!("Rabu"),
    mark!("Kamis"),
    mark!("Jumat"),
    mark!("Sabtu"),
    mark!("Minggu"),
];

pub fn day(ts: i64) -> String {
    let (d, now) = (local(ts), Local::now());
    let month = lang::get(MONTHS[d.month0() as usize]);
    match (now.date_naive() - d.date_naive()).num_days() {
        0 => tr!("Hari ini").into(),
        1 => tr!("Kemarin").into(),
        2..7 => lang::get(DAYS[d.weekday().num_days_from_monday() as usize]).into(),
        // Urutan tanggal, bulan, dan tahun ikut bahasanya.
        _ if d.year() == now.year() => tr!("{0} {1}", d.day(), month),
        _ => tr!("{0} {1} {2}", d.day(), month, d.year()),
    }
}

/// Waktu pendek untuk daftar chat.
pub fn when(ts: i64) -> String {
    let d = local(ts);
    if d.date_naive() == Local::now().date_naive() {
        d.format("%H:%M").to_string()
    } else {
        day(ts)
    }
}

pub fn ticks(s: Status, t: &Theme, quiet: Color) -> Span<'static> {
    match s {
        Status::Failed => Span::styled("!", Style::new().fg(t.error).add_modifier(Modifier::BOLD)),
        Status::Pending => Span::styled("◷", Style::new().fg(quiet)),
        Status::Sent => Span::styled("✓", Style::new().fg(quiet)),
        Status::Delivered => Span::styled("✓✓", Style::new().fg(quiet)),
        Status::Read => Span::styled("✓✓", Style::new().fg(t.read).add_modifier(Modifier::BOLD)),
    }
}

fn mix(a: Color, b: Color, k: f32) -> Color {
    match (a, b) {
        (Color::Rgb(r, g, bl), Color::Rgb(r2, g2, b2)) => {
            let f = |x: u8, y: u8| (f32::from(x) * (1.0 - k) + f32::from(y) * k) as u8;
            Color::Rgb(f(r, r2), f(g, g2), f(bl, b2))
        }
        _ => a,
    }
}

fn chip(label: &str, width: usize, t: &Theme, fg: Color, bg: Color) -> Line<'static> {
    let label = format!(" {label} ");
    let pad = width.saturating_sub(Span::raw(label.as_str()).width()) / 2;
    Line::from(vec![
        Span::styled(" ".repeat(pad), Style::new().bg(t.bg)),
        Span::styled(label, Style::new().fg(fg).bg(bg)),
    ])
}

fn bubble(
    app: &App,
    m: &Msg,
    first: bool,
    width: usize,
    thumb: Option<&image::RgbImage>,
) -> Vec<Line<'static>> {
    let t = app.theme();
    let bg = if m.from_me { t.mine } else { t.theirs };
    let base = Style::new().fg(t.text).bg(bg);
    let quiet = mix(t.text, bg, 0.28);
    let soft = Style::new().fg(quiet).bg(bg);
    let inner = (width * 3 / 4)
        .clamp(10, 74)
        .min(width.saturating_sub(6))
        .max(6);

    let mut body: Vec<Line<'static>> = vec![];
    if first && !m.from_me && is_group(&m.chat) {
        let s = Style::new()
            .fg(t.person(&m.sender))
            .bg(bg)
            .add_modifier(Modifier::BOLD);
        body.push(Line::styled(text::fit(&app.person(&m.sender), inner), s));
    }
    if m.forwarded {
        body.push(Line::styled(
            format!("↪ {}", tr!("diteruskan")),
            soft.add_modifier(Modifier::ITALIC),
        ));
    }
    if let Some(q) = &m.quote {
        let c = t.person(&q.sender);
        let bar = Span::styled("▎", Style::new().fg(c).bg(bg));
        let name = text::fit(&app.person(&q.sender), inner - 2);
        let quoted = if q.text.is_empty() {
            tr!("Pesan")
        } else {
            &q.text
        };
        body.push(Line::from(vec![
            bar.clone(),
            Span::styled(name, Style::new().fg(c).bg(bg).add_modifier(Modifier::BOLD)),
        ]));
        body.push(Line::from(vec![
            bar,
            Span::styled(text::fit(&text::strip(quoted), inner - 2), soft),
        ]));
    }
    if let Some(img) = thumb {
        body.extend(art::picture(img, inner.min(36) as u16, 10));
    }
    match m.kind {
        Kind::Text | Kind::System => {}
        Kind::Deleted | Kind::Unsupported => {
            let label = format!("{} {}", m.kind.icon(), m.kind.label());
            body.extend(text::plain(
                &label,
                inner,
                soft.add_modifier(Modifier::ITALIC),
            ));
        }
        _ => {
            let accent = if m.from_me { t.text } else { t.accent };
            let mut label = format!("{} {}", m.kind.icon(), m.kind.label());
            if !m.detail.is_empty() {
                label = format!("{label} · {}", m.detail);
            }
            body.extend(text::plain(&label, inner, Style::new().fg(accent).bg(bg)));
        }
    }
    if !m.text.is_empty() {
        body.extend(text::rich(&m.text, inner, base, t.read));
    }

    // Jam dan centang duduk di ujung baris terakhir kalau muat.
    let mut stamp = vec![];
    if m.edited {
        stamp.push(Span::styled(format!("{} ", tr!("diedit")), soft));
    }
    if m.expires > 0 {
        stamp.push(Span::styled("◔ ", soft));
    }
    stamp.push(Span::styled(local(m.ts).format("%H:%M").to_string(), soft));
    if m.from_me && m.kind != Kind::Deleted {
        stamp.push(Span::styled(" ", soft));
        stamp.push(ticks(m.status, t, quiet).patch_style(Style::new().bg(bg)));
    }
    let stamp_w: usize = stamp.iter().map(Span::width).sum();
    let picture_last = thumb.is_some() && m.text.is_empty() && m.kind == Kind::Text;
    let last = body.last().map_or(0, Line::width);
    if body.is_empty() || picture_last || last + 2 + stamp_w > inner {
        body.push(Line::default());
    }
    let w = body.iter().map(Line::width).max().unwrap_or(0);
    let last = body.last().map_or(0, Line::width);
    let gap = if last == 0 { 0 } else { 2 };
    let w = w.max(last + gap + stamp_w);
    if let Some(l) = body.last_mut() {
        l.spans
            .push(Span::styled(" ".repeat(w - last - stamp_w), base));
        l.spans.extend(stamp);
    }

    let margin = if m.from_me {
        width.saturating_sub(w + 4)
    } else {
        1
    };
    let pad = || Span::styled(" ".repeat(margin), Style::new().bg(t.bg));
    let edge = |l: &str, mid: &str, r: &str| {
        let s = Style::new().fg(bg).bg(t.bg);
        Line::from(vec![
            pad(),
            Span::styled(format!("{l}{}{r}", mid.repeat(w)), s),
        ])
    };
    let mut out = vec![edge("▗", "▄", "▖")];
    for mut l in body {
        let fill = w - l.width();
        let mut spans = vec![pad(), Span::styled(" ", base)];
        spans.append(&mut l.spans);
        let style = Style::new().bg(bg).patch(l.style);
        for s in spans.iter_mut().skip(2) {
            s.style = style.patch(s.style);
        }
        spans.push(Span::styled(" ".repeat(fill + 1), base));
        out.push(Line::from(spans));
    }
    out.push(edge("▝", "▀", "▘"));

    if !m.reactions.is_empty() {
        let mut count: Vec<(&str, usize)> = vec![];
        for (e, _) in &m.reactions {
            match count.iter_mut().find(|(x, _)| x == e) {
                Some(c) => c.1 += 1,
                None => count.push((e, 1)),
            }
        }
        let label: String = count
            .iter()
            .take(6)
            .map(|(e, n)| {
                if *n > 1 {
                    format!(" {e} {n}")
                } else {
                    format!(" {e}")
                }
            })
            .collect::<String>()
            + " ";
        let lw = Span::raw(label.as_str()).width();
        let at = if m.from_me {
            (margin + w + 1).saturating_sub(lw)
        } else {
            margin + 1
        };
        // Reaksi menimpa tepi bawah, seperti menempel di bubble.
        let mut spans = vec![Span::styled(" ".repeat(at), Style::new().bg(t.bg))];
        spans.push(Span::styled(label, Style::new().fg(t.text).bg(t.raised)));
        out.push(Line::from(spans));
    }
    out
}

fn build(app: &mut App, width: u16) {
    let t = app.theme();
    let w = width as usize;
    let mut thumbs = std::mem::take(&mut app.conv.thumbs);
    for m in &app.msgs {
        if let Some(bytes) = &m.thumb {
            thumbs.entry(m.id.clone()).or_insert_with(|| {
                crate::app::decode(std::io::Cursor::new(bytes))
                    .ok()
                    .map(|i| i.to_rgb8())
            });
        }
    }
    let (mut lines, mut rows) = (vec![], vec![]);
    let mut prev: Option<&Msg> = None;
    for m in &app.msgs {
        let new_day = prev.is_none_or(|p| local(p.ts).date_naive() != local(m.ts).date_naive());
        if new_day {
            lines.push(Line::default());
            lines.push(chip(&day(m.ts), w, t, t.dim, t.panel));
            lines.push(Line::default());
        }
        if app.unread_from.as_ref() == Some(&m.id) {
            lines.push(chip(
                &format!("▾ {} ▾", tr!("Pesan baru")),
                w,
                t,
                t.on_accent,
                t.accent,
            ));
        }
        if m.kind == Kind::System {
            lines.push(chip(
                &text::fit(&m.text, w.saturating_sub(4)),
                w,
                t,
                t.dim,
                t.panel,
            ));
        } else {
            let first = new_day || prev.is_none_or(|p| p.sender != m.sender);
            let start = lines.len();
            let thumb = thumbs
                .get(&m.id)
                .and_then(Option::as_ref)
                .filter(|_| m.kind != Kind::Deleted);
            lines.extend(bubble(app, m, first, w, thumb));
            rows.push((m.id.clone(), start, lines.len()));
        }
        prev = Some(m);
    }

    let c = &mut app.conv;
    // Kalau sedang membaca ke atas, pesan baru di bawah tidak boleh menggeser layar.
    if c.scroll > 0
        && let Some((last, ..)) = c.rows.last()
        && let Some((.., end)) = rows.iter().find(|r| &r.0 == last)
    {
        c.scroll += lines.len() - end;
    }
    (c.lines, c.rows, c.thumbs) = (lines, rows, thumbs);
    c.key = (app.version, width, app.theme);
}

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let t = app.theme();
    app.hits.push((area, Hit::MessageArea));
    let width = area.width.saturating_sub(1);
    if app.conv.key != (app.version, width, app.theme) {
        build(app, width);
    }
    let h = area.height as usize;
    let focus = app.focus == Focus::Messages;
    let selected = app.selected.clone();
    let c = &mut app.conv;
    c.height = h;
    let total = c.lines.len();
    let max = total.saturating_sub(h);
    if std::mem::take(&mut c.reveal)
        && let Some((_, start, end)) = c.rows.iter().find(|r| Some(&r.0) == selected.as_ref())
    {
        let top = max.saturating_sub(c.scroll.min(max));
        if *start < top || end - start >= h {
            c.scroll = max.saturating_sub(*start);
        } else if *end > top + h {
            c.scroll = total - end;
        }
    }
    c.scroll = c.scroll.min(max);
    let top = max - c.scroll;
    // Percakapan pendek duduk di bawah, dekat kotak ketik.
    let offset = h.saturating_sub(total);

    for (i, line) in c.lines.iter().skip(top).take(h).enumerate() {
        let y = area.y + (offset + i) as u16;
        f.buffer_mut().set_line(area.x, y, line, width);
    }
    for (id, start, end) in &c.rows {
        if *end <= top || *start >= top + h {
            continue;
        }
        let y0 = (*start).max(top) - top + offset;
        let y1 = (*end).min(top + h) - top + offset;
        let r = Rect::new(area.x, area.y + y0 as u16, width, (y1 - y0) as u16);
        app.hits.push((r, Hit::Msg(id.clone())));
        if Some(id) == selected.as_ref() {
            let color = if focus { t.accent } else { t.dim };
            for y in r.top()..r.bottom() {
                f.buffer_mut()
                    .set_string(area.x, y, "┃", Style::new().fg(color).bg(t.bg));
            }
        }
    }
    if max > 0 {
        let x = area.right() - 1;
        let size = (h * h / total).clamp(1, h);
        let at = (top * (h - size)).checked_div(max).unwrap_or(0);
        for i in 0..size {
            let y = area.y + (at + i) as u16;
            f.buffer_mut()
                .set_string(x, y, "▐", Style::new().fg(t.raised).bg(t.bg));
        }
    }
    if app.conv.scroll > h {
        let label = format!(" ↓ {} ", tr!("terbaru"));
        let w = Span::raw(label.as_str()).width() as u16;
        let x = area.right().saturating_sub(w + 2);
        let r = Rect::new(x, area.bottom() - 1, w, 1).intersection(area);
        let s = Style::new().fg(t.on_accent).bg(t.accent);
        f.buffer_mut()
            .set_stringn(r.x, r.y, label, r.width as usize, s);
        app.hits.push((r, Hit::Bottom));
    }
}
