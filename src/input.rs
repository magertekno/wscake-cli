//! Kotak ketik sederhana yang paham grafem, kata, dan banyak baris.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Default)]
pub struct Input {
    pub text: String,
    cursor: usize,
}

impl Input {
    pub fn new(text: impl Into<String>) -> Self {
        let text = text.into();
        Self {
            cursor: text.len(),
            text,
        }
    }

    pub fn take(&mut self) -> String {
        self.cursor = 0;
        std::mem::take(&mut self.text)
    }

    pub fn insert(&mut self, s: &str) {
        let s = crate::model::clean(s);
        self.text.insert_str(self.cursor, &s);
        self.cursor += s.len();
    }

    fn prev(&self) -> usize {
        self.text[..self.cursor]
            .graphemes(true)
            .next_back()
            .map_or(0, |g| self.cursor - g.len())
    }

    fn next(&self) -> usize {
        self.text[self.cursor..]
            .graphemes(true)
            .next()
            .map_or(self.cursor, |g| self.cursor + g.len())
    }

    fn word_left(&self) -> usize {
        let t = self.text[..self.cursor].trim_end();
        t.rfind(char::is_whitespace)
            .map_or(0, |i| i + t[i..].chars().next().map_or(1, char::len_utf8))
    }

    fn word_right(&self) -> usize {
        let rest = &self.text[self.cursor..];
        let skip = rest.len() - rest.trim_start().len();
        let end = rest[skip..]
            .find(char::is_whitespace)
            .unwrap_or(rest.len() - skip);
        self.cursor + skip + end
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i)
    }

    fn cut(&mut self, from: usize, to: usize) {
        self.text.replace_range(from..to, "");
        self.cursor = from;
    }

    /// Mengembalikan `true` kalau tombolnya dipakai.
    pub fn key(&mut self, k: KeyEvent) -> bool {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        match k.code {
            KeyCode::Char('w') if ctrl => self.cut(self.word_left(), self.cursor),
            KeyCode::Backspace if ctrl || alt => self.cut(self.word_left(), self.cursor),
            KeyCode::Char('u') if ctrl => self.cut(self.line_start(), self.cursor),
            KeyCode::Char('a') if ctrl => self.cursor = self.line_start(),
            KeyCode::Char(_) if ctrl || alt => return false,
            KeyCode::Char(c) => self.insert(c.encode_utf8(&mut [0; 4])),
            KeyCode::Backspace => self.cut(self.prev(), self.cursor),
            KeyCode::Delete => self.cut(self.cursor, self.next()),
            KeyCode::Left if ctrl || alt => self.cursor = self.word_left(),
            KeyCode::Right if ctrl || alt => self.cursor = self.word_right(),
            KeyCode::Left => self.cursor = self.prev(),
            KeyCode::Right => self.cursor = self.next(),
            KeyCode::Home => self.cursor = self.line_start(),
            KeyCode::End => self.cursor = self.line_end(),
            _ => return false,
        }
        true
    }

    /// Pindah baris. `false` kalau sudah di tepi.
    pub fn vertical(&mut self, down: bool) -> bool {
        let start = self.line_start();
        let col = self.text[start..self.cursor].width();
        let target = if down {
            let end = self.line_end();
            if end == self.text.len() {
                return false;
            }
            end + 1
        } else {
            if start == 0 {
                return false;
            }
            self.text[..start - 1].rfind('\n').map_or(0, |i| i + 1)
        };
        self.cursor = target;
        let end = self.line_end();
        let mut used = 0;
        for g in self.text[target..end].graphemes(true) {
            if used + g.width() > col {
                break;
            }
            used += g.width();
            self.cursor += g.len();
        }
        true
    }

    /// Baris yang sudah dibungkus, plus posisi kursor (kolom, baris).
    pub fn layout(&self, width: usize) -> (Vec<String>, (usize, usize)) {
        let width = width.max(2);
        let (mut rows, mut used) = (vec![String::new()], 0);
        let (mut at, mut cursor) = (0, (0, 0));
        for g in self.text.graphemes(true) {
            if at == self.cursor {
                cursor = (used, rows.len() - 1);
            }
            if g == "\n" {
                rows.push(String::new());
                used = 0;
            } else {
                if used + g.width() > width {
                    rows.push(String::new());
                    used = 0;
                    if at == self.cursor {
                        cursor = (0, rows.len() - 1);
                    }
                }
                rows.last_mut().expect("selalu ada baris").push_str(g);
                used += g.width();
            }
            at += g.len();
        }
        if at == self.cursor {
            if used >= width {
                rows.push(String::new());
                used = 0;
            }
            cursor = (used, rows.len() - 1);
        }
        (rows, cursor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(i: &mut Input, code: KeyCode, m: KeyModifiers) {
        assert!(i.key(KeyEvent::new(code, m)));
    }

    #[test]
    fn edits_whole_graphemes() {
        let mut i = Input::new("hai 👨‍👩‍👧");
        press(&mut i, KeyCode::Backspace, KeyModifiers::NONE);
        assert_eq!(i.text, "hai ");
        press(&mut i, KeyCode::Char('w'), KeyModifiers::CONTROL);
        assert_eq!(i.text, "");
        press(&mut i, KeyCode::Backspace, KeyModifiers::NONE);
    }

    #[test]
    fn moves_between_lines() {
        let mut i = Input::new("panjang\nab\nakhir");
        assert!(i.vertical(false));
        i.insert("|");
        assert_eq!(i.text, "panjang\nab|\nakhir");
        assert!(i.vertical(false) && !i.vertical(false));
        assert!(i.vertical(true) && i.vertical(true) && !i.vertical(true));
    }

    #[test]
    fn cursor_follows_wrap() {
        let i = Input::new("abcd");
        let (rows, cur) = i.layout(4);
        assert_eq!((rows.len(), cur), (2, (0, 1)));
        let i = Input::new("ab\n");
        assert_eq!(i.layout(10).1, (0, 1));
    }

    #[test]
    fn word_jumps() {
        let mut i = Input::new("satu dua  tiga");
        press(&mut i, KeyCode::Left, KeyModifiers::CONTROL);
        i.insert("X");
        assert_eq!(i.text, "satu dua  Xtiga");
        press(&mut i, KeyCode::Home, KeyModifiers::NONE);
        press(&mut i, KeyCode::Right, KeyModifiers::CONTROL);
        i.insert("Y");
        assert!(i.text.starts_with("satuY dua"));
    }
}
