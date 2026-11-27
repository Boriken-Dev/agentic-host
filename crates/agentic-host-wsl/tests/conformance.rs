// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The exec and files suites over the WSL provider, built the way a host builds a provider (registered with
//! `register_local`, found by kind, configured from a value).
//!
//! They run against a real distribution: `AGENTIC_HOST_TEST_WSL_DISTRO` names one (the suites make and remove a
//! scratch directory under `/tmp` in it and touch nothing else, and no other distribution);
//! `AGENTIC_HOST_TEST_REQUIRE_WSL=1` makes a missing one a failure.

#![cfg(windows)]

use std::time::{Duration, Instant};

use agentic_host::contract::{self, ContractSettings};
use agentic_host::exec::{STDERR, STDOUT};
use agentic_host::files::{WriteOptions, read_to_end, write_replacing};
use agentic_host::guatiao::library::{Instance, Kind, Registry};
use agentic_host::guatiao::{Status, ToValue};
use agentic_host::model::{EnvVar, ExecStart, TerminalExit};
use agentic_host::{ExecSource, FilesSource, Process};
use agentic_host_wsl::WslSettings;

fn registry() -> Registry {
    let mut registry = Registry::new("agentic-host-wsl-tests", "0");
    registry
        .register_local("agentic-host-wsl", agentic_host_wsl::library)
        .expect("the wsl provider registers");
    registry
}

fn built<K: ?Sized + Kind>(settings: &WslSettings) -> Instance<K> {
    registry()
        .offer::<K>("wsl")
        .expect("the provider is registered")
        .expect("its table matches the kind")
        .instantiate(&settings.to_value().expect("a config is a value"))
        .expect("the configuration fits the provider's schema")
}

struct Target {
    settings: WslSettings,
    distro: String,
    scratch: String,
}

fn target(name: &str) -> Option<Target> {
    let Ok(distro) = std::env::var("AGENTIC_HOST_TEST_WSL_DISTRO") else {
        assert!(
            std::env::var("AGENTIC_HOST_TEST_REQUIRE_WSL").is_err(),
            "AGENTIC_HOST_TEST_REQUIRE_WSL is set and AGENTIC_HOST_TEST_WSL_DISTRO names no distribution"
        );
        eprintln!("skipped: AGENTIC_HOST_TEST_WSL_DISTRO names no distribution");
        return None;
    };
    Some(Target {
        settings: WslSettings {
            distribution: Some(distro.clone()),
            ..WslSettings::default()
        },
        distro,
        scratch: format!("/tmp/agentic-host-wsl-{name}-{}", std::process::id()),
    })
}

fn script(text: &str) -> ExecStart {
    ExecStart::script("sh", text)
}

fn run(exec: &dyn ExecSource, request: ExecStart) -> (Vec<u8>, Vec<u8>, TerminalExit) {
    let process = exec.start(request).expect("the program starts");
    drain(&*process)
}

fn drain(process: &dyn Process) -> (Vec<u8>, Vec<u8>, TerminalExit) {
    let until = Instant::now() + Duration::from_secs(60);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut buffer = vec![0_u8; 32 * 1024];
    let mut ended = [false, false];
    while !(ended[0] && ended[1]) && Instant::now() < until {
        for (at, stream) in [STDOUT, STDERR].into_iter().enumerate() {
            if ended[at] {
                continue;
            }
            let read = process.read(stream, &mut buffer, 20).expect("a read");
            match usize::try_from(read) {
                Ok(count) => [&mut out, &mut err][at].extend_from_slice(&buffer[..count]),
                Err(_) => ended[at] = true,
            }
        }
    }
    let exit = process
        .wait(30_000)
        .expect("a wait")
        .expect("the program ended");
    (out, err, exit)
}

fn with_input(process: &dyn Process, input: &[u8]) -> (Vec<u8>, Vec<u8>, TerminalExit) {
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for piece in input.chunks(16 * 1024) {
                process.write(piece).expect("input is taken");
            }
            process.close_input().expect("input closes");
        });
        drain(process)
    })
}

fn prepare(target: &Target) {
    let exec = built::<dyn ExecSource>(&target.settings);
    let (_, _, exit) = run(
        &*exec,
        script(&format!("rm -rf '{0}' && mkdir -p '{0}'", target.scratch)),
    );
    assert_eq!(exit.code, Some(0), "the scratch directory is made");
}

fn cleanup(target: &Target) {
    let exec = built::<dyn ExecSource>(&target.settings);
    let _ = run(&*exec, script(&format!("rm -rf '{}'", target.scratch)));
}

#[test]
fn a_distribution_passes_the_exec_suite() {
    let Some(target) = target("exec") else { return };
    let exec = built::<dyn ExecSource>(&target.settings);
    contract::exec(
        &*exec,
        &script("echo agentic-host"),
        &ContractSettings::default(),
    );
    let info = exec.describe().expect("it describes itself");
    assert_eq!(info.provider, "wsl");
    for word in [
        "start",
        "stdin",
        "stderr",
        "shell",
        "cwd",
        "env",
        "exit_status",
    ] {
        assert!(info.offers(word), "{word}: {info:?}");
    }
    assert!(info.offers("kill_tree"), "{info:?}");
    for word in ["signals", "listed"] {
        assert!(info.lacks(word), "{word}: {info:?}");
    }
}

#[test]
fn a_distribution_passes_the_files_suite() {
    let Some(target) = target("files") else {
        return;
    };
    prepare(&target);
    let files = built::<dyn FilesSource>(&target.settings);
    contract::files(&*files, &target.scratch, &ContractSettings::default());
    let info = files.describe().expect("it describes itself");
    assert_eq!(info.provider, "wsl");
    assert!(
        info.offers("read") && info.offers("write") && info.offers("posix_paths"),
        "{info:?}"
    );

    // The distribution's file is the Windows file of its `\\wsl.localhost\` name.
    let dir = files
        .open_dir(&target.scratch)
        .expect("the directory opens");
    write_replacing(
        &*dir,
        "seen.txt",
        b"from the distribution",
        WriteOptions::default().atomic(false),
    )
    .expect("the file is written");
    let unc = agentic_host_wsl::path::unc(&target.distro, &format!("{}/seen.txt", target.scratch))
        .expect("a name");
    assert_eq!(
        std::fs::read(&unc).expect("Windows reads it"),
        b"from the distribution"
    );
    // Every byte value, 300 KiB, written through the distribution's input and read back.
    let bytes: Vec<u8> = (0..300_000_u32)
        .map(|n| u8::try_from(n.wrapping_mul(31) % 256).unwrap())
        .collect();
    write_replacing(&*dir, "blob", &bytes, WriteOptions::default().atomic(false))
        .expect("the blob is written");
    let back = read_to_end(&*dir, "blob", 1 << 20).expect("the blob is read");
    assert!(
        back == bytes,
        "{} bytes came back for {} written",
        back.len(),
        bytes.len()
    );
    cleanup(&target);
}

#[test]
fn a_request_reaches_the_program_as_it_was_made() {
    let Some(target) = target("behaviour") else {
        return;
    };
    let exec = built::<dyn ExecSource>(&target.settings);

    let request =
        script("printf '%s|%s|%s|%s' \"$PWD\" \"$AH_SET\" \"${AH_GONE-unset}\" \"$PATH_NOT\"")
            .cwd("/")
            .env(EnvVar::set(
                "AH_SET",
                "a value with spaces, 'quotes' and \"double quotes\"",
            ))
            .env(EnvVar::set("AH_GONE", "x"))
            .env(EnvVar::remove("AH_GONE"))
            .env(EnvVar::set("PATH_NOT", "kept"));
    let (out, _, exit) = run(&*exec, request);
    assert_eq!(
        String::from_utf8_lossy(&out),
        "/|a value with spaces, 'quotes' and \"double quotes\"|unset|kept"
    );
    assert_eq!(exit.code, Some(0));

    // A name Windows reads, and two that differ only in case, still reach the program.
    let request = script("printf '%s|%s|%s' \"$PATH\" \"$Ah_Case\" \"$AH_CASE\"")
        .env(EnvVar::set("PATH", "/opt/agentic-host:/usr/bin:/bin"))
        .env(EnvVar::set("Ah_Case", "mixed"))
        .env(EnvVar::set("AH_CASE", "upper"));
    let (out, _, exit) = run(&*exec, request);
    assert_eq!(
        String::from_utf8_lossy(&out),
        "/opt/agentic-host:/usr/bin:/bin|mixed|upper"
    );
    assert_eq!(exit.code, Some(0));

    // A cleared environment holds only what is set.
    let request = ExecStart::argv(["sh", "-c", "env | sort | tr '\\n' ' '"])
        .clear_env(true)
        .env(EnvVar::set("ONLY", "this"));
    let (out, _, _) = run(&*exec, request);
    let text = String::from_utf8_lossy(&out).into_owned();
    assert!(
        text.contains("ONLY=this") && !text.contains("HOME="),
        "{text}"
    );

    let (out, err, exit) = run(&*exec, script("echo to-out; echo to-err >&2; exit 7"));
    assert_eq!(String::from_utf8_lossy(&out).trim(), "to-out");
    assert_eq!(String::from_utf8_lossy(&err).trim(), "to-err");
    assert_eq!(exit.code, Some(7), "a real exit status is carried");

    // Every byte value, 300 KiB, through the program and back.
    let bytes: Vec<u8> = (0..300_000_u32)
        .map(|n| u8::try_from(n.wrapping_mul(31) % 256).unwrap())
        .collect();
    let mut request = ExecStart::argv(["cat"]);
    request.stdin = true;
    let process = exec.start(request).expect("cat starts");
    let (out, _, exit) = with_input(&*process, &bytes);
    assert_eq!(exit.code, Some(0));
    assert!(
        out == bytes,
        "{} bytes came back for {} sent",
        out.len(),
        bytes.len()
    );

    // Without a pipe the program sees an empty input.
    let (out, _, _) = run(&*exec, script("cat; echo done"));
    assert_eq!(String::from_utf8_lossy(&out).trim(), "done");

    // A request the distribution cannot run is refused before anything starts.
    assert!(exec.start(ExecStart::script("cmd", "dir")).is_err());
    assert!(exec.start(ExecStart::argv(["ls"]).listed(true)).is_err());

    // A running program is ended and `wsl.exe` collected within the bound.
    let process = exec.start(script("sleep 60")).expect("sleep starts");
    let started = Instant::now();
    let exit = process.kill().expect("a kill");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the kill took {:?}",
        started.elapsed()
    );
    assert!(exit.code.is_some() || exit.signal.is_some());
    assert_eq!(process.kill().expect("a second kill"), exit);

    // What the program started goes with it (or `describe` must not say it does).
    let process = exec
        .start(script("sleep 4242 & sleep 4243"))
        .expect("the sleepers start");
    std::thread::sleep(Duration::from_secs(2));
    let (_, _, here) = run(&*exec, script("pgrep -f 'sleep 424[23]' > /dev/null"));
    assert_eq!(here.code, Some(0), "the sleepers run in the distribution");
    process.kill().expect("a kill");
    std::thread::sleep(Duration::from_secs(2));
    let (_, _, left) = run(&*exec, script("pgrep -f 'sleep 424[23]' > /dev/null"));
    let gone = left.code == Some(1);
    if !gone {
        let _ = run(&*exec, script("pkill -f 'sleep 424[23]'; true"));
    }
    assert!(
        gone == exec
            .describe()
            .expect("it describes itself")
            .offers("kill_tree"),
        "a kill leaves the children running: {}",
        !gone
    );
}

#[test]
fn a_distribution_that_is_not_there_is_unavailable_and_refuses_to_start() {
    let settings = WslSettings {
        distribution: Some("agentic-host-no-such-distribution".into()),
        ..WslSettings::default()
    };
    let exec = built::<dyn ExecSource>(&settings);
    let info = exec.describe().expect("it describes itself");
    assert!(!info.available, "{info:?}");
    assert!(
        info.reason.as_deref().is_some_and(|why| !why.is_empty()),
        "{info:?}"
    );
    contract::exec(
        &*exec,
        &script("echo agentic-host"),
        &ContractSettings::default(),
    );

    let missing = WslSettings {
        distribution: Some("d".into()),
        executable: Some("agentic-host-no-such-wsl.exe".into()),
        ..WslSettings::default()
    };
    let exec = built::<dyn ExecSource>(&missing);
    let info = exec.describe().expect("it describes itself");
    assert!(
        !info.available
            && info
                .reason
                .as_deref()
                .unwrap_or_default()
                .contains("not found"),
        "{info:?}"
    );
    let refusal = exec
        .start(script("true"))
        .map(drop)
        .expect_err("nothing starts");
    assert_eq!(refusal.status, Status::GUATIAO_ERR_GONE);
}

#[test]
fn a_value_that_cannot_work_is_refused_when_the_provider_is_built() {
    let registry = registry();
    let offer = registry.offer::<dyn ExecSource>("wsl").unwrap().unwrap();
    for settings in [
        WslSettings::default(),
        WslSettings {
            distribution: Some("-d".into()),
            ..WslSettings::default()
        },
        WslSettings {
            distribution: Some("d".into()),
            queue_chunks: 0,
            ..WslSettings::default()
        },
    ] {
        assert!(offer.instantiate(&settings.to_value().unwrap()).is_err());
    }
}
