# Makes the "faults" example binary files to be executed by the VM
#
# This example runs from the boot overlay and never clears it (so it has no ROM or boot code): the
# cartridge answers in region 0 for the whole run, which puts the vector table and the program at the
# bottom of memory and the end of the program at the end of a segment, which is what the program counter
# overflow test needs. faults-high.bin is loaded into a RAM segment in region 7 before the first clock.

# --no-default-features disables the video device
CARGO_ARGS=--manifest-path=../../sirc-vm/Cargo.toml
# Word address of the RAM segment that faults-high.bin is loaded into: 0xE3_0000
FAULTS_HIGH_OFFSET=14876672
RUN_ARGS=-vv --machine sircle --cartridge ./faults.bin --dev-devices --segment SCRATCH:00E20000:10000 --segment FAULTS_HIGH:00E30000:10000 --preload-segment FAULTS_HIGH:./faults-high.bin --register-dump-file ./faults.register-dump

all: faults.bin

faults.o: faults.sasm
	cargo run ${CARGO_ARGS} --no-default-features --bin assembler -- --input-file faults.sasm --output-file faults.o

faults-high.o: faults-high.sasm
	cargo run ${CARGO_ARGS} --no-default-features --bin assembler -- --input-file faults-high.sasm --output-file faults-high.o

faults.bin: faults.o
	cargo run ${CARGO_ARGS} --no-default-features --bin linker -- --segment-offset 0 --output-file faults.bin faults.o

# TODO: Maybe this would be a good oportunity to test linking different binaries, but segments can only be 65535 words long
faults-high.bin: faults-high.o
	cargo run ${CARGO_ARGS} --no-default-features --bin linker -- --segment-offset ${FAULTS_HIGH_OFFSET} --output-file faults-high.bin faults-high.o

run: faults.bin faults-high.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: faults.bin faults-high.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

check: run
	diff -u ./faults.register-dump ./faults.register-dump-expected

clean:
	rm -f faults.bin faults.o faults-high.bin faults-high.o faults.register-dump faults.bin.dbg faults-high.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace