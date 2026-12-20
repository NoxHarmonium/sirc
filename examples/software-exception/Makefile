# Makes the "software-exception" example binary file to be executed by the VM

# --no-default-features disables the video device
NAME=software-exception
include ../common/sircle.mk
RUN_ARGS=-vv $(SIRCLE_RUN_ARGS) --register-dump-file ./software-exception.register-dump

all: software-exception.bin

run: software-exception.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: software-exception.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- -vv ${RUN_ARGS} --debug

check: run
	diff -u ./software-exception.register-dump ./software-exception.register-dump-expected

clean:
	rm -f software-exception.bin software-exception.o boot.o rom.o rom.bin software-exception.register-dump software-exception.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace