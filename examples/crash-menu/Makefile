# A menu of ways to crash, started through the system ROM. README.md says how to try it.
#
#   make play         a release build in a window: a fault shows the ROM's error screen
#   make play-debug   a development build: a fault goes to the monitor, in this terminal
#   make check        the first fault both ways, and the known ROM bug, with no window (CI runs this)
#   make check-all    every fault both ways
#
# The system ROM is the released image in roms/ unless another is given as SYSTEM_ROM.

SYSTEM_ROM ?= ../../roms/system-rom.bin
CARGO_ARGS=--manifest-path=../../sirc-vm/Cargo.toml
CARTRIDGE_OFFSET=4194304
VM_ARGS=--rom $(SYSTEM_ROM) --optional-coprocessors dma,math --enable-audio
.DEFAULT_GOAL := all

# The checks boot the console many times, too slow unoptimised. CI's examples job sets the same.
export CARGO_PROFILE_DEV_OPT_LEVEL ?= 2

all: crash-menu.bin crash-menu-debug.bin

# header.py changes the cartridge in place, so a half-made one must not be left behind
.DELETE_ON_ERROR:

$(SYSTEM_ROM):
	$(error No system ROM at $(SYSTEM_ROM). Set SYSTEM_ROM=path/to/rom.bin)

crash.o: crash.sasm ../common/memory.sinc
	cargo run ${CARGO_ARGS} --no-default-features --bin assembler -- --input-file $< --output-file $@

crash-menu.bin: crash.o header.py
	cargo run ${CARGO_ARGS} --no-default-features --bin linker -- --segment-offset ${CARTRIDGE_OFFSET} --output-file $@ crash.o
	python3 -B header.py $@

crash-menu-debug.bin: crash.o header.py
	cargo run ${CARGO_ARGS} --no-default-features --bin linker -- --segment-offset ${CARTRIDGE_OFFSET} --output-file $@ crash.o
	python3 -B header.py $@ --debug

play: crash-menu.bin $(SYSTEM_ROM)
	cargo run --release ${CARGO_ARGS} --bin sirc_vm -- $(VM_ARGS) --cartridge ./crash-menu.bin --enable-video --play-audio

# The terminal is serial channel A: the monitor prints here, and what is typed here goes to it
play-debug: crash-menu-debug.bin $(SYSTEM_ROM)
	cargo run --release ${CARGO_ARGS} --bin sirc_vm -- $(VM_ARGS) --cartridge ./crash-menu-debug.bin --enable-video --play-audio --serial-a stdio

# check.py starts the simulator itself, many times, so it is built once and run directly
check: CHECK_ARGS=--quick
check check-all: all $(SYSTEM_ROM)
	cargo build ${CARGO_ARGS} --bin sirc_vm
	python3 -B check.py $(CHECK_ARGS) --rom $(SYSTEM_ROM) -- cargo run -q ${CARGO_ARGS} --bin sirc_vm --

clean:
	rm -f crash.o crash-menu.bin crash-menu.bin.dbg crash-menu-debug.bin crash-menu-debug.bin.dbg
	rm -rf out

.PHONY: all play play-debug check check-all clean
