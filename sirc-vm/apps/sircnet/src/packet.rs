//! The packet on the line: `SYN SOH type seq len payload CRC-16`.

pub const SYN: u8 = 0x16;
pub const SOH: u8 = 0x01;
/// Bit 7 of the type byte: another fragment of the message follows.
pub const MORE: u8 = 0x80;
pub const ACK: u8 = 0x70;
pub const NAK: u8 = 0x71;
pub const MAX_PAYLOAD: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    /// The type byte, with [`MORE`] if set.
    pub kind: u8,
    pub seq: u8,
    pub payload: Vec<u8>,
}

impl Packet {
    /// # Panics
    ///
    /// If the payload is longer than [`MAX_PAYLOAD`].
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        assert!(self.payload.len() <= MAX_PAYLOAD, "payload too long");
        let len = u8::try_from(self.payload.len()).expect("checked above");
        let mut bytes = vec![SYN, SOH, self.kind, self.seq, len];
        bytes.extend_from_slice(&self.payload);
        let crc = crc16(&bytes[2..]);
        bytes.extend_from_slice(&crc.to_be_bytes());
        bytes
    }
}

/// CRC-16 as XMODEM has it: polynomial `0x1021`, starting at 0, high bit first.
#[must_use]
pub fn crc16(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |crc, &byte| {
        (0..8).fold(crc ^ (u16::from(byte) << 8), |crc, _| {
            if crc & 0x8000 == 0 {
                crc << 1
            } else {
                (crc << 1) ^ 0x1021
            }
        })
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Received {
    Packet(Packet),
    /// A packet that must be answered with `NAK`, with its sequence number if that had arrived.
    Damaged(u8),
}

/// Finds packets in a stream of bytes, ignoring what is between them.
#[derive(Debug, Default)]
pub struct Parser {
    /// From the SYN on, while a packet is arriving.
    buffer: Vec<u8>,
}

impl Parser {
    #[must_use]
    pub fn mid_packet(&self) -> bool {
        self.buffer.len() > 1
    }

    pub fn push(&mut self, byte: u8) -> Option<Received> {
        match (self.buffer.len(), byte) {
            (0, SYN) | (1, SOH) => self.buffer.push(byte),
            (0, _) => {}
            (1, _) => {
                if byte != SYN {
                    self.buffer.clear();
                }
            }
            _ => self.buffer.push(byte),
        }
        let len = usize::from(*self.buffer.get(4)?);
        if len > MAX_PAYLOAD {
            return Some(Received::Damaged(self.abandon()));
        }
        if self.buffer.len() < 5 + len + 2 {
            return None;
        }
        let (body, crc) = self.buffer[2..].split_at(3 + len);
        let received = if crc16(body).to_be_bytes() == crc {
            Received::Packet(Packet {
                kind: body[0],
                seq: body[1],
                payload: body[3..].to_vec(),
            })
        } else {
            Received::Damaged(body[1])
        };
        self.buffer.clear();
        Some(received)
    }

    /// Throws away a part packet and says what sequence number to `NAK`.
    pub fn abandon(&mut self) -> u8 {
        let seq = self.buffer.get(3).copied().unwrap_or(0);
        self.buffer.clear();
        seq
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(parser: &mut Parser, bytes: &[u8]) -> Vec<Received> {
        bytes.iter().filter_map(|&byte| parser.push(byte)).collect()
    }

    fn packet() -> Packet {
        Packet {
            kind: 3,
            seq: 9,
            payload: b"hello".to_vec(),
        }
    }

    #[test]
    fn the_crc_is_the_xmodem_one() {
        assert_eq!(crc16(b"123456789"), 0x31C3);
    }

    #[test]
    fn a_packet_is_found_among_noise() {
        let mut bytes = vec![b'x', SYN, b'y', SYN, SYN];
        bytes.extend_from_slice(&packet().encode()[1..]);
        bytes.push(b'z');
        assert_eq!(
            parse(&mut Parser::default(), &bytes),
            [Received::Packet(packet())]
        );
    }

    #[test]
    fn a_changed_byte_is_noticed() {
        let mut bytes = packet().encode();
        bytes[6] ^= 1;
        assert_eq!(
            parse(&mut Parser::default(), &bytes),
            [Received::Damaged(9)]
        );
    }

    #[test]
    fn an_impossible_length_is_refused_at_once() {
        let mut parser = Parser::default();
        assert_eq!(
            parse(&mut parser, &[SYN, SOH, 3, 4, 129]),
            [Received::Damaged(4)]
        );
        assert!(!parser.mid_packet());
    }
}
