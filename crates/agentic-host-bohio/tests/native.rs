// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Bohío's native sources through the bridge pass the exec, files and terminal suites, built the way a host builds a
//! provider (registered with `register_local`, found by kind, configured from a value); files over their shell, an
//! environment over them and a spawner over their programs pass too.

use std::sync::Arc;
use std::time::{Duration, Instant};

use agentic_host::contract::{self, ContractSettings};
use agentic_host::environment::{Environment, EnvironmentInfo};
use agentic_host::exec::{STDERR, STDOUT};
use agentic_host::exec_spawner::ExecSpawner;
use agentic_host::guatiao::library::{Instance, Kind, Object, ProviderError, Registry};
use agentic_host::guatiao::{Secret, Status, ToValue};
use agentic_host::model::{EnvVar, ExecStart, ProgramSpec, TerminalExit, TerminalOpen};
use agentic_host::spawner::{
    ErrorOutput, ProcessSpawner, READ_TIMED_OUT, SecretBytes, SpawnSpec, SpawnedProcess,
};
use agentic_host::{Directory, ExecSource, FilesSource, Process, TerminalSource};
use agentic_host_bohio::{Native, NativeSettings};

fn registry() -> Registry {
    let mut registry = Registry::new("agentic-host-bohio-tests", "0");
    registry
        .register_local(
            "agentic-host-bohio-native",
            agentic_host_bohio::native::library,
        )
        .expect("the native provider registers");
    registry
}

fn built<K: ?Sized + Kind>(registry: &Registry) -> Instance<K> {
    registry
        .offer::<K>("native")
        .expect("the provider is registered")
        .expect("its table matches the kind")
        .instantiate(
            &NativeSettings::default()
                .to_value()
                .expect("a config is a value"),
        )
        .expect("the configuration fits the provider's schema")
}

fn native() -> Native {
    Native::try_from(NativeSettings::default()).expect("the default settings work")
}

/// The host's own shell.
const fn shell() -> &'static str {
    if cfg!(windows) { "cmd" } else { "sh" }
}

fn script(text: &str) -> ExecStart {
    ExecStart::script(shell(), text)
}

/// Everything the program writes to standard output, and how it ended, within ten seconds.
fn run(process: &dyn Process) -> (String, Option<TerminalExit>) {
    let until = Instant::now() + Duration::from_secs(10);
    let mut out = Vec::new();
    let mut buffer = [0_u8; 256];
    let mut ended = [false, false];
    while !(ended[0] && ended[1]) && Instant::now() < until {
        for (at, stream) in [STDOUT, STDERR].into_iter().enumerate() {
            let read = process.read(stream, &mut buffer, 50).expect("a read");
            match usize::try_from(read) {
                Ok(count) => {
                    if stream == STDOUT {
                        out.extend_from_slice(&buffer[..count]);
                    }
                }
                Err(_) => ended[at] = true,
            }
        }
    }
    let exit = process.wait(10_000).expect("a wait");
    (String::from_utf8_lossy(&out).into_owned(), exit)
}

#[test]
fn the_native_exec_source_passes_the_exec_suite() {
    let source = built::<dyn ExecSource>(&registry());
    contract::exec(
        &*source,
        &script("echo agentic-host"),
        &ContractSettings::default(),
    );
    let info = source.describe().expect("it describes itself");
    assert_eq!(info.provider, "native");
    for word in [
        "start",
        "stdin",
        "stderr",
        "shell",
        "cwd",
        "env",
        "kill_tree",
    ] {
        assert!(info.offers(word), "{word}: {info:?}");
    }
}

#[test]
fn the_native_files_source_passes_the_files_suite() {
    let source = built::<dyn FilesSource>(&registry());
    let dir = tempfile::tempdir().expect("a scratch directory");
    contract::files(
        &*source,
        dir.path().to_str().expect("a text path"),
        &ContractSettings::default(),
    );
    let info = source.describe().expect("it describes itself");
    assert_eq!(info.provider, "native");
    for word in ["read", "write", "confined"] {
        assert!(info.offers(word), "{word}: {info:?}");
    }
}

#[test]
fn the_native_terminal_source_passes_the_terminal_suite() {
    let source = built::<dyn TerminalSource>(&registry());
    let mut open = TerminalOpen::default();
    open.program = Some(ProgramSpec::default().shell(shell()));
    // The host names where a program without a directory is found; the native terminal looks only there.
    open.path = std::env::var("PATH").ok();
    contract::terminal(&*source, open, &ContractSettings::default());
}

#[test]
fn a_value_that_cannot_work_is_bohios_refusal() {
    let registry = registry();
    let settings = NativeSettings {
        read_chunk: 0,
        ..NativeSettings::default()
    };
    let refused = registry
        .offer::<dyn ExecSource>("native")
        .expect("registered")
        .expect("matches")
        .instantiate(&settings.to_value().expect("a value"))
        .map(drop);
    assert!(refused.is_err(), "a read of no bytes cannot work");
}

#[test]
fn environment_changes_cross_the_bridge_in_order() {
    let source = native();
    let print = if cfg!(windows) {
        "echo [%A%]"
    } else {
        "echo [${A-unset}]"
    };
    let set = |value: Option<&str>| {
        value.map_or_else(|| EnvVar::remove("A"), |value| EnvVar::set("A", value))
    };
    for (changes, expected) in [
        (vec![set(Some("1")), set(None)], None),
        (vec![set(None), set(Some("2"))], Some("2")),
    ] {
        let process = source
            .start(changes.into_iter().fold(script(print), ExecStart::env))
            .expect("the program starts");
        let (text, _) = run(&*process);
        let text = text.trim();
        match expected {
            Some(value) => assert_eq!(text, format!("[{value}]")),
            None => assert!(text == "[unset]" || text == "[%A%]", "{text:?}"),
        }
    }
}

#[test]
fn input_reaches_the_program_and_a_kill_answers_the_same_after() {
    let source = native();
    let argv = if cfg!(windows) {
        vec!["findstr".to_owned(), "^".to_owned()]
    } else {
        vec!["cat".to_owned()]
    };
    let process = source
        .start(ExecStart::argv(argv).stdin(true))
        .expect("the program starts");
    assert_eq!(process.write(b"hello\r\n").expect("input is taken"), 7);
    process.close_input().expect("input closes");
    let (text, exit) = run(&*process);
    assert_eq!(text.trim(), "hello");
    assert_eq!(exit.and_then(|exit| exit.code), Some(0));

    let long = if cfg!(windows) {
        "ping -n 60 127.0.0.1 >nul"
    } else {
        "sleep 60 & echo started; wait"
    };
    let process = source.start(script(long)).expect("the program starts");
    assert!(process.pid().expect("a pid").is_some());
    assert_eq!(process.wait(0).expect("a wait"), None, "it still runs");
    let first = process.kill().expect("the tree is killed");
    assert_eq!(process.kill().expect("a second kill"), first);
    assert_eq!(process.wait(0).expect("a wait"), Some(first));
}

#[cfg(unix)]
#[test]
fn a_signal_reaches_the_program_by_name() {
    let source = native();
    let process = source
        .start(script(
            "trap 'echo got-term; exit 0' TERM; echo ready; while :; do sleep 0.1; done",
        ))
        .expect("the program starts");
    let mut ready = [0_u8; 16];
    let until = Instant::now() + Duration::from_secs(10);
    while process.read(STDOUT, &mut ready, 50).expect("a read") <= 0 {
        assert!(
            Instant::now() < until,
            "the program never said it was ready"
        );
    }
    let delivery = process.signal("terminate").expect("a delivery");
    assert!(delivery.delivered, "{delivery:?}");
    let (text, exit) = run(&*process);
    assert!(text.contains("got-term"), "{text:?}");
    assert_eq!(exit.and_then(|exit| exit.code), Some(0));
}

#[test]
fn a_program_that_does_not_exist_is_not_found_through_the_bridge() {
    let error = native()
        .start(ExecStart::argv(["agentic-host-bohio-no-such-program"]))
        .map(drop)
        .expect_err("no such program");
    assert_eq!(error.status, Status::GUATIAO_ERR_NOT_FOUND);
}

/// The files suite over the shell emulation, with the native exec source under it.
#[cfg(unix)]
#[test]
fn the_files_suite_passes_over_the_shell_emulation_of_the_native_exec_source() {
    use agentic_host::emulate::{ShellFiles, ShellFilesSettings};

    let exec: Arc<dyn ExecSource> = Arc::new(native());
    let files = ShellFiles::new(exec, "native-shell", ShellFilesSettings::default());
    let dir = tempfile::tempdir().expect("a scratch directory");
    contract::files(
        &files,
        dir.path().to_str().expect("a text path"),
        &ContractSettings::default(),
    );
}

/// An environment over the native sources, with a spawner over its programs.
struct Here {
    native: Arc<Native>,
    state: String,
}

impl Here {
    fn new(state: &std::path::Path) -> Self {
        Self {
            native: Arc::new(native()),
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
        info.exec = Some(ExecSource::describe(&*self.native)?);
        info.files = Some(FilesSource::describe(&*self.native)?);
        Ok(info)
    }

    fn spawner(&self) -> Result<Object<dyn ProcessSpawner>, ProviderError> {
        let state = FilesSource::open_dir(&*self.native, &self.state)?;
        Ok(ExecSpawner::new(
            Arc::clone(&self.native) as Arc<dyn ExecSource>,
            std::env::consts::OS,
            std::env::consts::ARCH,
            true,
        )
        .state_dir(state)
        .into_object())
    }

    fn start(&self, request: ExecStart) -> Result<Object<dyn Process>, ProviderError> {
        ExecSource::start(&*self.native, request)
    }

    fn open_dir(&self, path: &str) -> Result<Object<dyn Directory>, ProviderError> {
        FilesSource::open_dir(&*self.native, path)
    }
}

#[test]
fn an_environment_over_the_native_sources_passes_the_environment_suite() {
    let state = tempfile::tempdir().expect("a directory");
    let root = tempfile::tempdir().expect("a directory");
    contract::environment(
        &Here::new(state.path()),
        Some(&script("echo agentic-host")),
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
fn the_spawner_runs_programs_and_keeps_files_in_its_private_directory() {
    let state = tempfile::tempdir().expect("a directory");
    let spawner = Here::new(state.path()).spawner().expect("a spawner");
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

    let bytes = |text: &str| Secret::new(SecretBytes::new(text.as_bytes().to_vec()));
    spawner
        .write_file("login/token.json", bytes("{\"a\":1}"), true)
        .expect("written");
    assert!(state.path().join("login").join("token.json").is_file());
    let read = spawner.read_file("login/token.json", 1024).expect("read");
    assert_eq!(read.expose().as_slice(), b"{\"a\":1}");
    for path in ["../escape", "a/../../b", ""] {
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
    assert!(!state.path().join("login").join("token.json").exists());
}
