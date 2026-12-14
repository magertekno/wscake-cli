pub mod art;
pub mod conversation;
pub mod overlay;
pub mod text;
pub mod theme;

use crate::app::{App, Filter, Focus, Hit, Mode, Overlay};
use crate::input::Input;
use crate::lang;
use crate::model::*;
use crate::wa::Conn;
use conversation::{local, ticks, when};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph};
use std::time::Instant;

/// Di bawah lebar ini hanya satu panel yang tampil, seperti di HP.
const NARROW: u16 = 76;
const SPINNER: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let t = app.theme();
    app.hits.clear();
    f.render_widget(Block::new().style(t.on(t.bg)), area);
    if area.width < 30 || area.height < 10 {
        let p = Paragraph::new(tr!("Perbesar terminal sedikit lagi")).alignment(Alignment::Center);
        return f.render_widget(p.style(t.on(t.bg)), middle(area, area.width, 1));
    }
    if app.in_splash() {
        return splash(f, app, area);
    }
    if app.in_login() {
        login(f, app, area);
    } else {
        main(f, app, area);
    }
    overlay::draw(f, app, area);
    toasts(f, app, area);
}

pub fn middle(area: Rect, w: u16, h: u16) -> Rect {
    let (w, h) = (w.min(area.width), h.min(area.height));
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

/// Kosongkan tempat jendela. Huruf selebar dua kolom yang terpotong tepi kirinya ikut
/// dibuang, karena terminal akan menggambarnya di atas garis jendela.
pub fn clear(f: &mut Frame, r: Rect) {
    f.render_widget(Clear, r);
    let Some(x) = r.x.checked_sub(1) else { return };
    for y in r.top()..r.bottom() {
        if let Some(c) = f.buffer_mut().cell_mut((x, y))
            && Span::raw(c.symbol()).width() > 1
        {
            c.set_symbol(" ");
        }
    }
}

fn frame_no(app: &App) -> usize {
    if app.cfg.animations {
        (app.started.elapsed().as_millis() / 160) as usize
    } else {
        0
    }
}

/// Kue dan nama di tengah. Di layar pendek, kuenya mengalah.
fn logo(app: &App, letters: usize, room: u16) -> Vec<Line<'static>> {
    let t = app.theme();
    let mut v = vec![];
    if room >= 16 {
        v.extend(art::cake(t, frame_no(app)));
        v.push(Line::default());
    }
    v.extend(art::wordmark(t, letters));
    v
}

fn centered(f: &mut Frame, area: Rect, lines: Vec<Line<'static>>) {
    let r = middle(area, area.width, lines.len() as u16);
    f.render_widget(Paragraph::new(lines).alignment(Alignment::Center), r);
}

fn splash(f: &mut Frame, app: &App, area: Rect) {
    let t = app.theme();
    let shown = (app.started.elapsed().as_millis() / 110) as usize;
    let mut v = logo(app, shown, area.height);
    v.push(Line::default());
    let ready = shown > art::LETTER_COUNT + 1;
    v.push(Line::styled(
        if ready {
            tr!("WhatsApp, dari terminal.")
        } else {
            " "
        },
        Style::new().fg(t.dim),
    ));
    centered(f, area, v);
}

fn login(f: &mut Frame, app: &mut App, area: Rect) {
    let t = app.theme();
    let [body, foot] = Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
    let strong = Style::new().fg(t.accent).add_modifier(Modifier::BOLD);
    let dim = Style::new().fg(t.dim);
    let left = |until: Instant| until.saturating_duration_since(Instant::now()).as_secs();
    let steps = |last: &str| {
        vec![
            Line::from(format!("1  {}", tr!("Buka WhatsApp di HP"))),
            Line::from(format!("2  {}", tr!("Masuk ke Perangkat tertaut"))),
            Line::from(format!("3  {}", tr!("Ketuk Tautkan perangkat"))),
            Line::from(format!("4  {last}")),
        ]
    };

    if let Some((code, until)) = app.pair.clone().filter(|p| p.1 > Instant::now()) {
        let pretty = if code.len() == 8 && code.is_ascii() {
            format!("{} - {}", spaced(&code[..4]), spaced(&code[4..]))
        } else {
            spaced(&code)
        };
        let mut v = logo(app, 99, body.height.saturating_sub(12));
        v.extend([
            Line::default(),
            Line::styled(tr!("Kode tautan"), dim),
            Line::default(),
        ]);
        v.push(Line::styled(
            format!("  {pretty}  "),
            Style::new().fg(t.on_accent).bg(t.accent).bold(),
        ));
        v.extend([Line::default()]);
        v.extend(steps(tr!("Pilih Tautkan dengan nomor telepon")));
        v.push(Line::default());
        v.push(Line::styled(tr!("Berlaku {} detik lagi", left(until)), dim));
        v.push(Line::from(vec![
            Span::styled("R", strong),
            Span::raw(format!(" {}   ", tr!("kode baru"))),
            Span::styled("Esc", strong),
            Span::raw(format!(" {}", tr!("kembali ke QR"))),
        ]));
        centered(f, body, v);
    } else {
        let qr = app.qr.as_ref().filter(|q| q.1 > Instant::now());
        let picture = qr.and_then(|q| art::qr(&q.0));
        let mut info = art::wordmark(t, 99);
        info.extend([
            Line::default(),
            Line::styled(tr!("Tautkan dengan WhatsApp"), strong),
            Line::default(),
        ]);
        info.extend(steps(tr!("Arahkan kamera ke kode QR")));
        info.push(Line::default());
        info.push(match qr {
            Some((_, until)) => {
                Line::styled(tr!("Kode berganti dalam {} detik", left(*until)), dim)
            }
            None => Line::styled(tr!("{} Menyiapkan kode…", SPINNER[frame_no(app) % 8]), dim),
        });
        info.push(Line::default());
        info.push(Line::from(vec![
            Span::styled("R", strong),
            Span::raw(format!("  {}", tr!("minta kode QR baru"))),
        ]));
        info.push(Line::from(vec![
            Span::styled("P", strong),
            Span::raw(format!("  {}", tr!("pakai nomor telepon saja"))),
        ]));
        match picture {
            Some(q) if q.len() as u16 <= body.height && q[0].width() as u16 <= body.width => {
                let (qw, qh) = (q[0].width() as u16, q.len() as u16);
                let iw = 34;
                if body.width >= qw + iw + 4 {
                    let r = middle(body, qw + 4 + iw, qh);
                    f.render_widget(Paragraph::new(q), Rect { width: qw, ..r });
                    let side = Rect {
                        x: r.x + qw + 4,
                        width: iw,
                        ..r
                    };
                    let side = middle(side, iw, info.len() as u16);
                    f.render_widget(Paragraph::new(info), side);
                } else {
                    f.render_widget(Paragraph::new(q), middle(body, qw, qh));
                }
            }
            Some(q) => {
                let need = tr!("Kode QR butuh {}×{} sel.", q[0].width(), q.len() + 1);
                let mut v = art::wordmark(t, 99);
                v.extend([
                    Line::default(),
                    Line::from(need),
                    Line::styled(tr!("Terminal ini {}×{}.", area.width, area.height), dim),
                    Line::default(),
                    Line::from(tr!("Perbesar jendela, atau kecilkan hurufnya.")),
                    Line::from(vec![
                        Span::styled("P", strong),
                        Span::raw(format!("  {}", tr!("pakai nomor telepon saja"))),
                    ]),
                ]);
                centered(f, body, v);
            }
            None => centered(f, body, info),
        }
    }
    if let Some(why) = &app.link_error {
        let w = body.width.min(70);
        let lines = text::plain(
            why,
            w as usize - 2,
            Style::new().fg(t.on_accent).bg(t.error),
        );
        let h = lines.len() as u16;
        let r = Rect::new(
            body.x + (body.width - w) / 2,
            body.bottom().saturating_sub(h),
            w,
            h,
        );
        clear(f, r);
        f.render_widget(
            Paragraph::new(lines)
                .alignment(Alignment::Center)
                .style(Style::new().fg(t.on_accent).bg(t.error)),
            r,
        );
    }
    app.hits.push((body, Hit::Open(Overlay::Pair)));
    hints(
        f,
        app,
        foot,
        &[
            ("R", tr!("kode baru")),
            ("P", tr!("nomor telepon")),
            ("F3", tr!("akun")),
            ("F2", tr!("pengaturan")),
            ("Ctrl+Q", tr!("keluar")),
        ],
    );
}

fn spaced(s: &str) -> String {
    s.chars().map(String::from).collect::<Vec<_>>().join(" ")
}

fn hints(f: &mut Frame, app: &App, area: Rect, keys: &[(&str, &str)]) {
    let t = app.theme();
    let mut spans = vec![Span::raw(" ")];
    let mut used = 1;
    for (k, what) in keys {
        let w = Span::raw(*k).width() + Span::raw(*what).width() + 4;
        if used + w > area.width as usize {
            break;
        }
        used += w;
        spans.push(Span::styled((*k).to_string(), Style::new().fg(t.accent)));
        spans.push(Span::styled(format!(" {what}   "), Style::new().fg(t.dim)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)).style(t.on(t.panel)), area);
}

fn main(f: &mut Frame, app: &mut App, area: Rect) {
    let [body, foot] = Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
    if area.width < NARROW {
        if app.open.is_some() && !matches!(app.focus, Focus::List | Focus::Search) {
            chat(f, app, body, true);
        } else {
            sidebar(f, app, body);
        }
    } else {
        let w = (area.width * 30 / 100).clamp(30, 44);
        let [left, right] =
            Layout::horizontal([Constraint::Length(w), Constraint::Fill(1)]).areas(body);
        sidebar(f, app, left);
        if app.open.is_some() {
            chat(f, app, right, false)
        } else {
            welcome(f, app, right)
        }
    }
    let keys: &[(&str, &str)] = match app.focus {
        Focus::List => &[
            ("↑↓", tr!("pilih")),
            ("Enter", tr!("buka")),
            ("/", tr!("cari")),
            ("N", tr!("chat baru")),
            ("P", tr!("sematkan")),
            ("M", tr!("senyap")),
            ("A", tr!("arsip")),
            ("I", tr!("kontak")),
            ("?", tr!("bantuan")),
        ],
        Focus::Search => &[
            ("Enter", tr!("buka")),
            ("↑↓", tr!("pilih")),
            ("Esc", tr!("batal")),
        ],
        Focus::Messages => &[
            ("Enter", tr!("menu")),
            ("R", tr!("balas")),
            ("E", tr!("reaksi")),
            ("O", tr!("buka media")),
            ("F", tr!("teruskan")),
            ("Y", tr!("salin")),
            ("Esc", tr!("kembali")),
        ],
        Focus::Composer => &[
            ("Enter", tr!("kirim")),
            ("Ctrl+J", tr!("baris baru")),
            ("Ctrl+E", tr!("emoji")),
            ("Ctrl+O", tr!("lampiran")),
            ("Ctrl+X", tr!("polling, tombol")),
            ("↑", tr!("pilih pesan")),
            ("Ctrl+K", tr!("pindah chat")),
            ("F1", tr!("bantuan")),
        ],
    };
    hints(f, app, foot, keys);
}

fn welcome(f: &mut Frame, app: &App, area: Rect) {
    let t = app.theme();
    let mut v = logo(app, 99, area.height.saturating_sub(6));
    let key = |k: &str, what: &str| {
        Line::from(vec![
            Span::styled(k.to_string(), Style::new().fg(t.accent)),
            Span::styled(format!("  {what}"), Style::new().fg(t.dim)),
        ])
    };
    v.extend([Line::default(), Line::default()]);
    v.push(key("Enter", tr!("buka chat")));
    v.push(key("Ctrl+K", tr!("cari siapa saja")));
    v.push(key("Ctrl+T", tr!("ganti rasa kue")));
    centered(f, area, v);
}

fn initials(name: &str) -> String {
    let clean = name.trim_start_matches(['~', '+']);
    let mut words = clean
        .split_whitespace()
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()));
    let s: String = match (words.next(), words.next()) {
        (Some(a), Some(b)) => [a, b].iter().collect(),
        _ => clean
            .chars()
            .filter(|c| c.is_alphanumeric())
            .take(2)
            .collect(),
    };
    text::fit(&s.to_uppercase(), 2)
}

fn avatar(f: &mut Frame, app: &App, jid: &str, x: u16, y: u16, bg: Color) {
    let t = app.theme();
    let c = t.person(jid);
    let Color::Rgb(r, g, b) = c else { return };
    let light = u32::from(r) * 3 + u32::from(g) * 6 + u32::from(b) > 1300;
    let ink = if light {
        Color::Rgb(30, 18, 22)
    } else {
        Color::Rgb(255, 255, 255)
    };
    let s = format!("{:^4}", initials(&app.title(jid)));
    let buf = f.buffer_mut();
    buf.set_stringn(
        x,
        y,
        s,
        4,
        Style::new().fg(ink).bg(c).add_modifier(Modifier::BOLD),
    );
    buf.set_stringn(x, y + 1, "▝▀▀▘", 4, Style::new().fg(c).bg(bg));
}

fn sidebar(f: &mut Frame, app: &mut App, area: Rect) {
    let t = app.theme();
    f.render_widget(Block::new().style(t.on(t.panel)), area);
    let [head, search, tabs, list] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(3),
        Constraint::Length(2),
        Constraint::Fill(1),
    ])
    .areas(area);

    // Kepala: nama aplikasi dan keadaan sambungan.
    let dim = Style::new().fg(t.dim);
    let spin = SPINNER[frame_no(app) % 8];
    let state = match (&app.conn, app.sync) {
        _ if app.demo => Span::styled(format!("◆ {}", tr!("demo")), Style::new().fg(t.accent)),
        (Conn::Online, Some(p)) => Span::styled(tr!("{} riwayat {}%", spin, p), dim),
        (Conn::Online, None) => Span::styled(format!("● {}", tr!("tersambung")), dim),
        (Conn::Offline(_), _) => {
            Span::styled(format!("○ {}", tr!("terputus")), Style::new().fg(t.error))
        }
        _ => Span::styled(format!("{spin} {}", tr!("menyambung")), dim),
    };
    let row = Rect::new(head.x + 1, head.y + 1, head.width.saturating_sub(2), 1);
    let mut name = vec![
        Span::styled("ws", Style::new().fg(t.text).bold()),
        Span::styled("cake", Style::new().fg(t.accent).bold()),
    ];
    // Lebih dari satu akun: tampilkan yang aktif, dan pesan baru di akun lain.
    if app.accounts.len() > 1
        && let Some(a) = app.accounts.iter().find(|a| a.active)
    {
        let others: usize = app
            .accounts
            .iter()
            .filter(|a| !a.active)
            .map(|a| a.unread)
            .sum();
        let badge = if others > 0 {
            format!(" +{others}")
        } else {
            String::new()
        };
        let room = (row.width as usize).saturating_sub(10 + badge.len() + state.width());
        name.push(Span::styled(
            format!(" {} ▾", text::fit(&a.name, room)),
            dim,
        ));
        name.push(Span::styled(badge, Style::new().fg(t.accent).bold()));
    }
    let name = Line::from(name);
    let spot = Rect {
        width: (name.width() as u16).min(row.width),
        ..row
    };
    app.hits.push((spot, Hit::Open(Overlay::Accounts)));
    f.render_widget(Paragraph::new(name), row);
    f.render_widget(
        Paragraph::new(Line::from(state)).alignment(Alignment::Right),
        row,
    );

    // Kotak cari.
    let on = app.focus == Focus::Search;
    let b = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(if on { t.accent } else { t.raised }))
        .padding(Padding::horizontal(1));
    let inner = b.inner(search);
    f.render_widget(b, search);
    if on || !app.search.text.is_empty() {
        line_input(f, &app.search, inner, t.on(t.panel), on);
    } else {
        f.render_widget(
            Paragraph::new(Line::styled(tr!("Cari nama atau nomor"), dim)),
            inner,
        );
    }
    app.hits.push((search, Hit::Search));

    // Penyaring. Kalau sempit, jarak di kiri dan kanan labelnya dihilangkan.
    let unread = app
        .chats
        .iter()
        .filter(|c| c.unread > 0 && !c.archived)
        .count();
    let labels = Filter::ALL.map(|(filter, label)| {
        let label = match (filter, unread) {
            (Filter::Unread, 1..) => format!("{} {unread}", lang::get(label)),
            _ => lang::get(label).to_string(),
        };
        (filter, label)
    });
    let wide: usize = labels
        .iter()
        .map(|(_, l)| Span::raw(l.as_str()).width() + 3)
        .sum();
    let pad = if wide <= tabs.width as usize { " " } else { "" };
    let mut x = tabs.x + 1;
    for (filter, label) in labels {
        let label = format!("{pad}{label}{pad}");
        let w = Span::raw(label.as_str()).width() as u16;
        if x + w > tabs.right() {
            break;
        }
        let s = if app.filter == filter && app.search.text.is_empty() {
            Style::new().fg(t.on_accent).bg(t.accent)
        } else {
            Style::new().fg(t.dim).bg(t.raised)
        };
        f.buffer_mut().set_string(x, tabs.y, label, s);
        app.hits
            .push((Rect::new(x, tabs.y, w, 1), Hit::Filter(filter)));
        x += w + 1;
    }

    app.hits.push((list, Hit::ListArea));
    let chats: Vec<Chat> = app.visible().into_iter().cloned().collect();
    if chats.is_empty() {
        let msg = match (app.search.text.is_empty(), app.filter) {
            (false, _) => tr!("Tidak ada yang cocok."),
            (_, Filter::Unread) => tr!("Semua sudah dibaca."),
            (_, Filter::Archived) => tr!("Arsip kosong."),
            (_, Filter::Groups) => tr!("Belum ada grup."),
            _ => tr!("Belum ada chat.\nTekan N untuk memulai."),
        };
        let p = Paragraph::new(msg).alignment(Alignment::Center).style(dim);
        return f.render_widget(p, middle(list, list.width, 2));
    }
    let rows = (list.height / 2).max(1) as usize;
    let at = chats
        .iter()
        .position(|c| Some(&c.jid) == app.cursor.as_ref())
        .unwrap_or(0);
    let from = at
        .saturating_sub(rows / 2)
        .min(chats.len().saturating_sub(rows));
    for (i, c) in chats.iter().skip(from).take(rows).enumerate() {
        let r = Rect::new(list.x, list.y + i as u16 * 2, list.width, 2).intersection(list);
        if r.height == 2 {
            chat_row(f, app, c, r);
        }
    }
}

fn chat_row(f: &mut Frame, app: &mut App, c: &Chat, r: Rect) {
    let t = app.theme();
    let open = app.open.as_ref() == Some(&c.jid);
    let cursor = app.cursor.as_ref() == Some(&c.jid);
    let bg = if open || (cursor && app.focus != Focus::Composer) {
        t.raised
    } else {
        t.panel
    };
    f.render_widget(Block::new().style(t.on(bg)), r);
    if cursor && matches!(app.focus, Focus::List | Focus::Search) {
        for y in r.top()..r.bottom() {
            f.buffer_mut()
                .set_string(r.x, y, "▌", Style::new().fg(t.accent).bg(bg));
        }
    }
    avatar(f, app, &c.jid, r.x + 1, r.y, bg);
    let (x, w) = (r.x + 6, r.width.saturating_sub(7) as usize);
    let dim = Style::new().fg(t.dim).bg(bg);
    let hot = c.unread > 0 && !c.muted;

    let time = if c.ts > 0 { when(c.ts) } else { String::new() };
    let tw = Span::raw(time.as_str()).width();
    let name = text::fit(&app.title(&c.jid), w.saturating_sub(tw + 1));
    let weight = if c.unread > 0 {
        Modifier::BOLD
    } else {
        Modifier::empty()
    };
    f.buffer_mut()
        .set_string(x, r.y, name, t.on(bg).add_modifier(weight));
    let ts = if hot {
        Style::new().fg(t.accent).bg(bg)
    } else {
        dim
    };
    f.buffer_mut()
        .set_string(x + (w - tw.min(w)) as u16, r.y, time, ts);

    // Kanan bawah: senyap, sematan, jumlah belum dibaca.
    let mut badge = vec![];
    if c.muted {
        badge.push(Span::styled(" ⊘", dim));
    }
    if c.pinned {
        badge.push(Span::styled(" ★", dim));
    }
    if c.unread > 0 {
        let n = if c.unread > 99 {
            "99+".into()
        } else {
            c.unread.to_string()
        };
        let s = if c.muted {
            Style::new().fg(t.bg).bg(t.dim)
        } else {
            Style::new().fg(t.on_accent).bg(t.accent)
        };
        badge.push(Span::styled(" ", dim));
        badge.push(Span::styled(
            format!(" {n} "),
            s.add_modifier(Modifier::BOLD),
        ));
    }
    let badge = Line::from(badge);
    let bw = badge.width();
    let room = w.saturating_sub(bw + 1);
    let line = if let Some((who, what, _)) = app.activity.get(&c.jid) {
        let s = if c.is_group() {
            format!("{} {what}…", app.person(who))
        } else {
            format!("{what}…")
        };
        Line::styled(text::fit(&s, room), Style::new().fg(t.accent).bg(bg))
    } else if app.has_draft(&c.jid) {
        Line::styled(
            tr!("Draf tersimpan"),
            Style::new()
                .fg(t.accent)
                .bg(bg)
                .add_modifier(Modifier::ITALIC),
        )
    } else {
        let mut spans = vec![];
        if c.last_from_me && c.last_kind != Kind::Deleted {
            spans.push(ticks(c.last_status, t, t.dim));
            spans.push(Span::raw(" "));
        } else if c.is_group() && !c.last_sender.is_empty() && !c.last_from_me {
            let who = app.person(&c.last_sender);
            let who = who
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_start_matches('~');
            spans.push(Span::styled(format!("{}: ", text::fit(who, 12)), dim));
        }
        let used: usize = spans.iter().map(Span::width).sum();
        spans.push(Span::styled(
            text::fit(&text::strip(&c.last), room.saturating_sub(used)),
            dim,
        ));
        Line::from(spans)
    };
    f.buffer_mut().set_line(x, r.y + 1, &line, room as u16);
    f.buffer_mut()
        .set_line(x + (w - bw.min(w)) as u16, r.y + 1, &badge, bw as u16);
    app.hits.push((r, Hit::Chat(c.jid.clone())));
}

