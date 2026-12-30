// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a file handle of the `node` provider costs the node and what it tells: the node is Bohío's own, served in this
//! process on loopback TCP, and its disk (`support/disk.rs`) counts the files it opens and holds, one for each stream.

#![forbid(unsafe_code)]

#[path = "support/disk.rs"]
mod support_disk;
#[path = "support/host.rs"]
mod support_host;

use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use agentic_host::files::{failure_kind, word};
use agentic_host::guatiao::Status;
use agentic_host::guatiao::library::Object;
use agentic_host::model::{OpenModel, TimeModel};
use agentic_host::{Directory, Environment, File};
use agentic_host_bohio::{Node, NodeSettings};
use bohio::config::{FilesystemConfig, NodeConfig, Span};
use bohio::policy::{Grant, Permission};
use support_disk::Disk;
use support_host::Host;

const PIECE: usize = 64 * 1024;

/// A node, an environment over a link to it and a directory both sides see.
struct Rig {
    host: Option<Host>,
    disk: Disk,
    dir: Object<dyn Directory>,
    here: PathBuf,
    _tmp: tempfile::TempDir,
}

impl Rig {
    fn new() -> Self {
        Self::with(FilesystemConfig::default(), NodeSettings::default())
    }

    fn with(filesystem: FilesystemConfig, settings: NodeSettings) -> Self {
        let tmp = tempfile::tempdir().expect("a directory");
        let disk = Disk::new();
        let config = NodeConfig {
            filesystem,
            ..NodeConfig::default()
        };
        let host = Host::start_serving(config, disk.sources());
        let grant = Grant::allowing([Permission::Info, Permission::FsRead, Permission::FsWrite])
            .with_fs_roots([tmp.path()]);
        let node = Node::over(Arc::new(host.link(grant)), settings).expect("an environment");
        let dir = node
            .open_dir(&tmp.path().to_string_lossy())
            .expect("the directory");
        Self {
            host: Some(host),
            disk,
            dir,
            here: tmp.path().to_owned(),
            _tmp: tmp,
        }
    }

    fn create(&self, name: &str) -> Object<dyn File> {
        let options = OpenModel::default()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true);
        self.dir.open_file(name, options).expect("created")
    }

    /// The file `name` holding `bytes`, put there on this side, open to read and write.
    fn holding(&self, name: &str, bytes: &[u8]) -> Object<dyn File> {
        std::fs::write(self.here.join(name), bytes).expect("written here");
        let options = OpenModel::default().read(true).write(true);
        self.dir.open_file(name, options).expect("opened")
    }

    fn content(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.here.join(name)).expect("read here")
    }

    /// Waits until the node holds at most `most` files open.
    fn settles(&self, most: usize) {
        let until = Instant::now() + Duration::from_secs(10);
        while self.disk.open() > most {
            assert!(
                Instant::now() < until,
                "the node still holds {} files open",
                self.disk.open()
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Bytes no two places of which look alike.
fn bytes(count: usize) -> Vec<u8> {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut all = Vec::with_capacity(count + 8);
    while all.len() < count {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        all.extend_from_slice(&seed.to_le_bytes());
    }
    all.truncate(count);
    all
}

fn piece(data: &[u8], at: usize) -> &[u8] {
    &data[at * PIECE..(at + 1) * PIECE]
}

fn write(file: &dyn File, offset: usize, data: &[u8]) {
    let wrote = file.write_at(offset as u64, data).expect("written");
    assert_eq!(wrote, data.len() as u64);
}

fn read(file: &dyn File, offset: usize, count: usize) -> Vec<u8> {
    let mut buffer = vec![0_u8; count];
    let got = file.read_at(offset as u64, &mut buffer).expect("read");
    buffer.truncate(usize::try_from(got).expect("a count"));
    buffer
}

#[test]
fn a_copy_in_order_is_a_handful_of_streams_whatever_its_pieces_are() {
    let rig = Rig::new();
    let data = bytes(8 * 1024 * 1024 + 5);
    let file = rig.create("copy");
    for (at, piece) in data.chunks(PIECE).enumerate() {
        write(&*file, at * PIECE, piece);
    }
    drop(file);
    let opens = rig.disk.opened();
    assert!(opens <= 4, "the node opened {opens} files for a copy to it");
    assert!(rig.content("copy") == data, "other bytes arrived");

    let file = rig
        .dir
        .open_file("copy", OpenModel::read_only())
        .expect("opened");
    let mut back = Vec::new();
    loop {
        let piece = read(&*file, back.len(), PIECE);
        if piece.is_empty() {
            break;
        }
        back.extend(piece);
    }
    let opens = rig.disk.opened();
    assert!(
        opens <= 4,
        "the node opened {opens} files for a copy from it"
    );
    assert!(back == data, "other bytes came back");
}

#[test]
fn a_read_or_a_write_elsewhere_is_right_and_closes_the_stream_that_was_open() {
    let rig = Rig::new();
    let mut data = bytes(8 * 1024 * 1024);
    let file = rig.holding("file", &data);
    for at in 0..4 {
        assert!(read(&*file, at * PIECE, PIECE) == piece(&data, at));
    }
    assert_eq!(rig.disk.open(), 1, "the stream of the reads in order");
    for offset in [5_500_000, 17, 900_001, 0, data.len() - 9] {
        let end = (offset + PIECE).min(data.len());
        assert!(
            read(&*file, offset, PIECE) == data[offset..end],
            "read at {offset}"
        );
    }
    assert!(read(&*file, data.len(), 10).is_empty(), "the end");
    assert!(read(&*file, data.len() + 5000, 10).is_empty(), "past it");
    rig.settles(0);

    let new = bytes(5 * PIECE);
    for at in 0..3 {
        write(&*file, at * PIECE, piece(&new, at));
    }
    data[..3 * PIECE].copy_from_slice(&new[..3 * PIECE]);
    assert_eq!(rig.disk.open(), 1, "the stream of the writes in order");
    for offset in [1_000_003, 40, 1_900_000] {
        let part = &new[offset % 100..][..70_000];
        write(&*file, offset, part);
        data[offset..offset + part.len()].copy_from_slice(part);
    }
    rig.settles(0);
    assert!(rig.content("file") == data);
}

#[test]
fn reads_and_writes_mixed_on_one_handle_see_each_other() {
    let rig = Rig::new();
    let mut data = bytes(1024 * 1024);
    let file = rig.holding("file", &data);
    // A stream of reads is open and the bytes after them are on their way.
    for at in 0..4 {
        read(&*file, at * PIECE, PIECE);
    }
    let new = vec![7_u8; PIECE];
    write(&*file, 4 * PIECE, &new);
    data[4 * PIECE..5 * PIECE].copy_from_slice(&new);
    assert!(
        read(&*file, 4 * PIECE, 2 * PIECE) == data[4 * PIECE..6 * PIECE],
        "a read sees the write before it"
    );
    // A stream of writes is open, and what each wrote is read at once.
    for at in 6..10 {
        write(&*file, at * PIECE, &new);
        assert!(read(&*file, at * PIECE, PIECE) == new, "piece {at}");
    }
    file.set_len(10).expect("cut");
    assert_eq!(read(&*file, 0, PIECE), data[..10]);
    assert_eq!(file.stat().expect("described").size, 10);
}

#[test]
fn a_write_has_arrived_when_it_answers() {
    let rig = Rig::new();
    let data = bytes(6 * PIECE);
    let file = rig.create("file");
    for at in 0..6 {
        write(&*file, at * PIECE, piece(&data, at));
        assert!(
            rig.content("file") == data[..(at + 1) * PIECE],
            "piece {at} is in the file before the next"
        );
    }
}

#[test]
fn a_write_the_nodes_disk_refuses_fails_the_call_that_brought_it() {
    let rig = Rig::new();
    let data = bytes(6 * PIECE);
    for append in [false, true] {
        rig.disk.full_at(5 * PIECE as u64);
        let options = OpenModel::default().write(true).append(append).create(true);
        let name = format!("append-{append}");
        let file = rig.dir.open_file(&name, options).expect("opened");
        for at in 0..5 {
            write(&*file, at * PIECE, piece(&data, at));
        }
        for _ in 0..2 {
            let error = file
                .write_at(5 * PIECE as u64, piece(&data, 5))
                .expect_err("the disk is full");
            assert_eq!(failure_kind(&error), Some(word::IO), "{error:?}");
        }
        rig.disk.full_at(u64::MAX);
        write(&*file, 5 * PIECE, piece(&data, 5));
        assert!(rig.content(&name) == data, "nothing twice, nothing missing");
    }
}

#[test]
fn an_append_that_may_have_arrived_is_not_sent_again() {
    let rig = Rig::new();
    let options = OpenModel::default().append(true).create(true);
    let file = rig.dir.open_file("file", options).expect("opened");
    for part in [b"one ", b"two "] {
        write(&*file, 0, part);
    }
    assert_eq!(rig.disk.open(), 1, "a stream that stays open");
    rig.disk.fail_after_next();
    let error = file.write_at(0, b"six ").expect_err("the disk failed");
    assert_eq!(failure_kind(&error), Some(word::IO), "{error:?}");
    assert_eq!(rig.content("file"), b"one two six ");
    write(&*file, 0, b"ten ");
    assert_eq!(rig.content("file"), b"one two six ten ");
}

#[test]
fn a_node_that_goes_away_fails_the_next_read_and_write() {
    let mut rig = Rig::new();
    let data = bytes(8 * 1024 * 1024);
    let reading = rig.holding("read", &data);
    let whole = rig.holding("whole", &data);
    let writing = rig.create("write");
    for at in 0..3 {
        read(&*reading, at * PIECE, PIECE);
        read(&*whole, at * PIECE, PIECE);
        write(&*writing, at * PIECE, piece(&data, at));
    }
    rig.host = None;
    let error = writing
        .write_at(3 * PIECE as u64, &data[..PIECE])
        .expect_err("nobody took it");
    let gone = Status::GUATIAO_ERR_GONE;
    assert_eq!(error.status, gone, "{}", error.message());
    let error = whole
        .read_at(3 * PIECE as u64, &mut vec![0_u8; data.len()])
        .expect_err("a read is short only at the end of the file");
    assert_eq!(error.status, gone, "{}", error.message());
    // Bytes that arrived before the link ended may still be told; an end of the file may not.
    let mut offset = 3 * PIECE as u64;
    let mut buffer = vec![0_u8; PIECE];
    let error = loop {
        match reading.read_at(offset, &mut buffer) {
            Ok(0) => panic!("a lost node is told as the end of the file"),
            Ok(count) => offset += count,
            Err(error) => break error,
        }
    };
    assert_eq!(error.status, gone, "{}", error.message());
    assert!(offset < data.len() as u64);
}

#[test]
fn a_handle_dropped_halfway_leaves_no_stream_open() {
    let rig = Rig::new();
    let data = bytes(8 * 1024 * 1024);
    let reading = rig.holding("read", &data);
    let writing = rig.create("write");
    for at in 0..3 {
        read(&*reading, at * PIECE, PIECE);
        write(&*writing, at * PIECE, piece(&data, at));
    }
    assert_eq!(rig.disk.open(), 2, "a stream each");
    drop(writing);
    assert!(rig.content("write") == data[..3 * PIECE]);
    drop(reading);
    rig.settles(0);
}

#[test]
fn two_handles_on_one_file_do_not_disturb_each_other() {
    let rig = Rig::new();
    let mut data = bytes(8 * 1024 * 1024);
    let first = rig.holding("file", &data);
    let options = OpenModel::default().read(true).write(true);
    let second = rig.dir.open_file("file", options).expect("opened");
    let half = data.len() / 2;
    let new = vec![9_u8; PIECE];
    for at in 0..8 {
        assert!(read(&*first, at * PIECE, PIECE) == piece(&data, at));
        let before = half - PIECE + at * 100;
        assert!(read(&*second, before, 100) == data[before..before + 100]);
        write(&*second, half + at * PIECE, &new);
        data[half + at * PIECE..][..PIECE].copy_from_slice(&new);
    }
    drop(second);
    for at in 8..12 {
        assert!(read(&*first, at * PIECE, PIECE) == piece(&data, at));
    }
    assert!(rig.content("file") == data);

    // Two that append each find the end the other left.
    let append = || {
        let options = OpenModel::default().append(true).create(true);
        rig.dir.open_file("log", options).expect("opened")
    };
    let (one, two) = (append(), append());
    for _ in 0..4 {
        write(&*one, 0, b"one ");
        write(&*two, 0, b"two ");
    }
    assert_eq!(rig.content("log"), b"one two ".repeat(4));
}

#[test]
fn a_stream_the_node_ended_for_being_idle_is_opened_again() {
    let filesystem = FilesystemConfig {
        idle_timeout: Span(Duration::from_millis(1500)),
        ..FilesystemConfig::default()
    };
    let rig = Rig::with(filesystem, NodeSettings::default());
    let data = bytes(8 * 1024 * 1024);
    let reading = rig.holding("read", &data);
    let writing = rig.create("write");
    let options = OpenModel::default().append(true).create(true);
    let appending = rig.dir.open_file("append", options).expect("opened");
    for at in 0..6 {
        if at == 3 {
            assert_eq!(rig.disk.open(), 3, "a stream each");
            rig.settles(0);
        }
        assert!(
            read(&*reading, at * PIECE, PIECE) == piece(&data, at),
            "read {at}"
        );
        write(&*writing, at * PIECE, piece(&data, at));
        write(&*appending, 0, piece(&data, at));
    }
    assert!(rig.content("write") == data[..6 * PIECE]);
    assert!(rig.content("append") == data[..6 * PIECE]);
    // Past what the link holds of a stream that ended.
    rig.settles(0);
    for at in 6..data.len() / PIECE {
        assert!(
            read(&*reading, at * PIECE, PIECE) == piece(&data, at),
            "read {at}"
        );
    }
}

#[test]
fn a_file_that_grows_while_it_is_read_is_followed_and_a_read_is_short_only_at_its_end() {
    let rig = Rig::new();
    let data = bytes(12 * PIECE);
    let file = rig.holding("file", &data[..3 * PIECE]);
    for at in 0..3 {
        assert!(read(&*file, at * PIECE, PIECE) == piece(&data, at));
    }
    assert!(read(&*file, 3 * PIECE, PIECE).is_empty(), "the end");
    std::fs::write(rig.here.join("file"), &data).expect("it grows");
    for at in 3..12 {
        assert!(
            read(&*file, at * PIECE, PIECE) == piece(&data, at),
            "piece {at} of a file that grew"
        );
    }
    assert!(read(&*file, 12 * PIECE, PIECE).is_empty(), "the new end");

    assert!(read(&*file, 0, 13 * PIECE) == data, "more than there is");
    let file = rig
        .dir
        .open_file("file", OpenModel::read_only())
        .expect("opened");
    assert!(read(&*file, 0, 10) == data[..10]);
    assert!(
        read(&*file, 10, 11 * PIECE) == data[10..][..11 * PIECE],
        "past the bytes held"
    );
}

#[test]
fn handles_keep_no_more_streams_than_the_setting_says() {
    let data = bytes(8 * 1024 * 1024);
    let mut settings = NodeSettings::default();
    settings.kept_streams = 2;
    let rig = Rig::with(FilesystemConfig::default(), settings);
    let handles: Vec<_> = (0..5)
        .map(|at| rig.holding(&format!("file-{at}"), &data))
        .collect();
    for round in 0..4 {
        for handle in &handles {
            let offset = round * 100_000;
            assert!(read(&**handle, offset, 100_000) == data[offset..][..100_000]);
        }
    }
    rig.settles(2);

    let mut settings = NodeSettings::default();
    settings.kept_streams = 0;
    let rig = Rig::with(FilesystemConfig::default(), settings);
    let file = rig.create("file");
    for at in 0..4 {
        write(&*file, at * PIECE, piece(&data, at));
        assert!(read(&*file, at * PIECE, PIECE) == piece(&data, at));
        rig.settles(0);
    }
}

#[test]
fn a_node_with_no_transfer_left_gets_back_those_that_handles_only_keep() {
    let filesystem = FilesystemConfig {
        max_transfers: 2,
        max_transfers_per_peer: 2,
        ..FilesystemConfig::default()
    };
    let rig = Rig::with(filesystem, NodeSettings::default());
    let data = bytes(8 * 1024 * 1024);
    let handles: Vec<_> = (0..6)
        .map(|at| rig.holding(&format!("file-{at}"), &data))
        .collect();
    for round in 0..4 {
        for (at, handle) in handles.iter().enumerate() {
            let offset = round * 100_000;
            assert!(
                read(&**handle, offset, 100_000) == data[offset..][..100_000],
                "round {round}, file {at}"
            );
        }
    }
}

#[test]
fn threads_that_share_a_handle_each_read_and_write_their_own_place() {
    let rig = Rig::new();
    let data = bytes(4 * 1024 * 1024);
    let file = rig.create("file");
    let part = data.len() / 4;
    thread::scope(|scope| {
        for (at, mine) in data.chunks(part).enumerate() {
            let file = &file;
            scope.spawn(move || {
                for (nth, bytes) in mine.chunks(PIECE).enumerate() {
                    let offset = at * part + nth * PIECE;
                    write(&**file, offset, bytes);
                    assert!(read(&**file, offset, bytes.len()) == bytes, "at {offset}");
                }
            });
        }
    });
    assert!(rig.content("file") == data);
}

#[test]
fn a_time_set_after_writes_in_order_stays_when_the_handle_closes() {
    let data = bytes(4 * PIECE);
    for (by_handle, sync_writes) in [(true, true), (false, true), (true, false), (false, false)] {
        let filesystem = FilesystemConfig {
            sync_writes,
            ..FilesystemConfig::default()
        };
        let rig = Rig::with(filesystem, NodeSettings::default());
        let file = rig.create("file");
        for at in 0..4 {
            write(&*file, at * PIECE, piece(&data, at));
        }
        let time = Some(TimeModel::new(1_000_000_000, 0));
        if by_handle {
            file.set_modified(TimeModel::new(1_000_000_000, 0))
                .expect("set");
        } else {
            rig.dir.set_times("file", None, time).expect("set");
        }
        drop(file);
        rig.settles(0);
        let modified = std::fs::metadata(rig.here.join("file"))
            .and_then(|metadata| metadata.modified())
            .expect("a time");
        assert_eq!(
            modified.duration_since(SystemTime::UNIX_EPOCH).ok(),
            Some(Duration::from_secs(1_000_000_000)),
            "set by the handle: {by_handle}, each write flushed: {sync_writes}"
        );
    }
}

#[test]
fn a_file_with_open_streams_is_renamed_and_removed_as_one_without() {
    let rig = Rig::new();
    let data = bytes(8 * 1024 * 1024);
    rig.dir.create_dir("below", None, false).expect("made");
    for name in ["read", "write"] {
        let name = format!("below/{name}");
        let file = rig.holding(&name, &data);
        for at in 0..3 {
            if name.ends_with("read") {
                read(&*file, at * PIECE, PIECE);
            } else {
                write(&*file, at * PIECE, piece(&data, at));
            }
        }
        assert_eq!(rig.disk.open(), 1, "a stream is open");
        std::fs::write(rig.here.join("target"), b"old").expect("written here");
        rig.dir.rename(&name, "target", true).expect("renamed");
        assert!(rig.content("target") == data);
        rig.dir.remove_file("target").expect("removed");
        drop(file);
        rig.settles(0);
    }
    rig.dir.remove_dir("below").expect("nothing is left in it");
}
