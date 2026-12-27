//! Notes from a Standard MIDI File, to have something to play with in the tracker.
//!
//! A file is read into parts, one for each track and MIDI channel that has notes. Up to six of them
//! are put into ERENCE's channels, one or several to a channel, snapped to rows, four to a beat. Only the notes and the first
//! tempo are taken: instruments, velocity and controllers are left to the song.

use std::collections::{BTreeMap, BTreeSet};

use midly::{MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};
use sirc_umf::song::{note_name, Cell, NoteCell, CHANNELS, MAX_NOTE, MAX_ROWS};
use sirc_umf::OUTPUT_RATE_HZ;

const ROWS_PER_BEAT: u64 = 4;
/// The MIDI note that is SIRCAS note 0, A0.
const LOWEST_KEY: u8 = 21;
/// Microseconds to a beat in a file that does not say: 120 beats a minute.
const DEFAULT_TEMPO: u32 = 500_000;

#[derive(Clone, Copy, Debug)]
struct Note {
    start: u64,
    end: u64,
    key: u8,
}

/// The notes of one MIDI channel in one track.
pub struct Part {
    pub name: String,
    /// MIDI channel, from 1.
    pub channel: u8,
    notes: Vec<Note>,
}

impl Part {
    #[must_use]
    pub fn describe(&self) -> String {
        let name = |key: u8| note_name(key.saturating_sub(LOWEST_KEY).min(MAX_NOTE));
        let low = self.notes.iter().map(|n| n.key).min().unwrap_or(0);
        let high = self.notes.iter().map(|n| n.key).max().unwrap_or(0);
        format!(
            "{:<20.20} ch {:>2}  {:>5} notes  {}..{}",
            self.name,
            self.channel,
            self.notes.len(),
            name(low),
            name(high)
        )
    }
}

pub struct MidiFile {
    pub parts: Vec<Part>,
    ticks_per_beat: u64,
    tempo: u32,
    tempo_changes: usize,
}

/// What was made of a file, and what was lost on the way.
pub struct Imported {
    pub rows: Vec<[Cell; CHANNELS]>,
    /// Samples to a sequencer tick and ticks to a row, for the file's first tempo.
    pub tick: u16,
    pub speed: u16,
    /// The song's ticks to a row had to be changed to reach the tempo.
    pub speed_changed: bool,
    /// The tempo could not be matched to within one part in a hundred.
    pub tempo_approximated: bool,
    pub notes: usize,
    pub chord: usize,
    pub out_of_range: usize,
    pub past_limit: usize,
    /// Notes still sounding where the length limit cut them off.
    pub held_past_limit: usize,
    pub moved: usize,
    pub cut_short: usize,
    pub tempo_changes: usize,
}

impl Imported {
    #[must_use]
    pub fn summary(&self) -> String {
        let mut text = format!(
            "Imported {} notes into {} rows",
            self.notes,
            self.rows.len()
        );
        for (count, what) in [
            (self.chord, "dropped where notes start together"),
            (self.out_of_range, "out of range"),
            (self.past_limit, "past the length limit"),
            (self.held_past_limit, "held past the length limit"),
            (self.cut_short, "cut short by the next"),
            (self.moved, "moved to the row grid"),
            (self.tempo_changes, "tempo changes ignored"),
        ] {
            if count > 0 {
                text.push_str(&format!("; {count} {what}"));
            }
        }
        if self.speed_changed {
            text.push_str(&format!(
                "; ticks a row set to {} for the tempo",
                self.speed
            ));
        }
        if self.tempo_approximated {
            text.push_str("; the tempo could only be approximated");
        }
        text
    }
}

impl MidiFile {
    /// The file's first tempo, in beats per minute.
    #[must_use]
    pub fn bpm(&self) -> f64 {
        60e6 / f64::from(self.tempo)
    }

