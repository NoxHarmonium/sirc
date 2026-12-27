//! The arrange screen: the order the patterns are played in.

use crossterm::event::KeyEvent;
use sirc_umf::song::{Cell, Position, CHANNELS, MAX_ORDER, MAX_PATTERNS};

use crate::preview::RowMove;

use super::keys::{arrange_action, ArrangeAction};
use super::*;

impl App {
    /// Patterns that no entry plays.
    #[must_use]
    pub fn unused_patterns(&self) -> Vec<usize> {
        (0..self.song.patterns.len())
            .filter(|p| !self.song.order.contains(p))
            .collect()
    }

    pub(super) fn arrange_key(&mut self, key: KeyEvent) -> Option<Effect> {
        let action = arrange_action(key)?;
        // The pattern screen may have gone to another pattern since the entry was selected.
        self.show_pattern(self.song.order[self.cur_entry]);
        self.apply_arrange(action)
    }

    fn apply_arrange(&mut self, action: ArrangeAction) -> Option<Effect> {
        use ArrangeAction as A;
        let last = self.song.order.len() - 1;
        match action {
            A::PreviousEntry => self.select_entry(self.cur_entry.saturating_sub(1)),
            A::NextEntry => self.select_entry((self.cur_entry + 1).min(last)),
            A::ChangePattern(by) => self.change_entry(by),
            A::RepeatEntry => {
                if self.song.order.len() < MAX_ORDER {
                    self.insert_entry(self.cur_entry + 1, self.cur_pattern);
                }
            }
            A::ClonePattern => self.clone_pattern(),
            A::NewPattern => {
                let rows = self.pattern().len();
                self.add_pattern(vec![[Cell::default(); CHANNELS]; rows]);
            }
            A::RemoveEntry => self.remove_entry(),
            A::MoveEntry(by) => {
                let to = clamp_add(self.cur_entry as i64, by, 0, last as i64) as usize;
                self.move_entry(to);
            }
            A::ToggleLoopEntry => {
                // The marker is on the entry wherever in it the loop is, and `l` takes it off.
                let entry = self.cur_entry;
                let marked = self.song.loop_to.is_some_and(|l| l.entry == entry);
                self.song.loop_to = (!marked).then_some(Position { entry, row: 0 });
                self.touch();
            }
            A::Edit => self.tab = Tab::Pattern,
            A::DeleteUnusedPatterns => {
                let n = self.unused_patterns().len();
                if n == 0 {
                    self.info("Every pattern is in the order");
                } else {
                    self.armed = Some(Confirm::DeleteUnusedPatterns);
                    self.fail(format!(
                        "Delete {n} unused patterns? There is no undo: press y to delete"
                    ));
                }
            }
            A::TogglePlay => return Some(Effect::TogglePlay),
        }
        None
    }

    fn select_entry(&mut self, entry: usize) {
        self.cur_entry = entry;
        self.show_pattern(self.song.order[entry]);
    }

    /// Tells the preview of the rows an entry has gained or lost.
    fn entry_rows_moved(&mut self, entry: usize, to_move: fn(usize) -> RowMove) {
        if self.playing_alone().is_none() {
            let start = self.song.entry_start(entry);
            let rows = self.song.patterns[self.song.order[entry]].len();
            self.moved.extend(std::iter::repeat_n(to_move(start), rows));
        }
    }

    fn insert_entry(&mut self, at: usize, pattern: usize) {
        self.song.order.insert(at, pattern);
        if let Some(l) = &mut self.song.loop_to {
            if l.entry >= at {
                l.entry += 1;
            }
        }
        self.entry_rows_moved(at, RowMove::Inserted);
        self.touch();
        self.select_entry(at);
    }

    fn change_entry(&mut self, by: i64) {
        let last = self.song.patterns.len() as i64 - 1;
        let pattern = clamp_add(self.cur_pattern as i64, by, 0, last) as usize;
        if pattern == self.cur_pattern {
            return;
        }
        self.entry_rows_moved(self.cur_entry, RowMove::Deleted);
        self.song.order[self.cur_entry] = pattern;
        self.entry_rows_moved(self.cur_entry, RowMove::Inserted);
        if let Some(l) = &mut self.song.loop_to {
            if l.entry == self.cur_entry {
                l.row = l.row.min(self.song.patterns[pattern].len() - 1);
            }
        }
        self.touch();
        self.show_pattern(pattern);
    }

    fn remove_entry(&mut self) {
        if self.song.order.len() == 1 {
            self.fail("A song plays at least one pattern");
            return;
        }
        let gone = self.cur_entry;
        self.entry_rows_moved(gone, RowMove::Deleted);
        self.song.order.remove(gone);
        let last = self.song.order.len() - 1;
        if let Some(l) = &mut self.song.loop_to {
            if l.entry == gone {
                l.row = 0;
            }
            l.entry = (l.entry - usize::from(l.entry > gone)).min(last);
        }
        self.touch();
        self.select_entry(gone.min(last));
    }

    fn move_entry(&mut self, to: usize) {
        let from = self.cur_entry;
        if to == from {
            return;
        }
        self.entry_rows_moved(from, RowMove::Deleted);
        self.song.order.swap(from, to);
        self.entry_rows_moved(to, RowMove::Inserted);
        if let Some(l) = &mut self.song.loop_to {
            // The loop goes with the music.
            if l.entry == from {
                l.entry = to;
            } else if l.entry == to {
                l.entry = from;
            }
        }
        self.touch();
        self.select_entry(to);
    }

    /// Adds a pattern, played after the entry that plays the one on screen, or at the end.
    fn add_pattern(&mut self, pattern: Pattern) {
        if self.song.patterns.len() >= MAX_PATTERNS || self.song.order.len() >= MAX_ORDER {
            self.fail(format!(
                "No room: a song holds {MAX_PATTERNS} patterns and {MAX_ORDER} entries"
            ));
            return;
        }
        let at = self
            .entry_of_current()
            .map_or(self.song.order.len(), |e| e + 1);
        self.song.patterns.push(pattern);
        self.insert_entry(at, self.song.patterns.len() - 1);
        self.info(format!("Added pattern {:02X}", self.cur_pattern));
    }

    pub(super) fn clone_pattern(&mut self) {
        let from = self.cur_pattern;
        let before = self.song.patterns.len();
        self.add_pattern(self.pattern().clone());
        if self.song.patterns.len() > before {
            self.info(format!(
                "Copied pattern {from:02X} to {:02X}",
                self.cur_pattern
            ));
        }
    }

    /// Takes out the patterns that no entry plays, and numbers the rest again. What the song
    /// plays does not change.
    pub(super) fn delete_unused_patterns(&mut self) -> Option<Effect> {
        let unused = self.unused_patterns();
        let renumbered = |p: usize| p - unused.iter().filter(|&&u| u < p).count();
        for p in &mut self.song.order {
            *p = renumbered(*p);
        }
        for &p in unused.iter().rev() {
            self.song.patterns.remove(p);
        }
        self.show_pattern(self.song.order[self.cur_entry]);
        self.touch();
        self.info(format!("Deleted {} patterns", unused.len()));
        // A pattern playing by itself may have gone, or have another number now.
        self.playing_alone().is_some().then_some(Effect::Stop)
    }
}
