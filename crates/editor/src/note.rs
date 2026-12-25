use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};

pub const LIMIT: usize = 60000;
const SLOT: u64 = 65536;
const MAGIC: &[u8; 8] = b"X12NOTE1";

// Keep the last committed slot intact until the next save has been flushed.
pub struct Note {
    file: File,
    generation: u64,
}
impl Note {
    pub fn open(path: &str) -> io::Result<(Self, String)> {
        let mut file = File::options().read(true).write(true).open(path)?;
        let mut magic = [0; 8];
        file.read_exact(&mut magic)?;
        if &magic != MAGIC || file.seek(SeekFrom::End(0))? != 1024 * 1024 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut generation = 0;
        let mut text = String::new();
        for i in 0..2 {
            file.seek(SeekFrom::Start(4096 + i * SLOT))?;
            let mut header = [0; 12];
            file.read_exact(&mut header)?;
            let version = u64::from_le_bytes(header[..8].try_into().unwrap());
            let n = u32::from_le_bytes(header[8..].try_into().unwrap()) as usize;
            if version <= generation || version % 2 != i || n > LIMIT {
                continue;
            }
            let mut bytes = vec![0; n];
            file.read_exact(&mut bytes)?;
            if let Ok(s) = String::from_utf8(bytes) {
                text = s;
                generation = version
            }
        }
        Ok((Self { file, generation }, text))
    }
    pub fn save(&mut self, text: &str) -> io::Result<()> {
        if text.len() > LIMIT {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let version = self
            .generation
            .checked_add(1)
            .ok_or(io::ErrorKind::InvalidData)?;
        let offset = 4096 + (version % 2) * SLOT;
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.write_all(&[0; 12])?;
        self.file.write_all(text.as_bytes())?;
        self.file.sync_all()?;
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.write_all(&version.to_le_bytes())?;
        self.file.write_all(&(text.len() as u32).to_le_bytes())?;
        self.file.sync_all()?;
        self.generation = version;
        Ok(())
    }
}
