# A harness for writing a demo: demo.sasm is the program and lib.sasm the general routines.
#
#   make play    in a window with sound (Enter is Start, which quits)
#   make check   a short run with no window, which fails if the program faults

NAME=demo-scene
EXTRA_OBJECTS=lib.o
include ../common/sircle.mk

RUN_ARGS=$(SIRCLE_RUN_ARGS) --enable-audio --optional-coprocessors dma --register-dump-file ./demo-scene.register-dump

all: demo-scene.bin rom.bin

# The main file is demo.sasm, not the $(NAME).sasm that sircle.mk expects
demo-scene.o: demo.sasm
	cargo run ${CARGO_ARGS} --no-default-features --bin assembler -- --input-file demo.sasm --output-file $@

# No window. start.input holds Start, so the program leaves at its earliest exit; --frames stops it
# if it never gets there.
run: demo-scene.bin rom.bin
	cargo run ${CARGO_ARGS} --bin sirc_vm -- $(RUN_ARGS) --headless-video --input-script start.input --frames 300

play: demo-scene.bin rom.bin
	cargo run --release ${CARGO_ARGS} --bin sirc_vm -- $(RUN_ARGS) --enable-video --play-audio

check: run
	@grep -q 'r5: 0x0,' demo-scene.register-dump && grep -q 'r7: 0x1,' demo-scene.register-dump || { echo "demo-scene: faulted or did not finish (see demo-scene.register-dump)"; exit 1; }

clean:
	rm -f $(NAME).bin $(NAME).bin.dbg $(NAME).o lib.o boot.o rom.o rom.bin rom.bin.dbg demo-scene.register-dump

.PHONY: all run play check clean
