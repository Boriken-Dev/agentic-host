// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The exec, files and terminal suites over the adb provider, built the way a host builds a provider (registered
//! with `register_local`, found by kind, configured from a value).
//!
//! Two targets. A stand-in `adb` (a script that answers `get-state` and runs `shell` lines with the local `sh`) runs
//! everywhere there is a POSIX shell. A real device runs when `AGENTIC_HOST_TEST_ADB_SERIAL` names one (an emulator
//! or a container such as Waydroid, never a person's phone); `AGENTIC_HOST_TEST_ADB` names the `adb` program and
//! `AGENTIC_HOST_TEST_REQUIRE_ADB=1` makes a missing device a failure.

use std::time::{Duration, Instant};

use agentic_host::contract::{self, ContractSettings};
use agentic_host::exec::{STDERR, STDOUT};
use agentic_host::guatiao::ToValue;
use agentic_host::guatiao::library::{Instance, Kind, Registry};
use agentic_host::model::{EnvVar, ExecStart, ProgramSpec, TerminalExit, TerminalOpen};
use agentic_host::{ExecSource, FilesSource, Process, TerminalSource};
use agentic_host_adb::AdbSettings;

fn registry() -> Registry {
    let mut registry = Registry::new("agentic-host-adb-tests", "0");
    registry
        .register_local("agentic-host-adb", agentic_host_adb::library)
        .expect("the adb provider registers");
    registry
}

fn built<K: ?Sized + Kind>(settings: &AdbSettings) -> Instance<K> {
    registry()
        .offer::<K>("adb")
        .expect("the provider is registered")
        .expect("its table matches the kind")
        .instantiate(&settings.to_value().expect("a config is a value"))
        .expect("the configuration fits the provider's schema")
}

/// What a test runs against: the settings that reach it and a directory it may fill.
struct Target {
    settings: AdbSettings,
    scratch: String,
    real: bool,
}

#[cfg(unix)]
mod stand_in {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::OnceLock;

    const SCRIPT: &str = r#"#!/bin/sh
if [ "$1" = "-s" ]; then shift 2; fi
case "$1" in
  get-state) echo device ;;
  shell) shift; if [ "$1" = "-tt" ]; then shift; fi; exec sh -c "$1" ;;
  *) echo "unknown command $1" >&2; exit 1 ;;
esac
"#;

    /// The stand-in program, written once for the whole test process (a file still open for writing while another
    /// thread starts a program makes that start fail with "text file busy").
    pub fn path() -> &'static PathBuf {
        static PATH: OnceLock<PathBuf> = OnceLock::new();
        PATH.get_or_init(|| {
            let dir = std::env::temp_dir()
                .join(format!("agentic-host-adb-stand-in-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("a scratch directory");
            let path = dir.join("adb");
            std::fs::write(&path, SCRIPT).expect("the stand-in is written");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("it is executable");
            path
        })
    }
}

fn real_target() -> Option<Target> {
    let Ok(serial) = std::env::var("AGENTIC_HOST_TEST_ADB_SERIAL") else {
        assert!(
            std::env::var("AGENTIC_HOST_TEST_REQUIRE_ADB").is_err(),
            "AGENTIC_HOST_TEST_REQUIRE_ADB is set and AGENTIC_HOST_TEST_ADB_SERIAL names no device"
        );
        eprintln!("skipped: AGENTIC_HOST_TEST_ADB_SERIAL names no device");
        return None;
    };
    let settings = AdbSettings {
        serial: Some(serial),
        executable: std::env::var("AGENTIC_HOST_TEST_ADB").ok(),
        ..AdbSettings::default()
    };
    Some(Target {
        settings,
        scratch: format!("/data/local/tmp/agentic-host-adb-{}", std::process::id()),
        real: true,
    })
}

#[cfg(unix)]
fn stand_in_target(name: &str) -> Target {
    let scratch =
        std::env::temp_dir().join(format!("agentic-host-adb-{name}-{}", std::process::id()));
    Target {
        settings: AdbSettings {
            executable: Some(stand_in::path().to_string_lossy().into_owned()),
            ..AdbSettings::default()
        },
        scratch: scratch.to_string_lossy().into_owned(),
        real: false,
    }
}

fn script(text: &str) -> ExecStart {
    ExecStart::script("sh", text)
}

/// Runs `text` to its end and answers its output and exit.
fn run(exec: &dyn ExecSource, request: ExecStart) -> (Vec<u8>, Vec<u8>, TerminalExit) {
    let process = exec.start(request).expect("the program starts");
    drain(&*process, &[])
}

fn drain(process: &dyn Process, input: &[u8]) -> (Vec<u8>, Vec<u8>, TerminalExit) {
    // Standard input is written from a thread: a program that echoes it must be read meanwhile.
    std::thread::scope(|scope| {
        if !input.is_empty() {
            scope.spawn(|| {
                for piece in input.chunks(16 * 1024) {
                    process.write(piece).expect("input is taken");
                }
                process.close_input().expect("input closes");
            });
        }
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

fn exec_suite(target: &Target) {
    let exec = built::<dyn ExecSource>(&target.settings);
    contract::exec(
        &*exec,
        &script("echo agentic-host"),
        &ContractSettings::default(),
    );
    let info = exec.describe().expect("it describes itself");
    assert_eq!(info.provider, "adb");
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
    for word in ["signals", "kill_tree", "listed"] {
        assert!(info.lacks(word), "{word}: {info:?}");
    }
}

fn files_suite(target: &Target) {
    prepare(target);
    let files = built::<dyn FilesSource>(&target.settings);
    contract::files(&*files, &target.scratch, &ContractSettings::default());
    let info = files.describe().expect("it describes itself");
    assert_eq!(info.provider, "adb");
    assert!(info.offers("read") && info.offers("write"), "{info:?}");
    // An unrooted Android's shell may make no hard link.
    assert!(info.lacks("hard_link"), "{info:?}");
    cleanup(target);
}

fn terminal_suite(target: &Target) {
    let terminal = built::<dyn TerminalSource>(&target.settings);
    let mut open = TerminalOpen::default();
    open.program = Some(ProgramSpec::default().shell("sh"));
    let settings = ContractSettings {
        terminal_output: Some(b"agentic-host"),
        ..ContractSettings::default()
    };
    contract::terminal(&*terminal, open, &settings);
    let info = terminal.describe().expect("it describes itself");
    for word in ["read", "write", "programs"] {
        assert!(info.offers(word), "{word}: {info:?}");
    }
    for word in ["resize", "signals"] {
        assert!(info.lacks(word), "{word}: {info:?}");
    }
}

/// What the suites do not ask: how a program's request reaches it, binary input, the two outputs apart, an exit
/// status, and a kill that ends the client at once.
fn behaviour(target: &Target) {
    let exec = built::<dyn ExecSource>(&target.settings);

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
    let (out, _, exit) = drain(&*process, &bytes);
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

    // A request the target cannot run is refused before anything starts.
    assert!(exec.start(ExecStart::script("cmd", "dir")).is_err());
    assert!(exec.start(ExecStart::argv(["ls"]).listed(true)).is_err());

    // A running program is ended, and the client is collected within the bound.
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
    if target.real {
        // What the program started is ended with it only if `describe` says so.
        let process = exec
            .start(script("sleep 4242 & sleep 4243"))
            .expect("the sleepers start");
        std::thread::sleep(Duration::from_secs(2));
        let (_, _, here) = run(
            &*exec,
            script("pgrep -f 'sleep 424[23]' > /dev/null || ps | grep -q 'sleep 424[23]'"),
        );
        assert_eq!(here.code, Some(0), "the sleepers run on the target");
        process.kill().expect("a kill");
        std::thread::sleep(Duration::from_secs(2));
        let (_, _, left) = run(&*exec, script("pgrep -f 'sleep 424[23]' > /dev/null"));
        let gone = left.code != Some(0);
        let _ = run(&*exec, script("pkill -f 'sleep 424[23]'; true"));
        let offers = exec
            .describe()
            .expect("it describes itself")
            .offers("kill_tree");
        assert!(
            gone == offers,
            "after a kill the children are gone: {gone}, `describe` offers kill_tree: {offers}"
        );
    }
}

#[cfg(unix)]
#[test]
fn the_stand_in_passes_the_exec_suite() {
    exec_suite(&stand_in_target("exec"));
}

#[cfg(unix)]
#[test]
fn the_stand_in_passes_the_files_suite() {
    files_suite(&stand_in_target("files"));
}

#[cfg(unix)]
#[test]
fn hard_links_are_offered_when_the_settings_say_so() {
    let mut target = stand_in_target("links");
    target.settings.hard_links = true;
    prepare(&target);
    let files = built::<dyn FilesSource>(&target.settings);
    contract::files(&*files, &target.scratch, &ContractSettings::default());
    assert!(
        files
            .describe()
            .expect("it describes itself")
            .offers("hard_link")
    );
    cleanup(&target);
}

#[cfg(unix)]
#[test]
fn the_stand_in_passes_the_terminal_suite() {
    terminal_suite(&stand_in_target("terminal"));
}

#[cfg(unix)]
#[test]
fn the_stand_in_behaves() {
    behaviour(&stand_in_target("behaviour"));
}

#[cfg(unix)]
#[test]
fn a_device_that_is_not_there_is_unavailable_and_refuses_to_start() {
    let state = std::env::temp_dir().join(format!("agentic-host-adb-down-{}", std::process::id()));
    std::fs::create_dir_all(&state).expect("a scratch directory");
    let down = state.join("adb");
    std::fs::write(&down, "#!/bin/sh\necho offline >&2\nexit 1\n").expect("a program");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&down, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
    }
    let settings = AdbSettings {
        executable: Some(down.to_string_lossy().into_owned()),
        ..AdbSettings::default()
    };
    let exec = built::<dyn ExecSource>(&settings);
    let info = exec.describe().expect("it describes itself");
    assert!(!info.available);
    assert!(
        info.reason
            .as_deref()
            .unwrap_or_default()
            .contains("offline"),
        "{info:?}"
    );
    contract::exec(
        &*exec,
        &script("echo agentic-host"),
        &ContractSettings::default(),
    );
    let _ = std::fs::remove_dir_all(&state);

    let missing = AdbSettings {
        executable: Some("agentic-host-no-such-adb".to_owned()),
        ..AdbSettings::default()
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
}

#[test]
fn a_value_that_cannot_work_is_refused_when_the_provider_is_built() {
    let registry = registry();
    let offer = registry.offer::<dyn ExecSource>("adb").unwrap().unwrap();
    for settings in [
        AdbSettings {
            serial: Some("-s".into()),
            ..AdbSettings::default()
        },
        AdbSettings {
            queue_chunks: 0,
            ..AdbSettings::default()
        },
    ] {
        assert!(offer.instantiate(&settings.to_value().unwrap()).is_err());
    }
}

#[test]
fn a_real_device_passes_the_exec_suite() {
    if let Some(target) = real_target() {
        exec_suite(&target);
    }
}

#[test]
fn a_real_device_passes_the_files_suite() {
    if let Some(target) = real_target() {
        files_suite(&target);
    }
}

#[test]
fn a_real_device_passes_the_terminal_suite() {
    if let Some(target) = real_target() {
        terminal_suite(&target);
    }
}

#[test]
fn a_real_device_behaves() {
    if let Some(target) = real_target() {
        behaviour(&target);
    }
}
