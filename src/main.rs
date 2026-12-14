//! wscake: WhatsApp di terminal.

#[macro_use]
mod lang;

mod accounts;
mod app;
mod cli;
mod config;
mod demo;
mod emoji;
mod extract;
mod input;
mod lab;
mod model;
mod store;
#[cfg(test)]
mod tests;
mod ui;
mod wa;

use accounts::{Hub, Saved, folder};
use anyhow::{Context, Result, bail};
use config::Config;
use crossterm::clipboard::CopyToClipboard;
use crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture, EventStream, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use futures::StreamExt;
use std::io::{IsTerminal, Write, stdout};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use store::Store;
use tokio::sync::mpsc::UnboundedReceiver;

/// Catatan ke berkas, karena layarnya dipakai untuk tampilan.
struct FileLog(Mutex<std::fs::File>);

impl log::Log for FileLog {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, r: &log::Record) {
        if let Ok(mut f) = self.0.lock() {
            let now = chrono::Local::now().format("%H:%M:%S%.3f");
            let _ = writeln!(f, "{now} {:<5} {}: {}", r.level(), r.target(), r.args());
        }
    }
    fn flush(&self) {}
}

fn start_log(dir: &Path, verbose: bool) -> Result<()> {
    let path = dir.join("wscake.log");
    // Catatan lama dipertahankan supaya galat kemarin masih bisa ditelusuri.
    if path.metadata().is_ok_and(|m| m.len() > 1024 * 1024) {
        std::fs::rename(&path, dir.join("wscake.old.log"))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    writeln!(
        file,
        "--- wscake {} dibuka {now}",
        env!("CARGO_PKG_VERSION")
    )?;
    config::private(&path);
    let level = if verbose {
        log::LevelFilter::Debug
    } else {
        log::LevelFilter::Warn
    };
    if log::set_boxed_logger(Box::new(FileLog(Mutex::new(file)))).is_ok() {
        log::set_max_level(level);
    }
    Ok(())
}

/// Dibaca langsung dari berkas sesi, tanpa menyambung ke WhatsApp.
fn status(dir: &Path) -> Result<()> {
    println!("{}", tr!("Folder data: {}", dir.display()));
    let saved = Saved::load(dir)?;
    if saved.account.is_empty() {
        // Folder baru, atau masih memakai tata letak satu akun.
        return account_status(tr!("Akun"), dir);
    }
    for a in &saved.account {
        let mark = if a.id == saved.active { "*" } else { " " };
        let name = if a.label.is_empty() {
            String::new()
        } else {
            format!(" ({})", a.label)
        };
        account_status(
            &format!("{mark} {}{name}", tr!("Akun {}", a.id)),
            &folder(dir, &a.id),
        )?;
    }
    Ok(())
}

fn account_status(name: &str, dir: &Path) -> Result<()> {
    let session = dir.join("session.db");
    if !session.exists() {
        println!("{name}: {}", tr!("belum ada sesi"));
        return Ok(());
    }
    use rusqlite::{Connection, OpenFlags, OptionalExtension};
    let db = Connection::open_with_flags(&session, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let pn: Option<String> = db
        .query_row(
            "SELECT pn FROM device WHERE pn IS NOT NULL AND pn<>'' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()
        .context(tr!("membaca sesi"))?;
    let state = match pn {
        Some(pn) => tr!("tertaut sebagai +{}", model::user_part(&pn)),
        None => tr!("belum tertaut").into(),
    };
    let chats = dir.join("chats.db");
    let n = if chats.exists() {
        Store::open(&chats)?.chats()?.len()
    } else {
        0
    };
    println!("{name}: {state}, {}", tr!("{} chat di arsip", n));
    Ok(())
}

fn restore() {
    // Terpisah, karena di Windows yang pertama selalu gagal dan menghentikan sisanya.
    let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
    let _ = execute!(
        stdout(),
        DisableFocusChange,
        DisableBracketedPaste,
        DisableMouseCapture
    );
    ratatui::restore();
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = cli::parse()?;
    if args.status {
        return status(&args.data_dir.map_or_else(config::data_dir, Ok)?);
    }
    if let Some(task) = args.task {
        let dir = args.data_dir.map_or_else(config::data_dir, Ok)?;
        if dir.exists() {
            start_log(&dir, args.verbose)?;
        }
        return cli::run(task, &dir, args.account.as_deref()).await;
    }
    if !stdout().is_terminal() || !std::io::stdin().is_terminal() {
        bail!(tr!("wscake perlu dijalankan langsung di terminal"));
    }
    if let Some(t) = &args.theme
        && !ui::theme::THEMES.iter().any(|x| x.id == t)
    {
        let all: Vec<_> = ui::theme::THEMES.iter().map(|t| t.id).collect();
        bail!(tr!("tema \"{}\" tidak ada. Pilihan: {}", t, all.join(", ")));
    }

    // Kunci ini dipegang sampai program selesai.
    let mut _lock = None;
    let (dir, mut cfg) = if args.demo {
        (None, Config::default())
    } else {
        let dir = args.data_dir.map_or_else(config::data_dir, Ok)?;
        std::fs::create_dir_all(&dir).with_context(|| tr!("membuat {}", dir.display()))?;
        config::private(&dir);
        _lock = cli::lock(&dir)?;
        if _lock.is_none() {
            bail!(tr!(
                "wscake sudah berjalan dengan data di {}",
                dir.display()
            ));
        }
        start_log(&dir, args.verbose)?;
        let cfg = Config::load(&dir)?;
        (Some(dir), cfg)
    };
    if let Some(t) = args.theme {
        cfg.theme = t;
    }
    if let Some(l) = args.lang {
        cfg.language = l;
    }
    let jobs = match &dir {
        Some(d) => cli::listen(d)
            .map_err(|e| log::warn!("soket titipan: {e}"))
            .ok(),
        None => None,
    };
    let sock = dir.as_ref().map(|d| d.join("wscake.sock"));
    let (mut hub, mut events) = Hub::open(dir, cfg)?;
    if let Some(a) = &args.account {
        hub.choose(a)?;
    }

    let mut terminal = ratatui::init();
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        hook(info);
    }));
    // Tanya terminal apakah bisa menampilkan gambar asli (Kitty, iTerm2, Sixel).
    if let Ok(p) = ratatui_image::picker::Picker::from_query_stdio() {
        hub.app().picker = p;
    }
    let _ = execute!(
        stdout(),
        EnableMouseCapture,
        EnableBracketedPaste,
        EnableFocusChange,
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    );

    let result = run(&mut terminal, &mut hub, &mut events, jobs).await;
    restore();
    if let Some(s) = sock {
        let _ = std::fs::remove_file(s);
    }
    if result.is_ok() {
        hub.close().await;
    }
    result
}

async fn run(
    terminal: &mut ratatui::DefaultTerminal,
    hub: &mut Hub,
    events: &mut UnboundedReceiver<(String, wa::Ev)>,
    mut jobs: Option<UnboundedReceiver<(cli::Job, cli::Reply)>>,
) -> Result<()> {
    let mut keys = EventStream::new();
    let mut reloaded = Instant::now();
    while !hub.app().quit {
        hub.requests();
        // Saat riwayat masuk deras, baca ulang arsip paling sering sepuluh kali sedetik.
        if hub.dirty() && reloaded.elapsed() >= Duration::from_millis(100) {
            hub.reload();
            reloaded = Instant::now();
        }
        hub.refresh();
        terminal.draw(|f| ui::draw(f, hub.app()))?;
        if let Some(text) = hub.app().clipboard.take() {
            let _ = execute!(stdout(), CopyToClipboard::to_clipboard_from(text));
        }
        for (title, body) in hub.notices() {
            notify(&title, &body);
        }
        let wait = if hub.dirty() || hub.app().animating() {
            100
        } else {
            1000
        };
        tokio::select! {
            e = keys.next() => match e {
                Some(e) => hub.input(e?),
                None => break,
            },
            Some((id, e)) = events.recv() => {
                hub.event(&id, e);
                while let Ok((id, e)) = events.try_recv() {
                    hub.event(&id, e);
                }
            }
            Some((job, reply)) = async {
                match &mut jobs {
                    Some(j) => j.recv().await,
                    None => std::future::pending().await,
                }
            } => hub.remote(job, reply),
            () = tokio::time::sleep(Duration::from_millis(wait)) => {}
        }
        hub.tick();
    }
    Ok(())
}

/// Bel terminal plus notifikasi sistem kalau tersedia.
fn notify(title: &str, body: &str) {
    use std::process::{Command, Stdio};
    let _ = stdout().write_all(b"\x07").and_then(|()| stdout().flush());
    let mut c = if cfg!(target_os = "macos") {
        let mut c = Command::new("osascript");
        // Isi pesan dikirim sebagai argumen, bukan bagian dari skrip.
        c.args([
            "-e",
            "on run a",
            "-e",
            "display notification (item 2 of a) with title (item 1 of a)",
        ]);
        c.args(["-e", "end run", "--", title, body]);
        c
    } else if cfg!(target_os = "linux") {
        let mut c = Command::new("notify-send");
        // notify-send membaca markup, jadi tanda kurung sudut dilepas.
        let body = body.replace('&', "&amp;").replace('<', "&lt;");
        c.args(["--app-name=wscake", "--", title, &body]);
        c
    } else if cfg!(target_os = "android") {
        // Ada di Termux kalau paket termux-api terpasang.
        let mut c = Command::new("termux-notification");
        c.args(["--title", title, "--content", body]);
        c
    } else {
        return;
    };
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(mut child) = c.spawn() {
        std::thread::spawn(move || child.wait());
    }
}
