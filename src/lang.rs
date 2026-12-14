//! Bahasa antarmuka. Semua teks ada di `locales/strings.csv`; teks Indonesia di
//! kode menjadi kuncinya, jadi kodenya tetap enak dibaca.

use std::collections::HashMap;
use std::fmt::Display;
use std::path::Path;
use std::sync::{OnceLock, RwLock};

pub struct Language {
    pub id: &'static str,
    pub name: &'static str,
}

/// Urutannya sama dengan kolom di CSV.
pub const ALL: [Language; 4] = [
    Language {
        id: "id",
        name: "Indonesia",
    },
    Language {
        id: "en",
        name: "English",
    },
    Language {
        id: "zh",
        name: "简体中文",
    },
    Language {
        id: "ja",
        name: "日本語",
    },
];

const STRINGS: &str = include_str!("../locales/strings.csv");

type Table = HashMap<&'static str, [&'static str; 4]>;

/// Terjemahkan teks. Argumen mengisi `{}` secara berurutan, atau `{0}`, `{1}`, …
/// kalau urutan katanya berbeda di bahasa lain.
macro_rules! tr {
    ($key:literal) => {
        $crate::lang::get($key)
    };
    ($key:literal, $($arg:expr),+ $(,)?) => {
        $crate::lang::fill($key, &[$(&$arg as &dyn std::fmt::Display),+])
    };
}

/// Tandai teks di konstanta supaya ikut diperiksa; diterjemahkan saat ditampilkan.
macro_rules! mark {
    ($key:literal) => {
        $key
    };
}

#[cfg(not(test))]
mod current {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static LANG: AtomicUsize = AtomicUsize::new(0);
    pub fn get() -> usize {
        LANG.load(Ordering::Relaxed)
    }
    pub fn set(i: usize) {
        LANG.store(i, Ordering::Relaxed);
    }
}

// Uji berjalan paralel, jadi tiap uji punya bahasanya sendiri.
#[cfg(test)]
mod current {
    thread_local!(static LANG: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
    pub fn get() -> usize {
        LANG.get()
    }
    pub fn set(i: usize) {
        LANG.set(i);
    }
}

pub fn index() -> usize {
    current::get()
}

pub fn set(id: &str) {
    current::set(ALL.iter().position(|l| l.id == id).unwrap_or(0));
}

/// Tebak dari pengaturan sistem. Tanpa petunjuk yang jelas, pakai Indonesia.
pub fn detect() -> &'static str {
    let var = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default();
    // Windows tidak memakai variabel itu.
    #[cfg(windows)]
    let var = if var.is_empty() {
        sys_locale::get_locale().unwrap_or_default()
    } else {
        var
    };
    ALL.iter()
        .find(|l| var.starts_with(l.id))
        .map_or("id", |l| l.id)
}

fn table() -> &'static RwLock<Table> {
    static TABLE: OnceLock<RwLock<Table>> = OnceLock::new();
    TABLE.get_or_init(|| RwLock::new(read(STRINGS)))
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

fn read(csv: &str) -> Table {
    parse(csv)
        .into_iter()
        .skip(1)
        .filter(|r| r.len() >= ALL.len() && !r[0].is_empty())
        .map(|r| {
            let row: [&'static str; 4] = std::array::from_fn(|i| leak(&r[i]));
            (row[0], row)
        })
        .collect()
}

/// Terjemahan buatan pengguna menimpa bawaan, cukup berisi baris yang ingin diubah.
pub fn customize(path: &Path) -> std::io::Result<()> {
    let text = match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    };
    let extra = read(&text);
    table()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .extend(extra);
    Ok(())
}

