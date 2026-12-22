//! SIRCAS on the SIRC bus (SIRCAS manual, Memory Map and Bus Access).
//!
//! The device is one segment of 65,536 words. Offsets `0x0000` to `0x7FFF` are registers, which the
//! device answers in the cycle it is selected. Offsets `0x8000` to `0xFFFF` are a window onto its own
//! 32,768-word memory, which the CPU may use only in the slots the device keeps for it, so a window
//! access takes two to five cycles whatever the voices are doing.
//!
//! What the chip does with its registers and its memory is the behavioural model in `sirc_umf`,
//! which counts `CLKI` cycles. This crate puts the model on the bus, and does it lazily
//! (`sirc-vm/design/lazy-synchronisation.md`): the bus polls the device only when it is addressed,
//! or when it could raise `IRQ3`, and the model is run forward over the cycles in between when it
//! is next needed, so the result is the same as clocking it on every cycle.

use std::any::Any;

use peripheral_bus::device::{BusAssertions, BusOperation, Cycle, Device, InterruptLine};
use peripheral_bus::memory_mapped_device::{MemoryMapped, MemoryMappedDevice};
pub use sirc_umf::{CpuReq, Policy, Sircas, RAM_WINDOW, RAM_WORDS};

/// The words of the segment the device answers to: all of the 16 bits of the offset.
pub const SEGMENT_WORDS: u32 = 0x1_0000;

/// SIRCAS on the bus.
pub struct AudioDevice {
    pub core: Sircas,
    /// The cycle the model has been run up to: it has done everything before it.
    ///
    /// This is the bus's count of cycles, not the model's own clock, which starts again at zero when
    /// the chip is reset.
    synced_to: u64,
    /// A window access has been taken and its slot has not come round yet.
    window_busy: bool,
}

#[must_use]
pub fn new_audio_device(policy: Policy) -> AudioDevice {
    AudioDevice {
        core: Sircas::new(policy),
        synced_to: 0,
        window_busy: false,
    }
}

impl AudioDevice {
    /// Runs the model up to the start of cycle `now`.
    fn run_to(&mut self, now: u64) {
        while self.synced_to < now {
            self.core.clock();
            self.synced_to += 1;
        }
    }

    fn assertions_while_holding_irq(&self, mut out: BusAssertions) -> BusAssertions {
        if self.core.irq3() {
            out.interrupt_assertion |= u8::from(InterruptLine::Irq3);
        }
        out
    }
}

impl Device for AudioDevice {
    fn poll(&mut self, bus: BusAssertions, selected: bool) -> BusAssertions {
        // RSTO resets the chip: its registers, and any access under way is dropped unanswered. The
        // memory keeps what it holds (the manual says it is undefined, and the reset does not clear
        // it).
        if bus.reset_devices_on_bus {
            self.core.reset_registers();
            self.window_busy = false;
            self.synced_to += 1;
            return BusAssertions::default();
        }

        let mut out = BusAssertions::default();
        let mut register_answered = false;
        if selected && bus.bus_access_strobe && !self.window_busy {
            let offset = (bus.address & 0xFFFF) as u16;
            if offset < RAM_WINDOW {
                // A register, or a reserved offset: answered at once, without waiting for the memory.
                match bus.op {
                    BusOperation::Read => out.data = self.core.reg_read_now(offset),
                    BusOperation::Write => self.core.reg_write(offset, bus.data),
                }
                register_answered = true;
            } else {
                self.window_busy = self.core.cpu_request(CpuReq {
                    write: matches!(bus.op, BusOperation::Write),
                    word: offset - RAM_WINDOW,
                    data: bus.data,
                });
            }
        }

        self.core.clock();
        self.synced_to += 1;

        if register_answered {
            out.bus_acknowledge = true;
            out.device_was_activated = true;
        } else if self.window_busy {
            out.device_was_activated = true;
            if let Some(data) = self.core.cpu_take_result() {
                self.window_busy = false;
                out.bus_acknowledge = true;
                out.data = data;
            }
        }
        self.assertions_while_holding_irq(out)
    }

    fn reset(&mut self) {
        self.core.reset_registers();
        self.window_busy = false;
    }

    fn lazy_polling(&self) -> bool {
        true
    }

    fn catch_up_to(&mut self, now: Cycle) {
        self.run_to(now.0);
    }

    /// While a window access waits for its slot the device is clocked every cycle, so that it
    /// answers in the right one. Otherwise it needs the clock only while a sequence could raise
    /// `IRQ3`, and then every cycle too: when in the cycle a sequence ends depends on the memory
    /// slots, which the model does not predict. An idle chip waits to be addressed.
    fn next_event_cycle(&self, now: Cycle) -> Option<Cycle> {
        (self.window_busy || self.core.may_change_irq3()).then(|| now + 1)
    }

    /// `IRQ3` is open drain and stays asserted until the program clears its cause.
    fn held_outputs(&self) -> BusAssertions {
        self.assertions_while_holding_irq(BusAssertions::default())
    }

    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

impl MemoryMapped for AudioDevice {
    /// Debugger backdoor: no timing, no side effects.
    fn read_address(&self, address: u32) -> u16 {
        let offset = (address & 0xFFFF) as u16;
        if offset < RAM_WINDOW {
            self.core.reg_read(offset)
        } else {
            self.core.ram_word(usize::from(offset - RAM_WINDOW))
        }
    }
    fn write_address(&mut self, address: u32, value: u16) {
        let offset = (address & 0xFFFF) as u16;
        if offset < RAM_WINDOW {
            self.core.reg_write(offset, value);
        } else {
            self.core
                .set_ram_word(usize::from(offset - RAM_WINDOW), value);
        }
    }
}

impl MemoryMappedDevice for AudioDevice {
    /// Only the memory takes a bulk load, not the registers the rest of the segment holds.
    fn raw_capacity_words(&self) -> Option<u32> {
        Some(RAM_WORDS as u32)
    }
    /// Raw reads and writes address the audio memory from word zero, not the registers.
    fn read_raw_bytes(&self, limit: u32) -> Vec<u8> {
        self.core
            .ram_image()
            .iter()
            .take(limit as usize)
            .flat_map(|word| word.to_be_bytes())
            .collect()
    }
    fn write_raw_bytes(&mut self, binary_data: &[u8]) {
        for (index, pair) in binary_data.chunks(2).enumerate().take(RAM_WORDS) {
            let low = pair.get(1).copied().unwrap_or(0);
            self.core
                .set_ram_word(index, u16::from_be_bytes([pair[0], low]));
        }
    }
}
