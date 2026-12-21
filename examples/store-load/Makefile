# Makes the "store-load" example binary file to be executed by the VM

# --no-default-features disables the video device
NAME=store-load
include ../common/sircle.mk
RUN_ARGS=-vv $(SIRCLE_RUN_ARGS) --register-dump-file ./store-load.register-dump

all: store-load.bin

run: store-load.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: store-load.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

check: run
	diff -u ./store-load.register-dump ./store-load.register-dump-expected

clean:
	rm -f store-load.bin store-load.o boot.o rom.o rom.bin store-load.register-dump store-load.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace