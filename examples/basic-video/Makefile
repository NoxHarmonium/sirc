# Makes the "basic-video" example binary file to be executed by the VM

NAME=basic-video
EXTRA_OBJECTS=serial-handler.o background-data.o sprites.o
include ../common/sircle.mk
RUN_ARGS=-vv $(SIRCLE_RUN_ARGS) --register-dump-file ./basic-video.register-dump --segment SCRATCH:00E20000:FFFF --enable-video --serial-a stdio

all: basic-video.bin

run: basic-video.bin rom.bin
	cargo run ${CARGO_ARGS} --bin sirc_vm -- ${RUN_ARGS}

debug: basic-video.bin rom.bin
	cargo run ${CARGO_ARGS} --bin sirc_vm -- ${RUN_ARGS} --debug

check: run
	diff -u ./basic-video.register-dump ./basic-video.register-dump-expected

clean:
	rm -f $(NAME).bin boot.o rom.o rom.bin basic-video.o serial-handler.o background-data.o sprites.o basic-video.register-dump basic-video.bin.dbg

clean_all: clean
	cargo clean ${CARGO_ARGS}
	cargo llvm-cov clean ${CARGO_ARGS} --workspace
