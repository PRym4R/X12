use x12::Client;
mod note;
use note::{Note, LIMIT};

const W: usize = 576;
const H: usize = 352;
const COLS: usize = 68;
const ROWS: usize = 16;
const BODY: usize = 48;

mod buffer;
use buffer::Buffer;
fn label(bits: &mut [u32], font: &[u8], x: usize, y: usize, text: &str) {
    for (i, ch) in text.chars().enumerate() {
        let glyph = match ch {
            '\n' => continue,
            '№' => 0x4ff,
            c if (c as usize) < 0x500 => c as usize,
            _ => 63,
        };
        let col = x + i;
        if col >= W / 8 {
            break;
        }
        for j in 0..16 {
            bits[(y + j) * (W / 32) + col / 4] |=
                (font[glyph * 16 + j] as u32) << (24 - 8 * (col % 4));
        }
    }
}

fn draw(c: &mut Client, b: &mut Buffer, font: &[u8]) -> Result<(), i32> {
    let lines = b.lines();
    let row = lines.partition_point(|&p| p <= b.pos) - 1;
    let col = b.pos - lines[row];
    b.scroll = b.scroll.min(row).max((row + 1).saturating_sub(ROWS));
    let mut bits = vec![0; W * H / 32];
    label(&mut bits, font, 2, 7, "X12 EDIT   /   note.txt");
    label(
        &mut bits,
        font,
        51,
        7,
        &format!("{}   {:>10}", if b.ru { "RU" } else { "EN" }, b.message),
    );
    let selection = b.selection();
    for (r, &start) in lines.iter().enumerate().skip(b.scroll).take(ROWS) {
        let end = lines.get(r + 1).copied().unwrap_or(b.chars.len());
        let line: String = b.chars[start..end].iter().collect();
        let y = BODY + (r - b.scroll) * 16;
        label(&mut bits, font, 2, y, &line);
        for at in start.max(selection.start)..end.min(selection.end) {
            let cell = 2 + at - start;
            for py in y..y + 16 {
                bits[py * (W / 32) + cell / 4] ^= 0xff << (24 - 8 * (cell % 4));
            }
        }
    }
    label(
        &mut bits,
        font,
        2,
        324,
        "Ctrl+S Save   F6 EN/RU   Ctrl+Z Undo   Ctrl+Y Redo",
    );
    label(
        &mut bits,
        font,
        54,
        324,
        &format!("Ln {}  Col {}", row + 1, col + 1),
    );
    c.bitmap(1, 0x142335, 0xf8f1db, &bits)?;
    for y in [31, 313] {
        c.fill(1, 0, y, W as u32, 1, 0x367680)?;
    }
    c.fill(
        1,
        (16 + col * 8) as u32,
        (BODY + 16 * (row - b.scroll)) as u32,
        2,
        15,
        0xffac50,
    )?;
    c.present(1, 1)
}

fn main() -> Result<(), i32> {
    let font = std::fs::read("/font").map_err(|_| -1)?;
    let (mut note, text) = match Note::open("/dev/vda") {
        Ok((file, text)) => (Some(file), text),
        Err(_) => (None, String::new()),
    };
    let mut b = Buffer {
        chars: text.chars().collect(),
        saved: text.chars().collect(),
        message: if note.is_none() {
            "RAM ONLY"
        } else if text.is_empty() {
            "NEW"
        } else {
            "LOADED"
        },
        ..Buffer::default()
    };
    b.pos = b.chars.len();
    let mut c = Client::open(std::io::stdin(), std::io::stdout())?;
    c.create_window(1, 32, 24, W as u32, H as u32)?;
    c.select_input(1, 1 | 8 | 16, 32)?;
    c.create_image(1, W as u32, H as u32)?;
    draw(&mut c, &mut b, &font)?;
    c.sync()?;
    eprintln!("Editor ready, bytes={}", text.len());
    loop {
        let e = c.next_event()?;
        match e.kind {
            1 | 4 => b.pointer(e.a as usize, e.b as usize, e.kind == 4),
            2 if e.a == 31 && e.b & 4 != 0 => {
                if e.b & 8 != 0 {
                    continue;
                }
                let text: String = b.chars.iter().collect();
                if note.as_mut().is_some_and(|f| f.save(&text).is_ok()) {
                    b.saved.clone_from(&b.chars);
                    b.message = "SAVED";
                    eprintln!("Note saved, bytes={}", text.len());
                } else {
                    b.message = "SAVE ERROR";
                    eprintln!("Note save failed");
                }
            }
            2 => b.key(e.a, e.b),
            _ => continue,
        }
        draw(&mut c, &mut b, &font)?;
    }
}

#[test]
fn editing() {
    let mut b = Buffer::default();
    for code in [30, 48, 105, 46, 111, 28, 64, 33, 14, 26] {
        b.key(code, 1)
    }
    assert_eq!(b.chars.iter().collect::<String>(), "ac\nх");
    b.key(103, 1);
    assert_eq!(b.pos, 1);
    b.key(107, 1);
    assert_eq!(b.pos, 2);
    b.key(108, 1);
    assert_eq!(b.pos, 4);
    b.key(102, 1);
    assert_eq!(b.pos, 3);
    b.key(41, 3);
    assert_eq!(b.chars[3], 'Ё');
}
