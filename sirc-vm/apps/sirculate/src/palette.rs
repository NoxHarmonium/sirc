//! Fitting the colour sets of tiles into SIRCADA's background palettes.

use std::collections::BTreeSet;

/// A tilemap entry selects one of 8 palettes.
pub const MAX_PALETTES: usize = 8;
/// Pixel value 0 is transparent, so a palette of 16 holds 15 colours.
pub const MAX_COLOURS: usize = 15;
/// How many placements the search tries before it gives up.
const SEARCH_LIMIT: usize = 2_000_000;

pub type Set = BTreeSet<u16>;

#[derive(Debug, PartialEq, Eq)]
pub enum Unpacked {
    /// No arrangement into 8 palettes exists.
    Impossible,
    /// The search ran out before finding one or ruling it out.
    GaveUp,
}

/// Where `greedy` puts a set that several palettes would take at the same cost.
#[derive(Clone, Copy)]
enum Tie {
    /// The first of them, opening a new palette only when no old one has room.
    Pack,
    /// The emptiest of them, a new palette included, which leaves room spread about.
    Spread,
}

/// The number and colours of the first palette that holds all of `colours`.
///
/// # Panics
///
/// Panics if none does. Every set given to [`pack`] is held by a palette it returns.
#[must_use]
pub fn select_palette<'a>(palettes: &'a [Vec<u16>], colours: &Set) -> (u16, &'a [u16]) {
    (0u16..)
        .zip(palettes)
        .find(|(_, p)| colours.iter().all(|c| p.contains(c)))
        .map(|(i, p)| (i, p.as_slice()))
        .expect("pack() placed every set")
}

/// The pixel value that shows `colour` with `palette`: 0 if transparent.
///
/// # Panics
///
/// Panics if the palette does not hold the colour.
#[must_use]
pub fn colour_index(palette: &[u16], colour: Option<u16>) -> u8 {
    colour.map_or(0, |c| {
        (1u8..)
            .zip(palette)
            .find(|(_, p)| **p == c)
            .expect("the palette holds the colour")
            .0
    })
}

/// Each set goes where it adds the fewest colours. `None` if that needs more than 8 palettes.
fn greedy(sets: &[Set], tie: Tie) -> Option<Vec<Set>> {
    let mut palettes: Vec<Set> = Vec::new();
    for set in sets {
        let full = palettes.len() == MAX_PALETTES;
        // A new palette costs the whole set and holds nothing.
        let empty = (matches!(tie, Tie::Spread) && !full).then_some((set.len(), 0, palettes.len()));
        let best = palettes
            .iter()
            .enumerate()
            .filter(|(_, p)| p.union(set).count() <= MAX_COLOURS)
            .map(|(i, p)| {
                let held = match tie {
                    Tie::Pack => 0,
                    Tie::Spread => p.len(),
                };
                (set.difference(p).count(), held, i)
            })
            .chain(empty)
            .min();
        match best {
            Some((_, _, i)) if i < palettes.len() => palettes[i].extend(set),
            _ if full => return None,
            _ => palettes.push(set.clone()),
        }
    }
    Some(palettes)
}

/// Tries every placement of `sets`, most promising first.
fn search(mut sets: &[Set], palettes: &mut Vec<Set>, left: &mut usize) -> Result<(), Unpacked> {
    // Sets a palette already holds are passed over here, not by recursing: each level of
    // recursion then adds a colour, so it is at most 120 deep.
    let (set, rest) = loop {
        let Some((set, rest)) = sets.split_first() else {
            return Ok(());
        };
        if !palettes.iter().any(|p| set.is_subset(p)) {
            break (set, rest);
        }
        sets = rest;
    };
    let mut fits: Vec<(usize, usize)> = (0..palettes.len())
        .filter(|&i| palettes[i].union(set).count() <= MAX_COLOURS)
        .map(|i| (set.difference(&palettes[i]).count(), i))
        .collect();
    fits.sort_unstable();
    // One empty palette stands for all of them.
    let new = (palettes.len() < MAX_PALETTES).then_some(palettes.len());
    for i in fits.into_iter().map(|(_, i)| i).chain(new) {
        *left = left.checked_sub(1).ok_or(Unpacked::GaveUp)?;
        let before = palettes.get(i).cloned();
        match palettes.get_mut(i) {
            Some(palette) => palette.extend(set),
            None => palettes.push(set.clone()),
        }
        match search(rest, palettes, left) {
            Err(Unpacked::Impossible) => {}
            done => return done,
        }
        match before {
            Some(before) => palettes[i] = before,
            None => {
                palettes.pop();
            }
        }
    }
    Err(Unpacked::Impossible)
}

