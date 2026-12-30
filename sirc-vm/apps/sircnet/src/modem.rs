//! A Hayes-style modem, as far as SIRCNET's cartridge needs one.

use log::info;

/// Silence needed on each side of `+++`, and the most allowed between its characters.
pub const GUARD_MS: u64 = 1000;
const LONGEST_COMMAND: usize = 40;

#[derive(Debug, Clone)]
pub struct Settings {
    /// The number that answers. Only its digits are compared.
    pub number: String,
    /// Time spent "dialling and training".
    pub dial_delay_ms: u64,
    /// What dialling says instead of getting through, such as `BUSY`.
    pub refusal: Option<&'static str>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            number: "555-7472".to_string(),
            dial_delay_ms: 4000,
            refusal: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Command,
    Dialling { until: u64, result: &'static str },
    Data,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Nothing,
    /// A byte for the far end of the call.
    Data(u8),
    Connected,
    HungUp,
}

#[derive(Debug)]
pub struct Modem {
    settings: Settings,
    state: State,
    in_call: bool,
    echo: bool,
    command: Vec<u8>,
    overlong: bool,
    last_data: u64,
    pluses: u8,
    output: Vec<u8>,
}

fn digits(number: &str) -> String {
    number.chars().filter(char::is_ascii_digit).collect()
}

impl Modem {
    #[must_use]
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            state: State::Command,
            in_call: false,
            echo: true,
            command: Vec::new(),
            overlong: false,
            last_data: 0,
            pluses: 0,
            output: Vec::new(),
        }
    }

    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }

    /// Puts bytes from the far end on the line. In command mode they are lost, as they are with a
    /// modem that has been escaped.
    pub fn send(&mut self, bytes: &[u8]) {
        if self.state == State::Data {
            self.output.extend_from_slice(bytes);
        }
    }

    fn say(&mut self, words: &str) {
        self.output.extend_from_slice(b"\r\n");
        self.output.extend_from_slice(words.as_bytes());
        self.output.extend_from_slice(b"\r\n");
    }

    /// The call has ended from the far end, or the line has dropped.
    pub fn drop_call(&mut self) {
        if self.in_call {
            info!("The call ended");
            self.in_call = false;
            self.state = State::Command;
            self.say("NO CARRIER");
        }
    }

    pub fn receive(&mut self, byte: u8, now: u64) -> Event {
        match self.state {
            State::Data => {
                self.watch_for_escape(byte, now);
                Event::Data(byte)
            }
            State::Dialling { .. } => {
                if byte != b'\n' {
                    self.state = State::Command;
                    self.say("NO CARRIER");
                }
                Event::Nothing
            }
            State::Command => self.command_byte(byte, now),
        }
    }

    pub fn tick(&mut self, now: u64) -> Event {
        match self.state {
            State::Dialling { until, result } if now >= until => {
                self.say(result);
                if result.starts_with("CONNECT") {
                    info!("Connected");
                    self.in_call = true;
                    self.enter_data(now);
                    Event::Connected
                } else {
                    self.state = State::Command;
                    Event::Nothing
                }
            }
            State::Data if self.pluses == 3 && now >= self.last_data + GUARD_MS => {
                self.pluses = 0;
                self.state = State::Command;
                self.say("OK");
                Event::Nothing
            }
            _ => Event::Nothing,
        }
    }

    fn enter_data(&mut self, now: u64) {
        self.state = State::Data;
        self.pluses = 0;
        self.last_data = now;
    }

    fn watch_for_escape(&mut self, byte: u8, now: u64) {
        let quiet = now >= self.last_data + GUARD_MS;
        self.pluses = match (byte, self.pluses) {
            (b'+', _) if quiet => 1,
            (b'+', count @ 1..=2) => count + 1,
            _ => 0,
        };
        self.last_data = now;
    }

    fn command_byte(&mut self, byte: u8, now: u64) -> Event {
        if byte == b'\n' {
            return Event::Nothing;
        }
        if self.echo {
            self.output.push(byte);
        }
        match byte {
            b'\r' => {
                let line = std::mem::take(&mut self.command);
                let overlong = std::mem::take(&mut self.overlong);
                return self.run(&line, overlong, now);
            }
            8 => {
                self.command.pop();
            }
            b' ' => {}
            _ => self.collect(byte.to_ascii_uppercase()),
        }
        Event::Nothing
    }

    /// Keeps a command from its `AT` on. What comes before, such as the tail of a packet sent after
    /// the call ended, is let go.
    fn collect(&mut self, byte: u8) {
        match self.command.len() {
            0 if byte != b'A' => {}
            1 if byte == b'A' => {}
            1 if byte != b'T' => self.command.clear(),
            LONGEST_COMMAND.. => self.overlong = true,
            _ => self.command.push(byte),
        }
    }

    fn run(&mut self, line: &[u8], overlong: bool, now: u64) -> Event {
        let Some(mut rest) = line.strip_prefix(b"AT") else {
            return Event::Nothing;
        };
        if overlong {
            self.say("ERROR");
            return Event::Nothing;
        }
        let mut event = Event::Nothing;
        while let Some((&command, after)) = rest.split_first() {
            let mut after = after;
            let argument = after.iter().take_while(|b| b.is_ascii_digit()).count();
            match (command, &after[..argument]) {
                (b'D', _) => return self.dial(after, now),
                (b'Z', b"" | b"0") => {
                    event = self.hang_up(event);
                    self.echo = true;
                }
                (b'H', b"" | b"0") => event = self.hang_up(event),
                (b'E', b"" | b"0") => self.echo = false,
                (b'E', b"1") => self.echo = true,
                (b'V', b"1") => {}
                (b'S', b"0")
                    if after.get(1) == Some(&b'=')
                        && after.get(2).is_some_and(u8::is_ascii_digit) =>
                {
                    let value = after[2..].iter().take_while(|b| b.is_ascii_digit()).count();
                    after = &after[2 + value..];
                    rest = after;
                    continue;
                }
                // ATA and ATO end a line, so that a mistyped one changes nothing.
                (b'A', b"") if after.is_empty() => {
                    self.say("NO CARRIER");
                    return event;
                }
                (b'O', b"" | b"0") if after[argument..].is_empty() => {
                    if self.in_call {
                        self.say("CONNECT 2400");
                        self.enter_data(now);
                    } else {
                        self.say("NO CARRIER");
                    }
                    return event;
                }
                _ => {
                    self.say("ERROR");
                    return event;
                }
            }
            rest = &after[argument..];
        }
        self.say("OK");
        event
    }

    fn hang_up(&mut self, event: Event) -> Event {
        if self.in_call {
            info!("Hung up");
            self.in_call = false;
            Event::HungUp
        } else {
            event
        }
    }

    fn dial(&mut self, rest: &[u8], now: u64) -> Event {
        let rest = rest
            .strip_prefix(b"T")
            .or_else(|| rest.strip_prefix(b"P"))
            .unwrap_or(rest);
        if self.in_call {
            self.say("ERROR");
            return Event::Nothing;
        }
        let dialled = digits(&String::from_utf8_lossy(rest));
        let result = self.settings.refusal.unwrap_or_else(|| {
            if dialled == digits(&self.settings.number) {
                "CONNECT 2400"
            } else {
                "NO ANSWER"
            }
        });
        info!("Dialling {dialled}");
        self.state = State::Dialling {
            until: now + self.settings.dial_delay_ms,
            result,
        };
        Event::Nothing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modem() -> Modem {
        Modem::new(Settings {
            dial_delay_ms: 100,
            ..Settings::default()
        })
    }

    /// Types `text` and returns what came back.
    fn type_in(modem: &mut Modem, text: &str, now: u64) -> String {
        for byte in text.bytes() {
            modem.receive(byte, now);
        }
        String::from_utf8(modem.take_output()).unwrap()
    }

    fn connected() -> Modem {
        let mut modem = modem();
        type_in(&mut modem, "ATE0\r", 0);
        type_in(&mut modem, "ATDT555-7472\r", 0);
        assert_eq!(modem.tick(99), Event::Nothing);
        assert_eq!(modem.tick(100), Event::Connected);
        assert_eq!(modem.take_output(), b"\r\nCONNECT 2400\r\n");
        modem
    }

    #[test]
    fn commands_are_echoed_until_told_not_to() {
        let mut modem = modem();
        assert_eq!(type_in(&mut modem, "at\r\n", 0), "at\r\r\nOK\r\n");
        assert_eq!(
            type_in(&mut modem, "ATE0V1S0=2\r", 0),
            "ATE0V1S0=2\r\r\nOK\r\n"
        );
        assert_eq!(type_in(&mut modem, "AT\r", 0), "\r\nOK\r\n");
        assert_eq!(type_in(&mut modem, "hello\r", 0), "");
        assert_eq!(type_in(&mut modem, "ATV0\r", 0), "\r\nERROR\r\n");
        assert_eq!(type_in(&mut modem, "ATA\r", 0), "\r\nNO CARRIER\r\n");
        assert_eq!(type_in(&mut modem, "ATO\r", 0), "\r\nNO CARRIER\r\n");
        let long = format!("AT{}\r", "E0".repeat(30));
        assert_eq!(type_in(&mut modem, &long, 0), "\r\nERROR\r\n");
    }

    #[test]
    fn what_comes_before_at_is_ignored() {
        let mut modem = modem();
        type_in(&mut modem, "ATE0\r", 0);
        // An acknowledgement that left the console just after the call ended.
        for byte in [0x16, 0x01, 0x70, 0x02, 0x00, b'A', 0x39] {
            modem.receive(byte, 0);
        }
        assert_eq!(type_in(&mut modem, "AAT\r", 0), "\r\nOK\r\n");
    }

    #[test]
    fn a_line_feed_does_not_stop_dialling_and_pulse_dialling_needs_no_call() {
        let mut modem = modem();
        type_in(&mut modem, "ATE0\rATDT555-7472\r\n", 0);
        assert_eq!(modem.tick(100), Event::Connected);
        modem.take_output();
        type_in(&mut modem, "+++", 1200);
        modem.tick(2200);
        modem.take_output();
        assert_eq!(type_in(&mut modem, "ATDP1\r", 2300), "\r\nERROR\r\n");
    }

    #[test]
    fn malformed_commands_are_errors_and_change_nothing() {
        let mut modem = connected();
        type_in(&mut modem, "+++", 1200);
        modem.tick(2200);
        modem.take_output();
        for bad in ["ATS0=", "ATS0=V1", "ATAX", "ATOX", "ATO0E1", "ATAE0"] {
            let line = format!("{bad}\r");
            assert_eq!(type_in(&mut modem, &line, 2300), "\r\nERROR\r\n", "{bad}");
        }
        assert_eq!(
            type_in(&mut modem, "ATE0O0\r", 2400),
            "\r\nCONNECT 2400\r\n"
        );
    }

    #[test]
    fn a_wrong_number_is_not_answered() {
        let mut modem = modem();
        type_in(&mut modem, "ATE0\rATDP123\r", 0);
        modem.tick(100);
        assert_eq!(modem.take_output(), b"\r\nNO ANSWER\r\n");
    }

    #[test]
    fn a_key_while_dialling_stops_the_call() {
        let mut modem = modem();
        type_in(&mut modem, "ATE0\rATDT5557472\r", 0);
        assert_eq!(type_in(&mut modem, "x", 1), "\r\nNO CARRIER\r\n");
        assert_eq!(modem.tick(100), Event::Nothing);
    }

    #[test]
    fn three_pluses_between_silences_escape_and_ato_returns() {
        let mut modem = connected();
        assert_eq!(modem.receive(b'+', 1200), Event::Data(b'+'));
        type_in(&mut modem, "++", 1300);
        modem.tick(2299);
        assert_eq!(modem.take_output(), [0u8; 0]);
        modem.tick(2300);
        assert_eq!(modem.take_output(), b"\r\nOK\r\n");
        assert_eq!(type_in(&mut modem, "ATDT1\r", 2400), "\r\nERROR\r\n");
        assert_eq!(type_in(&mut modem, "ATO\r", 2500), "\r\nCONNECT 2400\r\n");
        assert_eq!(modem.receive(b'x', 2600), Event::Data(b'x'));
    }

    #[test]
    fn pluses_without_silence_are_only_data() {
        let mut modem = connected();
        type_in(&mut modem, "a+++", 1200);
        modem.tick(5000);
        assert_eq!(modem.take_output(), [0u8; 0]);
    }

    #[test]
    fn hanging_up_and_being_dropped_end_the_call() {
        let mut modem = connected();
        type_in(&mut modem, "+++", 1200);
        modem.tick(2200);
        modem.take_output();
        for byte in *b"ATH" {
            modem.receive(byte, 2300);
        }
        assert_eq!(modem.receive(b'\r', 2300), Event::HungUp);

        let mut modem = connected();
        modem.drop_call();
        assert_eq!(modem.take_output(), b"\r\nNO CARRIER\r\n");
    }
}
