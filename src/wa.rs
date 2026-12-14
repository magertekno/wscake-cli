//! Jembatan ke whatsapp-rust. Tampilan mengirim [`Cmd`], dan menerima [`Ev`].

use crate::extract::{self, Action};
use crate::model::*;
use crate::store::{Store, Target, Tx};
use anyhow::{Context, Result, anyhow, bail};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use whatsapp_rust::download::{DownloadLimits, MediaType};
use whatsapp_rust::pair_code::{PairCodeOptions, PairCodeRejection};
use whatsapp_rust::prelude::{
    Bot, Client, EditRequest, Event, EventHandler, MessageInfo, SendOptions, SendRequest,
    SqliteStore,
};
use whatsapp_rust::proto_helpers::{MessageBuilderExt, MessageExt, build_quote_context_with_info};
use whatsapp_rust::protobuf::{Message as _, MessageField};
use whatsapp_rust::wacore::history_sync::HistorySyncStream;
use whatsapp_rust::wacore::stanza::groups::GroupNotificationAction;
use whatsapp_rust::wacore::store::DevicePropsOverride;
use whatsapp_rust::wacore::types::presence::ReceiptType;
use whatsapp_rust::waproto::whatsapp as wa;
use whatsapp_rust::{ChatActivity, Jid, MessageId, MessageRef, PresenceStatus, UploadOptions};

/// Berkas terbesar yang dikirim atau diunduh lewat aplikasi ini.
const MAX_FILE: u64 = 200 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum Cmd {
    Pair(String),
    /// Minta QR baru, atau sambungkan lagi sekarang juga.
    Relink,
    /// Keluarkan perangkat lalu berhenti; folder akunnya dihapus oleh pengelola akun.
    Forget,
    SendText {
        chat: String,
        text: String,
        quote: Option<String>,
    },
    SendFile {
        chat: String,
        path: PathBuf,
        caption: String,
        quote: Option<String>,
    },
    Retry {
        chat: String,
        id: String,
    },
    Edit {
        chat: String,
        id: String,
        text: String,
    },
    React {
        chat: String,
        id: String,
        emoji: String,
    },
    Revoke {
        chat: String,
        id: String,
    },
    Forward {
        chat: String,
        id: String,
        to: String,
    },
    MarkRead {
        chat: String,
        receipts: bool,
    },
    Typing {
        chat: String,
        on: bool,
    },
    Online(bool),
    Watch(String),
    Download {
        chat: String,
        id: String,
    },
    Older(String),
    Pin(String, bool),
    Mute(String, bool),
    Archive(String, bool),
    Find(String),
    GroupInfo(String),
    Block(String, bool),
    /// Ambil ulang daftar blokir dari server.
    Blocklist,
    SaveContact {
        jid: String,
        name: String,
    },
    /// Timer pesan sementara dalam detik; tanpa chat berarti bawaan akun.
    Timer {
        chat: Option<String>,
        secs: u32,
    },
    Special {
        chat: String,
        message: Box<wa::Message>,
    },
    /// Kiriman dari baris perintah. `to` bisa nama, nomor, atau "me".
    Remote {
        to: String,
        text: String,
        file: Option<PathBuf>,
        reply: UnboundedSender<Result<String, String>>,
    },
    Logout,
    Quit,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Conn {
    Connecting,
    /// Belum tertaut ke akun mana pun.
    Pairing,
    Online,
    Offline(String),
}

#[derive(Debug, Clone)]
pub struct Member {
    pub jid: String,
    pub admin: bool,
}

#[derive(Debug, Clone)]
pub enum Ev {
    Conn(Conn),
    Me {
        jid: String,
        name: String,
    },
    Qr {
        code: String,
        until: Instant,
    },
    PairCode {
        code: String,
        until: Instant,
    },
    /// Alasan penautan gagal, tetap tampil di layar login.
    LinkFailed(String),
    /// Jatah QR habis; koneksi menunggu sampai diminta lagi.
    QrSpent,
    Sync(u32),
    /// Data berubah; tampilan membaca ulang dari arsip.
    Dirty,
    Activity {
        chat: String,
        who: String,
        state: Option<&'static str>,
    },
    Presence {
        jid: String,
        online: bool,
        last_seen: Option<i64>,
    },
    Incoming {
        chat: String,
        title: String,
        body: String,
    },
    Opened(String),
    Downloaded(PathBuf),
    Group {
        jid: String,
        about: String,
        members: Vec<Member>,
    },
    Toast(String),
    Error(String),
    Stopped,
}

pub struct Paths {
    pub session: PathBuf,
    pub media: PathBuf,
}

struct Forward(UnboundedSender<Arc<Event>>);

impl EventHandler for Forward {
    // Dipanggil langsung di jalur protokol, jadi cukup meneruskan ke antrean.
    // Antrean ini tak berbatas supaya pesan tidak terbuang saat riwayat masuk deras.
    fn handle_event(&self, event: Arc<Event>) {
        let _ = self.0.send(event);
    }
}

enum Next {
    Quit,
    /// Sesi habis atau keluar: hapus kunci perangkat lalu tampilkan login lagi.
    Reset,
    /// Kode QR habis: sambungkan ulang dengan sesi yang sama.
    Restart,
    /// Sama, tetapi tunggu diminta, supaya akun yang tidak dilihat tidak menyambung terus.
    Idle,
}

#[derive(Clone)]
struct Ctx {
    client: Arc<Client>,
    store: Arc<Store>,
    ev: UnboundedSender<Ev>,
    media: PathBuf,
}

pub async fn run(
    store: Arc<Store>,
    paths: Paths,
    ev: UnboundedSender<Ev>,
    mut cmds: UnboundedReceiver<Cmd>,
) {
    loop {
        match session(&store, &paths, &ev, &mut cmds).await {
            Ok(Next::Quit) => break,
            Ok(Next::Restart) => {}
            Ok(Next::Idle) => {
                let _ = ev.send(Ev::QrSpent);
                if !wait_relink(&mut cmds, None).await {
                    break;
                }
            }
            Ok(Next::Reset) => {
                remove_session(&paths.session);
                if let Err(e) = store.wipe() {
                    let _ = ev.send(Ev::Error(tr!("Gagal membersihkan arsip: {}", e)));
                }
                let _ = ev.send(Ev::Dirty);
            }
            Err(e) => {
                let _ = ev.send(Ev::Conn(Conn::Offline(format!("{e:#}"))));
                if !wait_relink(&mut cmds, Some(Duration::from_secs(8))).await {
                    break;
                }
            }
        }
    }
    let _ = ev.send(Ev::Stopped);
}

/// Tunggu permintaan sambung ulang, atau habisnya waktu. `false` berarti harus berhenti.
async fn wait_relink(cmds: &mut UnboundedReceiver<Cmd>, limit: Option<Duration>) -> bool {
    let wait = tokio::time::sleep(limit.unwrap_or(Duration::MAX));
    tokio::pin!(wait);
    loop {
        tokio::select! {
            () = &mut wait => return true,
            c = cmds.recv() => match c {
                None | Some(Cmd::Quit | Cmd::Forget) => return false,
                Some(Cmd::Relink) => return true,
                Some(_) => {}
            },
        }
    }
}

/// Tanpa jaringan, server tidak bisa diberi tahu; jangan menunggu selamanya.
async fn log_out(client: &Arc<Client>) {
    match tokio::time::timeout(Duration::from_secs(8), client.logout()).await {
        Ok(report) => log::info!("keluar: {report:?}"),
        Err(_) => log::warn!("server tidak menjawab saat keluar"),
    }
}

fn remove_session(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut p = path.as_os_str().to_owned();
        p.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(p));
    }
}

async fn session(
    store: &Arc<Store>,
    paths: &Paths,
    ev: &UnboundedSender<Ev>,
    cmds: &mut UnboundedReceiver<Cmd>,
) -> Result<Next> {
    let _ = ev.send(Ev::Conn(Conn::Connecting));
    let db = paths
        .session
        .to_str()
        .context(tr!("lokasi data bukan UTF-8"))?;
    let (tx, mut events) = unbounded_channel();
    let bot = Bot::builder()
        .with_backend(SqliteStore::open(db).await.context(tr!("membuka sesi"))?)
        .with_device_props(DevicePropsOverride::new().with_os("wscake"))
        .with_event_handler(Forward(tx))
        .build()
        .await
        .context(tr!("menyiapkan koneksi"))?;
    crate::config::private(&paths.session);
    let client = bot.client();
    let ctx = Ctx {
        client: client.clone(),
        store: store.clone(),
        ev: ev.clone(),
        media: paths.media.clone(),
    };
    if client.pn().is_none() {
        let _ = ev.send(Ev::Conn(Conn::Pairing));
    }

    // Pengiriman lewat satu antrean supaya urutan pesan terjaga.
    let (out, mut outbox) = unbounded_channel::<Cmd>();
    let sender = {
        let ctx = ctx.clone();
        tokio::spawn(async move {
            while let Some(cmd) = outbox.recv().await {
                ctx.handle(cmd).await;
            }
        })
    };

    let mut handle = bot.spawn();
    let mut clock = tokio::time::interval(Duration::from_secs(30));
    let next = loop {
        tokio::select! {
            _ = clock.tick() => ctx.purge(),
            outcome = &mut handle => {
                sender.abort();
                // Peristiwa terakhir (mis. LoggedOut) bisa masih mengantre.
                while let Ok(e) = events.try_recv() {
                    if let Some(next) = ctx.event(&e).await { return Ok(next); }
                }
                bail!(tr!("koneksi berhenti ({})", format!("{:?}", outcome)));
            }
            Some(e) = events.recv() => {
                if let Some(next) = ctx.event(&e).await { break next; }
            }
            cmd = cmds.recv() => match cmd {
                None | Some(Cmd::Quit) => break Next::Quit,
                Some(Cmd::Relink) if client.pn().is_none() => break Next::Restart,
                // Tampilan hanya meminta ini saat terputus; lewati sisa jeda sambung ulang.
                Some(Cmd::Relink) => client.reconnect_immediately().await,
                Some(Cmd::Logout) => {
                    log_out(&client).await;
                    break Next::Reset;
                }
                Some(Cmd::Forget) => {
                    if client.pn().is_some() {
                        log_out(&client).await;
                    }
                    break Next::Quit;
                }
                Some(c @ (Cmd::SendText { .. } | Cmd::SendFile { .. } | Cmd::Retry { .. }
                    | Cmd::Forward { .. } | Cmd::Edit { .. } | Cmd::Special { .. }
                    | Cmd::Remote { .. })) => { let _ = out.send(c); }
                Some(c) => { let ctx = ctx.clone(); tokio::spawn(async move { ctx.handle(c).await }); }
            }
        }
    };
    sender.abort();
    match tokio::time::timeout(Duration::from_secs(10), handle.shutdown()).await {
        Ok(report) => log::info!("berhenti: {report:?}"),
        Err(_) => log::warn!("berhenti terlalu lama, dilewati"),
    }
    Ok(next)
}

fn bare(jid: &Jid) -> String {
    jid.to_non_ad().to_string()
}

fn bare_str(jid: &str) -> String {
    jid.parse::<Jid>()
        .map_or_else(|_| jid.to_owned(), |j| bare(&j))
}

/// Status, saluran, dan siaran bukan percakapan, jadi tidak masuk daftar chat.
fn is_chat(jid: &str) -> bool {
    ["@s.whatsapp.net", "@lid", "@g.us"]
        .iter()
        .any(|s| jid.ends_with(s))
}

impl Ctx {
    fn send(&self, e: Ev) {
        let _ = self.ev.send(e);
    }

    /// Pesan sementara yang habis waktunya hilang dari arsip, juga berkas unduhannya.
    fn purge(&self) {
        match self.store.purge(chrono::Utc::now().timestamp()) {
            Ok((0, _)) => {}
            Ok((_, files)) => {
                // Berkas yang kita kirim ada di luar folder media, dan bukan milik kita.
                for f in files
                    .iter()
                    .map(Path::new)
                    .filter(|f| f.starts_with(&self.media))
                {
                    let _ = std::fs::remove_file(f);
                }
                self.send(Ev::Dirty);
            }
            Err(e) => log::error!("pesan sementara: {e:#}"),
        }
    }

    fn me(&self) -> String {
        self.client.pn().map(|j| bare(&j)).unwrap_or_default()
    }

    /// Pelajari pasangan LID dan nomor dari tabel milik pustaka.
    async fn learn(&self, jid: &str) {
        if !jid.ends_with("@lid") || self.store.canon(jid) != jid {
            return;
        }
        let Ok(j) = jid.parse::<Jid>() else { return };
        if let Ok(Some(entry)) = self.client.get_lid_pn_entry(&j).await {
            let pn = format!("{}@s.whatsapp.net", entry.phone_number);
            self.write(|t| t.link(jid, &pn).map(|_| ()));
        }
    }

    fn write(&self, f: impl FnOnce(&Tx) -> Result<()>) {
        if let Err(e) = self.store.batch(f) {
            log::error!("arsip: {e:#}");
            self.send(Ev::Error(tr!("Gagal menyimpan ke arsip: {}", e)));
        }
    }

    // ---- Peristiwa dari WhatsApp ----

    async fn event(&self, e: &Event) -> Option<Next> {
        match e {
            Event::PairingQrCode(q) => {
                // Sambungan bisa sempat terputus; pastikan layar login tampil lagi.
                self.send(Ev::Conn(Conn::Pairing));
                self.send(Ev::Qr {
                    code: q.code.clone(),
                    until: Instant::now() + q.timeout,
                });
            }
            Event::PairingCode(c) => {
                self.send(Ev::PairCode {
                    code: c.code.clone(),
                    until: Instant::now() + c.timeout,
                });
            }
            Event::PairingCodeError(e) => {
                let mut text = pair_error(e.rejection, &e.error);
                if let Some(b) = e.backoff {
                    text.push(' ');
                    text.push_str(&tr!("Coba lagi {} detik lagi.", b.as_secs()));
                }
                self.send(Ev::LinkFailed(text));
            }
            Event::PairingCodeRefresh(_) => self.send(Ev::LinkFailed(
                tr!("Penautan tidak selesai di HP. Tekan P untuk meminta kode baru.").into(),
            )),
            Event::PairingQrCodesExhausted(x) if x.disconnected => return Some(Next::Idle),
            Event::PairSuccess(p) => {
                log::warn!("perangkat tertaut");
                // Arsip akun lain tidak boleh tercampur.
                let id = bare(&p.id);
                if self.store.meta("me").is_some_and(|m| m != id) {
                    let _ = self.store.wipe();
                }
                let _ = self.store.set_meta("me", &id);
                self.write(|t| t.link(&bare(&p.lid), &id).map(|_| ()));
                self.send(Ev::Conn(Conn::Connecting));
                self.send(Ev::Toast(tr!("Perangkat tertaut. Menyiapkan chat…").into()));
            }
            Event::PairError(e) => {
                log::error!("penautan: {}", e.error);
                self.send(Ev::LinkFailed(tr!("Gagal menautkan: {}", e.error)));
            }
            Event::QrScannedWithoutMultidevice(_) => {
                self.send(Ev::Error(
                    tr!("Perbarui WhatsApp di HP, lalu pindai lagi.").into(),
                ));
            }
            Event::Connected(_) => self.connected().await,
            // Saat login, biarkan layar login tetap tampil sambil menyambung ulang.
            Event::Disconnected(d) if self.client.pn().is_none() => {
                log::warn!("terputus saat login: {:?}", d.reason);
            }
            Event::Disconnected(d) => {
                self.send(Ev::Conn(if d.reason.is_clean_shutdown() {
                    Conn::Connecting
                } else {
                    Conn::Offline(tr!("menyambung ulang…").into())
                }));
            }
            Event::StreamReplaced(_) => {
                self.send(Ev::Conn(Conn::Offline(
                    tr!("sesi ini dibuka di tempat lain").into(),
                )));
            }
            Event::TemporaryBan(b) => self.send(Ev::Error(tr!(
                "Akun dibatasi sementara selama {} menit: {}",
                b.expire.as_secs() / 60,
                format!("{:?}", b.code)
            ))),
            Event::ClientOutdated(_) => {
                self.send(Ev::Error(
                    tr!("Versi ini ditolak WhatsApp. Perbarui wscake.").into(),
                ));
            }
            Event::LoggedOut(l) => {
                let msg = l
                    .logout_message
                    .as_ref()
                    .and_then(|m| m.subtext.clone().or_else(|| m.header.clone()))
                    .unwrap_or_else(|| tr!("Perangkat ini sudah dikeluarkan dari akunmu.").into());
                self.send(Ev::Error(clean_line(&msg)));
                return Some(Next::Reset);
            }
            Event::Messages(batch) => {
                for m in batch.iter() {
                    self.message(&m.message, &m.info, m.ephemeral_expiration)
                        .await;
                }
                self.send(Ev::Dirty);
            }
            Event::UndecryptableMessage(u) => {
                let mut m = self.base(&u.info).await;
                if is_chat(&m.chat) && !u.info.id.is_empty() {
                    m.kind = Kind::Unsupported;
                    self.write(|t| t.put(&m).map(|_| ()));
                    self.send(Ev::Dirty);
                }
            }
            Event::Receipt(r) => {
                let wire = bare(&r.source.chat);
                self.learn(&wire).await;
                let chat = self.store.canon(&wire);
                let who = self.store.canon(&bare(&r.source.sender));
                let (group, ts) = (is_group(&chat), r.timestamp.as_secs());
                self.write(|t| {
                    for id in &r.message_ids {
                        match r.r#type {
                            ReceiptType::Delivered => t.raise(&chat, id, Status::Delivered)?,
                            ReceiptType::Read | ReceiptType::Played => {
                                t.reader(&chat, id, &who, ts)?;
                                // Di grup, centang biru baru berarti kalau semua sudah baca,
                                // jadi kita tampilkan jumlah pembacanya saja.
                                let s = if group {
                                    Status::Delivered
                                } else {
                                    Status::Read
                                };
                                t.raise(&chat, id, s)?;
                            }
                            _ => {}
                        }
                    }
                    if matches!(r.r#type, ReceiptType::ReadSelf | ReceiptType::PlayedSelf) {
                        t.mark_seen(&chat)?;
                    }
                    Ok(())
                });
                self.send(Ev::Dirty);
            }
            Event::ServerAck(a) if a.class.as_deref() == Some("message") => {
                if let (Some(code), Some(from)) = (&a.error, &a.from) {
                    let chat = self.store.canon(&bare(from));
                    self.write(|t| t.set_status(&chat, &a.id, Status::Failed));
                    self.send(Ev::Error(tr!("Pesan ditolak server (kode {}).", code)));
                    self.send(Ev::Dirty);
                }
            }
            Event::ChatPresence(p) => {
                self.send(Ev::Activity {
                    chat: self.store.canon(&bare(&p.source.chat)),
                    who: self.store.canon(&bare(&p.source.sender)),
                    state: match p.state {
                        ChatActivity::Typing => Some(tr!("mengetik")),
                        ChatActivity::RecordingAudio => Some(tr!("merekam suara")),
                        _ => None,
                    },
                });
            }
            Event::Presence(p) => self.send(Ev::Presence {
                jid: self.store.canon(&bare(&p.from)),
                online: p.status == PresenceStatus::Available,
                last_seen: p.last_seen.map(|t| t.as_secs()),
            }),
            Event::HistorySync(h) => {
                let (bytes, max) = (h.compressed_bytes().clone(), h.decompressed_size() as u64);
                let (store, me) = (self.store.clone(), self.me());
                let done =
                    tokio::task::spawn_blocking(move || history(&store, &me, &bytes, max)).await;
                match done {
                    Ok(Ok(n)) => log::info!("riwayat: {n} percakapan"),
                    Ok(Err(e)) => log::error!("riwayat: {e:#}"),
                    Err(e) => log::error!("riwayat: {e}"),
                }
                if let Some(p) = h.progress() {
                    self.send(Ev::Sync(p));
                }
                self.send(Ev::Dirty);
            }
            Event::ContactUpdate(c) => {
                let jid = bare(&c.jid);
                let a = &c.action;
                let name = a
                    .full_name
                    .as_deref()
                    .or(a.first_name.as_deref())
                    .map(clean_line);
                self.write(|t| {
                    if let (Some(l), Some(p)) = (&a.lid_jid, &a.pn_jid) {
                        t.link(&bare_str(l), &bare_str(p))?;
                    } else if let Some(l) = &a.lid_jid {
                        t.link(&bare_str(l), &jid)?;
                    }
                    t.contact(&t.canon(&jid), name.as_deref(), None)
                });
                self.send(Ev::Dirty);
            }
            Event::GroupUpdate(g) => {
                if let GroupNotificationAction::Subject { subject, .. } = &*g.action {
                    self.write(|t| t.name_chat(&bare(&g.group_jid), &clean_line(subject)));
                    self.send(Ev::Dirty);
                }
            }
            Event::PinUpdate(u) => {
                self.flag(&u.jid, |t, c| {
                    t.set_pinned(c, u.action.pinned.unwrap_or(false))
                });
            }
            Event::ArchiveUpdate(u) => {
                self.flag(&u.jid, |t, c| {
                    t.set_archived(c, u.action.archived.unwrap_or(false))
                });
            }
            Event::MuteUpdate(u) => self.flag(&u.jid, |t, c| {
                let until = match (u.action.muted, u.action.mute_end_timestamp) {
                    (Some(true), Some(ms)) if ms > 0 => ms / 1000,
                    (Some(true), _) => -1,
                    _ => 0,
                };
                t.set_muted(c, until)
            }),
            Event::MarkChatAsReadUpdate(u) => self.flag(&u.jid, |t, c| {
                if u.action.read.unwrap_or(false) {
                    t.mark_seen(c)
                } else {
                    t.set_unread(c, 1)
                }
            }),
            Event::DeleteChatUpdate(u) => self.flag(&u.jid, |t, c| t.delete_chat(c)),
            Event::DisappearingModeChanged(d) => {
                let from = self.store.canon(&bare(&d.from));
                if from == self.me() {
                    let _ = self.store.set_meta("timer", &d.duration.to_string());
                    self.send(Ev::Dirty);
                }
            }
            Event::SelfPushNameUpdated(_) => self.send(Ev::Me {
                jid: self.me(),
                name: clean_line(&self.client.push_name()),
            }),
            Event::ClearChatUpdate(u) => self.flag(&u.jid, |t, c| t.clear_chat(c)),
            Event::DeleteMessageForMeUpdate(u) => {
                self.flag(&u.chat_jid, |t, c| t.remove(c, &u.message_id));
            }
            _ => {}
        }
        None
    }

    fn flag(&self, jid: &Jid, f: impl FnOnce(&Tx, &str) -> Result<()>) {
        let jid = bare(jid);
        self.write(|t| f(t, &t.canon(&jid)));
        self.send(Ev::Dirty);
    }

    async fn connected(&self) {
        let me = self.me();
        let _ = self.store.set_meta("me", &me);
        if let Some(lid) = self.client.lid() {
            self.write(|t| t.link(&bare(&lid), &me).map(|_| ()));
        }
        self.send(Ev::Me {
            jid: me,
            name: clean_line(&self.client.push_name()),
        });
        self.send(Ev::Conn(Conn::Online));
        let ctx = self.clone();
        tokio::spawn(async move {
            if let Err(e) = ctx.blocklist().await {
                log::warn!("daftar blokir: {e:#}");
            }
            if let Err(e) = ctx.read_timer().await {
                log::warn!("timer bawaan: {e:#}");
            }
            match ctx.client.groups().list_participating().await {
                Ok(groups) => ctx.write(|t| {
                    for g in &groups {
                        if !g.is_parent_group() {
                            let name = clean_line(g.subject.as_deref().unwrap_or(""));
                            t.name_chat(&bare(&g.id), &name)?;
                        }
                    }
                    Ok(())
                }),
                Err(e) => log::warn!("daftar grup: {e}"),
            }
            ctx.send(Ev::Dirty);
        });
    }

    async fn blocklist(&self) -> Result<()> {
        let list = self.client.blocking().get_blocklist().await?;
        let list: Vec<String> = list.iter().map(|b| bare(&b.jid)).collect();
        for jid in &list {
            self.learn(jid).await;
        }
        self.write(|t| {
            t.clear_blocked()?;
            list.iter()
                .try_for_each(|j| t.set_blocked(&t.canon(j), true))
        });
        Ok(())
    }

    /// Tanyakan timer bawaan akun kita sendiri, karena server tidak mengirimnya saat masuk.
    async fn read_timer(&self) -> Result<()> {
        use whatsapp_rust::usync::{
            UsyncContext, UsyncMode, UsyncOutcome, UsyncProtocol, UsyncProtocolKind,
            UsyncProtocolResult, UsyncQuery, UsyncUser,
        };
        let me = self.client.pn().context(tr!("belum tertaut"))?.to_non_ad();
        let query = UsyncQuery::new(
            UsyncMode::Query,
            UsyncContext::Interactive,
            vec![UsyncProtocol::DisappearingMode],
            vec![UsyncUser::from_jid(me)],
        )?;
        let found = self.client.query_usync(query).await?;
        let user = found.users.first().context("jawaban kosong")?;
        match user.protocol(UsyncProtocolKind::DisappearingMode) {
            Some(UsyncProtocolResult::DisappearingMode(UsyncOutcome::Value(v))) => self
                .store
                .set_meta("timer", &v.duration_seconds.to_string()),
            other => bail!("{other:?}"),
        }
    }

    /// Kerangka pesan dari metadata, tanpa isi.
    async fn base(&self, info: &MessageInfo) -> Msg {
        let s = &info.source;
        let (wire_chat, wire_sender) = (bare(&s.chat), bare(&s.sender));
        self.write(|t| {
            if let Some(alt) = &s.sender_alt {
                let alt = bare(alt);
                t.link(&wire_sender, &alt)?;
                t.link(&alt, &wire_sender)?;
            }
            if let Some(alt) = &s.recipient_alt {
                t.link(&wire_chat, &bare(alt))?;
            }
            Ok(())
        });
        self.learn(&wire_chat).await;
        self.learn(&wire_sender).await;
        Msg {
            chat: self.store.canon(&wire_chat),
            id: info.id.to_string(),
            sender: if s.is_from_me {
                self.me()
            } else {
                self.store.canon(&wire_sender)
            },
            wire_chat,
            wire_sender,
            from_me: s.is_from_me,
            ts: info.timestamp.as_secs(),
            status: Status::Sent,
            seen: s.is_from_me,
            ..Default::default()
        }
    }

    async fn message(&self, message: &wa::Message, info: &MessageInfo, ephemeral: Option<u32>) {
        if !is_chat(&bare(&info.source.chat)) {
            return;
        }
        let mut m = self.base(info).await;
        let push = clean_line(&info.push_name);
        if !m.from_me && !push.is_empty() {
            self.write(|t| t.contact(&m.sender, None, Some(&push)));
        }
        if let Some(secs) = ephemeral {
            self.write(|t| {
                t.name_chat(&m.chat, "")
                    .and_then(|_| t.set_ephemeral(&m.chat, secs))
            });
        }
        match extract::read(message) {
            Action::Ignore => {}
            Action::Keep { id } => self.write(|t| t.keep(&m.chat, &id)),
            Action::Ephemeral(secs) => self.write(|t| t.set_ephemeral(&m.chat, secs)),
            Action::React { id, emoji } => {
                self.write(|t| t.react(&m.chat, &id, &m.sender, &emoji));
            }
            Action::Edit { id, text } => {
                let text = self.name_mentions(message, text);
                self.write(|t| t.edit(&m.chat, &id, &m.sender, &text));
            }
            Action::Revoke { id } => self.write(|t| t.revoke(&m.chat, &id, &m.sender)),
            Action::New(body) => {
                for jid in extract::mentions(message) {
                    self.learn(&bare_str(&jid)).await;
                }
                fill(&mut m, *body, message);
                m.text = self.name_mentions(message, std::mem::take(&mut m.text));
                let mut fresh = false;
                self.write(|t| {
                    if let Some(q) = &mut m.quote {
                        q.sender = t.canon(&bare_str(&q.sender));
                    }
                    fresh = t.put(&m)?;
                    if fresh && !m.from_me {
                        t.bump_unread(&m.chat)?;
                    }
                    Ok(())
                });
                if fresh && !m.from_me && !self.store.is_muted(&m.chat) {
                    let who = self.store.name_of(&m.sender);
                    let body = m.summary();
                    let (title, body) = if is_group(&m.chat) {
                        (self.store.name_of(&m.chat), format!("{who}: {body}"))
                    } else {
                        (who, body)
                    };
                    self.send(Ev::Incoming {
                        chat: m.chat,
                        title,
                        body,
                    });
                }
            }
        }
    }

    fn name_mentions(&self, message: &wa::Message, mut text: String) -> String {
        for jid in extract::mentions(message) {
            let name = self.store.name_of(&bare_str(&jid));
            text = text.replace(&format!("@{}", user_part(&jid)), &format!("@{name}"));
        }
        text
    }

    // ---- Perintah dari tampilan ----

    async fn handle(&self, cmd: Cmd) {
        if let Err(e) = self.try_handle(cmd).await {
            log::error!("{e:#}");
            self.send(Ev::Error(format!("{e:#}")));
        }
        self.send(Ev::Dirty);
    }

    async fn try_handle(&self, cmd: Cmd) -> Result<()> {
        match cmd {
            Cmd::Pair(phone) => {
                self.client.cancel_pair_code().await;
                let o = PairCodeOptions {
                    phone_number: phone,
                    ..Default::default()
                };
                // Kegagalannya sudah dilaporkan lewat Event::PairingCodeError.
                if let Err(e) = self.client.pair_with_code(o).await {
                    log::warn!("kode tautan: {e}");
                }
            }
            Cmd::SendText { chat, text, quote } => {
                let message = match self.quote(&chat, quote.as_deref())? {
                    Some((ctx, _)) => wa::Message::text_with_context(&text, ctx),
                    None => wa::Message::text(&text),
                };
                self.deliver(&chat, message, None, None)
                    .await
                    .context(tr!("Pesan belum terkirim"))?;
            }
            Cmd::SendFile {
                chat,
                path,
                caption,
                quote,
            } => {
                self.send_file(&chat, &path, &caption, quote.as_deref())
                    .await
                    .with_context(|| tr!("Gagal mengirim {}", path.display()))?;
            }
            Cmd::Retry { chat, id } => {
                let m = self
                    .store
                    .message(&chat, &id)
                    .context(tr!("Pesan tidak ditemukan"))?;
                if m.status != Status::Failed {
                    return Ok(());
                }
                if let Some(raw) = &m.raw {
                    let message = wa::Message::decode_from_slice(raw)?;
                    // Kirim ulang dengan id yang sama supaya penerima tidak melihat dobel.
                    self.deliver(&chat, message, Some(id), None).await?;
                } else if let Some(file) = &m.file {
                    let quote = m.quote.as_ref().map(|q| q.id.clone());
                    self.write(|t| t.remove(&chat, &id));
                    self.send_file(&chat, Path::new(file), &m.text, quote.as_deref())
                        .await?;
                }
            }
            Cmd::Forward { chat, id, to } => {
                let message = self.original(&chat, &id)?;
                self.deliver(&to, message.prepare_for_forward(), None, None)
                    .await?;
                self.send(Ev::Toast(tr!("Diteruskan ke {}", self.store.name_of(&to))));
            }
            Cmd::Edit { chat, id, text } => {
                let (m, cj, sj) = self.target(&chat, &id)?;
                let target = MessageRef::new(&cj, MessageId::new(&id)?, Some(&sj), m.from_me)?;
                self.client
                    .edit_message(EditRequest::new(target, wa::Message::text(&text)))
                    .await
                    .context(tr!("Pesan tidak bisa diubah"))?;
                self.write(|t| t.edit(&chat, &id, &m.sender, &text));
            }
            Cmd::React { chat, id, emoji } => {
                let (m, cj, sj) = self.target(&chat, &id)?;
                let target = MessageRef::new(&cj, MessageId::new(&id)?, Some(&sj), m.from_me)?;
                self.client
                    .send_reaction(&target, &emoji)
                    .await
                    .context(tr!("Reaksi gagal"))?;
                self.write(|t| t.react(&chat, &id, &self.me(), &emoji));
            }
            Cmd::Revoke { chat, id } => {
                let (m, cj, sj) = self.target(&chat, &id)?;
                let target = MessageRef::new(&cj, MessageId::new(&id)?, Some(&sj), m.from_me)?;
                self.client
                    .revoke_message(&target)
                    .await
                    .context(tr!("Pesan tidak bisa dihapus"))?;
                self.write(|t| t.revoke(&chat, &id, &m.sender));
            }
            Cmd::MarkRead { chat, receipts } => {
                let unseen = self.store.unseen(&chat)?;
                self.store.mark_seen(&chat)?;
                if !receipts {
                    return Ok(());
                }
                let mut groups: Vec<((String, String), Vec<String>)> = vec![];
                for (c, s, id) in unseen {
                    let s = if is_group(&c) { s } else { String::new() };
                    match groups.iter_mut().find(|(k, _)| k.0 == c && k.1 == s) {
                        Some((_, ids)) => ids.push(id),
                        None => groups.push(((c, s), vec![id])),
                    }
                }
                for ((c, s), ids) in groups {
                    let cj: Jid = c.parse().map_err(|e| anyhow!("{e}"))?;
                    let sj: Option<Jid> = s.parse().ok();
                    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                    if let Err(e) = self.client.mark_as_read(&cj, sj.as_ref(), &ids).await {
                        log::warn!("tanda baca: {e}");
                    }
                }
            }
            Cmd::Typing { chat, on } => {
                let j = self.jid(&chat)?;
                let state = if on {
                    ChatActivity::Typing
                } else {
                    ChatActivity::Idle
                };
                let _ = self.client.chatstate().send(&j, state).await;
            }
            Cmd::Online(on) => {
                let state = if on {
                    PresenceStatus::Available
                } else {
                    PresenceStatus::Unavailable
                };
                let _ = self.client.presence().set(state).await;
            }
            Cmd::Watch(chat) => {
                if !is_group(&chat) {
                    let _ = self.client.presence().subscribe(self.jid(&chat)?).await;
                }
            }
            Cmd::Download { chat, id } => {
                let path = self
                    .download(&chat, &id)
                    .await
                    .context(tr!("Unduhan gagal"))?;
                self.send(Ev::Downloaded(path));
            }
            Cmd::Older(chat) => {
                let m = self
                    .store
                    .oldest(&chat)
                    .context(tr!("Belum ada pesan di chat ini"))?;
                let j: Jid = m.wire_chat.parse().map_err(|e| anyhow!("{e}"))?;
                self.client
                    .fetch_message_history(&j, &m.id, m.from_me, m.ts * 1000, 50)
                    .await
                    .context(tr!("HP tidak menjawab permintaan riwayat"))?;
                self.send(Ev::Toast(tr!("Meminta pesan lama dari HP…").into()));
            }
            Cmd::Pin(chat, on) => {
                let (a, j) = (self.client.chat_actions(), self.jid(&chat)?);
                if on {
                    a.pin_chat(&j).await
                } else {
                    a.unpin_chat(&j).await
                }
                .context(tr!("Sematan gagal disinkronkan"))?;
                self.write(|t| t.set_pinned(&chat, on));
            }
            Cmd::Mute(chat, on) => {
                let (a, j) = (self.client.chat_actions(), self.jid(&chat)?);
                if on {
                    a.mute_chat(&j).await
                } else {
                    a.unmute_chat(&j).await
                }
                .context(tr!("Senyap gagal disinkronkan"))?;
                self.write(|t| t.set_muted(&chat, if on { -1 } else { 0 }));
            }
            Cmd::Archive(chat, on) => {
                let (a, j) = (self.client.chat_actions(), self.jid(&chat)?);
                if on {
                    a.archive_chat(&j, None).await
                } else {
                    a.unarchive_chat(&j, None).await
                }
                .context(tr!("Arsip gagal disinkronkan"))?;
                self.write(|t| t.set_archived(&chat, on));
            }
            Cmd::Find(phone) => {
                let jid = self.lookup(&phone).await?;
                self.write(|t| {
                    t.name_chat(&jid, "")?;
                    t.set_time(&jid, chrono::Utc::now().timestamp())
                });
                self.send(Ev::Dirty);
                self.send(Ev::Opened(jid));
            }
            Cmd::GroupInfo(chat) => {
                let meta = self
                    .client
                    .groups()
                    .fetch_metadata(&self.jid(&chat)?)
                    .await
                    .context(tr!("Info grup tidak bisa dibaca"))?;
                let mut members = vec![];
                self.write(|t| {
                    for p in &meta.participants {
                        let jid = bare(&p.jid);
                        for alt in [&p.phone_number, &p.lid].into_iter().flatten() {
                            t.link(&jid, &bare(alt))?;
                            t.link(&bare(alt), &jid)?;
                        }
                        members.push(Member {
                            jid: t.canon(&jid),
                            admin: p.is_admin() || p.is_super_admin(),
                        });
                    }
                    Ok(())
                });
                members.sort_by_key(|m| !m.admin);
                let about = clean(meta.description.as_deref().unwrap_or(""));
                self.send(Ev::Group {
                    jid: chat,
                    about,
                    members,
                });
            }
            Cmd::Block(chat, on) => {
                let (b, j) = (self.client.blocking(), self.jid(&chat)?);
                if on {
                    b.block(&j).await
                } else {
                    b.unblock(&j).await
                }
                .context(tr!("Blokir tidak bisa diubah"))?;
                self.write(|t| t.set_blocked(&chat, on));
                let name = self.store.name_of(&chat);
                self.send(Ev::Toast(if on {
                    tr!("{} diblokir", name)
                } else {
                    tr!("Blokir {} dibuka", name)
                }));
            }
            Cmd::Blocklist => self
                .blocklist()
                .await
                .context(tr!("Daftar blokir tidak bisa dibaca"))?,
            Cmd::SaveContact { jid, name } => {
                // Ikut tersimpan di perangkat tertaut lain, tapi tidak di buku alamat HP.
                self.client
                    .chat_actions()
                    .save_contact(&self.jid(&jid)?, Some(name.clone()), None, false)
                    .await
                    .context(tr!("Kontak tidak tersimpan"))?;
                self.write(|t| t.contact(&jid, Some(&name), None));
                self.send(Ev::Toast(tr!("Kontak disimpan sebagai {}", name)));
            }
            Cmd::Timer { chat: None, secs } => {
                self.client
                    .set_default_disappearing_mode(secs)
                    .await
                    .context(tr!("Timer tidak bisa diubah"))?;
                self.store.set_meta("timer", &secs.to_string())?;
            }
            Cmd::Timer {
                chat: Some(chat),
                secs,
            } => {
                let j = self.jid(&chat)?;
                if is_group(&chat) {
                    self.client
                        .groups()
                        .set_ephemeral(&j, secs)
                        .await
                        .context(tr!("Timer tidak bisa diubah"))?;
                } else {
                    self.client
                        .set_chat_disappearing_timer(j, secs)
                        .await
                        .context(tr!("Timer tidak bisa diubah"))?;
                }
                self.write(|t| t.set_ephemeral(&chat, secs));
            }
            Cmd::Special { chat, message } => self
                .deliver(&chat, *message, None, None)
                .await
                .context(tr!("Pesan belum terkirim"))?,
            Cmd::Remote {
                to,
                text,
                file,
                reply,
            } => {
                let done = self.remote(&to, &text, file.as_deref()).await;
                let _ = reply.send(done.map_err(|e| format!("{e:#}")));
            }
            Cmd::Logout | Cmd::Quit | Cmd::Relink | Cmd::Forget => {}
        }
        Ok(())
    }

    /// Pastikan nomornya terdaftar, lalu kembalikan alamat yang dipakai di arsip.
    async fn lookup(&self, phone: &str) -> Result<String> {
        let found = self
            .client
            .contacts()
            .is_on_whatsapp(&[Jid::pn(phone)])
            .await
            .context(tr!("Nomor tidak bisa diperiksa"))?;
        let Some(r) = found.into_iter().find(|r| r.is_registered) else {
            bail!(tr!("+{} tidak terdaftar di WhatsApp", phone));
        };
        let mut jid = bare(r.pn_jid.as_ref().unwrap_or(&r.jid));
        self.write(|t| {
            if let Some(lid) = &r.lid {
                t.link(&bare(lid), &jid)?;
            }
            jid = t.canon(&jid);
            Ok(())
        });
        Ok(jid)
    }

    async fn remote(&self, to: &str, text: &str, file: Option<&Path>) -> Result<String> {
        let chat = match self.store.resolve(to)? {
            Target::Chat(jid) => jid,
            Target::Phone(p) => self.lookup(&p).await?,
        };
        if self.store.blocked()?.contains(&chat) {
            bail!(tr!("{} sedang kamu blokir.", self.store.name_of(&chat)));
        }
        match file {
            Some(f) => self.send_file(&chat, f, text, None).await?,
            None => {
                self.deliver(&chat, wa::Message::text(text), None, None)
                    .await?
            }
        }
        self.send(Ev::Dirty);
        Ok(self.store.name_of(&chat))
    }

    fn jid(&self, chat: &str) -> Result<Jid> {
        chat.parse()
            .map_err(|e| anyhow!(tr!("alamat {} tidak valid: {}", chat, e)))
    }

    fn target(&self, chat: &str, id: &str) -> Result<(Msg, Jid, Jid)> {
        let m = self
            .store
            .message(chat, id)
            .context(tr!("Pesan tidak ditemukan"))?;
        let (c, s) = (self.jid(&m.wire_chat)?, self.jid(&m.wire_sender)?);
        Ok((m, c, s))
    }

    fn original(&self, chat: &str, id: &str) -> Result<wa::Message> {
        let m = self
            .store
            .message(chat, id)
            .context(tr!("Pesan tidak ditemukan"))?;
        let raw = m.raw.context(tr!("Isi asli pesan ini tidak tersimpan"))?;
        Ok(wa::Message::decode_from_slice(&raw)?)
    }

    fn quote(&self, chat: &str, id: Option<&str>) -> Result<Option<(wa::ContextInfo, Quote)>> {
        let Some(id) = id else { return Ok(None) };
        let (m, cj, sj) = self.target(chat, id)?;
        let original = self.original(chat, id)?;
        let ctx = build_quote_context_with_info(id, &sj, &cj, &self.jid(chat)?, &original);
        let quote = Quote {
            id: id.into(),
            sender: m.sender.clone(),
            text: m.summary(),
        };
        Ok(Some((ctx, quote)))
    }

    /// Catat di arsip sebagai "menunggu", kirim, lalu perbarui statusnya.
    async fn deliver(
        &self,
        chat: &str,
        mut message: wa::Message,
        retry: Option<String>,
        file: Option<&Path>,
    ) -> Result<()> {
        let id = match retry {
            Some(id) => MessageId::new(id)?,
            None => MessageId::new(self.client.generate_message_id().as_str())?,
        };
        let key = id.to_string();
        let mut m = self.outgoing(chat, &key);
        let mut ephemeral = self.store.ephemeral(chat);
        if ephemeral == 0 && self.store.starts_with_default(chat) {
            ephemeral = self.store.default_timer();
            if ephemeral > 0 {
                begin_timer(&mut message, ephemeral, m.ts);
                self.write(|t| t.set_ephemeral(chat, ephemeral));
            }
        }
        if let Action::New(body) = extract::read(&message) {
            fill(&mut m, *body, &message);
        }
        if ephemeral > 0 {
            m.expires = m.ts + i64::from(ephemeral);
        }
        m.file = file.map(|f| f.display().to_string());
        self.write(|t| {
            if let Some(q) = &mut m.quote {
                q.sender = t.canon(&bare_str(&q.sender));
            }
            t.put(&m)?;
            t.set_status(chat, &key, Status::Pending)
        });
        self.send(Ev::Dirty);

        let mut options = SendOptions::default().with_message_id(id);
        if ephemeral > 0 {
            options = options.with_ephemeral_expiration(ephemeral);
        }
        let request = SendRequest::new(&self.jid(chat)?, message).with_options(options);
        match self.client.send(request).await {
            Ok(sent) => {
                // Simpan bentuk akhirnya, supaya bisa dikutip dan diteruskan dengan benar.
                let raw = sent.message.encode_to_vec();
                self.write(|t| {
                    t.set_raw(chat, &key, &raw)?;
                    t.raise(chat, &key, Status::Sent)
                });
                Ok(())
            }
            Err(e) => {
                self.write(|t| t.set_status(chat, &key, Status::Failed));
                Err(e.into())
            }
        }
    }

    fn outgoing(&self, chat: &str, id: &str) -> Msg {
        let me = self.me();
        Msg {
            chat: chat.into(),
            id: id.into(),
            sender: me.clone(),
            wire_chat: chat.into(),
            wire_sender: me,
            from_me: true,
            ts: chrono::Utc::now().timestamp(),
            seen: true,
            ..Default::default()
        }
    }

    async fn send_file(
        &self,
        chat: &str,
        path: &Path,
        caption: &str,
        quote: Option<&str>,
    ) -> Result<()> {
        let meta = tokio::fs::metadata(path).await?;
        if !meta.is_file() {
            bail!(tr!("bukan berkas"));
        }
        if meta.len() > MAX_FILE {
            bail!(tr!(
                "ukurannya {}, batasnya {}",
                human_size(meta.len()),
                human_size(MAX_FILE)
            ));
        }
        let context = self.quote(chat, quote)?.map(|(c, _)| c);
        let data = tokio::fs::read(path).await?;
        self.send(Ev::Toast(tr!("Mengunggah {}…", human_size(meta.len()))));
        let mime = mime_guess::from_path(path)
            .first_or_octet_stream()
            .to_string();
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(tr!("berkas"))
            .to_string();
        let (message, kind) = prepare(data.clone(), &mime, &name, caption).await;
        let up = self
            .client
            .upload(data, kind, UploadOptions::default())
            .await?;
        let mut message = message;
        macro_rules! attach {
            ($field:ident) => {
                message.$field.modify(|x| {
                    x.url = Some(up.url.clone());
                    x.direct_path = Some(up.direct_path.clone());
                    x.media_key = Some(up.media_key.to_vec());
                    x.file_sha256 = Some(up.file_sha256.to_vec());
                    x.file_enc_sha256 = Some(up.file_enc_sha256.to_vec());
                    x.file_length = Some(up.file_length);
                    x.media_key_timestamp = Some(up.media_key_timestamp);
                })
            };
        }
        if message.image_message.is_set() {
            attach!(image_message);
        } else if message.video_message.is_set() {
            attach!(video_message);
        } else if message.audio_message.is_set() {
            attach!(audio_message);
        } else {
            attach!(document_message);
        }
        if let Some(ctx) = context {
            message.set_context_info(ctx);
        }
        self.deliver(chat, message, None, Some(path)).await
    }

    async fn download(&self, chat: &str, id: &str) -> Result<PathBuf> {
        let m = self
            .store
            .message(chat, id)
            .context(tr!("Pesan tidak ditemukan"))?;
        if let Some(f) = m.file.as_deref().map(PathBuf::from).filter(|f| f.exists()) {
            return Ok(f);
        }
        let message = self.original(chat, id)?;
        let (media, ext) = extract::media(&message).context(tr!("Pesan ini tidak berisi media"))?;
        if media.file_length().is_some_and(|n| n > MAX_FILE) {
            bail!(tr!("berkasnya lebih besar dari {}", human_size(MAX_FILE)));
        }
        let name = message
            .get_base_message()
            .document_message
            .as_option()
            .and_then(|d| d.file_name.as_deref());
        let path = self.media.join(extract::safe_name(id, name, &ext));
        self.send(Ev::Toast(tr!("Mengunduh…").into()));
        let data = self
            .client
            .download(media, DownloadLimits::default())
            .await?;
        tokio::fs::write(&path, data).await?;
        self.store.set_file(chat, id, &path.display().to_string())?;
        Ok(path)
    }
}

