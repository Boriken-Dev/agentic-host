// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The local provider passes the exec and files contract suites, built the way a host builds a provider: registered
//! with `register_local`, found by kind and configured from a value checked against the provider's schema.

extern crate alloc;

use core::time::Duration;
use std::time::Instant;

use agentic_host::contract::{self, ContractSettings};
use agentic_host::exec::{STDERR, STDOUT};
use agentic_host::guatiao::library::{Instance, Kind, Registry};
use agentic_host::guatiao::{Map, ToValue};
use agentic_host::model::{EnvVar, ExecStart, TerminalExit};
use agentic_host::{ExecSource, FilesSource, Process};
use agentic_host_local::{CollectGuardians, LocalSettings};

fn registry() -> Registry {
    let mut registry = Registry::new("agentic-host-local-tests", "0");
    registry
        .register_local("agentic-host-local", agentic_host_local::library)
        .expect("the local provider registers");
    registry
}

fn built<K: ?Sized + Kind>(registry: &Registry, config: &impl ToValue) -> Instance<K> {
    registry
        .offer::<K>("local")
        .expect("the provider is registered")
        .expect("its table matches the kind")
        .instantiate(&config.to_value().expect("a config is a value"))
        .expect("the configuration fits the provider's schema")
}

fn exec_source() -> Instance<dyn ExecSource> {
    built(&registry(), &LocalSettings::default())
}

fn files_source() -> Instance<dyn FilesSource> {
    built(&registry(), &LocalSettings::default())
}

/// A request for a script of the host's own shell.
fn script(text: &str) -> ExecStart {
    ExecStart {
        shell: Some(if cfg!(windows) { "cmd" } else { "sh" }.to_owned()),
        script: Some(text.to_owned()),
        ..ExecStart::default()
    }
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
fn the_local_exec_source_passes_the_contract_suite() {
    let source = exec_source();
    contract::exec(
        &*source,
        &script("echo agentic-host"),
        &ContractSettings::default(),
    );
}

#[test]
fn the_local_files_source_passes_the_contract_suite() {
    let source = files_source();
    let dir = tempfile::tempdir().expect("a scratch directory");
    let root = dir.path().to_str().expect("a text path").to_owned();
    contract::files(&*source, &root, &ContractSettings::default());
}

#[test]
fn the_exec_source_says_what_it_offers_and_what_it_lacks() {
    let info = exec_source().describe().expect("it describes itself");
    assert!(info.available);
    assert_eq!(info.provider, "local");
    for word in ["start", "stdin", "stderr", "shell", "cwd", "env", "listed"] {
        assert!(info.offers.iter().any(|offered| offered == word), "{word}");
    }
    assert!(info.offers.iter().any(|word| word == "kill_tree"));
    assert!(info.offers.iter().any(|word| word == "exit_status"));
    assert!(
        info.lacks("x11_forward"),
        "no display forwarding is claimed"
    );
    assert_eq!(info.lacks("signal_names"), cfg!(windows));
}

#[test]
fn the_files_source_says_it_is_confined_and_where_it_stops() {
    let info = files_source().describe().expect("it describes itself");
    assert!(info.available);
    for word in ["read", "write", "confined", "atomic_replace", "symlink"] {
        assert!(info.offers.iter().any(|offered| offered == word), "{word}");
    }
    assert!(info.lacks("statvfs"), "no statvfs is claimed");
    assert_eq!(
        info.offers.iter().any(|word| word == "posix_paths"),
        cfg!(unix),
        "posix_paths is offered where names are POSIX paths"
    );
    assert_eq!(info.lacks("posix_paths"), cfg!(windows));
    assert_eq!(
        info.offers.iter().any(|word| word == "set_mode"),
        cfg!(unix)
    );
    assert_eq!(
        info.offers.iter().any(|word| word == "set_readonly"),
        cfg!(windows)
    );
}

#[test]
fn a_value_that_cannot_work_is_refused_and_an_unknown_key_too() {
    let registry = registry();
    let offer = registry
        .offer::<dyn ExecSource>("local")
        .expect("registered")
        .expect("matches");
    for key in ["read_chunk", "queue_chunks", "list_chunk"] {
        let mut config = Map::new();
        config.set(key, 0_u64);
        assert!(
            offer.instantiate(&config.into()).is_err(),
            "{key} of 0 is refused"
        );
    }
    let mut config = Map::new();
    config.set("no_such_key", true);
    assert!(offer.instantiate(&config.into()).is_err());
    // Zero is a value, not an error, where nothing breaks: no pause between looks, a group-only kill.
    let mut config = Map::new();
    config.set("wait_poll_ms", 0_u64);
    config.set("tree_scans", 0_u64);
    config.set("collect_guardians", "never");
    assert!(offer.instantiate(&config.into()).is_ok());
}

#[test]
fn every_bound_can_be_set_and_the_defaults_are_the_ones_documented() {
    let defaults = LocalSettings::default();
    assert_eq!(
        (
            defaults.read_chunk,
            defaults.queue_chunks,
            defaults.list_chunk,
            defaults.wait_poll_ms,
            defaults.tree_scans,
            defaults.collect_guardians,
            defaults.collect_guardians_ms,
        ),
        (16_384, 16, 256, 2, 16, CollectGuardians::Auto, 1_000)
    );
    let mut small = LocalSettings::default();
    small.read_chunk = 3;
    small.queue_chunks = 1;
    let source: Instance<dyn ExecSource> = built(&registry(), &small);
    let process = source
        .start(script("echo abcdefghij"))
        .expect("the program starts");
    let (text, exit) = run(&*process);
    assert!(text.trim_end().starts_with("abcdefghij"), "{text:?}");
    assert_eq!(exit.and_then(|exit| exit.code), Some(0));
}

#[test]
fn the_environment_changes_apply_in_order() {
    let source = exec_source();
    let print = if cfg!(windows) {
        "echo [%A%]"
    } else {
        "echo [${A-unset}]"
    };
    let set = |value: Option<&str>| EnvVar {
        name: "A".to_owned(),
        value: value.map(str::to_owned),
    };
    for (changes, expected) in [
        (vec![set(Some("1")), set(None)], None),
        (vec![set(None), set(Some("2"))], Some("2")),
    ] {
        let process = source
            .start(ExecStart {
                env: changes,
                ..script(print)
            })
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
fn standard_input_reaches_the_program() {
    let source = exec_source();
    let argv = if cfg!(windows) {
        vec!["findstr".to_owned(), "^".to_owned()]
    } else {
        vec!["cat".to_owned()]
    };
    let process = source
        .start(ExecStart {
            argv,
            stdin: true,
            ..ExecStart::default()
        })
        .expect("the program starts");
    assert_eq!(process.write(b"hello\r\n").expect("input is taken"), 7);
    process.close_input().expect("input closes");
    let (text, exit) = run(&*process);
    assert_eq!(text.trim(), "hello");
    assert_eq!(exit.and_then(|exit| exit.code), Some(0));
}

#[test]
fn killing_a_process_ends_what_it_started_and_answers_the_same_after() {
    let source = exec_source();
    let long = if cfg!(windows) {
        "ping -n 60 127.0.0.1 >nul"
    } else {
        "sleep 60 & echo started; wait"
    };
    let process = source.start(script(long)).expect("the program starts");
    assert!(process.pid().expect("a pid").is_some());
    assert_eq!(process.wait(0).expect("a wait"), None, "it still runs");
    let began = Instant::now();
    let first = process.kill().expect("the tree is killed");
    assert!(began.elapsed() < Duration::from_secs(10));
    assert_eq!(process.kill().expect("a second kill"), first);
    assert_eq!(process.wait(0).expect("a wait"), Some(first.clone()));
    #[cfg(unix)]
    assert_eq!(first.signal, Some(9), "the shell ended by SIGKILL");
}

#[cfg(unix)]
#[test]
fn a_signal_reaches_the_program_by_name() {
    let source = exec_source();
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
    assert!(delivery.delivered && !delivery.ended, "{delivery:?}");
    let (text, exit) = run(&*process);
    assert!(text.contains("got-term"), "{text:?}");
    assert_eq!(exit.and_then(|exit| exit.code), Some(0));
    assert!(process.signal("no-such-signal").is_err());
}

#[cfg(unix)]
#[test]
fn a_program_that_left_its_group_is_found_by_parent_and_ended() {
    let source = exec_source();
    // The subshell leaves the process group when `setsid` exists; either way it is a descendant by parent.
    let process = source
        .start(script("(sleep 60 & echo $!; wait) & wait"))
        .expect("the program starts");
    let mut buffer = [0_u8; 32];
    let until = Instant::now() + Duration::from_secs(10);
    let mut seen = String::new();
    while !seen.contains('\n') {
        assert!(Instant::now() < until, "no process id arrived");
        let read = process.read(STDOUT, &mut buffer, 50).expect("a read");
        seen.push_str(&String::from_utf8_lossy(
            &buffer[..usize::try_from(read).unwrap_or(0)],
        ));
    }
    let pid: u32 = seen.trim().parse().expect("a process id");
    process.kill().expect("the tree is killed");
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let state = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .expect("ps runs");
        let state = String::from_utf8_lossy(&state.stdout);
        // A process that ended and is not yet collected shows as a zombie.
        if state.trim().is_empty() || state.trim_start().starts_with('Z') {
            break;
        }
        assert!(
            Instant::now() < until,
            "process {pid} survived the kill: {state}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_program_that_does_not_exist_and_a_directory_that_does_not_exist_are_not_found() {
    use agentic_host::guatiao::Status;
    let source = exec_source();
    let error = source
        .start(ExecStart {
            argv: vec!["agentic-host-local-no-such-program".to_owned()],
            ..ExecStart::default()
        })
        .map(drop)
        .expect_err("no such program");
    assert_eq!(error.status, Status::GUATIAO_ERR_NOT_FOUND);
    let error = source
        .start(ExecStart {
            cwd: Some(
                std::env::temp_dir()
                    .join("agentic-host-local-no-such-directory")
                    .to_string_lossy()
                    .into_owned(),
            ),
            ..script("echo x")
        })
        .map(drop)
        .expect_err("no such directory");
    assert_eq!(error.status, Status::GUATIAO_ERR_NOT_FOUND);
    let error = source
        .start(ExecStart {
            shell: Some("no-such-shell".to_owned()),
            script: Some("x".to_owned()),
            ..ExecStart::default()
        })
        .map(drop)
        .expect_err("no such shell kind");
    assert_eq!(error.status, Status::GUATIAO_ERR_BAD_VALUE);
}

/// The files suite over the shell emulation, with the local exec source under it.
#[cfg(unix)]
#[test]
fn the_files_suite_passes_over_the_shell_emulation_of_the_local_exec_source() {
    use alloc::sync::Arc;

    use agentic_host::emulate::{ShellFiles, ShellFilesSettings};

    let exec: Arc<dyn ExecSource> = Arc::new(agentic_host_local::Local::default());
    let files = ShellFiles::new(exec, "local-shell", ShellFilesSettings::default());
    let dir = tempfile::tempdir().expect("a scratch directory");
    let root = dir.path().to_str().expect("a text path").to_owned();
    contract::files(&files, &root, &ContractSettings::default());
}
