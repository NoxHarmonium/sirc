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

/// Each set goes where it adds the fewest colours.
fn greedy(sets: &[Set]) -> Vec<Set> {
    let mut palettes: Vec<Set> = Vec::new();
    for set in sets {
        let best = palettes
            .iter_mut()
            .filter(|p| p.union(set).count() <= MAX_COLOURS)
            .min_by_key(|p| set.difference(p).count());
        match best {
            Some(palette) => palette.extend(set),
            None => palettes.push(set.clone()),
        }
    }
    palettes
}

/// Tries every placement of `sets`, most promising first.
fn search(sets: &[Set], palettes: &mut Vec<Set>, left: &mut usize) -> Result<(), Unpacked> {
    let Some((set, rest)) = sets.split_first() else {
        return Ok(());
    };
    if palettes.iter().any(|p| set.is_subset(p)) {
        return search(rest, palettes, left);
    }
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

/// Palettes that between them hold every set whole. The quick greedy fit is tried first, then a
/// bounded search.
pub fn pack(mut sets: Vec<Set>) -> Result<Vec<Set>, Unpacked> {
    sets.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    let quick = greedy(&sets);
    if quick.len() <= MAX_PALETTES {
        return Ok(quick);
    }
    let colours: Set = sets.iter().flatten().copied().collect();
    if colours.len() > MAX_PALETTES * MAX_COLOURS {
        return Err(Unpacked::Impossible);
    }
    let mut palettes = Vec::new();
    search(&sets, &mut palettes, &mut { SEARCH_LIMIT })?;
    Ok(palettes)
}