fn pair_error(rejection: Option<PairCodeRejection>, error: &str) -> String {
    match rejection {
        // Server memakai kode yang sama untuk "terlalu sering" dan "isi tidak valid".
        Some(r) if r.is_throttled() => {
            tr!("WhatsApp menolak permintaan kode. Biasanya karena terlalu \
            sering meminta. Tunggu beberapa menit, atau pindai kode QR.")
            .into()
        }
        Some(PairCodeRejection::FeatureNotAvailable) => {
            tr!("Akun ini tidak bisa ditautkan dengan nomor. Pindai kode QR saja.").into()
        }
        _ => tr!("Kode tautan gagal: {}.", error),
    }
}

/// Pesan pertama di chat baru memberi tahu penerima bahwa timernya dari bawaan akun.
fn begin_timer(message: &mut wa::Message, secs: u32, now: i64) {
    use wa::disappearing_mode::{Initiator, Trigger};
    if !message.set_ephemeral_expiration(secs) {
        return;
    }
    let mut ctx = message.context_info().cloned().unwrap_or_default();
    let mut mode = wa::DisappearingMode::default();
    mode.initiator = Some(Initiator::INITIATED_BY_ME);
    mode.trigger = Some(Trigger::ACCOUNT_SETTING);
    ctx.disappearing_mode = MessageField::some(mode);
    ctx.ephemeral_setting_timestamp = Some(now);
    message.set_context_info(ctx);
}

fn fill(m: &mut Msg, body: extract::Body, message: &wa::Message) {
    m.kind = body.kind;
    m.text = body.text;
    m.detail = body.detail;
    m.thumb = body.thumb;
    m.quote = body.quote;
    m.forwarded = body.forwarded;
    if body.expiration > 0 {
        m.expires = m.ts + i64::from(body.expiration);
    }
    m.raw = Some(message.encode_to_vec());
}

/// Kerangka pesan media: gambar, video, dan audio sesuai jenisnya, sisanya dokumen.
async fn prepare(data: Vec<u8>, mime: &str, name: &str, caption: &str) -> (wa::Message, MediaType) {
    let mut m = wa::Message::default();
    let caption = (!caption.is_empty()).then(|| caption.to_string());
    if matches!(mime, "image/jpeg" | "image/png") {
        let pic = tokio::task::spawn_blocking(move || thumbnail(&data))
            .await
            .ok()
            .flatten();
        if let Some((w, h, thumb)) = pic {
            let mut i = wa::message::ImageMessage::default();
            (i.mimetype, i.caption) = (Some(mime.into()), caption);
            (i.width, i.height, i.jpeg_thumbnail) = (Some(w), Some(h), Some(thumb));
            m.image_message = MessageField::some(i);
            return (m, MediaType::Image);
        }
    } else if mime == "video/mp4" {
        let mut v = wa::message::VideoMessage::default();
        (v.mimetype, v.caption) = (Some(mime.into()), caption);
        m.video_message = MessageField::some(v);
        return (m, MediaType::Video);
    } else if matches!(mime, "audio/mpeg" | "audio/mp4" | "audio/m4a" | "audio/aac") {
        let mut a = wa::message::AudioMessage::default();
        a.mimetype = Some(mime.into());
        m.audio_message = MessageField::some(a);
        return (m, MediaType::Audio);
    }
    let mut d = wa::message::DocumentMessage::default();
    (d.mimetype, d.caption) = (Some(mime.into()), caption);
    (d.file_name, d.title) = (Some(name.into()), Some(name.into()));
    m.document_message = MessageField::some(d);
    (m, MediaType::Document)
}

fn thumbnail(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(data).ok()?;
    let (w, h) = (img.width(), img.height());
    let mut out = std::io::Cursor::new(vec![]);
    img.thumbnail(96, 96)
        .to_rgb8()
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .ok()?;
    Some((w, h, out.into_inner()))
}

/// Tulis satu potongan riwayat ke arsip, satu percakapan per transaksi.
fn history(store: &Store, me: &str, bytes: &[u8], max: u64) -> Result<usize> {
    let mut stream = HistorySyncStream::new(bytes, max.max(1));
    let mut count = 0;
    while let Some(conv) = stream.next_conversation()? {
        let wire = bare_str(&conv.id);
        if !is_chat(&wire) {
            continue;
        }
        count += 1;
        store.batch(|t| conversation(t, me, &wire, &conv))?;
    }
    let rest = stream.remainder()?;
    store.batch(|t| {
        for p in &rest.phone_number_to_lid_mappings {
            if let (Some(pn), Some(lid)) = (&p.pn_jid, &p.lid_jid) {
                t.link(&bare_str(lid), &bare_str(pn))?;
            }
        }
        for p in &rest.pushnames {
            if let (Some(id), Some(name)) = (&p.id, &p.pushname) {
                t.contact(&t.canon(&bare_str(id)), None, Some(&clean_line(name)))?;
            }
        }
        Ok(())
    })?;
    Ok(count)
}

fn conversation(t: &Tx, me: &str, wire: &str, conv: &wa::Conversation) -> Result<()> {
    if let Some(pn) = &conv.pn_jid {
        t.link(wire, &bare_str(pn))?;
    }
    if let Some(lid) = &conv.lid_jid {
        t.link(&bare_str(lid), wire)?;
    }
    let chat = t.canon(wire);
    // Riwayat susulan tidak boleh menghidupkan lagi penanda yang sudah dibaca.
    let known = t.exists(&chat)?;
    let name = conv
        .name
        .as_deref()
        .or(conv.display_name.as_deref())
        .unwrap_or("");
    if is_group(&chat) {
        t.name_chat(&chat, &clean_line(name))?;
    } else {
        t.name_chat(&chat, "")?;
        if !name.is_empty() {
            t.contact(&chat, Some(&clean_line(name)), None)?;
        }
    }
    if let Some(ts) = conv.conversation_timestamp {
        t.set_time(&chat, ts as i64)?;
    }
    if let Some(secs) = conv.ephemeral_expiration {
        t.set_ephemeral(&chat, secs)?;
    }
    let unread = if known {
        0
    } else {
        conv.unread_count.unwrap_or(0) as usize
    };
    if !known {
        t.set_pinned(&chat, conv.pinned.unwrap_or(0) > 0)?;
        t.set_archived(&chat, conv.archived.unwrap_or(false))?;
        t.set_muted(&chat, conv.mute_end_time.map_or(0, |v| v as i64))?;
        t.set_unread(&chat, unread as i64)?;
    }

    let mut incoming = 0;
    // Riwayat datang dari yang terbaru; reaksi dan suntingan dipasang setelah pesannya ada.
    let (mut fresh, mut later) = (vec![], vec![]);
    for item in &conv.messages {
        let Some(w) = item.message.as_option() else {
            continue;
        };
        let (Some(key), Some(message)) = (w.key.as_option(), w.message.as_option()) else {
            continue;
        };
        let Some(id) = key.id.clone() else { continue };
        let from_me = key.from_me.unwrap_or(false);
        let wire_sender = if from_me {
            me.to_string()
        } else {
            let p = w.participant.as_deref().or(key.participant.as_deref());
            p.map_or_else(|| wire.to_string(), bare_str)
        };
        let sender = t.canon(&wire_sender);
        if let Some(push) = w.push_name.as_deref().filter(|p| !from_me && !p.is_empty()) {
            t.contact(&sender, None, Some(&clean_line(push)))?;
        }
        let mut m = Msg {
            chat: chat.clone(),
            id,
            sender,
            wire_chat: wire.into(),
            wire_sender,
            from_me,
            ts: w.message_timestamp.unwrap_or(0) as i64,
            status: match w.status.map(|s| s as i32) {
                Some(0) => Status::Failed,
                Some(3) => Status::Delivered,
                Some(4..) => Status::Read,
                _ => Status::Sent,
            },
            seen: from_me || incoming >= unread,
            ..Default::default()
        };
        match extract::read(message) {
            Action::New(body) => {
                incoming += usize::from(!from_me);
                fill(&mut m, *body, message);
                if let Some(q) = &mut m.quote {
                    q.sender = t.canon(&bare_str(&q.sender));
                }
                for r in &w.reactions {
                    let Some(k) = r.key.as_option() else { continue };
                    let who = if k.from_me.unwrap_or(false) {
                        me.to_string()
                    } else {
                        let p = k.participant.as_deref().or(k.remote_jid.as_deref());
                        t.canon(&bare_str(p.unwrap_or(wire)))
                    };
                    let emoji = clean_line(r.text.as_deref().unwrap_or(""));
                    t.react(&chat, &m.id, &who, &emoji)?;
                }
                fresh.push(m);
            }
            other => later.push((other, m.sender)),
        }
    }
    // Dari yang terlama, supaya pesan di detik yang sama tetap berurutan.
    let now = chrono::Utc::now().timestamp();
    for m in fresh
        .iter()
        .rev()
        .filter(|m| m.expires == 0 || m.expires > now)
    {
        t.put(m)?;
    }
    for (action, sender) in later.into_iter().rev() {
        match action {
            Action::React { id, emoji } => t.react(&chat, &id, &sender, &emoji)?,
            Action::Edit { id, text } => t.edit(&chat, &id, &sender, &text)?,
            Action::Revoke { id } => t.revoke(&chat, &id, &sender)?,
            Action::Keep { id } => t.keep(&chat, &id)?,
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web(id: &str, ts: u64, from_me: bool, m: wa::Message) -> wa::HistorySyncMsg {
        let mut key = wa::MessageKey::default();
        (key.id, key.from_me) = (Some(id.into()), Some(from_me));
        let mut w = wa::WebMessageInfo::default();
        w.key = MessageField::some(key);
        w.message = MessageField::some(m);
        w.message_timestamp = Some(ts);
        let mut h = wa::HistorySyncMsg::default();
        h.message = MessageField::some(w);
        h
    }

    #[test]
    fn history_lands_in_phone_number_chat() {
        let store = Store::memory().unwrap();
        let mut c = wa::Conversation::default();
        c.id = "77@lid".into();
        c.pn_jid = Some("6281@s.whatsapp.net".into());
        c.name = Some("Sari".into());
        c.unread_count = Some(1);
        c.messages = vec![
            web("3", 30, false, wa::Message::text("baru")),
            web("2", 30, true, wa::Message::text("balas")),
            web("1", 10, false, wa::Message::text("lama")),
        ];
        let save = || {
            store
                .batch(|t| conversation(t, "62@s.whatsapp.net", "77@lid", &c))
                .unwrap()
        };
        save();
        let chat = "6281@s.whatsapp.net";
        let ids: Vec<_> = store
            .messages(chat, 10)
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, ["1", "2", "3"], "detik yang sama tetap berurutan");
        assert_eq!(
            store.unseen(chat).unwrap(),
            [("77@lid".into(), "77@lid".into(), "3".into())]
        );
        assert_eq!(store.name_of("77@lid"), "Sari");
        // Potongan susulan tidak mengembalikan angka belum dibaca.
        store.mark_seen(chat).unwrap();
        save();
        assert_eq!(store.chats().unwrap()[0].unread, 0);
    }

    #[test]
    fn only_conversations_are_listed() {
        assert!(is_chat("1@lid") && is_chat("1@g.us"));
        assert!(!is_chat("status@broadcast") && !is_chat("1@newsletter"));
    }

    #[tokio::test]
    async fn picks_media_kind() {
        let (m, k) = prepare(vec![1, 2], "image/png", "rusak.png", "").await;
        assert!(
            matches!(k, MediaType::Document),
            "gambar rusak dikirim sebagai dokumen"
        );
        assert!(m.document_message.is_set());
        let mut png = std::io::Cursor::new(vec![]);
        image::RgbImage::new(200, 100)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let (m, k) = prepare(png.into_inner(), "image/png", "a.png", "hai").await;
        assert!(matches!(k, MediaType::Image));
        let i = m.image_message.as_option().unwrap();
        assert_eq!((i.width, i.caption.as_deref()), (Some(200), Some("hai")));
        assert!(i.jpeg_thumbnail.is_some());
    }

    #[test]
    fn first_message_announces_the_account_timer() {
        let mut m = wa::Message::text("halo");
        begin_timer(&mut m, 604_800, 50);
        let ctx = m.context_info().unwrap();
        assert_eq!(ctx.expiration, Some(604_800));
        let mode = ctx.disappearing_mode.as_option().unwrap();
        assert_eq!(
            mode.trigger,
            Some(wa::disappearing_mode::Trigger::ACCOUNT_SETTING)
        );
        let Action::New(b) = extract::read(&m) else {
            panic!()
        };
        assert_eq!((b.text.as_str(), b.expiration), ("halo", 604_800));
    }
}
