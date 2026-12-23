//! A serial channel's registers and buffers (SIRCULAR manual, Serial Channel Registers and Serial
//! Channels).
//!
//! Characters move whole, not bit by bit: one takes ten bit times (a start bit, eight data bits and
//! a stop bit) to cross the line, and arrives or leaves at the end of them. What is at the other end
//! of the line is an [`Endpoint`].

use std::collections::VecDeque;
use std::fmt::Debug;

/// `A_STATUS` and `B_STATUS`: the receive buffer holds at least one character.
pub const RXRDY: u8 = 0x01;
/// The transmit buffer has room for at least one character.
pub const TXRDY: u8 = 0x02;
/// A character arrived when the receive buffer was full and was lost.
pub const OVERRUN: u8 = 0x04;
/// A character was received with a stop bit of zero.
pub const FRAMING: u8 = 0x08;

/// `A_CTRL` and `B_CTRL`: the receiver is enabled.
pub const RXEN: u8 = 0x01;
/// The transmitter is enabled.
pub const TXEN: u8 = 0x02;
/// The request-to-send pin is asserted (low).
pub const RTS: u8 = 0x04;
/// Where the baud rate code starts, in bits 4 to 7.
pub const BAUD_SHIFT: u8 = 4;
/// The bits of the control register that are defined.
const CTRL_BITS: u8 = 0xF7;

/// The bits a channel's interrupt mask has: `RXINT` and `TXINT`. They line up with the status bits
/// `RXRDY` and `TXRDY` that they enable.
pub const IMASK_BITS: u8 = 0x03;

/// The characters the receive buffer holds.
pub const RX_DEPTH: usize = 4;
/// The characters the transmit buffer holds: one being sent and one waiting.
pub const TX_DEPTH: usize = 2;

/// The baud rate of each code, from 0 (Table 7.1). Codes 10 to 15 are reserved: a channel set to
/// one neither sends nor receives.
pub const BAUD_RATES: [u32; 10] = [
    300, 600, 1_200, 2_400, 4_800, 9_600, 19_200, 38_400, 57_600, 115_200,
];
/// The bit times of a character.
const BITS_PER_CHARACTER: u64 = 10;

/// A character on the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Character {
    pub byte: u8,
    /// False for a character that the receiver takes with `FRAMING` set.
    pub stop_bit_high: bool,
}

impl Character {
    /// A well formed character.
    #[must_use]
    pub const fn new(byte: u8) -> Self {
        Self {
            byte,
            stop_bit_high: true,
        }
    }
}

/// The other end of a channel's line.
pub trait Endpoint: Debug {
    /// The next character the other end sends. It is asked for when the receiver is enabled, the
    /// channel asserts its request to send and the line is free, and again a character time later
    /// if there was none.
    fn next_character(&mut self) -> Option<Character>;

    /// The console has finished sending a character. What is returned is on the receive line at
    /// the same moment, as with a wire from the transmit pin to the receive pin.
    fn sent(&mut self, byte: u8) -> Option<Character>;
}

/// One serial channel.
#[derive(Debug, Default)]
pub struct Channel {
    control: u8,
    imask: u8,
    received: VecDeque<u8>,
    to_send: VecDeque<u8>,
    /// `OVERRUN` and `FRAMING`, which stay set until the status register is read.
    errors: u8,
    endpoint: Option<Box<dyn Endpoint>>,
    /// The cycle on which the character being sent will have left.
    sending: Option<u64>,
    /// The character on the receive line, and the cycle on which it will have arrived.
    arriving: Option<(u64, Character)>,
    /// The cycle on which to ask the endpoint again, after it had nothing.
    ask_at: Option<u64>,
    /// What is left over from rounding the send and receive character times down to whole cycles,
    /// carried so that characters back to back keep the exact rate.
    send_remainder: u64,
    receive_remainder: u64,
}

/// The cycles of a character at `baud`, taking and leaving a remainder.
fn character_cycles(clki_hz: u32, baud: u32, remainder: &mut u64) -> u64 {
    let total = BITS_PER_CHARACTER * u64::from(clki_hz) + *remainder;
    *remainder = total % u64::from(baud);
    total / u64::from(baud)
}

impl Channel {
    /// The status register as it is now. Reading it for the program is [`Self::read_status`].
    #[must_use]
    pub fn status(&self) -> u8 {
        let mut status = self.errors;
        if !self.received.is_empty() {
            status |= RXRDY;
        }
        if self.to_send.len() < TX_DEPTH {
            status |= TXRDY;
        }
        status
    }

    /// A read of the status register, which clears `OVERRUN` and `FRAMING`.
    pub fn read_status(&mut self) -> u8 {
        let status = self.status();
        self.errors = 0;
        status
    }

    /// The oldest received character, or zero, without removing it.
    #[must_use]
    pub fn data(&self) -> u8 {
        self.received.front().copied().unwrap_or(0)
    }

    /// A read of the data register, which removes the character it returns.
    pub fn read_data(&mut self) -> u8 {
        self.received.pop_front().unwrap_or(0)
    }

    /// A write of the data register. A write to a full buffer is lost.
    pub fn write_data(&mut self, byte: u8) {
        if self.to_send.len() < TX_DEPTH {
            self.to_send.push_back(byte);
        }
    }

    #[must_use]
    pub const fn control(&self) -> u8 {
        self.control
    }

    pub fn write_control(&mut self, value: u8) {
        let value = value & CTRL_BITS;
        if value >> BAUD_SHIFT != self.control >> BAUD_SHIFT {
            self.send_remainder = 0;
            self.receive_remainder = 0;
            // The time to ask the other end again was worked out at the old rate.
            self.ask_at = None;
        }
        self.control = value;
    }

    /// Plugs `endpoint` onto the line, in place of what was there.
    pub fn connect(&mut self, endpoint: Box<dyn Endpoint>) {
        self.endpoint = Some(endpoint);
        self.ask_at = None;
    }

    fn baud(&self) -> Option<u32> {
        BAUD_RATES
            .get(usize::from(self.control >> BAUD_SHIFT))
            .copied()
    }

    /// Does what is due on the cycle `now`. `on_line` is whether the channel has its pins, which
    /// channel B does not while port 2 is a controller port: what it sends then goes nowhere and it
    /// hears nothing.
    ///
    /// Doing it twice on the same cycle changes nothing more, unless a register was written in
    /// between.
    pub fn step(&mut self, now: u64, clki_hz: u32, on_line: bool) {
        self.step_transmitter(now, clki_hz, on_line);
        self.step_receiver(now, clki_hz, on_line);
    }

    fn step_transmitter(&mut self, now: u64, clki_hz: u32, on_line: bool) {
        if self.sending.is_some_and(|done| done <= now) {
            self.sending = None;
            if let Some(byte) = self.to_send.pop_front() {
                let echo = self
                    .endpoint
                    .as_mut()
                    .filter(|_| on_line)
                    .and_then(|endpoint| endpoint.sent(byte));
                if let Some(character) = echo {
                    self.receive(character);
                }
            }
        }
        // A character that has started is finished, whatever happens to TXEN meanwhile.
        if self.sending.is_none() && self.control & TXEN != 0 && !self.to_send.is_empty() {
            if let Some(baud) = self.baud() {
                self.sending =
                    Some(now + character_cycles(clki_hz, baud, &mut self.send_remainder));
            }
        }
    }

    fn step_receiver(&mut self, now: u64, clki_hz: u32, on_line: bool) {
        let baud = self
            .baud()
            .filter(|_| on_line && self.control & RXEN != 0 && self.endpoint.is_some());
        let Some(baud) = baud else {
            self.arriving = None;
            self.ask_at = None;
            return;
        };
        if let Some((done, character)) = self.arriving {
            if done > now {
                return;
            }
            self.arriving = None;
            self.receive(character);
        }
        // Without a request to send the other end is not asked. A character already on the line
        // still arrives, above.
        if self.control & RTS == 0 {
            self.ask_at = None;
            return;
        }
        if self.ask_at.is_some_and(|at| at > now) {
            return;
        }
        let next = self
            .endpoint
            .as_mut()
            .and_then(|endpoint| endpoint.next_character());
        let done = now + character_cycles(clki_hz, baud, &mut self.receive_remainder);
        self.arriving = next.map(|character| (done, character));
        self.ask_at = next.is_none().then_some(done);
    }

    /// The next cycle on which [`Self::step`] has something to do, if the registers are not written.
    #[must_use]
    pub fn next_event(&self) -> Option<u64> {
        [
            self.sending,
            self.arriving.map(|(done, _)| done),
            self.ask_at,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Reset disables the channel and empties it. What is on the line stays plugged in.
    pub fn reset(&mut self) {
        *self = Self {
            endpoint: self.endpoint.take(),
            ..Self::default()
        };
    }

    #[must_use]
    pub const fn imask(&self) -> u8 {
        self.imask
    }

    pub const fn write_imask(&mut self, value: u8) {
        self.imask = value & IMASK_BITS;
    }

    /// Whether a condition that the mask enables holds.
    #[must_use]
    pub fn pending(&self) -> bool {
        self.status() & self.imask != 0
    }

    /// A character has arrived on the receive line, with its stop bit high or not. With the
    /// receiver disabled it is not heard.
    pub fn receive(&mut self, character: Character) {
        if self.control & RXEN == 0 {
            return;
        }
        if self.received.len() == RX_DEPTH {
            self.errors |= OVERRUN;
            return;
        }
        if !character.stop_bit_high {
            self.errors |= FRAMING;
        }
        self.received.push_back(character.byte);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    fn channel(control: u8) -> Channel {
        let mut channel = Channel::default();
        channel.write_control(control);
        channel
    }

    #[test]
    fn a_new_channel_is_ready_to_send_and_has_received_nothing() {
        let mut channel = Channel::default();
        assert_eq!(channel.status(), TXRDY);
        assert_eq!(channel.read_data(), 0);
    }

    #[test]
    fn the_receive_buffer_holds_four_and_the_fifth_is_lost() {
        let mut channel = channel(RXEN);
        for byte in 1..=5 {
            channel.receive(Character::new(byte));
        }
        assert_eq!(channel.read_status(), RXRDY | TXRDY | OVERRUN);
        assert_eq!(channel.status(), RXRDY | TXRDY, "the read cleared OVERRUN");
        let read: Vec<u8> = (0..5).map(|_| channel.read_data()).collect();
        assert_eq!(read, [1, 2, 3, 4, 0]);
        assert_eq!(channel.status(), TXRDY);
    }

    #[test]
    fn a_character_with_a_low_stop_bit_is_received_with_framing_set() {
        let mut channel = channel(RXEN);
        channel.receive(Character {
            byte: 0x41,
            stop_bit_high: false,
        });
        assert_eq!(channel.read_status(), RXRDY | TXRDY | FRAMING);
        assert_eq!(channel.status(), RXRDY | TXRDY);
        assert_eq!(channel.read_data(), 0x41);
    }

    #[test]
    fn a_disabled_receiver_hears_nothing() {
        let mut channel = channel(TXEN);
        channel.receive(Character::new(1));
        assert_eq!(channel.status(), TXRDY);
    }

    /// An endpoint that records what it is sent and has a queue to send from.
    #[derive(Debug, Default, Clone)]
    struct Wire(Rc<RefCell<(VecDeque<u8>, Vec<u8>)>>);

    impl Endpoint for Wire {
        fn next_character(&mut self) -> Option<Character> {
            self.0.borrow_mut().0.pop_front().map(Character::new)
        }
        fn sent(&mut self, byte: u8) -> Option<Character> {
            self.0.borrow_mut().1.push(byte);
            None
        }
    }

    const CLKI: u32 = 10_738_635;
    const BAUD_38400: u8 = 7 << BAUD_SHIFT;
    /// Ten bits at 38,400 baud in `CLKI` cycles, rounded down.
    const CHARACTER: u64 = 2796;

    fn wired(control: u8) -> (Channel, Wire) {
        let wire = Wire::default();
        let mut channel = channel(control | BAUD_38400);
        channel.connect(Box::new(wire.clone()));
        (channel, wire)
    }

    /// Steps only on the cycles the channel asks for, up to `end`.
    fn run(channel: &mut Channel, from: u64, end: u64) {
        channel.step(from, CLKI, true);
        while let Some(at) = channel.next_event().filter(|at| *at <= end) {
            channel.step(at, CLKI, true);
        }
    }

    #[test]
    fn the_transmit_buffer_holds_two_and_a_third_write_is_lost() {
        let (mut channel, wire) = wired(TXEN);
        channel.write_data(1);
        assert_eq!(channel.status(), TXRDY);
        channel.write_data(2);
        assert_eq!(channel.status(), 0);
        channel.write_data(3);
        run(&mut channel, 0, 10 * CHARACTER);
        assert_eq!(wire.0.borrow().1, [1, 2]);
        assert_eq!(channel.status(), TXRDY);
    }

    #[test]
    fn a_character_takes_ten_bit_times_to_send() {
        let (mut channel, wire) = wired(TXEN);
        channel.write_data(9);
        run(&mut channel, 100, 100 + CHARACTER - 1);
        assert_eq!(wire.0.borrow().1, [] as [u8; 0]);
        run(&mut channel, 100 + CHARACTER - 1, 100 + CHARACTER);
        assert_eq!(wire.0.borrow().1, [9]);
        assert_eq!(channel.next_event(), None);
    }

    #[test]
    fn characters_back_to_back_keep_the_exact_rate() {
        let (mut channel, wire) = wired(TXEN);
        // 384 characters at 38,400 baud are 100 ms.
        let mut now = 0;
        for byte in 0..384_u32 {
            channel.write_data(byte.to_le_bytes()[0]);
            channel.step(now, CLKI, true);
            now = channel.next_event().unwrap();
            channel.step(now, CLKI, true);
        }
        assert_eq!(wire.0.borrow().1.len(), 384);
        assert_eq!(now, u64::from(CLKI) / 10);
    }

    #[test]
    fn characters_wait_while_the_transmitter_is_disabled() {
        let (mut channel, wire) = wired(0);
        channel.write_data(7);
        run(&mut channel, 0, 10 * CHARACTER);
        assert_eq!(wire.0.borrow().1, [] as [u8; 0]);
        channel.write_control(TXEN | BAUD_38400);
        run(&mut channel, 10 * CHARACTER, 12 * CHARACTER);
        assert_eq!(wire.0.borrow().1, [7]);
    }

    #[test]
    fn characters_arrive_one_character_time_apart() {
        let (mut channel, wire) = wired(RXEN | RTS);
        wire.0.borrow_mut().0.extend([4, 5]);
        run(&mut channel, 0, CHARACTER - 1);
        assert_eq!(channel.status(), TXRDY);
        run(&mut channel, CHARACTER - 1, CHARACTER);
        assert_eq!(channel.read_data(), 4);
        assert_eq!(channel.read_data(), 0);
        run(&mut channel, CHARACTER, 2 * CHARACTER + 1);
        assert_eq!(channel.read_data(), 5);
    }

    #[test]
    fn a_character_that_turns_up_later_is_still_heard() {
        let (mut channel, wire) = wired(RXEN | RTS);
        run(&mut channel, 0, 5 * CHARACTER);
        wire.0.borrow_mut().0.push_back(8);
        run(&mut channel, 5 * CHARACTER, 8 * CHARACTER);
        assert_eq!(channel.read_data(), 8);
    }

    #[test]
    fn a_disabled_receiver_takes_nothing_from_the_other_end() {
        let (mut channel, wire) = wired(TXEN);
        wire.0.borrow_mut().0.push_back(8);
        run(&mut channel, 0, 5 * CHARACTER);
        assert_eq!(wire.0.borrow().0.len(), 1);
    }

    #[test]
    fn a_reserved_baud_code_moves_nothing() {
        let (mut channel, wire) = wired(0);
        channel.write_control(RXEN | RTS | TXEN | (10 << BAUD_SHIFT));
        wire.0.borrow_mut().0.push_back(8);
        channel.write_data(1);
        run(&mut channel, 0, 1_000_000);
        assert_eq!(channel.next_event(), None);
        assert_eq!(wire.0.borrow().1, [] as [u8; 0]);
    }

    #[test]
    fn a_channel_off_its_pins_sends_into_nothing() {
        let (mut channel, wire) = wired(RXEN | RTS | TXEN);
        wire.0.borrow_mut().0.push_back(8);
        channel.write_data(1);
        channel.step(0, CLKI, false);
        channel.step(CHARACTER, CLKI, false);
        assert_eq!(channel.status(), TXRDY);
        assert_eq!(wire.0.borrow().1, [] as [u8; 0]);
        assert_eq!(wire.0.borrow().0.len(), 1);
    }

    #[test]
    fn a_condition_is_pending_only_while_the_mask_enables_it() {
        let mut channel = channel(RXEN);
        assert!(!channel.pending());
        channel.write_imask(RXRDY);
        assert!(!channel.pending());
        channel.receive(Character::new(1));
        assert!(channel.pending());
        channel.read_data();
        assert!(!channel.pending());
        channel.write_imask(TXRDY);
        assert!(channel.pending());
    }

    #[test]
    fn the_other_end_is_not_asked_without_a_request_to_send() {
        let (mut channel, wire) = wired(RXEN);
        wire.0.borrow_mut().0.push_back(8);
        run(&mut channel, 0, 5 * CHARACTER);
        assert_eq!(wire.0.borrow().0.len(), 1);
        assert_eq!(channel.next_event(), None);
        channel.write_control(RXEN | RTS | BAUD_38400);
        run(&mut channel, 5 * CHARACTER, 6 * CHARACTER);
        assert_eq!(channel.read_data(), 8);
    }

    #[test]
    fn a_new_baud_rate_replaces_the_time_to_ask_again() {
        let (mut channel, _wire) = wired(0);
        channel.write_control(RXEN | RTS);
        channel.step(0, CLKI, true);
        channel.write_control(RXEN | RTS | BAUD_38400);
        channel.step(100, CLKI, true);
        assert_eq!(channel.next_event(), Some(100 + CHARACTER));
    }
}
