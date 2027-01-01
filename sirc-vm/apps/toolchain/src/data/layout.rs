//! Fixed places for the objects of a link. Each object is given a slot with room to grow, and keeps
//! it from one link to the next, so that a change to one module does not move the others.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use crate::types::object::ObjectDefinition;

/// Bytes in a word of the program.
const WORD_BYTES: usize = 2;
/// An instruction is two words, so every slot starts on an even word.
const SLOT_ALIGNMENT: u32 = 2;

const HEADER: &str = "; SIRC layout: word offset, slot size, object";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slot {
    /// Words from the start of the link
    pub offset: u32,
    pub size: u32,
    /// The object file, as it was named to the linker
    pub name: String,
}

impl Slot {
    fn end(&self) -> u32 {
        self.offset.saturating_add(self.size)
    }
}

/// The slots of a layout file, in address order.
pub fn parse_layout(text: &str) -> Result<Vec<Slot>, String> {
    let mut slots = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        let mut fields = line.splitn(3, ' ');
        let mut number = || {
            fields
                .next()
                .and_then(|field| field.strip_prefix("0x"))
                .and_then(|digits| u32::from_str_radix(digits, 16).ok())
        };
        let (offset, size) = (number(), number());
        match (offset, size, fields.next()) {
            (Some(offset), Some(size), Some(name))
                if offset % SLOT_ALIGNMENT == 0 && size % SLOT_ALIGNMENT == 0 =>
            {
                slots.push(Slot {
                    offset,
                    size,
                    name: name.to_owned(),
                });
            }
            _ => return Err(format!("line {}: not a slot", index + 1)),
        }
    }
    slots.sort_by_key(|slot| slot.offset);
    let mut names = HashSet::new();
    if let Some(slot) = slots.iter().find(|slot| !names.insert(&slot.name)) {
        return Err(format!("{} has two slots", slot.name));
    }
    if let Some(pair) = slots.windows(2).find(|pair| pair[0].end() > pair[1].offset) {
        return Err(format!("{} and {} overlap", pair[0].name, pair[1].name));
    }
    Ok(slots)
}

pub fn write_layout(slots: &[Slot]) -> String {
    let mut text = format!("{HEADER}\n");
    for Slot { offset, size, name } in slots {
        // Writing to a String cannot fail.
        let _ = writeln!(text, "0x{offset:06X} 0x{size:06X} {name}");
    }
    text
}

/// A link arranged into slots.
#[derive(Debug)]
pub struct Arrangement {
    /// The objects in address order, each padded with zeros up to the next one
    pub objects: Vec<ObjectDefinition>,
    /// Every slot, including those of objects left out of this link
    pub slots: Vec<Slot>,
    /// The objects that outgrew their slot and were moved to the end
    pub moved: Vec<String>,
}

fn words(object: &ObjectDefinition) -> u32 {
    u32::try_from(object.program.len() / WORD_BYTES).unwrap_or(u32::MAX)
}

fn slot_size(words: u32, spare: u32) -> u32 {
    words
        .saturating_add(spare)
        .saturating_add(SLOT_ALIGNMENT - 1)
        / SLOT_ALIGNMENT
        * SLOT_ALIGNMENT
}

