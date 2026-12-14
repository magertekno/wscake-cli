//! Perintah tanpa tampilan: kirim, baca, cari, ekspor, dan pantau dari skrip.

use crate::accounts::{Saved, folder};
use crate::lang;
use crate::model::*;
use crate::store::{Store, Target};
use crate::wa::{self, Cmd, Conn, Ev, Paths};
use crate::{config, ui::conversation::local};
use anyhow::{Context, Result, bail};
use clap::{
    Arg, ArgAction, Command, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum,
};
use serde::{Deserialize, Serialize};
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// Batas panjang satu pesan teks.
const MAX_TEXT: usize = 60_000;

#[derive(Parser)]
#[command(
    name = "wscake",
    version,
    about = "WhatsApp di terminal, manis seperti kue."
)]
pub struct Args {
    #[command(subcommand)]
    pub task: Option<Task>,
    /// Coba tampilannya dengan akun karangan, tanpa jaringan
    #[arg(long)]
    pub demo: bool,
    /// Folder untuk sesi, arsip, dan pengaturan
    #[arg(long, value_name = "FOLDER", global = true)]
    pub data_dir: Option<PathBuf>,
    /// Bahasa tampilan: id, en, zh, atau ja
    #[arg(long, value_name = "BAHASA", global = true, value_parser = ["id", "en", "zh", "ja"])]
    pub lang: Option<String>,
    /// Nomor urut atau nama akun; bawaannya akun yang terakhir dibuka
    #[arg(long, value_name = "AKUN", global = true)]
    pub account: Option<String>,
    /// Pakai tema ini: stroberi, matcha, cokelat, bluberi, atau vanila
    #[arg(long, value_name = "NAMA")]
    pub theme: Option<String>,
    /// Tampilkan folder data dan akun yang tertaut, lalu selesai
    #[arg(long)]
    pub status: bool,
    /// Catat lebih banyak ke wscake.log (bisa memuat nomor telepon)
    #[arg(long)]
    pub verbose: bool,
}

#[derive(Subcommand)]
pub enum Task {
    /// Kirim pesan atau berkas; teksnya boleh datang dari pipa
    Send {
        /// Nama chat, nomor telepon, atau "me" untuk catatan pribadi
        #[arg(value_name = "TUJUAN")]
        to: String,
        /// Isi pesan; tanpa ini, teks dibaca dari masukan
        #[arg(value_name = "TEKS")]
        text: Option<String>,
        /// Lampirkan berkas ini; teksnya jadi keterangan
        #[arg(short, long, value_name = "BERKAS")]
        file: Option<PathBuf>,
    },
    /// Daftar chat dari arsip, tanpa menyambung
    Chats {
        /// Hanya yang belum dibaca
        #[arg(short, long)]
        unread: bool,
        /// Keluaran JSON, satu objek per baris
        #[arg(long)]
        json: bool,
    },
    /// Baca pesan terakhir sebuah chat tanpa menandainya dibaca
    Read {
        /// Nama chat, nomor telepon, atau "me" untuk catatan pribadi
        #[arg(value_name = "CHAT")]
        chat: String,
        /// Jumlah pesan
        #[arg(short = 'n', long, value_name = "N", default_value_t = 20)]
        count: usize,
        /// Keluaran JSON, satu objek per baris
        #[arg(long)]
        json: bool,
    },
    /// Cari teks di semua chat
    Search {
        /// Kata atau kalimat yang dicari
        #[arg(value_name = "TEKS")]
        words: String,
        /// Jumlah pesan
        #[arg(short = 'n', long, value_name = "N", default_value_t = 30)]
        count: usize,
        /// Keluaran JSON, satu objek per baris
        #[arg(long)]
        json: bool,
    },
    /// Simpan seluruh isi chat ke berkas
    Export {
        /// Nama chat, nomor telepon, atau "me" untuk catatan pribadi
        #[arg(value_name = "CHAT")]
        chat: String,
        /// Bentuk berkas: md, txt, csv, atau json
        #[arg(short, long, value_enum, value_name = "BENTUK", default_value = "md")]
        format: Format,
        /// Tulis ke berkas ini, bukan ke layar
        #[arg(short, long, value_name = "BERKAS")]
        output: Option<PathBuf>,
    },
    /// Tampilkan pesan baru terus-menerus sampai dihentikan
    Watch {
        /// Keluaran JSON, satu objek per baris
        #[arg(long)]
        json: bool,
    },
}

#[derive(Clone, Copy, ValueEnum, PartialEq)]
pub enum Format {
    Md,
    Txt,
    Csv,
    Json,
}

// ---- Bantuan dalam empat bahasa ----

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

fn translate(c: Command) -> Command {
    let about = c.get_about().map(|a| leak(a.to_string()));
    let mut order = 0;
    let mut c = c
        .mut_args(|a| {
            order += 1;
            let heading = if a.is_positional() {
                tr!("Isian")
            } else {
                tr!("Opsi")
            };
            let help = a.get_help().map(|h| lang::get(leak(h.to_string())));
            let name = a
                .get_value_names()
                .and_then(|n| n.first())
                .map(|n| lang::get(leak(n.to_string())));
            let takes = a.get_action().takes_values();
            let a = a
                .help_heading(heading)
                .help(help.unwrap_or_default())
                .display_order(order);
            match name {
                Some(n) if takes => a.value_name(n).hide_possible_values(true),
                _ => a,
            }
        })
        .mut_subcommands(translate)
        .disable_help_flag(true)
        .disable_version_flag(true)
        .disable_help_subcommand(true)
        .subcommand_help_heading(tr!("Perintah"))
        .help_template(concat!("{about-with-newline}\n", "{usage}\n\n{all-args}"))
        .arg(
            Arg::new("help")
                .short('h')
                .long("help")
                .action(ArgAction::Help)
                .help_heading(tr!("Opsi"))
                .help(tr!("Tampilkan bantuan ini")),
        );
    if c.get_version().is_some() {
        c = c.arg(
            Arg::new("version")
                .short('V')
                .long("version")
                .action(ArgAction::Version)
                .help_heading(tr!("Opsi"))
                .help(tr!("Tampilkan versi")),
        );
    }
    match about {
        Some(a) => c.about(lang::get(a)),
        None => c,
    }
}

/// Teks bantuan yang ditulis sebagai komentar dokumen, untuk diperiksa terhadap CSV.
#[cfg(test)]
pub fn help_texts() -> Vec<String> {
    fn walk(c: &Command, out: &mut Vec<String>) {
        out.extend(c.get_about().map(ToString::to_string));
        for a in c.get_arguments() {
            out.extend(a.get_help().map(ToString::to_string));
            if a.get_action().takes_values() {
                out.extend(
                    a.get_value_names()
                        .into_iter()
                        .flatten()
                        .map(|n| n.to_string()),
                );
            }
        }
        c.get_subcommands().for_each(|s| walk(s, out));
    }
    let mut out = vec![];
    walk(&Args::command(), &mut out);
    out
}

/// Bahasa harus sudah dipilih sebelum bantuan ditampilkan, jadi intip dulu argumennya.
fn peek(name: &str) -> Option<String> {
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if a == "--" {
            break;
        }
        if a == name {
            return it.next();
        }
        if let Some(v) = a.strip_prefix(name).and_then(|r| r.strip_prefix('=')) {
            return Some(v.into());
        }
    }
    None
}

pub fn parse() -> Result<Args> {
    let dir = peek("--data-dir").map_or_else(config::data_dir, |d| Ok(d.into()));
    let saved = dir
        .as_ref()
        .ok()
        .and_then(|d| config::Config::load(d).ok())
        .map(|c| c.language)
        .filter(|l| !l.is_empty());
    let id = peek("--lang").or(saved);
    lang::set(id.as_deref().unwrap_or_else(|| lang::detect()));
    if let Ok(d) = &dir {
        lang::customize(&d.join("strings.csv")).context("strings.csv")?;
    }
    let m = translate(Args::command()).get_matches();
    Ok(Args::from_arg_matches(&m)?)
}

// ---- Menjalankan perintah ----

/// Kunci folder data. `None` berarti wscake lain sedang memakainya.
pub fn lock(dir: &Path) -> Result<Option<std::fs::File>> {
    let f = std::fs::File::create(dir.join("wscake.lock"))?;
    // Lewat rustix, karena `File::try_lock` milik std tidak ada di semua sistem.
    #[cfg(unix)]
    let free = {
        use rustix::fs::{FlockOperation, flock};
        match flock(&f, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => true,
            Err(rustix::io::Errno::WOULDBLOCK) => false,
            Err(e) => return Err(std::io::Error::from(e)).context("wscake.lock"),
        }
    };
    #[cfg(not(unix))]
    let free = match f.try_lock() {
        Ok(()) => true,
        Err(std::fs::TryLockError::WouldBlock) => false,
        Err(std::fs::TryLockError::Error(e)) => return Err(e).context("wscake.lock"),
    };
    Ok(free.then_some(f))
}

/// Nomor akun dari `--account`, atau yang terakhir dibuka.
fn pick(dir: &Path, wanted: Option<&str>) -> Result<String> {
    let saved = Saved::load(dir)?;
    let Some(w) = wanted else {
        if saved.active.is_empty() {
            bail!(tr!("Belum ada akun. Buka wscake dulu untuk menautkannya."));
        }
        return Ok(saved.active);
    };
    let found = saved
        .account
        .iter()
        .find(|a| a.id == w || (!a.label.is_empty() && a.label.to_lowercase() == w.to_lowercase()));
    match found {
        Some(a) => Ok(a.id.clone()),
        None => bail!(tr!("Akun \"{}\" tidak ada. Lihat wscake --status.", w)),
    }
}

pub async fn run(task: Task, dir: &Path, account: Option<&str>) -> Result<()> {
    let id = pick(dir, account)?;
    let home = folder(dir, &id);
    let archive = home.join("chats.db");
    if !archive.exists() {
        bail!(tr!("Belum ada akun. Buka wscake dulu untuk menautkannya."));
    }
    let store = Arc::new(Store::open(&archive)?);
    // Pesan sementara yang sudah habis waktunya jangan ikut terbaca.
    let _ = store.purge(chrono::Utc::now().timestamp());
    let mut out = std::io::stdout().lock();
    let done = match task {
        Task::Send { to, text, file } => {
            drop(out);
            return send(dir, &home, id, store, to, text, file).await;
        }
        Task::Watch { json } => {
            drop(out);
            return watch(dir, &home, store, json).await;
        }
        Task::Chats { unread, json } => chats(&store, unread, json, &mut out),
        Task::Read { chat, count, json } => {
            let chat = here(&store, &chat)?;
            let all = store.messages(&chat, count)?;
            all.iter()
                .try_for_each(|m| print(&store, m, json, false, &mut out))
        }
        Task::Search { words, count, json } => {
            let mut all = store.search(&words, count)?;
            all.reverse();
            all.iter()
                .try_for_each(|m| print(&store, m, json, true, &mut out))
        }
        Task::Export {
            chat,
            format,
            output,
        } => {
            let chat = here(&store, &chat)?;
            match output {
                None => export(&store, &chat, format, &mut out),
                Some(path) => {
                    let mut f = std::io::BufWriter::new(std::fs::File::create(&path)?);
                    config::private(&path);
                    export(&store, &chat, format, &mut f)?;
                    f.flush()?;
                    eprintln!("{}", tr!("Tersimpan di {}", path.display()));
                    Ok(())
                }
            }
        }
    };
    match done {
        // `wscake read … | head` menutup pipanya lebih dulu; itu bukan kegagalan.
        Err(e) if broken_pipe(&e) => Ok(()),
        other => other,
    }
}

fn broken_pipe(e: &anyhow::Error) -> bool {
    e.downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::BrokenPipe)
}

fn here(store: &Store, name: &str) -> Result<String> {
    match store.resolve(name)? {
        Target::Chat(j) => Ok(j),
        Target::Phone(p) => bail!(tr!("\"{}\" tidak ada di daftar chat.", format!("+{p}"))),
    }
}

fn person(store: &Store, jid: &str, from_me: bool) -> String {
    if from_me {
        tr!("Kamu").into()
    } else {
        store.name_of(jid)
    }
}

fn title(store: &Store, jid: &str) -> String {
    if store.meta("me").as_deref() == Some(jid) {
        tr!("Catatan pribadi").into()
    } else {
        store.name_of(jid)
    }
}

/// Isi pesan sebagai teks, dengan keterangan jenisnya kalau bukan teks biasa.
fn content(m: &Msg) -> String {
    let label = match m.kind {
        Kind::Text | Kind::System => String::new(),
        _ => format!("[{}]", m.kind.label()),
    };
    let parts = [label.as_str(), &m.detail, &m.text];
    let parts: Vec<_> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    parts.join(" ")
}

#[derive(Serialize)]
struct Row<'a> {
    time: String,
    chat: &'a str,
    chat_name: String,
    id: &'a str,
    sender: &'a str,
    sender_name: String,
    from_me: bool,
    kind: String,
    text: &'a str,
    detail: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply_to: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<&'a str>,
}

fn row<'a>(store: &Store, m: &'a Msg) -> Row<'a> {
    Row {
        time: local(m.ts).to_rfc3339(),
        chat: &m.chat,
        chat_name: title(store, &m.chat),
        id: &m.id,
        sender: &m.sender,
        sender_name: store.name_of(&m.sender),
        from_me: m.from_me,
        kind: format!("{:?}", m.kind).to_lowercase(),
        text: &m.text,
        detail: &m.detail,
        reply_to: m.quote.as_ref().map(|q| q.id.as_str()),
        file: m.file.as_deref(),
    }
}

fn print(store: &Store, m: &Msg, json: bool, chat: bool, out: &mut impl Write) -> Result<()> {
    if json {
        return Ok(writeln!(out, "{}", serde_json::to_string(&row(store, m))?)?);
    }
    let mut who = person(store, &m.sender, m.from_me);
    if chat && (m.from_me || is_group(&m.chat)) {
        who = format!("{who} → {}", title(store, &m.chat));
    }
    let text = content(m).replace('\n', "\n    ");
    Ok(writeln!(
        out,
        "{}  {who}: {text}",
        local(m.ts).format("%d/%m %H:%M")
    )?)
}

fn chats(store: &Store, unread: bool, json: bool, out: &mut impl Write) -> Result<()> {
    let names = store.names()?;
    for c in store.chats()?.iter().filter(|c| !unread || c.unread > 0) {
        let name = match names.get(&c.jid) {
            Some(n) if c.name.is_empty() && store.meta("me").as_ref() != Some(&c.jid) => n.clone(),
            _ => title(store, &c.jid),
        };
        if json {
            let v = serde_json::json!({"chat": c.jid, "name": name, "unread": c.unread,
                "time": local(c.ts).to_rfc3339(), "pinned": c.pinned, "muted": c.muted,
                "archived": c.archived, "last": c.last});
            writeln!(out, "{v}")?;
        } else {
            let n = match c.unread {
                0 => String::new(),
                n => format!("  ({n})"),
            };
            let when = if c.ts > 0 {
                local(c.ts).format("%d/%m %H:%M").to_string()
            } else {
                " ".repeat(11)
            };
            writeln!(out, "{when}  {name}{n}")?;
        }
    }
    Ok(())
}

fn csv(s: &str) -> String {
    if s.contains(['"', ',', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.into()
    }
}

fn export(store: &Store, chat: &str, format: Format, out: &mut impl Write) -> Result<()> {
    let all = store.messages(chat, i64::MAX as usize)?;
    match format {
        Format::Md => writeln!(out, "# {}", title(store, chat))?,
        Format::Csv => writeln!(out, "time,sender,kind,text,detail,file")?,
        Format::Txt | Format::Json => {}
    }
    let mut day = None;
    for m in &all {
        let at = local(m.ts);
        let who = person(store, &m.sender, m.from_me);
        match format {
            Format::Json => print(store, m, true, false, out)?,
            Format::Txt => {
                let t = at.format("%Y-%m-%d %H:%M");
                writeln!(out, "[{t}] {who}: {}", content(m))?;
            }
            Format::Csv => {
                let r = row(store, m);
                let cells = [&r.time, &who, &r.kind, &m.text, &m.detail];
                let cells: Vec<_> = cells.into_iter().map(|c| csv(c)).collect();
                let file = csv(r.file.unwrap_or(""));
                writeln!(out, "{},{file}", cells.join(","))?;
            }
            Format::Md => {
                if day != Some(at.date_naive()) {
                    day = Some(at.date_naive());
                    writeln!(out, "\n## {}\n", at.format("%Y-%m-%d"))?;
                }
                if let Some(q) = &m.quote {
                    let text = q.text.replace('\n', " ");
                    writeln!(out, "> {}: {text}\n", store.name_of(&q.sender))?;
                }
                let text = content(m).replace('\n', "  \n");
                writeln!(out, "**{who}** `{}`  \n{text}\n", at.format("%H:%M"))?;
            }
        }
    }
    Ok(())
}

/// Ekspor dari dalam tampilan, sebagai Markdown.
pub fn export_to(store: &Store, chat: &str, dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let name: String = title(store, chat)
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .take(40)
        .collect();
    let now = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let path = dir.join(format!("{}-{now}.md", name.trim_matches('-')));
    let mut f = std::io::BufWriter::new(std::fs::File::create(&path)?);
    config::private(&path);
    export(store, chat, Format::Md, &mut f)?;
    f.flush()?;
    Ok(path)
}

// ---- Kirim dan pantau ----

/// Titipan untuk wscake yang sedang terbuka.
#[derive(Debug, Serialize, Deserialize)]
pub struct Job {
    pub account: String,
    pub to: String,
    pub text: String,
    pub file: Option<PathBuf>,
}

pub type Reply = UnboundedSender<Result<String, String>>;

async fn send(
    dir: &Path,
    home: &Path,
    account: String,
    store: Arc<Store>,
    to: String,
    text: Option<String>,
    file: Option<PathBuf>,
) -> Result<()> {
    let piped = text.as_deref() == Some("-") || (text.is_none() && file.is_none());
    let text = if piped {
        let mut s = String::new();
        if text.is_none() && std::io::stdin().is_terminal() {
            bail!(tr!("Tulis pesannya, atau alirkan lewat pipa."));
        }
        // Satu bita lebih, supaya teks yang kepanjangan ketahuan.
        let most = MAX_TEXT as u64 + 1;
        std::io::stdin().take(most).read_to_string(&mut s)?;
        s
    } else {
        text.unwrap_or_default()
    };
    let text = text.trim_end().to_string();
    if text.len() > MAX_TEXT {
        bail!(tr!(
            "Teksnya terlalu panjang. Kirim sebagai berkas dengan --file."
        ));
    }
    if text.is_empty() && file.is_none() {
        bail!(tr!("Pesannya kosong."));
    }
    let file = match file {
        Some(f) => Some(f.canonicalize().with_context(|| f.display().to_string())?),
        None => None,
    };
    let (to, number) = match store.resolve(&to)? {
        Target::Chat(j) => (j, false),
        Target::Phone(p) => (p, true),
    };
    let job = Job {
        account,
        to,
        text,
        file,
    };
    let name = match lock(dir)? {
        Some(_lock) => {
            let mut live = Live::start(home, store).await?;
            let sent = live.send(job).await;
            live.stop().await;
            sent?
        }
        None => hand_over(dir, &job).await?,
    };
    let name = if number && !name.starts_with('+') {
        format!("{name} ({})", tr!("nomor baru"))
    } else {
        name
    };
    eprintln!("{}", tr!("Terkirim ke {}", name));
    Ok(())
}

/// Sambungan tanpa tampilan.
struct Live {
    cmd: UnboundedSender<Cmd>,
    ev: UnboundedReceiver<Ev>,
    task: tokio::task::JoinHandle<()>,
}

impl Live {
    async fn start(home: &Path, store: Arc<Store>) -> Result<Self> {
        let paths = Paths {
            session: home.join("session.db"),
            media: home.join("media"),
        };
        std::fs::create_dir_all(&paths.media)?;
        let (cmd, cmds) = unbounded_channel();
        let (tx, ev) = unbounded_channel();
        let task = tokio::spawn(wa::run(store, paths, tx, cmds));
        let mut live = Self { cmd, ev, task };
        let ready = tokio::time::timeout(Duration::from_secs(45), async {
            let mut why = String::new();
            while let Some(e) = live.ev.recv().await {
                match e {
                    Ev::Conn(Conn::Online) => return Ok(()),
                    Ev::Conn(Conn::Pairing) => bail!(tr!("Akun ini belum tertaut.")),
                    Ev::Error(e) => why = e,
                    _ => {}
                }
            }
            bail!("{why}")
        })
        .await;
        match ready {
            Ok(Ok(())) => {
                // Skrip yang mengirim pesan tidak berarti kita sedang online.
                let _ = live.cmd.send(Cmd::Online(false));
                Ok(live)
            }
            Ok(Err(e)) => {
                live.stop().await;
                Err(e)
            }
            Err(_) => {
                live.stop().await;
                bail!(tr!("WhatsApp tidak menjawab. Periksa sambungan internet."))
            }
        }
    }

    async fn send(&mut self, job: Job) -> Result<String> {
        let (reply, mut answer) = unbounded_channel();
        let _ = self.cmd.send(Cmd::Remote {
            to: job.to,
            text: job.text,
            file: job.file,
            reply,
        });
        let done = tokio::time::timeout(Duration::from_secs(300), answer.recv()).await;
        match done.ok().flatten() {
            Some(Ok(name)) => {
                // Beri waktu kalau HP penerima meminta kunci ulang.
                tokio::time::sleep(Duration::from_secs(2)).await;
                Ok(name)
            }
            Some(Err(e)) => bail!(e),
            None => bail!(tr!("WhatsApp tidak menjawab. Periksa sambungan internet.")),
        }
    }

    async fn stop(self) {
        let _ = self.cmd.send(Cmd::Quit);
        let _ = tokio::time::timeout(Duration::from_secs(12), self.task).await;
    }
}

async fn watch(dir: &Path, home: &Path, store: Arc<Store>, json: bool) -> Result<()> {
    let started = chrono::Utc::now().timestamp();
    let mut at = store.newest_row()?;
    let guard = lock(dir)?;
    // Kalau wscake sedang terbuka, arsipnya sudah diisi olehnya; cukup diikuti.
    let mut live = match &guard {
        Some(_) => Some(Live::start(home, store.clone()).await?),
        None => None,
    };
    eprintln!("{}", tr!("Menunggu pesan baru. Ctrl+C untuk berhenti."));
    let mut tick = tokio::time::interval(Duration::from_millis(500));
    let result = loop {
        tokio::select! {
            r = tokio::signal::ctrl_c() => break r.map_err(Into::into),
            _ = tick.tick() => {}
        }
        if let Some(l) = &mut live {
            while let Ok(e) = l.ev.try_recv() {
                if let Ev::Error(e) = e {
                    eprintln!("{e}");
                }
            }
            if l.task.is_finished() {
                break Err(anyhow::anyhow!(tr!("Akun ini belum tertaut.")));
            }
        }
        let (next, new) = store.since(at)?;
        at = next;
        // Riwayat lama yang baru tiba dari HP bukan pesan baru.
        let mut out = std::io::stdout().lock();
        let wrote = new
            .iter()
            .filter(|m| m.ts >= started - 60)
            .try_for_each(|m| print(&store, m, json, true, &mut out))
            .and_then(|()| Ok(out.flush()?));
        match wrote {
            Ok(()) => {}
            Err(e) if broken_pipe(&e) => break Ok(()),
            Err(e) => break Err(e),
        }
    };
    if let Some(l) = live {
        l.stop().await;
    }
    result
}

// ---- Titipan ke wscake yang sedang terbuka ----

#[cfg(unix)]
async fn hand_over(dir: &Path, job: &Job) -> Result<String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let busy =
        tr!("wscake sedang terbuka tapi tidak menerima titipan. Tutup dulu, lalu coba lagi.");
    let mut s = tokio::net::UnixStream::connect(dir.join("wscake.sock"))
        .await
        .context(busy)?;
    s.write_all(&serde_json::to_vec(job)?).await?;
    s.shutdown().await?;
    let mut answer = vec![];
    s.read_to_end(&mut answer).await?;
    let answer: Result<String, String> = serde_json::from_slice(&answer).context(busy)?;
    answer.map_err(anyhow::Error::msg)
}

#[cfg(not(unix))]
async fn hand_over(_: &Path, _: &Job) -> Result<String> {
    bail!(tr!(
        "wscake sedang terbuka tapi tidak menerima titipan. Tutup dulu, lalu coba lagi."
    ))
}

/// Terima titipan selama tampilan terbuka. Soketnya hanya bisa dibuka pemilik folder.
#[cfg(unix)]
pub fn listen(dir: &Path) -> std::io::Result<UnboundedReceiver<(Job, Reply)>> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let path = dir.join("wscake.sock");
    // Kuncinya sudah kita pegang, jadi soket yang tertinggal pasti basi.
    let _ = std::fs::remove_file(&path);
    let door = tokio::net::UnixListener::bind(&path)?;
    config::private(&path);
    let (tx, rx) = unbounded_channel();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = door.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut raw = vec![];
                (&mut s).take(256 * 1024).read_to_end(&mut raw).await?;
                let done = match serde_json::from_slice::<Job>(&raw) {
                    Ok(job) => {
                        let (reply, mut answer) = unbounded_channel();
                        let _ = tx.send((job, reply));
                        answer.recv().await
                    }
                    Err(e) => Some(Err(e.to_string())),
                };
                let done = done.unwrap_or_else(|| Err("wscake".into()));
                s.write_all(&serde_json::to_vec(&done)?).await?;
                s.shutdown().await
            });
        }
    });
    Ok(rx)
}

#[cfg(not(unix))]
pub fn listen(_: &Path) -> std::io::Result<UnboundedReceiver<(Job, Reply)>> {
    Ok(unbounded_channel().1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Store {
        let s = Store::memory().unwrap();
        crate::demo::seed(&s).unwrap();
        s
    }

    fn text(f: impl FnOnce(&mut Vec<u8>) -> Result<()>) -> String {
        let mut v = vec![];
        f(&mut v).unwrap();
        String::from_utf8(v).unwrap()
    }

    #[test]
    fn finds_the_right_chat_or_refuses() {
        let s = sample();
        let sari = Target::Chat("6281200000001@s.whatsapp.net".into());
        let jid = match s.resolve("sari wulandari").unwrap() {
            Target::Chat(j) => j,
            t => panic!("{t:?}"),
        };
        assert_eq!(s.resolve(&jid).unwrap(), Target::Chat(jid.clone()));
        let phone = format!("+{}", user_part(&jid));
        assert_eq!(s.resolve(&phone).unwrap(), Target::Chat(jid));
        assert_ne!(s.resolve("0899 1234 5678").unwrap(), sari);
        assert_eq!(
            s.resolve("0899 1234 5678").unwrap(),
            Target::Phone("6289912345678".into())
        );
        let e = s.resolve("sari").unwrap_err().to_string();
        assert!(e.contains("Sari Wulandari"), "{e}");
        // Nama kembar tidak boleh ditebak.
        s.batch(|t| {
            t.contact("111111111@s.whatsapp.net", Some("Adi"), None)?;
            t.contact("222222222@s.whatsapp.net", Some("adi"), None)
        })
        .unwrap();
        assert!(s.resolve("Adi").is_err());
        assert!(s.resolve("").is_err());
    }

    #[test]
    fn exports_every_format() {
        let s = sample();
        let chat = here(&s, "Sari Wulandari").unwrap();
        let md = text(|o| export(&s, &chat, Format::Md, o));
        assert!(
            md.starts_with("# Sari Wulandari") && md.contains("**Kamu**"),
            "{md}"
        );
        let csv = text(|o| export(&s, &chat, Format::Csv, o));
        let rows = lang::parse(&csv);
        assert_eq!(rows.len() - 1, s.messages(&chat, 999).unwrap().len());
        assert!(rows.iter().all(|r| r.len() == 6));
        let json = text(|o| export(&s, &chat, Format::Json, o));
        for l in json.lines() {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            assert_eq!(v["chat_name"], "Sari Wulandari");
        }
        assert!(text(|o| chats(&s, true, false, o)).lines().count() >= 1);
    }

    #[test]
    fn help_speaks_every_language() {
        for l in &lang::ALL {
            lang::set(l.id);
            let help = translate(Args::command()).render_help().to_string();
            assert!(
                help.contains(tr!("Opsi")) && help.contains("watch"),
                "{help}"
            );
        }
        lang::set("id");
        Args::command().debug_assert();
    }

    #[test]
    fn folder_is_used_once_at_a_time() {
        let dir = std::env::temp_dir().join(format!("wscake-kunci-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = lock(&dir).unwrap();
        assert!(first.is_some() && lock(&dir).unwrap().is_none());
        drop(first);
        assert!(lock(&dir).unwrap().is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn open_window_takes_the_job() {
        let dir = std::env::temp_dir().join(format!("wscake-titip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut jobs = listen(&dir).unwrap();
        tokio::spawn(async move {
            while let Some((job, reply)) = jobs.recv().await {
                let r = if job.text == "gagal" {
                    Err("alasan".into())
                } else {
                    Ok(job.to)
                };
                let _ = reply.send(r);
            }
        });
        let job = |text: &str| Job {
            account: "1".into(),
            to: "Sari".into(),
            text: text.into(),
            file: None,
        };
        assert_eq!(hand_over(&dir, &job("halo\nbaris")).await.unwrap(), "Sari");
        let e = hand_over(&dir, &job("gagal")).await.unwrap_err();
        assert_eq!(e.to_string(), "alasan");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
