# A harness for writing a demo: demo.sasm is the program, lib.sasm the general routines,
# font.sasm the letters and sunrise.sasm, night.sasm and
# ray.sasm the fourth, fifth and sixth scenes. sound.sasm loads the sound chip in the sixth,
# and ocean.sasm is the seventh, and quake.sasm the eighth. ambient.sasm is the sound of the sea and the rain.
#
#   make play    in a window with sound (Enter is Start, which quits)
#   make check   a short run with no window in each region, NTSC and PAL, which fails if the program faults
#   make bench   how fast the simulator runs the ray tracer, in frames a second
#
# The cartridge starts through the system ROM, the released image in roms/ unless another is given as
# SYSTEM_ROM. README.md says more, and what each scene tests.

NAME=demo-scene
EXTRA_OBJECTS=lib.o quake.o pcb.o pcb_art.o music.o font.o sunrise.o night.o ray.o sound.o ocean.o ambient.o iso.o city.o swell.o gull.o water.o quake_song.o quake_art.o quake_assets.o

SYSTEM_ROM ?= ../../roms/system-rom.bin
CARGO_ARGS=--manifest-path=../../sirc-vm/Cargo.toml
CARTRIDGE_OFFSET=4194304
.DEFAULT_GOAL := all
SIRCLE_RUN_ARGS=--rom $(SYSTEM_ROM) --cartridge ./$(NAME).bin --dev-devices

RUN_ARGS=$(SIRCLE_RUN_ARGS) --enable-audio --optional-coprocessors dma,math --register-dump-file ./demo-scene.register-dump

all: demo-scene.bin

# The scripts after the link change the cartridge in place, so a half-made one must not be left behind
.DELETE_ON_ERROR:

$(SYSTEM_ROM):
	$(error No system ROM at $(SYSTEM_ROM). Set SYSTEM_ROM=path/to/rom.bin)

# The earthquake's art: quake.py draws it, and SIRCULATE turns its pictures into tiles. Each makes
# several files in one go, which &: tells Make (4.3 or later) so that a missing one is made again
QUAKE_PNGS=$(addprefix quake-art/,ground.png front.png cliffs.png cracks.png village.png)

quake_art.sasm quake_art.sinc $(QUAKE_PNGS) &: quake.py
	python3 -B quake.py

# The scene's maps and palette copies count on the terrain fitting one palette of 16 words
quake_assets.sasm quake_assets.sinc &: $(QUAKE_PNGS) quake-art/quake_assets.toml
	cargo run ${CARGO_ARGS} --bin sirculate -- build quake-art/quake_assets.toml --out-dir . --quiet
	@grep -qx '.EQU $$QUAKE_ISO_PALETTES_WORDS #16' quake_assets.sinc \
		|| { echo "demo-scene: the earthquake's terrain no longer fits one palette"; rm quake_assets.sasm quake_assets.sinc; false; }

