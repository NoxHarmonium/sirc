# Makes the "faults" example binary files to be executed by the VM
#
# The program is linked into the cartridge with the shared boot code (../common/boot.sasm), as the other
# examples are. faults-high.bin is the program counter overflow test: it is loaded into a RAM segment in
# region 7 before the first clock, runs to the end of that segment, and jumps back to a trampoline at the
# end of the cartridge's first segment.

NAME=faults
include ../common/sircle.mk

# Word address of the RAM segment that faults-high.bin is loaded into: 0xE3_0000
FAULTS_HIGH_OFFSET=14876672
RUN_ARGS=-vv $(SIRCLE_RUN_ARGS) --segment SCRATCH:00E20000:10000 --segment FAULTS_HIGH:00E30000:10000 --preload-segment FAULTS_HIGH:./faults-high.bin --register-dump-file ./faults.register-dump

all: faults.bin

# TODO: Maybe this would be a good oportunity to test linking different binaries, but segments can only be 65535 words long
faults-high.bin: faults-high.o
	cargo run ${CARGO_ARGS} --no-default-features --bin linker -- --segment-offset ${FAULTS_HIGH_OFFSET} --output-file faults-high.bin faults-high.o

run: faults.bin faults-high.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: faults.bin faults-high.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

check: run
	diff -u ./faults.register-dump ./faults.register-dump-expected

clean:
	rm -f faults.bin faults.o faults-high.bin faults-high.o faults.register-dump faults.bin.dbg faults-high.bin.dbg boot.o rom.o rom.bin rom.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace
