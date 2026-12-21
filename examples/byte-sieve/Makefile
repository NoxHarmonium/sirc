# Makes the "byte-sieve" example binary file to be executed by the VM

# --no-default-features disables the video device
NAME=byte-sieve
EXTRA_OBJECTS=
include ../common/sircle.mk
RUN_ARGS=-vv $(SIRCLE_RUN_ARGS) --segment file:00F00000:FFFF --dump-segment file:./mem.bin

all: byte-sieve.bin


run: byte-sieve.bin rom.bin
	rm -f ./mem.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: byte-sieve.bin rom.bin
	rm -f ./mem.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

check: run expected.hex
	hexdump -C  ./mem.bin > actual.hex
	diff expected.hex actual.hex

clean:
	rm -f byte-sieve.bin byte-sieve.o boot.o rom.o rom.bin actual.hex mem.bin byte-sieve.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace