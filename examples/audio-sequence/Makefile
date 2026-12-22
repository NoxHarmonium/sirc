# Makes the "audio-sequence" example binary file to be executed by the VM

NAME=audio-sequence
include ../common/sircle.mk
RUN_ARGS=$(SIRCLE_RUN_ARGS) --enable-audio --optional-coprocessors dma --audio-wav ./audio-sequence.wav --register-dump-file ./audio-sequence.register-dump

all: audio-sequence.bin

run: audio-sequence.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: audio-sequence.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

check: run
	diff -u ./audio-sequence.register-dump ./audio-sequence.register-dump-expected
	cmp ./audio-sequence.wav ./audio-sequence.wav-expected

clean:
	rm -f audio-sequence.bin audio-sequence.o boot.o rom.o rom.bin audio-sequence.register-dump audio-sequence.wav audio-sequence.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace
