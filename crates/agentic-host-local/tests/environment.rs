// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! An environment over the local sources, with a spawner over its exec source, passes the environment suite, and the
//! spawner starts programs and keeps files in its private directory.

extern crate alloc;

use alloc::sync::Arc;
use core::time::Duration;
use std::time::Instant;

use agentic_host::contract::{self, ContractSettings};
use agentic_host::environment::{Environment, EnvironmentInfo};
use agentic_host::exec_spawner::ExecSpawner;
use agentic_host::guatiao::Secret;
use agentic_host::guatiao::Status;
use agentic_host::guatiao::library::{Object, ProviderError};
use agentic_host::model::ExecStart;
use agentic_host::spawner::{
    ErrorOutput, ProcessSpawner, READ_TIMED_OUT, SecretBytes, SpawnSpec, SpawnedProcess,
};
use agentic_host::{Directory, ExecSource, FilesSource, Process};
use agentic_host_local::{Local, LocalSettings};

struct Here {
    local: Arc<Local>,
    state: String,
}

impl Here {
    fn new(state: &std::path::Path) -> Self {
        Self {
            local: Arc::new(
                Local::try_from(LocalSettings::default()).expect("the default settings work"),
            ),
            state: state.to_string_lossy().into_owned(),
        }
    }
}

impl Environment for Here {
    fn describe(&self) -> Result<EnvironmentInfo, ProviderError> {
        let mut info = EnvironmentInfo::new("here", std::env::consts::OS, std::env::consts::ARCH);
        info.local = true;
        info.spawner = Some(agentic_host::SpawnerInfo::new(
            std::env::consts::OS,
            std::env::consts::ARCH,
            true,
        ));
        info.exec = Some(ExecSource::describe(&*self.local)?);
        info.files = Some(FilesSource::describe(&*self.local)?);
        Ok(info)
    }

    fn spawner(&self) -> Result<Object<dyn ProcessSpawner>, ProviderError> {
        let state = FilesSource::open_dir(&*self.local, &self.state)?;
        Ok(ExecSpawner::new(
            Arc::clone(&self.local) as Arc<dyn ExecSource>,
            std::env::consts::OS,
            std::env::consts::ARCH,
            true,
        )
        .state_dir(state)
        .into_object())
    }

    fn start(&self, request: ExecStart) -> Result<Object<dyn Process>, ProviderError> {
        ExecSource::start(&*self.local, request)
    }

    fn open_dir(&self, path: &str) -> Result<Object<dyn Directory>, ProviderError> {
        FilesSource::open_dir(&*self.local, path)
    }
}

fn printing() -> ExecStart {
    ExecStart::script(
        if cfg!(windows) { "cmd" } else { "sh" },
        "echo agentic-host",
    )
}

#[test]
fn an_environment_over_the_local_sources_passes_the_environment_suite() {
    let state = tempfile::tempdir().expect("a directory");
    let root = tempfile::tempdir().expect("a directory");
    let here = Here::new(state.path());
    contract::environment(
        &here,
        Some(&printing()),
        Some(&root.path().to_string_lossy()),
        &ContractSettings::default(),
    );
}

fn read_all(process: &dyn SpawnedProcess) -> String {
    let until = Instant::now() + Duration::from_secs(10);
    let mut out = Vec::new();
    let mut buffer = [0_u8; 256];
    while Instant::now() < until {
        match process.read(&mut buffer, 100).expect("a read") {
            0 => break,
            READ_TIMED_OUT => {}
            count => out.extend_from_slice(&buffer[..usize::try_from(count).expect("a count")]),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn the_spawner_runs_a_program_with_its_output_merged_or_apart() {
    let state = tempfile::tempdir().expect("a directory");
    let spawner = Here::new(state.path()).spawner().expect("a spawner");
    let info = spawner.describe().expect("described");
    assert!(info.files && info.local && info.separate_error && !info.terminal);
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("cmd", &["/d", "/c", "echo out& echo err 1>&2"])
    } else {
        ("sh", &["-c", "echo out; echo err >&2"])
    };
    for (output, want_err) in [(ErrorOutput::Separate, false), (ErrorOutput::Merged, true)] {
        let mut spec = SpawnSpec::new(program).error_output(output);
        for arg in args {
            spec = spec.arg(*arg);
        }
        let process = spawner.spawn(spec).expect("spawned");
        let text = read_all(&*process);
        assert!(text.contains("out"), "{output:?}: {text:?}");
        assert_eq!(text.contains("err"), want_err, "{output:?}: {text:?}");
        let exit = process.wait(10_000).expect("waited");
        assert!(!exit.running && exit.code == Some(0), "{exit:?}");
    }
    let missing = spawner
        .spawn(SpawnSpec::new("agentic-host-local-no-such-program"))
        .map(drop)
        .expect_err("no such program");
    assert_eq!(missing.status, Status::GUATIAO_ERR_NOT_FOUND);
}

#[test]
fn the_spawner_keeps_files_in_its_private_directory_and_nowhere_else() {
    let state = tempfile::tempdir().expect("a directory");
    let spawner = Here::new(state.path()).spawner().expect("a spawner");
    let bytes = |text: &str| Secret::new(SecretBytes::new(text.as_bytes().to_vec()));
    spawner
        .write_file("login/token.json", bytes("{\"a\":1}"), true)
        .expect("written");
    assert!(state.path().join("login").join("token.json").is_file());
    let read = spawner.read_file("login/token.json", 1024).expect("read");
    assert_eq!(read.expose().as_slice(), b"{\"a\":1}");
    assert_eq!(
        spawner
            .read_file("login/token.json", 3)
            .map(drop)
            .expect_err("too long")
            .status,
        Status::GUATIAO_ERR_BAD_VALUE
    );
    let info = spawner
        .file_info("login/token.json")
        .expect("info")
        .expect("there");
    assert_eq!(info.len, 7);
    assert_eq!(spawner.file_info("login/missing").expect("info"), None);
    let outside = if cfg!(windows) {
        r"C:\Windows\win.ini"
    } else {
        "/etc/passwd"
    };
    for path in ["../escape", outside, "a/../../b", ""] {
        assert_eq!(
            spawner
                .read_file(path, 1024)
                .map(drop)
                .expect_err(path)
                .status,
            Status::GUATIAO_ERR_NOT_FOUND,
            "{path:?}"
        );
    }
    spawner.remove_file("login/token.json").expect("removed");
    spawner
        .remove_file("login/token.json")
        .expect("removing what is gone is no error");
    assert!(!state.path().join("login").join("token.json").exists());
}

#[test]
fn the_file_helpers_make_parents_replace_in_one_step_and_list_by_name() {
    use agentic_host::files::{self, WriteOptions};

    let root = tempfile::tempdir().expect("a directory");
    let local = Local::try_from(LocalSettings::default()).expect("the default settings work");
    let dir =
        FilesSource::open_dir(&local, &root.path().to_string_lossy()).expect("the root opens");
    files::write_replacing(&*dir, "a/b/c.txt", b"first", WriteOptions::default())
        .expect("written with its parents");
    files::write_replacing(&*dir, "a/b/c.txt", b"second", WriteOptions::default())
        .expect("replaced");
    assert_eq!(
        files::read_to_end(&*dir, "a/b/c.txt", 64).expect("read"),
        b"second"
    );
    assert!(
        files::read_to_end(&*dir, "a/b/c.txt", 3)
            .map(drop)
            .is_err_and(|error| files::failure_kind(&error) == Some(files::word::INVALID)),
        "a file longer than the most asked is refused"
    );
    assert!(
        files::write_replacing(
            &*dir,
            "x/y.txt",
            b"z",
            WriteOptions::default().parents(false)
        )
        .is_err(),
        "without parents a missing directory is a failure"
    );
    files::write_replacing(
        &*dir,
        "a/in-place.txt",
        b"z",
        WriteOptions::default().atomic(false),
    )
    .expect("in place");
    for name in ["zeta", "alpha", "Mid"] {
        files::write_replacing(&*dir, &format!("a/{name}"), b"", WriteOptions::default())
            .expect("written");
    }
    let names: Vec<String> = files::list(&*dir, "a", 2)
        .expect("listed")
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(
        names,
        ["Mid", "alpha", "b", "in-place.txt", "zeta"],
        "sorted by name, no temporary name left"
    );
}
