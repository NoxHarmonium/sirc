use std::{cell::RefCell, fs, path::PathBuf, time::Duration};

use criterion::{criterion_group, criterion_main, BatchSize, Criterion, SamplingMode};
use device_debug::new_debug_device;
use device_ram::new_ram_device_standard;
use peripheral_bus::new_bus_peripheral;
use peripheral_cpu::new_cpu_peripheral;
use sirc_vm::{run_vm, Vm};

static PROGRAM_SEGMENT: &str = "PROGRAM";
static FILE_SEGMENT: &str = "FILE";

fn setup_vm(program: &[u8]) -> Vm {
    let mut cpu_peripheral = new_cpu_peripheral();
    // Jump to reset vector
    cpu_peripheral.reset();

    let mut bus_peripheral = new_bus_peripheral(Box::new(cpu_peripheral));
    let program_ram_device = new_ram_device_standard();

    bus_peripheral.map_segment(
        PROGRAM_SEGMENT,
        0x0,
        0xFFFF,
        false,
        Box::new(program_ram_device),
    );
    bus_peripheral.load_binary_data_into_segment(PROGRAM_SEGMENT, program);
    bus_peripheral.map_segment(
        "DEBUG",
        0x000B_0000,
        0xF,
        true,
        Box::new(new_debug_device()),
    );

    let file_ram_device = new_ram_device_standard();
    bus_peripheral.map_segment(
        FILE_SEGMENT,
        0x00F00000,
        0xFFFF,
        true,
        Box::new(file_ram_device),
    );

    Vm {
        bus_peripheral: RefCell::new(bus_peripheral),
        vsync_frequency: 60f64,
    }
}

fn criterion_benchmark(c: &mut Criterion) {
    // Originally from compiling the byte-sieve example with `make all`
    let mut binary_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    binary_path.push("benches/byte-sieve.bin");
    let program = fs::read(binary_path).unwrap();
    let mut group = c.benchmark_group("byte-sieve");
    group.sampling_mode(SamplingMode::Flat);
    group.measurement_time(Duration::from_secs(30));
    group.bench_function("byte sieve", |b| {
        // Building the VM is not what is being measured, so it happens in the setup closure, and
        // the _ref variant drops it after the timer stops.
        b.iter_batched_ref(
            || setup_vm(program.as_slice()),
            |vm| run_vm(vm, None),
            BatchSize::LargeInput,
        );
    });
    group.finish();
}

criterion_group!(benches, criterion_benchmark);
criterion_main!(benches);
