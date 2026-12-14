//! Arsip chat lokal (SQLite). Terpisah dari `session.db` milik whatsapp-rust,
//! karena sejak 0.8 pustaka itu hanya menyimpan sesi perangkat, bukan isi chat.

use crate::model::*;
use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

pub struct Store(Mutex<Connection>);

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS chats(
  jid TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT '', ts INTEGER NOT NULL DEFAULT 0,
  unread INTEGER NOT NULL DEFAULT 0, pinned INTEGER NOT NULL DEFAULT 0,
  archived INTEGER NOT NULL DEFAULT 0, muted_until INTEGER NOT NULL DEFAULT 0,
  ephemeral INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS messages(
  chat TEXT NOT NULL, id TEXT NOT NULL, sender TEXT NOT NULL, wire_chat TEXT NOT NULL,
  wire_sender TEXT NOT NULL, from_me INTEGER NOT NULL, ts INTEGER NOT NULL, kind INTEGER NOT NULL,
  text TEXT NOT NULL, detail TEXT NOT NULL, quote_id TEXT, quote_sender TEXT, quote_text TEXT,
  status INTEGER NOT NULL, edited INTEGER NOT NULL DEFAULT 0, forwarded INTEGER NOT NULL DEFAULT 0,
  seen INTEGER NOT NULL DEFAULT 1, thumb BLOB, raw BLOB, file TEXT,
  PRIMARY KEY(chat, id));
CREATE INDEX IF NOT EXISTS messages_time ON messages(chat, ts);
CREATE INDEX IF NOT EXISTS messages_id ON messages(id);
CREATE TABLE IF NOT EXISTS reactions(
  chat TEXT NOT NULL, msg TEXT NOT NULL, sender TEXT NOT NULL, emoji TEXT NOT NULL,
  PRIMARY KEY(chat, msg, sender));
CREATE TABLE IF NOT EXISTS readers(
  chat TEXT NOT NULL, msg TEXT NOT NULL, user TEXT NOT NULL, ts INTEGER NOT NULL,
  PRIMARY KEY(chat, msg, user));
CREATE TABLE IF NOT EXISTS contacts(
  jid TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT '', push TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS lids(lid TEXT PRIMARY KEY, pn TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS blocked(jid TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
";

const COLS: &str = "chat,id,sender,wire_chat,wire_sender,from_me,ts,kind,text,detail,quote_id,\
 quote_sender,quote_text,status,edited,forwarded,seen,thumb,raw,file,expires";

fn row_msg(r: &Row) -> rusqlite::Result<Msg> {
    Ok(Msg {
        chat: r.get(0)?,
        id: r.get(1)?,
        sender: r.get(2)?,
        wire_chat: r.get(3)?,
        wire_sender: r.get(4)?,
        from_me: r.get(5)?,
        ts: r.get(6)?,
        kind: Kind::from_code(r.get(7)?),
        text: r.get(8)?,
        detail: r.get(9)?,
        quote: match r.get::<_, Option<String>>(10)? {
            Some(id) => Some(Quote {
                id,
                sender: r.get::<_, Option<String>>(11)?.unwrap_or_default(),
                text: r.get::<_, Option<String>>(12)?.unwrap_or_default(),
            }),
            None => None,
        },
        status: Status::from_code(r.get(13)?),
        edited: r.get(14)?,
        forwarded: r.get(15)?,
        seen: r.get(16)?,
        thumb: r.get(17)?,
        raw: r.get(18)?,
        file: r.get(19)?,
        expires: r.get(20)?,
        reactions: vec![],
        readers: 0,
    })
}

fn canon_in(c: &Connection, jid: &str) -> String {
    if !jid.ends_with("@lid") {
        return jid.to_owned();
    }
    c.prepare_cached("SELECT pn FROM lids WHERE lid=?1")
        .and_then(|mut s| s.query_row([jid], |r| r.get(0)).optional())
        .ok()
        .flatten()
        .unwrap_or_else(|| jid.to_owned())
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(c: Connection) -> Result<Self> {
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.pragma_update(None, "journal_mode", "WAL")?;
        c.pragma_update(None, "synchronous", "NORMAL")?;
        c.execute_batch(SCHEMA)?;
        // Arsip buatan versi lama belum punya kolom ini.
        if !c
            .prepare("SELECT 1 FROM pragma_table_info('messages') WHERE name='expires'")?
            .exists([])?
        {
            c.execute_batch("ALTER TABLE messages ADD COLUMN expires INTEGER NOT NULL DEFAULT 0")?;
        }
        Ok(Self(Mutex::new(c)))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Jalankan banyak tulisan sekaligus (dipakai saat sinkron riwayat).
    pub fn batch<T>(&self, f: impl FnOnce(&Tx) -> Result<T>) -> Result<T> {
        let mut c = self.db();
        let tx = c.transaction()?;
        let out = f(&Tx(&tx))?;
        tx.commit()?;
        Ok(out)
    }

    /// Satu orang bisa muncul sebagai LID atau nomor. Kita selalu pakai nomor kalau tahu.
    pub fn canon(&self, jid: &str) -> String {
        canon_in(&self.db(), jid)
    }

    pub fn meta(&self, key: &str) -> Option<String> {
        self.db()
            .query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0))
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db().execute(
            "INSERT INTO meta VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2",
            [key, value],
        )?;
        Ok(())
    }

    pub fn wipe(&self) -> Result<()> {
        self.db().execute_batch(
            "DELETE FROM chats; DELETE FROM messages; DELETE FROM reactions; DELETE FROM readers;
             DELETE FROM contacts; DELETE FROM lids; DELETE FROM blocked;
             DELETE FROM meta; VACUUM;",
        )?;
        Ok(())
    }

    pub fn chats(&self) -> Result<Vec<Chat>> {
        let c = self.db();
        let now = chrono::Utc::now().timestamp();
        let mut s = c.prepare_cached(
            "SELECT c.jid, c.name, c.ts, c.unread, c.pinned, c.archived, c.muted_until,
                    m.kind, m.text, m.detail, m.from_me, m.status, m.sender
             FROM chats c LEFT JOIN messages m ON m.rowid =
               (SELECT rowid FROM messages WHERE chat=c.jid ORDER BY ts DESC, rowid DESC LIMIT 1)
             ORDER BY c.pinned DESC, c.ts DESC",
        )?;
        let rows = s.query_map([], |r| {
            let muted: i64 = r.get(6)?;
            let kind = Kind::from_code(r.get::<_, Option<i64>>(7)?.unwrap_or(0));
            let text: String = r.get::<_, Option<String>>(8)?.unwrap_or_default();
            let detail: String = r.get::<_, Option<String>>(9)?.unwrap_or_default();
            Ok(Chat {
                jid: r.get(0)?,
                name: r.get(1)?,
                ts: r.get(2)?,
                unread: r.get(3)?,
                pinned: r.get(4)?,
                archived: r.get(5)?,
                muted: muted < 0 || muted > now,
                last: summary(kind, &text, &detail),
                last_kind: kind,
                last_from_me: r.get::<_, Option<bool>>(10)?.unwrap_or_default(),
                last_status: Status::from_code(r.get::<_, Option<i64>>(11)?.unwrap_or(2)),
                last_sender: r.get::<_, Option<String>>(12)?.unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Semua nama yang dikenal, untuk dipegang di memori oleh tampilan.
    pub fn names(&self) -> Result<std::collections::HashMap<String, String>> {
        let c = self.db();
        let mut s = c.prepare_cached(
            "SELECT jid, CASE WHEN name<>'' THEN name ELSE '~'||push END FROM contacts
             WHERE name<>'' OR push<>''",
        )?;
        let rows = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn name_of(&self, jid: &str) -> String {
        let jid = self.canon(jid);
        let c = self.db();
        let found: Option<String> = c
            .query_row(
                "SELECT name FROM chats WHERE jid=?1 AND name<>''",
                [&jid],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .or_else(|| {
                c.query_row(
                    "SELECT CASE WHEN name<>'' THEN name ELSE push END FROM contacts WHERE jid=?1",
                    [&jid],
                    |r| r.get(0),
                )
                .optional()
                .ok()
                .flatten()
            });
        found
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| pretty_jid(&jid))
    }

    /// `limit` pesan terakhir, urut dari yang terlama.
    pub fn messages(&self, chat: &str, limit: usize) -> Result<Vec<Msg>> {
        let c = self.db();
        let mut s = c.prepare_cached(&format!(
            "SELECT {COLS} FROM messages WHERE chat=?1 ORDER BY ts DESC, rowid DESC LIMIT ?2"
        ))?;
        let mut out: Vec<Msg> = s
            .query_map(params![chat, limit as i64], row_msg)?
            .collect::<rusqlite::Result<_>>()?;
        out.reverse();
        let index: std::collections::HashMap<String, usize> = out
            .iter()
            .enumerate()
            .map(|(i, m)| (m.id.clone(), i))
            .collect();
        let mut s = c.prepare_cached("SELECT msg, emoji, sender FROM reactions WHERE chat=?1")?;
        let mut rows = s.query([chat])?;
        while let Some(r) = rows.next()? {
            if let Some(&i) = index.get(&r.get::<_, String>(0)?) {
                out[i].reactions.push((r.get(1)?, r.get(2)?));
            }
        }
        let mut s =
            c.prepare_cached("SELECT msg, COUNT(*) FROM readers WHERE chat=?1 GROUP BY msg")?;
        let mut rows = s.query([chat])?;
        while let Some(r) = rows.next()? {
            if let Some(&i) = index.get(&r.get::<_, String>(0)?) {
                out[i].readers = r.get::<_, i64>(1)? as usize;
            }
        }
        Ok(out)
    }

    pub fn message(&self, chat: &str, id: &str) -> Option<Msg> {
        self.db()
            .query_row(
                &format!("SELECT {COLS} FROM messages WHERE chat=?1 AND id=?2"),
                [chat, id],
                row_msg,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn oldest(&self, chat: &str) -> Option<Msg> {
        self.db()
            .query_row(
                &format!("SELECT {COLS} FROM messages WHERE chat=?1 ORDER BY ts, rowid LIMIT 1"),
                [chat],
                row_msg,
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn readers(&self, chat: &str, id: &str) -> Vec<(String, i64)> {
        let c = self.db();
        let Ok(mut s) =
            c.prepare("SELECT user, ts FROM readers WHERE chat=?1 AND msg=?2 ORDER BY ts")
        else {
            return vec![];
        };
        s.query_map([chat, id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// Pesan masuk yang belum dibaca: (alamat chat asli, pengirim asli, id).
    pub fn unseen(&self, chat: &str) -> Result<Vec<(String, String, String)>> {
        let c = self.db();
        let mut s = c.prepare_cached(
            "SELECT wire_chat, wire_sender, id FROM messages
             WHERE chat=?1 AND seen=0 AND from_me=0 ORDER BY ts",
        )?;
        let rows = s.query_map([chat], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn mark_seen(&self, chat: &str) -> Result<()> {
        self.batch(|t| t.mark_seen(chat))
    }

    /// Detik sampai pesan di chat ini menghilang; 0 berarti tidak menghilang.
    pub fn ephemeral(&self, chat: &str) -> u32 {
        u32::try_from(self.timer(chat)).unwrap_or(0)
    }

    /// 0 = belum pernah diatur, -1 = sengaja dimatikan.
    fn timer(&self, chat: &str) -> i64 {
        self.db()
            .query_row("SELECT ephemeral FROM chats WHERE jid=?1", [chat], |r| {
                r.get(0)
            })
            .unwrap_or(0)
    }

    /// Timer bawaan akun, yang dipakai chat pribadi baru.
    pub fn default_timer(&self) -> u32 {
        self.meta("timer").and_then(|t| t.parse().ok()).unwrap_or(0)
    }

    /// Chat pribadi yang belum punya pesan maupun timer ikut timer bawaan akun,
    /// sama seperti di HP. Chat lama dan grup tidak berubah.
    pub fn starts_with_default(&self, chat: &str) -> bool {
        !is_group(chat) && self.timer(chat) == 0 && self.oldest(chat).is_none()
    }

    /// Buang pesan sementara yang waktunya habis; mengembalikan berkas unduhannya.
    pub fn purge(&self, now: i64) -> Result<(usize, Vec<String>)> {
        self.batch(|t| {
            let mut s = t.0.prepare_cached(
                "SELECT chat,id,file FROM messages WHERE expires>0 AND expires<=?1",
            )?;
            let gone: Vec<(String, String, Option<String>)> = s
                .query_map([now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (chat, id, _) in &gone {
                t.remove(chat, id)?;
                for sql in [
                    "DELETE FROM reactions WHERE chat=?1 AND msg=?2",
                    "DELETE FROM readers WHERE chat=?1 AND msg=?2",
                ] {
                    t.0.prepare_cached(sql)?.execute([chat, id])?;
                }
            }
            let n = gone.len();
            Ok((n, gone.into_iter().filter_map(|g| g.2).collect()))
        })
    }

    pub fn blocked(&self) -> Result<std::collections::HashSet<String>> {
        let c = self.db();
        let mut s = c.prepare_cached("SELECT jid FROM blocked")?;
        let rows = s.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Cari teks di semua chat, dari yang terbaru.
    pub fn search(&self, words: &str, limit: usize) -> Result<Vec<Msg>> {
        let c = self.db();
        let pattern: String = words
            .chars()
            .flat_map(|c| {
                ['\\']
                    .into_iter()
                    .filter(move |_| "%_\\".contains(c))
                    .chain([c])
            })
            .collect();
        let mut s = c.prepare_cached(&format!(
            "SELECT {COLS} FROM messages WHERE text LIKE ?1 ESCAPE '\\' OR detail LIKE ?1 ESCAPE '\\'
             ORDER BY ts DESC, rowid DESC LIMIT ?2"
        ))?;
        let rows = s.query_map(params![format!("%{pattern}%"), limit as i64], row_msg)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Nomor baris terakhir, sebagai titik mulai untuk `since`.
    pub fn newest_row(&self) -> Result<i64> {
        Ok(self
            .db()
            .query_row("SELECT COALESCE(MAX(rowid),0) FROM messages", [], |r| {
                r.get(0)
            })?)
    }

    /// Pesan yang masuk arsip setelah baris `row`.
    pub fn since(&self, row: i64) -> Result<(i64, Vec<Msg>)> {
        let c = self.db();
        let mut s = c.prepare_cached(&format!(
            "SELECT {COLS},rowid FROM messages WHERE rowid>?1 ORDER BY rowid"
        ))?;
        let rows = s.query_map([row], |r| Ok((r.get::<_, i64>(21)?, row_msg(r)?)))?;
        let all: Vec<_> = rows.collect::<rusqlite::Result<_>>()?;
        let last = all.last().map_or(row, |m| m.0);
        Ok((last, all.into_iter().map(|m| m.1).collect()))
    }

    pub fn is_muted(&self, chat: &str) -> bool {
        let until: i64 = self
            .db()
            .query_row("SELECT muted_until FROM chats WHERE jid=?1", [chat], |r| {
                r.get(0)
            })
            .unwrap_or(0);
        until < 0 || until > chrono::Utc::now().timestamp()
    }

    pub fn set_file(&self, chat: &str, id: &str, file: &str) -> Result<()> {
        self.db().execute(
            "UPDATE messages SET file=?3 WHERE chat=?1 AND id=?2",
            [chat, id, file],
        )?;
        Ok(())
    }

    /// Pesan yang masih "menunggu" saat aplikasi ditutup tidak akan terkirim sendiri.
    pub fn fail_pending(&self) -> Result<()> {
        self.db().execute(
            "UPDATE messages SET status=?1 WHERE status=?2 AND from_me=1",
            [Status::Failed.code(), Status::Pending.code()],
        )?;
        Ok(())
    }
}

/// Tujuan yang ditulis pengguna di baris perintah.
#[derive(Debug, PartialEq)]
pub enum Target {
    Chat(String),
    /// Nomor yang belum ada di arsip, jadi harus ditanyakan ke server.
    Phone(String),
}

impl Store {
    /// Cari tujuan dari nama lengkap, nomor, alamat, atau "me". Kalau ragu, menolak.
    pub fn resolve(&self, to: &str) -> Result<Target> {
        let to = to.trim();
        if to == "me" {
            let me = self.meta("me").unwrap_or_default();
            anyhow::ensure!(!me.is_empty(), tr!("Akun ini belum tertaut."));
            return Ok(Target::Chat(me));
        }
        if ["@s.whatsapp.net", "@lid", "@g.us"]
            .iter()
            .any(|s| to.ends_with(s))
        {
            return Ok(Target::Chat(self.canon(to)));
        }
        let names = self.names()?;
        let chats = self.chats()?;
        let mut known: std::collections::BTreeMap<&str, String> = names
            .iter()
            .map(|(j, n)| (j.as_str(), n.trim_start_matches('~').to_string()))
            .collect();
        for c in chats.iter() {
            if !c.name.is_empty() || !known.contains_key(c.jid.as_str()) {
                known.insert(&c.jid, c.name.clone());
            }
        }
        if to
            .chars()
            .all(|c| c.is_ascii_digit() || "+-() ".contains(c))
            && let Some(p) = crate::app::normalize_phone(to)
        {
            let jid = format!("{p}@s.whatsapp.net");
            let here = known.contains_key(jid.as_str());
            return Ok(if here {
                Target::Chat(jid)
            } else {
                Target::Phone(p)
            });
        }
        let q = to.to_lowercase();
        let same: Vec<_> = known
            .iter()
            .filter(|(_, n)| n.to_lowercase() == q)
            .collect();
        match same.as_slice() {
            [(jid, _)] => Ok(Target::Chat((**jid).to_string())),
            [] => {
                let near: Vec<_> = known
                    .values()
                    .filter(|n| !q.is_empty() && n.to_lowercase().contains(&q))
                    .take(5)
                    .cloned()
                    .collect();
                if near.is_empty() {
                    anyhow::bail!(tr!("\"{}\" tidak ada di daftar chat.", to));
                }
                anyhow::bail!(tr!("\"{}\" tidak ada. Yang mirip: {}", to, near.join(", ")))
            }
            many => {
                let all: Vec<_> = many.iter().map(|(j, _)| j.to_string()).collect();
                anyhow::bail!(tr!(
                    "Ada beberapa \"{}\". Pakai alamatnya: {}",
                    to,
                    all.join(", ")
                ))
            }
        }
    }
}

/// Tulisan di dalam satu transaksi.
pub struct Tx<'a>(&'a Connection);

impl Tx<'_> {
    pub fn canon(&self, jid: &str) -> String {
        canon_in(self.0, jid)
    }

    fn touch(&self, jid: &str) -> Result<()> {
        self.0
            .prepare_cached("INSERT OR IGNORE INTO chats(jid) VALUES(?1)")?
            .execute([jid])?;
        Ok(())
    }

    pub fn exists(&self, chat: &str) -> Result<bool> {
        Ok(self
            .0
            .prepare_cached("SELECT 1 FROM chats WHERE jid=?1")?
            .exists([chat])?)
    }

    /// Simpan pesan. Mengembalikan `true` kalau pesannya baru.
    pub fn put(&self, m: &Msg) -> Result<bool> {
        self.touch(&m.chat)?;
        let q = m.quote.as_ref();
        let n = self
            .0
            .prepare_cached(&format!(
                "INSERT OR IGNORE INTO messages({COLS})
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)"
            ))?
            .execute(params![
                m.chat,
                m.id,
                m.sender,
                m.wire_chat,
                m.wire_sender,
                m.from_me,
                m.ts,
                m.kind.code(),
                m.text,
                m.detail,
                q.map(|q| &q.id),
                q.map(|q| &q.sender),
                q.map(|q| &q.text),
                m.status.code(),
                m.edited,
                m.forwarded,
                m.seen,
                m.thumb,
                m.raw,
                m.file,
                m.expires
            ])?;
        self.0
            .prepare_cached("UPDATE chats SET ts=MAX(ts,?2) WHERE jid=?1")?
            .execute(params![m.chat, m.ts])?;
        if n == 0 {
            // Pesan yang tadinya gagal didekripsi bisa datang lagi dengan isi lengkap.
            self.0
                .prepare_cached(
                    "UPDATE messages SET kind=?3, text=?4, detail=?5, thumb=?6, raw=?7, expires=?9
                     WHERE chat=?1 AND id=?2 AND kind=?8 AND ?3<>?8",
                )?
                .execute(params![
                    m.chat,
                    m.id,
                    m.kind.code(),
                    m.text,
                    m.detail,
                    m.thumb,
                    m.raw,
                    Kind::Unsupported.code(),
                    m.expires
                ])?;
            self.raise(&m.chat, &m.id, m.status)?;
        }
        Ok(n > 0)
    }

    /// Naikkan status centang; tidak pernah turun.
    pub fn raise(&self, chat: &str, id: &str, status: Status) -> Result<()> {
        self.0
            .prepare_cached("UPDATE messages SET status=MAX(status,?3) WHERE chat=?1 AND id=?2")?
            .execute(params![chat, id, status.code()])?;
        Ok(())
    }

    pub fn set_status(&self, chat: &str, id: &str, status: Status) -> Result<()> {
        self.0.execute(
            "UPDATE messages SET status=?3 WHERE chat=?1 AND id=?2",
            params![chat, id, status.code()],
        )?;
        Ok(())
    }

    pub fn set_raw(&self, chat: &str, id: &str, raw: &[u8]) -> Result<()> {
        self.0.execute(
            "UPDATE messages SET raw=?3 WHERE chat=?1 AND id=?2",
            params![chat, id, raw],
        )?;
        Ok(())
    }

    /// Hanya pengirim asli yang boleh mengubah pesannya.
    pub fn edit(&self, chat: &str, id: &str, sender: &str, text: &str) -> Result<()> {
        self.0.execute(
            "UPDATE messages SET text=?4, edited=1 WHERE chat=?1 AND id=?2 AND sender=?3 AND kind<>?5",
            params![chat, id, sender, text, Kind::Deleted.code()],
        )?;
        Ok(())
    }

    /// Hapus isi pesan. Di chat pribadi hanya pengirimnya; di grup admin juga bisa,
    /// dan server sudah memeriksa hak admin itu.
    pub fn revoke(&self, chat: &str, id: &str, by: &str) -> Result<()> {
        self.0.execute(
            "UPDATE messages SET kind=?3, text='', detail='', thumb=NULL, raw=NULL, file=NULL
             WHERE chat=?1 AND id=?2 AND (sender=?4 OR ?5)",
            params![chat, id, Kind::Deleted.code(), by, is_group(chat)],
        )?;
        self.0
            .execute("DELETE FROM reactions WHERE chat=?1 AND msg=?2", [chat, id])?;
        Ok(())
    }

    pub fn remove(&self, chat: &str, id: &str) -> Result<()> {
        self.0
            .execute("DELETE FROM messages WHERE chat=?1 AND id=?2", [chat, id])?;
        Ok(())
    }

    pub fn react(&self, chat: &str, id: &str, sender: &str, emoji: &str) -> Result<()> {
        if emoji.is_empty() {
            self.0.execute(
                "DELETE FROM reactions WHERE chat=?1 AND msg=?2 AND sender=?3",
                [chat, id, sender],
            )?;
        } else {
            self.0.execute(
                "INSERT INTO reactions VALUES(?1,?2,?3,?4)
                 ON CONFLICT(chat,msg,sender) DO UPDATE SET emoji=?4",
                [chat, id, sender, emoji],
            )?;
        }
        Ok(())
    }

    pub fn reader(&self, chat: &str, id: &str, user: &str, ts: i64) -> Result<()> {
        self.0.execute(
            "INSERT OR IGNORE INTO readers VALUES(?1,?2,?3,?4)",
            params![chat, id, user, ts],
        )?;
        Ok(())
    }

    pub fn bump_unread(&self, chat: &str) -> Result<()> {
        self.0
            .execute("UPDATE chats SET unread=unread+1 WHERE jid=?1", [chat])?;
        Ok(())
    }

    pub fn set_unread(&self, chat: &str, n: i64) -> Result<()> {
        self.0
            .execute("UPDATE chats SET unread=?2 WHERE jid=?1", params![chat, n])?;
        Ok(())
    }

    pub fn mark_seen(&self, chat: &str) -> Result<()> {
        self.0.execute(
            "UPDATE messages SET seen=1 WHERE chat=?1 AND seen=0",
            [chat],
        )?;
        self.set_unread(chat, 0)
    }

    /// Buat chat kalau belum ada, dan isi namanya kalau diketahui.
    pub fn name_chat(&self, jid: &str, name: &str) -> Result<()> {
        self.touch(jid)?;
        if !name.is_empty() {
            self.0
                .execute("UPDATE chats SET name=?2 WHERE jid=?1", [jid, name])?;
        }
        Ok(())
    }

    pub fn set_time(&self, jid: &str, ts: i64) -> Result<()> {
        self.0.execute(
            "UPDATE chats SET ts=MAX(ts,?2) WHERE jid=?1",
            params![jid, ts],
        )?;
        Ok(())
    }

    pub fn set_pinned(&self, jid: &str, on: bool) -> Result<()> {
        self.0
            .execute("UPDATE chats SET pinned=?2 WHERE jid=?1", params![jid, on])?;
        Ok(())
    }

    pub fn set_archived(&self, jid: &str, on: bool) -> Result<()> {
        self.0.execute(
            "UPDATE chats SET archived=?2 WHERE jid=?1",
            params![jid, on],
        )?;
        Ok(())
    }

    /// `until`: 0 = bunyi, -1 = selamanya, selain itu detik Unix.
    pub fn set_muted(&self, jid: &str, until: i64) -> Result<()> {
        self.0.execute(
            "UPDATE chats SET muted_until=?2 WHERE jid=?1",
            params![jid, until],
        )?;
        Ok(())
    }

    /// Nol disimpan sebagai -1, supaya beda dari chat yang timernya belum pernah diatur.
    pub fn set_ephemeral(&self, jid: &str, secs: u32) -> Result<()> {
        let value = if secs == 0 { -1 } else { i64::from(secs) };
        self.touch(jid)?;
        self.0.execute(
            "UPDATE chats SET ephemeral=?2 WHERE jid=?1",
            params![jid, value],
        )?;
        Ok(())
    }

    /// Pesan yang "disimpan" di chat sementara tidak ikut menghilang.
    pub fn keep(&self, chat: &str, id: &str) -> Result<()> {
        self.0.execute(
            "UPDATE messages SET expires=0 WHERE chat=?1 AND id=?2",
            [chat, id],
        )?;
        Ok(())
    }

    pub fn set_blocked(&self, jid: &str, on: bool) -> Result<()> {
        self.0.execute(
            if on {
                "INSERT OR IGNORE INTO blocked VALUES(?1)"
            } else {
                "DELETE FROM blocked WHERE jid=?1"
            },
            [jid],
        )?;
        Ok(())
    }

    pub fn clear_blocked(&self) -> Result<()> {
        self.0.execute("DELETE FROM blocked", [])?;
        Ok(())
    }

    pub fn delete_chat(&self, jid: &str) -> Result<()> {
        self.clear_chat(jid)?;
        self.0.execute("DELETE FROM chats WHERE jid=?1", [jid])?;
        Ok(())
    }

    pub fn clear_chat(&self, jid: &str) -> Result<()> {
        for sql in [
            "DELETE FROM messages WHERE chat=?1",
            "DELETE FROM reactions WHERE chat=?1",
            "DELETE FROM readers WHERE chat=?1",
            "UPDATE chats SET unread=0 WHERE jid=?1",
        ] {
            self.0.execute(sql, [jid])?;
        }
        Ok(())
    }

    pub fn contact(&self, jid: &str, name: Option<&str>, push: Option<&str>) -> Result<()> {
        self.0
            .prepare_cached(
                "INSERT INTO contacts VALUES(?1,COALESCE(?2,''),COALESCE(?3,''))
                 ON CONFLICT(jid) DO UPDATE SET name=COALESCE(?2,name), push=COALESCE(?3,push)",
            )?
            .execute(params![jid, name, push])?;
        Ok(())
    }

    /// Catat bahwa `lid` dan `pn` orang yang sama, lalu gabungkan chat yang terlanjur terpisah.
    pub fn link(&self, lid: &str, pn: &str) -> Result<bool> {
        if !lid.ends_with("@lid") || !pn.ends_with("@s.whatsapp.net") {
            return Ok(false);
        }
        let known: Option<String> = self
            .0
            .prepare_cached("SELECT pn FROM lids WHERE lid=?1")?
            .query_row([lid], |r| r.get(0))
            .optional()?;
        if known.as_deref() == Some(pn) {
            return Ok(false);
        }
        self.0
            .prepare_cached("INSERT INTO lids VALUES(?1,?2) ON CONFLICT(lid) DO UPDATE SET pn=?2")?
            .execute([lid, pn])?;
        let had_chat = self.0.execute(
            "INSERT INTO chats(jid,name,ts,unread,pinned,archived,muted_until,ephemeral)
             SELECT ?2,name,ts,unread,pinned,archived,muted_until,ephemeral FROM chats WHERE jid=?1
             ON CONFLICT(jid) DO UPDATE SET ts=MAX(ts,excluded.ts), unread=unread+excluded.unread,
               pinned=MAX(pinned,excluded.pinned),
               name=CASE WHEN name='' THEN excluded.name ELSE name END",
            [lid, pn],
        )? > 0;
        for sql in [
            "UPDATE OR IGNORE messages SET chat=?2 WHERE chat=?1",
            "UPDATE messages SET sender=?2 WHERE sender=?1",
            "UPDATE messages SET quote_sender=?2 WHERE quote_sender=?1",
            "UPDATE OR IGNORE reactions SET chat=?2 WHERE chat=?1",
            "UPDATE OR IGNORE reactions SET sender=?2 WHERE sender=?1",
            "UPDATE OR IGNORE readers SET chat=?2 WHERE chat=?1",
            "UPDATE OR IGNORE readers SET user=?2 WHERE user=?1",
            "UPDATE OR IGNORE blocked SET jid=?2 WHERE jid=?1",
            "INSERT INTO contacts SELECT ?2,name,push FROM contacts WHERE jid=?1
             ON CONFLICT(jid) DO UPDATE SET
               name=CASE WHEN name='' THEN excluded.name ELSE name END,
               push=CASE WHEN push='' THEN excluded.push ELSE push END",
        ] {
            self.0.prepare_cached(sql)?.execute([lid, pn])?;
        }
        for sql in [
            "DELETE FROM chats WHERE jid=?1",
            "DELETE FROM blocked WHERE jid=?1",
            "DELETE FROM messages WHERE chat=?1",
            "DELETE FROM reactions WHERE chat=?1 OR sender=?1",
            "DELETE FROM readers WHERE chat=?1 OR user=?1",
            "DELETE FROM contacts WHERE jid=?1",
        ] {
            self.0.prepare_cached(sql)?.execute([lid])?;
        }
        Ok(had_chat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PN: &str = "628111@s.whatsapp.net";
    const LID: &str = "999@lid";

    fn msg(chat: &str, id: &str, ts: i64) -> Msg {
        Msg {
            chat: chat.into(),
            id: id.into(),
            sender: chat.into(),
            wire_chat: chat.into(),
            wire_sender: chat.into(),
            ts,
            text: format!("isi {id}"),
            status: Status::Sent,
            ..Default::default()
        }
    }

    #[test]
    fn upsert_order_and_status() {
        let s = Store::memory().unwrap();
        s.batch(|t| {
            assert!(t.put(&msg(PN, "b", 20))?);
            assert!(t.put(&msg(PN, "a", 10))?);
            assert!(!t.put(&msg(PN, "a", 10))?);
            t.raise(PN, "a", Status::Read)?;
            t.raise(PN, "a", Status::Delivered)
        })
        .unwrap();
        let m = s.messages(PN, 10).unwrap();
        assert_eq!(
            m.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(m[0].status, Status::Read);
        assert_eq!(s.chats().unwrap()[0].last, "isi b");
    }

    #[test]
    fn linking_lid_merges_threads() {
        let s = Store::memory().unwrap();
        s.batch(|t| {
            t.put(&msg(PN, "1", 1))?;
            t.put(&msg(LID, "2", 2))?;
            t.bump_unread(LID)?;
            t.react(LID, "2", LID, "♥")?;
            t.contact(LID, None, Some("Budi"))?;
            assert!(t.link(LID, PN)?);
            assert!(!t.link(LID, PN)?);
            Ok(())
        })
        .unwrap();
        let chats = s.chats().unwrap();
        assert_eq!(chats.len(), 1);
        assert_eq!(chats[0].unread, 1);
        let m = s.messages(PN, 10).unwrap();
        assert_eq!(m.len(), 2);
        assert_eq!(m[1].sender, PN);
        assert_eq!(
            m[1].wire_chat, LID,
            "alamat asli harus tetap untuk tanda baca"
        );
        assert_eq!(m[1].reactions, [("♥".to_string(), PN.to_string())]);
        assert_eq!(s.name_of(LID), "Budi");
    }

    #[test]
    fn only_author_edits_or_revokes_in_dm() {
        let s = Store::memory().unwrap();
        s.batch(|t| {
            t.put(&msg(PN, "1", 1))?;
            t.edit(PN, "1", "orang-lain", "palsu")?;
            t.revoke(PN, "1", "orang-lain")
        })
        .unwrap();
        assert_eq!(s.message(PN, "1").unwrap().text, "isi 1");
        s.batch(|t| t.edit(PN, "1", PN, "baru")).unwrap();
        let m = s.message(PN, "1").unwrap();
        assert!(m.edited && m.text == "baru");
        s.batch(|t| t.revoke(PN, "1", PN)).unwrap();
        assert_eq!(s.message(PN, "1").unwrap().kind, Kind::Deleted);
    }

    #[test]
    fn recovered_message_replaces_placeholder() {
        let s = Store::memory().unwrap();
        let mut m = msg(PN, "1", 1);
        m.kind = Kind::Unsupported;
        m.text.clear();
        s.batch(|t| t.put(&m)).unwrap();
        s.batch(|t| t.put(&msg(PN, "1", 1))).unwrap();
        assert_eq!(s.message(PN, "1").unwrap().text, "isi 1");
    }

    #[test]
    fn unseen_until_marked() {
        let s = Store::memory().unwrap();
        s.batch(|t| {
            t.put(&msg(PN, "1", 1))?;
            t.bump_unread(PN)
        })
        .unwrap();
        assert_eq!(s.unseen(PN).unwrap().len(), 1);
        s.mark_seen(PN).unwrap();
        assert!(s.unseen(PN).unwrap().is_empty());
        assert_eq!(s.chats().unwrap()[0].unread, 0);
    }

    #[test]
    fn disappearing_messages_really_go() {
        let s = Store::memory().unwrap();
        let mut m = msg(PN, "a", 100);
        (m.expires, m.file) = (200, Some("/media/a.jpg".into()));
        let mut kept = msg(PN, "b", 100);
        kept.expires = 200;
        s.batch(|t| {
            t.put(&m)?;
            t.put(&kept)?;
            t.put(&msg(PN, "c", 100))?;
            t.react(PN, "a", PN, "👍")?;
            t.keep(PN, "b")
        })
        .unwrap();
        assert_eq!(s.purge(199).unwrap().0, 0);
        assert_eq!(s.purge(200).unwrap(), (1, vec!["/media/a.jpg".into()]));
        let left: Vec<_> = s
            .messages(PN, 9)
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(left, ["b", "c"]);
    }

    #[test]
    fn only_untouched_private_chats_follow_the_default() {
        let s = Store::memory().unwrap();
        assert!(s.starts_with_default(PN), "nomor baru");
        assert!(!s.starts_with_default("1@g.us"));
        s.batch(|t| t.set_ephemeral(PN, 0)).unwrap();
        assert!(!s.starts_with_default(PN), "sengaja dimatikan");
        assert_eq!(s.ephemeral(PN), 0);
        let other = "628222@s.whatsapp.net";
        s.batch(|t| t.put(&msg(other, "a", 1)).map(|_| ())).unwrap();
        assert!(!s.starts_with_default(other), "sudah ada pesan");
    }

    #[test]
    fn blocking_survives_a_lid_merge() {
        let s = Store::memory().unwrap();
        s.batch(|t| {
            t.set_blocked(LID, true)?;
            t.link(LID, PN).map(|_| ())
        })
        .unwrap();
        assert_eq!(s.blocked().unwrap(), [PN.to_string()].into());
    }

    #[test]
    fn search_takes_symbols_literally() {
        let s = Store::memory().unwrap();
        let mut m = msg(PN, "a", 1);
        m.text = "diskon 50% ya".into();
        s.batch(|t| t.put(&m).map(|_| ())).unwrap();
        assert_eq!(s.search("50%", 9).unwrap().len(), 1);
        assert_eq!(s.search("%ya", 9).unwrap().len(), 0);
        let (row, new) = s.since(0).unwrap();
        assert_eq!((new.len(), s.newest_row().unwrap()), (1, row));
        assert!(s.since(row).unwrap().1.is_empty());
    }

    #[test]
    fn old_archives_gain_the_new_column() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(&SCHEMA.replace(
            "CREATE TABLE IF NOT EXISTS blocked(jid TEXT PRIMARY KEY);",
            "",
        ))
        .unwrap();
        let s = Store::init(c).unwrap();
        s.batch(|t| t.put(&msg(PN, "a", 1)).map(|_| ())).unwrap();
        assert_eq!(s.messages(PN, 1).unwrap()[0].expires, 0);
        assert!(s.blocked().unwrap().is_empty());
    }
}
