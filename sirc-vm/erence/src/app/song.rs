//! The song screen: its settings and the modulator of each channel.

use crossterm::event::KeyEvent;
use sirc_umf::core::moddest;
use sirc_umf::song::ModRoute;

use super::keys::{song_action, SongAction};
use super::*;

impl App {
    /// Field list for the song tab: (group, label, value).
    #[must_use]
    pub fn song_fields(&self) -> Vec<(String, String, String)> {
        let s = &self.song;
        let mut f: Vec<(String, String, String)> = vec![
            ("Song".into(), "Title".into(), s.title.clone()),
            (
                "Song".into(),
                "Tick".into(),
                format!("{} samples ({:.2} ms)", s.tick, s.tick_ms()),
            ),
            (
                "Song".into(),
                "Speed".into(),
                format!("{} ticks per row ({:.0} BPM)", s.speed, s.bpm()),
            ),
            (
                "Song".into(),
                "Master volume".into(),
                s.master_vol.to_string(),
            ),
            (
                "Filter".into(),
                "Mode".into(),
                ["low-pass", "band-pass", "high-pass", "low-pass (3)"]
                    [usize::from(s.filter.mode & 3)]
                .into(),
            ),
            (
                "Filter".into(),
                "Cutoff".into(),
                format!(
                    "{} ({:.0} Hz)",
                    s.filter.cutoff,
                    sirc_umf::filter::cutoff_hz(s.filter.cutoff)
                ),
            ),
            (
                "Filter".into(),
                "Resonance".into(),
                s.filter.resonance.to_string(),
            ),
            (
                "Filter".into(),
                "Volume".into(),
                s.filter.volume.to_string(),
            ),
            ("Filter".into(), "Pan".into(), s.filter.pan.to_string()),
        ];
        for (c, ch) in s.channels.iter().enumerate() {
            let g = format!("Channel {}", c + 1);
            f.push((g.clone(), "Volume".into(), ch.volume.to_string()));
            f.push((g.clone(), "Pan".into(), ch.pan.to_string()));
            f.push((
                g.clone(),
                "Through filter".into(),
                if ch.filter { "yes" } else { "no" }.into(),
            ));
            f.push((
                g.clone(),
                "Portamento".into(),
                if ch.porta == 0 {
                    "off".into()
                } else {
                    format!("{} units / 2 ms", ch.porta)
                },
            ));
            match ch.modulator {
                None => f.push((
                    g.clone(),
                    "Modulates".into(),
                    "nothing (audio voice)".into(),
                )),
                Some(m) => {
                    f.push((g.clone(), "Modulates".into(), dest_name(m.dest).into()));
                    f.push((g.clone(), "Target voice".into(), (m.target + 1).to_string()));
                    f.push((g.clone(), "Depth shift".into(), m.shift.to_string()));
                    f.push((
                        g.clone(),
                        "Invert".into(),
                        if m.invert { "yes" } else { "no" }.into(),
                    ));
                }
            }
        }
        f
    }

    pub(super) fn song_key(&mut self, key: KeyEvent) {
        if let Some(action) = song_action(key) {
            self.apply_song(action);
        }
        // Turning a modulator off takes its fields away, so the cursor may now be past the end.
        let n = self.song_fields().len();
        self.song_field = self.song_field.min(n - 1);
    }

    fn apply_song(&mut self, action: SongAction) {
        use SongAction as A;
        match action {
            A::MoveFields(delta) => {
                let last = self.song_fields().len() as i64 - 1;
                self.song_field = clamp_add(self.song_field as i64, delta, 0, last) as usize;
            }
            A::Adjust { direction, big } => self.adjust_song(direction, big),
            A::Edit => {
                if self.song_fields()[self.song_field].1 == "Title" {
                    let t = self.song.title.clone();
                    self.open_prompt(PromptKind::Title, t);
                }
            }
        }
    }

    fn adjust_song(&mut self, dir: i64, big: bool) {
        let step = if big { 10 } else { 1 };
        let delta = dir * step;
        let fields = self.song_fields();
        let (group, label, _) = fields[self.song_field].clone();
        let s = &mut self.song;
        let byte = |v: u8| clamp_add(i64::from(v), delta, 0, 255) as u8;
        if let Some(c) = group
            .strip_prefix("Channel ")
            .and_then(|c| c.parse::<usize>().ok())
        {
            let ch = &mut s.channels[c - 1];
            match label.as_str() {
                "Volume" => ch.volume = byte(ch.volume),
                "Pan" => ch.pan = byte(ch.pan),
                "Through filter" => ch.filter = !ch.filter,
                "Portamento" => {
                    ch.porta = clamp_add(i64::from(ch.porta), delta * 32, 0, 65535) as u16;
                }
                "Modulates" => {
                    let cur = ch.modulator.map_or(0, |m| m.dest);
                    let next = (i64::from(cur) + dir).clamp(0, i64::from(moddest::FILTER_PAN));
                    ch.modulator = if next == 0 {
                        None
                    } else {
                        let old = ch.modulator;
                        Some(ModRoute {
                            dest: next as u8,
                            target: old.map_or(0, |m| m.target),
                            shift: old.map_or(-2, |m| m.shift),
                            invert: old.is_some_and(|m| m.invert),
                        })
                    };
                }
                "Target voice" => {
                    if let Some(m) = &mut ch.modulator {
                        m.target = clamp_add(i64::from(m.target), dir, 0, 5) as u8;
                    }
                }
                "Depth shift" => {
                    if let Some(m) = &mut ch.modulator {
                        m.shift = clamp_add(i64::from(m.shift), dir, -8, 7) as i8;
                    }
                }
                "Invert" => {
                    if let Some(m) = &mut ch.modulator {
                        m.invert = !m.invert;
                    }
                }
                _ => {}
            }
        } else {
            match label.as_str() {
                "Tick" => {
                    s.tick = clamp_add(i64::from(s.tick), delta * 8, 16, 8000) as u16;
                }
                "Speed" => s.speed = clamp_add(i64::from(s.speed), dir, 1, 64) as u16,
                "Master volume" => s.master_vol = byte(s.master_vol),
                "Mode" => s.filter.mode = clamp_add(i64::from(s.filter.mode), dir, 0, 2) as u8,
                "Cutoff" => s.filter.cutoff = byte(s.filter.cutoff),
                "Resonance" => s.filter.resonance = byte(s.filter.resonance),
                "Volume" => s.filter.volume = byte(s.filter.volume),
                "Pan" => s.filter.pan = byte(s.filter.pan),
                _ => return,
            }
        }
        self.touch();
    }
}
