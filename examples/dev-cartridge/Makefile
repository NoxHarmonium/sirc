# A development cartridge: battery-backed RAM, loaded and patched over serial. See README.md.
#
#   make console                start the console with the cartridge in it, at the monitor
#   make send GAME=game.bin     load a program into it, from a second terminal
#   make check                  patch a new cartridge from the monitor and see that it is kept

NAME=stub

SYSTEM_ROM ?= ../../roms/system-rom.bin
CARGO_ARGS=--manifest-path=../../sirc-vm/Cargo.toml
CARTRIDGE_OFFSET=4194304
PORT ?= 4000
CART ?= dev.cart
# The ROM plays a jingle, so the sound chip has to be there
SIRCLE_RUN_ARGS=--rom $(SYSTEM_ROM) --cartridge ./$(NAME).bin --enable-audio \
	--optional-coprocessors dma,math
.DEFAULT_GOAL := all

all: $(NAME).bin

$(NAME).o: $(NAME).sasm
	cargo run ${CARGO_ARGS} --no-default-features --bin assembler -- --input-file $< --output-file $@

$(NAME).bin: $(NAME).o
	cargo run ${CARGO_ARGS} --no-default-features --bin linker -- --segment-offset ${CARTRIDGE_OFFSET} --output-file $@ $<

console: $(NAME).bin
	cargo run --release ${CARGO_ARGS} --bin sirc_vm -- $(SIRCLE_RUN_ARGS) --enable-video \
		--dev-cartridge $(CART) --serial-a tcp:$(PORT)

send:
	python3 -B dev.py send $(GAME) --port $(PORT) --run

check: $(NAME).bin
	cargo build ${CARGO_ARGS} --bin sirc_vm
	python3 -B dev.py check cargo run ${CARGO_ARGS} --quiet --bin sirc_vm -- $(SIRCLE_RUN_ARGS) \
		--dev-devices --headless-video

# The cartridge's file is left alone: it is the battery
clean:
	rm -f $(NAME).bin $(NAME).bin.dbg $(NAME).o

.PHONY: all console send check clean