    /// # Errors
    /// Fails if the data is not a MIDI file, if it counts time in frames rather than beats, or if
    /// no notes can be read from it. A track is read only as far as midly can make it out, so a
    /// damaged one gives the notes before the damage, without an error.
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        let smf = Smf::parse(data).map_err(|e| format!("cannot read this MIDI file: {e}"))?;
        let Timing::Metrical(ticks) = smf.header.timing else {
            return Err("this MIDI file times its notes in frames, not beats".into());
        };
        let mut parts = Vec::new();
        let mut tempos = Vec::new();
        for (index, track) in smf.tracks.iter().enumerate() {
            let mut name = format!("Track {}", index + 1);
            let mut now = 0u64;
            let mut held = BTreeMap::<(u8, u8), u64>::new();
            let mut notes = BTreeMap::<u8, Vec<Note>>::new();
            for event in track {
                now += u64::from(event.delta.as_int());
                match event.kind {
                    TrackEventKind::Meta(MetaMessage::TrackName(text)) => {
                        name = String::from_utf8_lossy(text)
                            .chars()
                            .filter(|c| !c.is_control())
                            .collect();
                    }
                    TrackEventKind::Meta(MetaMessage::Tempo(t)) => tempos.push((now, t.as_int())),
                    TrackEventKind::Midi { channel, message } => {
                        let channel = channel.as_int();
                        let (key, on) = match message {
                            MidiMessage::NoteOn { key, vel } => (key.as_int(), vel.as_int() > 0),
                            MidiMessage::NoteOff { key, .. } => (key.as_int(), false),
                            _ => continue,
                        };
                        // A note on for a key that is down ends the one before it.
                        if let Some(start) = held.remove(&(channel, key)) {
                            notes.entry(channel).or_default().push(Note {
                                start,
                                end: now,
                                key,
                            });
                        }
                        if on {
                            held.insert((channel, key), now);
                        }
                    }
                    _ => {}
                }
            }
            for ((channel, key), start) in held {
                notes.entry(channel).or_default().push(Note {
                    start,
                    end: now,
                    key,
                });
            }
            for (channel, notes) in notes {
                parts.push(Part {
                    name: name.clone(),
                    channel: channel + 1,
                    notes,
                });
            }
        }
        if parts.is_empty() {
            return Err("there are no notes in this MIDI file".into());
        }
        tempos.sort_by_key(|&(at, _)| at);
        let tempo = tempos.first().map_or(DEFAULT_TEMPO, |&(_, t)| t);
        Ok(Self {
            parts,
            ticks_per_beat: u64::from(ticks.as_int()).max(1),
            tempo,
            tempo_changes: tempos.windows(2).filter(|w| w[0].1 != w[1].1).count(),
        })
    }

    /// The nearest row to a time, and whether it was on it.
    fn row(&self, time: u64) -> (usize, bool) {
        let scaled = time * ROWS_PER_BEAT;
        let row = (scaled + self.ticks_per_beat / 2) / self.ticks_per_beat;
        (
            usize::try_from(row).unwrap_or(usize::MAX),
            scaled.is_multiple_of(self.ticks_per_beat),
        )
    }

    /// Puts the parts `assign` lists for each channel, merged, into a pattern of at most `max_rows` rows, on
    /// `instrument`, for a song of `speed` ticks to a row, which is raised if the tempo is too
    /// slow for it.
    #[must_use]
    pub fn import(
        &self,
        assign: &[BTreeSet<usize>; CHANNELS],
        max_rows: usize,
        instrument: u8,
        speed: u16,
    ) -> Imported {
        let max_rows = max_rows.clamp(1, MAX_ROWS);
        let row_frames = f64::from(self.tempo) / 1e6 / ROWS_PER_BEAT as f64 * OUTPUT_RATE_HZ;
        // A tick holds 65,535 samples at most, so a slow tempo needs more ticks to the row.
        let fewest = (row_frames / f64::from(u16::MAX)).ceil() as u16;
        let new_speed = speed.max(fewest).max(1);
        let tick = (row_frames / f64::from(new_speed))
            .round()
            .clamp(1.0, f64::from(u16::MAX)) as u16;
        let reached = f64::from(tick) * f64::from(new_speed);
        let mut out = Imported {
            rows: vec![[Cell::default(); CHANNELS]; max_rows],
            tick,
            speed: new_speed,
            speed_changed: new_speed != speed,
            tempo_approximated: (reached - row_frames).abs() > row_frames / 100.0,
            notes: 0,
            chord: 0,
            out_of_range: 0,
            past_limit: 0,
            held_past_limit: 0,
            moved: 0,
            cut_short: 0,
            tempo_changes: self.tempo_changes,
        };
        let mut length = 0;
        for (channel, parts) in assign.iter().enumerate() {
            // A channel plays one note at a time: of those starting on a row, the highest.
            let mut by_row = BTreeMap::<usize, (u8, usize, bool)>::new();
            let merged = parts.iter().filter_map(|&p| self.parts.get(p));
            for note in merged.flat_map(|part| &part.notes) {
                let Some(pitch) = note.key.checked_sub(LOWEST_KEY).filter(|&n| n <= MAX_NOTE)
                else {
                    out.out_of_range += 1;
                    continue;
                };
                let (start, exact) = self.row(note.start);
                if start >= max_rows {
                    out.past_limit += 1;
                    continue;
                }
                let end = self.row(note.end).0.max(start + 1);
                let here = (pitch, end, exact);
                match by_row.get_mut(&start) {
                    Some(there) => {
                        out.chord += 1;
                        if pitch > there.0 {
                            *there = here;
                        }
                    }
                    None => {
                        by_row.insert(start, here);
                    }
                }
            }
            let mut notes = by_row.into_iter().peekable();
            let mut first = true;
            while let Some((start, (pitch, end, exact))) = notes.next() {
                let cell = &mut out.rows[start][channel];
                cell.note = NoteCell::On(pitch);
                cell.inst = first.then_some(instrument);
                first = false;
                out.notes += 1;
                out.moved += usize::from(!exact);
                length = length.max(start + 1);
                match notes.peek() {
                    Some(&(next, _)) if next <= end => out.cut_short += usize::from(next < end),
                    _ if end < max_rows => {
                        out.rows[end][channel].note = NoteCell::Off;
                        length = length.max(end + 1);
                    }
                    // It fills the pattern, with no row left for its end.
                    _ => {
                        length = max_rows;
                        out.held_past_limit += usize::from(end > max_rows);
                    }
                }
            }
        }
        // Whole bars of sixteen rows.
        out.rows
            .truncate(length.max(1).next_multiple_of(16).min(max_rows));
        out
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use midly::{Format, Header, TrackEvent};

    const BEAT: u32 = 96;

    /// A file of one track for each list of (start, length, channel, key), in MIDI ticks, the
    /// first also setting the tempo.
    pub fn file(tempo: u32, tracks: &[&[(u32, u32, u8, u8)]]) -> Vec<u8> {
        let mut smf = Smf::new(Header::new(
            Format::Parallel,
            Timing::Metrical((BEAT as u16).into()),
        ));
        for (index, notes) in tracks.iter().enumerate() {
            let mut events = Vec::new();
            for &(start, length, channel, key) in *notes {
                let message = |vel: u8| TrackEventKind::Midi {
                    channel: channel.into(),
                    message: MidiMessage::NoteOn {
                        key: key.into(),
                        vel: vel.into(),
                    },
                };
                events.push((start, 1, message(90)));
                events.push((start + length, 0, message(0)));
            }
            if index == 0 {
                events.push((0, 0, TrackEventKind::Meta(MetaMessage::Tempo(tempo.into()))));
            }
            // Ends before starts at the same time.
            events.sort_by_key(|&(at, on, _)| (at, on));
            let mut last = 0;
            smf.tracks.push(
                events
                    .into_iter()
                    .map(|(at, _, kind)| {
                        let delta = (at - last).into();
                        last = at;
                        TrackEvent { delta, kind }
                    })
                    .collect(),
            );
        }
        let mut out = Vec::new();
        smf.write_std(&mut out).unwrap();
        out
    }

    fn one(channel: usize, part: usize) -> [BTreeSet<usize>; CHANNELS] {
        let mut assign: [BTreeSet<usize>; CHANNELS] = Default::default();
        assign[channel].insert(part);
        assign
    }

    /// The rows of a channel that hold something, as (row, note).
    fn notes(imported: &Imported, channel: usize) -> Vec<(usize, NoteCell)> {
        imported
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row[channel].note != NoteCell::None)
            .map(|(r, row)| (r, row[channel].note))
            .collect()
    }

    #[test]
    fn a_part_is_a_channel_of_a_track() {
        let data = file(
            DEFAULT_TEMPO,
            &[&[(0, 96, 0, 60), (0, 96, 9, 36)], &[(96, 96, 0, 72)]],
        );
        let midi = MidiFile::parse(&data).unwrap();
        let parts: Vec<_> = midi
            .parts
            .iter()
            .map(|p| (&p.name[..], p.channel))
            .collect();
        assert_eq!(parts, [("Track 1", 1), ("Track 1", 10), ("Track 2", 1)]);
        assert!(midi.parts[0].describe().ends_with("1 notes  C-4..C-4"));
    }

    #[test]
    fn notes_land_on_rows_with_their_ends_and_the_tempo_sets_the_tick() {
        // Middle C for a beat, a gap of a beat, then the C above for half a beat.
        let data = file(600_000, &[&[(0, 96, 0, 60), (192, 48, 0, 72)]]);
        let imported = MidiFile::parse(&data)
            .unwrap()
            .import(&one(2, 0), 512, 3, 6);
        assert_eq!(
            notes(&imported, 2),
            [
                (0, NoteCell::On(39)),
                (4, NoteCell::Off),
                (8, NoteCell::On(51)),
                (10, NoteCell::Off)
            ]
        );
        assert_eq!(imported.rows[0][2].inst, Some(3));
        assert_eq!(imported.rows[8][2].inst, None);
        assert_eq!(imported.rows.len(), 16);
        // 100 beats a minute: 150 ms a row, over 6 ticks.
        assert_eq!(imported.tick, 799);
        assert_eq!(imported.summary(), "Imported 2 notes into 16 rows");
    }

    #[test]
    fn parts_that_share_a_channel_are_merged_in_time_order() {
        let data = file(
            DEFAULT_TEMPO,
            &[
                // Takes turns with the second part, then starts a note with it.
                &[(0, 96, 0, 60), (192, 96, 0, 62), (384, 96, 0, 64)],
                &[(96, 96, 0, 72), (384, 96, 0, 76)],
            ],
        );
        let midi = MidiFile::parse(&data).unwrap();
        let mut assign = one(0, 0);
        assign[0].insert(1);
        let imported = midi.import(&assign, 512, 0, 6);
        assert_eq!(
            notes(&imported, 0),
            [
                (0, NoteCell::On(39)),
                (4, NoteCell::On(51)),
                (8, NoteCell::On(41)),
                (12, NoteCell::Off),
                (16, NoteCell::On(55)),
                (20, NoteCell::Off)
            ]
        );
        // One instrument change for the channel, not one for each part.
        assert_eq!(imported.rows[4][0].inst, None);
        assert_eq!((imported.notes, imported.chord), (4, 1));
    }

    #[test]
    fn what_a_channel_cannot_hold_is_counted() {
        let data = file(
            DEFAULT_TEMPO,
            &[&[
                (0, 192, 0, 60),
                (0, 192, 0, 67),
                // Off the grid, and cuts the chord short.
                (100, 24, 0, 62),
                // Below A0.
                (200, 24, 0, 12),
                (96 * 100, 96, 0, 60),
            ]],
        );
        let imported = MidiFile::parse(&data).unwrap().import(&one(0, 0), 32, 0, 6);
        assert_eq!(
            notes(&imported, 0),
            [
                (0, NoteCell::On(46)),
                (4, NoteCell::On(41)),
                (5, NoteCell::Off)
            ]
        );
        assert_eq!(
            (
                imported.chord,
                imported.cut_short,
                imported.moved,
                imported.out_of_range,
                imported.past_limit
            ),
            (1, 1, 1, 1, 1)
        );
    }

    #[test]
    fn a_long_note_makes_the_pattern_as_long_as_it_is_held() {
        let import = |beats: u32| {
            let data = file(DEFAULT_TEMPO, &[&[(0, 96 * beats, 0, 60)]]);
            MidiFile::parse(&data)
                .unwrap()
                .import(&one(0, 0), 512, 0, 6)
        };
        // Ending inside the limit, exactly on it, and past it.
        for (beats, rows, held) in [(100, 416, 0), (128, 512, 0), (256, 512, 1)] {
            let imported = import(beats);
            assert_eq!(
                (imported.rows.len(), imported.held_past_limit),
                (rows, held),
                "{beats} beats"
            );
        }
        assert!(import(256)
            .summary()
            .contains("1 held past the length limit"));
    }

    /// midly's `strict` feature refuses this, which is one reason it is off.
    #[test]
    fn a_port_number_above_127_does_not_stop_the_file_loading() {
        let mut data = file(DEFAULT_TEMPO, &[&[(0, 96, 0, 60)]]);
        // First in the track, whose length grows to match.
        let body = data.windows(4).position(|w| w == b"MTrk").unwrap() + 8;
        data.splice(body..body, [0x00, 0xFF, 0x21, 0x01, 0xFF]);
        let length = u32::try_from(data.len() - body).unwrap();
        data[body - 4..body].copy_from_slice(&length.to_be_bytes());
        assert_eq!(MidiFile::parse(&data).unwrap().parts[0].notes.len(), 1);
    }

    #[test]
    fn a_slow_tempo_takes_more_ticks_and_one_too_fast_is_reported() {
        let import = |tempo: u32, speed: u16| {
            let data = file(tempo, &[&[(0, 96, 0, 60)]]);
            MidiFile::parse(&data)
                .unwrap()
                .import(&one(0, 0), 512, 0, speed)
        };
        // The slowest a file can ask for: 134,052 samples to a row.
        let slow = import(0x00FF_FFFF, 1);
        assert_eq!((slow.speed, slow.tick), (3, 44_684));
        assert!(!slow.tempo_approximated);
        assert!(slow.summary().contains("ticks a row set to 3"));
        let fast = import(100, 6);
        assert!(fast.tempo_approximated);
        assert!(fast.summary().contains("only be approximated"));
    }

    #[test]
    fn each_change_of_tempo_is_counted() {
        let mut smf = Smf::new(Header::new(
            Format::SingleTrack,
            Timing::Metrical((BEAT as u16).into()),
        ));
        let event = |kind| TrackEvent {
            delta: BEAT.into(),
            kind,
        };
        let tempo = |t: u32| event(TrackEventKind::Meta(MetaMessage::Tempo(t.into())));
        let note = event(TrackEventKind::Midi {
            channel: 0.into(),
            message: MidiMessage::NoteOn {
                key: 60.into(),
                vel: 90.into(),
            },
        });
        smf.tracks.push(vec![
            tempo(500_000),
            tempo(600_000),
            tempo(600_000),
            tempo(500_000),
            note,
        ]);
        let mut data = Vec::new();
        smf.write_std(&mut data).unwrap();
        assert_eq!(MidiFile::parse(&data).unwrap().tempo_changes, 2);
    }

    #[test]
    fn files_that_cannot_be_used_say_why() {
        let error = |data: &[u8]| MidiFile::parse(data).err().unwrap();
        assert!(error(b"not music").starts_with("cannot read this MIDI file"));
        assert!(error(&file(DEFAULT_TEMPO, &[&[]])).contains("no notes"));
    }
}