/// Places each named object in the slot it had before, or in a new one after all the others.
///
/// The first object holds the start of the image (for a cartridge, its header), so it must stay
/// first: it is an error for it to need to move.
pub fn arrange(
    objects: Vec<(String, ObjectDefinition)>,
    previous: &[Slot],
    spare: u32,
) -> Result<Arrangement, String> {
    let before: HashMap<&str, &Slot> = previous
        .iter()
        .map(|slot| (slot.name.as_str(), slot))
        .collect();
    // New slots go after every old one, including those of objects no longer linked, so that an
    // object left out of one link is not written over by the next.
    let mut end = previous.iter().map(Slot::end).max().unwrap_or(0);
    let mut moved = Vec::new();
    let mut placed = Vec::new();
    let mut names = HashSet::new();
    if let Some((name, _)) = objects.iter().find(|(name, _)| !names.insert(name)) {
        return Err(format!(
            "{name} is linked twice, which a layout cannot hold"
        ));
    }
    // The slot of an object that is not linked this time is kept for when it is
    let mut unused: Vec<Slot> = previous
        .iter()
        .filter(|slot| !names.contains(&slot.name))
        .cloned()
        .collect();

    for (index, (name, object)) in objects.into_iter().enumerate() {
        let old = before.get(name.as_str());
        let slot = match old {
            Some(&slot) if words(&object) <= slot.size => slot.clone(),
            _ => {
                if old.is_some() {
                    moved.push(name.clone());
                }
                let slot = Slot {
                    offset: end,
                    size: slot_size(words(&object), spare),
                    name,
                };
                end = slot.end();
                slot
            }
        };
        if index == 0 && slot.offset != 0 {
            return Err(format!(
                "{} must stay at the start of the image but has no room there; delete the layout \
                 file to lay the program out afresh",
                slot.name
            ));
        }
        placed.push((slot, object));
    }

    placed.sort_by_key(|(slot, _)| slot.offset);
    let (mut slots, mut objects): (Vec<_>, Vec<_>) = placed.into_iter().unzip();
    for (index, object) in objects.iter_mut().enumerate() {
        let next = slots
            .get(index + 1)
            .map_or_else(|| slots[index].end(), |s| s.offset);
        let gap = (next - slots[index].offset) as usize;
        object.program.resize(gap * WORD_BYTES, 0);
    }
    slots.append(&mut unused);
    slots.sort_by_key(|slot| slot.offset);

    Ok(Arrangement {
        objects,
        slots,
        moved,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(words: usize) -> ObjectDefinition {
        ObjectDefinition {
            program: vec![0xAA; words * WORD_BYTES],
            ..ObjectDefinition::default()
        }
    }

    fn link(sizes: &[(&str, usize)], previous: &[Slot]) -> Arrangement {
        let objects = sizes
            .iter()
            .map(|(name, words)| ((*name).to_owned(), object(*words)))
            .collect();
        arrange(objects, previous, 4).unwrap()
    }

    fn offsets(arrangement: &Arrangement) -> Vec<(&str, u32)> {
        let slots = arrangement.slots.iter();
        slots.map(|s| (s.name.as_str(), s.offset)).collect()
    }

    #[test]
    fn objects_keep_their_places_while_they_fit() {
        let first = link(&[("a", 10), ("b", 6), ("c", 2)], &[]);
        assert_eq!(offsets(&first), [("a", 0), ("b", 14), ("c", 24)]);

        let second = link(&[("a", 14), ("b", 2), ("c", 2)], &first.slots);

        assert_eq!(second.slots, first.slots);
        assert_eq!(second.moved, Vec::<String>::new());
        assert_eq!(second.objects[1].program.len(), 10 * WORD_BYTES);
    }

    #[test]
    fn an_object_that_outgrows_its_slot_moves_to_the_end() {
        let first = link(&[("a", 10), ("b", 6), ("c", 2)], &[]);

        let second = link(&[("a", 10), ("b", 12), ("c", 2)], &first.slots);

        assert_eq!(second.moved, ["b"]);
        assert_eq!(offsets(&second), [("a", 0), ("c", 24), ("b", 30)]);
        // The slot it left is zeros, up to the next object
        assert_eq!(second.objects[0].program.len(), 24 * WORD_BYTES);
    }

    #[test]
    fn a_new_object_does_not_take_the_place_of_a_removed_one() {
        let first = link(&[("a", 2), ("b", 2)], &[]);

        let second = link(&[("a", 2), ("new", 2)], &first.slots);

        assert_eq!(offsets(&second), [("a", 0), ("b", 6), ("new", 12)]);

        let third = link(&[("a", 2), ("b", 2), ("new", 2)], &second.slots);

        assert_eq!(third.slots, second.slots);
        assert_eq!(third.moved, Vec::<String>::new());
    }

    #[test]
    fn a_name_may_have_only_one_slot() {
        let objects = vec![("a".to_owned(), object(2)), ("a".to_owned(), object(2))];

        let message = arrange(objects, &[], 4).unwrap_err();

        assert!(message.contains("linked twice"), "{message}");
        assert!(parse_layout("0x000000 0x000002 a\n0x000002 0x000002 a").is_err());
    }

    #[test]
    fn the_first_object_may_not_move() {
        let first = link(&[("a", 2), ("b", 2)], &[]);
        let objects = vec![("a".to_owned(), object(40))];

        let message = arrange(objects, &first.slots, 4).unwrap_err();

        assert!(message.contains("delete the layout file"), "{message}");
    }

    #[test]
    fn a_layout_file_reads_back() {
        let slots = link(&[("a", 2), ("dir with space/b.o", 2)], &[]).slots;

        assert_eq!(parse_layout(&write_layout(&slots)), Ok(slots));
        assert!(parse_layout("0x000001 0x000002 a").is_err());
        assert!(parse_layout("0x000000 0x000003 a").is_err());
        assert!(parse_layout("0x000000 0x000004 a\n0x000002 0x000002 b").is_err());
        assert!(parse_layout("nonsense").is_err());
    }
}
