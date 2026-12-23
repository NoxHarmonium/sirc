# Makes the "controller-read" example binary file to be executed by the VM

NAME=controller-read
include ../common/sircle.mk
# Port 1 holds Up and A, port 2 holds Start
RUN_ARGS=$(SIRCLE_RUN_ARGS) --pad1 880 --pad2 004 --register-dump-file ./controller-read.register-dump

all: controller-read.bin

run: controller-read.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: controller-read.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

check: run
	diff -u ./controller-read.register-dump ./controller-read.register-dump-expected

clean:
	rm -f controller-read.bin controller-read.o boot.o rom.o rom.bin controller-read.register-dump controller-read.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace
