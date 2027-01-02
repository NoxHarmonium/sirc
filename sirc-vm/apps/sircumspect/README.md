# SIRCUMSPECT

**SIRC** **U**nified **M**usic **S**ample **P**rocessing, **E**diting and **C**onversion **T**ool: turns recorded
sounds and ERENCE songs into data for SIRCAS. It is the command line of SIRCUMF, beside the ERENCE editor (`apps/erence`).
Pictures are SIRCULATE's job.

```bash
cargo run -p sircumspect -- build sounds.toml    # writes sounds.sasm and sounds.sinc beside it
```

`--out-dir`, `--force` and `--quiet` work as they do for SIRCULATE: only files SIRCUMSPECT wrote are replaced.

## Songs

```bash
cargo run -p sircumspect -- export song.erence    # writes song.sasm
cargo run -p sircumspect -- render song.erence    # writes song.wav
```

`-o` names another output. `export` only replaces an earlier export, and `render` only an earlier render (marked as
such inside the file); `--force` overrides. Neither ever writes over the song or a sample it uses. The export's
tables are described in the ERENCE README.

## The manifest

```toml
[[bank]]
name = "effects"
rate = 16000                          # samples a second; each file's own rate if left out
fade = 2                              # milliseconds faded in and out (the default); 0 for none
normalise = true                      # make each sound as loud as 8 bits allow (the default)
sounds = ["jump.wav", "coin.wav"]
```

WAV files may be 8, 16, 24 or 32 bit, or 32-bit float. Channels are mixed to mono, and
a lower `rate` filters out the notes it cannot hold. A sound may be up to 65,535
samples, and a bank up to the 65,536 bytes of audio memory.

## Output and playing a sound

`<bank>_samples` holds the bank's bytes, two a word; copy `<BANK>_SAMPLES_WORDS` words into audio memory (the
window at offset `0x8000`). Each sound has `<SOUND>_OFFSET` and `<SOUND>_LENGTH` in bytes, and `<SOUND>_STEP_HI` and
`_STEP_LO`, which play it at its rate on an NTSC console.

To play one on an effect channel (SIRCAS manual, Effect Channels), enable the chip (`0x8000` to `CONFIG` at
`0x0000`), set `MASTER_VOL` (`0x0007`), and write to the registers from `0x0070`:
`SFX_SAMPLE_START` (the bank's byte offset in audio memory, which is twice the word it was copied to, plus
`<SOUND>_OFFSET`), `SFX_SAMPLE_LENGTH`, `SFX_STEP_HI`, `SFX_STEP_LO`, `SFX_VOLUME_PAN`, then `0x8000` to
`SFX_COMMAND`.
