use super::{BODY, COLS, LIMIT, ROWS};
fn printable(code: u32, shift: bool, ru: bool) -> Option<char> {
    let (keys, base, upper) = match code {
        2..=13 => (
            2,
            "1234567890-=",
            if ru {
                "!\"№;%:?*()_+"
            } else {
                "!@#$%^&*()_+"
            },
        ),
        16..=27 if ru => (16, "йцукенгшщзхъ", "ЙЦУКЕНГШЩЗХЪ"),
        30..=40 if ru => (30, "фывапролджэ", "ФЫВАПРОЛДЖЭ"),
        44..=53 if ru => (44, "ячсмитьбю.", "ЯЧСМИТЬБЮ,"),
        16..=27 => (16, "qwertyuiop[]", "QWERTYUIOP{}"),
        30..=40 => (30, "asdfghjkl;'", "ASDFGHJKL:\""),
        44..=53 => (44, "zxcvbnm,./", "ZXCVBNM<>?"),
        41 if ru => (41, "ё", "Ё"),
        41 => (41, "\x60", "~"),
        43 => (43, "\\", "|"),
        57 => (57, " ", " "),
        28 => (28, "\n", "\n"),
        _ => return None,
    };
    (if shift { upper } else { base })
        .chars()
        .nth((code - keys) as usize)
}

pub(super) struct Snapshot {
    pub(super) chars: Vec<char>,
    pub(super) pos: usize,
    pub(super) anchor: Option<usize>,
}

#[derive(Default)]
pub(super) struct Buffer {
    pub(super) chars: Vec<char>,
    pub(super) pos: usize,
    pub(super) scroll: usize,
    pub(super) ru: bool,
    pub(super) saved: Vec<char>,
    pub(super) anchor: Option<usize>,
    pub(super) clipboard: Vec<char>,
    pub(super) undo: std::collections::VecDeque<Snapshot>,
    pub(super) redo: Vec<Snapshot>,
    pub(super) message: &'static str,
}
impl Buffer {
    pub(super) fn lines(&self) -> Vec<usize> {
        let mut starts = vec![0];
        for (i, c) in self.chars.iter().enumerate() {
            if *c == '\n' || i + 1 - starts.last().unwrap() == COLS {
                starts.push(i + 1);
            }
        }
        starts
    }
    pub(super) fn locate(&mut self, lines: &[usize], row: usize, col: usize) {
        self.pos = if row >= lines.len() {
            self.chars.len()
        } else {
            let end = lines.get(row + 1).map_or(self.chars.len(), |n| n - 1);
            (lines[row] + col).min(end)
        };
    }
    pub(super) fn selection(&self) -> std::ops::Range<usize> {
        let a = self.anchor.unwrap_or(self.pos);
        a.min(self.pos)..a.max(self.pos)
    }
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            chars: self.chars.clone(),
            pos: self.pos,
            anchor: self.anchor,
        }
    }
    fn restore(&mut self, s: Snapshot) {
        self.chars = s.chars;
        self.pos = s.pos;
        self.anchor = s.anchor;
        self.status();
    }
    fn status(&mut self) {
        self.message = if self.chars == self.saved {
            "SAVED"
        } else {
            "EDITED"
        };
    }
    fn change(&mut self, range: std::ops::Range<usize>, insert: &[char]) {
        let bytes = |s: &[char]| s.iter().map(|c| c.len_utf8()).sum::<usize>();
        if bytes(&self.chars) - bytes(&self.chars[range.clone()]) + bytes(insert) > LIMIT {
            self.message = "FULL";
            return;
        }
        if &self.chars[range.clone()] != insert {
            if self.undo.len() >= 64 {
                self.undo.pop_front();
            }
            self.undo.push_back(self.snapshot());
            self.redo.clear();
            self.chars.splice(range.clone(), insert.iter().copied());
        }
        self.pos = range.start + insert.len();
        self.anchor = None;
        self.status();
    }
    fn history(&mut self, redo: bool) {
        if redo {
            if let Some(s) = self.redo.pop() {
                self.undo.push_back(self.snapshot());
                self.restore(s);
            }
        } else if let Some(s) = self.undo.pop_back() {
            self.redo.push(self.snapshot());
            self.restore(s);
        }
    }
    pub(super) fn key(&mut self, code: u32, state: u32) {
        let shift = state & 2 != 0;
        let ctrl = state & 4 != 0;
        let range = self.selection();
        if code == 64 {
            if state & 8 == 0 {
                self.ru = !self.ru
            }
            return;
        }
        if ctrl && !matches!(code, 102 | 107) {
            if state & 8 != 0 {
                return;
            }
            match code {
                30 => {
                    self.anchor = Some(0);
                    self.pos = self.chars.len();
                }
                46 | 45 if !range.is_empty() => {
                    self.clipboard = self.chars[range.clone()].to_vec();
                    if code == 45 {
                        self.change(range, &[]);
                    }
                }
                47 if !self.clipboard.is_empty() => self.change(range, &self.clipboard.clone()),
                44 => self.history(shift),
                21 => self.history(true),
                _ => {}
            }
            return;
        }
        if matches!(code, 102 | 103 | 105 | 106 | 107 | 108) {
            if shift {
                self.anchor.get_or_insert(self.pos);
            } else {
                self.anchor = None;
                if !range.is_empty() && matches!(code, 105 | 106) {
                    self.pos = if code == 105 { range.start } else { range.end };
                    return;
                }
            }
            let lines = self.lines();
            let row = lines.partition_point(|&p| p <= self.pos) - 1;
            let col = self.pos - lines[row];
            match code {
                105 => self.pos = self.pos.saturating_sub(1),
                106 => self.pos = (self.pos + 1).min(self.chars.len()),
                102 if ctrl => self.pos = 0,
                107 if ctrl => self.pos = self.chars.len(),
                102 => self.pos = lines[row],
                107 => self.locate(&lines, row, COLS),
                103 if row > 0 => self.locate(&lines, row - 1, col),
                108 if row + 1 < lines.len() => self.locate(&lines, row + 1, col),
                _ => {}
            }
            return;
        }
        match code {
            14 | 111 if !range.is_empty() => self.change(range, &[]),
            14 if self.pos > 0 => self.change(self.pos - 1..self.pos, &[]),
            111 if self.pos < self.chars.len() => self.change(self.pos..self.pos + 1, &[]),
            _ => {
                if let Some(c) = printable(code, shift, self.ru) {
                    self.change(range, &[c])
                }
            }
        }
    }
    pub(super) fn pointer(&mut self, x: usize, y: usize, drag: bool) {
        if !drag {
            self.anchor = None;
            if !(BODY..BODY + 16 * ROWS).contains(&y) {
                return;
            }
        } else if self.anchor.is_none() {
            return;
        }
        let row = self.scroll + y.saturating_sub(BODY) / 16;
        self.locate(&self.lines(), row, x.saturating_sub(12) / 8);
        if !drag {
            self.anchor = Some(self.pos)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn buffer(s: &str) -> Buffer {
        Buffer {
            chars: s.chars().collect(),
            saved: s.chars().collect(),
            pos: s.chars().count(),
            ..Default::default()
        }
    }
    #[test]
    fn selection_history_and_branching() {
        let mut b = buffer("русский");
        b.key(105, 3);
        b.key(105, 3);
        assert_eq!(b.selection(), 5..7);
        b.key(45, 5);
        assert_eq!(b.chars.len(), 5);
        b.key(44, 5);
        assert_eq!(b.selection(), 5..7);
        assert_eq!(b.message, "SAVED");
        b.key(21, 5);
        b.key(102, 5);
        b.key(47, 5);
        assert_eq!(b.chars.iter().collect::<String>(), "ийрусск");
        b.key(44, 5);
        b.key(30, 1);
        b.key(44, 7);
        assert_eq!(b.chars.iter().collect::<String>(), "aрусск");
    }
    #[test]
    fn paste_checks_bytes_after_replacement() {
        let mut b = buffer(&"я".repeat(LIMIT / 2));
        b.key(30, 5);
        b.key(46, 5);
        b.key(47, 5);
        assert!(b.undo.is_empty());
        b.key(47, 5);
        assert_eq!(b.message, "FULL");
        assert_eq!(b.chars.len(), LIMIT / 2);
        b.key(30, 5);
        b.key(111, 1);
        b.key(47, 5);
        assert_eq!(b.chars, b.saved);
    }
    #[test]
    fn drag_over_lines_and_undo() {
        let mut b = buffer("aб\ncd");
        b.pointer(24, BODY, false);
        b.pointer(24, BODY + 16, true);
        assert_eq!(b.selection(), 1..4);
        b.key(30, 1);
        assert_eq!(b.chars.iter().collect::<String>(), "aad");
        b.key(44, 5);
        assert_eq!(b.selection(), 1..4);
        b.key(106, 1);
        assert_eq!(b.pos, 4);
    }
    #[test]
    fn history_limit() {
        let mut b = Buffer::default();
        for _ in 0..80 {
            b.key(30, 1)
        }
        for _ in 0..80 {
            b.key(44, 5)
        }
        assert_eq!(b.chars.len(), 16);
    }
}
