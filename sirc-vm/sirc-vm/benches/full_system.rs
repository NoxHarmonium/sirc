//! Runs the byte-sieve program on the same set of devices as the `sirc_vm` binary: program RAM
//! with its access latency, the terminal, the debug device, the video chip (headless) and a
//! work RAM segment. `byte_sieve.rs` only has RAM and the debug device on the bus, so it hides
//! the cost of polling devices that have nothing to do. That cost is what lazy
//! synchronisation (#527) is meant to remove, so this is the benchmark to compare it with.
//!
//! The VM is built outside the timed section, and the run loop is the bare `poll_all` loop with
//! no frame pacing, so the numbers are simulator speed and not wall-clock pacing.

use std::{fs, hint::black_box, path::PathBuf, time::Duration};

use criterion::{criterion_group, criterion_main, BatchSize, Criterion, SamplingMode, Throughput};
use device_debug::new_debug_device;
use device_ram::{new_ram_device_standard, new_ram_device_with_latency};
use device_terminal::new_terminal_device;
use device_video::new_headless_video_device;
use peripheral_bus::{device::BusAssertions, new_bus_peripheral, BusPeripheral};
use peripheral_cpu::new_cpu_peripheral;

const MASTER_CLOCK_FREQ: u32 = 21_477_272;
const MAX_CLOCKS: u64 = 100_000_000;

/// Which devices to put on the bus besides the program RAM and the debug device.
#[derive(Clone, Copy)]
enum DeviceSet {
    /// Program RAM and the debug device only, as in `byte_sieve.rs`. The reference point.
    RamAndDebug,
    /// Everything the `sirc_vm` binary maps.
    Everything,
}

fn setup_bus(program: &[u8], devices: DeviceSet, lazy: bool) -> BusPeripheral {
    let mut cpu_peripheral = new_cpu_peripheral();
    cpu_peripheral.reset();

    let mut bus = new_bus_peripheral(Box::new(cpu_peripheral));
    bus.skip_idle_devices = lazy;
    bus.map_segment(
        "PROGRAM",
        0x0,
        0xFFFF,
        false,
        Box::new(new_ram_device_with_latency(2)),
    );
    bus.load_binary_data_into_segment("PROGRAM", program);
    bus.map_segment(
        "DEBUG",
        0x000B_0000,
        0xF,
        true,
        Box::new(new_debug_device()),
    );
    bus.map_segment(
        "WORK_RAM",
        0x00F0_0000,
        0xFFFF,
        true,
        Box::new(new_ram_device_standard()),
    );
    if matches!(devices, DeviceSet::Everything) {
        bus.map_segment(
            "TERMINAL",
            0x000A_0000,
            0xF,
            true,
            Box::new(new_terminal_device(MASTER_CLOCK_FREQ)),
        );
        bus.map_segment(
            "VIDEO",
            0x000C_0000,
            0xFFFF,
            true,
            Box::new(new_headless_video_device(MASTER_CLOCK_FREQ as usize)),
        );
    }
    bus
}

/// Polls until the program asks the simulation to exit. Returns the master clocks it took.
fn run_to_exit(bus: &mut BusPeripheral) -> u64 {
    let mut assertions = BusAssertions::default();
    let mut clocks = 0u64;
    loop {
        assertions = bus.poll_all(assertions);
        clocks += 1;
        if assertions.exit_simulation {
            return clocks;
        }
        // A wrong device layout makes the program fault forever. Fail instead of hanging.
        assert!(
            clocks < MAX_CLOCKS,
            "program did not exit within {MAX_CLOCKS} clocks"
        );
    }
}

fn criterion_benchmark(c: &mut Criterion) {
    let mut binary_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    binary_path.push("benches/byte-sieve.bin");
    let program = fs::read(binary_path).unwrap();

    let mut group = c.benchmark_group("full-system");
    group.sampling_mode(SamplingMode::Flat);
    group.measurement_time(Duration::from_secs(20));
    for (name, devices, lazy) in [
        ("ram and debug, eager", DeviceSet::RamAndDebug, false),
        ("ram and debug, skip idle", DeviceSet::RamAndDebug, true),
        ("all devices, eager", DeviceSet::Everything, false),
        ("all devices, skip idle", DeviceSet::Everything, true),
    ] {
        // One run to learn how many clocks the program takes, so the report can say clocks per second.
        let clocks = run_to_exit(&mut setup_bus(&program, devices, lazy));
        eprintln!("{name}: {clocks} clocks");
        group.throughput(Throughput::Elements(clocks));
        group.bench_function(name, |b| {
            // The _ref variant drops the machine after the timer stops, so tearing down the
            // devices is not counted.
            b.iter_batched_ref(
                || setup_bus(&program, devices, lazy),
                |bus| black_box(run_to_exit(bus)),
                BatchSize::LargeInput,
            );
        });
    }
    group.finish();
}

criterion_group!(benches, criterion_benchmark);
criterion_main!(benches);
