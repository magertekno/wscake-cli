//! Emoji yang sering dipakai. Kata kuncinya ada di `locales/emoji.csv`.

use std::sync::OnceLock;

pub const QUICK: [&str; 6] = ["👍", "🧡", "😂", "😮", "😢", "🙏"];

/// Emoji beserta kata kuncinya di semua bahasa, dipisah baris baru.
fn all() -> &'static [(String, String)] {
    static ALL: OnceLock<Vec<(String, String)>> = OnceLock::new();
    ALL.get_or_init(|| {
        let rows = crate::lang::parse(include_str!("../locales/emoji.csv"));
        let rows = rows.into_iter().skip(1).filter(|r| r.len() > 1);
        rows.map(|r| (r[0].clone(), r[1..].join("\n"))).collect()
    })
}

/// Cocok di bahasa mana pun, jadi "cake" tetap ketemu walau tampilannya Indonesia.
pub fn search(query: &str) -> Vec<&'static str> {
    let q = query.trim().to_lowercase();
    let all = all().iter();
    if q.is_empty() {
        let rest = all.map(|e| e.0.as_str()).filter(|e| !QUICK.contains(e));
        return QUICK.into_iter().chain(rest).collect();
    }
    all.filter(|(_, k)| k.contains(&q))
        .map(|e| e.0.as_str())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn unique_and_searchable() {
        let set: std::collections::HashSet<_> = all().iter().map(|e| e.0.as_str()).collect();
        assert_eq!(set.len(), all().len());
        assert!(QUICK.iter().all(|q| set.contains(q) && q.width() == 2));
        assert!(all().iter().all(|e| e.1.lines().count() == 4));
        for word in ["stroberi", "strawberry", "草莓", "いちご"] {
            assert_eq!(search(word), ["🍓"], "{word}");
        }
        assert_eq!(search("").len(), all().len());
    }
}