pub fn get(key: &'static str) -> &'static str {
    let t = table().read().unwrap_or_else(|e| e.into_inner());
    match t.get(key).map(|row| row[index()]) {
        Some(s) if !s.is_empty() => s,
        _ => key,
    }
}

pub fn fill(key: &'static str, args: &[&dyn Display]) -> String {
    let mut rest = get(key);
    let (mut out, mut next) = (String::with_capacity(rest.len() + 16), 0);
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let Some(close) = rest[open..].find('}').map(|i| open + i) else {
            break;
        };
        let slot = &rest[open + 1..close];
        let at = if slot.is_empty() {
            Some(next)
        } else {
            slot.parse().ok()
        };
        match at.and_then(|i| args.get(i)) {
            Some(a) => out.push_str(&a.to_string()),
            None => out.push_str(&rest[open..=close]),
        }
        next += usize::from(slot.is_empty());
        rest = &rest[close + 1..];
    }
    out + rest
}

/// CSV menurut RFC 4180: tanda kutip ganda, koma, dan baris baru di dalam kutipan.
pub fn parse(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell) = (vec![], vec![], String::new());
    let mut quoted = false;
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                cell.push('"');
                it.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Semua kunci `tr!` dan `mark!` di kode, ditambah teks bantuan baris perintah.
    fn used() -> BTreeSet<String> {
        fn scan(dir: &Path, out: &mut BTreeSet<String>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    scan(&p, out);
                } else if !p.ends_with("lang.rs") {
                    let s = std::fs::read_to_string(&p).unwrap();
                    // `include_str!(` juga berakhiran sama, jadi dibuang dulu.
                    let s = s.replace("_str!(", "");
                    for m in ["tr!(", "mark!("] {
                        for part in s.split(m).skip(1) {
                            let Some(lit) = part.trim_start().strip_prefix('"') else {
                                continue;
                            };
                            let mut key = String::new();
                            let mut it = lit.chars();
                            while let Some(c) = it.next() {
                                match c {
                                    '"' => break,
                                    '\\' => match it.next().unwrap() {
                                        'n' => key.push('\n'),
                                        '\n' => {
                                            let rest = it.as_str().trim_start();
                                            it = rest.chars();
                                        }
                                        c => key.push(c),
                                    },
                                    c => key.push(c),
                                }
                            }
                            out.insert(key);
                        }
                    }
                }
            }
        }
        let mut out = BTreeSet::new();
        scan(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
        out.extend(crate::cli::help_texts());
        out
    }

    fn slots(s: &str) -> usize {
        s.matches('{').count()
    }

    #[test]
    fn every_text_is_translated() {
        let rows = parse(STRINGS);
        assert_eq!(rows[0], ["id", "en", "zh", "ja"]);
        let known: BTreeSet<_> = rows.iter().skip(1).map(|r| r[0].clone()).collect();
        assert_eq!(known.len(), rows.len() - 1, "ada kunci ganda");
        for r in &rows[1..] {
            assert_eq!(r.len(), 4, "jumlah kolom: {r:?}");
            assert!(r.iter().all(|c| !c.trim().is_empty()), "kosong: {r:?}");
            assert!(
                r.iter().all(|c| slots(c) == slots(&r[0])),
                "isian berbeda: {r:?}"
            );
        }
        let used = used();
        let missing: Vec<_> = used.difference(&known).collect();
        assert!(missing.is_empty(), "belum ada di CSV: {missing:#?}");
        let unused: Vec<_> = known.difference(&used).collect();
        assert!(unused.is_empty(), "tidak dipakai lagi: {unused:#?}");
    }

    #[test]
    fn fills_in_order_or_by_number() {
        assert_eq!(fill("{} dan {}", &[&1, &"dua"]), "1 dan dua");
        assert_eq!(fill("{1} lalu {0}", &[&1, &"dua"]), "dua lalu 1");
        assert_eq!(fill("tanpa {x}", &[&1]), "tanpa {x}");
        // Isi yang memuat kurung kurawal tidak boleh ikut diolah.
        assert_eq!(fill("{} {}", &[&"{}", &"b"]), "{} b");
    }

    #[test]
    fn csv_quotes() {
        let r = parse("a,\"b,\"\"c\"\"\nd\"\r\ne,f");
        assert_eq!(r, [vec!["a", "b,\"c\"\nd"], vec!["e", "f"]]);
    }
}
