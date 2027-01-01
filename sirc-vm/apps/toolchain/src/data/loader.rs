//! Sends a program to the system ROM's monitor as S-records, over a serial line. Only what differs
//! from the copy sent last time need go.

use std::io::{self, Read, Write};
use std::ops::Range;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const WORD_BYTES: usize = 2;
const RECORD_WORDS: usize = 32;
/// A record may not cross from one segment to the next
const SEGMENT_WORDS: usize = 0x1_0000;
/// The development cartridge's RAM, as word addresses
const DEV_RAM: Range<u32> = 0x50_0000..0x58_0000;
/// Where the cartridge header's fields are, in words from the start of the image
const HEADER: u32 = 0x0200;
const ENTRY: u32 = 0x0204;
const HEADER_END: u32 = 0x0240;
const MAGIC: &[u8] = b"SIRC";
const ATTEMPTS: usize = 3;
/// The words checked with one `CRC` when verifying, so that a difference can be placed
const VERIFY_WORDS: u32 = 0x400;
const REPLY_TIMEOUT: Duration = Duration::from_secs(30);
/// The line is taken to be quiet after this long with nothing on it
const QUIET: Duration = Duration::from_millis(300);

fn error(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// The CRC-32 that the monitor's `CRC` word gives for these bytes: most significant bit first,
/// not the reflected form that zip files use.
fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(u32::MAX, |crc, byte| {
        (0..8).fold(crc ^ (u32::from(*byte) << 24), |crc, _| {
            if crc & 0x8000_0000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x04C1_1DB7
            }
        })
    })
}

/// A linked cartridge image and the word address it was linked to.
#[derive(Debug)]
pub struct Program<'a> {
    image: &'a [u8],
    base: u32,
    entry: u32,
}

impl<'a> Program<'a> {
    pub fn new(image: &'a [u8], base: u32) -> io::Result<Self> {
        let byte = |word: u32| word as usize * WORD_BYTES;
        if !image.len().is_multiple_of(WORD_BYTES)
            || image.len() < byte(HEADER_END)
            || &image[byte(HEADER)..byte(HEADER) + MAGIC.len()] != MAGIC
        {
            return Err(error("not a program with a cartridge header"));
        }
        let mut entry = [0; 4];
        entry.copy_from_slice(&image[byte(ENTRY)..byte(ENTRY) + 4]);
        let entry = u32::from_be_bytes(entry);
        // The first instruction, two words, must be in the file
        let offset = entry.checked_sub(base).filter(|offset| {
            *offset >= HEADER_END && entry % 2 == 0 && byte(*offset) + 4 <= image.len()
        });
        if offset.is_none() {
            return Err(error(format!(
                "the program starts at 0x{entry:06X}, which is not in the file: link it with \
                 -s {base}"
            )));
        }
        // Found out here, not minutes later when the console refuses a record
        let words = image.len() / WORD_BYTES;
        if DEV_RAM.contains(&base) && words > (DEV_RAM.end - base) as usize {
            return Err(error(format!(
                "the program is {words} words, more than the development cartridge holds from \
                 0x{base:06X}"
            )));
        }
        Ok(Self { image, base, entry })
    }

    pub fn entry(&self) -> u32 {
        self.entry
    }

    /// The bytes of the image to send, in records' worth at most: all of it, or the words that
    /// differ from `sent`. A word that has not changed is never sent again, as the running program
    /// may have written to it. The header's magic words are left out, as they are sent by
    /// themselves.
    pub fn changes(&self, sent: Option<&[u8]>) -> Vec<Range<usize>> {
        let magic = HEADER as usize * WORD_BYTES;
        let differs = |at: usize| {
            let word = at..at + WORD_BYTES;
            !(magic..magic + MAGIC.len()).contains(&at)
                && sent.is_none_or(|sent| sent.get(word.clone()) != Some(&self.image[word]))
        };
        let mut records: Vec<Range<usize>> = Vec::new();
        for at in (0..self.image.len()).step_by(WORD_BYTES) {
            if !differs(at) {
                continue;
            }
            let starts_segment =
                (self.base as usize + at / WORD_BYTES).is_multiple_of(SEGMENT_WORDS);
            match records.last_mut() {
                Some(last)
                    if last.end == at
                        && last.len() < RECORD_WORDS * WORD_BYTES
                        && !starts_segment =>
                {
                    last.end += WORD_BYTES;
                }
                _ => records.push(at..at + WORD_BYTES),
            }
        }
        records
    }
}

/// An S-record. The address counts words, not bytes.
fn record(kind: u8, address: u32, data: &[u8]) -> String {
    let mut body = vec![u8::try_from(data.len() + 5).expect("records are short")];
    body.extend(address.to_be_bytes());
    body.extend(data);
    let sum = body.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    body.push(!sum);
    format!("S{kind}{}", hex::encode_upper(body))
}

/// The monitor at the other end of a serial line.
pub struct Monitor {
    output: Box<dyn Write>,
    input: Receiver<Vec<u8>>,
    got: String,
    /// Whether `verify` found the monitor in `DECIMAL`
    decimal: bool,
}

impl Monitor {
    pub fn new(mut input: impl Read + Send + 'static, output: impl Write + 'static) -> Self {
        // A thread, so that a reply can be waited for with a time limit on any kind of line
        let (sender, receiver) = channel();
        thread::spawn(move || {
            let mut buffer = [0; 256];
            while let Ok(count @ 1..) = input.read(&mut buffer) {
                if sender.send(buffer[..count].to_vec()).is_err() {
                    break;
                }
            }
        });
        Self {
            output: Box::new(output),
            input: receiver,
            got: String::new(),
            decimal: false,
        }
    }

    /// Reads until one of the endings arrives, and returns what came before and with it.
    fn read(&mut self, endings: &[&str]) -> io::Result<String> {
        let deadline = Instant::now() + REPLY_TIMEOUT;
        while !endings.iter().any(|ending| self.got.contains(ending)) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.input.recv_timeout(left) {
                Ok(bytes) => self.got.extend(bytes.into_iter().map(char::from)),
                Err(RecvTimeoutError::Timeout) => {
                    return Err(error(format!(
                        "no answer from the console: is it at the monitor? If a load was cut \
                         short, type Control-C there and try again. Got {:?}",
                        self.got
                    )))
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(error("the console closed the line"))
                }
            }
        }
        Ok(std::mem::take(&mut self.got))
    }

    fn send(&mut self, line: &str, endings: &[&str]) -> io::Result<String> {
        self.got.clear();
        self.output.write_all(format!("{line}\r").as_bytes())?;
        self.output.flush()?;
        self.read(endings)
    }

    /// Wakes a monitor that is waiting for its first key, and throws away what it says.
    fn wake(&mut self) -> io::Result<()> {
        self.send("", &["\n"])?;
        while self.input.recv_timeout(QUIET).is_ok() {}
        Ok(())
    }

    /// Sends one data record to a monitor in LOAD, again if it answers that it was not stored.
    fn store(&mut self, address: u32, data: &[u8]) -> io::Result<()> {
        let line = record(3, address, data);
        for _ in 0..ATTEMPTS {
            if !self.send(&line, &[".", "?"])?.contains('?') {
                return Ok(());
            }
        }
        self.send(&record(7, 0, &[]), &[" ok\r\n"])?;
        Err(error(format!(
            "the monitor would not store the words at 0x{address:06X}"
        )))
    }

    /// Loads the parts of the program given by `changes`, then runs it if asked to.
    ///
    /// The header's magic words are cleared first and written last, so that a load that stops
    /// part way leaves no program that a cartridge would run.
    pub fn load(
        &mut self,
        program: &Program,
        changes: &[Range<usize>],
        run: bool,
        mut progress: impl FnMut(usize),
    ) -> io::Result<()> {
        self.wake()?;
        self.send("LOAD", &["\n"])?;
        let magic = HEADER as usize * WORD_BYTES;
        let magic_address = program.base + HEADER;
        if !changes.is_empty() {
            self.store(magic_address, &[0; MAGIC.len()])?;
        }
        let mut done = 0;
        for range in changes {
            let mut data = program.image[range.clone()].to_vec();
            for (at, byte) in range.clone().zip(data.iter_mut()) {
                if (magic..magic + MAGIC.len()).contains(&at) {
                    *byte = 0;
                }
            }
            let offset = u32::try_from(range.start / WORD_BYTES).map_err(|_| error("too big"))?;
            self.store(program.base + offset, &data)?;
            done += range.len();
            progress(done);
        }
        if !changes.is_empty() {
            self.store(magic_address, MAGIC)?;
        }
        self.send(&record(7, program.entry, &[]), &[" ok\r\n"])?;
        // LOAD leaves the start address on the stack. JUMP takes it; otherwise it is dropped.
        if run {
            // Wait for the echo: closing sooner can lose the line
            self.send("JUMP", &["JUMP\r\n"])?;
        } else {
            self.send("2DROP", &[" ok\r\n"])?;
        }
        Ok(())
    }

    /// Asks the console for the CRC of each block of the program, and returns the word addresses
    /// of the blocks that do not hold what the image does. The monitor's number base is put back.
    pub fn verify(&mut self, program: &Program) -> io::Result<Vec<Range<u32>>> {
        // The same digits print as `10` if the monitor was in `HEX`, and as `A` if in `DECIMAL`
        let reply = self.send("10 HEX U.", &[" ok\r\n", "?"])?;
        self.decimal = reply
            .split_once('\n')
            .is_some_and(|(_, printed)| printed.split_whitespace().next() == Some("A"));
        let mut differing = Vec::new();
        let mut start = program.base;
        let mut data = program.image;
        while !data.is_empty() {
            // Blocks end on round addresses, so none crosses from one segment to the next
            let to_boundary = VERIFY_WORDS - start % VERIFY_WORDS;
            let (block, rest) = data.split_at(data.len().min(to_boundary as usize * WORD_BYTES));
            let words = u32::try_from(block.len() / WORD_BYTES).map_err(|_| error("too big"))?;
            let reply = self.send(
                &format!("{start:06X}. {words:X} CRC U. U."),
                &[" ok\r\n", "?"],
            )?;
            if console_crc(&reply) != Some(crc32(block)) {
                if console_crc(&reply).is_none() {
                    return Err(error(format!("the monitor gave no CRC: {reply:?}")));
                }
                differing.push(start..start + words);
            }
            start += words;
            data = rest;
        }
        if self.decimal {
            self.send("DECIMAL", &[" ok\r\n"])?;
        }
        Ok(differing)
    }

    /// Starts the program at `entry`, once `verify` has passed.
    pub fn run(&mut self, entry: u32) -> io::Result<()> {
        // Wait for the echo: closing sooner can lose the line
        // The address is read in `HEX`, before the base goes back
        let base = if self.decimal { " DECIMAL" } else { "" };
        self.send(&format!("HEX {entry:06X}.{base} JUMP"), &["JUMP\r\n"])?;
        Ok(())
    }
}

/// Reads the answer to `CRC U. U.`: the echo of the line, then the high half and the low half.
fn console_crc(reply: &str) -> Option<u32> {
    let mut words = reply.split_once('\n')?.1.split_whitespace();
    let mut half = || u16::from_str_radix(words.next()?, 16).ok();
    let high = half()?;
    let low = half()?;
    Some(u32::from(high) << 16 | u32::from(low))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u32 = 0x50_0000;

    fn image() -> Vec<u8> {
        let mut image = vec![0; 0x0300 * WORD_BYTES];
        image[0x0400..0x0404].copy_from_slice(MAGIC);
        image[0x0408..0x040C].copy_from_slice(&(BASE + HEADER_END).to_be_bytes());
        image
    }

    #[test]
    fn the_crc_is_the_one_the_rom_computes() {
        assert_eq!(crc32(b"123456789"), 0xFC89_1918);
    }

    #[test]
    fn a_crc_reply_is_the_high_half_then_the_low() {
        let reply = "500000. 1000 CRC U. U.\r\nFC89 19  ok\r\n";
        assert_eq!(console_crc(reply), Some(0xFC89_0019));
        assert_eq!(console_crc("500000. 1000 CRC U. U.\r\n? ok\r\n"), None);
    }

    #[test]
    fn records_are_motorola_s_records() {
        assert_eq!(record(3, 0x50_0000, &[0x12, 0x34]), "S30700500000123462");
        assert_eq!(record(7, 0, &[]), "S70500000000FA");
    }

    #[test]
    fn a_first_load_sends_everything_but_the_magic() {
        let image = image();

        let changes = Program::new(&image, BASE).unwrap().changes(None);

        let total: usize = changes.iter().map(Range::len).sum();
        assert_eq!(total, image.len() - MAGIC.len());
    }

    #[test]
    fn a_later_load_sends_only_the_words_that_differ() {
        let sent = image();
        let mut image = sent.clone();
        image[0x0481] = 1;
        image[0x0487] = 1;
        image.extend([7, 7]);

        let changes = Program::new(&image, BASE).unwrap().changes(Some(&sent));

        // The unchanged words between 0x0482 and 0x0485 are left alone
        assert_eq!(changes, [0x0480..0x0482, 0x0486..0x0488, 0x0600..0x0602]);
    }

    #[test]
    fn no_record_crosses_a_segment() {
        let mut image = image();
        let base = 0x50_FFFE;
        image[0x0408..0x040C].copy_from_slice(&(base + HEADER_END).to_be_bytes());

        let changes = Program::new(&image, base).unwrap().changes(None);

        assert_eq!(changes[..2], [0..4, 4..68]);
    }

    #[test]
    fn a_program_must_fit_in_the_development_cartridge() {
        let mut image = image();
        image.resize(0x8_0000 * WORD_BYTES + WORD_BYTES, 0);

        let message = Program::new(&image, BASE).unwrap_err().to_string();

        assert!(message.contains("more than"), "{message}");
    }

    #[test]
    fn a_program_must_have_a_header_and_be_linked_where_it_is_sent() {
        assert!(Program::new(&[0; 16], BASE).is_err());
        let message = Program::new(&image(), 0x40_0000).unwrap_err().to_string();
        assert!(message.contains("link it with"), "{message}");
    }
}
