//! The instruments screen: the list and each instrument's fields.

use crossterm::event::KeyEvent;
use sirc_umf::song::{Instrument, Source, WaveKind, MAX_INSTRUMENTS, MAX_NOTE};

use super::keys::{instrument_action, InstrumentAction};
use super::*;

impl App {
    /// Field list for the selected instrument: (label, value).
    #[must_use]
    pub fn instrument_fields(&self) -> Vec<(&'static str, String)> {
        let Some(i) = self.song.instruments.get(self.inst_sel) else {
            return Vec::new();
        };
        let mut f = vec![("Name", i.name.clone())];
        match &i.source {
            Source::Wave {
                kind,
                len,
                amp,
                duty,
            } => {
                let sound = kind.label().to_lowercase();
                if kind.is_drum() {
                    let bytes = i.pcm().len();
                    let ms = bytes as f64 * 1000.0 * f64::from(i.div.max(1))
                        / sirc_umf::drum::rate(*kind);
                    f.push(("Source", "built-in drum".into()));
                    f.push(("Sound", sound));
                    f.push(("Playback", "one-shot".into()));
                    f.push(("Duration", format!("{ms:.0} ms at C-4")));
                    f.push(("Memory", format!("{bytes} bytes if used")));
                } else {
                    f.push(("Source", "waveform".into()));
                    f.push(("Wave", sound));
                    f.push(("Length", format!("{len} bytes")));
                }
                f.push(("Amplitude", amp.to_string()));
                if *kind == WaveKind::Pulse {
                    f.push(("Duty", format!("{duty} %")));
                }
            }
            Source::Sample {
                path,
                root,
                decimate,
                data,
                rate,
            } => {
                f.push(("Source", "sample".into()));
                f.push(("File", path.clone()));
                f.push(("Data", format!("{} bytes at {rate:.0} Hz", data.len())));
                f.push(("Root note", sirc_umf::song::note_name(*root)));
                f.push(("Decimate", format!("1/{decimate}")));
                f.push(("Loop", if i.loop_en { "on" } else { "off" }.into()));
                f.push(("Loop start", i.loop_start.to_string()));
            }
        }
        f.push(("Pitch div", i.div.to_string()));
        f.push(("Attack", i.adsr[0].to_string()));
        f.push(("Decay", i.adsr[1].to_string()));
        f.push(("Sustain", i.adsr[2].to_string()));
        f.push(("Release", i.adsr[3].to_string()));
        f
    }

    pub(super) fn instrument_key(&mut self, key: KeyEvent) -> Option<Effect> {
        let effect = instrument_action(key).and_then(|action| self.apply_instrument(action));
        // The instrument on this screen is the one that notes are entered with.
        self.cur_inst = self.inst_sel as u8;
        // The list of fields depends on the instrument, so the cursor may now be past its end.
        let fields = self.instrument_fields().len();
        self.inst_field = self.inst_field.min(fields.saturating_sub(1));
        effect
    }

    fn apply_instrument(&mut self, action: InstrumentAction) -> Option<Effect> {
        use InstrumentAction as A;
        let n = self.song.instruments.len();
        match action {
            A::PreviousInstrument => self.inst_sel = self.inst_sel.saturating_sub(1),
            A::NextInstrument => self.inst_sel = (self.inst_sel + 1).min(n.saturating_sub(1)),
            A::PreviousField => self.inst_field = self.inst_field.saturating_sub(1),
            A::NextField => {
                let fields = self.instrument_fields().len();
                self.inst_field = (self.inst_field + 1).min(fields.saturating_sub(1));
            }
            A::Adjust { direction, big } => return self.adjust_instrument(direction, big),
            A::Edit => return self.edit_instrument_field(),
            A::NewInstrument => self.new_instrument(),
            A::CopyInstrument => self.copy_instrument(),
            A::ImportSample => return Some(Effect::Browse(PromptKind::ImportSample)),
            A::DeleteInstrument => self.ask_to_delete_instrument(),
            A::Audition(semitone) => {
                let note = i32::from(self.octave) * 12 - 9 + semitone;
                if (0..=i32::from(MAX_NOTE)).contains(&note) {
                    return Some(Effect::Audition {
                        instrument: self.inst_sel,
                        note: note as u8,
                        over_song: true,
                    });
                }
            }
            A::OctaveDown => self.octave = self.octave.saturating_sub(1).max(1),
            A::OctaveUp => self.octave = (self.octave + 1).min(9),
        }
        None
    }

    fn edit_instrument_field(&mut self) -> Option<Effect> {
        let fields = self.instrument_fields();
        let label = fields.get(self.inst_field).map_or("", |f| f.0);
        match label {
            "Name" => {
                let name = self.song.instruments[self.inst_sel].name.clone();
                self.open_prompt(PromptKind::InstName, name);
            }
            "File" => return Some(Effect::Browse(PromptKind::ImportSample)),
            _ => {}
        }
        None
    }

    fn new_instrument(&mut self) {
        let n = self.song.instruments.len();
        if n < MAX_INSTRUMENTS {
            self.song
                .instruments
                .push(Instrument::wave(WaveKind::Sine.label(), WaveKind::Sine));
            self.inst_sel = n;
            self.inst_field = 0;
            self.touch();
        }
    }

    fn copy_instrument(&mut self) {
        let n = self.song.instruments.len();
        if (1..MAX_INSTRUMENTS).contains(&n) {
            let mut copy = self.song.instruments[self.inst_sel].clone();
            copy.name.push_str(" copy");
            self.song.instruments.push(copy);
            self.inst_sel = n;
            self.touch();
        }
    }

    fn ask_to_delete_instrument(&mut self) {
        if self.song.instruments.len() <= 1 {
            self.fail("A song needs at least one instrument");
            return;
        }
        let name = &self.song.instruments[self.inst_sel].name;
        let question = format!("Delete {name}? There is no undo: press y to delete it");
        self.armed = Some(Confirm::DeleteInstrument);
        self.fail(question);
    }

    /// Deletes the selected instrument. There must be another one.
    pub(super) fn delete_instrument(&mut self) {
        let n = self.song.instruments.len();
        let gone = self.inst_sel as u8;
        self.song.instruments.remove(self.inst_sel);
        for row in self.song.patterns.iter_mut().flatten() {
            for cell in row.iter_mut() {
                cell.inst = match cell.inst {
                    Some(i) if i == gone => None,
                    Some(i) if i > gone => Some(i - 1),
                    other => other,
                };
            }
        }
        self.inst_sel = self.inst_sel.min(n - 2);
        self.cur_inst = self.inst_sel as u8;
        self.touch();
        self.info("Instrument deleted; notes that used it now use the previous instrument");
        // The instrument now selected may have fewer fields.
        let fields = self.instrument_fields().len();
        self.inst_field = self.inst_field.min(fields.saturating_sub(1));
    }

    fn adjust_instrument(&mut self, dir: i64, big: bool) -> Option<Effect> {
        let step = if big { 10 } else { 1 };
        let delta = dir * step;
        let label = match self.instrument_fields().get(self.inst_field) {
            Some((l, _)) => *l,
            None => return None,
        };
        let inst = self.song.instruments.get_mut(self.inst_sel)?;
        let byte = |v: u8| clamp_add(i64::from(v), delta, 0, 255) as u8;
        let mut effect = None;
        match label {
            "Source" => {
                if matches!(inst.source, Source::Sample { .. }) {
                    *inst = Instrument {
                        name: inst.name.clone(),
                        ..Instrument::wave("", WaveKind::Sine)
                    };
                } else {
                    return Some(Effect::Browse(PromptKind::ImportSample));
                }
            }
            "Wave" | "Sound" => {
                if let Source::Wave { kind, .. } = inst.source {
                    inst.set_wave(if dir > 0 { kind.next() } else { kind.prev() });
                }
            }
            "Length" => {
                if let Source::Wave { len, .. } = &mut inst.source {
                    // Powers of two from 8 to 8192, plus the in-between steps with Shift.
                    *len = if big {
                        clamp_add(i64::from(*len), dir * 8, 8, 8192) as u16
                    } else if dir > 0 {
                        (*len).saturating_mul(2).min(8192)
                    } else {
                        (*len / 2).max(8)
                    };
                }
            }
            "Amplitude" => {
                if let Source::Wave { amp, .. } = &mut inst.source {
                    *amp = clamp_add(i64::from(*amp), delta, 1, 127) as u8;
                }
            }
            "Duty" => {
                if let Source::Wave { duty, .. } = &mut inst.source {
                    *duty = clamp_add(i64::from(*duty), delta, 1, 99) as u8;
                }
            }
            "Root note" => {
                if let Source::Sample { root, .. } = &mut inst.source {
                    *root =
                        clamp_add(i64::from(*root), dir * if big { 12 } else { 1 }, 0, 119) as u8;
                }
            }
            "Decimate" => {
                if let Source::Sample { decimate, .. } = &mut inst.source {
                    *decimate = clamp_add(i64::from(*decimate), dir, 1, 32) as u8;
                }
                effect = Some(Effect::ReloadSample);
            }
            "Pitch div" => inst.div = clamp_add(i64::from(inst.div), delta, 1, 64) as u8,
            "Loop" => inst.loop_en = !inst.loop_en,
            "Loop start" => {
                let max = match &inst.source {
                    Source::Sample { data, .. } => data.len().saturating_sub(1) as i64,
                    Source::Wave { .. } => 0,
                };
                inst.loop_start = clamp_add(i64::from(inst.loop_start), delta * 16, 0, max) as u16;
            }
            "Attack" => inst.adsr[0] = byte(inst.adsr[0]),
            "Decay" => inst.adsr[1] = byte(inst.adsr[1]),
            "Sustain" => inst.adsr[2] = byte(inst.adsr[2]),
            "Release" => inst.adsr[3] = byte(inst.adsr[3]),
            _ => return None,
        }
        self.touch();
        effect
    }
}
