//! The service's end of the stop and wait protocol: it acknowledges what arrives, joins fragments
//! into messages, and sends its own messages a packet at a time.

use std::collections::VecDeque;

use log::debug;

use crate::packet::{Packet, Parser, Received, ACK, MAX_PAYLOAD, MORE, NAK};

/// A part packet that gets no further for this long is dropped.
pub const STALL_MS: u64 = 1000;
/// How long to wait for an ACK, once the packet has had time to cross the line.
pub const REPLY_MS: u64 = 5000;
/// Times a packet is sent before the line is given up as too noisy.
pub const MAX_SENDS: u32 = 4;
/// 2400 baud, ten bits to a character.
const CHARACTERS_PER_SECOND: u64 = 240;
/// No request comes near this, so a longer one is a fault at the other end.
const MAX_MESSAGE: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub kind: u8,
    pub body: Vec<u8>,
}

/// Faults to make on request, so that the other end's recovery can be tested.
#[derive(Debug, Clone, Copy, Default)]
pub struct Faults {
    /// Damages every Nth data packet, counting each direction by itself.
    pub corrupt_every: Option<u32>,
    /// Drops the call once, when this many data packets have been sent.
    pub drop_after: Option<u32>,
}

impl Faults {
    fn corrupts(self, count: u32) -> bool {
        self.corrupt_every
            .is_some_and(|every| every != 0 && count.is_multiple_of(every))
    }
}

#[derive(Debug)]
struct InFlight {
    packet: Packet,
    deadline: u64,
    sends: u32,
}

/// What the line has to do after a byte or a tick.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Nothing,
    /// A whole message arrived. Anything still being sent has been given up.
    Message(Message),
    /// The message marked as the last of the call has been acknowledged, or given up.
    Finished,
    TooNoisy,
    /// A fault asked for: the line has gone.
    Dropped,
}

#[derive(Debug, Default)]
pub struct Link {
    faults: Faults,
    data_received: u32,
    data_sent: u32,
    parser: Parser,
    last_byte: u64,
    accepted: Option<u8>,
    incoming: Option<Message>,
    queue: VecDeque<(u8, Vec<u8>)>,
    in_flight: Option<InFlight>,
    seq: u8,
    hang_up_when_sent: bool,
    dropped: bool,
    output: Vec<u8>,
}

impl Link {
    #[must_use]
    pub fn new(faults: Faults) -> Self {
        Self {
            faults,
            ..Self::default()
        }
    }

    /// Forgets the last call. The fault counts carry on, so a dropped call can be redialled.
    pub fn reset(&mut self) {
        *self = Self {
            faults: self.faults,
            data_received: self.data_received,
            data_sent: self.data_sent,
            ..Self::default()
        };
    }

    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }

    /// Queues a message, split into as many packets as it takes. With `last` the call is to end
    /// once it has gone.
    pub fn send(&mut self, message: &Message, last: bool, now: u64) {
        let mut chunks: Vec<_> = message.body.chunks(MAX_PAYLOAD).collect();
        if chunks.is_empty() {
            chunks.push(&[]);
        }
        let count = chunks.len();
        for (index, chunk) in chunks.into_iter().enumerate() {
            let more = if index + 1 == count { 0 } else { MORE };
            self.queue.push_back((message.kind | more, chunk.to_vec()));
        }
        self.hang_up_when_sent = last;
        self.send_next(now);
    }

    fn send_next(&mut self, now: u64) {
        if self.in_flight.is_some() {
            return;
        }
        let Some((kind, payload)) = self.queue.pop_front() else {
            return;
        };
        let packet = Packet {
            kind,
            seq: self.seq,
            payload,
        };
        self.seq = self.seq.wrapping_add(1);
        self.in_flight = Some(InFlight {
            packet,
            deadline: 0,
            sends: 0,
        });
        self.transmit(now);
    }

    fn transmit(&mut self, now: u64) {
        let Some(in_flight) = &mut self.in_flight else {
            return;
        };
        let mut bytes = in_flight.packet.encode();
        self.data_sent += 1;
        if self.faults.corrupts(self.data_sent) {
            debug!("Damaging a packet on the way out");
            let last = bytes.len() - 1;
            bytes[last] ^= 0x20;
        }
        let crossing = bytes.len() as u64 * 1000 / CHARACTERS_PER_SECOND;
        in_flight.sends += 1;
        in_flight.deadline = now + crossing + REPLY_MS;
        self.output.extend(bytes);
        if self.faults.drop_after == Some(self.data_sent) {
            self.dropped = true;
        }
    }

    fn resend(&mut self, now: u64) -> Event {
        match &self.in_flight {
            Some(in_flight) if in_flight.sends >= MAX_SENDS => Event::TooNoisy,
            _ => {
                self.transmit(now);
                Event::Nothing
            }
        }
    }

    fn reply(&mut self, kind: u8, seq: u8) {
        self.output.extend(
            Packet {
                kind,
                seq,
                payload: Vec::new(),
            }
            .encode(),
        );
    }

    /// Drops a part packet that has stalled. Looked at before a byte is taken as well as on a tick,
    /// so that a late byte cannot finish one however seldom the ticks come.
    fn expire_partial(&mut self, now: u64) {
        if self.parser.mid_packet() && now >= self.last_byte + STALL_MS {
            let seq = self.parser.abandon();
            self.reply(NAK, seq);
        }
    }

    pub fn receive(&mut self, byte: u8, now: u64) -> Event {
        self.expire_partial(now);
        self.last_byte = now;
        let event = match self.parser.push(byte) {
            None => Event::Nothing,
            Some(Received::Damaged(seq)) => {
                self.reply(NAK, seq);
                Event::Nothing
            }
            Some(Received::Packet(packet)) => self.packet(packet, now),
        };
        self.or_dropped(event)
    }

    pub fn tick(&mut self, now: u64) -> Event {
        self.expire_partial(now);
        let due = self.in_flight.as_ref().is_some_and(|f| now >= f.deadline);
        let event = if due {
            self.resend(now)
        } else {
            Event::Nothing
        };
        let event = match event {
            Event::TooNoisy if self.hang_up_when_sent => Event::Finished,
            other => other,
        };
        self.or_dropped(event)
    }

    fn or_dropped(&mut self, event: Event) -> Event {
        if self.dropped {
            self.dropped = false;
            Event::Dropped
        } else {
            event
        }
    }

    fn packet(&mut self, packet: Packet, now: u64) -> Event {
        // An ACK or NAK has no payload and no more bit. One that has is ignored, and is never data.
        let control = matches!(packet.kind & !MORE, ACK | NAK);
        if control && (packet.kind & MORE != 0 || !packet.payload.is_empty()) {
            return Event::Nothing;
        }
        let awaited = self.in_flight.as_ref().map(|f| f.packet.seq);
        match packet.kind {
            ACK if awaited == Some(packet.seq) => {
                self.in_flight = None;
                self.send_next(now);
                if self.in_flight.is_none() && self.hang_up_when_sent {
                    return Event::Finished;
                }
                Event::Nothing
            }
            NAK if awaited.is_some() => match self.resend(now) {
                Event::TooNoisy if self.hang_up_when_sent => Event::Finished,
                other => other,
            },
            ACK | NAK => Event::Nothing,
            _ => self.data(packet),
        }
    }

    /// Whether a new data packet can be the next part of a message.
    fn fits(&self, packet: &Packet) -> bool {
        let so_far = self
            .incoming
            .as_ref()
            .map_or(0, |message| message.body.len());
        let same_type = self
            .incoming
            .as_ref()
            .is_none_or(|message| message.kind == packet.kind & !MORE);
        let empty_fragment = packet.kind & MORE != 0 && packet.payload.is_empty();
        same_type && !empty_fragment && so_far + packet.payload.len() <= MAX_MESSAGE
    }

    fn data(&mut self, packet: Packet) -> Event {
        self.data_received += 1;
        if self.faults.corrupts(self.data_received) {
            debug!("Taking a packet as damaged on the way in");
            self.reply(NAK, packet.seq);
            return Event::Nothing;
        }
        if self.accepted == Some(packet.seq) {
            self.reply(ACK, packet.seq);
            return Event::Nothing;
        }
        // Refused before anything changes, so that what has arrived of a message is kept.
        if !self.fits(&packet) {
            debug!("Refusing a fragment that cannot belong to a message");
            self.reply(NAK, packet.seq);
            return Event::Nothing;
        }
        self.reply(ACK, packet.seq);
        self.accepted = Some(packet.seq);
        // The other end has moved on, so what was being sent to it is of no use.
        self.in_flight = None;
        self.queue.clear();
        self.hang_up_when_sent = false;
        let kind = packet.kind & !MORE;
        let mut message = self.incoming.take().unwrap_or_else(|| Message {
            kind,
            body: Vec::new(),
        });
        message.body.extend(packet.payload);
        if packet.kind & MORE == 0 {
            Event::Message(message)
        } else {
            self.incoming = Some(message);
            Event::Nothing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(link: &mut Link, packet: &Packet, now: u64) -> Event {
        packet
            .encode()
            .into_iter()
            .map(|byte| link.receive(byte, now))
            .find(|event| *event != Event::Nothing)
            .unwrap_or(Event::Nothing)
    }

    fn packets(bytes: &[u8]) -> Vec<Packet> {
        let mut parser = Parser::default();
        bytes
            .iter()
            .filter_map(|&byte| match parser.push(byte) {
                Some(Received::Packet(packet)) => Some(packet),
                _ => None,
            })
            .collect()
    }

    fn control(kind: u8, seq: u8) -> Packet {
        Packet {
            kind,
            seq,
            payload: Vec::new(),
        }
    }

    fn long_message() -> Message {
        Message {
            kind: 0x44,
            body: vec![b'a'; MAX_PAYLOAD + 1],
        }
    }

    #[test]
    fn fragments_are_joined_and_a_repeat_is_acknowledged_once_more() {
        let mut link = Link::default();
        let first = Packet {
            kind: 6 | MORE,
            seq: 0,
            payload: b"ab".to_vec(),
        };
        let second = Packet {
            kind: 6,
            seq: 1,
            payload: b"cd".to_vec(),
        };
        assert_eq!(feed(&mut link, &first, 0), Event::Nothing);
        assert_eq!(feed(&mut link, &first, 0), Event::Nothing);
        let Event::Message(message) = feed(&mut link, &second, 0) else {
            panic!("no message");
        };
        assert_eq!(message.body, b"abcd");
        assert_eq!(
            packets(&link.take_output()),
            [control(ACK, 0), control(ACK, 0), control(ACK, 1)]
        );
    }

    #[test]
    fn each_packet_waits_for_the_one_before_it() {
        let mut link = Link::default();
        link.send(&long_message(), true, 0);
        let sent = packets(&link.take_output());
        assert_eq!((sent.len(), sent[0].kind), (1, 0x44 | MORE));
        assert_eq!(feed(&mut link, &control(ACK, 0), 0), Event::Nothing);
        let sent = packets(&link.take_output());
        assert_eq!((sent[0].kind, sent[0].seq), (0x44, 1));
        assert_eq!(feed(&mut link, &control(ACK, 1), 0), Event::Finished);
    }

    #[test]
    fn an_unanswered_packet_is_sent_four_times() {
        let mut link = Link::default();
        link.send(&long_message(), false, 0);
        let mut now = 0;
        for _ in 1..MAX_SENDS {
            now += 2 * REPLY_MS;
            assert_eq!(link.tick(now), Event::Nothing);
        }
        assert_eq!(packets(&link.take_output()).len(), 4);
        assert_eq!(link.tick(now + 2 * REPLY_MS), Event::TooNoisy);
    }

    #[test]
    fn a_nak_has_it_sent_again_at_once() {
        let mut link = Link::default();
        link.send(&long_message(), false, 0);
        feed(&mut link, &control(NAK, 0), 0);
        let sent = packets(&link.take_output());
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0], sent[1]);
    }

    #[test]
    fn a_stalled_packet_is_refused() {
        let mut link = Link::default();
        for byte in &control(6, 5).encode()[..4] {
            link.receive(*byte, 0);
        }
        link.tick(STALL_MS - 1);
        assert_eq!(link.take_output(), [0u8; 0]);
        link.tick(STALL_MS);
        assert_eq!(packets(&link.take_output()), [control(NAK, 5)]);
    }

    fn data_packet(kind: u8, seq: u8, payload: &[u8]) -> Packet {
        Packet {
            kind,
            seq,
            payload: payload.to_vec(),
        }
    }

    #[test]
    fn a_malformed_acknowledgement_changes_nothing() {
        let mut link = Link::default();
        link.send(&long_message(), false, 0);
        link.take_output();
        for bad in [
            data_packet(ACK, 0, b"x"),
            data_packet(NAK, 0, b"x"),
            data_packet(ACK | MORE, 0, b""),
            data_packet(NAK | MORE, 0, b""),
        ] {
            assert_eq!(feed(&mut link, &bad, 0), Event::Nothing);
            assert_eq!(link.take_output(), [0u8; 0]);
        }
        // The reply is still waiting for its first ACK.
        feed(&mut link, &control(ACK, 0), 0);
        assert_eq!(packets(&link.take_output())[0].seq, 1);
    }

    #[test]
    fn a_late_byte_does_not_finish_a_stalled_packet() {
        let mut link = Link::default();
        let bytes = data_packet(1, 0, b"hello").encode();
        for &byte in &bytes[..5] {
            link.receive(byte, 0);
        }
        for &byte in &bytes[5..] {
            assert_eq!(link.receive(byte, STALL_MS + 1), Event::Nothing);
        }
        assert_eq!(packets(&link.take_output()), [control(NAK, 0)]);
    }

    #[test]
    fn a_fragment_that_does_not_belong_is_refused_and_the_rest_kept() {
        let mut link = Link::default();
        feed(&mut link, &data_packet(6 | MORE, 0, b"ab"), 0);
        for bad in [data_packet(8, 1, b""), data_packet(6 | MORE, 1, b"")] {
            assert_eq!(feed(&mut link, &bad, 0), Event::Nothing);
        }
        assert_eq!(
            packets(&link.take_output()),
            [control(ACK, 0), control(NAK, 1), control(NAK, 1)]
        );
        let Event::Message(message) = feed(&mut link, &data_packet(6, 1, b"cd"), 0) else {
            panic!("no message");
        };
        assert_eq!(message.body, b"abcd");
    }

    #[test]
    fn a_message_too_long_is_refused_and_not_cut_short() {
        let mut link = Link::default();
        let full = [b'a'; MAX_PAYLOAD];
        let whole = u8::try_from(MAX_MESSAGE / MAX_PAYLOAD).unwrap();
        for seq in 0..whole {
            feed(&mut link, &data_packet(6 | MORE, seq, &full), 0);
        }
        link.take_output();
        assert_eq!(
            feed(&mut link, &data_packet(6, whole, b"x"), 0),
            Event::Nothing
        );
        assert_eq!(packets(&link.take_output()), [control(NAK, whole)]);
    }

    #[test]
    fn faults_damage_packets_and_drop_the_line() {
        let mut link = Link::new(Faults {
            corrupt_every: Some(1),
            drop_after: Some(1),
        });
        link.send(&long_message(), false, 0);
        assert_eq!(packets(&link.take_output()), []);
        assert_eq!(link.tick(0), Event::Dropped);
        link.reset();
        feed(&mut link, &control(6, 0), 0);
        assert_eq!(packets(&link.take_output()), [control(NAK, 0)]);
    }
}
