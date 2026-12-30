// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The exec and files suites over the QEMU provider, built the way a host builds a provider (registered with
//! `register_local`, found by kind, configured from a value).
//!
//! Two guest agents. A stand-in (`tests/support/agent.rs`: the agent's protocol served on a loopback port, programs
//! run on this machine) runs wherever there is a POSIX shell. The real `qemu-ga`, started on a private socket in a
//! scratch directory (it serves the machine it runs on, which is what a guest's agent does inside the guest), runs
//! when the program is installed: `AGENTIC_HOST_TEST_QEMU_GA` names it, else it is looked for on the `PATH`;
//! `AGENTIC_HOST_TEST_REQUIRE_QEMU_GA=1` makes a missing one a failure.

#![cfg(unix)]

mod support;

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use agentic_host::contract::{self, ContractSettings};
use agentic_host::exec::{STDERR, STDOUT};
use agentic_host::files::{WriteOptions, read_to_end, write_replacing};
use agentic_host::guatiao::library::{Instance, Kind, Registry};
use agentic_host::guatiao::{Status, ToValue};
use agentic_host::model::{EnvVar, ExecStart, TerminalExit};
use agentic_host::{ExecSource, FilesSource, Process};
use agentic_host_qemu::QemuSettings;

fn registry() -> Registry {
    let mut registry = Registry::new("agentic-host-qemu-tests", "0");
    registry
        .register_local("agentic-host-qemu", agentic_host_qemu::library)
        .expect("the qemu provider registers");
    registry
}

fn built<K: ?Sized + Kind>(settings: &QemuSettings) -> Instance<K> {
    registry()
        .offer::<K>("qemu")
        .expect("the provider is registered")
        .expect("its table matches the kind")
        .instantiate(&settings.to_value().expect("a config is a value"))
        .expect("the configuration fits the provider's schema")
}

/// A guest agent a test talks to, and what keeps it running.
struct Target {
    settings: QemuSettings,
    scratch: std::path::PathBuf,
    _guard: Box<dyn std::any::Any>,
}

fn stand_in_target(name: &str) -> Target {
    let agent = support::agent::serve();
    let scratch =
        std::env::temp_dir().join(format!("agentic-host-qemu-{name}-{}", std::process::id()));
    Target {
        settings: QemuSettings {
            address: Some(agent.address()),
            ..QemuSettings::default()
        },
        scratch,
        _guard: Box::new(agent),
    }
}

fn real_target(name: &str) -> Option<Target> {
    let found = std::env::var("AGENTIC_HOST_TEST_QEMU_GA")
        .ok()
        .or_else(|| support::find_on_path("qemu-ga"));
    let Some(program) = found else {
        assert!(
            std::env::var("AGENTIC_HOST_TEST_REQUIRE_QEMU_GA").is_err(),
            "AGENTIC_HOST_TEST_REQUIRE_QEMU_GA is set and no qemu-ga was found"
        );
        eprintln!("skipped: no qemu-ga");
        return None;
    };
    let dir = std::env::temp_dir().join(format!("agentic-host-qga-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    let socket = dir.join("qga.sock");
    let child = std::process::Command::new(program)
        .args(["-m", "unix-listen", "-p"])
        .arg(&socket)
        .arg("-t")
        .arg(&dir)
        .arg("-f")
        .arg(dir.join("qga.pid"))
        .spawn()
        .expect("qemu-ga starts");
    let until = Instant::now() + Duration::from_secs(10);
    while !socket.exists() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(socket.exists(), "qemu-ga did not open its socket");
    Some(Target {
        settings: QemuSettings {
            socket: Some(socket.to_string_lossy().into_owned()),
            ..QemuSettings::default()
        },
        scratch: dir.join("files"),
        _guard: Box::new(support::Reaper { child, dir }),
    })
}

fn script(text: &str) -> ExecStart {
    ExecStart::script("sh", text)
}

/// Runs `request` to its end and answers its output and exit.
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
            let read = process.read(stream, &mut buffer, 50).expect("a read");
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

fn prepare(target: &Target) -> String {
    let _ = std::fs::remove_dir_all(&target.scratch);
    std::fs::create_dir_all(&target.scratch).expect("the scratch directory is made");
    target.scratch.to_string_lossy().into_owned()
}

fn exec_suite(target: &Target) {
    let exec = built::<dyn ExecSource>(&target.settings);
    contract::exec(
        &*exec,
        &script("echo agentic-host"),
        &ContractSettings::default(),
    );
    let info = exec.describe().expect("it describes itself");
    assert_eq!(info.provider, "qemu");
    for word in [
        "start",
        "stderr",
        "shell",
        "cwd",
        "env",
        "exit_status",
        "signals",
    ] {
        assert!(info.offers(word), "{word}: {info:?}");
    }
    for word in ["stdin", "kill_tree", "listed"] {
        assert!(info.lacks(word), "{word}: {info:?}");
    }
}

fn files_suite(target: &Target) {
    let root = prepare(target);
    let files = built::<dyn FilesSource>(&target.settings);
    contract::files(&*files, &root, &ContractSettings::default());
    let info = files.describe().expect("it describes itself");
    assert_eq!(info.provider, "qemu");
    assert!(info.offers("read") && info.offers("write"), "{info:?}");
    let _ = std::fs::remove_dir_all(&target.scratch);
}

/// Digits no other target, test or run on this machine uses at the same time: the stand-in's programs and those of a
/// real `qemu-ga` run side by side here, and a search by name sees them all.
fn mark() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let nth = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}{nth:03}", std::process::id())
}

