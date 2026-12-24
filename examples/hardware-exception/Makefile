# Makes the "hardware-exception" example binary file to be executed by the VM

# --no-default-features disables the video device
NAME=hardware-exception
EXTRA_OBJECTS=data.o
include ../common/sircle.mk
RUN_ARGS=-vv $(SIRCLE_RUN_ARGS) --register-dump-file ./hardware-exception.register-dump --segment SCRATCH:00E20000:FFFF --serial-a stdio

all: hardware-exception.bin

run: hardware-exception.bin rom.bin
	echo "test input that should end with the letter a" | cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} > output.log

debug: hardware-exception.bin rom.bin
	echo "test input that should end with the letter a" | cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug > output.log

check: run
	diff -u ./output.log ./output.log.expected
	diff -u ./hardware-exception.register-dump ./hardware-exception.register-dump-expected

clean:
	rm -f $(NAME).bin boot.o rom.o rom.bin hardware-exception.o data.o hardware-exception.register-dump output.log hardware-exception.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace