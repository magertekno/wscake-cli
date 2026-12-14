//! Jendela di atas layar utama.

use super::{clear, conversation::local, line_input, middle, subtitle, text};
use crate::app::{App, EMOJI_COLS, Hit, Overlay};
use crate::lab::Special;
use crate::lang;
use crate::model::*;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Padding, Paragraph};

const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        mark!("Di mana saja"),
        &[
            ("Tab", mark!("pindah panel")),
            ("Ctrl+K", mark!("cari dan buka chat")),
            ("Ctrl+N", mark!("chat ke nomor baru")),
            ("Ctrl+T", mark!("ganti tema")),
            ("F2", mark!("pengaturan")),
            ("F3", mark!("akun: pindah, tambah, hapus")),
            ("F4", mark!("kontak: cari, simpan nama, blokir")),
            ("Alt+1…9", mark!("langsung ke akun itu")),
            ("F5", mark!("QR baru, atau sambung ulang")),
            ("Ctrl+Q", mark!("keluar dari wscake")),
        ],
    ),
    (
        mark!("Daftar chat"),
        &[
            ("↑ ↓ Enter", mark!("pilih dan buka")),
            ("/", mark!("cari")),
            ("1 2 3 4", mark!("semua, baru, grup, arsip")),
            ("P M A", mark!("sematkan, senyap, arsipkan")),
            ("I", mark!("info dan pengaturan kontak")),
        ],
    ),
    (
        mark!("Menulis"),
        &[
            ("Enter", mark!("kirim")),
            ("Ctrl+J", mark!("baris baru (juga Alt+Enter)")),
            ("Ctrl+E", mark!("emoji")),
            ("Ctrl+O", mark!("kirim berkas, tulisanmu jadi keterangan")),
            ("Ctrl+X", mark!("polling, acara, pesan bertombol")),
            ("Ctrl+F", mark!("cari di chat ini")),
            ("Ctrl+P", mark!("info kontak atau grup")),
            ("*a* _a_ ~a~", mark!("tebal, miring, coret")),
        ],
    ),
    (
        mark!("Pesan terpilih (↑ dari kotak ketik)"),
        &[
            ("Enter", mark!("semua tindakan")),
            ("R E F", mark!("balas, reaksi, teruskan")),
            ("O", mark!("buka foto, video, atau berkas")),
            ("Y", mark!("salin teks")),
            ("U D", mark!("ubah, hapus untuk semua")),
            ("S", mark!("kirim ulang yang gagal")),
            ("I", mark!("siapa yang sudah baca")),
        ],
    ),
];

/// Jendela kosong dengan judul; mengembalikan bagian dalamnya.
fn window(f: &mut Frame, app: &mut App, area: Rect, title: &str, w: u16, h: u16) -> Rect {
    let t = app.theme();
    let r = middle(
        area,
        w.min(area.width.saturating_sub(2)),
        h.min(area.height.saturating_sub(2)),
    );
    app.hits.push((area, Hit::MessageArea));
    app.hits.push((r, Hit::OverlayBody));
    clear(f, r);
    let b = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(t.accent).bg(t.panel))
        .title(Line::styled(
            format!(" {title} "),
            Style::new().fg(t.accent).bold(),
        ))
        .padding(Padding::horizontal(1))
        .style(t.on(t.panel));
    let inner = b.inner(r);
    f.render_widget(b, r);
    inner
}

fn scrolled(f: &mut Frame, app: &mut App, r: Rect, lines: Vec<Line<'static>>) {
    app.oscroll = app
        .oscroll
        .min(lines.len().saturating_sub(r.height as usize));
    f.render_widget(Paragraph::new(lines).scroll((app.oscroll as u16, 0)), r);
}

pub fn draw(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(o) = app.overlay.clone() else { return };
    let t = app.theme();
    let dim = Style::new().fg(t.dim);
    match &o {
        Overlay::Help => {
            let mut v = vec![];
            for (head, keys) in HELP {
                if !v.is_empty() {
                    v.push(Line::default());
                }
                v.push(Line::styled(
                    lang::get(head),
                    Style::new().fg(t.accent).bold(),
                ));
                for (k, what) in *keys {
                    let pad = 13usize.saturating_sub(Span::raw(*k).width());
                    v.push(Line::from(vec![
                        Span::styled(format!("{k}{}", " ".repeat(pad)), t.on(t.panel)),
                        Span::styled(lang::get(what), dim),
                    ]));
                }
            }
            let r = window(f, app, area, tr!("Bantuan"), 60, v.len() as u16 + 2);
            scrolled(f, app, r, v);
        }
        Overlay::Switcher => picker(f, app, area, tr!("Buka chat"), tr!("Nama atau nomor")),
        Overlay::Forward { .. } => picker(f, app, area, tr!("Teruskan ke"), tr!("Nama atau nomor")),
        Overlay::Attach => picker(f, app, area, tr!("Kirim berkas"), tr!("Lokasi berkas")),
        Overlay::Emoji { react } => {
            let title = if react.is_some() {
                tr!("Beri reaksi")
            } else {
                tr!("Emoji")
            };
            let r = window(f, app, area, title, EMOJI_COLS as u16 * 4 + 4, 14);
            let [q, _, grid] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Fill(1),
            ])
            .areas(r);
            query(f, app, q, tr!("Cari, misalnya: kue"));
            let items = app.items();
            if items.is_empty() {
                f.render_widget(
                    Paragraph::new(tr!("Tidak ada yang cocok.")).style(dim),
                    grid,
                );
            }
            let rows = grid.height.max(1) as usize;
            let from = (app.osel / EMOJI_COLS + 1).saturating_sub(rows);
            for (i, item) in items
                .iter()
                .enumerate()
                .skip(from * EMOJI_COLS)
                .take(rows * EMOJI_COLS)
            {
                let (x, y) = ((i % EMOJI_COLS) as u16 * 4, (i / EMOJI_COLS - from) as u16);
                let c = Rect::new(grid.x + x, grid.y + y, 4, 1).intersection(grid);
                if c.width < 4 {
                    continue;
                }
                let bg = if i == app.osel { t.accent } else { t.panel };
                f.render_widget(
                    Paragraph::new(format!(" {}", item.label)).style(t.on(bg)),
                    c,
                );
                app.hits.push((c, Hit::Item(i)));
            }
        }
        Overlay::Menu { .. } => {
            let n = app.items().len() as u16;
            let r = window(f, app, area, tr!("Pesan"), 32, n + 2);
            list(f, app, r);
        }
        Overlay::Accounts => {
            let n = app.items().len() as u16;
            let r = window(f, app, area, tr!("Akun"), 64, n + 4);
            let [rows, _, keys] = Layout::vertical([
                Constraint::Fill(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .areas(r);
            list(f, app, rows);
            let l = tr!("Enter pindah   N tambah   R ganti nama   D hapus");
            f.render_widget(Paragraph::new(Line::styled(l, dim)), keys);
        }
        Overlay::Rename { .. } => {
            let r = window(f, app, area, tr!("Nama akun"), 48, 5);
            let [q, _, about] = Layout::vertical([Constraint::Length(1); 3]).areas(r);
            query(f, app, q, tr!("Misalnya: Kerja"));
            let l = tr!("Hanya di wscake. Kosongkan untuk nama profil.");
            f.render_widget(Paragraph::new(Line::styled(l, dim)), about);
        }
        Overlay::Contacts => picker(
            f,
            app,
            area,
            tr!("Kontak dan blokir"),
            tr!("Nama atau nomor"),
        ),
        Overlay::Contact { jid } => contact(f, app, area, jid),
        Overlay::SaveContact { .. } => {
            let r = window(f, app, area, tr!("Simpan nama"), 48, 5);
            let [q, _, about] = Layout::vertical([Constraint::Length(1); 3]).areas(r);
            query(f, app, q, tr!("Nama kontak"));
            let l = text::fit(
                tr!("Ikut tersimpan di perangkat tertaut lain."),
                about.width as usize,
            );
            f.render_widget(Paragraph::new(Line::styled(l, dim)), about);
        }
        Overlay::Timer { chat } => {
            let n = app.items().len() as u16;
            let about = text::plain(
                if chat.is_some() {
                    tr!("Berlaku untuk pesan baru di chat ini, untuk semua pesertanya.")
                } else {
                    tr!("Dipakai otomatis di chat pribadi baru. Chat lama tidak berubah.")
                },
                44,
                dim,
            );
            let h = about.len() as u16;
            let r = window(f, app, area, tr!("Pesan sementara"), 50, n + h + 3);
            let [rows, text] =
                Layout::vertical([Constraint::Length(n + 1), Constraint::Fill(1)]).areas(r);
            list(f, app, Rect { height: n, ..rows }.intersection(rows));
            f.render_widget(Paragraph::new(about), text);
        }
        Overlay::Special => {
            let n = app.items().len() as u16;
            let r = window(f, app, area, tr!("Pesan khusus"), 50, n + 2);
            list(f, app, r);
        }
        Overlay::Form { kind } => form(f, app, area, *kind),
        Overlay::Settings => {
            let n = app.items().len() as u16;
            let r = window(f, app, area, tr!("Pengaturan"), 54, n + 2);
            list(f, app, r);
        }
        Overlay::Confirm { question } => {
            let lines = text::plain(question, 42, t.on(t.panel));
            let h = lines.len() as u16;
            let r = window(f, app, area, tr!("Yakin?"), 48, h + 5);
            let [q, rest] =
                Layout::vertical([Constraint::Length(h + 1), Constraint::Fill(1)]).areas(r);
            f.render_widget(Paragraph::new(lines), q);
            list(f, app, rest);
        }
        Overlay::NewChat | Overlay::Pair => {
            let pair = o == Overlay::Pair;
            let title = if pair {
                tr!("Tautkan dengan nomor")
            } else {
                tr!("Chat baru")
            };
            let r = window(f, app, area, title, 52, 6);
            let [q, _, a, b] = Layout::vertical([Constraint::Length(1); 4]).areas(r);
            query(f, app, q, "0812 3456 7890");
            let about = if pair {
                tr!("Pakai nomor WhatsApp di HP-mu.")
            } else {
                tr!("Nomor yang ingin kamu hubungi.")
            };
            f.render_widget(Paragraph::new(about).style(dim), a);
            f.render_widget(
                Paragraph::new(tr!("Di luar Indonesia, awali dengan +kode negara.")).style(dim),
                b,
            );
        }
        Overlay::Find => {
            // Di atas percakapan supaya hasilnya tetap terlihat.
            let top = Rect {
                height: 5.min(area.height),
                ..area
            };
            let r = window(f, app, top, tr!("Cari di chat ini"), 50, 3);
            query(f, app, r, tr!("Enter untuk hasil berikutnya"));
        }
        Overlay::Image => {
            let title = app.image.as_ref().map(|i| i.0.clone()).unwrap_or_default();
            let title = text::fit(&title, area.width.saturating_sub(10) as usize);
            let r = window(f, app, area, &title, area.width, area.height);
            if let Some((_, proto)) = &mut app.image {
                use ratatui_image::{Resize, StatefulImage};
                let size = proto.size_for(Resize::Scale(None), r.as_size());
                let at = middle(r, size.width, size.height);
                f.render_stateful_widget(
                    StatefulImage::default().resize(Resize::Scale(None)),
                    at,
                    proto,
                );
            }
        }
        Overlay::Info => info(f, app, area),
        Overlay::Readers { id } => {
            let Some(m) = app.message(id).cloned() else {
                return;
            };
            let mut v = vec![Line::from(text::fit(&m.summary(), 40)), Line::default()];
            v.push(Line::from(vec![
                Span::styled(format!("{}  ", tr!("Dikirim")), dim),
                Span::raw(local(m.ts).format("%d/%m/%Y %H:%M").to_string()),
            ]));
            let state = match m.status {
                Status::Read => tr!("sudah dibaca"),
                Status::Delivered => tr!("sudah sampai"),
                Status::Sent => tr!("baru sampai di server"),
                _ => tr!("belum terkirim"),
            };
            v.push(Line::from(vec![
                Span::styled(format!("{}  ", tr!("Status")), dim),
                Span::raw(state),
            ]));
            let readers = app.store.readers(&m.chat, &m.id);
            if !readers.is_empty() {
                v.extend([
                    Line::default(),
                    Line::styled(tr!("Dibaca oleh"), Style::new().fg(t.accent).bold()),
                ]);
                for (who, ts) in readers {
                    v.push(Line::from(vec![
                        Span::styled(local(ts).format("%d/%m %H:%M  ").to_string(), dim),
                        Span::raw(text::fit(&app.person(&who), 28)),
                    ]));
                }
            }
            let r = window(f, app, area, tr!("Info pesan"), 46, v.len() as u16 + 2);
            scrolled(f, app, r, v);
        }
    }
}

fn contact(f: &mut Frame, app: &mut App, area: Rect, jid: &str) {
    let t = app.theme();
    let dim = Style::new().fg(t.dim);
    let w = 46usize;
    let title = app.title(jid);
    let mut v = vec![Line::styled(
        text::fit(&title, w),
        Style::new().fg(t.person(jid)).bold(),
    )];
    let sub = subtitle(app, jid).0;
    if !sub.is_empty() && sub != title {
        v.push(Line::styled(text::fit(&sub, w), dim));
    }
    let phone = pretty_jid(jid);
    if jid.ends_with("@s.whatsapp.net") && phone != title && phone != sub {
        v.push(Line::styled(phone, dim));
    }
    v.push(Line::default());
    let (h, n) = (v.len() as u16, app.items().len() as u16);
    let r = window(f, app, area, tr!("Info kontak"), w as u16 + 4, h + n + 2);
    let [head, rest] = Layout::vertical([Constraint::Length(h), Constraint::Fill(1)]).areas(r);
    f.render_widget(Paragraph::new(v), head);
    list(f, app, rest);
}

/// Formulir pesan khusus, satu baris per isian.
fn form(f: &mut Frame, app: &mut App, area: Rect, kind: Special) {
    let t = app.theme();
    let fields = kind.fields();
    let n = fields.len() as u16;
    let r = window(f, app, area, kind.label(), 60, n * 3 + 3);
    for (i, (label, hint)) in fields.iter().enumerate() {
        let on = i == app.osel;
        let y = r.y + i as u16 * 3;
        let box_ = Rect::new(r.x, y, r.width, 3).intersection(r);
        if box_.height < 2 {
            break;
        }
        let color = if on { t.accent } else { t.dim };
        f.render_widget(
            Paragraph::new(Line::styled(*label, Style::new().fg(color))),
            Rect { height: 1, ..box_ },
        );
        let line = Rect::new(box_.x, y + 1, box_.width, 1);
        f.render_widget(Block::new().style(t.on(t.raised)), line);
        let inner = Rect {
            x: line.x + 1,
            width: line.width.saturating_sub(2),
            ..line
        };
        let input = &app.form[i];
        if input.text.is_empty() {
            let hint = text::fit(hint, inner.width as usize);
            f.render_widget(
                Paragraph::new(Line::styled(hint, Style::new().fg(t.dim).bg(t.raised))),
                inner,
            );
        }
        line_input(f, input, inner, t.on(t.raised), on);
        app.hits.push((box_, Hit::Item(i)));
    }
    let foot = Rect::new(r.x, r.y + n * 3, r.width, 1).intersection(r);
    let l = text::fit(
        tr!("Enter lanjut, lalu kirim di isian terakhir. Esc kembali."),
        foot.width as usize,
    );
    f.render_widget(
        Paragraph::new(Line::styled(l, Style::new().fg(t.dim))),
        foot,
    );
}

fn query(f: &mut Frame, app: &App, r: Rect, hint: &str) {
    let t = app.theme();
    f.buffer_mut()
        .set_string(r.x, r.y, "›", Style::new().fg(t.accent).bg(t.panel));
    let field = Rect {
        x: r.x + 2,
        width: r.width.saturating_sub(2),
        ..r
    };
    if app.oinput.text.is_empty() {
        let hint = Line::styled(
            text::fit(hint, field.width as usize),
            Style::new().fg(t.dim),
        );
        f.render_widget(Paragraph::new(hint), field);
    }
    line_input(f, &app.oinput, field, t.on(t.panel), true);
}

fn picker(f: &mut Frame, app: &mut App, area: Rect, title: &str, hint: &str) {
    let r = window(f, app, area, title, 56, 18);
    let [q, _, rest] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(r);
    query(f, app, q, hint);
    list(f, app, rest);
}

fn list(f: &mut Frame, app: &mut App, r: Rect) {
    let t = app.theme();
    let items = app.items();
    if items.is_empty() {
        let p = Paragraph::new(tr!("Tidak ada yang cocok.")).style(Style::new().fg(t.dim));
        return f.render_widget(p, r);
    }
    let rows = r.height.max(1) as usize;
    let from = (app.osel + 1).saturating_sub(rows);
    for (n, (i, item)) in items.iter().enumerate().skip(from).take(rows).enumerate() {
        let row = Rect::new(r.x, r.y + n as u16, r.width, 1).intersection(r);
        let on = i == app.osel;
        let bg = if on { t.raised } else { t.panel };
        f.render_widget(Block::new().style(t.on(bg)), row);
        let w = row.width as usize;
        let hint = Span::raw(item.hint.as_str()).width();
        let label = text::fit(&item.label, w.saturating_sub(hint + 3));
        let (mark, style) = if on {
            ("▌", t.on(bg).add_modifier(Modifier::BOLD))
        } else {
            (" ", t.on(bg))
        };
        let buf = f.buffer_mut();
        buf.set_string(row.x, row.y, mark, Style::new().fg(t.accent).bg(bg));
        buf.set_stringn(row.x + 1, row.y, label, w.saturating_sub(1), style);
        if hint + 1 < w {
            let x = row.right() - hint as u16 - 1;
            buf.set_string(x, row.y, &item.hint, Style::new().fg(t.dim).bg(bg));
        }
        app.hits.push((row, Hit::Item(i)));
    }
}

fn info(f: &mut Frame, app: &mut App, area: Rect) {
    let t = app.theme();
    let Some(jid) = app.open.clone() else { return };
    let dim = Style::new().fg(t.dim);
    let w = 46usize;
    let title = app.title(&jid);
    let mut v = vec![
        Line::styled(text::fit(&title, w), Style::new().fg(t.person(&jid)).bold()),
        Line::styled(text::fit(&subtitle(app, &jid).0, w), dim),
    ];
    let timer = crate::app::timer_label(app.store.ephemeral(&jid));
    v.push(Line::styled(tr!("Pesan sementara: {}", timer), dim));
    v.push(Line::styled(tr!("T ubah timer   X ekspor chat"), dim));
    {
        match app.group.as_ref().filter(|g| g.0 == jid) {
            None => v.push(Line::styled(tr!("Memuat anggota…"), dim)),
            Some((_, about, members)) => {
                if !about.is_empty() {
                    v.push(Line::default());
                    v.extend(text::rich(about, w, t.on(t.panel), t.read));
                }
                v.push(Line::default());
                let head = tr!("{} anggota", members.len());
                v.push(Line::styled(head, Style::new().fg(t.accent).bold()));
                for m in members {
                    let mut l = vec![
                        Span::styled("● ", Style::new().fg(t.person(&m.jid))),
                        Span::raw(text::fit(&app.person(&m.jid), w - 10)),
                    ];
                    if m.admin {
                        l.push(Span::styled(format!("  {}", tr!("admin")), dim));
                    }
                    v.push(Line::from(l));
                }
            }
        }
    }
    let r = window(
        f,
        app,
        area,
        tr!("Info grup"),
        w as u16 + 4,
        v.len() as u16 + 2,
    );
    scrolled(f, app, r, v);
}
