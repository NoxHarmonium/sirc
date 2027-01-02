# ERENCE

**E**vent **R**ecording, **E**diting, **N**otation and **C**omposition **E**nvironment: a tracker-style terminal editor
for SIRCAS sequences, part of SIRCUMF (the SIRC Unified Music Framework).

You write music in patterns, each a table of rows and six channel columns, arrange them into a song, set up the
instruments, and play it back through the SIRCAS reference model. You export it as SIRC assembly that links into a program, like sirc-tiledit does for graphics.

```bash
cargo run --release -p erence -- song.erence          # edit (starts a new song if the file does not exist)
cargo run --release -p sircumspect -- render song.erence -o out.wav
cargo run --release -p sircumspect -- export song.erence -o out.sasm
```

Rendering and exporting from the command line are SIRCUMSPECT's job (`apps/sircumspect`).

## Using it

Press `?` for the keys of the tab you are on. Patterns, rows and the entries of the order are numbered in hex from 0.

| Key | Pattern tab (F1) |
| --- | --- |
| `z s x d c v g b h n j m` | Notes, one octave from C. `q 2 w 3 e r 5 t 6 y 7 u i 9 o 0 p` is the octave above |
| `1` | Note off (`===`, a `STOP`) |
| `[` `]` | Octave down / up |
| `;` `'` | Current instrument down / up. Typing one in the instrument column selects it too |
| Arrows, Tab, PgUp/PgDn, Home/End | Move. Left and right step through the note, instrument and fine-pitch fields |
| Digits | In the instrument field, hex; in the fine field, decimal (`-` makes it negative) |
| Delete or Backspace | Clear the field |
| Insert, Ctrl-D, Ctrl-A | Insert a row, delete a row, append 16 rows |
| Ctrl-P | Double the pattern: append a copy of every row |
| `<` `>` | Previous / next pattern |
| Ctrl-K | Copy the pattern to a new one, played after it |
| Ctrl-G | Fill the channel with a Euclidean rhythm |
| F9 | Play this pattern round |
| `l` | Loop the song back to this row (press again to remove the loop) |
| `\` and `/` | Mute / solo the channel |
| Space, F5, F6, F7 or Esc | Play, play from the top, play from the cursor, stop |
| F8 | Play on the chip's sequencers, from the top |
| Ctrl-R | Import notes from a MIDI file |

## Patterns and the song

A song is a set of patterns and the order they are played in. To build one, write a pattern, press Ctrl-K to copy it, and
change the copy: the original stays as it was. F4 is the order:

| Key | Arrange tab (F4) |
| --- | --- |
| Up, Down | Select an entry. F1 shows its pattern, and so does Enter |
| Left, Right | Change which pattern the entry plays |
| `a` or Insert | Reuse the pattern after this entry: editing it changes both |
| `k` | Make an independent copy of the pattern, played after this entry |
| `n` | Play a new, empty pattern after this entry |
| Delete or Backspace | Take the entry out of the order. The pattern is kept |
| `[` `]` | Move the entry up / down |
| `l` | Loop the song back to this entry (press again to remove the loop) |
| `x` | Delete the patterns that are not in the order, after asking |

F5 plays the song from the top, F6 from the cursor and F9 the pattern on screen by itself. `l` on the pattern tab loops
to a row part way through a pattern.

The SIRCAS sequencer has no patterns, so playing on the chip, rendering and exporting lay the patterns end to end into
one. A pattern played twice takes twice the audio memory. A note with no instrument plays the one last named in the
channel, which may be in an earlier pattern, so name it at the first note of each channel in a pattern. ERENCE does this as you type a note.

## Euclidean rhythms

Ctrl-G spreads a number of hits as evenly as possible over a number of steps (3 hits in 8 steps is `x..x..x.`), one row
to a step, and repeats the cycle down the pattern. Set the hits, steps, rotation, note (the piano keys work), instrument
and whether a note off follows each hit. Enter replaces the notes and instruments of the cursor's channel in this pattern,
asking first if it holds any.

## Instruments

F2 is the instrument editor: choose a generated waveform (sine, saw, square, triangle, pulse, noise, organ) or drum
(kick, snare, hat, open hat, clap), or import a WAV file, and set the envelope, loop and pitch divider. Piano keys audition the instrument. `a` adds an instrument, `k` clones the selected
one, `f` imports a WAV file and Delete or Backspace deletes, after asking. The instrument selected here is the one that
notes are entered with on the pattern tab.

Drums are synthesised one-shots: they play once, sound as designed at C-4 and last longer at lower notes. Only the
instruments that a note uses take up audio memory when a song is rendered or exported, so a program cannot start the
others itself. F3 holds the song settings: tick
length, speed, master volume, the filter, and each channel's volume, pan, filter routing, portamento and modulation.

Ctrl-N starts a new song, Ctrl-S saves, Ctrl-O opens, Ctrl-E exports assembly, Ctrl-W renders a WAV, Ctrl-Q quits. With
unsaved changes, Ctrl-N, Ctrl-O, Ctrl-R and Ctrl-Q ask first: press `y` to go ahead. Deleting an instrument always asks,
as there is no undo. An imported sample is saved relative to the song when it is in the song's directory or below, and as an
absolute path otherwise.

Space, F5 and F6 play with ERENCE's own sequencer: it writes each row's notes to the voices as the row comes round, so
playing starts at once from any row and a looping song goes round for as long as you like.

You can edit while it plays. Notes, rows, the tempo and the loop are followed from the next row. A change of level, pan,
filter, mute or instrument is made with the sound faded out for a few milliseconds. Changing an instrument or a sample
also drops the notes being held, which sound again when next played. A song that stops compiling keeps playing as it
last was, and the bottom line says why. There is about an eighth of a second between a change and hearing it.

F8 compiles the song as it is and lets the chip's sequencers play it, which is what a program that loads the export hears, sample
for sample. The preview is the same music but not the same samples, because the sequencer takes a few memory reads to
reach each note. Listen with F8 before you export: it also shows a tick too short for the sequencers to keep up.

While you edit, the song is compiled in the background, and the line under the status shows the memory it takes or why
it does not compile. It is then played through the chip's sequencers, and says so if they miss a tick.

## Choosing files

Ctrl-O (open), Ctrl-R (import MIDI) and `f` on the instruments tab (import WAV) list the files of the right kind, starting
where the last one was chosen. Enter opens a directory or chooses a file, Left goes up, and `.` shows hidden files. To
type or paste a path, press `/` for one from the root or Tab for one that starts in the directory shown.

## Importing MIDI

Ctrl-R reads a Standard MIDI File and lists its parts, one for each track and MIDI channel with notes. Press 1 to 6
to add the selected part to that channel, or to take it off; 0 takes it off them all. Several parts can share a channel,
which suits a file that splits a section over parts that seldom play together. Set the length limit with Left and Right
(512 rows to start with) and press Enter. The pattern on screen is replaced. `t` chooses between keeping the song's tempo (the default for
a song of more than one pattern or entry) and setting the tick (and for a very slow file the ticks a row) from the file's
first tempo; and the instruments are left as they are: each channel starts on the instrument selected
in the pattern.

Notes are snapped to rows, four to a beat. A channel plays one note at a time, so of notes that start together the
highest is kept, and a note still sounding when the next starts is cut short. The status line says what was lost.

A damaged file may be imported only in part, with no warning, because `midly` stops reading a track at the first thing
it cannot make out. It does the same for one valid thing: a SMPTE offset on frame 29 at 29.97 frames a second.

## How a song becomes SIRCAS code

A row lasts `speed` sequencer ticks, and a tick is `tick` output samples. Each channel column compiles to one
instruction stream: a note on becomes `INST`, `FINE` and `NOTE` (only the ones that changed), a note off is `STOP`, and
empty rows are merged into `WAIT`s (split at the 8191-tick limit). The patterns are compiled as one long table, in
order. A loop ends the stream with a `GOTO` back to the loop
row; without a loop it ends with `END 0`. Patterns are not re-used in the output, because the chip's sequencer has no way to: a
repeated pattern is repeated in audio memory, and the status line shows how much of the 64 KB is used.

At the loop row the compiler forgets which instrument and fine value are selected, so the first note after it states
them again and the loop plays the same on every pass.

An instrument needs a pitch table for its waveform length. Identical tables are shared. The pitch divider (`Pitch div`)
slows an instrument down by a whole factor: 5 makes note A0 sound at 5.5 Hz instead of 27.5 Hz, which is how a
low-frequency modulation source is made. Set a channel to modulate pitch, volume, pan or the filter cutoff on the song
tab to turn it into one.

## Exporting

`sircumspect export` (or Ctrl-E in the editor) writes two tables of 16-bit words, packed two to a `.DQ` slot so they are consecutive words in
memory:

* `:erence_image`: a count, then the audio memory words to copy into the device window at offset `0x8000`.
* `:erence_regs`: a count, then (register offset, value) pairs to write to the device in order. The last writes start
  the sequencers.

`examples/erence` has a loader (`erence_load`) that copies both and a program that waits for the sequences to finish.
`make check` there exports a song, links it, runs it in sirc-vm with `--audio-wav`, and compares what the device played
with ERENCE's own render.

## The song file

Songs are plain text so they diff well. The first line is `ERENCE 1`, then settings (`tick`, `speed`, `master`,
`filter`, `loop`, `channel`, `inst`, `order`), then a `rows` section for each pattern, with one line per row and six cells
separated by `|`. `order` lists patterns by number, from 0, and `loop 2:8` is row 8 of the third entry (`loop 8` is row 8
of the first). A cell
is `note instrument fine`: `C-4 01 +0000`, with dots for an empty field and `===` for a note off. Imported samples are
stored as paths relative to the song file. See `examples/erence/demo.erence`.

## Structure

* `sirc-umf`: `song` (model and file format), `compile` (rows to sequences, audio memory image, render, assembly
  export), `wav` (sample import), plus the SIRCAS model itself.
* `erence`: `app` (state and keys, testable without a terminal), `ui` (ratatui drawing), `preview` (the two ways of playing), `check` (the background compile), `midi` (import, using `midly`), `audio` (cpal playback).

## Limits

* Notes, instrument and fine pitch are the only events. Portamento, volume, pan and the filter are per channel
  settings, not per row; the filter cutoff does not change during a song unless a modulation voice drives it.
* Decimation low-pass filters the sample first, with the same code as SIRCUMSPECT.
* Samples are limited to 65,535 bytes after decimation and share the 64 KB of audio memory with everything else.
* The chip is still a draft; ERENCE follows the reference model, so spec changes will need a matching change here.
