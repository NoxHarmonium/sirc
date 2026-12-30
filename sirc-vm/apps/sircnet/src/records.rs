//! What the service holds: members, topics, posts and articles.
//!
//! The archive that ships with the emulator and the file of what you have added are both written as
//! described at the top of `content/archive.txt`.

use std::collections::BTreeMap;

/// The archive as SIRCNET closed.
pub const ARCHIVE: &str = include_str!("../content/archive.txt");

/// The widest a line of text is.
pub const LINE_WIDTH: usize = 30;
pub const HANDLE_LENGTH: usize = 8;
pub const TITLE_LENGTH: usize = 24;
pub const FACE_PARTS: usize = 6;
/// The largest download, which one copy of the cartridge's save memory has room for.
pub const DOWNLOAD_BYTES: usize = 16 * 1024;

pub type Face = [u8; FACE_PARTS];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub handle: String,
    pub face: Face,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Post {
    pub member: u32,
    /// The cartridge's count of what it has posted, which stops a post being added twice.
    pub number: u32,
    pub month: u8,
    pub day: u8,
    pub lines: Vec<String>,
    /// Where it came in everything that has been read, so that later is greater.
    pub order: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Topic {
    pub id: u16,
    pub board: u16,
    pub title: String,
    pub posts: Vec<Post>,
}

impl Topic {
    /// When it was last posted in.
    #[must_use]
    pub fn activity(&self) -> usize {
        self.posts.last().map_or(0, |post| post.order)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shelf {
    News,
    Pages,
    Downloads,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Article {
    pub shelf: Shelf,
    pub id: u16,
    pub month: u8,
    pub day: u8,
    pub title: String,
    pub lines: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Records {
    pub members: BTreeMap<u32, Member>,
    pub topics: Vec<Topic>,
    pub articles: Vec<Article>,
    posts_read: usize,
}

/// Whether `text` is something the console can show, no longer than `longest`.
#[must_use]
pub fn is_text(text: &str, longest: usize) -> bool {
    text.len() <= longest && text.bytes().all(|b| (b' '..=b'~').contains(&b))
}

/// Text that names something: not empty, and no space at either end.
#[must_use]
pub fn is_name(text: &str, longest: usize) -> bool {
    !text.is_empty() && text.trim() == text && is_text(text, longest)
}

fn date(text: &str) -> Option<(u8, u8)> {
    let (month, day) = text.split_once('-')?;
    Some((month.parse().ok()?, day.parse().ok()?))
}

fn face(text: &str) -> Option<Face> {
    let parts: Vec<u8> = text
        .bytes()
        .map(|digit| digit.checked_sub(b'0').filter(|&part| part < 8))
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// What a line of text goes on to.
#[derive(Clone, Copy)]
enum Open {
    Nothing,
    Post(usize),
    Article,
}

impl Records {
    /// Adds what `source` holds. A member named again is changed.
    pub fn load(&mut self, source: &str) -> Result<(), String> {
        let mut open = Open::Nothing;
        for (index, line) in source.lines().enumerate() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            open = self
                .line(line, open)
                .ok_or_else(|| format!("line {} is not understood: {line}", index + 1))?;
        }
        Ok(())
    }

    fn line(&mut self, line: &str, open: Open) -> Option<Open> {
        if let Some(text) = line.strip_prefix('|') {
            let lines = match open {
                Open::Nothing => return None,
                Open::Post(topic) => &mut self.topics[topic].posts.last_mut()?.lines,
                Open::Article => &mut self.articles.last_mut()?.lines,
            };
            is_text(text, LINE_WIDTH).then(|| lines.push(text.to_string()))?;
            // A download is its lines with a newline between each.
            let bytes: usize = lines.iter().map(|line| line.len() + 1).sum();
            if matches!(open, Open::Article)
                && self.articles.last()?.shelf == Shelf::Downloads
                && bytes > DOWNLOAD_BYTES + 1
            {
                return None;
            }
            return Some(open);
        }
        let (word, rest) = line.split_once(' ')?;
        match word {
            "member" => {
                let mut fields = rest.splitn(3, ' ');
                let id = fields.next()?.parse().ok()?;
                let face = face(fields.next()?)?;
                let handle = fields.next()?.to_string();
                is_name(&handle, HANDLE_LENGTH).then_some(())?;
                self.members.insert(id, Member { handle, face });
                Some(Open::Nothing)
            }
            "topic" => {
                let mut fields = rest.splitn(3, ' ');
                let id = fields.next()?.parse().ok()?;
                let board = fields.next()?.parse().ok()?;
                let title = fields.next()?.to_string();
                is_name(&title, TITLE_LENGTH).then_some(())?;
                self.topics.push(Topic {
                    id,
                    board,
                    title,
                    posts: Vec::new(),
                });
                Some(Open::Nothing)
            }
            "post" => {
                let mut fields = rest.split(' ');
                let id: u16 = fields.next()?.parse().ok()?;
                let (month, day) = date(fields.next()?)?;
                let member = fields.next()?.parse().ok()?;
                let number = fields.next()?.parse().ok()?;
                self.members.contains_key(&member).then_some(())?;
                let topic = self.topics.iter().position(|topic| topic.id == id)?;
                self.posts_read += 1;
                self.topics[topic].posts.push(Post {
                    member,
                    number,
                    month,
                    day,
                    lines: Vec::new(),
                    order: self.posts_read,
                });
                Some(Open::Post(topic))
            }
            "news" => self.article(Shelf::News, rest),
            "page" => self.article(Shelf::Pages, rest),
            "download" => self.article(Shelf::Downloads, rest),
            _ => None,
        }
    }

    fn article(&mut self, kind: Shelf, entry: &str) -> Option<Open> {
        let (id, rest) = entry.split_once(' ')?;
        let (month, day, title) = if kind == Shelf::Downloads {
            (0, 0, rest)
        } else {
            let (when, title) = rest.split_once(' ')?;
            let (month, day) = date(when)?;
            (month, day, title)
        };
        is_name(title, TITLE_LENGTH).then_some(())?;
        self.articles.push(Article {
            shelf: kind,
            id: id.parse().ok()?,
            month,
            day,
            title: title.to_string(),
            lines: Vec::new(),
        });
        Some(Open::Article)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_archive_loads() {
        let mut records = Records::default();
        records.load(ARCHIVE).unwrap();
        assert_eq!(records.members[&19_930_001].handle, "OWNER");
        for board in 1..=4 {
            assert!(records.topics.iter().any(|topic| topic.board == board));
        }
        for shelf in [Shelf::News, Shelf::Pages, Shelf::Downloads] {
            assert!(records.articles.iter().any(|a| a.shelf == shelf));
        }
    }

    #[test]
    fn a_download_has_a_largest_size() {
        let line = format!("|{}\n", "x".repeat(LINE_WIDTH));
        // 528 lines of 30 and their newlines come to 16,367 bytes.
        let most = format!("download 1 Big\n{}", line.repeat(528));
        assert!(Records::default().load(&most).is_ok());
        assert!(Records::default().load(&(most + &line)).is_err());
    }

    #[test]
    fn a_bad_line_is_named() {
        for bad in [
            "|text with nothing to belong to",
            "member 1 123458 A",
            "member 1 000000 TOOLONGAHANDLE",
            "post 9 01-01 1 0",
            "topic 1 1 Title\npost 1 01-01 5 0",
            "news 1 0101 No date",
            "nonsense 1",
        ] {
            assert!(Records::default().load(bad).is_err(), "{bad}");
        }
    }
}