pub fn subtitle(app: &App, jid: &str) -> (String, bool) {
    if let Some((who, what, _)) = app.activity.get(jid) {
        let s = if is_group(jid) {
            tr!("{} sedang {}", app.person(who), what)
        } else {
            tr!("sedang {}", what)
        };
        let dots = ["", ".", "..", "..."][frame_no(app) / 2 % 4];
        return (format!("{s}{dots}"), true);
    }
    if app.blocked.contains(jid) {
        return (tr!("diblokir").into(), false);
    }
    if let Conn::Offline(why) = &app.conn {
        return (tr!("Terputus: {}", why), false);
    }
    if is_group(jid) {
        let n = app.group.as_ref().filter(|g| g.0 == jid).map(|g| g.2.len());
        return (
            n.map_or(tr!("grup · Ctrl+P untuk info").into(), |n| {
                tr!("grup · {} anggota", n)
            }),
            false,
        );
    }
    match app.presence.get(jid) {
        Some((true, _)) => (tr!("online").into(), true),
        Some((_, Some(ts))) => {
            let d = conversation::day(*ts).to_lowercase();
            (
                tr!("terakhir dilihat {} {}", d, local(*ts).format("%H:%M")),
                false,
            )
        }
        _ if jid.ends_with("@s.whatsapp.net") => (pretty_jid(jid), false),
        _ => (String::new(), false),
    }
}