fn largest_first(sets: &mut [Set]) {
    sets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
}

/// Palettes that between them hold every set whole. Two quick greedy fits are tried first, then
/// a bounded search.
pub fn pack(mut sets: Vec<Set>) -> Result<Vec<Set>, Unpacked> {
    largest_first(&mut sets);
    greedy(&sets, Tie::Pack)
        .or_else(|| greedy(&sets, Tie::Spread))
        .map_or_else(|| search_all(&sets), Ok)
}

/// As [`pack`], but never spreading colours about. A background shares tile data between tiles
/// with the same pixel values, which an arrangement with its palettes packed tightly does more of.
pub fn pack_tight(mut sets: Vec<Set>) -> Result<Vec<Set>, Unpacked> {
    largest_first(&mut sets);
    greedy(&sets, Tie::Pack).map_or_else(|| search_all(&sets), Ok)
}

fn search_all(sets: &[Set]) -> Result<Vec<Set>, Unpacked> {
    let colours: Set = sets.iter().flatten().copied().collect();
    if colours.len() > MAX_PALETTES * MAX_COLOURS {
        return Err(Unpacked::Impossible);
    }
    let mut palettes = Vec::new();
    search(sets, &mut palettes, &mut { SEARCH_LIMIT })?;
    Ok(palettes)
}

/// Palette memory for some palettes: 16 words each, entry 0 (never shown) left as 0.
#[must_use]
pub(crate) fn words(palettes: &[Vec<u16>]) -> Vec<u16> {
    palettes
        .iter()
        .flat_map(|p| {
            let mut words = [0; MAX_COLOURS + 1];
            words[1..=p.len()].copy_from_slice(p);
            words
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eight palettes of 6 + 5 + 4: packing tightly misses it, and the search runs out first.
    #[test]
    fn sets_that_need_spreading_out_are_packed() {
        let mut next = 0u16;
        let sets: Vec<Set> = [[6; 8], [5; 8], [4; 8]]
            .concat()
            .into_iter()
            .map(|count| {
                (0..count)
                    .map(|_| {
                        next += 1;
                        next
                    })
                    .collect()
            })
            .collect();
        let palettes = pack(sets).unwrap();
        assert_eq!(palettes.len(), MAX_PALETTES);
        assert!(palettes.iter().all(|p| p.len() == MAX_COLOURS));
    }

    /// Sets that neither greedy fit can pack, and hundreds of sets inside them.
    #[test]
    fn covered_sets_do_not_deepen_the_search() {
        let mut next = 0u16;
        let mut sets: Vec<Set> = [15, 15, 15, 15, 15, 15, 9, 7, 4, 4, 3, 3]
            .iter()
            .map(|&count| {
                (0..count)
                    .map(|_| {
                        next += 1;
                        next
                    })
                    .collect()
            })
            .collect();
        // Every three colours from each of the six full sets: 2,730 sets that add nothing.
        let triples: Vec<Set> = sets[..6]
            .iter()
            .flat_map(|full| {
                let colours: Vec<u16> = full.iter().copied().collect();
                (0..1u16 << colours.len())
                    .filter(|mask| mask.count_ones() == 3)
                    .map(move |mask| {
                        (0..colours.len())
                            .filter(|i| mask & (1 << i) != 0)
                            .map(|i| colours[i])
                            .collect::<Set>()
                    })
            })
            .collect();
        sets.extend(triples);
        assert_eq!(pack(sets).map(|p| p.len()), Ok(MAX_PALETTES));
    }
}
