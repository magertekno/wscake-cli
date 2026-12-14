//! Tipe data yang dipakai bersama oleh penyimpanan, koneksi, dan tampilan.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Text,
    Image,
    Video,
    Audio,
    Voice,
    Document,
    Sticker,
    Contact,
    Location,
    Poll,
    System,
    Deleted,
    Unsupported,
    Buttons,
    Event,
}

impl Kind {
    const ALL: [Kind; 15] = [
        Kind::Text,
        Kind::Image,
        Kind::Video,
        Kind::Audio,
        Kind::Voice,
        Kind::Document,
        Kind::Sticker,
        Kind::Contact,
        Kind::Location,
        Kind::Poll,
        Kind::System,
        Kind::Deleted,
        Kind::Unsupported,
        Kind::Buttons,
        Kind::Event,
    ];

    pub fn code(self) -> i64 {
        self as i64
    }

    pub fn from_code(code: i64) -> Self {
        usize::try_from(code)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
            .unwrap_or(Kind::Unsupported)
    }

    /// Simbol selebar satu kolom, aman di semua font terminal.
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Text => "",
            Kind::Image => "▣",
            Kind::Video => "▶",
            Kind::Audio => "♫",
            Kind::Voice => "◉",
            Kind::Document => "▤",
            Kind::Sticker => "❖",
            Kind::Contact => "☻",
            Kind::Location => "⌖",
            Kind::Poll => "▥",
            Kind::System => "•",
            Kind::Deleted => "⊘",
            Kind::Unsupported => "?",
            Kind::Buttons => "▭",
            Kind::Event => "◈",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Text => "",
            Kind::Image => tr!("Foto"),
            Kind::Video => tr!("Video"),
            Kind::Audio => tr!("Audio"),
            Kind::Voice => tr!("Pesan suara"),
            Kind::Document => tr!("Dokumen"),
            Kind::Sticker => tr!("Stiker"),
            Kind::Contact => tr!("Kontak"),
            Kind::Location => tr!("Lokasi"),
            Kind::Poll => tr!("Polling"),
            Kind::System => "",
            Kind::Deleted => tr!("Pesan ini telah dihapus"),
            Kind::Unsupported => tr!("Pesan ini belum didukung. Buka di HP."),
            Kind::Buttons => tr!("Pesan bertombol"),
            Kind::Event => tr!("Acara"),
        }
    }

    pub fn has_media(self) -> bool {
        matches!(
            self,
            Kind::Image | Kind::Video | Kind::Audio | Kind::Voice | Kind::Document | Kind::Sticker
        )
    }
}

/// Urutannya penting: status hanya boleh naik, kecuali dari `Failed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Status {
    Failed,
    #[default]
    Pending,
    Sent,
    Delivered,
    Read,
}

impl Status {
    pub fn code(self) -> i64 {
        self as i64
    }

    pub fn from_code(code: i64) -> Self {
        match code {
            0 => Status::Failed,
            2 => Status::Sent,
            3 => Status::Delivered,
            4 => Status::Read,
            _ => Status::Pending,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Quote {
    pub id: String,
    pub sender: String,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct Msg {
    pub chat: String,
    pub id: String,
    pub sender: String,
    /// Alamat asli di kawat (bisa LID), dipakai untuk balasan, reaksi, dan tanda baca.
    pub wire_chat: String,
    pub wire_sender: String,
    pub from_me: bool,
    pub ts: i64,
    pub kind: Kind,
    pub text: String,
    /// Keterangan singkat: nama berkas, durasi, atau ukuran.
    pub detail: String,
    pub quote: Option<Quote>,
    pub status: Status,
    pub edited: bool,
    pub forwarded: bool,
    pub seen: bool,
    pub thumb: Option<Vec<u8>>,
    /// Protobuf asli, dibutuhkan untuk mengunduh, mengutip, dan meneruskan.
    pub raw: Option<Vec<u8>>,
    /// Lokasi berkas lokal kalau medianya sudah diunduh.
    pub file: Option<String>,
    /// Pasangan (emoji, pengirim).
    pub reactions: Vec<(String, String)>,
    pub readers: usize,
    /// Detik Unix saat pesan sementara menghilang; 0 berarti tetap.
    pub expires: i64,
}

impl Msg {
    /// Ringkasan satu baris untuk daftar chat, kutipan, dan notifikasi.
    pub fn summary(&self) -> String {
        summary(self.kind, &self.text, &self.detail)
    }
}

pub fn summary(kind: Kind, text: &str, detail: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match kind {
        Kind::Text | Kind::System => text,
        Kind::Deleted | Kind::Unsupported => format!("{} {}", kind.icon(), kind.label()),
        _ if !text.is_empty() => format!("{} {text}", kind.icon()),
        Kind::Document if !detail.is_empty() => format!("{} {detail}", kind.icon()),
        _ => format!("{} {}", kind.icon(), kind.label()),
    }
}

#[derive(Debug, Clone, Default)]
pub struct Chat {
    pub jid: String,
    pub name: String,
    pub ts: i64,
    pub unread: i64,
    pub pinned: bool,
    pub archived: bool,
    pub muted: bool,
    pub last: String,
    pub last_from_me: bool,
    pub last_kind: Kind,
    pub last_status: Status,
    pub last_sender: String,
}

impl Chat {
    pub fn is_group(&self) -> bool {
        is_group(&self.jid)
    }
}

pub fn is_group(jid: &str) -> bool {
    jid.ends_with("@g.us")
}

pub fn user_part(jid: &str) -> &str {
    jid.split(['@', ':']).next().unwrap_or(jid)
}

/// Nama cadangan kalau kontak belum dikenal.
pub fn pretty_jid(jid: &str) -> String {
    let user = user_part(jid);
    if jid.ends_with("@s.whatsapp.net") {
        match user.strip_prefix("62") {
            Some(rest) if rest.len() >= 7 && rest.is_ascii() => {
                format!("+62 {}-{}-{}", &rest[..3], &rest[3..7], &rest[7..])
            }
            _ => format!("+{user}"),
        }
    } else if is_group(jid) {
        tr!("Grup tanpa nama").into()
    } else {
        // LID bukan nomor telepon, jadi jangan ditampilkan seperti nomor.
        let tail: String = user.chars().rev().take(4).collect();
        tr!("Kontak ·{}", tail.chars().rev().collect::<String>())
    }
}

/// Buang karakter kontrol dan pembalik arah teks. Pesan datang dari orang lain,
/// jadi jangan sampai isinya bisa mengendalikan terminal.
pub fn clean(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' => Some(' '),
            c if c.is_control() => None,
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => None,
            c => Some(c),
        })
        .collect()
}

pub fn clean_line(text: &str) -> String {
    clean(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn human_size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.0} KB", bytes as f64 / 1024.0),
        1_048_576..1_073_741_824 => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
        _ => format!("{:.1} GB", bytes as f64 / 1_073_741_824.0),
    }
}

pub fn human_secs(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for k in Kind::ALL {
            assert_eq!(Kind::from_code(k.code()), k);
        }
        for s in [
            Status::Failed,
            Status::Pending,
            Status::Sent,
            Status::Delivered,
            Status::Read,
        ] {
            assert_eq!(Status::from_code(s.code()), s);
        }
        assert_eq!(Kind::from_code(-1), Kind::Unsupported);
    }

    #[test]
    fn clean_strips_terminal_escapes() {
        assert_eq!(clean("a\x1b[31mb\x07\r\nc\u{202e}d"), "a[31mb\ncd");
    }

    #[test]
    fn unknown_names() {
        assert_eq!(
            pretty_jid("6281234567890@s.whatsapp.net"),
            "+62 812-3456-7890"
        );
        assert_eq!(pretty_jid("10000012345@lid"), "Kontak ·2345");
        assert_eq!(pretty_jid("62é@s.whatsapp.net"), "+62é");
    }
}
