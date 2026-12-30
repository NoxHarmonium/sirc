# Two consoles drawing one fractal over serial channel B. See README.md.
#
#   make play-listen     one console, in a window, waiting for the other
#   make play-connect    the other, in a second terminal (HOST and PORT say where the first is)
#   make play            both at once
#   make check           both, with no window; fails unless they drew the right picture between them

NAME=serial-fractal

SYSTEM_ROM ?= ../../roms/system-rom.bin
CARGO_ARGS=--manifest-path=../../sirc-vm/Cargo.toml
CARTRIDGE_OFFSET=4194304
HOST ?= 127.0.0.1
PORT ?= 45850
# The ROM plays a jingle, so the sound chip has to be there
SIRCLE_RUN_ARGS=--rom $(SYSTEM_ROM) --cartridge ./$(NAME).bin --dev-devices --enable-audio \
	--optional-coprocessors dma,math
VM=../../sirc-vm/target/release/sirc_vm
.DEFAULT_GOAL := all

all: $(NAME).bin

# header.py changes the cartridge in place, so a half-made one must not be left behind
.DELETE_ON_ERROR:

$(NAME).o: $(NAME).sasm ../demo-scene/hardware.sinc ../common/debug.sinc ../common/rom.sinc
	cargo run ${CARGO_ARGS} --no-default-features --bin assembler -- --input-file $< --output-file $@

$(NAME).bin: $(NAME).o ../demo-scene/header.py
	cargo run ${CARGO_ARGS} --no-default-features --bin linker -- --segment-offset ${CARTRIDGE_OFFSET} --output-file $@ $<
	python3 -B ../demo-scene/header.py $@

$(SYSTEM_ROM):
	$(error No system ROM at $(SYSTEM_ROM). Set SYSTEM_ROM=path/to/rom.bin)

vm:
	cargo build --release ${CARGO_ARGS} --bin sirc_vm

play-listen: $(NAME).bin $(SYSTEM_ROM) vm
	$(VM) $(SIRCLE_RUN_ARGS) --enable-video --serial-b tcp:$(PORT)

play-connect: $(NAME).bin $(SYSTEM_ROM) vm
	$(VM) $(SIRCLE_RUN_ARGS) --enable-video --serial-b tcp-connect:$(HOST):$(PORT)

play: $(NAME).bin $(SYSTEM_ROM) vm
	python3 -B run.py --windows $(VM) $(SIRCLE_RUN_ARGS) --enable-video

# Two simulators take turns at the picture, so this one is built optimised even where the other
# examples are not (CI sets the same level for all of them). start.input holds Start, which ends each
# program as soon as it has finished; --frames stops one that never does.
check: export CARGO_PROFILE_DEV_OPT_LEVEL ?= 2
check: $(NAME).bin $(SYSTEM_ROM)
	cargo build ${CARGO_ARGS} --bin sirc_vm
	python3 -B run.py --check cargo run ${CARGO_ARGS} --quiet --bin sirc_vm -- $(SIRCLE_RUN_ARGS) \
		--headless-video --input-script start.input --frames 30000

clean:
	rm -f $(NAME).bin $(NAME).bin.dbg $(NAME).o

.PHONY: all vm play play-listen play-connect check clean
