#![warn(clippy::all, clippy::pedantic, clippy::nursery)]
#![allow(
    // I don't like this rule
    clippy::module_name_repetitions,
    // Will tackle this at the next clean up
    clippy::too_many_lines,
    // Might be good practice but too much work for now
    clippy::missing_errors_doc,
    // Not stable yet - try again later
    clippy::missing_const_for_fn,
    // I have a lot of temporary panics for debugging that will probably be cleaned up
    clippy::missing_panics_doc
)]
#![deny(warnings)]

#[cfg(feature = "video")]
pub mod capture;
pub mod debug_adapter;
mod debugger;
pub mod save_file;
pub mod utils;

use std::{
    cell::RefCell,
    collections::HashSet,
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

use debug_adapter::types::{BreakpointRef, VmChannels};
use debugger::yield_to_debugger;
use device_cpu::CpuPeripheral;
use log::{error, info};
use peripheral_bus::{
    device::{BusAssertions, Cycle, Device},
    BusPeripheral,
};
use utils::{cpu_from_bus::cpu_from_bus, frame_reporter::start_loop};

#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct DebugState {
    pub channels: VmChannels,
    pub breakpoints: HashSet<BreakpointRef>,
    pub disconnected: bool,
    // TODO: Collapse multiple bools in DebugState into an enum
    // category=Refactor
    // - Could do some sort of enum state machine type thing
    // - Also while here, `is_stepping` is kind of named in a confusing way, it is set to true when the debugger pauses
    pub paused: bool,
    pub should_pause_for_init: bool,
    pub is_stepping: bool,
}

pub struct Vm {
    pub bus_peripheral: RefCell<BusPeripheral>,
}

#[allow(clippy::borrowed_box)]
fn dump_registers(dump_file: &PathBuf, device: &dyn Device) -> Result<(), std::io::Error> {
    let mut handle = File::create(dump_file)?;

    write!(&mut handle, "{}", device.dump_diagnostic())?;
    Ok(())
}

// Separate from run_vm so that performance is not affected in non-debug mode
// TODO: Deduplicate `run_vm` functions
// category=Refactoring
pub fn run_vm_debug(vm: &Vm, register_dump_file: Option<PathBuf>, channels: VmChannels) {
    // TODO: Check if RefCell is required for VM state
    // category=Refactoring
    // Can we avoid RefCell if we know that `run_vm` is the only consumer of VM?
    let mut bus_peripheral = vm.bus_peripheral.borrow_mut();

    let mut debug_state = DebugState {
        breakpoints: HashSet::new(),
        channels,
        disconnected: false,
        paused: false,
        should_pause_for_init: true,
        is_stepping: false,
    };

    let mut bus_assertions = BusAssertions::default();
    let execute = || {
        let mut clocks = 0;
        loop {
            // The CPU holds SYNC through fetch wait states. Only its rising edge starts
            // a new slot, even when the next instruction has the same PC.
            let was_sync = bus_assertions.instruction_sync;
            bus_assertions = bus_peripheral.poll_all(bus_assertions);

            if !debug_state.disconnected
                && bus_assertions.instruction_sync
                && !was_sync
                && yield_to_debugger(&mut bus_peripheral, &mut debug_state)
            {
                // The host asked to stop while the VM was held at a breakpoint.
                return (true, clocks + 1);
            }

            clocks += 1;
            if bus_assertions.frame_complete || bus_assertions.exit_simulation {
                return (bus_assertions.exit_simulation, clocks);
            }
        }
    };

    // Every poll is one CLKI cycle, the only clock the chips see (the master clock is twice that and
    // nothing in the machine runs from it), and the CPU does one phase per poll. An ordinary
    // instruction with no bus waits is six polls; a wait state holds the phase for more polls, so
    // the clock's cadence is fixed and an instruction's duration is not. There is no divider to
    // model.
    start_loop(execute);

    if let Some(register_dump_file) = register_dump_file {
        let cpu: &CpuPeripheral = cpu_from_bus(&mut bus_peripheral);

        info!(
            "Register dump file argument provided. Dumping registers to [{}]...",
            register_dump_file.display()
        );
        if let Err(error) = dump_registers(&register_dump_file, cpu) {
            error!(
                "There was an error dumping registers to [{}].\n{}",
                register_dump_file.display(),
                error
            );
        }
    }
}

pub fn run_vm(vm: &Vm, register_dump_file: Option<PathBuf>) {
    run_vm_observed(vm, register_dump_file, |_, _| {});
}

/// How much of the bus state a trace line records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TraceDetail {
    /// A 64 bit hash of every pin. Small enough to trace a run of millions of clocks, and two runs
    /// are identical if and only if their hashes are (barring collisions).
    Hash,
    /// Every pin in `Debug` form, for finding out what differs once a hash has.
    Full,
}

/// Runs the VM as `run_vm` does, writing a trace to `trace_file`.
///
/// There is one line per clock: the cycle and the merged bus state, in the form given by
/// `detail`. The lines are plain text so that two runs can be compared with `cmp`.
///
/// # Panics
/// Panics if the trace file cannot be created or written to.
pub fn run_vm_traced(
    vm: &Vm,
    register_dump_file: Option<PathBuf>,
    trace_file: &Path,
    detail: TraceDetail,
) {
    let mut trace = BufWriter::new(File::create(trace_file).unwrap_or_else(|error| {
        panic!(
            "Could not create trace file {}: {error}",
            trace_file.display()
        )
    }));
    run_vm_observed(vm, register_dump_file, |cycle, assertions| {
        writeln!(trace, "{}", trace_line(cycle, assertions, detail))
            .expect("could not write trace");
    });
    trace.flush().expect("could not flush trace");
}

/// Where the next trace in `dir` goes: `001.trace`, `002.trace` and so on.
///
/// Creates `dir` if it is missing. One run of an example can start the VM several times (once per hardware configuration,
/// say), and each needs its own trace so that every one of them can be compared.
///
/// # Panics
/// Panics if the directory cannot be created.
#[must_use]
pub fn next_trace_path(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).expect("could not create the trace directory");
    let mut number = 1;
    loop {
        let path = dir.join(format!("{number:03}.trace"));
        if !path.exists() {
            return path;
        }
        number += 1;
    }
}

/// Feeds formatted text straight into an FNV-1a hash, so hashing a line does not allocate.
struct Fnv1a(u64);

impl std::fmt::Write for Fnv1a {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        for byte in text.bytes() {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
        Ok(())
    }
}

/// One line of a trace. It is built from the `Debug` output so that every bus pin is included,
/// including ones added later, and a difference in any of them is a difference in the trace.
#[must_use]
pub fn trace_line(cycle: Cycle, assertions: &BusAssertions, detail: TraceDetail) -> String {
    match detail {
        TraceDetail::Full => format!("{} {assertions:?}", cycle.0),
        TraceDetail::Hash => {
            let mut hash = Fnv1a(0xcbf2_9ce4_8422_2325);
            std::fmt::write(&mut hash, format_args!("{assertions:?}"))
                .expect("hashing cannot fail");
            format!("{} {:016x}", cycle.0, hash.0)
        }
    }
}

/// Runs the VM, calling `observe` with the cycle number and the merged bus state after every
/// clock. With an empty closure this compiles to the same loop as before.
pub fn run_vm_observed(
    vm: &Vm,
    register_dump_file: Option<PathBuf>,
    mut observe: impl FnMut(Cycle, &BusAssertions),
) {
    let mut bus_peripheral = vm.bus_peripheral.borrow_mut();
    let mut bus_assertions = BusAssertions::default();
    let execute = || {
        let mut clocks = 0;
        loop {
            bus_assertions = bus_peripheral.poll_all(bus_assertions);
            observe(bus_peripheral.cycle(), &bus_assertions);

            clocks += 1;
            if bus_assertions.frame_complete || bus_assertions.exit_simulation {
                return (bus_assertions.exit_simulation, clocks);
            }
        }
    };

    start_loop(execute);

    if let Some(register_dump_file) = register_dump_file {
        let cpu: &CpuPeripheral = cpu_from_bus(&mut bus_peripheral);

        info!(
            "Register dump file argument provided. Dumping registers to [{}]...",
            register_dump_file.display()
        );
        if let Err(error) = dump_registers(&register_dump_file, cpu) {
            error!(
                "There was an error dumping registers to [{}].\n{}",
                register_dump_file.display(),
                error
            );
        }
    }
}
