use std::any::Any;
use std::ops::{Add, BitOr, Sub};

// TODO: Make sure at some point to not have duplicate exception level definitions
// category=Refactoring
// The CPU is technically the source of truth because it exposes the pins that the bus connects to
// and does the actual exception handling. However the bus does not depend on the CPU so it can't
// use constants from there. Will have to figure something out.
pub const LEVEL_ONE_INTERRUPT: u8 = 0x1;
pub const LEVEL_TWO_INTERRUPT: u8 = 0x2;
pub const LEVEL_THREE_INTERRUPT: u8 = 0x4;
pub const LEVEL_FOUR_INTERRUPT: u8 = 0x8;
pub const LEVEL_FIVE_INTERRUPT: u8 = 0x10;

/// The five interrupt inputs of the CPU, named as the system manual names them.
///
/// See the system manual, Interrupts and Reset, Interrupt Lines. Every source is open drain, so a
/// line is asserted while any device asserts it: `BusAssertions::interrupt_assertion` is the lines
/// asserted this cycle, one bit each, and the bus ORs the devices' assertions together.
///
/// A line is not a priority queue: the CPU decides what to take first (the higher level wins). A
/// device only says which of the lines it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterruptLine {
    /// Level 1. Set by the cartridge. Level-sensitive.
    Irq1,
    /// Level 2. The serial channels. Level-sensitive.
    Irq2,
    /// Level 3. SIRCAS, when a sequence is complete. Level-sensitive.
    Irq3,
    /// Level 4. SIRCADA, line compare. Level-sensitive.
    Irq4,
    /// Level 5, non-maskable. SIRCADA, vertical sync. A one-cycle pulse, edge-triggered.
    Nmi,
}

impl InterruptLine {
    /// The four level-sensitive lines, lowest level first.
    pub const MASKABLE: [Self; 4] = [Self::Irq1, Self::Irq2, Self::Irq3, Self::Irq4];

    /// The bit this line has in `BusAssertions::interrupt_assertion`.
    #[must_use]
    pub const fn pin(self) -> u8 {
        match self {
            Self::Irq1 => LEVEL_ONE_INTERRUPT,
            Self::Irq2 => LEVEL_TWO_INTERRUPT,
            Self::Irq3 => LEVEL_THREE_INTERRUPT,
            Self::Irq4 => LEVEL_FOUR_INTERRUPT,
            Self::Nmi => LEVEL_FIVE_INTERRUPT,
        }
    }

    /// The interrupt level, 1 to 5.
    #[must_use]
    pub const fn level(self) -> u8 {
        match self {
            Self::Irq1 => 1,
            Self::Irq2 => 2,
            Self::Irq3 => 3,
            Self::Irq4 => 4,
            Self::Nmi => 5,
        }
    }

    /// The line at an interrupt level, if there is one.
    #[must_use]
    pub const fn from_level(level: u8) -> Option<Self> {
        match level {
            1 => Some(Self::Irq1),
            2 => Some(Self::Irq2),
            3 => Some(Self::Irq3),
            4 => Some(Self::Irq4),
            5 => Some(Self::Nmi),
            _ => None,
        }
    }

    /// Whether the line stays asserted until its cause is cleared. The NMI is a pulse instead.
    #[must_use]
    pub const fn is_level_sensitive(self) -> bool {
        !matches!(self, Self::Nmi)
    }
}

impl From<InterruptLine> for u8 {
    fn from(line: InterruptLine) -> Self {
        line.pin()
    }
}

/// An absolute point in time, counted in CLKI cycles since the bus was created. CLKI is the master
/// clock divided by two, and the only clock the chips see (see `clock::Region`).
///
/// One call to `BusPeripheral::poll_all` is one CLKI cycle. Timestamps are always absolute,
/// never deltas, so a device can store "the cycle at which something happens". The distance
/// between two cycles is a plain `u64`, which keeps the two from being mixed up.
/// See `sirc-vm/design/lazy-synchronisation.md`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cycle(pub u64);

impl Add<u64> for Cycle {
    type Output = Self;
    fn add(self, rhs: u64) -> Self {
        Self(self.0 + rhs)
    }
}

impl Sub for Cycle {
    type Output = u64;
    /// The number of CLKI cycles from `rhs` to `self`. Panics if `rhs` is later.
    fn sub(self, rhs: Self) -> u64 {
        self.0 - rhs.0
    }
}

/// Bus Access Type bits (BAT0-BAT2): output by the CPU to describe what I/O operation it is performing.
/// Spec: chapter 02 §Bus Access Type Bits (BAT0-BAT2).
#[repr(u8)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum BusAccessType {
    #[default]
    None = 0b000,
    InstructionFetch = 0b001,
    DataRead = 0b010,
    DataWrite = 0b011,
    ExceptionVectorFetch = 0b100,
    DmaReadBurst = 0b101,
    DmaWriteBurst = 0b110,
    Reserved = 0b111,
}

impl From<u8> for BusAccessType {
    fn from(val: u8) -> Self {
        match val & 0x7 {
            0b001 => Self::InstructionFetch,
            0b010 => Self::DataRead,
            0b011 => Self::DataWrite,
            0b100 => Self::ExceptionVectorFetch,
            0b101 => Self::DmaReadBurst,
            0b110 => Self::DmaWriteBurst,
            0b111 => Self::Reserved,
            _ => Self::None,
        }
    }
}

impl BitOr for BusAccessType {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        // The CPU is the only source of BAT; all other devices output None.
        // Take whichever side is non-None; left (master) wins on conflict.
        if self == Self::None {
            rhs
        } else {
            self
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub enum BusOperation {
    #[default]
    Read,
    Write,
}

impl BitOr for BusOperation {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        match (self, rhs) {
            // This is a logical operation, not the physical BRW pin level.
            (Self::Write, _) | (_, Self::Write) => Self::Write,
            _ => Self::Read,
        }
    }
}

impl BitOr for BusAssertions {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self {
            // Ensure that any new fields added to `BusAssertions` are added here.
            address: self.address | rhs.address,
            data: self.data | rhs.data,
            op: self.op | rhs.op,
            interrupt_assertion: self.interrupt_assertion | rhs.interrupt_assertion,
            bus_access_strobe: self.bus_access_strobe | rhs.bus_access_strobe,
            bus_acknowledge: self.bus_acknowledge | rhs.bus_acknowledge,
            bus_error: self.bus_error | rhs.bus_error,
            bus_protection_error: self.bus_protection_error | rhs.bus_protection_error,
            bus_access_type: self.bus_access_type | rhs.bus_access_type,
            device_was_activated: self.device_was_activated | rhs.device_was_activated,
            exit_simulation: self.exit_simulation | rhs.exit_simulation,
            frame_complete: self.frame_complete | rhs.frame_complete,
            reset_requested: self.reset_requested | rhs.reset_requested,
            reset_devices_on_bus: self.reset_devices_on_bus | rhs.reset_devices_on_bus,
            halt_requested: self.halt_requested | rhs.halt_requested,
            force_trace_mode: self.force_trace_mode | rhs.force_trace_mode,
            instruction_sync: self.instruction_sync | rhs.instruction_sync,
            protected_mode_active: self.protected_mode_active | rhs.protected_mode_active,
        }
    }
}

/// External interaction with the bus by devices.
///
/// To simulate that all the devices in the simulator are connected to the bus, they return this
/// struct after they are "polled" by the bus and all the assertions are merged together to form
/// the state of the bus, which is then passed back into every device on the next poll.
///
/// The CPU is the "bus master" so some of the fields should only be asserted by the CPU.
/// However, there is no protection around what is asserted because in a real system there is
/// nothing stopping someone from soldering a pin to whatever they want and we might want to
/// simulate what happens with conflicting devices etc.
///
/// Note that the electrical state is _not_ modelled here. Some pins are active high and some are
/// active low, but in the simulator they are all active high (true or 1 means asserted).
/// This means that if you capture the state of the bus in a debugger it is not going to electrically
/// match what the bus on real hardware would look like. This will probably be fixed up at some point
/// now that the reference manual specifies active high/active low for different pins.
#[derive(Debug, Default, Clone, Copy)]
#[allow(clippy::struct_excessive_bools)]
pub struct BusAssertions {
    /// Pins: A0-A23
    pub address: u32,
    /// Pins: D0-D15
    pub data: u16,
    /// Pin: BRW
    pub op: BusOperation,

    /// Simulates the bus connected to the interrupt pins on the CPU
    /// zero is no interrupt, is a bit field
    /// Interrupt assertions from all devices will be merged using additively with the || operator
    /// Pins: IRQ1-IRQ4, NMI
    pub interrupt_assertion: u8,

    /// Asserted by the CPU to indicate that a bus operation should occur.
    /// When a device handles that bus operation it should acknowledge that it was successful by
    /// asserting `bus_acknowledge` (BACK) (or if it is invalid with a `bus_error` (BERR)
    /// or `bus_protection_error` (BPER)).
    /// Pin: BAS
    pub bus_access_strobe: bool,
    /// Set to true by a device responding to a `bus_access_strobe` to indicate the operation
    /// is complete so the CPU can continue. E.g. when a memory read/write is complete.
    /// If the system only has "fast" devices that take one cycle to perform I/O, `bus_acknowledge`
    /// can be permanently asserted.
    /// Pin: BACK
    pub bus_acknowledge: bool,
    /// Set to true to cause a bus fault in the CPU
    /// Usually used for invalid access on devices etc.
    pub bus_error: bool,
    /// Set to true to cause a bus protection fault in the CPU
    /// Used when the address is valid but the device disallowed the access (e.g. memory protection)
    pub bus_protection_error: bool,
    /// Bus access type pins BAT0-BAT2: output by the CPU to indicate the current operation type.
    /// Used as a checkpoint for the debugger (`InstructionFetch`) and stored in fault metadata.
    /// Pins: BAT0-BAT2
    pub bus_access_type: BusAccessType,
    /// Set to true if any device was mapped to the address during polling
    /// Currently used to warn if no device is mapped for an address range,
    /// probably wouldn't have an equivalent in hardware
    pub device_was_activated: bool,

    /// Set to true to exit the simulation with no error code
    /// Something that only exists in software and required because the hardware never stops
    /// Used to distinguish between programs that run successfully to completion and errors
    pub exit_simulation: bool,
    /// Simulator-only: a video device has finished a frame, so the VM may present it and pace
    /// itself to the display's rate. This is not an interrupt line, which belongs to the program.
    pub frame_complete: bool,

    /// External reset input
    /// When asserted, the reset unit immediately halts the CPU and begins the 6-cycle RSTO hold.
    /// Driven only by external hardware. CPU-originated resets use the internal
    /// `Device::take_reset_request` channel, never this pin.
    /// Pin: RSTI
    pub reset_requested: bool,
    /// Asserted during the 6-cycle post-reset hold.
    /// External devices should treat this as a notification to reset their own state.
    /// If 6 cycles is not enough for external devices to reset, you'll either have to have glue
    /// logic to hold rsti active, or have the program add some delays in software.
    /// Pin: RSTO
    pub reset_devices_on_bus: bool,

    /// When asserted by an external device, the CPU completes the current instruction then stops
    /// fetching new ones. Resumes when deasserted. Useful for hardware debugging.
    /// Pin: HALT
    pub halt_requested: bool,
    /// When asserted by an external device, forces the Trace Mode (T) SR bit high regardless of
    /// what software has set. Cannot be cleared by the running program.
    /// Pin: TRCE
    pub force_trace_mode: bool,
    /// Asserted by the CPU during the first execution phase (`InstructionFetchLow`).
    /// Signals the start of an instruction or exception-unit dispatch to external devices.
    /// Pin: SYNC
    pub instruction_sync: bool,
    /// Reflects the Protected Mode (P) bit of the CPU status register each cycle.
    /// Allows external memory controllers to enforce access restrictions based on privilege level.
    /// Pin: PROT
    pub protected_mode_active: bool,
}

/// Something that interacts with the bus.
///
/// Every clock cycle, the bus will "poll" each device with the current state of the bus, and
/// each device will return their "bus assertions" which will determine the new state of the bus.
///
/// This loop drives the simulation.
///
/// In the hardware, there would not be any polling loop. The devices would just make their
/// assertions via electrical signals (pull down/pull up) and latch state at each clock cycle.
/// This would be very hard to simulate, as much as I want this to be a realistic simulator,
/// we are making the assumption that each device has "settled" by the time it is polled.
pub trait Device {
    /// Called every clock so the device can do work and raise interrupts etc.
    fn poll(&mut self, bus_assertions: BusAssertions, selected: bool) -> BusAssertions;
    /// Called by the reset unit to immediately halt the device and prepare it for a reset sequence.
    /// For the CPU: aborts any pending bus transaction, resets phase to 0, seeds the reset command
    /// word so the EU fetches the reset vector when the hold expires.
    /// Default is a no-op; non-CPU devices typically don't need to do anything here.
    fn reset(&mut self) {}
    /// Lets a device that has a connection to the host (a window, say) keep it alive. Returns true if
    /// the host has asked for the simulation to end (the window was closed). The default does nothing.
    ///
    /// The simulation calls this, on a schedule it chooses, only while it is held at a breakpoint and
    /// no clocks run, so no device is being polled. It must not advance the device's own time or
    /// touch the bus: it is host housekeeping, and what the guest sees is the same whether it is
    /// called or not. It is not called while the simulation runs, when `poll` does this work.
    fn service_host(&mut self) -> bool {
        false
    }
    /// Consume one internal reset request from the bus master. This is an
    /// emulator coordination channel, not RSTI or RSTO, and is never combined with bus pin assertions.
    fn take_reset_request(&mut self) -> bool {
        false
    }
    /// Whether this device takes part in lazy polling. The bus asks once, when the device is
    /// mapped. A device that returns false (the default) is polled on every cycle and the bus does
    /// no scheduling for it at all, so it costs exactly what it always did. A device that returns
    /// true is polled only when it is addressed with the access strobe (BAS) up, when its
    /// `next_event_cycle` is due, or on reset,
    /// and the bus calls `catch_up_to`, `next_event_cycle` and `held_outputs` on it.
    fn lazy_polling(&self) -> bool {
        false
    }
    /// Called once, when the device is put on the bus: `now` is the first cycle it can be polled
    /// on. A device that counts cycles starts from here, as the bus may already have been running.
    /// The default does nothing.
    fn mapped_at(&mut self, _now: Cycle) {}
    /// Brings the device up to date with `now`, on the assumption that nothing happened to it
    /// since it was last polled or caught up except the passing of time.
    ///
    /// Only called on a device that opts in with `lazy_polling`, for cycles on which it was not
    /// polled. The default does nothing.
    fn catch_up_to(&mut self, _now: Cycle) {}
    /// The next cycle at which this device must be polled even if it is not selected, or `None` if
    /// it will stay quiet until it is accessed.
    ///
    /// Only consulted for a device that opts in with `lazy_polling`. The default, `Some(now + 1)`,
    /// means "poll me every clock".
    fn next_event_cycle(&self, now: Cycle) -> Option<Cycle> {
        Some(now + 1)
    }
    /// The pins this device holds asserted until its next event, for devices that are not polled
    /// on every cycle. The bus will OR these into the cycles it skips. The default is none.
    ///
    /// These must be the same pins that `poll` returns while the device is holding them, so that a
    /// held level looks the same on a polled cycle and on a skipped one.
    fn held_outputs(&self) -> BusAssertions {
        BusAssertions::default()
    }
    fn dump_diagnostic(&self) -> String {
        String::from("TODO")
    }
    // TODO: Refactor bus device interfaces to not need `Any`
    // category=Refactoring
    // This is a hopefully temporary hack that should only be used for testing - remove once a proper way to access CPU registers has been found
    fn as_any(&mut self) -> &mut dyn Any;
}

pub struct StubDevice {}

impl Device for StubDevice {
    fn poll(&mut self, _: BusAssertions, _: bool) -> BusAssertions {
        // No-op
        BusAssertions::default()
    }
    fn as_any(&mut self) -> &mut dyn Any {
        self
    }
}

#[must_use]
pub fn new_stub_device() -> StubDevice {
    StubDevice {}
}