# The generated includes are only quake.o's
SINCS=$(filter-out quake_art.sinc quake_assets.sinc,$(wildcard *.sinc ../common/*.sinc))

quake.o: quake.sasm quake_art.sinc quake_assets.sinc

%.o: %.sasm $(SINCS)
	cargo run ${CARGO_ARGS} --no-default-features --bin assembler -- --input-file $< --output-file $@

# The board's textures go on the end of the cartridge, and then the header's length and CRC are filled in
$(NAME).bin: $(NAME).o $(EXTRA_OBJECTS) pcb.py header.py segments.py $(wildcard pcb-*.png)
	cargo run ${CARGO_ARGS} --no-default-features --bin linker -- --segment-offset ${CARTRIDGE_OFFSET} --map-file $(NAME).map --output-file $@ $(NAME).o $(EXTRA_OBJECTS)
	python3 -B pcb.py append $@
	python3 -B header.py $@
	python3 -B segments.py $(NAME).map || { rm $@; false; }

# The main file is demo.sasm, not the $(NAME).sasm that sircle.mk expects
demo-scene.o: demo.sasm $(SINCS)
	cargo run ${CARGO_ARGS} --no-default-features --bin assembler -- --input-file demo.sasm --output-file $@

# No window. start.input presses A five times, to reach the ray tracer, and later holds Start to leave;
# --frames stops the run if the program never gets there. REGION is the console's: ntsc or pal.
REGION ?= ntsc

run: demo-scene.bin $(SYSTEM_ROM)
	cargo run ${CARGO_ARGS} --bin sirc_vm -- $(RUN_ARGS) --headless-video --input-script start.input --frames 900 \
		--region $(REGION) \
		--dump-segment WORKING_MEMORY:demo-scene.ram

# No window, release build. bench.input goes straight to the ray tracer, where the processor never
# waits and the video chip has the most to do; a real console draws 60.1 frames a second.
BENCH_FRAMES=2300
BENCH_BIN=../../sirc-vm/target/release/sirc_vm

bench: demo-scene.bin $(SYSTEM_ROM)
	cargo build --release ${CARGO_ARGS} --bin sirc_vm
	@{ /usr/bin/time -p $(BENCH_BIN) $(SIRCLE_RUN_ARGS) --enable-audio --optional-coprocessors dma,math --headless-video --input-script bench.input --frames $(BENCH_FRAMES) >/dev/null; } 2>&1 \
		| awk '/^real/ { printf "demo-scene: $(BENCH_FRAMES) frames in %.1f s, %.1f frames a second\n", $$2, $(BENCH_FRAMES) / $$2; found = 1 } END { exit !found }'

play: demo-scene.bin $(SYSTEM_ROM)
	cargo run --release ${CARGO_ARGS} --bin sirc_vm -- $(RUN_ARGS) --enable-video --play-audio

# The words read are the scene the run ended on, at 0x031B: the ray tracer, so A was seen; and at
# 0x48C1 the sequences that ended in it, each taken by the IRQ3 handler: three, so all had a turn
check:
	$(MAKE) check-region REGION=ntsc
	$(MAKE) check-pal

# PAL only has to start and draw, so it goes one scene and quits. pal.input presses A once, then holds Start.
check-pal: demo-scene.bin $(SYSTEM_ROM)
	cargo run ${CARGO_ARGS} --bin sirc_vm -- $(RUN_ARGS) --headless-video --input-script pal.input --frames 600 \
		--region pal \
		--dump-segment WORKING_MEMORY:demo-scene.ram
	@python3 -c 'import sys; ram = open("demo-scene.ram", "rb").read(); sys.exit(ram[0x636:0x638] != bytes([0, 1]))' \
		|| { echo "demo-scene (pal): A did not move on to the second scene"; exit 1; }
	@grep -q 'r5: 0x0,' demo-scene.register-dump && grep -q 'r7: 0x1,' demo-scene.register-dump || { echo "demo-scene (pal): faulted or did not finish (see demo-scene.register-dump)"; exit 1; }

check-region: run
	@python3 -c 'import sys; ram = open("demo-scene.ram", "rb").read(); sys.exit(ram[0x636:0x638] != bytes([0, 5]))' \
		|| { echo "demo-scene ($(REGION)): A did not reach the ray tracer"; exit 1; }
	@python3 -c 'import sys; ram = open("demo-scene.ram", "rb").read(); sys.exit(int.from_bytes(ram[0x9182:0x9184], "big") < 3)' \
		|| { echo "demo-scene ($(REGION)): the sequencer interrupt did not take the three sequences in turn"; exit 1; }
	@grep -q 'r5: 0x0,' demo-scene.register-dump && grep -q 'r7: 0x1,' demo-scene.register-dump || { echo "demo-scene ($(REGION)): faulted or did not finish (see demo-scene.register-dump)"; exit 1; }

# Re-exports the song of the towers, swarm and shadows scenes after an edit to iso.erence. choir.py makes its
# one sample.
iso:
	python3 -B choir.py
	cargo run --release --manifest-path ../../sirc-vm/Cargo.toml -p sircumspect -- export iso.erence -o iso.export
	python3 -B music.py iso iso.export > iso.sasm
	rm iso.export choir.wav

# Re-exports the night scene's song: make song SONG=path/to/song.erence
# It is exported from a copy here, so its sample paths resolve from this folder, and the cymbal it was
# written with is swapped for ride.py's, which is ours to publish.
song:
	python3 -B ride.py
	sed 's|path=.*sfx_aaaaa\.wav$$|path=ride.wav|' "$(SONG)" > city.copy.erence
	cargo run --release --manifest-path ../../sirc-vm/Cargo.toml -p sircumspect -- export city.copy.erence -o city.export
	python3 -B music.py city city.export > city.sasm
	rm city.export city.copy.erence ride.wav

# Re-exports the sunrise scene's song after an edit to swell.erence
swell:
	cargo run --release --manifest-path ../../sirc-vm/Cargo.toml -p sircumspect -- export swell.erence -o swell.export
	python3 -B music.py swell swell.export > swell.sasm
	rm swell.export

# Re-export the ocean's and the earthquake's songs after an edit to water.erence or quake.erence. sounds.py
# makes their samples.
water quake-song:
	python3 -B sounds.py
	cargo run --release --manifest-path ../../sirc-vm/Cargo.toml -p sircumspect -- export $(@:-song=).erence -o $@.export
	python3 -B music.py $(@:-song=) $@.export > $(subst -,_,$@).sasm
	rm $@.export drip.wav pluck.wav pad.wav flute.wav

clean:
	rm -f $(NAME).bin $(NAME).bin.dbg $(NAME).map $(NAME).o $(EXTRA_OBJECTS) demo-scene.register-dump demo-scene.ram
	rm -f quake_art.sasm quake_art.sinc quake_assets.sasm quake_assets.sinc quake-art/*.png

.PHONY: all run play check check-pal check-region bench clean iso water quake-song
