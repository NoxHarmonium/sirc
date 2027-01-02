# erence

A song written in ERENCE, the tracker-style editor for SIRCAS (`sirc-vm/apps/erence`), played by a program on SIRCLE.

```bash
make check     # export the song, link it with the loader, run it, and check what the chip played
make run       # the same, without the checks; writes erence.wav
```

How it fits together:

1. `demo.erence` is the song: six channels of rows (a lead, a bass, a hat, a kick and a vibrato source). Open it in
   the editor with `cargo run --release -p erence -- demo.erence`, change it, and save it.
2. `sircumspect export demo.erence -o demo.sasm` turns it into assembly data: `erence_image` (the chip's memory: instruments,
   pitch tables, sample data and one sequence per channel), `erence_regs` (the register writes that set the chip up and,
   last, start the sequencers) and `erence_done_mask` (the `SEQ_DONE` bits set when the song has played to its end).
3. `play.sasm` is the program. It copies the image into the chip's memory window (`0x0080_8000`), makes the register
   writes, waits for every sequence to reach its `END`, lets the last notes ring out and asks the VM to exit. It is
   linked with `demo.o` and the shared start-up code.

To use a song in your own program, export it, link the `.o` and call a loader like `erence_load` in `play.sasm`. The
song must not loop if you wait for it to end; a looping song exports a done mask of 0, and `play.sasm` leaves it
playing forever (stop `make run` with Ctrl-C; `make check` refuses it). A note that is held is still sounding when the
program exits, so end your song with note-offs.

`make check` compares the run's WAV with the hash kept in `erence.wav.sha256-expected` and with ERENCE's own render of
the song (the same music, to within the phase of the sequencer tick: the CPU starts the chip at some clock).

## Hearing it

The WAV is the chip's output (`--audio-wav erence.wav`): open it in any player. To hear it as it runs, the VM can play
SIRCAS on the sound output with `--play-audio`, which needs `--enable-video` as well, because the window paces the
simulation in real time:

```bash
cargo run --release --manifest-path=../../sirc-vm/Cargo.toml --bin sirc_vm -- \
    --rom ./rom.bin --cartridge ./play.bin --dev-devices --enable-audio --enable-video --play-audio
```
