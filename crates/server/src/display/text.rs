//! Minimal keyboard layout provider. The text protocol is layout independent.
use super::wm::Policy;
use x12_wire::Frame;

impl Policy {
    pub(super) fn set_focus(&mut self, target: Option<(u32, u32)>) {
        if self.focus != target {
            self.cancel_text();
            self.focus = target;
        }
    }

    fn text(&self, minor: u16, text: &str) {
        let Some((owner, window)) = self.focus else {
            return;
        };
        let Some(tx) = self.outputs.get(&owner) else {
            return;
        };
        let cursor = if minor == 1 { text.len() as u32 } else { 0 };
        let mut data: Vec<_> = [window, cursor, cursor]
            .into_iter()
            .flat_map(u32::to_be_bytes)
            .collect();
        data.extend_from_slice(text.as_bytes());
        let event = Frame {
            kind: 3,
            major: 4,
            minor,
            seq: 0,
            time: 0,
            data,
        };
        if tx.try_send(event).is_err() {
            #[cfg(unix)]
            self.shutdown(owner);
        }
    }

    pub(crate) fn cancel_text(&mut self) {
        if std::mem::take(&mut self.composing) {
            self.text(3, "");
        }
    }

    pub(super) fn type_key(&mut self, code: u32, state: u32, alt: bool) -> bool {
        if state & 4 != 0 {
            return false;
        }
        if alt {
            if !matches!(code, 57 | 40) {
                return false;
            }
            if state & 8 != 0 {
                return true;
            }
            self.cancel_text();
            if code == 57 {
                self.russian = !self.russian;
            } else {
                self.composing = true;
                self.text(1, "´");
            }
            return true;
        }
        if self.composing && matches!(code, 1 | 14) {
            self.cancel_text();
            return true;
        }
        let shifted = state & 2 != 0;
        let Some(ch) = character(code, shifted, self.russian) else {
            return false;
        };
        let mut s = ch.to_string();
        if std::mem::take(&mut self.composing) {
            s = match "aeiouyAEIOUY ".find(ch) {
                Some(i) => "áéíóúýÁÉÍÓÚÝ´".chars().nth(i).unwrap().to_string(),
                None => format!("´{ch}"),
            };
        }
        self.text(2, &s);
        true
    }
}

fn character(code: u32, shift: bool, ru: bool) -> Option<char> {
    let (start, en, russian) = match code {
        2..=13 => (
            2,
            ["1234567890-=", "!@#$%^&*()_+"],
            ["1234567890-=", "!\"№;%:?*()_+"],
        ),
        16..=27 => (
            16,
            ["qwertyuiop[]", "QWERTYUIOP{}"],
            ["йцукенгшщзхъ", "ЙЦУКЕНГШЩЗХЪ"],
        ),
        30..=40 => (
            30,
            ["asdfghjkl;'", "ASDFGHJKL:\""],
            ["фывапролджэ", "ФЫВАПРОЛДЖЭ"],
        ),
        41 => (41, ["`", "~"], ["ё", "Ё"]),
        43 => (43, ["\\", "|"], ["\\", "/"]),
        44..=53 => (
            44,
            ["zxcvbnm,./", "ZXCVBNM<>?"],
            ["ячсмитьбю.", "ЯЧСМИТЬБЮ,"],
        ),
        57 => return Some(' '),
        _ => return None,
    };
    let row = if ru { russian } else { en };
    row[shift as usize].chars().nth((code - start) as usize)
}
