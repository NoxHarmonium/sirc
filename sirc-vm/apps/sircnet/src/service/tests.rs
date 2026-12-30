use std::fs;
use std::path::PathBuf;

use super::*;

const ME: u32 = 12_345_678;

fn clock() -> Stamp {
    Stamp {
        month: 7,
        day: 9,
        hour: 13,
        minute: 5,
    }
}

fn open(file: Option<&Path>) -> Sircnet {
    Sircnet::open(file, Box::new(clock)).unwrap()
}

fn ask(service: &mut Sircnet, kind: u8, body: &Writer) -> (u8, Vec<u8>) {
    let (reply, _) = service.answer(&Message {
        kind,
        body: body.0.clone(),
    });
    (reply.kind, reply.body)
}

fn status(service: &mut Sircnet, kind: u8, body: &Writer) -> (u8, u16) {
    let (reply, bytes) = ask(service, kind, body);
    assert_eq!((reply, bytes[0]), (RESULT, kind));
    (bytes[1], u16::from_be_bytes([bytes[2], bytes[3]]))
}

fn hello(id: u32) -> Writer {
    let mut body = Writer::default();
    body.bytes(&[PROTOCOL_VERSION, 1, 0]);
    body.u32(id);
    body
}

fn profile(handle: &str) -> Writer {
    let mut body = Writer::default();
    body.string(handle);
    body.bytes(&[1, 2, 3, 4, 5, 6]);
    body
}

fn new_topic(number: u32, title: &str, line: &str) -> Writer {
    let mut body = Writer::default();
    body.u32(number);
    body.u16(2);
    body.string(title);
    body.lines(&[line.to_string()]);
    body
}

fn reply_to(number: u32, topic: u16, line: &str) -> Writer {
    let mut body = Writer::default();
    body.u32(number);
    body.u16(topic);
    body.lines(&[line.to_string()]);
    body
}

fn asking(first: u8, id: u16, start: u16, count: u8) -> Writer {
    let mut body = Writer::default();
    body.u8(first);
    body.u16(id);
    body.u16(start);
    body.u8(count);
    body
}

fn registered() -> Sircnet {
    let mut service = open(None);
    ask(&mut service, HELLO, &hello(ME));
    assert_eq!(status(&mut service, PROFILE, &profile("Sam")), (0, 0));
    service
}

#[test]
fn hello_says_the_time_and_who_is_known() {
    let mut service = open(None);
    let (kind, body) = ask(&mut service, HELLO, &hello(19_930_001));
    assert_eq!(kind, WELCOME);
    assert_eq!(body[..9], [1, 0x07, 0xCA, 7, 9, 13, 5, 1, 5]);
    assert_eq!(&body[9..14], b"OWNER");
    let (_, body) = ask(&mut service, HELLO, &hello(ME));
    assert_eq!(body[7..], [0, 0, 0, 0, 0, 0, 0, 0]);
}

#[test]
fn requests_out_of_turn_or_malformed_are_refused() {
    let mut service = open(None);
    let list = asking(0, 0, 0, 9);
    assert_eq!(status(&mut service, LIST, &list), (4, 0));
    assert_eq!(status(&mut service, HELLO, &Writer::default()), (7, 0));
    assert_eq!(status(&mut service, HELLO, &hello(u32::MAX)), (2, 0));
    assert_eq!(status(&mut service, 0x30, &Writer::default()), (7, 0));
    ask(&mut service, HELLO, &hello(ME));
    assert_eq!(status(&mut service, POST, &reply_to(1, 1, "hi")), (5, 0));
    assert_eq!(status(&mut service, PROFILE, &profile("owner")), (1, 0));
    assert_eq!(status(&mut service, PROFILE, &profile(" x")), (2, 0));
    assert_eq!(status(&mut service, READ, &asking(0, 99, 0, 1)), (3, 0));
    service.new_call();
    assert_eq!(status(&mut service, LIST, &list), (4, 0));
}

#[test]
fn a_post_sent_again_is_not_posted_twice() {
    let mut service = registered();
    let topic = new_topic(1, "A topic", "first");
    assert_eq!(status(&mut service, NEWTOPIC, &topic), (0, 1000));
    assert_eq!(status(&mut service, NEWTOPIC, &topic), (0, 1000));
    let reply = reply_to(2, 1000, "second");
    assert_eq!(status(&mut service, POST, &reply), (0, 2));
    assert_eq!(status(&mut service, POST, &reply), (0, 2));
    // The same number with other words is a cartridge that lost its count, not a repeat.
    assert_eq!(
        status(&mut service, POST, &reply_to(2, 1000, "other")),
        (0, 3)
    );
    assert_eq!(
        status(&mut service, POST, &reply_to(3, 1000, "bad\nline")),
        (2, 0)
    );
    // Nor is the same number under another title, or for another topic.
    let retitled = new_topic(1, "Another", "first");
    assert_eq!(status(&mut service, NEWTOPIC, &retitled), (0, 1001));
    assert_eq!(
        status(&mut service, POST, &reply_to(2, 2, "second")),
        (0, 2)
    );
}

#[test]
fn the_newest_activity_is_listed_first_and_posts_can_be_read() {
    let mut service = registered();
    assert_eq!(status(&mut service, POST, &reply_to(1, 2, "bump")).0, 0);
    status(&mut service, NEWTOPIC, &new_topic(2, "New", "hello"));
    let (kind, body) = ask(&mut service, LIST, &asking(1, 2, 0, 1));
    assert_eq!(kind, ITEMS);
    assert_eq!(body[..12], [1, 0, 2, 0, 0, 0, 2, 1, 0x03, 0xE8, 0, 1]);

    let (kind, body) = ask(&mut service, READ, &asking(0, 1000, 0, 8));
    assert_eq!(kind, POSTS);
    let mut expected = Writer::default();
    for number in [1000, 0, 1] {
        expected.u16(number);
    }
    expected.string("New");
    expected.u8(1);
    expected.u16(1);
    expected.string("Sam");
    expected.bytes(&[1, 2, 3, 4, 5, 6, 7, 9]);
    expected.lines(&["hello".to_string()]);
    assert_eq!(body, expected.0);
}

#[test]
fn articles_and_downloads_can_be_had() {
    let mut service = registered();
    let (kind, body) = ask(&mut service, READ, &asking(2, 1, 0, 64));
    assert_eq!(kind, TEXT);
    assert!(body.ends_with(b"(Placeholder announcement.)"));

    let mut wanted = Writer::default();
    wanted.u16(1);
    let (kind, body) = ask(&mut service, FETCH, &wanted);
    assert_eq!(kind, FILE);
    let file = b"(Placeholder file.)";
    assert_eq!(body[6..6 + file.len()], *file);
    assert_eq!(body[6 + file.len()..], crc32(file).to_be_bytes());
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn a_binary_download_is_listed_and_sent_intact_at_the_limit() {
    use crate::records::DOWNLOAD_BYTES;

    let mut service = registered();
    let start = small(service.items(4, 0).unwrap().len());
    let data: Vec<u8> = (0..=255).cycle().take(DOWNLOAD_BYTES).collect();
    service.offer("Binary", data.clone()).unwrap();
    let (kind, body) = ask(&mut service, LIST, &asking(4, 0, start, 1));
    assert_eq!(kind, ITEMS);
    let mut items = Reader::new(&body);
    assert_eq!(items.u8(), Some(4));
    assert_eq!(items.u16(), Some(0));
    assert_eq!(items.u16(), Some(start));
    assert_eq!(items.u16(), Some(start + 1));
    assert_eq!(items.u8(), Some(1));
    let id = items.u16().unwrap();
    assert_eq!(items.u16(), Some(small(data.len())));
    assert_eq!(items.string().as_deref(), Some("Binary"));
    assert!(items.end().is_some());

    let mut request = Writer::default();
    request.u16(id);
    let (kind, body) = ask(&mut service, FETCH, &request);
    assert_eq!(kind, FILE);
    let mut file = Reader::new(&body);
    assert_eq!(file.u16(), Some(id));
    assert_eq!(file.u32(), Some(u32::try_from(data.len()).unwrap()));
    assert_eq!(file.take(data.len()), Some(data.as_slice()));
    assert_eq!(file.u32(), Some(crc32(&data)));
    assert!(file.end().is_some());
}

/// A data file in a directory of its own, which goes when dropped.
fn scratch() -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("data.txt");
    (directory, path)
}

fn join(service: &mut Sircnet, id: u32, handle: &str) -> (u8, u16) {
    ask(service, HELLO, &hello(id));
    status(service, PROFILE, &profile(handle))
}

#[test]
fn what_is_added_is_there_next_time() {
    let (_directory, path) = scratch();
    let mut service = open(Some(&path));
    join(&mut service, ME, "Sam");
    status(&mut service, NEWTOPIC, &new_topic(1, "Kept", " spaced "));
    drop(service);

    let service = open(Some(&path));
    let topic = service.records.topics.last().unwrap();
    assert_eq!(
        (topic.title.as_str(), topic.posts[0].lines[0].as_str()),
        ("Kept", " spaced ")
    );
    assert_eq!(service.records.members[&ME].handle, "Sam");
}

#[test]
fn a_file_with_no_last_newline_can_still_be_added_to() {
    let (_directory, path) = scratch();
    fs::write(&path, "member 9 000000 Alice").unwrap();
    assert_eq!(join(&mut open(Some(&path)), 9, "Bob"), (0, 0));
    assert_eq!(open(Some(&path)).records.members[&9].handle, "Bob");
}

#[test]
fn one_service_holds_a_file_and_a_change_by_hand_is_kept() {
    let (_directory, path) = scratch();
    let mut service = open(Some(&path));
    let second = Sircnet::open(Some(&path), Box::new(clock));
    assert_eq!(second.err().unwrap().kind(), ErrorKind::WouldBlock);
    join(&mut service, ME, "Sam");
    let edited = fs::read_to_string(&path).unwrap() + "# mine\n";
    fs::write(&path, &edited).unwrap();
    assert_eq!(status(&mut service, PROFILE, &profile("Max")), (6, 0));
    assert_eq!(fs::read_to_string(&path).unwrap(), edited);
}

#[cfg(unix)]
#[test]
fn saving_leaves_a_link_and_the_files_beside_it_alone() {
    let (directory, path) = scratch();
    let real = directory.path().join("real.txt");
    let beside = directory.path().join("real.txt.new");
    fs::write(&real, "").unwrap();
    fs::write(&beside, "mine").unwrap();
    std::os::unix::fs::symlink(&real, &path).unwrap();
    assert_eq!(join(&mut open(Some(&path)), ME, "Sam"), (0, 0));
    assert!(path.is_symlink());
    assert!(fs::read_to_string(&real).unwrap().contains("Sam"));
    assert_eq!(fs::read_to_string(&beside).unwrap(), "mine");
}

#[test]
fn the_newline_that_is_added_counts_towards_the_limit() {
    let (_directory, path) = scratch();
    let addition = "member 9 000000 Bob\n";
    // A comment, with no newline, that leaves room for the addition and nothing else.
    let held = "#".repeat(MOST_ADDED - addition.len());
    fs::write(&path, &held).unwrap();
    assert_eq!(join(&mut open(Some(&path)), 9, "Bob"), (6, 0));
    assert_eq!(fs::read_to_string(&path).unwrap(), held);
}

#[test]
fn only_topics_are_listed_by_board() {
    let mut service = registered();
    for kind in [0, 2, 3, 4] {
        assert_eq!(status(&mut service, LIST, &asking(kind, 1, 0, 1)), (7, 0));
    }
}
