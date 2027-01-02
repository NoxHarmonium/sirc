# Plays a song written in ERENCE on SIRCAS, through the real bus.
#
#   make run        export the song, link it with the loader and run it; writes erence.wav
#   make check      compare the audio with the expected recording, and with ERENCE's own render of the song

NAME=play
EXTRA_OBJECTS=demo.o
include ../common/sircle.mk
RUN_ARGS=$(SIRCLE_RUN_ARGS) --enable-audio --audio-wav ./erence.wav

all: play.bin

# The song becomes assembly data: the audio memory image and the register writes
# Both are made again every time, as they also depend on ERENCE's source, which cargo tracks and make does not
demo.sasm: demo.erence FORCE
	cargo run ${CARGO_ARGS} --bin sircumspect -- export demo.erence -o demo.sasm

reference.wav: demo.erence FORCE
	cargo run ${CARGO_ARGS} --bin sircumspect -- render demo.erence -o reference.wav --force

run: play.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS}

debug: play.bin rom.bin
	cargo run ${CARGO_ARGS} --no-default-features --bin sirc_vm -- ${RUN_ARGS} --debug

# The recording is the one kept (by its hash), and it is the same music as ERENCE's render
# A looping song never ends, so there would be no recording to check
check: ends run reference.wav
	python3 compare.py erence.wav reference.wav erence.wav.sha256-expected

ends:
	@grep -qx 'loop none' demo.erence || { echo "demo.erence loops: make check needs a song that ends"; exit 1; }

FORCE:

.PHONY: all run debug check ends clean FORCE

clean:
	rm -f play.bin play.o demo.o demo.sasm boot.o rom.o rom.bin erence.wav reference.wav play.bin.dbg
