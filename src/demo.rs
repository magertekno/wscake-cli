//! Mode demo: akun karangan tanpa jaringan, untuk mencoba tampilan dan menguji.

use crate::extract::{self, Action};
use crate::model::*;
use crate::store::Store;
use crate::wa::{Cmd, Conn, Ev, Member};
use anyhow::Result;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use whatsapp_rust::proto_helpers::MessageBuilderExt;
use whatsapp_rust::protobuf::Message as _;
use whatsapp_rust::waproto::whatsapp as wa;

pub const ME: &str = "6280000000001@s.whatsapp.net";
const SHOP: &str = "6280000000007@s.whatsapp.net";
const SARI: &str = "6280000000002@s.whatsapp.net";
const BIMO: &str = "6280000000003@s.whatsapp.net";
const RANI: &str = "6280000000004@s.whatsapp.net";
const IBU: &str = "6280000000005@s.whatsapp.net";
const DIMAS: &str = "6280000000006@s.whatsapp.net";
const TOKO: &str = "6280000000007@s.whatsapp.net";
const PIKNIK: &str = "120000000000000001@g.us";
const RUST: &str = "120000000000000002@g.us";

fn msg(chat: &str, sender: &str, id: &str, ts: i64, text: &str) -> Msg {
    let from_me = sender == ME || sender == SHOP && chat != SHOP;
    Msg {
        chat: chat.into(),
        id: id.into(),
        sender: sender.into(),
        wire_chat: chat.into(),
        wire_sender: sender.into(),
        from_me,
        ts,
        text: text.into(),
        status: if from_me { Status::Read } else { Status::Sent },
        seen: true,
        raw: Some(wa::Message::text(text).encode_to_vec()),
        ..Default::default()
    }
}

/// Pemandangan senja buatan sendiri, supaya pratinjau foto ada isinya.
fn sunset(w: u32, h: u32) -> image::RgbImage {
    image::RgbImage::from_fn(w, h, |x, y| {
        let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
        let ridge = 0.62 + 0.10 * (fx * 7.0).sin() + 0.05 * (fx * 17.0 + 1.0).sin();
        let front = 0.80 + 0.06 * (fx * 5.0 + 2.0).sin();
        let sun = ((fx - 0.66) * w as f32 / h as f32).hypot(fy - 0.42);
        let c = if fy > front {
            [38.0, 26.0, 48.0]
        } else if fy > ridge {
            [96.0, 48.0, 84.0]
        } else if sun < 0.13 {
            [255.0, 236.0, 170.0]
        } else {
            let glow = (1.0 - sun).max(0.0);
            [
                150.0 + 105.0 * fy + 40.0 * glow,
                90.0 + 110.0 * fy,
                150.0 - 60.0 * fy,
            ]
        };
        image::Rgb(c.map(|v: f32| v.clamp(0.0, 255.0) as u8))
    })
}

fn jpeg(img: &image::RgbImage) -> Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Jpeg)?;
    Ok(out.into_inner())
}

pub fn seed(store: &Store) -> Result<()> {
    let now = chrono::Utc::now().timestamp();
    let ago = |min: i64| now - min * 60;
    let day = 24 * 60;
    let thumb = jpeg(&sunset(120, 80))?;
    store.set_meta("me", ME)?;
    store.batch(|t| {
        for (jid, name) in [
            (SARI, "Sari Wulandari"),
            (BIMO, "Bimo"),
            (RANI, "Rani Kos"),
            (IBU, "Ibu"),
            (DIMAS, "Dimas Kantor"),
            (TOKO, "Toko Kue Manis"),
        ] {
            t.contact(jid, Some(name), None)?;
        }
        t.name_chat(PIKNIK, "Piknik Minggu")?;
        t.name_chat(RUST, "Ngoding Rust")?;

        t.put(&msg(
            SARI,
            SARI,
            "s1",
            ago(day + 50),
            "kuenya jadi pesan yang stroberi?",
        ))?;
        t.put(&msg(
            SARI,
            ME,
            "s2",
            ago(day + 48),
            "jadi dong, yang *tiga lilin* ya",
        ))?;
        t.put(&msg(
            SARI,
            SARI,
            "s3",
            ago(day + 47),
            "sip, aku ambil besok sore",
        ))?;
        t.react(SARI, "s3", ME, "👍")?;
        let mut photo = msg(
            SARI,
            SARI,
            "s4",
            ago(38),
            "pemandangan dari depan tokonya, bagus banget",
        );
        (photo.kind, photo.detail, photo.thumb) = (Kind::Image, "184 KB".into(), Some(thumb));
        t.put(&photo)?;
        t.react(SARI, "s4", ME, "🧡")?;
        t.put(&msg(SARI, ME, "s5", ago(35), "wah langitnya!"))?;
        let mut doc = msg(SARI, SARI, "s6", ago(12), "");
        (doc.kind, doc.detail) = (Kind::Document, "nota-kue.pdf · 48 KB".into());
        t.put(&doc)?;
        let mut q = msg(
            SARI,
            SARI,
            "s7",
            ago(11),
            "ini notanya. Lilinnya tiga, sesuai pesanan 🍰",
        );
        q.quote = Some(Quote {
            id: "s2".into(),
            sender: ME.into(),
            text: "jadi dong, yang *tiga lilin* ya".into(),
        });
        t.put(&q)?;
        t.put(&msg(SARI, ME, "s8", ago(9), "mantap, makasih banyak ya"))?;
        t.put(&msg(
            SARI,
            SARI,
            "s9",
            ago(8),
            "sama-sama! nanti jam 5 aku antar ke rumah",
        ))?;

        let mut v = msg(PIKNIK, BIMO, "p1", ago(95), "");
        (v.kind, v.detail) = (Kind::Voice, "0:24".into());
        t.put(&v)?;
        let mut poll = msg(
            PIKNIK,
            RANI,
            "p2",
            ago(80),
            "Bawa apa?\n○ Tikar\n○ Gitar\n○ Kue",
        );
        poll.kind = Kind::Poll;
        t.put(&poll)?;
        t.put(&msg(PIKNIK, ME, "p3", ago(78), "aku bawa kue"))?;
        for who in [BIMO, RANI, SARI] {
            t.reader(PIKNIK, "p3", who, ago(70))?;
            t.react(PIKNIK, "p3", who, "🎉")?;
        }
        t.put(&msg(
            PIKNIK,
            RANI,
            "p4",
            ago(6),
            "kumpul jam 8 di gerbang timur ya",
        ))?;
        let mut late = msg(PIKNIK, BIMO, "p5", ago(5), "siap, aku yang bawa tikar");
        late.seen = false;
        t.put(&late)?;
        t.set_unread(PIKNIK, 1)?;

        t.put(&msg(IBU, IBU, "i1", ago(130), "jangan lupa makan siang"))?;
        t.put(&msg(IBU, ME, "i2", ago(128), "sudah, Bu. Pakai sayur kok"))?;
        for (i, text) in [
            "PR kamu sudah kubaca",
            "ada satu komentar kecil di `store.rs`",
        ]
        .iter()
        .enumerate()
        {
            let mut m = msg(DIMAS, DIMAS, &format!("d{i}"), ago(55 - i as i64), text);
            m.seen = false;
            t.put(&m)?;
        }
        t.set_unread(DIMAS, 2)?;
        t.put(&msg(
            RUST,
            DIMAS,
            "r1",
            ago(220),
            "ratatui 0.30 enak banget dipakai",
        ))?;
        t.put(&msg(
            RUST,
            BIMO,
            "r2",
            ago(215),
            "setuju, lihat https://ratatui.rs",
        ))?;
        t.put(&msg(
            RANI,
            RANI,
            "k1",
            ago(2 * day),
            "kunci kamar kutitip di satpam",
        ))?;
        t.put(&msg(
            TOKO,
            TOKO,
            "t1",
            ago(3 * day),
            "Pesanan stroberi sudah kami catat.",
        ))?;
        t.put(&msg(BIMO, ME, "b1", ago(4 * day), "besok main futsal?"))?;
        t.set_pinned(SARI, true)?;
        t.set_muted(RUST, -1)?;
        t.set_archived(TOKO, true)
    })
}

/// Akun kedua: toko kue, supaya pindah akun ada isinya.
pub fn seed_shop(store: &Store) -> Result<()> {
    let ago = |min: i64| chrono::Utc::now().timestamp() - min * 60;
    store.set_meta("me", SHOP)?;
    store.batch(|t| {
        for (jid, name) in [
            (ME, "Pelanggan Setia"),
            (SARI, "Sari Wulandari"),
            (DIMAS, "Pak Dimas"),
        ] {
            t.contact(jid, Some(name), None)?;
        }
        t.put(&msg(
            SARI,
            SARI,
            "o1",
            ago(90),
            "kue stroberi tiga lilin sudah siap?",
        ))?;
        t.put(&msg(
            SARI,
            SHOP,
            "o2",
            ago(88),
            "sudah, Kak. Bisa diambil sore ini",
        ))?;
        let mut m = msg(
            DIMAS,
            DIMAS,
            "o3",
            ago(15),
            "mau pesan 20 kue mangkuk untuk kantor",
        );
        m.seen = false;
        t.put(&m)?;
        t.set_unread(DIMAS, 1)
    })
}

/// Akun demo yang belum tertaut: QR palsu yang bisa diperbarui.
async fn login(ev: &UnboundedSender<Ev>, cmds: &mut UnboundedReceiver<Cmd>) {
    let mut n = 0;
    let qr = |n: u32| {
        let code = format!("wscake demo, bukan kode asli {n} {}", ". ".repeat(90));
        let _ = ev.send(Ev::Qr {
            code,
            until: Instant::now() + Duration::from_secs(60),
        });
    };
    let _ = ev.send(Ev::Conn(Conn::Pairing));
    qr(n);
    while let Some(cmd) = cmds.recv().await {
        n += 1;
        match cmd {
            Cmd::Quit | Cmd::Forget => break,
            Cmd::Relink => {
                tokio::time::sleep(Duration::from_millis(400)).await;
                qr(n);
            }
            Cmd::Pair(_) => {
                let until = Instant::now() + Duration::from_secs(60);
                let _ = ev.send(Ev::PairCode {
                    code: format!("DEMO{n:04}"),
                    until,
                });
            }
            _ => {}
        }
    }
    let _ = ev.send(Ev::Stopped);
}

#[derive(Clone)]
struct Demo {
    store: Arc<Store>,
    ev: UnboundedSender<Ev>,
}

impl Demo {
    fn send(&self, e: Ev) {
        let _ = self.ev.send(e);
    }

    fn dirty(&self, f: impl FnOnce(&crate::store::Tx) -> Result<()>) {
        if let Err(e) = self.store.batch(f) {
            self.send(Ev::Error(format!("{e:#}")));
        }
        self.send(Ev::Dirty);
    }

    /// Pura-pura terkirim, sampai, dibaca, lalu dibalas.
    async fn deliver(self, chat: String, m: Msg) {
        let id = m.id.clone();
        self.dirty(|t| t.put(&m).map(|_| ()));
        for (wait, s) in [
            (250, Status::Sent),
            (500, Status::Delivered),
            (700, Status::Read),
        ] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            self.dirty(|t| t.raise(&chat, &id, s));
        }
        let who = if is_group(&chat) {
            RANI.to_string()
        } else {
            chat.clone()
        };
        self.send(Ev::Activity {
            chat: chat.clone(),
            who: who.clone(),
            state: Some(tr!("mengetik")),
        });
        tokio::time::sleep(Duration::from_millis(1800)).await;
        self.send(Ev::Activity {
            chat: chat.clone(),
            who: who.clone(),
            state: None,
        });
        const REPLIES: [&str; 4] = [
            "oke, kedengarannya seru",
            "siap, aku catat ya",
            "haha bisa aja",
            "nanti kukabari lagi",
        ];
        let now = chrono::Utc::now().timestamp();
        let mut r = msg(
            &chat,
            &who,
            &format!("{id}-balas"),
            now,
            REPLIES[m.text.len() % 4],
        );
        r.seen = false;
        self.dirty(|t| {
            t.put(&r)?;
            t.bump_unread(&chat)
        });
        let title = self.store.name_of(&who);
        self.send(Ev::Incoming {
            chat,
            title,
            body: r.text,
        });
    }
}

pub async fn run(store: Arc<Store>, ev: UnboundedSender<Ev>, mut cmds: UnboundedReceiver<Cmd>) {
    let Some(me) = store.meta("me") else {
        return login(&ev, &mut cmds).await;
    };
    let me = me.as_str();
    let d = Demo { store, ev };
    d.send(Ev::Me {
        jid: me.into(),
        name: if me == SHOP {
            "Toko Kue Manis"
        } else {
            "Pribadi"
        }
        .into(),
    });
    d.send(Ev::Conn(Conn::Online));
    d.send(Ev::Presence {
        jid: SARI.into(),
        online: true,
        last_seen: None,
    });
    let mut n = 0;
    while let Some(cmd) = cmds.recv().await {
        n += 1;
        let now = chrono::Utc::now().timestamp();
        match cmd {
            Cmd::Quit | Cmd::Forget => break,
            Cmd::SendText { chat, text, quote } => {
                let mut m = msg(&chat, me, &format!("demo{n}"), now, &text);
                m.status = Status::Pending;
                m.quote = quote
                    .and_then(|q| d.store.message(&chat, &q))
                    .map(|q| Quote {
                        text: q.summary(),
                        sender: q.sender,
                        id: q.id,
                    });
                tokio::spawn(d.clone().deliver(chat, m));
            }
            Cmd::SendFile {
                chat,
                path,
                caption,
                ..
            } => {
                let mut m = msg(&chat, me, &format!("demo{n}"), now, &caption);
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                (m.kind, m.detail) = (Kind::Document, name.unwrap_or_default());
                m.status = Status::Pending;
                tokio::spawn(d.clone().deliver(chat, m));
            }
            Cmd::Edit { chat, id, text } => d.dirty(|t| t.edit(&chat, &id, me, &text)),
            Cmd::React { chat, id, emoji } => d.dirty(|t| t.react(&chat, &id, me, &emoji)),
            Cmd::Revoke { chat, id } => d.dirty(|t| t.revoke(&chat, &id, me)),
            Cmd::Forward { chat, id, to } => {
                let Some(old) = d.store.message(&chat, &id) else {
                    continue;
                };
                let mut m = msg(&to, me, &format!("demo{n}"), now, &old.text);
                (m.kind, m.detail, m.thumb, m.forwarded) = (old.kind, old.detail, old.thumb, true);
                d.dirty(|t| t.put(&m).map(|_| ()));
                d.send(Ev::Toast(tr!("Diteruskan ke {}", d.store.name_of(&to))));
            }
            Cmd::MarkRead { chat, .. } => d.dirty(|t| t.mark_seen(&chat)),
            Cmd::Pin(c, on) => d.dirty(|t| t.set_pinned(&c, on)),
            Cmd::Mute(c, on) => d.dirty(|t| t.set_muted(&c, if on { -1 } else { 0 })),
            Cmd::Archive(c, on) => d.dirty(|t| t.set_archived(&c, on)),
            Cmd::Download { chat, id } => {
                let Some(m) = d.store.message(&chat, &id) else {
                    continue;
                };
                if m.kind != Kind::Image {
                    d.send(Ev::Toast(tr!("Berkas demo tidak punya isi.").into()));
                    continue;
                }
                let path: PathBuf =
                    std::env::temp_dir().join(format!("wscake-demo-{}.png", std::process::id()));
                match sunset(960, 640).save(&path) {
                    Ok(()) => d.send(Ev::Downloaded(path)),
                    Err(e) => d.send(Ev::Error(tr!("Foto demo gagal dibuat: {}", e))),
                }
            }
            Cmd::GroupInfo(jid) => {
                let members = [(RANI, true), (me, false), (BIMO, false), (SARI, false)]
                    .map(|(j, admin)| Member {
                        jid: j.into(),
                        admin,
                    })
                    .to_vec();
                d.send(Ev::Group {
                    jid,
                    about: "Bawa bekal sendiri, sampah dibawa pulang.".into(),
                    members,
                });
            }
            Cmd::Find(phone) => {
                let jid = format!("{phone}@s.whatsapp.net");
                d.dirty(|t| {
                    t.name_chat(&jid, "")?;
                    t.set_time(&jid, now)
                });
                d.send(Ev::Opened(jid));
            }
            Cmd::Older(_) => d.send(Ev::Toast(tr!("Ini sudah awal percakapan.").into())),
            Cmd::Logout => d.send(Ev::Toast(tr!("Mode demo tidak punya akun.").into())),
            Cmd::Block(jid, on) => d.dirty(|t| t.set_blocked(&jid, on)),
            Cmd::SaveContact { jid, name } => d.dirty(|t| t.contact(&jid, Some(&name), None)),
            Cmd::Timer { chat, secs } => match chat {
                Some(c) => d.dirty(|t| t.set_ephemeral(&c, secs)),
                None => {
                    let _ = d.store.set_meta("timer", &secs.to_string());
                    d.send(Ev::Dirty);
                }
            },
            Cmd::Special { chat, message } => {
                if let Action::New(b) = extract::read(&message) {
                    let mut m = msg(&chat, me, &format!("demo{n}"), now, &b.text);
                    (m.kind, m.detail, m.status) = (b.kind, b.detail, Status::Pending);
                    tokio::spawn(d.clone().deliver(chat, m));
                }
            }
            Cmd::Pair(_)
            | Cmd::Blocklist
            | Cmd::Remote { .. }
            | Cmd::Relink
            | Cmd::Retry { .. }
            | Cmd::Typing { .. }
            | Cmd::Online(_)
            | Cmd::Watch(_) => {}
        }
    }
    let _ = std::fs::remove_file(
        std::env::temp_dir().join(format!("wscake-demo-{}.png", std::process::id())),
    );
    d.send(Ev::Stopped);
}

#[test]
fn demo_messages_decode() {
    let m = msg(SARI, SARI, "x", 1, "halo");
    let raw = wa::Message::decode_from_slice(&m.raw.unwrap()).unwrap();
    assert!(matches!(extract::read(&raw), Action::New(b) if b.text == "halo"));
}
