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
/// The most lines a post has. It has at least one.
pub const POST_LINES: usize = 20;
/// The largest member ID, eight digits.
pub const LARGEST_MEMBER_ID: u32 = 99_999_999;
/// Topics numbered from here up were started by a caller, so each has the post that opened it.
pub const FIRST_ADDED_TOPIC: u16 = 1000;
/// The boards, numbered from 1.
pub const BOARDS: [&str; 4] = ["General", "Games", "Help", "Buy and swap"];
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
    /// The cartridge's submission ID, which stops a post being added twice.
    pub submission: u32,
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
    /// A download that is a file of its own, rather than lines of text.
    pub file: Option<Vec<u8>>,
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

/// A `mm-dd` that was a day of 1994, which was not a leap year.
fn date(text: &str) -> Result<(u8, u8), String> {
    let read = || {
        let (month, day) = text.split_once('-')?;
        let (month, day): (u8, u8) = (month.parse().ok()?, day.parse().ok()?);
        let days = match month {
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => return None,
        };
        (1..=days).contains(&day).then_some((month, day))
    };
    read().ok_or_else(|| format!("invalid date {text} for 1994"))
}

fn number<T: std::str::FromStr>(text: &str) -> Result<T, String> {
    text.parse().map_err(|_| format!("{text} is not a number"))
}

/// The next of `N` fields, the last of which keeps its spaces.
fn fields<const N: usize>(rest: &str) -> Result<[&str; N], String> {
    let found: Vec<&str> = rest.splitn(N, ' ').collect();
    found
        .try_into()
        .map_err(|_| "a field is missing".to_string())
}

fn title(text: &str) -> Result<String, String> {
    is_name(text, TITLE_LENGTH)
        .then(|| text.to_string())
        .ok_or_else(|| format!("bad title: {text}"))
}

fn face(text: &str) -> Option<Face> {
    let parts: Vec<u8> = text
        .bytes()
        .map(|digit| digit.checked_sub(b'0').filter(|&part| part < 8))
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

impl Records {
    /// Adds what `source` holds. A member named again is changed. After an error, what had been
    /// read before it has been added.
    pub fn load(&mut self, source: &str) -> Result<(), String> {
        // A record is a header and the lines of text under it.
        let is_header = |line: &str| !(line.is_empty() || line.starts_with('#'));
        let mut input = source.lines().zip(1..).peekable();
        while let Some((header, at)) = input.next() {
            if !is_header(header) {
                continue;
            }
            let mut lines = Vec::new();
            while let Some((line, at)) =
                input.next_if(|(line, _)| line.starts_with('|') || !is_header(line))
            {
                let Some(text) = line.strip_prefix('|') else {
                    continue;
                };
                if !is_text(text, LINE_WIDTH) {
                    return Err(format!("line {at}: text too wide or not ASCII"));
                }
                lines.push(text.to_string());
            }
            self.record(header, lines)
                .map_err(|reason| format!("line {at}: {reason}"))?;
        }
        let unopened = |topic: &&Topic| topic.id >= FIRST_ADDED_TOPIC && topic.posts.is_empty();
        if let Some(topic) = self.topics.iter().find(unopened) {
            return Err(format!("topic {} has no opening post", topic.id));
        }
        Ok(())
    }

    fn record(&mut self, header: &str, lines: Vec<String>) -> Result<(), String> {
        let (word, rest) = header
            .split_once(' ')
            .ok_or_else(|| format!("not understood: {header}"))?;
        match word {
            "member" | "topic" if !lines.is_empty() => Err(format!("a {word} has no text")),
            "member" => self.member(rest),
            "topic" => self.topic(rest),
            "post" => self.post(rest, lines),
            "news" => self.article(Shelf::News, rest, lines),
            "page" => self.article(Shelf::Pages, rest, lines),
            "download" => self.article(Shelf::Downloads, rest, lines),
            _ => Err(format!("not understood: {header}")),
        }
    }

    fn member(&mut self, rest: &str) -> Result<(), String> {
        let [id, parts, handle] = fields(rest)?;
        let id: u32 = number(id)?;
        if id > LARGEST_MEMBER_ID {
            return Err(format!("member ID {id} has more than eight digits"));
        }
        let face = face(parts).ok_or_else(|| format!("bad face: {parts}"))?;
        if !is_name(handle, HANDLE_LENGTH) {
            return Err(format!("bad handle: {handle}"));
        }
        let taken = self
            .members
            .iter()
            .any(|(&other, member)| other != id && member.handle.eq_ignore_ascii_case(handle));
        if taken {
            return Err(format!("handle {handle} belongs to another member"));
        }
        let handle = handle.to_string();
        self.members.insert(id, Member { handle, face });
        Ok(())
    }

    fn topic(&mut self, rest: &str) -> Result<(), String> {
        let [id, board, name] = fields(rest)?;
        let (id, board): (u16, u16) = (number(id)?, number(board)?);
        if !(1..=BOARDS.len()).contains(&usize::from(board)) {
            return Err(format!("there is no board {board}"));
        }
        if self.topics.iter().any(|topic| topic.id == id) {
            return Err(format!("duplicate topic ID {id}"));
        }
        self.topics.push(Topic {
            id,
            board,
            title: title(name)?,
            posts: Vec::new(),
        });
        Ok(())
    }

    fn post(&mut self, rest: &str, lines: Vec<String>) -> Result<(), String> {
        // Four fields: a fifth stays in the last, which then is not a number.
        let [id, when, member, submission] = fields(rest)?;
        let id: u16 = number(id)?;
        let (month, day) = date(when)?;
        let member: u32 = number(member)?;
        let submission = number(submission)?;
        if !self.members.contains_key(&member) {
            return Err(format!("there is no member {member}"));
        }
        if !(1..=POST_LINES).contains(&lines.len()) {
            return Err(format!("a post has 1 to {POST_LINES} lines"));
        }
        let topic = self
            .topics
            .iter_mut()
            .find(|topic| topic.id == id)
            .ok_or_else(|| format!("there is no topic {id}"))?;
        self.posts_read += 1;
        topic.posts.push(Post {
            member,
            submission,
            month,
            day,
            lines,
            order: self.posts_read,
        });
        Ok(())
    }

    fn article(&mut self, kind: Shelf, rest: &str, lines: Vec<String>) -> Result<(), String> {
        let (id, month, day, name) = if kind == Shelf::Downloads {
            let [id, name] = fields(rest)?;
            (id, 0, 0, name)
        } else {
            let [id, when, name] = fields(rest)?;
            let (month, day) = date(when)?;
            (id, month, day, name)
        };
        let id = number(id)?;
        if self.articles.iter().any(|a| a.shelf == kind && a.id == id) {
            return Err(format!("duplicate ID {id}"));
        }
        // A reply counts and numbers lines in 16 bits.
        if lines.len() > usize::from(u16::MAX) {
            return Err(format!("an article is at most {} lines", u16::MAX));
        }
        // A download is its lines with a newline between each.
        let bytes: usize = lines.iter().map(|line| line.len() + 1).sum();
        if kind == Shelf::Downloads && bytes > DOWNLOAD_BYTES + 1 {
            return Err(format!("a download is at most {DOWNLOAD_BYTES} bytes"));
        }
        self.articles.push(Article {
            shelf: kind,
            id,
            month,
            day,
            title: title(name)?,
            lines,
            file: None,
        });
        Ok(())
    }

    /// Adds `file` to the downloads, after those already there.
    pub fn offer(&mut self, name: &str, file: Vec<u8>) -> Result<(), String> {
        if file.len() > DOWNLOAD_BYTES {
            return Err(format!("a download is at most {DOWNLOAD_BYTES} bytes"));
        }
        let downloads = self.articles.iter().filter(|a| a.shelf == Shelf::Downloads);
        let highest = downloads.map(|a| a.id).max().unwrap_or(0);
        let id = highest.checked_add(1).ok_or("there are no IDs left")?;
        self.articles.push(Article {
            shelf: Shelf::Downloads,
            id,
            month: 0,
            day: 0,
            title: title(name)?,
            lines: Vec::new(),
            file: Some(file),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_offered_after_the_other_downloads() {
        let mut records = Records::default();
        records.load("download 4 Text\n|x\n").unwrap();
        records.offer("Program", vec![0, 255]).unwrap();
        let offered = records.articles.last().unwrap();
        assert_eq!(
            (offered.id, offered.file.as_deref()),
            (5, Some(&[0, 255][..]))
        );
        assert!(records.offer("Big", vec![0; DOWNLOAD_BYTES + 1]).is_err());
        assert!(records.offer("", vec![0]).is_err());
    }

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
    fn a_bad_record_is_refused() {
        let base = "member 1 000000 Sam\ntopic 1 1 Title\npage 7 02-28 Page\n";
        Records::default().load(base).unwrap();
        let long = format!("post 1 01-01 1 0\n{}", "|x\n".repeat(POST_LINES + 1));
        for bad in [
            "member 2 123458 A",
            "member 2 000000 TOOLONGAHANDLE",
            "member 2 000000 SAM",
            "member 100000000 000000 A",
            "topic 1 2 Again",
            "topic 2 5 No board",
            "topic 2 1 Title\n|text",
            "topic 1000 1 Nothing posted",
            "post 9 01-01 1 0\n|x",
            "post 1 01-01 5 0\n|x",
            "post 1 01-01 1 0 more\n|x",
            "post 1 01-01 1 0",
            long.as_str(),
            "news 1 0101 No date",
            "news 1 02-29 Leap day",
            "news 1 13-45 Example",
            "page 7 01-01 Again",
            "nonsense 1",
        ] {
            // Each is refused whether it comes with the rest or in a later file.
            assert!(
                Records::default().load(&format!("{base}{bad}")).is_err(),
                "{bad}"
            );
            let mut records = Records::default();
            records.load(base).unwrap();
            assert!(records.load(bad).is_err(), "{bad}");
        }
        assert!(Records::default().load("|text on its own").is_err());
    }

    #[test]
    fn an_article_longer_than_a_reply_can_count_is_refused() {
        let most = format!("news 1 01-01 Long\n{}", "|\n".repeat(usize::from(u16::MAX)));
        assert!(Records::default().load(&most).is_ok());
        assert!(Records::default().load(&(most + "|\n")).is_err());
    }

    #[test]
    fn an_error_says_where_and_why() {
        let error = Records::default().load("# A comment\n\nnews 1 02-29 Leap day");
        assert_eq!(error.unwrap_err(), "line 3: invalid date 02-29 for 1994");
    }

    #[test]
    fn what_may_be_said_again_is_taken() {
        let mut records = Records::default();
        // A profile changes, which frees the old handle, and each shelf numbers its own.
        records
            .load("member 1 000000 Sam\nmember 1 000000 Bob\nmember 2 000000 sam\nnews 1 01-01 A\n\n|a\n# b\n|c\npage 1 01-01 B")
            .unwrap();
        assert_eq!(records.articles[0].lines, ["a", "c"]);
    }
}
