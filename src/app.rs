//! Status aplikasi dan semua reaksi terhadap tombol, mouse, dan peristiwa.

use crate::accounts::Info;
use crate::config::Config;
use crate::emoji;
use crate::input::Input;
use crate::lab::Special;
use crate::lang;
use crate::model::*;
use crate::store::Store;
use crate::ui::conversation::Conversation;
use crate::ui::theme::{THEMES, Theme};
use crate::wa::{Cmd, Conn, Ev, Member};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

pub const PAGE: usize = 80;
pub const EMOJI_COLS: usize = 10;
const SPLASH: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    List,
    Search,
    Messages,
    Composer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Unread,
    Groups,
    Archived,
}

impl Filter {
    pub const ALL: [(Filter, &'static str); 4] = [
        (Filter::All, mark!("Semua")),
        (Filter::Unread, mark!("Baru")),
        (Filter::Groups, mark!("Grup")),
        (Filter::Archived, mark!("Arsip")),
    ];
}

#[derive(Debug, Clone, Default)]
pub enum Mode {
    #[default]
    New,
    Reply(Box<Msg>),
    Edit(Box<Msg>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Overlay {
    Help,
    Switcher,
    Forward {
        id: String,
    },
    Menu {
        id: String,
    },
    Emoji {
        react: Option<String>,
    },
    Attach,
    NewChat,
    Settings,
    Info,
    Readers {
        id: String,
    },
    Confirm {
        question: String,
    },
    Image,
    Find,
    Pair,
    Accounts,
    Rename {
        id: String,
    },
    Contacts,
    Contact {
        jid: String,
    },
    SaveContact {
        jid: String,
    },
    /// Pilihan timer untuk satu chat, atau bawaan akun.
    Timer {
        chat: Option<String>,
    },
    Special,
    Form {
        kind: Special,
    },
}

/// Permintaan untuk pengelola akun.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Switch(String),
    /// Kembali ke akun sebelumnya.
    Back,
    Add,
    Remove(String),
    Rename(String, String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Open(String),
    ForwardTo { id: String, to: String },
    Reply(String),
    React(String),
    Edit(String),
    AskForward(String),
    OpenMedia(String),
    Copy(String),
    Readers(String),
    Retry(String),
    AskDelete(String),
    Delete(String),
    Emoji(&'static str),
    Path(PathBuf),
    Theme,
    Toggle(usize),
    AskLogout,
    Logout,
    Accounts,
    Account(Request),
    Language,
    Contacts,
    Contact(String),
    AskName(String),
    CopyText(String),
    AskBlock(String),
    Block(String, bool),
    AskTimer(Option<String>),
    Timer { chat: Option<String>, secs: u32 },
    AskExperimental,
    Experimental,
    Form(Special),
    Export(String),
    Close,
}

/// Timer yang disediakan WhatsApp.
const TIMERS: [u32; 4] = [0, 86_400, 7 * 86_400, 90 * 86_400];

pub fn timer_label(secs: u32) -> String {
    match secs {
        0 => tr!("mati").into(),
        86_400 => tr!("24 jam").into(),
        1..86_400 => tr!("{} jam", secs.div_ceil(3600)),
        _ => tr!("{} hari", secs / 86_400),
    }
}

#[derive(Debug, Clone)]
pub struct Item {
    pub label: String,
    pub hint: String,
    pub act: Act,
}

impl Item {
    fn new(label: impl Into<String>, hint: impl Into<String>, act: Act) -> Self {
        Self {
            label: label.into(),
            hint: hint.into(),
            act,
        }
    }
}

/// Daerah yang bisa diklik. Diisi ulang setiap kali layar digambar.
#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    ListArea,
    MessageArea,
    Chat(String),
    Filter(Filter),
    Search,
    Msg(String),
    Composer,
    Item(usize),
    OverlayBody,
    Back,
    Bottom,
    Open(Overlay),
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub error: bool,
    pub until: Instant,
}

pub struct App {
    pub store: Arc<Store>,
    pub cfg: Config,
    dir: PathBuf,
    cmd: UnboundedSender<Cmd>,
    pub demo: bool,
    pub started: Instant,
    splash: bool,
    pub theme: usize,

    pub conn: Conn,
    pub me: String,
    pub me_name: String,
    pub sync: Option<u32>,
    pub qr: Option<(String, Instant)>,
    pub pair: Option<(String, Instant)>,
    /// Nomor terakhir yang dimintakan kode, untuk meminta ulang dengan satu tombol.
    phone: Option<String>,
    relinked: Option<Instant>,
    /// Jatah QR habis selagi akun ini tidak tampil.
    spent: bool,
    pub accounts: Vec<Info>,
    pub request: Option<Request>,
    /// Akun inilah yang sedang tampil di layar.
    active: bool,
    pub link_error: Option<String>,

    pub names: HashMap<String, String>,
    pub chats: Vec<Chat>,
    pub filter: Filter,
    pub search: Input,
    pub cursor: Option<String>,

    pub open: Option<String>,
    pub msgs: Vec<Msg>,
    limit: usize,
    /// Bertambah setiap isi percakapan berubah, supaya baris bisa disimpan di cache.
    pub version: u64,
    pub selected: Option<String>,
    /// Pesan pertama yang belum dibaca saat chat dibuka.
    pub unread_from: Option<String>,
    pub conv: Conversation,
    pub composer: Input,
    pub mode: Mode,
    drafts: HashMap<String, Input>,

    pub focus: Focus,
    pub overlay: Option<Overlay>,
    pub oinput: Input,
    pub osel: usize,
    pub oscroll: usize,
    /// Isian formulir pesan khusus; `osel` menunjuk yang sedang diketik.
    pub form: Vec<Input>,
    pub blocked: HashSet<String>,
    /// Timer pesan bawaan akun, dalam detik.
    pub timer: u32,
    /// Tindakan yang menunggu persetujuan di jendela konfirmasi.
    pending: Option<Act>,
    pub group: Option<(String, String, Vec<Member>)>,
    pub image: Option<(String, ratatui_image::protocol::StatefulProtocol)>,
    pub picker: ratatui_image::picker::Picker,

    pub activity: HashMap<String, (String, &'static str, Instant)>,
    pub presence: HashMap<String, (bool, Option<i64>)>,
    pub toasts: Vec<Toast>,
    pub hits: Vec<(Rect, Hit)>,
    focused: bool,
    typing_sent: Option<Instant>,
    typed_at: Instant,
    pub dirty: bool,
    pub quit: bool,
    /// Teks untuk papan klip dan notifikasi; dikirim oleh putaran utama.
    pub clipboard: Option<String>,
    pub notices: Vec<(String, String)>,
}

impl App {
    pub fn new(
        store: Arc<Store>,
        cfg: Config,
        dir: PathBuf,
        cmd: UnboundedSender<Cmd>,
        demo: bool,
    ) -> Self {
        let theme = Theme::index(&cfg.theme);
        let mut app = Self {
            me: store.meta("me").unwrap_or_default(),
            splash: cfg.animations,
            store,
            cfg,
            dir,
            cmd,
            demo,
            started: Instant::now(),
            theme,
            conn: Conn::Connecting,
            me_name: String::new(),
            sync: None,
            qr: None,
            pair: None,
            phone: None,
            relinked: None,
            spent: false,
            accounts: vec![],
            request: None,
            active: true,
            link_error: None,
            names: HashMap::new(),
            chats: vec![],
            filter: Filter::All,
            search: Input::default(),
            cursor: None,
            open: None,
            msgs: vec![],
            limit: PAGE,
            version: 0,
            selected: None,
            unread_from: None,
            conv: Conversation::default(),
            composer: Input::default(),
            mode: Mode::New,
            drafts: HashMap::new(),
            focus: Focus::List,
            overlay: None,
            oinput: Input::default(),
            osel: 0,
            oscroll: 0,
            form: vec![],
            blocked: HashSet::new(),
            timer: 0,
            pending: None,
            group: None,
            image: None,
            picker: ratatui_image::picker::Picker::halfblocks(),
            activity: HashMap::new(),
            presence: HashMap::new(),
            toasts: vec![],
            hits: vec![],
            focused: true,
            typing_sent: None,
            typed_at: Instant::now(),
            dirty: true,
            quit: false,
            clipboard: None,
            notices: vec![],
        };
        app.reload();
        app
    }

    pub fn theme(&self) -> &'static Theme {
        &THEMES[self.theme]
    }

    fn send(&self, cmd: Cmd) {
        let _ = self.cmd.send(cmd);
    }

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        self.toasts.retain(|t| t.text != text);
        let secs = if error { 7 } else { 3 };
        self.toasts.push(Toast {
            text,
            error,
            until: Instant::now() + Duration::from_secs(secs),
        });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    // ---- Data turunan ----

    pub fn in_splash(&self) -> bool {
        self.splash && self.started.elapsed() < SPLASH
    }

    pub fn in_login(&self) -> bool {
        self.conn == Conn::Pairing
    }

    /// Apakah layar perlu digambar terus walau tidak ada kejadian?
    pub fn animating(&self) -> bool {
        self.in_splash()
            || self.in_login()
            || !self.toasts.is_empty()
            || !self.activity.is_empty()
            || (self.cfg.animations && self.open.is_none())
    }

    pub fn title(&self, jid: &str) -> String {
        if jid == self.me && !jid.is_empty() {
            return tr!("Catatan pribadi").into();
        }
        if let Some(c) = self
            .chats
            .iter()
            .find(|c| c.jid == jid && !c.name.is_empty())
        {
            return c.name.clone();
        }
        self.names
            .get(jid)
            .cloned()
            .unwrap_or_else(|| pretty_jid(jid))
    }

    /// Nama di dalam percakapan; diri sendiri cukup tr!("Kamu").
    pub fn person(&self, jid: &str) -> String {
        if jid == self.me {
            tr!("Kamu").into()
        } else {
            self.title(jid)
        }
    }

    pub fn visible(&self) -> Vec<&Chat> {
        let q = self.search.text.trim().to_lowercase();
        self.chats
            .iter()
            .filter(|c| {
                if !q.is_empty() {
                    return self.title(&c.jid).to_lowercase().contains(&q)
                        || user_part(&c.jid).contains(&q);
                }
                match self.filter {
                    Filter::All => !c.archived,
                    Filter::Unread => !c.archived && c.unread > 0,
                    Filter::Groups => !c.archived && c.is_group(),
                    Filter::Archived => c.archived,
                }
            })
            .collect()
    }

    pub fn message(&self, id: &str) -> Option<&Msg> {
        self.msgs.iter().find(|m| m.id == id)
    }

    fn targets(&self, query: &str) -> Vec<(String, String)> {
        let q = query.trim().to_lowercase();
        let mut seen = std::collections::HashSet::new();
        let mut others: Vec<_> = self.names.keys().cloned().collect();
        others.sort_by_key(|j| self.title(j).to_lowercase());
        self.chats
            .iter()
            .map(|c| c.jid.clone())
            .chain(others)
            .filter(|j| seen.insert(j.clone()))
            .map(|j| (self.title(&j), j))
            .filter(|(n, j)| n.to_lowercase().contains(&q) || user_part(j).contains(&q))
            .take(60)
            .map(|(n, j)| (j, n))
            .collect()
    }

    pub fn items(&self) -> Vec<Item> {
        let Some(overlay) = &self.overlay else {
            return vec![];
        };
        let kind = |j: &str| if is_group(j) { tr!("grup") } else { "" };
        match overlay {
            Overlay::Switcher => self
                .targets(&self.oinput.text)
                .into_iter()
                .map(|(j, n)| Item::new(n, kind(&j), Act::Open(j)))
                .collect(),
            Overlay::Forward { id } => self
                .targets(&self.oinput.text)
                .into_iter()
                .map(|(j, n)| {
                    Item::new(
                        n,
                        kind(&j),
                        Act::ForwardTo {
                            id: id.clone(),
                            to: j,
                        },
                    )
                })
                .collect(),
            Overlay::Menu { id } => self.menu(id),
            Overlay::Emoji { .. } => emoji::search(&self.oinput.text)
                .into_iter()
                .map(|e| Item::new(e, "", Act::Emoji(e)))
                .collect(),
            Overlay::Attach => files(&self.oinput.text),
            Overlay::Settings => {
                let c = &self.cfg;
                let on = |b: bool| {
                    if b {
                        format!("● {}", tr!("nyala"))
                    } else {
                        format!("○ {}", tr!("mati"))
                    }
                };
                let mut v = vec![
                    Item::new(tr!("Tema"), format!("{} ›", self.theme().name), Act::Theme),
                    Item::new(
                        tr!("Kirim centang biru"),
                        on(c.read_receipts),
                        Act::Toggle(0),
                    ),
                    Item::new(
                        tr!("Tampilkan saat aku mengetik"),
                        on(c.typing),
                        Act::Toggle(1),
                    ),
                    Item::new(tr!("Notifikasi desktop"), on(c.notify), Act::Toggle(2)),
                    Item::new(tr!("Animasi"), on(c.animations), Act::Toggle(3)),
                ];
                v.insert(
                    1,
                    Item::new(
                        tr!("Bahasa"),
                        format!("{} ›", lang::ALL[lang::index()].name),
                        Act::Language,
                    ),
                );
                v.push(Item::new(
                    tr!("Pesan eksperimental"),
                    on(c.experimental),
                    if c.experimental {
                        Act::Experimental
                    } else {
                        Act::AskExperimental
                    },
                ));
                if !self.in_login() {
                    v.push(Item::new(
                        tr!("Pesan sementara di chat baru"),
                        format!("{} ›", timer_label(self.timer)),
                        Act::AskTimer(None),
                    ));
                    v.push(Item::new(tr!("Kontak dan blokir"), "F4 ›", Act::Contacts));
                }
                v.push(Item::new(tr!("Akun"), "F3 ›", Act::Accounts));
                if !self.in_login() {
                    v.push(Item::new(tr!("Keluar dari akun"), "", Act::AskLogout));
                }
                v
            }
            Overlay::Accounts => {
                let mut v: Vec<_> = self
                    .accounts
                    .iter()
                    .map(|a| {
                        let mark = if a.active { "●" } else { "○" };
                        let mut label = format!("{mark} {}", a.name);
                        if !a.phone.is_empty() && a.phone != a.name {
                            label = format!("{label}  {}", a.phone);
                        }
                        let hint = match a.unread {
                            0 => a.state.to_string(),
                            n => tr!("{} baru · {}", n, a.state),
                        };
                        Item::new(label, hint, Act::Account(Request::Switch(a.id.clone())))
                    })
                    .collect();
                v.push(Item::new(
                    format!("+ {}", tr!("Tambah akun")),
                    "",
                    Act::Account(Request::Add),
                ));
                v
            }
            Overlay::Contacts => self.people(&self.oinput.text),
            Overlay::Contact { jid } => self.sheet(jid),
            Overlay::Timer { chat } => {
                let now = match chat {
                    Some(c) => self.store.ephemeral(c),
                    None => self.timer,
                };
                let pick = |secs| Act::Timer {
                    chat: chat.clone(),
                    secs,
                };
                let mut v: Vec<_> = TIMERS
                    .into_iter()
                    .map(|s| {
                        let mark = if s == now { "●" } else { "○" };
                        Item::new(format!("{mark} {}", timer_label(s)), "", pick(s))
                    })
                    .collect();
                if chat.is_some() {
                    let hint = timer_label(self.timer);
                    v.push(Item::new(
                        tr!("↺ Samakan dengan bawaan akun"),
                        hint,
                        pick(self.timer),
                    ));
                }
                v
            }
            Overlay::Special => {
                let open = self.cfg.experimental;
                let mut v: Vec<_> = Special::ALL
                    .into_iter()
                    .filter(|s| open || !s.experimental())
                    .map(|s| {
                        let hint = if s.experimental() {
                            tr!("eksperimental")
                        } else {
                            ""
                        };
                        Item::new(s.label(), hint, Act::Form(s))
                    })
                    .collect();
                if !open {
                    let label = tr!("Nyalakan pesan bertombol…");
                    v.push(Item::new(label, tr!("eksperimental"), Act::AskExperimental));
                }
                v
            }
            Overlay::Confirm { .. } => {
                let mut v = vec![Item::new(tr!("Batal"), "", Act::Close)];
                v.extend(self.confirm_item());
                v
            }
            _ => vec![],
        }
    }

    fn confirm_item(&self) -> Option<Item> {
        match &self.pending {
            Some(a @ Act::Delete(_)) => Some(Item::new(tr!("Hapus untuk semua"), "", a.clone())),
            Some(a @ Act::Logout) => Some(Item::new(tr!("Keluar dan hapus arsip"), "", a.clone())),
            Some(a @ Act::Account(Request::Remove(_))) => Some(Item::new(
                tr!("Hapus akun dan semua datanya"),
                "",
                a.clone(),
            )),
            Some(a @ Act::Block(..)) => Some(Item::new(tr!("Blokir"), "", a.clone())),
            Some(a @ Act::Experimental) => {
                Some(Item::new(tr!("Mengerti, nyalakan"), "", a.clone()))
            }
            _ => None,
        }
    }

    /// Semua kontak yang cocok; yang diblokir lebih dulu supaya mudah dibuka lagi.
    fn people(&self, query: &str) -> Vec<Item> {
        let q = query.trim().to_lowercase();
        let direct = self.chats.iter().map(|c| &c.jid).filter(|j| !is_group(j));
        let mut all: HashSet<&String> = self.names.keys().chain(direct).collect();
        all.extend(&self.blocked);
        let mut v: Vec<_> = all
            .into_iter()
            .filter(|j| **j != self.me && !is_group(j))
            .map(|j| (!self.blocked.contains(j), self.title(j), j))
            .filter(|(_, n, j)| n.to_lowercase().contains(&q) || user_part(j).contains(&q))
            .collect();
        v.sort_by_cached_key(|(free, n, j)| {
            let plain = n.trim_start_matches('~').to_lowercase();
            (*free, n.starts_with('+'), plain, (*j).clone())
        });
        v.into_iter()
            .take(300)
            .map(|(free, n, j)| {
                let hint = if free { "" } else { tr!("diblokir") };
                Item::new(n, hint, Act::Contact(j.clone()))
            })
            .collect()
    }

    /// Tindakan untuk satu kontak.
    fn sheet(&self, jid: &str) -> Vec<Item> {
        let s = || jid.to_string();
        let phone = jid.ends_with("@s.whatsapp.net");
        let mut v = vec![];
        if self.open.as_deref() != Some(jid) {
            v.push(Item::new(tr!("Kirim pesan"), "k", Act::Open(s())));
        }
        let known = self.chats.iter().any(|c| c.jid == jid);
        if known {
            let now = timer_label(self.store.ephemeral(jid));
            let label = tr!("Pesan sementara: {}", now);
            v.push(Item::new(label, "t", Act::AskTimer(Some(s()))));
            v.push(Item::new(tr!("Ekspor chat"), "x", Act::Export(s())));
        }
        if phone {
            let copy = Act::CopyText(format!("+{}", user_part(jid)));
            v.push(Item::new(tr!("Salin nomor"), "y", copy));
        }
        if jid != self.me {
            if phone {
                v.push(Item::new(tr!("Simpan nama"), "n", Act::AskName(s())));
            }
            v.push(if self.blocked.contains(jid) {
                Item::new(tr!("Buka blokir"), "b", Act::Block(s(), false))
            } else {
                Item::new(tr!("Blokir"), "b", Act::AskBlock(s()))
            });
        }
        v
    }

    fn menu(&self, id: &str) -> Vec<Item> {
        let Some(m) = self.message(id) else {
            return vec![];
        };
        let s = || id.to_string();
        let age = chrono::Utc::now().timestamp() - m.ts;
        let live = !matches!(m.kind, Kind::Deleted | Kind::Unsupported | Kind::System);
        let sent = m.status >= Status::Sent;
        let mut v = vec![];
        if m.from_me && m.status == Status::Failed {
            v.push(Item::new(tr!("Kirim ulang"), "s", Act::Retry(s())));
        }
        if live && sent && m.raw.is_some() {
            v.push(Item::new(tr!("Balas"), "r", Act::Reply(s())));
        }
        if live && sent {
            v.push(Item::new(tr!("Beri reaksi"), "e", Act::React(s())));
        }
        if live && m.kind.has_media() {
            v.push(Item::new(tr!("Buka media"), "o", Act::OpenMedia(s())));
        }
        if live && m.raw.is_some() {
            v.push(Item::new(tr!("Teruskan"), "f", Act::AskForward(s())));
        }
        if live && !(m.text.is_empty() && m.detail.is_empty()) {
            v.push(Item::new(tr!("Salin teks"), "y", Act::Copy(s())));
        }
        if live && sent && m.from_me {
            if m.kind == Kind::Text && age < 15 * 60 {
                v.push(Item::new(tr!("Ubah"), "u", Act::Edit(s())));
            }
            v.push(Item::new(tr!("Info pesan"), "i", Act::Readers(s())));
            if age < 2 * 86_400 {
                v.push(Item::new(
                    tr!("Hapus untuk semua"),
                    "d",
                    Act::AskDelete(s()),
                ));
            }
        }
        v
    }

    // ---- Muat ulang dan pindah chat ----

    pub fn reload(&mut self) {
        self.dirty = false;
        match (self.store.chats(), self.store.names()) {
            (Ok(c), Ok(n)) => (self.chats, self.names) = (c, n),
            (Err(e), _) | (_, Err(e)) => self.toast(tr!("Arsip tidak terbaca: {}", e), true),
        }
        self.blocked = self.store.blocked().unwrap_or_default();
        self.timer = self.store.default_timer();
        if let Some(chat) = self.open.clone() {
            // LID yang sedang dibuka bisa baru saja digabung ke nomornya.
            let canon = self.store.canon(&chat);
            if canon != chat {
                self.open = Some(canon.clone());
                self.cursor = Some(canon.clone());
            }
            self.load(&canon);
            let fresh = self.chats.iter().any(|c| c.jid == canon && c.unread > 0);
            if fresh && self.focused {
                self.mark_read(&canon);
            }
        }
        let list = self.visible();
        let known = self
            .cursor
            .as_ref()
            .is_some_and(|c| list.iter().any(|x| &x.jid == c));
        if !known {
            self.cursor = list.first().map(|c| c.jid.clone());
        }
    }

    fn load(&mut self, chat: &str) {
        match self.store.messages(chat, self.limit) {
            Ok(m) => self.msgs = m,
            Err(e) => self.toast(tr!("Pesan tidak terbaca: {}", e), true),
        }
        if let Some(id) = &self.selected
            && self.message(id).is_none()
        {
            self.selected = None;
        }
        self.version += 1;
    }

    fn mark_read(&mut self, chat: &str) {
        self.send(Cmd::MarkRead {
            chat: chat.into(),
            receipts: self.cfg.read_receipts,
        });
        if let Some(c) = self.chats.iter_mut().find(|c| c.jid == chat) {
            c.unread = 0;
        }
    }

    pub fn open_chat(&mut self, jid: &str) {
        self.overlay = None;
        self.cursor = Some(jid.into());
        self.focus = Focus::Composer;
        if self.open.as_deref() == Some(jid) {
            return;
        }
        self.close_chat();
        self.focus = Focus::Composer;
        self.open = Some(jid.into());
        self.limit = PAGE;
        self.composer = self.drafts.remove(jid).unwrap_or_default();
        self.conv = Conversation::default();
        let unseen = self.store.unseen(jid).unwrap_or_default();
        self.unread_from = unseen.first().map(|u| u.2.clone());
        self.limit = self.limit.max(unseen.len() + 20);
        self.load(jid);
        self.mark_read(jid);
        if !is_group(jid) {
            self.send(Cmd::Watch(jid.into()));
        }
    }

    pub fn close_chat(&mut self) {
        self.stop_typing();
        if let Some(old) = self.open.take() {
            let draft = std::mem::take(&mut self.composer);
            if !draft.text.trim().is_empty() && !matches!(self.mode, Mode::Edit(_)) {
                self.drafts.insert(old, draft);
            }
        }
        self.mode = Mode::New;
        self.selected = None;
        self.msgs.clear();
        self.version += 1;
        self.focus = Focus::List;
    }

    pub fn has_draft(&self, jid: &str) -> bool {
        self.drafts.contains_key(jid)
    }

    fn older(&mut self) {
        let Some(chat) = self.open.clone() else {
            return;
        };
        if self.msgs.len() >= self.limit {
            self.limit += PAGE * 2;
            self.load(&chat);
        } else if !self.msgs.is_empty() {
            self.send(Cmd::Older(chat));
            self.limit += PAGE;
        }
    }

    fn step_chat(&mut self, delta: isize) {
        let next = {
            let list = self.visible();
            if list.is_empty() {
                return;
            }
            let at = list
                .iter()
                .position(|c| Some(&c.jid) == self.cursor.as_ref())
                .unwrap_or(0);
            list[at.saturating_add_signed(delta).min(list.len() - 1)]
                .jid
                .clone()
        };
        self.cursor = Some(next);
    }

    fn step_message(&mut self, delta: isize) {
        if self.msgs.is_empty() {
            return;
        }
        let last = self.msgs.len() - 1;
        let at = self
            .selected
            .as_ref()
            .and_then(|s| self.msgs.iter().position(|m| &m.id == s));
        let next = match at {
            None => last,
            Some(0) if delta < 0 => {
                self.older();
                let sel = self.selected.clone();
                let now = self.msgs.iter().position(|m| Some(&m.id) == sel.as_ref());
                now.unwrap_or(0).saturating_add_signed(delta)
            }
            Some(i) if i == last && delta > 0 => {
                self.selected = None;
                self.conv.scroll = 0;
                self.focus = Focus::Composer;
                return;
            }
            Some(i) => i.saturating_add_signed(delta).min(last),
        };
        self.selected = Some(self.msgs[next].id.clone());
        self.conv.reveal = true;
    }

    fn scroll(&mut self, up: bool, lines: usize) {
        if up {
            if self.conv.at_top() {
                self.older();
            }
            self.conv.scroll += lines;
        } else {
            self.conv.scroll = self.conv.scroll.saturating_sub(lines);
        }
    }

    fn filter_by(&mut self, f: Filter) {
        self.filter = f;
        self.search.take();
        self.cursor = self.visible().first().map(|c| c.jid.clone());
    }

    pub fn show(&mut self, o: Overlay) {
        // Di chat pribadi, info kontak sekaligus tempat mengelolanya.
        let o = match (o, &self.open) {
            (Overlay::Info, Some(j)) if !is_group(j) => Overlay::Contact { jid: j.clone() },
            (o, _) => o,
        };
        self.osel = 0;
        self.oscroll = 0;
        self.oinput.take();
        match &o {
            Overlay::Attach => self.oinput = Input::new("~/"),
            // Mulai dari akun yang dipakai, supaya hapus dan ganti nama tidak salah sasaran.
            Overlay::Accounts => {
                self.osel = self.accounts.iter().position(|a| a.active).unwrap_or(0);
            }
            Overlay::Contacts => self.send(Cmd::Blocklist),
            Overlay::SaveContact { jid } => {
                let name = self.names.get(jid).map_or("", String::as_str);
                self.oinput = Input::new(name.trim_start_matches('~').to_string());
            }
            Overlay::Timer { chat } => {
                let now = match chat {
                    Some(c) => self.store.ephemeral(c),
                    None => self.timer,
                };
                self.osel = TIMERS.iter().position(|t| *t == now).unwrap_or(0);
            }
            Overlay::Form { kind } => {
                self.form = kind.fields().iter().map(|_| Input::default()).collect();
                // Tulisan di kotak ketik jadi isi pesannya.
                if matches!(self.mode, Mode::New) {
                    self.form[0] = Input::new(self.composer.text.trim().to_string());
                }
            }
            Overlay::Info => {
                if let Some(c) = self.open.clone().filter(|c| is_group(c)) {
                    self.send(Cmd::GroupInfo(c));
                }
            }
            _ => {}
        }
        self.overlay = Some(o);
    }

    // ---- Peristiwa dari koneksi ----

    pub fn backend(&mut self, ev: Ev) {
        match ev {
            Ev::Conn(c) => {
                if c == Conn::Online {
                    (self.qr, self.pair, self.link_error) = (None, None, None);
                    self.phone = None;
                    if self.overlay == Some(Overlay::Pair) {
                        self.overlay = None;
                    }
                    self.send(Cmd::Online(self.focused));
                    if let Some(open) = self.open.clone() {
                        self.send(Cmd::Watch(open));
                    }
                } else if c == Conn::Pairing && self.conn != c {
                    self.close_chat();
                    self.me.clear();
                    self.me_name.clear();
                }
                self.conn = c;
            }
            Ev::Me { jid, name } => {
                // Tanpa nama profil, kehadiran tidak terkirim; ulangi begitu namanya tiba.
                let named = self.me_name.is_empty() && !name.is_empty();
                (self.me, self.me_name) = (jid, name);
                if named && self.conn == Conn::Online {
                    self.send(Cmd::Online(self.focused && self.active));
                }
            }
            Ev::Qr { code, until } => {
                self.qr = Some((code, until));
                self.spent = false;
            }
            Ev::QrSpent => {
                self.qr = None;
                self.spent = true;
            }
            Ev::LinkFailed(why) => {
                self.pair = None;
                self.link_error = Some(why);
            }
            Ev::PairCode { code, until } => {
                self.link_error = None;
                self.pair = Some((code, until));
                self.overlay = None;
            }
            Ev::Sync(p) => self.sync = (p < 100).then_some(p),
            Ev::Dirty => self.dirty = true,
            Ev::Activity { chat, who, state } => match state {
                Some(s) => {
                    let until = Instant::now() + Duration::from_secs(15);
                    self.activity.insert(chat, (who, s, until));
                }
                None => {
                    self.activity.remove(&chat);
                }
            },
            Ev::Presence {
                jid,
                online,
                last_seen,
            } => {
                self.presence.insert(jid, (online, last_seen));
            }
            Ev::Incoming { chat, title, body } => {
                self.activity.remove(&chat);
                let watching = self.focused && self.open.as_deref() == Some(&chat);
                if !watching && self.cfg.notify {
                    self.notices.push((title, body));
                }
            }
            Ev::Opened(jid) => {
                self.reload();
                self.open_chat(&jid);
            }
            Ev::Downloaded(path) => self.show_file(&path),
            Ev::Group {
                jid,
                about,
                members,
            } => self.group = Some((jid, about, members)),
            Ev::Toast(t) => self.toast(t, false),
            Ev::Error(t) => self.toast(t, true),
            // Diurus oleh pengelola akun.
            Ev::Stopped => {}
        }
    }

    fn show_file(&mut self, path: &Path) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif") {
            match open_image(path) {
                Ok(img) => {
                    self.image = Some((name, self.picker.new_resize_protocol(img)));
                    self.show(Overlay::Image);
                }
                Err(e) => self.toast(tr!("Gambar tidak bisa dibuka: {}", e), true),
            }
            return;
        }
        // Berkas dari orang lain tidak dibuka otomatis kecuali jenisnya pasif.
        const PASSIVE: [&str; 9] = [
            "mp4", "webm", "mkv", "mov", "mp3", "ogg", "m4a", "wav", "pdf",
        ];
        if PASSIVE.contains(&ext.as_str()) && !self.demo && launch(path) {
            self.toast(tr!("Membuka {}", name), false);
        } else {
            self.toast(tr!("Tersimpan di {}", path.display()), false);
        }
    }

    pub fn tick(&mut self) {
        let now = Instant::now();
        self.toasts.retain(|t| t.until > now);
        self.activity.retain(|_, a| a.2 > now);
        if self.in_login() && self.active {
            if std::mem::take(&mut self.spent) {
                self.send(Cmd::Relink);
            }
            if self.pair.as_ref().is_some_and(|p| p.1 <= now) {
                self.pair = None;
                self.link_error =
                    Some(tr!("Kode nomor kedaluwarsa. Tekan R untuk meminta kode baru.").into());
            }
            // Pustaka berhenti memberi QR kalau kode nomor masih berlaku saat QR habis.
            let stale = Duration::from_secs(5);
            if self.pair.is_none() && self.qr.as_ref().is_some_and(|q| q.1 + stale < now) {
                self.qr = None;
                self.send(Cmd::Relink);
            }
        }
        if self.typing_sent.is_some() && self.typed_at.elapsed() > Duration::from_secs(5) {
            self.stop_typing();
        }
    }

    fn typed(&mut self) {
        self.typed_at = Instant::now();
        let Some(chat) = self.open.clone() else {
            return;
        };
        if self.composer.text.is_empty() {
            self.stop_typing();
        } else if self.cfg.typing
            && !matches!(self.mode, Mode::Edit(_))
            && self
                .typing_sent
                .is_none_or(|t| t.elapsed() > Duration::from_secs(8))
        {
            self.typing_sent = Some(Instant::now());
            self.send(Cmd::Typing { chat, on: true });
        }
    }

    fn stop_typing(&mut self) {
        if self.typing_sent.take().is_some()
            && let Some(chat) = self.open.clone()
        {
            self.send(Cmd::Typing { chat, on: false });
        }
    }

    // ---- Masukan pengguna ----

    pub fn input(&mut self, e: Event) {
        match e {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.key(k),
            Event::Mouse(m) => self.mouse(m),
            Event::Paste(text) => self.paste(&text),
            Event::FocusGained => {
                self.focused = true;
                self.dirty = true;
                if self.conn == Conn::Online {
                    self.send(Cmd::Online(true));
                }
            }
            Event::FocusLost => {
                self.focused = false;
                self.stop_typing();
                if self.conn == Conn::Online {
                    self.send(Cmd::Online(false));
                }
            }
            _ => {}
        }
    }

    fn paste(&mut self, text: &str) {
        if matches!(self.overlay, Some(Overlay::Form { .. })) {
            if let Some(f) = self.form.get_mut(self.osel) {
                f.insert(&clean_line(text));
            }
        } else if self.overlay.is_some() {
            self.oinput.insert(&clean_line(text));
            self.osel = 0;
        } else if self.focus == Focus::Search {
            self.search.insert(&clean_line(text));
        } else if self.open.is_some() {
            if let Some(path) = dropped_file(text) {
                self.show(Overlay::Attach);
                self.oinput = Input::new(path);
                return;
            }
            self.focus = Focus::Composer;
            self.composer.insert(text);
            self.typed();
        }
    }

    fn key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(k.code, KeyCode::Char('c' | 'q')) {
            self.send(Cmd::Quit);
            self.quit = true;
            return;
        }
        if self.in_splash() {
            self.splash = false;
            return;
        }
        match k.code {
            KeyCode::F(1) => return self.show(Overlay::Help),
            KeyCode::F(2) => return self.show(Overlay::Settings),
            KeyCode::F(3) => return self.show(Overlay::Accounts),
            KeyCode::F(4) if !self.in_login() => return self.show(Overlay::Contacts),
            KeyCode::F(5) => return self.relink(),
            KeyCode::Char(c @ '1'..='9') if k.modifiers.contains(KeyModifiers::ALT) => {
                if let Some(a) = self.accounts.get(c as usize - '1' as usize) {
                    self.overlay = None;
                    self.request = Some(Request::Switch(a.id.clone()));
                }
                return;
            }
            KeyCode::Char('t') if ctrl => return self.act(Act::Theme),
            _ => {}
        }
        if self.overlay.is_some() {
            return self.overlay_key(k);
        }
        if self.in_login() {
            if matches!(k.code, KeyCode::Char('p' | 'P') | KeyCode::Enter) {
                self.show(Overlay::Pair);
            } else if matches!(k.code, KeyCode::Char('r' | 'R')) {
                self.relink();
            } else if k.code == KeyCode::Esc {
                if self.pair.is_some() || self.link_error.is_some() {
                    // Kembali ke QR; kode nomornya tidak dipakai lagi.
                    (self.pair, self.phone, self.link_error) = (None, None, None);
                } else {
                    self.request = Some(Request::Back);
                }
            } else if k.code == KeyCode::Char('?') {
                self.show(Overlay::Help);
            }
            return;
        }
        match k.code {
            KeyCode::Char('k') if ctrl => return self.show(Overlay::Switcher),
            KeyCode::Char('n') if ctrl => return self.show(Overlay::NewChat),
            KeyCode::Char('f') if ctrl && self.open.is_some() => return self.show(Overlay::Find),
            KeyCode::PageUp => return self.scroll(true, 10),
            KeyCode::PageDown => return self.scroll(false, 10),
            KeyCode::Tab | KeyCode::BackTab => {
                let order = if self.open.is_some() {
                    vec![Focus::List, Focus::Messages, Focus::Composer]
                } else {
                    vec![Focus::List]
                };
                let at = order.iter().position(|f| *f == self.focus).unwrap_or(0);
                let step = if k.code == KeyCode::Tab {
                    1
                } else {
                    order.len() - 1
                };
                self.set_focus(order[(at + step) % order.len()]);
                return;
            }
            _ => {}
        }
        match self.focus {
            Focus::List => self.list_key(k),
            Focus::Search => self.search_key(k),
            Focus::Messages => self.message_key(k),
            Focus::Composer => self.composer_key(k),
        }
    }

    fn set_focus(&mut self, f: Focus) {
        self.focus = f;
        if f == Focus::Messages {
            if self.selected.is_none() {
                self.step_message(-1);
            }
        } else {
            self.selected = None;
        }
    }

    fn list_key(&mut self, k: KeyEvent) {
        let chat = self.cursor.clone();
        let state = chat
            .as_ref()
            .and_then(|j| self.chats.iter().find(|c| &c.jid == j))
            .map(|c| (c.pinned, c.muted, c.archived));
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => self.step_chat(-1),
            KeyCode::Down | KeyCode::Char('j') => self.step_chat(1),
            KeyCode::Home | KeyCode::Char('g') => self.step_chat(isize::MIN / 2),
            KeyCode::End | KeyCode::Char('G') => self.step_chat(isize::MAX / 2),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                if let Some(c) = chat {
                    self.open_chat(&c);
                }
            }
            KeyCode::Char('/') => self.focus = Focus::Search,
            KeyCode::Char('n') => self.show(Overlay::NewChat),
            KeyCode::Char('i') => {
                if let Some(jid) = chat.filter(|c| !is_group(c)) {
                    self.show(Overlay::Contact { jid });
                }
            }
            KeyCode::Char('?') => self.show(Overlay::Help),
            KeyCode::Char(c @ '1'..='4') => {
                self.filter_by(Filter::ALL[c as usize - '1' as usize].0);
            }
            KeyCode::Char(c @ ('p' | 'm' | 'a')) => {
                if let (Some(j), Some((pinned, muted, archived))) = (chat, state) {
                    self.send(match c {
                        'p' => Cmd::Pin(j, !pinned),
                        'm' => Cmd::Mute(j, !muted),
                        _ => Cmd::Archive(j, !archived),
                    });
                }
            }
            KeyCode::Esc => {
                if !self.search.text.is_empty() {
                    self.search.take();
                } else if self.filter != Filter::All {
                    self.filter_by(Filter::All);
                } else {
                    self.close_chat();
                }
            }
            _ => {}
        }
    }

    fn search_key(&mut self, k: KeyEvent) {
        match k.code {
            KeyCode::Esc => {
                self.search.take();
                self.focus = Focus::List;
            }
            KeyCode::Enter => {
                // Kursor selalu menunjuk hasil yang terlihat, atau kosong.
                if let Some(j) = self.cursor.clone() {
                    self.search.take();
                    self.filter = Filter::All;
                    self.open_chat(&j);
                }
            }
            KeyCode::Up => self.step_chat(-1),
            KeyCode::Down => self.step_chat(1),
            _ => {
                if self.search.key(k) {
                    self.cursor = self.visible().first().map(|c| c.jid.clone());
                }
            }
        }
    }

    fn message_key(&mut self, k: KeyEvent) {
        let Some(id) = self.selected.clone() else {
            return self.set_focus(Focus::Composer);
        };
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => self.step_message(-1),
            KeyCode::Down | KeyCode::Char('j') => self.step_message(1),
            KeyCode::Home | KeyCode::Char('g') => {
                self.selected = self.msgs.first().map(|m| m.id.clone());
                self.conv.reveal = true;
            }
            KeyCode::End | KeyCode::Char('G') => {
                self.selected = self.msgs.last().map(|m| m.id.clone());
                self.conv.reveal = true;
            }
            KeyCode::Left | KeyCode::Char('h') => self.set_focus(Focus::List),
            KeyCode::Esc => {
                self.conv.scroll = 0;
                self.set_focus(Focus::Composer);
            }
            KeyCode::Enter | KeyCode::Char(' ') => self.show(Overlay::Menu { id }),
            KeyCode::Char('?') => self.show(Overlay::Help),
            KeyCode::Char(c) => self.shortcut(&id, c),
            _ => {}
        }
    }

    fn shortcut(&mut self, id: &str, c: char) {
        if let Some(i) = self.menu(id).into_iter().find(|i| i.hint == c.to_string()) {
            self.act(i.act);
        }
    }

    fn composer_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let newline = k
            .modifiers
            .intersects(KeyModifiers::ALT | KeyModifiers::SHIFT);
        match k.code {
            KeyCode::Enter if newline => self.composer.insert("\n"),
            KeyCode::Char('j') if ctrl => self.composer.insert("\n"),
            KeyCode::Enter => return self.submit(),
            KeyCode::Char('e') if ctrl => return self.show(Overlay::Emoji { react: None }),
            KeyCode::Char('o') if ctrl => return self.show(Overlay::Attach),
            KeyCode::Char('p') if ctrl => return self.show(Overlay::Info),
            KeyCode::Char('x') if ctrl => return self.show(Overlay::Special),
            KeyCode::Esc => {
                if matches!(self.mode, Mode::New) {
                    self.set_focus(Focus::List);
                } else {
                    self.cancel_mode();
                }
                return;
            }
            KeyCode::Up => {
                if !self.composer.vertical(false) {
                    self.set_focus(Focus::Messages);
                }
                return;
            }
            KeyCode::Down => {
                self.composer.vertical(true);
                return;
            }
            _ => {
                if !self.composer.key(k) {
                    return;
                }
            }
        }
        self.typed();
    }

    fn cancel_mode(&mut self) {
        if matches!(std::mem::take(&mut self.mode), Mode::Edit(_)) {
            self.composer.take();
        }
    }

    fn submit(&mut self) {
        let Some(chat) = self.open.clone() else {
            return;
        };
        let text = self.composer.text.trim().to_string();
        if text.is_empty() {
            return;
        }
        if self.blocked.contains(&chat) {
            let name = self.title(&chat);
            return self.toast(tr!("{} sedang kamu blokir.", name), true);
        }
        if self.conn != Conn::Online {
            // Biarkan tulisannya di kotak supaya tidak hilang.
            return self.toast(tr!("Belum tersambung. Pesan tetap di kotak ketik."), true);
        }
        self.stop_typing();
        self.composer.take();
        self.conv.scroll = 0;
        self.unread_from = None;
        match std::mem::take(&mut self.mode) {
            Mode::Edit(m) if m.text == text => {}
            Mode::Edit(m) => self.send(Cmd::Edit {
                chat,
                id: m.id,
                text,
            }),
            Mode::Reply(m) => self.send(Cmd::SendText {
                chat,
                text,
                quote: Some(m.id),
            }),
            Mode::New => self.send(Cmd::SendText {
                chat,
                text,
                quote: None,
            }),
        }
    }

    fn overlay_key(&mut self, k: KeyEvent) {
        let Some(overlay) = self.overlay.clone() else {
            return;
        };
        if let Overlay::Form { kind } = overlay {
            return self.form_key(kind, k);
        }
        let items = self.items();
        let grid = matches!(overlay, Overlay::Emoji { .. });
        let typing = matches!(
            overlay,
            Overlay::Switcher
                | Overlay::Forward { .. }
                | Overlay::Emoji { .. }
                | Overlay::Attach
                | Overlay::NewChat
                | Overlay::Find
                | Overlay::Pair
                | Overlay::Rename { .. }
                | Overlay::Contacts
                | Overlay::SaveContact { .. }
        );
        let row = if grid { EMOJI_COLS } else { 1 };
        match k.code {
            KeyCode::Esc => self.overlay = None,
            KeyCode::Up if overlay == Overlay::Find => self.find(),
            KeyCode::Up => {
                self.osel = self.osel.saturating_sub(row);
                self.oscroll = self.oscroll.saturating_sub(1);
            }
            KeyCode::Down => {
                if self.osel + row < items.len() {
                    self.osel += row;
                }
                self.oscroll += 1;
            }
            KeyCode::PageUp => self.oscroll = self.oscroll.saturating_sub(10),
            KeyCode::PageDown => self.oscroll += 10,
            KeyCode::Left if grid => self.osel = self.osel.saturating_sub(1),
            KeyCode::Right if grid => {
                self.osel = (self.osel + 1).min(items.len().saturating_sub(1));
            }
            KeyCode::Tab if overlay == Overlay::Attach => {
                if let Some(Item {
                    act: Act::Path(p), ..
                }) = items.get(self.osel)
                {
                    self.oinput = Input::new(show_path(p));
                    self.osel = 0;
                }
            }
            KeyCode::Tab if !items.is_empty() => self.osel = (self.osel + 1) % items.len(),
            KeyCode::Enter => match overlay {
                Overlay::NewChat | Overlay::Pair => self.phone(&overlay),
                Overlay::Find => self.find(),
                Overlay::Rename { id } => {
                    let label = self.oinput.take();
                    self.request = Some(Request::Rename(id, label));
                    self.show(Overlay::Accounts);
                }
                Overlay::SaveContact { jid } => {
                    let name = clean_line(&self.oinput.take());
                    if !name.is_empty() && self.online() {
                        self.send(Cmd::SaveContact {
                            jid: jid.clone(),
                            name,
                        });
                    }
                    self.show(Overlay::Contact { jid });
                }
                _ => match items.into_iter().nth(self.osel) {
                    Some(i) => self.act(i.act),
                    None if typing => {}
                    None => self.overlay = None,
                },
            },
            _ if typing => {
                if self.oinput.key(k) {
                    self.osel = 0;
                }
            }
            KeyCode::Char('q' | '?') => self.overlay = None,
            KeyCode::Char(c) if overlay == Overlay::Accounts => self.account_key(c),
            KeyCode::Delete if overlay == Overlay::Accounts => self.account_key('d'),
            KeyCode::Char(c) => {
                let c = c.to_ascii_lowercase();
                match &overlay {
                    Overlay::Menu { id } => self.shortcut(id, c),
                    Overlay::Contact { .. } => {
                        let key = c.to_string();
                        if let Some(i) = items.into_iter().find(|i| i.hint == key) {
                            self.act(i.act);
                        }
                    }
                    // Info grup berisi daftar anggota, jadi tindakannya lewat tombol saja.
                    Overlay::Info if c == 't' => self.act(Act::AskTimer(self.open.clone())),
                    Overlay::Info if c == 'x' => {
                        self.act(Act::Export(self.open.clone().unwrap_or_default()));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Perintah yang butuh server ditolak di sini kalau sedang terputus.
    fn online(&mut self) -> bool {
        let on = self.conn == Conn::Online;
        if !on {
            self.toast(tr!("Belum tersambung."), true);
        }
        on
    }

    fn form_key(&mut self, kind: Special, k: KeyEvent) {
        let last = self.form.len() - 1;
        match k.code {
            KeyCode::Esc => self.show(Overlay::Special),
            KeyCode::Up | KeyCode::BackTab => self.osel = self.osel.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => self.osel = (self.osel + 1).min(last),
            KeyCode::Enter if self.osel < last => self.osel += 1,
            KeyCode::Enter => {
                let values: Vec<String> = self.form.iter().map(|f| f.text.clone()).collect();
                let Some(chat) = self.open.clone() else {
                    return;
                };
                match kind.build(&values) {
                    Err(why) => self.toast(why, true),
                    Ok(_) if self.blocked.contains(&chat) => {
                        let name = self.title(&chat);
                        self.toast(tr!("{} sedang kamu blokir.", name), true);
                    }
                    Ok(message) => {
                        if !self.online() {
                            return;
                        }
                        if matches!(self.mode, Mode::New) {
                            self.composer.take();
                            self.stop_typing();
                        }
                        self.overlay = None;
                        self.conv.scroll = 0;
                        self.send(Cmd::Special {
                            chat,
                            message: Box::new(message),
                        });
                    }
                }
            }
            _ => {
                if let Some(f) = self.form.get_mut(self.osel) {
                    f.key(k);
                }
            }
        }
    }

    fn account_key(&mut self, c: char) {
        let picked = self.accounts.get(self.osel).cloned();
        match (c.to_ascii_lowercase(), picked) {
            ('n' | '+', _) => {
                self.overlay = None;
                self.request = Some(Request::Add);
            }
            ('r', Some(a)) => {
                self.show(Overlay::Rename { id: a.id });
                self.oinput = Input::new(a.name);
            }
            ('d', Some(a)) => {
                self.pending = Some(Act::Account(Request::Remove(a.id)));
                let question = tr!(
                    "Hapus {}? Perangkat ini dikeluarkan dari akunnya, lalu arsip chat dan \
                     media unduhannya di komputer ini dihapus.",
                    a.name
                );
                self.show(Overlay::Confirm { question });
            }
            _ => {}
        }
    }

    /// Satu tombol untuk semua macam macet: QR baru, kode nomor baru, atau sambung lagi.
    fn relink(&mut self) {
        let since = self.relinked.map_or(Duration::MAX, |t| t.elapsed());
        if !self.in_login() {
            if self.conn == Conn::Online {
                self.toast(tr!("Sudah tersambung."), false);
            } else if since >= Duration::from_secs(2) {
                self.relinked = Some(Instant::now());
                self.toast(tr!("Menyambung ulang…"), false);
                self.send(Cmd::Relink);
            }
            return;
        }
        if let Some(phone) = self.phone.clone() {
            // WhatsApp membatasi permintaan kode per nomor, jadi beri jeda.
            let wait = Duration::from_secs(15).saturating_sub(since);
            if !wait.is_zero() {
                let secs = wait.as_secs() + 1;
                return self.toast(tr!("Tunggu {} detik sebelum minta kode lagi.", secs), true);
            }
            self.relinked = Some(Instant::now());
            (self.pair, self.link_error) = (None, None);
            self.toast(tr!("Meminta kode baru…"), false);
            return self.send(Cmd::Pair(phone));
        }
        // Selama QR pengganti belum datang, jangan memutus sambungan yang sedang dibuat.
        let least = if self.qr.is_some() { 2 } else { 8 };
        if since >= Duration::from_secs(least) {
            self.relinked = Some(Instant::now());
            (self.qr, self.link_error) = (None, None);
            self.send(Cmd::Relink);
        }
    }

    /// Akun lain yang akan tampil; koneksi akun ini tetap jalan.
    pub fn background(&mut self) {
        self.input(Event::FocusLost);
        self.overlay = None;
        self.active = false;
        self.splash = false;
    }

    pub fn foreground(&mut self, focused: bool) {
        self.active = true;
        self.splash = false;
        self.version += 1;
        if focused {
            self.input(Event::FocusGained);
        }
    }

    pub fn unread(&self) -> usize {
        self.chats
            .iter()
            .filter(|c| c.unread > 0 && !c.archived && !c.muted)
            .count()
    }

    fn phone(&mut self, overlay: &Overlay) {
        match normalize_phone(&self.oinput.text) {
            Some(p) if *overlay == Overlay::Pair => {
                self.toast(tr!("Meminta kode tautan…"), false);
                self.overlay = None;
                self.link_error = None;
                self.relinked = Some(Instant::now());
                self.phone = Some(p.clone());
                self.send(Cmd::Pair(p));
            }
            Some(p) => {
                self.toast(tr!("Memeriksa nomor…"), false);
                self.send(Cmd::Find(p));
            }
            None => self.toast(tr!("Nomornya belum lengkap. Contoh: 0812 3456 7890"), true),
        }
    }

    /// Lompat ke pesan cocok berikutnya, dari bawah ke atas.
    fn find(&mut self) {
        let q = self.oinput.text.trim().to_lowercase();
        let Some(chat) = self.open.clone().filter(|_| !q.is_empty()) else {
            return;
        };
        if self.limit < 5000 {
            self.limit = 5000;
            self.load(&chat);
        }
        let hits =
            |m: &&Msg| m.text.to_lowercase().contains(&q) || m.detail.to_lowercase().contains(&q);
        let end = self
            .selected
            .as_ref()
            .and_then(|s| self.msgs.iter().position(|m| &m.id == s))
            .unwrap_or(self.msgs.len());
        let found = self.msgs[..end]
            .iter()
            .rev()
            .chain(self.msgs[end..].iter().rev())
            .find(hits)
            .map(|m| m.id.clone());
        match found {
            Some(id) => {
                self.selected = Some(id);
                self.focus = Focus::Messages;
                self.conv.reveal = true;
            }
            None => self.toast(tr!("Tidak ketemu di chat ini."), true),
        }
    }

    fn act(&mut self, act: Act) {
        let chat = self.open.clone().unwrap_or_default();
        let overlay = self.overlay.take();
        match act {
            Act::Open(j) => self.open_chat(&j),
            Act::ForwardTo { id, to } => self.send(Cmd::Forward { chat, id, to }),
            Act::Reply(id) => {
                if let Some(m) = self.message(&id).cloned() {
                    self.cancel_mode();
                    self.mode = Mode::Reply(Box::new(m));
                    self.set_focus(Focus::Composer);
                }
            }
            Act::Edit(id) => {
                if let Some(m) = self.message(&id).cloned() {
                    self.composer = Input::new(m.text.clone());
                    self.mode = Mode::Edit(Box::new(m));
                    self.set_focus(Focus::Composer);
                }
            }
            Act::React(id) => self.show(Overlay::Emoji { react: Some(id) }),
            Act::AskForward(id) => self.show(Overlay::Forward { id }),
            Act::OpenMedia(id) => self.send(Cmd::Download { chat, id }),
            Act::Copy(id) => {
                if let Some(m) = self.message(&id) {
                    let text = if m.text.is_empty() {
                        &m.detail
                    } else {
                        &m.text
                    };
                    self.clipboard = Some(text.clone());
                    self.toast(tr!("Teks disalin"), false);
                }
            }
            Act::Readers(id) => self.show(Overlay::Readers { id }),
            Act::Retry(id) => self.send(Cmd::Retry { chat, id }),
            Act::AskDelete(id) => {
                self.pending = Some(Act::Delete(id));
                let question = tr!("Hapus pesan ini untuk semua orang?").into();
                self.show(Overlay::Confirm { question });
            }
            Act::Delete(id) => self.send(Cmd::Revoke { chat, id }),
            Act::Emoji(e) => match overlay {
                Some(Overlay::Emoji { react: Some(id) }) => {
                    // Memilih emoji yang sama berarti mencabut reaksi.
                    let mine = self.message(&id).is_some_and(|m| {
                        m.reactions.iter().any(|(x, who)| x == e && *who == self.me)
                    });
                    let emoji = if mine { String::new() } else { e.into() };
                    self.send(Cmd::React { chat, id, emoji });
                }
                _ => {
                    self.composer.insert(e);
                    self.typed();
                }
            },
            Act::Path(p) if p.is_dir() => {
                self.overlay = Some(Overlay::Attach);
                self.oinput = Input::new(show_path(&p));
                self.osel = 0;
            }
            Act::Path(path) => {
                let caption = match self.mode {
                    Mode::Edit(_) => String::new(),
                    _ => self.composer.take().trim().to_string(),
                };
                let quote = match std::mem::take(&mut self.mode) {
                    Mode::Reply(m) => Some(m.id),
                    _ => None,
                };
                self.conv.scroll = 0;
                self.send(Cmd::SendFile {
                    chat,
                    path,
                    caption,
                    quote,
                });
            }
            Act::Theme => {
                self.theme = (self.theme + 1) % THEMES.len();
                self.cfg.theme = self.theme().id.into();
                self.overlay = overlay;
                self.save();
            }
            Act::Toggle(n) => {
                let c = &mut self.cfg;
                let flag = match n {
                    0 => &mut c.read_receipts,
                    1 => &mut c.typing,
                    2 => &mut c.notify,
                    _ => &mut c.animations,
                };
                *flag = !*flag;
                self.overlay = overlay;
                self.save();
            }
            Act::AskLogout => {
                self.pending = Some(Act::Logout);
                let question =
                    tr!("Keluar dari akun? Arsip chat di komputer ini ikut terhapus.").into();
                self.show(Overlay::Confirm { question });
            }
            Act::Logout => {
                self.toast(tr!("Mengeluarkan perangkat ini…"), false);
                self.send(Cmd::Logout);
            }
            Act::Accounts => self.show(Overlay::Accounts),
            Act::Account(r) => self.request = Some(r),
            Act::Language => {
                let next = lang::ALL[(lang::index() + 1) % lang::ALL.len()].id;
                lang::set(next);
                self.cfg.language = next.into();
                self.version += 1;
                self.overlay = overlay;
                self.save();
            }
            Act::Contacts => self.show(Overlay::Contacts),
            Act::Contact(jid) => self.show(Overlay::Contact { jid }),
            Act::AskName(jid) => self.show(Overlay::SaveContact { jid }),
            Act::CopyText(t) => {
                self.clipboard = Some(t);
                self.toast(tr!("Teks disalin"), false);
            }
            Act::AskBlock(jid) => {
                let question = tr!(
                    "Blokir {}? Kontak ini tidak bisa lagi mengirimimu pesan atau menelepon, \
                     dan tidak diberi tahu soal ini.",
                    self.title(&jid)
                );
                self.pending = Some(Act::Block(jid, true));
                self.show(Overlay::Confirm { question });
            }
            Act::Block(jid, on) => {
                if self.online() {
                    self.send(Cmd::Block(jid, on));
                }
            }
            Act::AskTimer(chat) => self.show(Overlay::Timer { chat }),
            Act::Timer { chat, secs } => {
                if self.online() {
                    self.send(Cmd::Timer { chat, secs });
                }
            }
            Act::AskExperimental => {
                self.pending = Some(Act::Experimental);
                let question = tr!(
                    "Pesan bertombol resminya hanya untuk akun bisnis. Di sebagian HP \
                     tombolnya tidak muncul, dan WhatsApp bisa membatasi akun yang \
                     mengirimnya. Jangan dipakai untuk kirim massal."
                );
                let question = question.into();
                self.show(Overlay::Confirm { question });
            }
            Act::Experimental => {
                self.cfg.experimental = !self.cfg.experimental;
                self.save();
                let back = if self.open.is_some() && self.cfg.experimental {
                    Overlay::Special
                } else {
                    Overlay::Settings
                };
                self.show(back);
            }
            Act::Form(kind) => self.show(Overlay::Form { kind }),
            Act::Export(jid) => {
                let dir = if self.demo {
                    std::env::temp_dir()
                } else {
                    self.dir.join("ekspor")
                };
                match crate::cli::export_to(&self.store, &jid, &dir) {
                    Ok(p) => self.toast(tr!("Tersimpan di {}", p.display()), false),
                    Err(e) => self.toast(tr!("Ekspor gagal: {}", format!("{e:#}")), true),
                }
            }
            Act::Close => {}
        }
    }

    fn save(&mut self) {
        if !self.demo
            && let Err(e) = self.cfg.save(&self.dir)
        {
            self.toast(tr!("Pengaturan tidak tersimpan: {}", e), true);
        }
    }

    fn mouse(&mut self, m: MouseEvent) {
        let at = Position::new(m.column, m.row);
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|(r, _)| r.contains(at))
            .map(|(_, h)| h.clone());
        let in_list = self
            .hits
            .iter()
            .any(|(r, h)| *h == Hit::ListArea && r.contains(at));
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let up = m.kind == MouseEventKind::ScrollUp;
                if self.overlay.is_some() {
                    let code = if up { KeyCode::Up } else { KeyCode::Down };
                    if self.overlay != Some(Overlay::Find) {
                        self.overlay_key(KeyEvent::new(code, KeyModifiers::NONE));
                    }
                } else if in_list {
                    self.step_chat(if up { -1 } else { 1 });
                } else {
                    self.scroll(up, 3);
                }
            }
            MouseEventKind::Down(button) => {
                if self.in_splash() {
                    self.splash = false;
                    return;
                }
                if self.overlay.is_some() {
                    match hit {
                        Some(Hit::Item(i)) => {
                            self.osel = i;
                            if matches!(self.overlay, Some(Overlay::Form { .. })) {
                                return;
                            }
                            if let Some(item) = self.items().into_iter().nth(i) {
                                self.act(item.act);
                            }
                        }
                        Some(Hit::OverlayBody) => {}
                        _ => self.overlay = None,
                    }
                    return;
                }
                match hit {
                    Some(Hit::Chat(j)) => self.open_chat(&j),
                    Some(Hit::Filter(f)) => {
                        self.filter_by(f);
                        self.focus = Focus::List;
                    }
                    Some(Hit::Search) => self.focus = Focus::Search,
                    Some(Hit::Msg(id)) => {
                        let again = self.selected.as_ref() == Some(&id);
                        self.focus = Focus::Messages;
                        self.selected = Some(id.clone());
                        if again || button == MouseButton::Right {
                            self.show(Overlay::Menu { id });
                        }
                    }
                    Some(Hit::Composer) => self.set_focus(Focus::Composer),
                    Some(Hit::Back) => self.close_chat(),
                    Some(Hit::Bottom) => {
                        self.conv.scroll = 0;
                        self.set_focus(Focus::Composer);
                    }
                    Some(Hit::Open(o)) => self.show(o),
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn open_image(path: &Path) -> anyhow::Result<image::DynamicImage> {
    decode(std::io::BufReader::new(std::fs::File::open(path)?))
}

/// Gambar datang dari luar, jadi ukurannya dibatasi supaya tidak menghabiskan memori.
pub fn decode(r: impl std::io::BufRead + std::io::Seek) -> anyhow::Result<image::DynamicImage> {
    let mut reader = image::ImageReader::new(r).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?)
}

fn launch(path: &Path) -> bool {
    use std::process::{Command, Stdio};
    let mut c = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        Command::new("explorer")
    } else {
        Command::new("xdg-open")
    };
    c.arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match c.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            true
        }
        Err(_) => false,
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

fn expand(text: &str) -> PathBuf {
    match (text.strip_prefix("~/"), home()) {
        (Some(rest), Some(h)) => h.join(rest),
        _ => PathBuf::from(text),
    }
}

fn show_path(p: &Path) -> String {
    let mut s = match home().and_then(|h| p.strip_prefix(h).ok().map(Path::to_path_buf)) {
        Some(rest) => format!("~/{}", rest.display()),
        None => p.display().to_string(),
    };
    if p.is_dir() && !s.ends_with('/') {
        s.push('/');
    }
    s
}

/// Isi folder yang cocok dengan yang sedang diketik, folder lebih dulu.
fn files(typed: &str) -> Vec<Item> {
    let path = expand(typed);
    if path.is_file() {
        let size = path
            .metadata()
            .map(|m| human_size(m.len()))
            .unwrap_or_default();
        return vec![Item::new(show_path(&path), size, Act::Path(path))];
    }
    let (dir, prefix) = if typed.ends_with('/') {
        (path, String::new())
    } else {
        let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase());
        (
            path.parent().map(Path::to_path_buf).unwrap_or_default(),
            name.unwrap_or_default(),
        )
    };
    let mut found: Vec<(bool, String, u64, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let hidden = name.starts_with('.') && !prefix.starts_with('.');
            if hidden || !name.to_lowercase().contains(&prefix) {
                return None;
            }
            let meta = std::fs::metadata(e.path()).ok()?;
            Some((!meta.is_dir(), clean_line(&name), meta.len(), e.path()))
        })
        .collect();
    found.sort_by_key(|f| (f.0, f.1.to_lowercase()));
    found.truncate(200);
    found
        .into_iter()
        .map(|(file, name, size, path)| {
            let (label, hint) = if file {
                (name, human_size(size))
            } else {
                (format!("{name}/"), tr!("folder").into())
            };
            Item::new(label, hint, Act::Path(path))
        })
        .collect()
}

/// Banyak terminal menempelkan lokasi berkas saat berkas diseret ke jendelanya.
fn dropped_file(text: &str) -> Option<String> {
    let t = text.trim().trim_matches(['\'', '"']);
    if t.contains('\n') || !(t.starts_with('/') || t.starts_with("file:///")) {
        return None;
    }
    let t = t
        .strip_prefix("file://")
        .unwrap_or(t)
        .replace("\\ ", " ")
        .replace("%20", " ");
    Path::new(&t).is_file().then_some(t)
}

/// `0812…` dianggap nomor Indonesia; nomor lain harus memakai kode negara.
pub fn normalize_phone(text: &str) -> Option<String> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    let digits = match digits.strip_prefix('0') {
        Some(_) if digits.starts_with("00") => digits[2..].to_string(),
        Some(rest) => format!("62{rest}"),
        None => digits,
    };
    (9..=15).contains(&digits.len()).then_some(digits)
}
