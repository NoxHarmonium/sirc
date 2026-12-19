use std::{cell::RefCell, fs, path::PathBuf, time::Duration};

use criterion::{criterion_group, criterion_main, BatchSize, Criterion, SamplingMode};
use device_debug::new_debug_device;
use device_ram::{new_ram_device_file_mapped, new_ram_device_standard};
use peripheral_bus::new_bus_peripheral;
use peripheral_cpu::new_cpu_peripheral;
use sirc_vm::{run_vm, Vm};

static PROGRAM_SEGMENT: &str = "PROGRAM";
static FILE_SEGMENT: &str = "FILE";

fn setup_vm(program: &[u8], mapped_file_path: PathBuf) -> Vm {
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

    let mm_ram_device = new_ram_device_file_mapped(mapped_file_path);
    bus_peripheral.map_segment(
        FILE_SEGMENT,
        0x00F00000,
        0xFFFF,
        true,
        Box::new(mm_ram_device),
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
        // Building the VM and its scratch file is not what is being measured, so it happens in
        // the setup closure. The temporary path is kept alive until the run has finished, and the
        // _ref variant drops the VM and unlinks the scratch file after the timer stops.
        b.iter_batched_ref(
            || {
                let program_scratch_file = tempfile::NamedTempFile::new().unwrap();
                program_scratch_file.as_file().set_len(0xFFFF * 2).unwrap();
                let scratch_path = program_scratch_file.into_temp_path();
                let vm = setup_vm(program.as_slice(), scratch_path.to_path_buf());
                (vm, scratch_path)
            },
            |(vm, _scratch_path)| run_vm(vm, None),
            BatchSize::LargeInput,
        );
    });
    group.finish();
}

criterion_group!(benches, criterion_benchmark);
criterion_main!(benches);