fn chat(f: &mut Frame, app: &mut App, area: Rect, narrow: bool) {
    let t = app.theme();
    let Some(jid) = app.open.clone() else { return };
    let (rows, cur) = app.composer.layout(area.width.saturating_sub(6) as usize);
    let shown = rows
        .len()
        .clamp(1, 6)
        .min((area.height / 3).max(1) as usize);
    let banner = u16::from(!matches!(app.mode, Mode::New));
    let [head, body, note, compose] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Fill(1),
        Constraint::Length(banner),
        Constraint::Length(shown as u16 + 2),
    ])
    .areas(area);

    // Kepala chat.
    f.render_widget(Block::new().style(t.on(t.panel)), head);
    let mut x = head.x + 1;
    if narrow {
        f.buffer_mut()
            .set_string(x, head.y + 1, "‹", Style::new().fg(t.accent).bg(t.panel));
        app.hits.push((Rect::new(head.x, head.y, 3, 3), Hit::Back));
        x += 2;
    }
    // Avatar setinggi satu setengah baris, rata dengan dua baris teks.
    avatar(f, app, &jid, x, head.y + 1, t.panel);
    x += 5;
    let w = head.right().saturating_sub(x + 1) as usize;
    let name = text::fit(&app.title(&jid), w);
    f.buffer_mut().set_string(
        x,
        head.y + 1,
        name,
        t.on(t.panel).add_modifier(Modifier::BOLD),
    );
    let (sub, live) = subtitle(app, &jid);
    let s = Style::new()
        .fg(if live { t.accent } else { t.dim })
        .bg(t.panel);
    f.buffer_mut()
        .set_string(x, head.y + 2, text::fit(&sub, w), s);
    let info = Rect {
        x: x - 5,
        width: head.right() - x + 5,
        ..head
    };
    app.hits.push((info, Hit::Open(Overlay::Info)));

    if app.msgs.is_empty() {
        let p = Paragraph::new(tr!("Belum ada pesan di sini.\nMulai saja dari halo."));
        let p = p.alignment(Alignment::Center).style(Style::new().fg(t.dim));
        f.render_widget(p, middle(body, body.width, 2));
    } else {
        conversation::draw(f, app, body);
    }

    // Keterangan balas atau ubah.
    let label = match &app.mode {
        Mode::New => None,
        Mode::Reply(m) => Some((tr!("Balas"), app.person(&m.sender), m.summary())),
        Mode::Edit(m) => Some((tr!("Ubah"), tr!("pesan").into(), m.summary())),
    };
    if let Some((what, who, sum)) = label {
        let l = Line::from(vec![
            Span::styled(" ▎", Style::new().fg(t.accent)),
            Span::styled(format!("{what} "), Style::new().fg(t.accent)),
            Span::styled(who, Style::new().fg(t.accent).bold()),
            Span::styled(format!("  {sum}"), Style::new().fg(t.dim)),
        ]);
        f.render_widget(Paragraph::new(l), note);
    }

    // Kotak ketik.
    let on = app.focus == Focus::Composer && app.overlay.is_none();
    let b = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(if on { t.accent } else { t.raised }))
        .padding(Padding::horizontal(1));
    let inner = b.inner(compose);
    f.render_widget(b, compose);
    app.hits.push((compose, Hit::Composer));
    if app.composer.text.is_empty() {
        let hint = text::fit(tr!("Tulis pesan"), inner.width as usize);
        f.render_widget(
            Paragraph::new(Line::styled(hint, Style::new().fg(t.dim))),
            inner,
        );
    }
    let top = (cur.1 + 1).saturating_sub(shown);
    for (i, row) in rows
        .iter()
        .skip(top)
        .take(inner.height as usize)
        .enumerate()
    {
        f.buffer_mut()
            .set_string(inner.x, inner.y + i as u16, row, t.on(t.bg));
    }
    if on {
        f.set_cursor_position(Position::new(
            inner.x + cur.0 as u16,
            inner.y + (cur.1 - top) as u16,
        ));
    }
}

/// Kotak ketik satu baris yang ikut bergeser bersama kursornya.
pub fn line_input(f: &mut Frame, input: &Input, area: Rect, style: Style, cursor: bool) {
    let (rows, (x, y)) = input.layout(area.width.saturating_sub(1).max(2) as usize);
    f.buffer_mut()
        .set_stringn(area.x, area.y, &rows[y], area.width as usize, style);
    if cursor {
        f.set_cursor_position(Position::new(area.x + x as u16, area.y));
    }
}

fn toasts(f: &mut Frame, app: &App, area: Rect) {
    let t = app.theme();
    let mut y = area.y + 1;
    for toast in &app.toasts {
        let w = (area.width.saturating_sub(4)).min(52);
        let color = if toast.error { t.error } else { t.accent };
        let lines = text::plain(&toast.text, w as usize - 4, t.on(t.raised));
        let w = lines.iter().map(Line::width).max().unwrap_or(0) as u16 + 4;
        let r = Rect::new(area.right() - w - 1, y, w, lines.len() as u16).intersection(area);
        clear(f, r);
        f.render_widget(Block::new().style(t.on(t.raised)), r);
        for dy in 0..r.height {
            f.buffer_mut()
                .set_string(r.x, r.y + dy, "▌", Style::new().fg(color).bg(t.raised));
        }
        let inner = Rect {
            x: r.x + 2,
            width: r.width.saturating_sub(3),
            ..r
        };
        f.render_widget(Paragraph::new(lines), inner);
        y += r.height + 1;
        if y + 2 >= area.bottom() {
            break;
        }
    }
}
