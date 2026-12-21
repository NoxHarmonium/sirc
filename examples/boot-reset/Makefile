# Makes the "boot-reset" example binary file to be executed by the VM

# --no-default-features disables the video device
NAME=boot-reset
include ../common/sircle.mk
RUN_ARGS=-vv $(SIRCLE_RUN_ARGS) --register-dump-file ./boot-reset.register-dump

all: boot-reset.bin

run: boot-reset.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: boot-reset.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

check: run
	diff -u ./boot-reset.register-dump ./boot-reset.register-dump-expected

clean:
	rm -f boot-reset.bin boot-reset.o boot.o rom.o rom.bin boot-reset.register-dump boot-reset.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace
