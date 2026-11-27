// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The two contracts the adapters join are the same contract: every Bohío kind the bridge adapts has the table hash of
//! its host kind, every model the same schema, every shared word the same spelling, and the values each contract keeps
//! for itself (`UNNAMED_SIGNAL`, `Interval`) agree. A change on either side that breaks this fails here, before an
//! adapter converts a model one side cannot read.

use agentic_host::guatiao::{Alloc, Schema};
use guatiao_serde::Presentation;
use guatiao_serde::text::json;

#[test]
fn each_adapted_kind_has_the_table_hash_of_its_host_kind() {
    let pairs = [
        (
            "host_exec",
            agentic_host::exec::ExecSourceVtable::FLOOR_HASH,
            bohio_api::exec::ExecSourceVtable::FLOOR_HASH,
        ),
        (
            "host_exec_process",
            agentic_host::exec::ProcessVtable::FLOOR_HASH,
            bohio_api::exec::ProcessVtable::FLOOR_HASH,
        ),
        (
            "host_files",
            agentic_host::files::FilesSourceVtable::FLOOR_HASH,
            bohio_api::files::FilesSourceVtable::FLOOR_HASH,
        ),
        (
            "host_directory",
            agentic_host::files::DirectoryVtable::FLOOR_HASH,
            bohio_api::files::DirectoryVtable::FLOOR_HASH,
        ),
        (
            "host_dir_reader",
            agentic_host::files::DirReaderVtable::FLOOR_HASH,
            bohio_api::files::DirReaderVtable::FLOOR_HASH,
        ),
        (
            "host_file",
            agentic_host::files::FileVtable::FLOOR_HASH,
            bohio_api::files::FileVtable::FLOOR_HASH,
        ),
        (
            "host_terminal",
            agentic_host::terminal::TerminalSourceVtable::FLOOR_HASH,
            bohio_api::terminal::TerminalSourceVtable::FLOOR_HASH,
        ),
        (
            "host_terminal_session",
            agentic_host::terminal::TerminalVtable::FLOOR_HASH,
            bohio_api::terminal::TerminalVtable::FLOOR_HASH,
        ),
    ];
    for (name, host, bohio) in pairs {
        assert_eq!(
            host, bohio,
            "`{name}` and its Bohío kind have different tables: the adapter no longer joins the same contract"
        );
    }
}

/// A model's schema without its annotations: the two contracts word their documentation each its own way, and
/// agentic-host marks an environment value sensitive (`writeOnly`, `x-sensitive`: it holds a `Secret`) where Bohío holds
/// text. Only the shape decides whether one side reads the other's value.
fn schema<T: Schema>() -> serde_json::Value {
    fn unannotated(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                for annotation in ["description", "writeOnly", "x-sensitive"] {
                    map.remove(annotation);
                }
                map.values_mut().for_each(unannotated);
            }
            serde_json::Value::Array(items) => items.iter_mut().for_each(unannotated),
            _ => {}
        }
    }
    let schema = T::schema_in(Alloc::rust()).expect("a model describes itself");
    let text = json::to_string(&schema, Presentation::new()).expect("written");
    let mut value = serde_json::from_str(&text).expect("JSON");
    unannotated(&mut value);
    value
}

macro_rules! same_schema {
    ($($model:ident),+ $(,)?) => {
        $(
            assert_eq!(
                schema::<agentic_host::model::$model>(),
                schema::<bohio_api::model::$model>(),
                "`{}` differs between the contracts: one side cannot read the other's value",
                stringify!($model)
            );
        )+
    };
}

#[test]
fn each_model_an_adapter_converts_has_the_same_schema_on_both_sides() {
    same_schema!(
        SourceInfo,
        EnvVar,
        ProgramSpec,
        TerminalOpen,
        TerminalExit,
        Delivery,
        ExecStart,
        TimeModel,
        FileStat,
        DirEntryModel,
        OpenModel,
        VfsStat,
    );
}

#[test]
fn the_shared_words_are_spelled_alike() {
    use agentic_host::vocab as host;
    use bohio_api::vocab as bohio;

    let pairs = [
        (host::terminal::READ, bohio::terminal::READ),
        (host::terminal::WRITE, bohio::terminal::WRITE),
        (host::terminal::RESIZE, bohio::terminal::RESIZE),
        (host::terminal::SIGNALS, bohio::terminal::SIGNALS),
        (host::terminal::EXIT_STATUS, bohio::terminal::EXIT_STATUS),
        (host::terminal::PROGRAMS, bohio::terminal::PROGRAMS),
        (host::exec::START, bohio::exec::START),
        (host::exec::STDIN, bohio::exec::STDIN),
        (host::exec::STDERR, bohio::exec::STDERR),
        (host::exec::SHELL, bohio::exec::SHELL),
        (host::exec::CWD, bohio::exec::CWD),
        (host::exec::ENV, bohio::exec::ENV),
        (host::exec::LISTED, bohio::exec::LISTED),
        (host::exec::SIGNALS, bohio::exec::SIGNALS),
        (host::exec::KILL_TREE, bohio::exec::KILL_TREE),
        (host::exec::EXIT_STATUS, bohio::exec::EXIT_STATUS),
        (host::files::READ, bohio::files::READ),
        (host::files::WRITE, bohio::files::WRITE),
        (host::files::CONFINED, bohio::files::CONFINED),
        (host::files::SYMLINK, bohio::files::SYMLINK),
        (host::files::ATOMIC_REPLACE, bohio::files::ATOMIC_REPLACE),
        (host::files::STATVFS, bohio::files::STATVFS),
    ];
    for (host, bohio) in pairs {
        assert_eq!(host, bohio);
    }
}

#[test]
fn the_values_each_contract_keeps_for_itself_agree() {
    assert_eq!(
        agentic_host::model::UNNAMED_SIGNAL,
        bohio_api::model::UNNAMED_SIGNAL,
        "a signal a source cannot name is one number on both sides"
    );
    for text in ["0s", "5", "500ms", "30s", "5m", "1h"] {
        let host = agentic_host::Interval::parse(text).expect("the host reads it");
        let bohio = bohio_api::Interval::parse(text).expect("Bohío reads it");
        assert_eq!(host.get(), bohio.get(), "{text}");
        assert_eq!(host.text(), bohio.text(), "{text}");
    }
    assert_eq!(
        schema::<agentic_host::Interval>(),
        schema::<bohio_api::Interval>(),
        "a length of time is described alike"
    );
}
