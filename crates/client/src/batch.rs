use super::{Client, Frame, VecDeque};
const LIMIT: usize = 64;

#[derive(Default)]
pub(super) struct Batch {
    bytes: Vec<u8>,
    ops: VecDeque<u16>,
    sent: bool,
    writing: bool,
    offset: usize,
}
impl Batch {
    pub(super) fn busy(&self) -> bool {
        !self.ops.is_empty()
    }
}

impl Client {
    fn queue(&mut self, op: u16, args: &[u32]) -> Result<(), i32> {
        self.queue_bytes(op, args.iter().flat_map(|v| v.to_be_bytes()).collect())
    }
    fn queue_bytes(&mut self, op: u16, data: Vec<u8>) -> Result<(), i32> {
        if self.failed {
            return Err(-1);
        }
        let batch = &mut self.batch;
        if batch.sent || batch.writing {
            return Err(-2);
        }
        if batch.ops.len() >= LIMIT {
            return Err(3);
        }
        let seq = self.seq.checked_add(batch.ops.len() as u64 + 1).ok_or(-1)?;
        Frame {
            kind: 0,
            major: 0,
            minor: op,
            seq,
            time: 0,
            data,
        }
        .write(&mut batch.bytes)
        .map_err(|_| -1)?;
        batch.ops.push_back(op);
        Ok(())
    }
    pub fn queue_fill(
        &mut self,
        image: u32,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        rgb: u32,
    ) -> Result<(), i32> {
        self.queue(3, &[image, x, y, w, h, rgb])
    }
    pub fn queue_present(&mut self, window: u32, image: u32) -> Result<(), i32> {
        self.queue(8, &[window, image])
    }
    pub fn queue_sync(&mut self) -> Result<(), i32> {
        self.queue(1, &[])
    }
    /// Returns the number of replies to drain. No strip is queued on rejection.
    pub fn queue_rgb(
        &mut self,
        id: u32,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        pixels: &[u8],
    ) -> Result<usize, i32> {
        if self.batch.sent || self.batch.writing {
            return Err(-2);
        }
        let strips = self.rgb_strips(id, x, y, w, h, pixels)?;
        let n = strips.len();
        let count = self.batch.ops.len() + n;
        if count > LIMIT {
            return Err(3);
        }
        self.seq.checked_add(count as u64).ok_or(-1)?;
        for strip in strips {
            self.queue_bytes(x12_wire::RGB_RECT, strip)?;
        }
        Ok(n)
    }
    /// Write the batch without waiting for any replies. Transport writes can block.
    pub fn flush_batch(&mut self) -> Result<(), i32> {
        if self.failed {
            return Err(-1);
        }
        if self.batch.sent || !self.batch.busy() {
            return Err(-2);
        }
        self.failed = true;
        self.batch.writing = true;
        while self.batch.offset < self.batch.bytes.len() {
            match self.writer.write(&self.batch.bytes[self.batch.offset..]) {
                Ok(0) => return Err(-1),
                Ok(n) => self.batch.offset += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    self.failed = false;
                    return Err(-3);
                }
                Err(_) => return Err(-1),
            }
        }
        self.writer.flush().map_err(|_| -1)?;
        self.batch.writing = false;
        self.batch.offset = 0;
        self.batch.bytes.clear();
        self.batch.sent = true;
        self.failed = false;
        Ok(())
    }
    /// Consume one reply in submission order. Positive errors consume a slot.
    pub fn next_reply(&mut self) -> Result<(), i32> {
        if self.failed {
            return Err(-1);
        }
        if !self.batch.sent {
            return Err(-2);
        }
        let op = *self.batch.ops.front().ok_or(-2)?;
        let result = self.reply(self.seq + 1, op, 0).map(|_| ());
        if result == Err(-3) {
            return result;
        }
        self.batch.ops.pop_front();
        self.batch.sent = self.batch.busy();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{sink, Cursor};

    #[test]
    fn ordered_failure_and_input_between_replies() {
        let mut bytes = Vec::new();
        for (kind, major, minor, seq, words) in [
            (1, 0, 0, 1, vec![1u32, 65536, 1024, 1]),
            (1, 0, 3, 2, vec![]),
            (2, 0, 3, 3, vec![2]),
            (3, 1, 1, 3, vec![5, 6, 7]),
            (1, 0, 1, 4, vec![]),
            (1, 0, 1, 5, vec![]),
        ] {
            Frame {
                kind,
                major,
                minor,
                seq,
                time: 0,
                data: words.into_iter().flat_map(u32::to_be_bytes).collect(),
            }
            .write(&mut bytes)
            .unwrap();
        }
        let mut c = Client::open(Cursor::new(bytes), sink()).unwrap();
        c.queue_fill(1, 0, 0, 1, 1, 0).unwrap();
        c.queue_fill(1, 0, 0, 0, 1, 0).unwrap();
        c.queue_sync().unwrap();
        assert_eq!(c.next_reply(), Err(-2));
        c.flush_batch().unwrap();
        assert_eq!(c.sync(), Err(-2));
        assert_eq!(c.queue_sync(), Err(-2));
        c.next_reply().unwrap();
        assert_eq!(c.next_reply(), Err(2));
        c.next_reply().unwrap();
        assert_eq!(c.next_event().unwrap().window, 5);
        c.sync().unwrap();
    }
}
