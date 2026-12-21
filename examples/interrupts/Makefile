# Makes the "interrupts" example binary file to be executed by the VM

NAME=interrupts
include ../common/sircle.mk
RUN_ARGS=-vv $(SIRCLE_RUN_ARGS) --register-dump-file ./interrupts.register-dump

all: interrupts.bin

run: interrupts.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: interrupts.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

check: run
	diff -u ./interrupts.register-dump ./interrupts.register-dump-expected

clean:
	rm -f interrupts.bin interrupts.o boot.o rom.o rom.bin interrupts.register-dump interrupts.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace
