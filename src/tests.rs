//! Uji aplikasi utuh: tekan tombol, lalu baca layarnya.

use crate::app::{App, Filter, Focus, Overlay, normalize_phone};
use crate::config::Config;
use crate::demo;
use crate::lang;
use crate::store::Store;
use crate::wa::{Cmd, Conn, Ev};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::{Terminal, backend::TestBackend};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

struct Rig {
    app: App,
    cmds: UnboundedReceiver<Cmd>,
    term: Terminal<TestBackend>,
}

impl Rig {
    fn new(w: u16, h: u16) -> Self {
        let store = Arc::new(Store::memory().unwrap());
        demo::seed(&store).unwrap();
        let (tx, cmds) = unbounded_channel();
        let cfg = Config {
            animations: false,
            ..Default::default()
        };
        let mut app = App::new(store, cfg, "/".into(), tx, true);
        app.backend(Ev::Conn(Conn::Online));
        Self {
            app,
            cmds,
            term: Terminal::new(TestBackend::new(w, h)).unwrap(),
        }
    }

    fn screen(&mut self) -> String {
        self.term
            .draw(|f| crate::ui::draw(f, &mut self.app))
            .unwrap();
        self.term.backend().to_string()
    }

    fn press(&mut self, code: KeyCode) {
        self.combo(code, KeyModifiers::NONE);
    }

    fn combo(&mut self, code: KeyCode, m: KeyModifiers) {
        self.app.input(Event::Key(KeyEvent::new(code, m)));
    }

    fn write(&mut self, s: &str) {
        s.chars().for_each(|c| self.press(KeyCode::Char(c)));
    }

    fn click(&mut self, needle: &str) {
        let screen = self.screen();
        let (y, line) = screen
            .lines()
            .enumerate()
            .find(|(_, l)| l.contains(needle))
            .expect(needle);
        // Baris keluaran diawali tanda kutip.
        let x = line[..line.find(needle).unwrap()].chars().count() - 1;
        self.app.input(Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: x as u16,
            row: y as u16,
            modifiers: KeyModifiers::NONE,
        }));
    }

    fn sent(&mut self) -> Vec<Cmd> {
        std::iter::from_fn(|| self.cmds.try_recv().ok()).collect()
    }
}

#[test]
fn opens_replies_and_sends() {
    let mut r = Rig::new(120, 40);
    assert!(r.screen().contains("Sari Wulandari"));
    r.press(KeyCode::Enter);
    let s = r.screen();
    assert!(
        s.contains("nota-kue.pdf") && s.contains("Tulis pesan"),
        "{s}"
    );
    r.press(KeyCode::Up);
    r.press(KeyCode::Char('r'));
    assert!(r.screen().contains("Balas Sari"));
    r.write("oke");
    r.sent();
    r.press(KeyCode::Enter);
    assert!(r.sent().iter().any(|c| matches!(c,
        Cmd::SendText { text, quote: Some(q), .. } if text == "oke" && q == "s9")));
    assert!(r.app.composer.text.is_empty());
}

#[test]
fn offline_keeps_the_text() {
    let mut r = Rig::new(120, 40);
    r.press(KeyCode::Enter);
    r.app.backend(Ev::Conn(Conn::Offline("uji".into())));
    r.write("jangan hilang");
    r.press(KeyCode::Enter);
    assert_eq!(r.app.composer.text, "jangan hilang");
    assert!(!r.sent().iter().any(|c| matches!(c, Cmd::SendText { .. })));
}

#[test]
fn drafts_stay_with_their_chat() {
    let mut r = Rig::new(120, 40);
    r.press(KeyCode::Enter);
    r.write("draf sari");
    r.press(KeyCode::Esc);
    r.press(KeyCode::Down);
    r.press(KeyCode::Enter);
    assert!(r.app.composer.text.is_empty());
    assert!(r.screen().contains("Draf tersimpan"));
    r.press(KeyCode::Esc);
    r.press(KeyCode::Up);
    r.press(KeyCode::Enter);
    assert_eq!(r.app.composer.text, "draf sari");
}

#[test]
fn search_filters_and_switcher() {
    let mut r = Rig::new(120, 40);
    r.press(KeyCode::Char('/'));
    r.write("ibu");
    assert!(!r.screen().contains("Sari"));
    r.press(KeyCode::Enter);
    assert!(r.screen().contains("jangan lupa makan siang"));
    r.press(KeyCode::Esc);
    r.press(KeyCode::Char('4'));
    assert_eq!(r.app.filter, Filter::Archived);
    assert!(r.screen().contains("Toko Kue Manis"));
    r.combo(KeyCode::Char('k'), KeyModifiers::CONTROL);
    r.write("piknik");
    r.press(KeyCode::Enter);
    assert_eq!(r.app.title(r.app.open.as_ref().unwrap()), "Piknik Minggu");
}

#[test]
fn mouse_opens_chat_and_message_menu() {
    let mut r = Rig::new(120, 40);
    r.click("Piknik Minggu");
    assert!(r.screen().contains("Pesan baru"));
    r.click("aku bawa kue");
    assert_eq!(r.app.selected.as_deref(), Some("p3"));
    r.click("aku bawa kue");
    assert!(matches!(r.app.overlay, Some(Overlay::Menu { .. })));
    r.click("Info pesan");
    assert!(r.screen().contains("Dibaca oleh"));
}

#[test]
fn delete_needs_confirmation() {
    let mut r = Rig::new(120, 40);
    r.press(KeyCode::Enter);
    r.press(KeyCode::Up);
    r.press(KeyCode::Up);
    r.press(KeyCode::Char('d'));
    assert!(r.screen().contains("untuk semua orang?"));
    r.sent();
    r.press(KeyCode::Enter);
    assert!(r.sent().is_empty(), "pilihan awal harus Batal");
    r.press(KeyCode::Char('d'));
    r.press(KeyCode::Down);
    r.press(KeyCode::Enter);
    assert!(matches!(&r.sent()[..], [Cmd::Revoke { id, .. }] if id == "s8"));
}

#[test]
fn same_reaction_twice_removes_it() {
    let mut r = Rig::new(120, 40);
    r.app.me = demo::ME.into();
    r.press(KeyCode::Enter);
    r.app.focus = Focus::Messages;
    r.app.selected = Some("s3".into());
    r.press(KeyCode::Char('e'));
    r.sent();
    r.press(KeyCode::Enter);
    assert!(matches!(&r.sent()[..], [Cmd::React { emoji, .. }] if emoji.is_empty()));
}

#[test]
fn login_shows_qr_then_code() {
    let mut r = Rig::new(120, 45);
    r.app.backend(Ev::Conn(Conn::Pairing));
    let until = Instant::now() + Duration::from_secs(60);
    let code = format!("2@{}", "kQ7/".repeat(58));
    r.app.backend(Ev::Qr { code, until });
    let s = r.screen();
    assert!(s.contains("Arahkan kamera") && s.contains("▀▀▀"), "{s}");
    r.press(KeyCode::Char('p'));
    r.write("0812 3456 7890");
    r.sent();
    r.press(KeyCode::Enter);
    assert!(matches!(&r.sent()[..], [Cmd::Pair(p)] if p == "6281234567890"));
    r.app.backend(Ev::PairCode {
        code: "ABCD1234".into(),
        until,
    });
    assert!(r.screen().contains("A B C D - 1 2 3 4"));
}

/// Layar apa pun ukurannya tidak boleh membuat aplikasi jatuh.
#[test]
fn survives_every_size() {
    let overlays = [
        None,
        Some(Overlay::Help),
        Some(Overlay::Switcher),
        Some(Overlay::Menu { id: "s8".into() }),
        Some(Overlay::Emoji { react: None }),
        Some(Overlay::Settings),
        Some(Overlay::Info),
        Some(Overlay::Find),
        Some(Overlay::NewChat),
        Some(Overlay::Readers { id: "s8".into() }),
        Some(Overlay::Confirm {
            question: "Yakin sekali?".into(),
        }),
    ];
    for (w, h) in [
        (1, 1),
        (30, 10),
        (34, 12),
        (60, 16),
        (76, 20),
        (80, 24),
        (200, 60),
    ] {
        let mut r = Rig::new(w, h);
        r.screen();
        r.press(KeyCode::Enter);
        r.write(&"kata panjang ".repeat(20));
        r.app.toast(
            "peringatan yang cukup panjang untuk dibungkus ke baris lain",
            true,
        );
        for o in &overlays {
            r.app.overlay = o.clone();
            r.screen();
        }
        r.app.overlay = None;
        for _ in 0..12 {
            r.press(KeyCode::Up);
            r.screen();
        }
        r.app.backend(Ev::Conn(Conn::Pairing));
        r.screen();
    }
}

#[test]
fn phone_numbers() {
    assert_eq!(normalize_phone("0812-3456-7890").unwrap(), "6281234567890");
    assert_eq!(normalize_phone("+1 (415) 555-0100").unwrap(), "14155550100");
    assert_eq!(
        normalize_phone("0044 20 7946 0958").unwrap(),
        "442079460958"
    );
    assert!(normalize_phone("123").is_none());
}

#[test]
fn open_chat_is_read_even_behind_an_overlay() {
    let mut r = Rig::new(120, 40);
    r.click("Dimas Kantor");
    r.combo(KeyCode::Char('e'), KeyModifiers::CONTROL);
    r.sent();
    let chat = r.app.open.clone().unwrap();
    r.app.store.batch(|t| t.bump_unread(&chat)).unwrap();
    r.app.reload();
    assert!(matches!(&r.sent()[..], [Cmd::MarkRead { chat: c, .. }] if *c == chat));
}

#[test]
fn login_survives_failures_and_expiry() {
    let mut r = Rig::new(120, 45);
    let (now, past) = (Instant::now(), Instant::now() - Duration::from_secs(6));
    r.app.backend(Ev::Conn(Conn::Pairing));
    r.app
        .backend(Ev::LinkFailed("WhatsApp menolak permintaan kode.".into()));
    r.app.toasts.clear();
    assert!(
        r.screen().contains("menolak permintaan"),
        "alasannya harus tetap terlihat"
    );
    // QR habis, tetapi kode nomor masih berlaku: jangan diganggu.
    r.app.backend(Ev::Qr {
        code: "2@x".into(),
        until: past,
    });
    r.app.backend(Ev::PairCode {
        code: "ABCD1234".into(),
        until: now + Duration::from_secs(60),
    });
    r.sent();
    r.app.tick();
    assert!(r.sent().is_empty());
    // Keduanya habis: minta sambungan baru, satu kali saja.
    r.app.pair = Some(("ABCD1234".into(), past));
    r.app.tick();
    r.app.tick();
    assert!(matches!(&r.sent()[..], [Cmd::Relink]));
    assert!(r.screen().contains("kedaluwarsa"));
}

#[test]
fn one_key_refreshes_qr_or_code() {
    let mut r = Rig::new(120, 45);
    let until = Instant::now() + Duration::from_secs(60);
    r.app.backend(Ev::Conn(Conn::Pairing));
    r.app.backend(Ev::Qr {
        code: "2@x".into(),
        until,
    });
    r.sent();
    r.press(KeyCode::Char('r'));
    r.press(KeyCode::Char('r'));
    assert!(
        matches!(&r.sent()[..], [Cmd::Relink]),
        "ditekan berkali-kali tetap satu permintaan"
    );
    assert!(r.screen().contains("Menyiapkan kode"));

    r.press(KeyCode::Char('p'));
    r.write("081234567890");
    r.press(KeyCode::Enter);
    r.app.backend(Ev::PairCode {
        code: "ABCD1234".into(),
        until,
    });
    assert!(matches!(&r.sent()[..], [Cmd::Pair(_)]));
    r.press(KeyCode::Char('r'));
    assert!(r.sent().is_empty(), "permintaan kode diberi jeda");
    assert!(r.screen().contains("sebelum minta kode lagi"));
    r.press(KeyCode::Esc);
    assert!(r.app.pair.is_none(), "Esc kembali ke QR");
}

#[test]
fn hidden_account_does_not_keep_asking_for_qr() {
    let mut r = Rig::new(120, 45);
    r.app.backend(Ev::Conn(Conn::Pairing));
    r.app.background();
    r.sent();
    r.app.backend(Ev::QrSpent);
    r.app.tick();
    assert!(r.sent().is_empty());
    r.app.foreground(true);
    r.app.tick();
    assert!(matches!(&r.sent()[..], [Cmd::Relink]));
}

#[test]
fn every_language_fits_every_window() {
    use crate::lab::Special;
    let windows = [
        Overlay::Help,
        Overlay::Settings,
        Overlay::Accounts,
        Overlay::Contacts,
        Overlay::Info,
        Overlay::Timer { chat: None },
        Overlay::Special,
        Overlay::Form {
            kind: Special::List,
        },
        Overlay::NewChat,
        Overlay::Emoji { react: None },
    ];
    for l in &lang::ALL {
        lang::set(l.id);
        for (w, h) in [(120, 40), (60, 24), (30, 10)] {
            let mut r = Rig::new(w, h);
            r.press(KeyCode::Enter);
            for o in &windows {
                r.app.show(o.clone());
                r.screen();
            }
        }
        // Beberapa label wajib muncul utuh, tidak terpotong, juga di panel tersempit.
        let mut r = Rig::new(90, 40);
        // TestBackend menulis spasi setelah huruf selebar dua kolom.
        let flat = |s: String| s.replace(' ', "");
        let has = |s: &str, k: &str| s.contains(&k.replace(' ', ""));
        let s = flat(r.screen());
        for k in [tr!("Semua"), tr!("Baru"), tr!("Grup"), tr!("Arsip")] {
            assert!(has(&s, k), "{}: {k}\n{s}", l.id);
        }
        r.app.show(Overlay::Settings);
        let s = flat(r.screen());
        for i in r.app.items() {
            assert!(
                has(&s, &i.label) && has(&s, &i.hint),
                "{}: {i:?}\n{s}",
                l.id
            );
        }
    }
}

#[test]
fn language_switches_from_settings() {
    let mut r = Rig::new(120, 40);
    r.press(KeyCode::F(2));
    r.press(KeyCode::Down);
    r.press(KeyCode::Enter);
    assert_eq!(r.app.cfg.language, "en");
    assert!(r.screen().contains("Settings") && r.screen().contains("English"));
}

#[test]
fn blocks_after_asking_and_unblocks_at_once() {
    let mut r = Rig::new(120, 40);
    r.press(KeyCode::Enter);
    let sari = r.app.open.clone().unwrap();
    r.combo(KeyCode::Char('p'), KeyModifiers::CONTROL);
    assert!(r.screen().contains("Salin nomor"));
    r.sent();
    r.press(KeyCode::Char('b'));
    assert!(r.screen().contains("Blokir Sari Wulandari?"));
    assert!(r.sent().is_empty(), "harus bertanya dulu");
    r.press(KeyCode::Down);
    r.press(KeyCode::Enter);
    assert!(matches!(&r.sent()[..], [Cmd::Block(j, true)] if *j == sari));
    r.app.store.batch(|t| t.set_blocked(&sari, true)).unwrap();
    r.app.reload();
    assert!(r.screen().contains("diblokir"));
    r.sent();
    // Tulisan ke kontak yang diblokir tidak terkirim dan tidak hilang.
    r.write("halo");
    r.sent();
    r.press(KeyCode::Enter);
    assert!(r.sent().is_empty());
    assert_eq!(r.app.composer.text, "halo");
    // Yang diblokir ada di urutan pertama daftar kontak.
    r.press(KeyCode::F(4));
    r.press(KeyCode::Enter);
    r.sent();
    r.press(KeyCode::Char('b'));
    assert!(matches!(&r.sent()[..], [Cmd::Block(j, false)] if *j == sari));
}

#[test]
fn buttons_stay_hidden_until_enabled() {
    let mut r = Rig::new(120, 40);
    r.press(KeyCode::Enter);
    r.write("Jadi datang?");
    r.combo(KeyCode::Char('x'), KeyModifiers::CONTROL);
    let s = r.screen();
    assert!(s.contains("Polling") && !s.contains("Tombol tautan"), "{s}");
    for _ in 0..2 {
        r.press(KeyCode::Down);
    }
    r.press(KeyCode::Enter);
    assert!(r.screen().contains("Pesan bertombol resminya"));
    r.press(KeyCode::Down);
    r.press(KeyCode::Enter);
    assert!(r.app.cfg.experimental);
    assert!(r.screen().contains("Tombol tautan"));
    for _ in 0..2 {
        r.press(KeyCode::Down);
    }
    r.press(KeyCode::Enter);
    assert!(
        r.screen().contains("Jadi datang?"),
        "tulisan jadi isi pesan"
    );
    r.press(KeyCode::Enter);
    r.press(KeyCode::Enter);
    r.sent();
    // Isian kosong ditolak dengan alasan, formulirnya tetap terbuka.
    r.press(KeyCode::Enter);
    assert!(r.sent().is_empty() && r.screen().contains("Tombol belum diisi."));
    r.write("Ya | Tidak");
    r.press(KeyCode::Enter);
    assert!(r.sent().iter().any(|c| matches!(c, Cmd::Special { .. })));
    assert!(r.app.overlay.is_none() && r.app.composer.text.is_empty());
}

#[test]
fn timer_window_marks_the_current_choice() {
    let mut r = Rig::new(120, 40);
    r.app.store.set_meta("timer", "604800").unwrap();
    r.app.reload();
    r.press(KeyCode::F(2));
    assert!(r.screen().contains("7 hari ›"));
    r.press(KeyCode::Esc);
    r.press(KeyCode::Enter);
    r.combo(KeyCode::Char('p'), KeyModifiers::CONTROL);
    r.press(KeyCode::Char('t'));
    assert!(r.screen().contains("● mati"));
    r.press(KeyCode::End);
    for _ in 0..4 {
        r.press(KeyCode::Down);
    }
    r.sent();
    r.press(KeyCode::Enter);
    assert!(matches!(
        &r.sent()[..],
        [Cmd::Timer {
            chat: Some(_),
            secs: 604_800
        }]
    ));
}

#[test]
fn wide_letters_do_not_cover_window_borders() {
    lang::set("zh");
    let mut r = Rig::new(112, 36);
    r.press(KeyCode::Enter);
    r.combo(KeyCode::Char('p'), KeyModifiers::CONTROL);
    r.screen();
    let b = r.term.backend().buffer();
    let mut borders = 0;
    for y in 0..36 {
        for x in 1..112 {
            if b[(x, y)].symbol() == "│" {
                borders += 1;
                let left = ratatui::text::Span::raw(b[(x - 1, y)].symbol()).width();
                assert!(left < 2, "kolom {x}, baris {y}");
            }
        }
    }
    assert!(borders > 10);
}
