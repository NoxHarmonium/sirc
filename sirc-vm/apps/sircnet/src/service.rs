//! The service: what each request gets back, and keeping what you add.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::{self, ErrorKind};
#[cfg(not(target_family = "wasm"))]
use std::path::Path;

#[cfg(not(target_family = "wasm"))]
use log::warn;

#[cfg(not(target_family = "wasm"))]
use crate::data_file::DataFile;
use crate::line::Service;
use crate::link::Message;
use crate::message::{Reader, Writer};
use crate::records::{
    is_name, is_text, Article, Face, Member, Post, Records, Shelf, Topic, ARCHIVE, BOARDS,
    FIRST_ADDED_TOPIC, HANDLE_LENGTH, LARGEST_MEMBER_ID, LINE_WIDTH, POST_LINES, TITLE_LENGTH,
};

pub const PROTOCOL_VERSION: u8 = 1;
/// SIRCNET's year. The console has no clock, so it shows what it is told.
pub const YEAR: u16 = 1994;

pub const HELLO: u8 = 0x01;
pub const PROFILE: u8 = 0x02;
pub const LIST: u8 = 0x03;
pub const READ: u8 = 0x04;
pub const NEWTOPIC: u8 = 0x05;
pub const POST: u8 = 0x06;
pub const FETCH: u8 = 0x07;
pub const BYE: u8 = 0x08;
pub const WELCOME: u8 = 0x41;
pub const RESULT: u8 = 0x42;
pub const ITEMS: u8 = 0x43;
pub const POSTS: u8 = 0x44;
pub const TEXT: u8 = 0x45;
pub const FILE: u8 = 0x46;
pub const GOODBYE: u8 = 0x47;

const MOST_ITEMS: u8 = 20;
const MOST_POSTS: u8 = 8;
const MOST_LINES: u8 = 64;
const MOST_PER_TOPIC: usize = 999;
/// The most that what you add may come to.
const MOST_ADDED: usize = 1 << 20;

/// The status byte of a `RESULT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Status {
    Done = 0,
    HandleTaken = 1,
    BadField = 2,
    NotFound = 3,
    NoHello = 4,
    NotRegistered = 5,
    Full = 6,
    BadRequest = 7,
}

/// The time shown to the console.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}

/// The computer's month, day and time.
#[cfg(not(target_family = "wasm"))]
#[must_use]
pub fn local_time() -> Stamp {
    use chrono::{Datelike, Local, Timelike};

    let now = Local::now();
    let small = |value: u32| u8::try_from(value).unwrap_or_default();
    let (month, day) = (small(now.month()), small(now.day()));
    Stamp {
        month,
        // 1994 had no 29 February.
        day: if month == 2 { day.min(28) } else { day },
        hour: small(now.hour()),
        minute: small(now.minute()),
    }
}

pub struct Sircnet {
    records: Records,
    /// What has been added, as it is written in the file.
    added: String,
    #[cfg(not(target_family = "wasm"))]
    file: Option<DataFile>,
    clock: Box<dyn Fn() -> Stamp>,
    /// The member on the line, once `HELLO` has said.
    caller: Option<u32>,
}

type Answer = Result<(u8, Writer), Status>;

fn result(request: u8, status: Status, number: u16) -> (u8, Writer) {
    let mut body = Writer::default();
    body.u8(request);
    body.u8(status as u8);
    body.u16(number);
    (RESULT, body)
}

fn small(count: usize) -> u16 {
    u16::try_from(count).unwrap_or(u16::MAX)
}

/// The part of `all` that was asked for.
fn page<T>(all: &[T], start: u16, count: u8, most: u8) -> &[T] {
    let from = usize::from(start).min(all.len());
    let to = (from + usize::from(count.clamp(1, most))).min(all.len());
    &all[from..to]
}

impl Sircnet {
    /// Opens the archive, with what `file` holds added to it. Nothing is kept between runs without
    /// a file.
    #[cfg(not(target_family = "wasm"))]
    pub fn open(path: Option<&Path>, clock: Box<dyn Fn() -> Stamp>) -> io::Result<Self> {
        let file = path.map(DataFile::open).transpose()?;
        let added = file
            .as_ref()
            .map_or_else(|| Ok(String::new()), DataFile::read)?;
        let named = path.map_or_else(String::new, |path| path.display().to_string());
        let mut service = Self::with_added(&named, added, clock)?;
        service.file = file;
        Ok(service)
    }

    /// The archive with `added` on top of it, for a caller that keeps that text itself: it is what
    /// [`Sircnet::added`] last gave. `name` says where it came from, if it cannot be read.
    pub fn with_added(
        name: &str,
        added: String,
        clock: Box<dyn Fn() -> Stamp>,
    ) -> io::Result<Self> {
        let mut records = Records::default();
        for (name, source) in [("archive.txt", ARCHIVE), (name, &added)] {
            records.load(source).map_err(|reason| {
                io::Error::new(ErrorKind::InvalidData, format!("{name}: {reason}"))
            })?;
        }
        Ok(Self {
            records,
            added,
            #[cfg(not(target_family = "wasm"))]
            file: None,
            clock,
            caller: None,
        })
    }

    /// Everything that has been added to the archive, as it is written in the data file.
    #[must_use]
    pub fn added(&self) -> &str {
        &self.added
    }

    /// Offers `file` as a download. It is not kept in the data file.
    pub fn offer(&mut self, title: &str, file: Vec<u8>) -> Result<(), String> {
        self.records.offer(title, file)
    }

    /// Writes `addition` to the file and then takes it in, so that nothing is said to be done that
    /// has not been kept.
    fn add(&mut self, addition: &str) -> Result<(), Status> {
        // A file edited by hand may not end its last line.
        let gap = if self.added.is_empty() || self.added.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        let added = format!("{}{gap}{addition}", self.added);
        if added.len() > MOST_ADDED {
            return Err(Status::Full);
        }
        #[cfg(not(target_family = "wasm"))]
        if let Some(file) = &self.file {
            file.replace(&self.added, &added).map_err(|error| {
                warn!("Cannot keep what was posted: {error}");
                Status::Full
            })?;
        }
        self.records.load(addition).map_err(|_| Status::BadField)?;
        self.added = added;
        Ok(())
    }

    fn respond(&mut self, kind: u8, request: &mut Reader) -> Answer {
        match kind {
            HELLO => self.hello(request),
            BYE => {
                request.end().ok_or(Status::BadRequest)?;
                Ok((GOODBYE, Writer::default()))
            }
            PROFILE..=FETCH => {
                let caller = self.caller.ok_or(Status::NoHello)?;
                match kind {
                    PROFILE => self.profile(caller, request),
                    LIST => self.list(request),
                    READ => self.read(request),
                    NEWTOPIC | POST => self.post(caller, kind, request),
                    _ => self.fetch(request),
                }
            }
            _ => Err(Status::BadRequest),
        }
    }

    fn hello(&mut self, request: &mut Reader) -> Answer {
        let mut read = || {
            let version = request.u8()?;
            let _cartridge = (request.u8()?, request.u8()?);
            let id = request.u32()?;
            request.end()?;
            Some((version, id))
        };
        let (version, id) = read().ok_or(Status::BadRequest)?;
        if version != PROTOCOL_VERSION {
            return Err(Status::BadRequest);
        }
        if id > LARGEST_MEMBER_ID {
            return Err(Status::BadField);
        }
        self.caller = Some(id);

        let now = (self.clock)();
        let mut body = Writer::default();
        body.u8(PROTOCOL_VERSION);
        body.u16(YEAR);
        for part in [now.month, now.day, now.hour, now.minute] {
            body.u8(part);
        }
        let member = self.records.members.get(&id);
        body.u8(u8::from(member.is_some()));
        body.string(member.map_or("", |member| &member.handle));
        body.bytes(&member.map_or_else(Face::default, |member| member.face));
        Ok((WELCOME, body))
    }

    fn profile(&mut self, caller: u32, request: &mut Reader) -> Answer {
        let mut read = || {
            let handle = request.string()?;
            let face = Face::try_from(request.take(Face::default().len())?).ok()?;
            request.end()?;
            Some((handle, face))
        };
        let (handle, face) = read().ok_or(Status::BadRequest)?;
        if !is_name(&handle, HANDLE_LENGTH) || face.iter().any(|&part| part > 7) {
            return Err(Status::BadField);
        }
        let taken = self
            .records
            .members
            .iter()
            .any(|(&id, member)| id != caller && member.handle.eq_ignore_ascii_case(&handle));
        if taken {
            return Err(Status::HandleTaken);
        }
        let wanted = Member { handle, face };
        if self.records.members.get(&caller) != Some(&wanted) {
            let face: String = face.iter().map(ToString::to_string).collect();
            self.add(&format!("member {caller} {face} {}\n", wanted.handle))?;
        }
        Ok(result(PROFILE, Status::Done, 0))
    }

    /// The items of a list: id, extra and title.
    fn items(&self, kind: u8, board: u16) -> Result<Vec<(u16, u16, &str)>, Status> {
        let topics = |board| self.records.topics.iter().filter(move |t| t.board == board);
        let shelved = |on| self.records.articles.iter().filter(move |a| a.shelf == on);
        let dated = |a: &Article| u16::from(a.month) << 8 | u16::from(a.day);
        Ok(match kind {
            0 => (1..)
                .zip(BOARDS)
                .map(|(id, name)| (id, small(topics(id).count()), name))
                .collect(),
            1 => {
                if !(1..=BOARDS.len()).contains(&usize::from(board)) {
                    return Err(Status::NotFound);
                }
                let mut found: Vec<&Topic> = topics(board).collect();
                found.sort_by_key(|topic| std::cmp::Reverse(topic.activity()));
                found
                    .into_iter()
                    .map(|t| (t.id, small(t.posts.len()), t.title.as_str()))
                    .collect()
            }
            2 | 3 => {
                let wanted = if kind == 2 { Shelf::News } else { Shelf::Pages };
                let mut found: Vec<_> = shelved(wanted)
                    .map(|a| (a.id, dated(a), a.title.as_str()))
                    .collect();
                found.reverse();
                found
            }
            4 => shelved(Shelf::Downloads)
                .map(|a| (a.id, small(file_of(a).len()), a.title.as_str()))
                .collect(),
            _ => return Err(Status::BadRequest),
        })
    }

    fn list(&self, request: &mut Reader) -> Answer {
        let mut read = || {
            let asked = (request.u8()?, request.u16()?, request.u16()?, request.u8()?);
            request.end()?;
            Some(asked)
        };
        let (kind, board, start, count) = read().ok_or(Status::BadRequest)?;
        // Only topics are listed by board.
        if kind != 1 && board != 0 {
            return Err(Status::BadRequest);
        }
        let items = self.items(kind, board)?;
        let wanted = page(&items, start, count, MOST_ITEMS);
        let mut body = Writer::default();
        body.u8(kind);
        body.u16(board);
        body.u16(start);
        body.u16(small(items.len()));
        body.count(wanted.len());
        for &(id, extra, title) in wanted {
            body.u16(id);
            body.u16(extra);
            body.string(title);
        }
        Ok((ITEMS, body))
    }

    fn article(&self, on: Shelf, id: u16) -> Result<&Article, Status> {
        self.records
            .articles
            .iter()
            .find(|a| a.shelf == on && a.id == id)
            .ok_or(Status::NotFound)
    }

    fn read(&self, request: &mut Reader) -> Answer {
        let mut read = || {
            let asked = (request.u8()?, request.u16()?, request.u16()?, request.u8()?);
            request.end()?;
            Some(asked)
        };
        let (what, id, start, count) = read().ok_or(Status::BadRequest)?;
        let mut body = Writer::default();
        let on = match what {
            0 => return self.posts(id, start, count),
            1 => Shelf::News,
            2 => Shelf::Pages,
            _ => return Err(Status::BadRequest),
        };
        let article = self.article(on, id)?;
        body.u8(what);
        body.u16(id);
        body.u16(start);
        body.u16(small(article.lines.len()));
        body.string(&article.title);
        body.lines(page(&article.lines, start, count, MOST_LINES));
        Ok((TEXT, body))
    }

    fn posts(&self, id: u16, start: u16, count: u8) -> Answer {
        let topic = self
            .records
            .topics
            .iter()
            .find(|topic| topic.id == id)
            .ok_or(Status::NotFound)?;
        let wanted = page(&topic.posts, start, count, MOST_POSTS);
        let mut body = Writer::default();
        body.u16(id);
        body.u16(start);
        body.u16(small(topic.posts.len()));
        body.string(&topic.title);
        body.count(wanted.len());
        for (number, post) in (usize::from(start) + 1..).zip(wanted) {
            // Loading a post checks that its member is known.
            let member = &self.records.members[&post.member];
            body.u16(small(number));
            body.string(&member.handle);
            body.bytes(&member.face);
            body.u8(post.month);
            body.u8(post.day);
            body.lines(&post.lines);
        }
        Ok((POSTS, body))
    }

    /// The topic and place in it of a submission already posted, so that sending it again adds
    /// nothing. Everything in it has to match: a save that was lost sets the cartridge's count back.
    fn already(
        &self,
        caller: u32,
        submission: u32,
        target: u16,
        title: Option<&str>,
        lines: &[String],
    ) -> Option<(&Topic, usize)> {
        let same = |post: &Post| {
            post.member == caller && post.submission == submission && post.lines == lines
        };
        self.records.topics.iter().find_map(|topic| {
            // A new topic is its first post. A reply is any post but the one that opened a topic.
            let opening = usize::from(topic.id >= FIRST_ADDED_TOPIC);
            let posts = || topic.posts.iter().enumerate();
            let found = title.map_or_else(
                || {
                    posts()
                        .skip(opening)
                        .find(|(_, post)| topic.id == target && same(post))
                },
                |title| {
                    let named = opening == 1 && topic.board == target && topic.title == title;
                    posts().next().filter(|(_, post)| named && same(post))
                },
            );
            Some((topic, found?.0))
        })
    }

    fn post(&mut self, caller: u32, kind: u8, request: &mut Reader) -> Answer {
        let mut read = || {
            let submission = request.u32()?;
            let target = request.u16()?;
            let title = if kind == NEWTOPIC {
                Some(request.string()?)
            } else {
                None
            };
            let lines = request.lines()?;
            request.end()?;
            Some((submission, target, title, lines))
        };
        let (submission, target, title, lines) = read().ok_or(Status::BadRequest)?;
        if !self.records.members.contains_key(&caller) {
            return Err(Status::NotRegistered);
        }
        let fits = (1..=POST_LINES).contains(&lines.len())
            && lines.iter().all(|line| is_text(line, LINE_WIDTH));
        // Submission 0 marks what came with the archive.
        if !fits || submission == 0 || title.as_ref().is_some_and(|t| !is_name(t, TITLE_LENGTH)) {
            return Err(Status::BadField);
        }
        if let Some((topic, index)) =
            self.already(caller, submission, target, title.as_deref(), &lines)
        {
            let answer = if kind == NEWTOPIC {
                topic.id
            } else {
                small(index + 1)
            };
            return Ok(result(kind, Status::Done, answer));
        }

        let now = (self.clock)();
        let mut addition = String::new();
        let (topic, answer) = if let Some(title) = title {
            if !(1..=BOARDS.len()).contains(&usize::from(target)) {
                return Err(Status::NotFound);
            }
            let highest = self.records.topics.iter().map(|topic| topic.id).max();
            let id = highest
                .map_or(0, |id| id.saturating_add(1))
                .max(FIRST_ADDED_TOPIC);
            if id == u16::MAX {
                return Err(Status::Full);
            }
            addition = format!("topic {id} {target} {title}\n");
            (id, id)
        } else {
            let topic = self.records.topics.iter().find(|topic| topic.id == target);
            let posts = topic.ok_or(Status::NotFound)?.posts.len();
            if posts >= MOST_PER_TOPIC {
                return Err(Status::Full);
            }
            (target, small(posts + 1))
        };
        let _ = writeln!(
            addition,
            "post {topic} {:02}-{:02} {caller} {submission}",
            now.month, now.day
        );
        for line in &lines {
            let _ = writeln!(addition, "|{line}");
        }
        self.add(&addition)?;
        Ok(result(kind, Status::Done, answer))
    }

    fn fetch(&self, request: &mut Reader) -> Answer {
        let id = request
            .u16()
            .filter(|_| request.end().is_some())
            .ok_or(Status::BadRequest)?;
        let file = file_of(self.article(Shelf::Downloads, id)?);
        let mut body = Writer::default();
        body.u16(id);
        body.u32(u32::try_from(file.len()).map_err(|_| Status::Full)?);
        body.bytes(&file);
        body.u32(crc32(&file));
        Ok((FILE, body))
    }
}

/// The bytes of a download.
fn file_of(article: &Article) -> Cow<'_, [u8]> {
    let text = || Cow::Owned(article.lines.join("\n").into_bytes());
    article.file.as_deref().map_or_else(text, Cow::Borrowed)
}

/// The CRC-32 that zlib computes.
#[must_use]
pub fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, &byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0xEDB8_8320 & 0_u32.wrapping_sub(crc & 1))
        })
    })
}

impl Service for Sircnet {
    fn new_call(&mut self) {
        self.caller = None;
    }

    fn answer(&mut self, request: &Message) -> (Message, bool) {
        let (kind, body) = self
            .respond(request.kind, &mut Reader::new(&request.body))
            .unwrap_or_else(|status| result(request.kind, status, 0));
        let message = Message { kind, body: body.0 };
        (message, kind == GOODBYE)
    }
}

#[cfg(test)]
mod tests;
