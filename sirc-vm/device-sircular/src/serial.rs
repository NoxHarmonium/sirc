//! A serial channel's registers and buffers (SIRCULAR manual, Serial Channel Registers and Serial
//! Channels).

use std::collections::VecDeque;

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

/// One serial channel.
#[derive(Debug, Default)]
pub struct Channel {
    control: u8,
    imask: u8,
    received: VecDeque<u8>,
    to_send: VecDeque<u8>,
    /// `OVERRUN` and `FRAMING`, which stay set until the status register is read.
    errors: u8,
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

    pub const fn write_control(&mut self, value: u8) {
        self.control = value & CTRL_BITS;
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
    pub fn receive(&mut self, byte: u8, stop_bit_high: bool) {
        if self.control & RXEN == 0 {
            return;
        }
        if self.received.len() == RX_DEPTH {
            self.errors |= OVERRUN;
            return;
        }
        if !stop_bit_high {
            self.errors |= FRAMING;
        }
        self.received.push_back(byte);
    }

    /// The character the transmitter sends next, which stays in the buffer until it has been sent.
    /// There is none while the transmitter is disabled.
    #[must_use]
    pub fn next_to_send(&self) -> Option<u8> {
        (self.control & TXEN != 0)
            .then(|| self.to_send.front().copied())
            .flatten()
    }

    /// The character at the front of the transmit buffer has been sent.
    pub fn sent(&mut self) {
        self.to_send.pop_front();
    }
}

#[cfg(test)]
mod tests {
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
            channel.receive(byte, true);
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
        channel.receive(0x41, false);
        assert_eq!(channel.read_status(), RXRDY | TXRDY | FRAMING);
        assert_eq!(channel.status(), RXRDY | TXRDY);
        assert_eq!(channel.read_data(), 0x41);
    }

    #[test]
    fn a_disabled_receiver_hears_nothing() {
        let mut channel = channel(TXEN);
        channel.receive(1, false);
        assert_eq!(channel.status(), TXRDY);
    }

    #[test]
    fn the_transmit_buffer_holds_two_and_a_third_write_is_lost() {
        let mut channel = channel(TXEN);
        channel.write_data(1);
        assert_eq!(channel.status(), TXRDY);
        channel.write_data(2);
        assert_eq!(channel.status(), 0);
        channel.write_data(3);
        let mut sent = Vec::new();
        while let Some(byte) = channel.next_to_send() {
            sent.push(byte);
            channel.sent();
        }
        assert_eq!(sent, [1, 2]);
        assert_eq!(channel.status(), TXRDY);
    }

    #[test]
    fn characters_wait_while_the_transmitter_is_disabled() {
        let mut channel = channel(0);
        channel.write_data(7);
        assert_eq!(channel.next_to_send(), None);
        channel.write_control(TXEN);
        assert_eq!(channel.next_to_send(), Some(7));
    }

    #[test]
    fn a_condition_is_pending_only_while_the_mask_enables_it() {
        let mut channel = channel(RXEN);
        assert!(!channel.pending());
        channel.write_imask(RXRDY);
        assert!(!channel.pending());
        channel.receive(1, true);
        assert!(channel.pending());
        channel.read_data();
        assert!(!channel.pending());
        channel.write_imask(TXRDY);
        assert!(channel.pending());
    }
}
