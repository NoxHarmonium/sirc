# Builds the protected-mode write-back example.

# --no-default-features disables the video device.
NAME=protected-mode-writeback
include ../common/sircle.mk
RUN_ARGS=-vv $(SIRCLE_RUN_ARGS) --register-dump-file ./protected-mode-writeback.register-dump

all: protected-mode-writeback.bin

run: protected-mode-writeback.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: protected-mode-writeback.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

check: run
	diff -u ./protected-mode-writeback.register-dump ./protected-mode-writeback.register-dump-expected

clean:
	rm -f protected-mode-writeback.bin protected-mode-writeback.o boot.o rom.o rom.bin protected-mode-writeback.register-dump protected-mode-writeback.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace
