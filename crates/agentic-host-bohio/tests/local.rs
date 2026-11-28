// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `local` environment, built the way a host builds a provider (registered with `register_local`, found by kind,
//! configured from a value), passes the environment suite and the suites of its parts, reports this machine's facts,
//! and hands out a spawner over its programs.

use std::time::{Duration, Instant};

use agentic_host::contract::{self, ContractSettings};
use agentic_host::environment::{Environment, State, paths};
use agentic_host::guatiao::library::{Instance, Object, ProviderError, Registry};
use agentic_host::guatiao::{Secret, Status, ToValue};
use agentic_host::model::{ExecStart, ProgramSpec, SourceInfo, TerminalOpen};
use agentic_host::spawner::{ErrorOutput, READ_TIMED_OUT, SecretBytes, SpawnSpec, SpawnedProcess};
use agentic_host::{Terminal, TerminalSource};
use agentic_host_bohio::{Local, LocalSettings};

fn registry() -> Registry {
    let mut registry = Registry::new("agentic-host-bohio-local-tests", "0");
    registry
        .register_local(
            "agentic-host-bohio-local",
            agentic_host_bohio::local::library,
        )
        .expect("the local provider registers");
    registry
}

/// The default settings with a private directory named.
fn with_state(path: impl Into<String>) -> LocalSettings {
    let mut settings = LocalSettings::default();
    settings.state_dir = Some(path.into());
    settings
}

fn built(settings: &LocalSettings) -> Instance<dyn Environment> {
    registry()
        .offer::<dyn Environment>("local")
        .expect("the provider is registered")
        .expect("its table matches the kind")
        .instantiate(&settings.to_value().expect("a config is a value"))
        .expect("the configuration fits the provider's schema")
}

/// The host's own shell.
const fn shell() -> &'static str {
    if cfg!(windows) { "cmd" } else { "sh" }
}

fn script(text: &str) -> ExecStart {
    ExecStart::script(shell(), text)
}

#[test]
fn the_local_environment_passes_the_environment_suite() {
    let state = tempfile::tempdir().expect("a directory");
    let root = tempfile::tempdir().expect("a directory");
    let environment = built(&with_state(state.path().to_string_lossy().into_owned()));
    contract::environment(
        &*environment,
        Some(&script("echo agentic-host")),
        Some(&root.path().to_string_lossy()),
        &ContractSettings::default(),
    );
}

/// The environment's terminals as a terminal source, for the terminal suite.
struct Terminals<'a>(&'a dyn Environment, SourceInfo);

impl TerminalSource for Terminals<'_> {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        Ok(self.1.clone())
    }

    fn open(&self, request: TerminalOpen) -> Result<Object<dyn Terminal>, ProviderError> {
        self.0.open_terminal(request)
    }
}

#[test]
fn its_terminals_pass_the_terminal_suite() {
    let environment = built(&LocalSettings::default());
    let info = environment.describe().expect("it describes itself");
    let terminal = info.terminal.expect("it describes terminals");
    let mut open = TerminalOpen::default();
    open.program = Some(ProgramSpec::default().shell(shell()));
    open.path = std::env::var("PATH").ok();
    contract::terminal(
        &Terminals(&*environment, terminal),
        open,
        &ContractSettings::default(),
    );
}

#[test]
fn it_says_what_this_machine_is() {
    let info = built(&LocalSettings::default())
        .describe()
        .expect("it describes itself");
    assert_eq!(info.problem(), None);
    assert_eq!(info.title, "this computer");
    assert_eq!(info.os, std::env::consts::OS);
    assert_eq!(info.arch, std::env::consts::ARCH);
    assert_eq!(
        info.paths,
        if cfg!(windows) {
            paths::WINDOWS
        } else {
            paths::POSIX
        }
    );
    assert!(info.local);
    assert_eq!(info.state, State::Ready);
    assert!(
        info.shells.iter().any(|found| found == shell()),
        "{:?}",
        info.shells
    );
    assert_eq!(
        info.cwd.as_deref().map(std::path::Path::new),
        Some(std::env::current_dir().expect("a cwd").as_path())
    );
    assert!(info.home.is_some());
    for part in [&info.exec, &info.files, &info.terminal] {
        assert!(part.as_ref().is_some_and(|part| part.available));
    }
    let spawner = info.spawner.expect("a spawner");
    assert!(spawner.local && spawner.terminal && spawner.kills_escaped && spawner.ends_with_host);
    assert!(!spawner.files, "no private directory was named");
}

#[test]
fn a_title_and_a_private_directory_are_the_operators() {
    let state = tempfile::tempdir().expect("a directory");
    let info = built(&{
        let mut settings = with_state(state.path().to_string_lossy().into_owned());
        settings.title = Some("Workstation".to_owned());
        settings
    })
    .describe()
    .expect("it describes itself");
    assert_eq!(info.title, "Workstation");
    assert!(info.spawner.expect("a spawner").files);
}

#[test]
fn a_value_that_cannot_work_is_refused() {
    let empty = Local::new(with_state(String::new()))
        .map(drop)
        .expect_err("an empty directory name");
    assert_eq!(empty.status, Status::GUATIAO_ERR_BAD_VALUE);
    let native = agentic_host_bohio::NativeSettings {
        read_chunk: 0,
        ..agentic_host_bohio::NativeSettings::default()
    };
    let refused = {
        let mut settings = LocalSettings::default();
        settings.native = native;
        Local::new(settings)
    };
    assert!(refused.is_err(), "Bohío's own check applies");
}

#[test]
fn a_private_directory_that_does_not_open_leaves_the_spawner_out_and_says_why() {
    let state = tempfile::tempdir().expect("a directory");
    let missing = state.path().join("not-there");
    let environment = built(&with_state(missing.to_string_lossy().into_owned()));
    let info = environment.describe().expect("it describes itself");
    assert!(info.spawner.is_none() && info.exec.is_some());
    assert!(environment.spawner().map(drop).is_err());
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
fn the_spawner_runs_programs_and_keeps_files_in_its_private_directory() {
    let state = tempfile::tempdir().expect("a directory");
    let spawner = built(&with_state(state.path().to_string_lossy().into_owned()))
        .spawner()
        .expect("a spawner");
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
    let bytes = Secret::new(SecretBytes::new(b"{\"a\":1}".to_vec()));
    spawner
        .write_file("login/token.json", bytes, true)
        .expect("written");
    assert!(state.path().join("login").join("token.json").is_file());
    assert_eq!(
        spawner
            .read_file("../escape", 1024)
            .map(drop)
            .expect_err("outside")
            .status,
        Status::GUATIAO_ERR_NOT_FOUND
    );
}

#[test]
fn a_program_started_through_the_environment_is_ended_whole() {
    let environment = built(&LocalSettings::default());
    let long = if cfg!(windows) {
        "ping -n 60 127.0.0.1 >nul"
    } else {
        "sleep 60 & echo started; wait"
    };
    let process = environment.start(script(long)).expect("the program starts");
    assert_eq!(process.wait(0).expect("a wait"), None, "it still runs");
    let first = process.kill().expect("the tree is killed");
    assert_eq!(process.kill().expect("a second kill"), first);
    assert_eq!(process.wait(0).expect("a wait"), Some(first));
}
