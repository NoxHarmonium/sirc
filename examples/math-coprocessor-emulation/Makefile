# Builds the integer maths coprocessor emulation example.

# --no-default-features disables the video device.
NAME=math-coprocessor-emulation
include ../common/sircle.mk
RUN_ARGS=-vv $(SIRCLE_RUN_ARGS) --register-dump-file ./math-coprocessor-emulation.register-dump

all: math-coprocessor-emulation.bin

run: math-coprocessor-emulation.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: math-coprocessor-emulation.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

check: run
	diff -u ./math-coprocessor-emulation.register-dump ./math-coprocessor-emulation.register-dump-expected

clean:
	rm -f math-coprocessor-emulation.bin math-coprocessor-emulation.o boot.o rom.o rom.bin math-coprocessor-emulation.register-dump math-coprocessor-emulation.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace
