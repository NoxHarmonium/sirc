# Comprehensive Test Suite for SIRC-1 CPU
# Tests all major instruction categories and edge cases

NAME=comprehensive-test
EXTRA_OBJECTS=serial-handler.o
include ../common/sircle.mk
RUN_ARGS=-vv $(SIRCLE_RUN_ARGS) --segment scratch:00E20000:FFFF --segment test_runner_storage:00E30000:FFFF --segment stack:00E40000:FFFF --register-dump-file ./comprehensive-test.register-dump --serial-a stdio

all: comprehensive-test.bin

run: comprehensive-test.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: comprehensive-test.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

check: run
	diff -u ./comprehensive-test.register-dump ./comprehensive-test.register-dump-expected

clean:
	rm -f $(NAME).bin boot.o rom.o rom.bin comprehensive-test.o serial-handler.o comprehensive-test.register-dump comprehensive-test.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace

.PHONY: all run debug check clean
