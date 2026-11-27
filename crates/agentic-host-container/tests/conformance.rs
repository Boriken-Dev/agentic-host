// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The exec and files suites over the container provider, built the way a host builds a provider (registered with
//! `register_local`, found by kind, configured from a value).
//!
//! Two targets. A stand-in engine (a script that answers `inspect` and runs `exec` lines with the local programs)
//! runs everywhere there is a POSIX shell. A real container runs when `AGENTIC_HOST_TEST_CONTAINER` names a
//! throwaway one; `AGENTIC_HOST_TEST_ENGINE` names the engine (`podman`) and
//! `AGENTIC_HOST_TEST_REQUIRE_CONTAINER=1` makes a missing container a failure.

use std::time::{Duration, Instant};

use agentic_host::contract::{self, ContractSettings};
use agentic_host::exec::{STDERR, STDOUT};
use agentic_host::guatiao::ToValue;
use agentic_host::guatiao::library::{Instance, Kind, Registry};
use agentic_host::model::{EnvVar, ExecStart, TerminalExit};
use agentic_host::{ExecSource, FilesSource, Process};
use agentic_host_container::ContainerSettings;

fn registry() -> Registry {
    let mut registry = Registry::new("agentic-host-container-tests", "0");
    registry
        .register_local("agentic-host-container", agentic_host_container::library)
        .expect("the container provider registers");
    registry
}

fn built<K: ?Sized + Kind>(settings: &ContainerSettings) -> Instance<K> {
    registry()
        .offer::<K>("container")
        .expect("the provider is registered")
        .expect("its table matches the kind")
        .instantiate(&settings.to_value().expect("a config is a value"))
        .expect("the configuration fits the provider's schema")
}

/// What a test runs against: the settings that reach it and a directory it may fill.
struct Target {
    settings: ContainerSettings,
    scratch: String,
    real: bool,
}

#[cfg(unix)]
mod stand_in {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::OnceLock;

    const SCRIPT: &str = r#"#!/bin/sh
case "$1" in
  inspect) echo true ;;
  exec)
    shift; dir=""; keep=""
    while :; do
      case "$1" in
        -i) keep=1; shift ;;
        -u) shift 2 ;;
        -w) dir="$2"; shift 2 ;;
        -e) shift 2 ;;
        *) break ;;
      esac
    done
    shift
    if [ -n "$dir" ]; then cd "$dir" || exit 126; fi
    if [ -z "$keep" ]; then exec "$@" < /dev/null; fi
    exec "$@" ;;
  *) echo "unknown command $1" >&2; exit 1 ;;
esac
"#;

    /// The stand-in program, written once for the whole test process (a file still open for writing while another
    /// thread starts a program makes that start fail with "text file busy").
    pub fn path() -> &'static PathBuf {
        static PATH: OnceLock<PathBuf> = OnceLock::new();
        PATH.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!(
                "agentic-host-container-stand-in-{}",
                std::process::id()
            ));
            std::fs::create_dir_all(&dir).expect("a scratch directory");
            let path = dir.join("container");
            std::fs::write(&path, SCRIPT).expect("the stand-in is written");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("it is executable");
            path
        })
    }
}

fn real_target() -> Option<Target> {
    let Ok(container) = std::env::var("AGENTIC_HOST_TEST_CONTAINER") else {
        assert!(
            std::env::var("AGENTIC_HOST_TEST_REQUIRE_CONTAINER").is_err(),
            "AGENTIC_HOST_TEST_REQUIRE_CONTAINER is set and AGENTIC_HOST_TEST_CONTAINER names no container"
        );
        eprintln!("skipped: AGENTIC_HOST_TEST_CONTAINER names no container");
        return None;
    };
    let settings = ContainerSettings {
        container: Some(container),
        engine: std::env::var("AGENTIC_HOST_TEST_ENGINE").ok(),
        ..ContainerSettings::default()
    };
    Some(Target {
        settings,
        scratch: format!("/tmp/agentic-host-container-{}", std::process::id()),
        real: true,
    })
}

#[cfg(unix)]
fn stand_in_target(name: &str) -> Target {
    let scratch = std::env::temp_dir().join(format!(
        "agentic-host-container-{name}-{}",
        std::process::id()
    ));
    Target {
        settings: ContainerSettings {
            container: Some("stand-in".to_owned()),
            engine: Some(stand_in::path().to_string_lossy().into_owned()),
            ..ContainerSettings::default()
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
    assert_eq!(info.provider, "container");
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
    assert_eq!(info.provider, "container");
    assert!(info.offers("read") && info.offers("write"), "{info:?}");
    cleanup(target);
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
fn the_stand_in_behaves() {
    behaviour(&stand_in_target("behaviour"));
}

#[cfg(unix)]
#[test]
fn a_container_that_is_not_there_is_unavailable_and_refuses_to_start() {
    let state = std::env::temp_dir().join(format!(
        "agentic-host-container-down-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&state).expect("a scratch directory");
    let down = state.join("container");
    std::fs::write(&down, "#!/bin/sh\necho offline >&2\nexit 1\n").expect("a program");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&down, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
    }
    let settings = ContainerSettings {
        container: Some("down".to_owned()),
        engine: Some(down.to_string_lossy().into_owned()),
        ..ContainerSettings::default()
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

    let missing = ContainerSettings {
        container: Some("down".to_owned()),
        engine: Some("agentic-host-no-such-engine".to_owned()),
        ..ContainerSettings::default()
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
    let offer = registry
        .offer::<dyn ExecSource>("container")
        .unwrap()
        .unwrap();
    for settings in [
        ContainerSettings {
            container: Some("-s".into()),
            ..ContainerSettings::default()
        },
        ContainerSettings::default(),
        ContainerSettings {
            container: Some("c".into()),
            queue_chunks: 0,
            ..ContainerSettings::default()
        },
    ] {
        assert!(offer.instantiate(&settings.to_value().unwrap()).is_err());
    }
}

#[test]
fn a_real_container_passes_the_exec_suite() {
    if let Some(target) = real_target() {
        exec_suite(&target);
    }
}

#[test]
fn a_real_container_passes_the_files_suite() {
    if let Some(target) = real_target() {
        files_suite(&target);
    }
}

#[test]
fn a_real_container_behaves() {
    if let Some(target) = real_target() {
        behaviour(&target);
    }
}
