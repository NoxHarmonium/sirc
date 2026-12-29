# Shared by the examples that run on the SIRCLE memory map.
#
# An example's Makefile sets NAME (and EXTRA_OBJECTS, if it has more than one source file), includes
# this, and gets NAME.bin: the program linked into the cartridge (region 2) together with the shared
# start-up code in common/boot.sasm. The VM is then run with the options in SIRCLE_RUN_ARGS.
# POST_LINK, if set, is a command to run on the cartridge once it is linked.

CARGO_ARGS=--manifest-path=../../sirc-vm/Cargo.toml
# Word addresses of the system ROM (region 1, 0x20_0000) and the cartridge (region 2, 0x40_0000)
ROM_OFFSET=2097152
.DEFAULT_GOAL := all
CARTRIDGE_OFFSET=4194304
SIRCLE_RUN_ARGS=--rom ./rom.bin --cartridge ./$(NAME).bin --dev-devices

# Objects are rebuilt when the assembler changes, as an old one may no longer link or run correctly
ASSEMBLER_SOURCES=$(shell find ../../sirc-vm/apps/toolchain/src ../../sirc-vm/devices/generic/device-cpu/src -name '*.rs')

rom.o: ../common/rom.sasm $(ASSEMBLER_SOURCES)
	cargo run ${CARGO_ARGS} --no-default-features --bin assembler -- --input-file ../common/rom.sasm --output-file rom.o

rom.bin: rom.o
	cargo run ${CARGO_ARGS} --no-default-features --bin linker -- --segment-offset ${ROM_OFFSET} --output-file rom.bin rom.o

boot.o: ../common/boot.sasm $(ASSEMBLER_SOURCES)
	cargo run ${CARGO_ARGS} --no-default-features --bin assembler -- --input-file ../common/boot.sasm --output-file boot.o

# The program's own source files, including any listed in EXTRA_OBJECTS
%.o: %.sasm $(wildcard ../common/*.sinc) $(ASSEMBLER_SOURCES)
	cargo run ${CARGO_ARGS} --no-default-features --bin assembler -- --input-file $< --output-file $@

$(NAME).bin: $(NAME).o boot.o $(EXTRA_OBJECTS)
	cargo run ${CARGO_ARGS} --no-default-features --bin linker -- --segment-offset ${CARTRIDGE_OFFSET} --output-file $(NAME).bin $(NAME).o $(EXTRA_OBJECTS) boot.o
	$(POST_LINK)

