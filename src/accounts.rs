//! Beberapa akun sekaligus. Tiap akun punya sesi, arsip, dan status layar sendiri,
//! dan semuanya tetap tersambung walau hanya satu yang tampil.

use crate::app::{App, Request};
use crate::cli::{Job, Reply};
use crate::config::{self, Config};
use crate::model::{clean_line, pretty_jid};
use crate::store::Store;
use crate::wa::{Cmd, Conn, Ev, Paths};
use crate::{demo, wa};
use anyhow::{Context, Result, bail};
use crossterm::event::Event;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    /// Nama pilihan pengguna; kosong berarti ikut nama profil WhatsApp.
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub active: String,
    pub account: Vec<Entry>,
}

/// Ringkasan akun untuk ditampilkan.
#[derive(Debug, Clone)]
pub struct Info {
    pub id: String,
    pub name: String,
    pub phone: String,
    pub state: &'static str,
    pub unread: usize,
    pub active: bool,
}

fn valid(id: &str) -> bool {
    !id.is_empty() && id.len() <= 8 && id.bytes().all(|b| b.is_ascii_digit())
}

impl Saved {
    pub fn load(dir: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(dir.join("accounts.toml")) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).context(tr!("accounts.toml tidak bisa dibuka")),
        };
        let saved: Self = toml::from_str(&text).context(tr!("accounts.toml tidak bisa dibaca"))?;
        // Id menjadi nama folder, jadi jangan terima yang aneh-aneh.
        if let Some(bad) = saved.account.iter().find(|a| !valid(&a.id)) {
            bail!(tr!("id akun \"{}\" di accounts.toml tidak valid", bad.id));
        }
        Ok(saved)
    }

    fn save(&self, dir: &Path) -> Result<()> {
        let temp = dir.join("accounts.toml.baru");
        std::fs::write(&temp, toml::to_string_pretty(self)?)?;
        Ok(std::fs::rename(temp, dir.join("accounts.toml"))?)
    }
}

pub fn folder(dir: &Path, id: &str) -> PathBuf {
    dir.join("accounts").join(id)
}

/// Versi awal menyimpan satu akun langsung di folder data. Pindahkan jadi akun 1.
fn migrate(dir: &Path) -> Result<()> {
    const FILES: [&str; 7] = [
        "session.db-wal",
        "session.db-shm",
        "session.db",
        "chats.db-wal",
        "chats.db-shm",
        "chats.db",
        "media",
    ];
    let old = ["session.db", "chats.db"]
        .iter()
        .any(|f| dir.join(f).exists());
    if !old || dir.join("accounts.toml").exists() {
        return Ok(());
    }
    let to = folder(dir, "1");
    std::fs::create_dir_all(&to)?;
    for f in FILES {
        // Yang sudah pindah dilewati, supaya pemindahan yang terputus bisa dilanjutkan.
        if dir.join(f).exists() && !to.join(f).exists() {
            std::fs::rename(dir.join(f), to.join(f)).with_context(|| tr!("memindahkan {}", f))?;
        }
    }
    Ok(())
}

pub struct Slot {
    entry: Entry,
    pub app: App,
    cmd: UnboundedSender<Cmd>,
    task: JoinHandle<()>,
    /// Sedang dihapus; disembunyikan sampai koneksinya benar-benar berhenti.
    leaving: bool,
}

pub struct Hub {
    pub slots: Vec<Slot>,
    active: usize,
    /// Akun yang dibuka sebelumnya, untuk kembali dari layar login.
    previous: Option<String>,
    /// Kosong di mode demo: tidak ada yang ditulis ke disk.
    dir: Option<PathBuf>,
    tx: UnboundedSender<(String, Ev)>,
    focused: bool,
    /// Nomor akun tertinggi yang pernah dipakai.
    last: u32,
}

impl Hub {
    pub fn open(
        dir: Option<PathBuf>,
        cfg: Config,
    ) -> Result<(Self, UnboundedReceiver<(String, Ev)>)> {
        let (tx, rx) = unbounded_channel();
        let mut hub = Self {
            slots: vec![],
            active: 0,
            previous: None,
            dir,
            tx,
            focused: true,
            last: 0,
        };
        let mut saved = match &hub.dir {
            Some(dir) => {
                migrate(dir)?;
                Saved::load(dir)?
            }
            None => Saved {
                active: "1".into(),
                account: ["1", "2"]
                    .map(|id| Entry {
                        id: id.into(),
                        label: String::new(),
                    })
                    .into(),
            },
        };
        if saved.account.is_empty() {
            saved.account.push(Entry {
                id: "1".into(),
                label: String::new(),
            });
        }
        for entry in saved.account {
            hub.last = hub.last.max(entry.id.parse().unwrap_or(0));
            let name = entry.id.clone();
            let slot = hub
                .start(entry, cfg.clone())
                .with_context(|| tr!("membuka akun {}", name))?;
            hub.slots.push(slot);
        }
        hub.active = hub
            .slots
            .iter()
            .position(|s| s.entry.id == saved.active)
            .unwrap_or(0);
        for (i, s) in hub.slots.iter_mut().enumerate() {
            if i != hub.active {
                s.app.background();
            }
        }
        hub.save();
        hub.refresh();
        Ok((hub, rx))
    }

    fn start(&self, entry: Entry, cfg: Config) -> Result<Slot> {
        let (cmd, cmds) = unbounded_channel();
        let (ev, mut evs) = unbounded_channel();
        let demo = self.dir.is_none();
        let (store, task) = match &self.dir {
            Some(base) => {
                let dir = folder(base, &entry.id);
                let media = dir.join("media");
                std::fs::create_dir_all(&media)?;
                config::private(&dir);
                let store = Arc::new(Store::open(&dir.join("chats.db"))?);
                config::private(&dir.join("chats.db"));
                store.fail_pending()?;
                let paths = Paths {
                    session: dir.join("session.db"),
                    media,
                };
                (store.clone(), tokio::spawn(wa::run(store, paths, ev, cmds)))
            }
            None => {
                let store = Arc::new(Store::memory()?);
                match entry.id.as_str() {
                    "1" => demo::seed(&store)?,
                    "2" => demo::seed_shop(&store)?,
                    _ => {}
                }
                (store.clone(), tokio::spawn(demo::run(store, ev, cmds)))
            }
        };
        // Beri nama pengirim pada setiap peristiwa, lalu gabungkan jadi satu aliran.
        let (tx, id) = (self.tx.clone(), entry.id.clone());
        tokio::spawn(async move {
            while let Some(e) = evs.recv().await {
                let _ = tx.send((id.clone(), e));
            }
        });
        let base = self.dir.clone().unwrap_or_default();
        let app = App::new(store, cfg, base, cmd.clone(), demo);
        Ok(Slot {
            entry,
            app,
            cmd,
            task,
            leaving: false,
        })
    }

    pub fn app(&mut self) -> &mut App {
        &mut self.slots[self.active].app
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| s.entry.id == id && !s.leaving)
    }

    /// Salin daftar akun terbaru ke layar yang sedang tampil.
    pub fn refresh(&mut self) {
        let active = self.active;
        let list = self
            .slots
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.leaving)
            .map(|(i, s)| {
                let a = &s.app;
                let phone = if a.me.is_empty() {
                    String::new()
                } else {
                    pretty_jid(&a.me)
                };
                let name = [&s.entry.label, &a.me_name, &phone]
                    .into_iter()
                    .find(|n| !n.is_empty())
                    .map_or_else(|| tr!("Akun {}", s.entry.id), Clone::clone);
                Info {
                    id: s.entry.id.clone(),
                    name,
                    phone,
                    state: match a.conn {
                        Conn::Online => tr!("tersambung"),
                        Conn::Pairing => tr!("belum tertaut"),
                        Conn::Connecting => tr!("menyambung"),
                        Conn::Offline(_) => tr!("terputus"),
                    },
                    unread: a.unread(),
                    active: i == active,
                }
            })
            .collect();
        self.app().accounts = list;
    }

    fn save(&mut self) {
        let Some(dir) = self.dir.clone() else { return };
        let saved = Saved {
            active: self.slots[self.active].entry.id.clone(),
            account: self
                .slots
                .iter()
                .filter(|s| !s.leaving)
                .map(|s| s.entry.clone())
                .collect(),
        };
        if let Err(e) = saved.save(&dir) {
            self.app().toast(
                tr!("Daftar akun tidak tersimpan: {}", format!("{:#}", e)),
                true,
            );
        }
    }

    fn switch(&mut self, to: usize) {
        if to == self.active {
            return;
        }
        let old = &mut self.slots[self.active];
        old.app.background();
        let shared = (old.app.cfg.clone(), old.app.theme, old.app.picker.clone());
        if !old.leaving {
            self.previous = Some(old.entry.id.clone());
        }
        self.active = to;
        let focused = self.focused;
        let app = self.app();
        (app.cfg, app.theme, app.picker) = shared;
        app.foreground(focused);
        self.save();
    }

    fn add(&mut self) {
        // Nomor selalu naik, dan folder yang masih ada tidak pernah dipakai ulang.
        let taken = |n: u32| {
            let dir = self.dir.as_ref();
            dir.is_some_and(|d| folder(d, &n.to_string()).exists())
        };
        let n = (self.last + 1..)
            .find(|n| !taken(*n))
            .unwrap_or(self.last + 1);
        self.last = n;
        let entry = Entry {
            id: n.to_string(),
            label: String::new(),
        };
        let cfg = self.app().cfg.clone();
        match self.start(entry, cfg) {
            Ok(slot) => {
                self.slots.push(slot);
                self.switch(self.slots.len() - 1);
            }
            Err(e) => self
                .app()
                .toast(tr!("Akun baru gagal dibuat: {}", format!("{:#}", e)), true),
        }
    }

    fn remove(&mut self, id: &str) {
        let Some(i) = self.index(id) else { return };
        let offline = !matches!(self.slots[i].app.conn, Conn::Online | Conn::Pairing);
        self.slots[i].leaving = true;
        let _ = self.slots[i].cmd.send(Cmd::Forget);
        if i == self.active {
            let back = self.previous.clone().and_then(|p| self.index(&p));
            match back.or_else(|| self.slots.iter().position(|s| !s.leaving)) {
                Some(next) => self.switch(next),
                None => self.add(),
            }
        }
        self.save();
        if offline {
            let text = tr!("Akun dihapus saat terputus. Cek juga Perangkat tertaut di HP-mu.");
            self.app().toast(text, true);
        }
    }

    /// Jalankan permintaan soal akun yang dibuat dari layar aktif.
    pub fn requests(&mut self) {
        let Some(r) = self.app().request.take() else {
            return;
        };
        match r {
            Request::Add => self.add(),
            Request::Remove(id) => self.remove(&id),
            Request::Switch(id) => {
                if let Some(i) = self.index(&id) {
                    self.switch(i);
                }
            }
            Request::Back => {
                let back = self.previous.clone().and_then(|p| self.index(&p));
                let other =
                    (0..self.slots.len()).find(|i| *i != self.active && !self.slots[*i].leaving);
                if let Some(i) = back.filter(|i| *i != self.active).or(other) {
                    self.switch(i);
                }
            }
            Request::Rename(id, label) => {
                if let Some(i) = self.index(&id) {
                    self.slots[i].entry.label = clean_line(&label).chars().take(24).collect();
                    self.save();
                }
            }
        }
    }

    /// Pilih akun dari baris perintah, lewat nomor urut atau namanya.
    pub fn choose(&mut self, wanted: &str) -> Result<()> {
        let w = wanted.to_lowercase();
        let i = self
            .slots
            .iter()
            .position(|s| s.entry.id == w || s.entry.label.to_lowercase() == w)
            .with_context(|| tr!("Akun \"{}\" tidak ada. Lihat wscake --status.", wanted))?;
        self.switch(i);
        Ok(())
    }

    /// Titipan dari `wscake send` saat tampilan ini sedang terbuka.
    pub fn remote(&mut self, job: Job, reply: Reply) {
        let slot = self.index(&job.account).map(|i| &self.slots[i]);
        match slot {
            Some(s) if s.app.conn == Conn::Online => {
                let _ = s.cmd.send(Cmd::Remote {
                    to: job.to,
                    text: job.text,
                    file: job.file,
                    reply,
                });
            }
            _ => {
                let _ = reply.send(Err(tr!("Belum tersambung.").into()));
            }
        }
    }

    pub fn event(&mut self, id: &str, ev: Ev) {
        let Some(i) = self.slots.iter().position(|s| s.entry.id == id) else {
            return;
        };
        match ev {
            Ev::Stopped if self.slots[i].leaving => self.discard(i),
            Ev::Stopped => {}
            ev => {
                if let Ev::Me { jid, .. } = &ev
                    && self
                        .slots
                        .iter()
                        .any(|s| s.entry.id != id && !s.leaving && s.app.me == *jid)
                {
                    let text = tr!("Nomor ini sudah tertaut di akun lain dalam daftar.");
                    self.slots[i].app.toast(text, true);
                }
                self.slots[i].app.backend(ev);
            }
        }
    }

    fn discard(&mut self, i: usize) {
        let slot = self.slots.remove(i);
        if i < self.active {
            self.active -= 1;
        }
        let id = slot.entry.id.clone();
        // Lepaskan arsip dulu supaya berkasnya tidak sedang dipakai.
        drop(slot);
        if let Some(dir) = &self.dir
            && let Err(e) = std::fs::remove_dir_all(folder(dir, &id))
        {
            self.app()
                .toast(tr!("Folder akun {} belum terhapus: {}", id, e), true);
        }
    }

    pub fn input(&mut self, e: Event) {
        match e {
            Event::FocusGained => self.focused = true,
            Event::FocusLost => self.focused = false,
            _ => {}
        }
        self.app().input(e);
    }

    pub fn tick(&mut self) {
        self.slots.iter_mut().for_each(|s| s.app.tick());
    }

    pub fn dirty(&self) -> bool {
        self.slots.iter().any(|s| s.app.dirty)
    }

    pub fn reload(&mut self) {
        self.slots
            .iter_mut()
            .filter(|s| s.app.dirty)
            .for_each(|s| s.app.reload());
    }

    /// Notifikasi dari semua akun, dengan nama akunnya kalau lebih dari satu.
    pub fn notices(&mut self) -> Vec<(String, String)> {
        let names: Vec<_> = self
            .app()
            .accounts
            .iter()
            .map(|a| (a.id.clone(), a.name.clone()))
            .collect();
        let mut out = vec![];
        for s in &mut self.slots {
            let name = names
                .iter()
                .find(|n| n.0 == s.entry.id)
                .filter(|_| names.len() > 1);
            for (title, body) in s.app.notices.drain(..) {
                let title = name.map_or(title.clone(), |n| format!("{title} ({})", n.1));
                out.push((title, body));
            }
        }
        out
    }

    /// Tutup semua koneksi dengan rapi, dan tuntaskan akun yang sedang dihapus.
    pub async fn close(mut self) {
        for s in &self.slots {
            let _ = s.cmd.send(Cmd::Quit);
        }
        let end = tokio::time::Instant::now() + Duration::from_secs(12);
        for s in &mut self.slots {
            let _ = tokio::time::timeout_at(end, &mut s.task).await;
        }
        while let Some(i) = self.slots.iter().position(|s| s.leaving) {
            self.discard(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Overlay;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let n = N.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("wscake-uji-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn old_layout_becomes_account_one() {
        let t = Temp::new();
        std::fs::create_dir(t.0.join("media")).unwrap();
        std::fs::write(t.0.join("media/a.jpg"), "x").unwrap();
        std::fs::write(t.0.join("session.db"), "kunci").unwrap();
        std::fs::write(t.0.join("session.db-wal"), "wal").unwrap();
        migrate(&t.0).unwrap();
        migrate(&t.0).unwrap();
        let to = folder(&t.0, "1");
        assert_eq!(
            std::fs::read_to_string(to.join("session.db")).unwrap(),
            "kunci"
        );
        assert!(to.join("session.db-wal").exists() && to.join("media/a.jpg").exists());
        assert!(!t.0.join("session.db").exists());
    }

    #[test]
    fn list_round_trips_and_rejects_paths() {
        let t = Temp::new();
        let s = Saved {
            active: "2".into(),
            account: vec![Entry {
                id: "2".into(),
                label: "Kerja".into(),
            }],
        };
        s.save(&t.0).unwrap();
        assert_eq!(Saved::load(&t.0).unwrap(), s);
        std::fs::write(t.0.join("accounts.toml"), "[[account]]\nid = \"../..\"").unwrap();
        assert!(Saved::load(&t.0).is_err());
    }

    async fn pump(hub: &mut Hub, rx: &mut UnboundedReceiver<(String, Ev)>) {
        hub.requests();
        while let Ok(Some((id, e))) =
            tokio::time::timeout(Duration::from_millis(80), rx.recv()).await
        {
            hub.event(&id, e);
        }
        hub.refresh();
    }

    #[tokio::test]
    async fn add_switch_rename_remove() {
        let (mut hub, mut rx) = Hub::open(None, Config::default()).unwrap();
        pump(&mut hub, &mut rx).await;
        assert_eq!(hub.app().accounts.len(), 2);
        assert!(
            hub.app().accounts[1].unread > 0,
            "akun lain tetap menerima pesan"
        );

        hub.app().cfg.theme = "matcha".into();
        hub.app().request = Some(Request::Switch("2".into()));
        pump(&mut hub, &mut rx).await;
        assert!(hub.app().accounts[1].active);
        assert_eq!(hub.app().cfg.theme, "matcha", "pengaturan dipakai bersama");

        hub.app().request = Some(Request::Rename("2".into(), "Kerja".into()));
        pump(&mut hub, &mut rx).await;
        assert_eq!(hub.app().accounts[1].name, "Kerja");

        hub.app().show(Overlay::Accounts);
        assert_eq!(hub.app().osel, 1, "sorotan mulai dari akun aktif");
        hub.app().request = Some(Request::Add);
        pump(&mut hub, &mut rx).await;
        assert!(hub.app().in_login() && hub.app().qr.is_some());
        hub.app().request = Some(Request::Back);
        pump(&mut hub, &mut rx).await;
        assert_eq!(hub.slots[hub.active].entry.id, "2");

        for id in ["2", "3", "1"] {
            hub.app().request = Some(Request::Remove(id.into()));
            pump(&mut hub, &mut rx).await;
        }
        assert_eq!(hub.slots.len(), 1, "selalu ada satu tempat untuk login");
        assert!(hub.app().in_login());
        hub.close().await;
    }
}