/// What the suites do not ask.
fn behaviour(target: &Target) {
    let exec = built::<dyn ExecSource>(&target.settings);

    // A program's request reaches it: a directory, a changed environment, quoting.
    let request = script("printf '%s|%s|%s' \"$PWD\" \"$AH_SET\" \"${AH_GONE-unset}\"")
        .cwd("/")
        .env(EnvVar::set("AH_SET", "a value with spaces and 'quotes'"))
        .env(EnvVar::set("AH_GONE", "x"))
        .env(EnvVar::remove("AH_GONE"));
    let (out, _, exit) = run(&*exec, request);
    assert_eq!(
        String::from_utf8_lossy(&out),
        "/|a value with spaces and 'quotes'|unset"
    );
    assert_eq!(exit.code, Some(0));

    // The two outputs apart, and a real exit status; a plain program goes straight to the agent.
    let (out, err, exit) = run(&*exec, script("echo to-out; echo to-err >&2; exit 7"));
    assert_eq!(String::from_utf8_lossy(&out).trim(), "to-out");
    assert_eq!(String::from_utf8_lossy(&err).trim(), "to-err");
    assert_eq!(exit.code, Some(7));
    let (out, _, exit) = run(&*exec, ExecStart::argv(["echo", "plain", "words"]));
    assert_eq!(String::from_utf8_lossy(&out).trim(), "plain words");
    assert_eq!(exit.code, Some(0));

    // A program the guest does not have is refused at start; a pipe is refused because the agent takes input only at
    // start.
    let missing = exec
        .start(ExecStart::argv(["/agentic-host/no/such/program"]))
        .map(drop)
        .expect_err("a missing program does not start");
    assert_eq!(missing.status, Status::GUATIAO_ERR_NOT_FOUND, "{missing:?}");
    let mut piped = ExecStart::argv(["cat"]);
    piped.stdin = true;
    assert!(exec.start(piped).is_err());
    assert!(exec.start(ExecStart::script("cmd", "dir")).is_err());

    // Output that outgrows one buffer arrives whole, in order, from a program that ran for a while.
    let (out, _, exit) = run(
        &*exec,
        script("sleep 1; head -c 300000 /dev/zero | tr '\\0' 'x'"),
    );
    assert_eq!(exit.code, Some(0));
    assert!(
        out.len() == 300_000 && out.iter().all(|&byte| byte == b'x'),
        "{} bytes",
        out.len()
    );

    // A signal reaches a program that handles it, and a kill ends it and what it started.
    let process = exec
        .start(script("trap 'exit 5' TERM; while :; do sleep 0.1; done"))
        .expect("the loop starts");
    std::thread::sleep(Duration::from_millis(500));
    let delivery = process.signal("terminate").expect("a signal");
    assert!(delivery.delivered, "{delivery:?}");
    let exit = process
        .wait(10_000)
        .expect("a wait")
        .expect("the program ended");
    assert_eq!(exit.code, Some(5), "{exit:?}");
    assert!(
        !process
            .signal("terminate")
            .expect("a late signal")
            .delivered
    );

    let mark = mark();
    // `$` in the pattern and the brackets keep it from matching the shell that searches.
    let search = format!("pgrep -f 'sleep 424[23][.]{mark}$' > /dev/null");
    let process = exec
        .start(script(&format!("sleep 4242.{mark} & sleep 4243.{mark}")))
        .expect("the sleepers start");
    std::thread::sleep(Duration::from_millis(500));
    let (_, _, here) = run(&*exec, script(&search));
    assert_eq!(here.code, Some(0), "the search finds the sleepers");
    let started = Instant::now();
    let exit = process.kill().expect("a kill");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the kill took {:?}",
        started.elapsed()
    );
    assert!(exit.code.is_some() || exit.signal.is_some(), "{exit:?}");
    assert_eq!(process.kill().expect("a second kill"), exit);
    let (_, _, left) = run(&*exec, script(&search));
    assert_eq!(
        left.code,
        Some(1),
        "a child of the killed program is still running"
    );
}

fn files_behaviour(target: &Target) {
    let root = prepare(target);
    let files = built::<dyn FilesSource>(&target.settings);
    let dir = files.open_dir(&root).expect("the directory opens");
    // Every byte value, 300 KiB, written through the guest's input and read back.
    let bytes: Vec<u8> = (0..300_000_u32)
        .map(|n| u8::try_from(n.wrapping_mul(31) % 256).unwrap())
        .collect();
    write_replacing(&*dir, "blob", &bytes, WriteOptions::default().atomic(false))
        .expect("the file is written");
    let back = read_to_end(&*dir, "blob", 1 << 20).expect("the file is read");
    assert!(
        back == bytes,
        "{} bytes came back for {} written",
        back.len(),
        bytes.len()
    );
    let _ = std::fs::remove_dir_all(&target.scratch);
}

#[test]
fn the_stand_in_passes_the_exec_suite() {
    exec_suite(&stand_in_target("exec"));
}

#[test]
fn the_stand_in_passes_the_files_suite() {
    files_suite(&stand_in_target("files"));
}

#[test]
fn the_stand_in_behaves() {
    behaviour(&stand_in_target("behaviour"));
    files_behaviour(&stand_in_target("blob"));
}

#[test]
fn qemu_ga_passes_the_exec_suite() {
    if let Some(target) = real_target("exec") {
        exec_suite(&target);
    }
}

#[test]
fn qemu_ga_passes_the_files_suite() {
    if let Some(target) = real_target("files") {
        files_suite(&target);
    }
}

#[test]
fn qemu_ga_behaves() {
    if let Some(target) = real_target("behaviour") {
        behaviour(&target);
    }
    if let Some(target) = real_target("blob") {
        files_behaviour(&target);
    }
}

#[test]
fn an_agent_that_is_not_there_is_unavailable_and_refuses_to_start() {
    // Nothing listens on a port that was just released.
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        listener.local_addr().expect("its address").port()
    };
    let settings = QemuSettings {
        address: Some(format!("127.0.0.1:{port}")),
        ..QemuSettings::default()
    };
    let exec = built::<dyn ExecSource>(&settings);
    let info = exec.describe().expect("it describes itself");
    assert!(!info.available, "{info:?}");
    contract::exec(
        &*exec,
        &script("echo agentic-host"),
        &ContractSettings::default(),
    );
    let files = built::<dyn FilesSource>(&settings);
    assert!(!files.describe().expect("it describes itself").available);
}

#[test]
fn a_value_that_cannot_work_is_refused_when_the_provider_is_built() {
    let registry = registry();
    let offer = registry.offer::<dyn ExecSource>("qemu").unwrap().unwrap();
    for settings in [
        QemuSettings::default(),
        QemuSettings {
            address: Some("127.0.0.1:1".into()),
            socket: Some("/tmp/x".into()),
            ..QemuSettings::default()
        },
    ] {
        assert!(offer.instantiate(&settings.to_value().unwrap()).is_err());
    }
}
