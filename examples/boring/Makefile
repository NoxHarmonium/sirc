# Makes the "boring" example binary file to be executed by the VM

# --no-default-features disables the video device
NAME=boring
include ../common/sircle.mk
RUN_ARGS=-vv $(SIRCLE_RUN_ARGS) --register-dump-file ./boring.register-dump

all: boring.bin

run: boring.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: boring.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

check: run
	diff -u ./boring.register-dump ./boring.register-dump-expected

clean:
	rm -f boring.bin boring.o boot.o rom.o rom.bin boring.register-dump boring.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace
