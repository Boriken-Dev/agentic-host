// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The contract of the kinds: each kind's table hash is pinned and `agentic-host.kinds.json` is what this build
//! describes. A change that moves either breaks every provider already built, so it is made on purpose:
//!
//! ```text
//! GUATIAO_WRITE_HEADER=1 cargo test -p agentic-host --test kinds
//! ```
//!
//! rewrites the description, and the pinned hashes below are then updated by hand in the same commit.

use std::path::PathBuf;

use agentic_host::ask::{AskedVtable, AskerVtable, Identity, Question};
use agentic_host::environment::{
    Approval, Call, CallAnswer, Capability, EnvironmentInfo, EnvironmentVtable, State,
};
use agentic_host::exec::{ExecSourceVtable, ProcessVtable};
use agentic_host::files::{DirReaderVtable, DirectoryVtable, FileVtable, FilesSourceVtable};
use agentic_host::guatiao::library::Kind;
use agentic_host::guatiao::{Alloc, Schema};
use agentic_host::model::{
    Delivery, DirEntryModel, Ending, EnvVar, ExecStart, FileStat, LineModel, Notice, OpenModel,
    ProgramSpec, SourceInfo, TerminalExit, TerminalOpen, TimeModel, VfsStat,
};
use agentic_host::spawner::{
    ErrorOutput, FileInfo, HarnessNotice, LinkState, NoticeKind, ProcessExit, ProcessSpawnerVtable,
    SpawnSpec, SpawnedProcessVtable, SpawnerInfo, TerminalSize,
};
use agentic_host::terminal::{TerminalSourceVtable, TerminalVtable};
use guatiao_serde::Presentation;
use guatiao_serde::text::json;

/// The floor hash of each kind: FNV-1a over every slot's signature.
const HASHES: [(&str, u32); 13] = [
    ("host_terminal", 4_168_119_332),
    ("host_terminal_session", 1_879_845_119),
    ("host_exec", 3_687_812_134),
    ("host_exec_process", 3_762_830_037),
    ("host_files", 3_433_662_462),
    ("host_directory", 4_168_229_759),
    ("host_dir_reader", 3_339_468_807),
    ("host_file", 316_669_372),
    ("environment", 543_336_198),
    ("process_spawner", 4_038_904_472),
    ("spawned_process", 3_306_532_587),
    ("host_asker", 1_507_931_759),
    ("host_asked", 3_331_450_061),
];

/// The hash of each later generation of the kinds that grew, by the word's place in the table.
const GROWN: [(&str, &[u32]); 2] = [
    ("host_terminal", &[3_574_867_261]),
    ("host_terminal_session", &[2_655_871_301, 577_826_622]),
];

fn actual() -> [(&'static str, u32); 13] {
    [
        ("host_terminal", TerminalSourceVtable::FLOOR_HASH),
        ("host_terminal_session", TerminalVtable::FLOOR_HASH),
        ("host_exec", ExecSourceVtable::FLOOR_HASH),
        ("host_exec_process", ProcessVtable::FLOOR_HASH),
        ("host_files", FilesSourceVtable::FLOOR_HASH),
        ("host_directory", DirectoryVtable::FLOOR_HASH),
        ("host_dir_reader", DirReaderVtable::FLOOR_HASH),
        ("host_file", FileVtable::FLOOR_HASH),
        ("environment", EnvironmentVtable::FLOOR_HASH),
        ("process_spawner", ProcessSpawnerVtable::FLOOR_HASH),
        ("spawned_process", SpawnedProcessVtable::FLOOR_HASH),
        ("host_asker", AskerVtable::FLOOR_HASH),
        ("host_asked", AskedVtable::FLOOR_HASH),
    ]
}

/// The schema of each model a slot's `value` carries, by name: what a provider written in another language reads.
fn models() -> String {
    fn one<T: Schema>(name: &str) -> String {
        let schema = T::schema_in(Alloc::rust()).expect("a model describes itself");
        let text = json::to_string(&schema, Presentation::new()).expect("written");
        format!("\"{name}\":{text}")
    }
    [
        one::<SourceInfo>("SourceInfo"),
        one::<EnvVar>("EnvVar"),
        one::<ProgramSpec>("ProgramSpec"),
        one::<TerminalOpen>("TerminalOpen"),
        one::<TerminalExit>("TerminalExit"),
        one::<Delivery>("Delivery"),
        one::<ExecStart>("ExecStart"),
        one::<TimeModel>("TimeModel"),
        one::<FileStat>("FileStat"),
        one::<DirEntryModel>("DirEntryModel"),
        one::<OpenModel>("OpenModel"),
        one::<VfsStat>("VfsStat"),
        one::<Capability>("Capability"),
        one::<State>("State"),
        one::<Approval>("Approval"),
        one::<EnvironmentInfo>("EnvironmentInfo"),
        one::<Call>("Call"),
        one::<CallAnswer>("CallAnswer"),
        one::<SpawnerInfo>("SpawnerInfo"),
        one::<SpawnSpec>("SpawnSpec"),
        one::<ErrorOutput>("ErrorOutput"),
        one::<TerminalSize>("TerminalSize"),
        one::<ProcessExit>("ProcessExit"),
        one::<LinkState>("LinkState"),
        one::<FileInfo>("FileInfo"),
        one::<NoticeKind>("NoticeKind"),
        one::<HarnessNotice>("HarnessNotice"),
        one::<Question>("Question"),
        one::<Identity>("Identity"),
        one::<Notice>("Notice"),
        one::<LineModel>("LineModel"),
        one::<Ending>("Ending"),
    ]
    .join(",")
}

fn rendered() -> String {
    let kinds = [
        TerminalSourceVtable::description(),
        TerminalVtable::description(),
        ExecSourceVtable::description(),
        ProcessVtable::description(),
        FilesSourceVtable::description(),
        DirectoryVtable::description(),
        DirReaderVtable::description(),
        FileVtable::description(),
        EnvironmentVtable::description(),
        ProcessSpawnerVtable::description(),
        SpawnedProcessVtable::description(),
        AskerVtable::description(),
        AskedVtable::description(),
    ];
    let document = format!(
        "{{\"kinds\":[{}],\"models\":{{{}}}}}",
        kinds.join(","),
        models()
    );
    let value = json::from_str(&document, Alloc::rust(), Presentation::new())
        .expect("a kind's description is JSON");
    let mut text = json::to_string_pretty(&value, Presentation::new()).expect("written");
    text.push('\n');
    text
}

fn committed_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("agentic-host.kinds.json")
}

#[test]
fn the_committed_description_is_what_this_build_describes() {
    let path = committed_path();
    let fresh = rendered();
    if std::env::var_os("GUATIAO_WRITE_HEADER").is_some() {
        std::fs::write(&path, &fresh).expect("the description is written");
    }
    let committed = std::fs::read_to_string(&path).expect("the kind description is committed");
    assert!(
        committed.replace("\r\n", "\n") == fresh,
        "the committed kind description is not what this build describes. If the change is meant to break providers \
         already built, regenerate it:\n  GUATIAO_WRITE_HEADER=1 cargo test -p agentic-host --test kinds"
    );
}

#[test]
fn each_kinds_table_hash_is_the_pinned_one() {
    for ((name, want), (_, have)) in HASHES.iter().zip(actual().iter()) {
        assert_eq!(
            have, want,
            "the `{name}` kind's table hash changed (now {have}): a provider built before this fails to load. Pin the \
             new hash in the commit that means to break providers"
        );
    }
}

#[test]
fn each_later_generations_hash_is_the_pinned_one() {
    fn hashes<K: Kind + ?Sized>() -> Vec<u32> {
        K::GENERATIONS.iter().map(|(_, hash)| *hash).collect()
    }
    let actual = [
        hashes::<dyn agentic_host::TerminalSource>(),
        hashes::<dyn agentic_host::Terminal>(),
    ];
    for ((name, want), have) in GROWN.iter().zip(actual.iter()) {
        assert_eq!(
            have.as_slice(),
            *want,
            "the slots `{name}` appended changed: a provider built with them is no longer read as having them"
        );
    }
}

#[test]
fn a_description_carries_the_hash_a_provider_writes() {
    for (description, hash) in [
        (
            ExecSourceVtable::description(),
            ExecSourceVtable::FLOOR_HASH,
        ),
        (DirectoryVtable::description(), DirectoryVtable::FLOOR_HASH),
        (
            EnvironmentVtable::description(),
            EnvironmentVtable::FLOOR_HASH,
        ),
        (
            ProcessSpawnerVtable::description(),
            ProcessSpawnerVtable::FLOOR_HASH,
        ),
    ] {
        assert!(
            description.contains(&format!("\"floor_hash\":{hash},")),
            "{description}"
        );
    }
}

#[test]
fn the_description_types_every_model_a_slot_carries() {
    let text =
        std::fs::read_to_string(committed_path()).expect("the kind description is committed");
    for model in [
        "SourceInfo",
        "TerminalOpen",
        "ExecStart",
        "FileStat",
        "EnvironmentInfo",
        "SpawnSpec",
        "SpawnerInfo",
    ] {
        assert!(text.contains(&format!("\"{model}\"")), "{model}");
    }
    for kind in [
        "\"host_exec\"",
        "\"host_files\"",
        "\"host_terminal\"",
        "\"environment\"",
        "\"process_spawner\"",
    ] {
        assert!(text.contains(kind), "{kind}");
    }
    assert!(!text.contains("bohio"), "no kind keeps its old name");
    for word in agentic_host::vocab::signal::ALL {
        assert!(!word.is_empty() && word == word.to_lowercase());
    }
}
