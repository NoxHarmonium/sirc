//! One telephone line: the modem, the packets of a call and the service that answers them.

use log::{debug, warn};

use crate::link::{self, Faults, Link, Message};
use crate::modem::{self, Modem, Settings};

/// What answers the requests of a call.
pub trait Service {
    /// A new call has been answered.
    fn new_call(&mut self);

    /// Returns the reply, and whether the call ends once it has been sent.
    fn answer(&mut self, request: &Message) -> (Message, bool);
}

#[derive(Debug)]
pub struct Line {
    modem: Modem,
    link: Link,
}

impl Line {
    #[must_use]
    pub fn new(settings: Settings, faults: Faults) -> Self {
        Self {
            modem: Modem::new(settings),
            link: Link::new(faults),
        }
    }

    /// Takes what the console has sent, at `now` milliseconds, and does what is due by then. Call it
    /// often even with nothing received. Returns what to send to the console.
    pub fn run(&mut self, received: &[u8], now: u64, service: &mut dyn Service) -> Vec<u8> {
        for &byte in received {
            match self.modem.receive(byte, now) {
                modem::Event::Data(byte) => {
                    let event = self.link.receive(byte, now);
                    self.act(&event, now, service);
                }
                event => self.modem_event(&event, service),
            }
        }
        let event = self.modem.tick(now);
        self.modem_event(&event, service);
        let event = self.link.tick(now);
        self.act(&event, now, service);
        self.modem.take_output()
    }

    fn modem_event(&mut self, event: &modem::Event, service: &mut dyn Service) {
        match event {
            modem::Event::Connected => {
                self.link.reset();
                service.new_call();
            }
            modem::Event::HungUp => self.link.reset(),
            modem::Event::Data(_) | modem::Event::Nothing => {}
        }
    }

    fn act(&mut self, event: &link::Event, now: u64, service: &mut dyn Service) {
        if let link::Event::Message(request) = event {
            debug!("Request {:#04x}", request.kind);
            let (reply, last) = service.answer(request);
            self.link.send(&reply, last, now);
        }
        // What the link had to say goes out before the call ends.
        let output = self.link.take_output();
        self.modem.send(&output);
        match event {
            link::Event::Nothing | link::Event::Message(_) => return,
            link::Event::TooNoisy => warn!("The line is too noisy"),
            link::Event::Finished | link::Event::Dropped => {}
        }
        self.modem.drop_call();
        self.link.reset();
    }
}
