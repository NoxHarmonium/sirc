NAME=dma-copy
include ../common/sircle.mk
RUN_ARGS=$(SIRCLE_RUN_ARGS)

.PHONY: all run check clean clean_all
all: dma-copy.bin

run: dma-copy.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --optional-coprocessors dma --register-dump-file dma-copy.hardware.register-dump
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --optional-coprocessors none --register-dump-file dma-copy.software.register-dump
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --register-dump-file dma-copy.default.register-dump

check: run
	diff -u dma-copy.hardware.register-dump-expected dma-copy.hardware.register-dump
	diff -u dma-copy.software.register-dump-expected dma-copy.software.register-dump
	diff -u dma-copy.software.register-dump-expected dma-copy.default.register-dump

clean:
	rm -f dma-copy.o dma-copy.bin boot.o rom.o rom.bin dma-copy.bin.dbg *.register-dump

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace
