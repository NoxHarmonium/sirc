//! Reading and writing the fields of a message. `PROTOCOL.md` has the layouts.

/// Reads fields from the front of a request. Every method returns `None` if it is not all there.
#[derive(Debug)]
pub struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    #[must_use]
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        if self.bytes.len() < count {
            return None;
        }
        let (taken, rest) = self.bytes.split_at(count);
        self.bytes = rest;
        Some(taken)
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    pub fn u16(&mut self) -> Option<u16> {
        self.take(2)
            .map(|bytes| u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from(self.u16()?) << 16 | u32::from(self.u16()?))
    }

    /// A length byte, then that many characters. Which characters are allowed is for the caller.
    pub fn string(&mut self) -> Option<String> {
        let count = usize::from(self.u8()?);
        String::from_utf8(self.take(count)?.to_vec()).ok()
    }

    /// A count byte, then that many strings.
    pub fn lines(&mut self) -> Option<Vec<String>> {
        (0..self.u8()?).map(|_| self.string()).collect()
    }

    /// Succeeds if there is nothing left over.
    #[must_use]
    pub fn end(&self) -> Option<()> {
        self.bytes.is_empty().then_some(())
    }
}

/// Builds the body of a message.
#[derive(Debug, Default)]
pub struct Writer(pub Vec<u8>);

impl Writer {
    pub fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    pub fn u16(&mut self, value: u16) {
        self.0.extend(value.to_be_bytes());
    }

    pub fn u32(&mut self, value: u32) {
        self.0.extend(value.to_be_bytes());
    }

    pub fn bytes(&mut self, value: &[u8]) {
        self.0.extend_from_slice(value);
    }

    /// A count of things, which callers keep to what a byte holds.
    pub fn count(&mut self, count: usize) {
        self.u8(u8::try_from(count).unwrap_or(u8::MAX));
    }

    pub fn string(&mut self, text: &str) {
        self.count(text.len());
        self.bytes(text.as_bytes());
    }

    pub fn lines(&mut self, lines: &[String]) {
        self.count(lines.len());
        for line in lines {
            self.string(line);
        }
    }
}
