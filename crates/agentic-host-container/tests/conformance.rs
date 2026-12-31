// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The exec and files suites over the container provider, built the way a host builds a provider (registered with
//! `register_local`, found by kind, configured from a value).
//!
//! Two targets. A stand-in engine (a script that answers `inspect` and runs `exec` lines with the local programs)
//! runs everywhere there is a POSIX shell. A real container runs when `AGENTIC_HOST_TEST_CONTAINER` names a
//! throwaway one; `AGENTIC_HOST_TEST_ENGINE` names the engine (`podman`) and
//! `AGENTIC_HOST_TEST_REQUIRE_CONTAINER=1` makes a missing container a failure. One test needs a second container,
//! named by `AGENTIC_HOST_TEST_READONLY_CONTAINER`: its file system read-only, `/tmp` included, and `/state` writable.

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
    name="$1"; shift
    # An image without sh, in the words and statuses of crun (127) and of Docker (126).
    if [ "$1" = sh ]; then
      case "$name" in
        no-sh) echo 'Error: crun: executable file `sh` not found in $PATH' >&2; exit 127 ;;
        no-sh-docker) echo 'OCI runtime exec failed: exec: "sh": executable file not found' >&2; exit 126 ;;
      esac
    fi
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

/// How long a test waits for one thing a container does. A loaded engine takes seconds over one `exec`; every
/// program a test ends sleeps far longer than this.
const PATIENCE: Duration = Duration::from_secs(90);

fn real_target(name: &str) -> Option<Target> {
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
        kill_wait: agentic_host::Interval::from_secs(60),
        inside_wait: agentic_host::Interval::from_secs(60),
        probe_timeout: agentic_host::Interval::from_secs(60),
        files_deadline: agentic_host::Interval::from_secs(180),
        ..ContainerSettings::default()
    };
    Some(Target {
        settings,
        scratch: format!("/tmp/agentic-host-container-{name}-{}", std::process::id()),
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
        let until = Instant::now() + PATIENCE;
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

/// The settings of `target` with no guard: the set-up and the clean-up of a test run where its state directory is not.
fn unguarded(target: &Target) -> ContainerSettings {
    ContainerSettings {
        guard: false,
        ..target.settings.clone()
    }
}

fn prepare(target: &Target) {
    let exec = built::<dyn ExecSource>(&unguarded(target));
    let (_, _, exit) = run(
        &*exec,
        script(&format!("rm -rf '{0}' && mkdir -p '{0}'", target.scratch)),
    );
    assert_eq!(exit.code, Some(0), "the scratch directory is made");
}

fn cleanup(target: &Target) {
    let exec = built::<dyn ExecSource>(&unguarded(target));
    let _ = run(&*exec, script(&format!("rm -rf '{}'", target.scratch)));
}

/// The suites' own waits, patient with a real engine.
fn suite_settings(target: &Target) -> ContractSettings {
    let mut settings = ContractSettings::default();
    if target.real {
        settings.slack = Duration::from_secs(30);
    }
    settings
}

fn exec_suite(target: &Target) {
    let exec = built::<dyn ExecSource>(&target.settings);
    contract::exec(
        &*exec,
        &script("echo agentic-host"),
        &suite_settings(target),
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
        "signals",
        "kill_tree",
    ] {
        assert!(info.offers(word), "{word}: {info:?}");
    }
    for word in ["listed", "x11_forward"] {
        assert!(info.lacks(word), "{word}: {info:?}");
    }
}

fn files_suite(target: &Target) {
    prepare(target);
    let files = built::<dyn FilesSource>(&target.settings);
    contract::files(&*files, &target.scratch, &suite_settings(target));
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
    let process = exec.start(script("sleep 600")).expect("sleep starts");
    let started = Instant::now();
    let exit = process.kill().expect("a kill");
    assert!(
        started.elapsed() < PATIENCE,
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
        let both =
            |exec: &dyn ExecSource| running_on(exec, "sleep 4242") + running_on(exec, "sleep 4243");
        until("the sleepers run on the target", || both(&*exec) == 2);
        process.kill().expect("a kill");
        std::thread::sleep(Duration::from_secs(2));
        let gone = both(&*exec) == 0;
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
    if let Some(target) = real_target("exec") {
        exec_suite(&target);
    }
}

#[test]
fn a_real_container_passes_the_files_suite() {
    if let Some(target) = real_target("files") {
        files_suite(&target);
    }
}

#[test]
fn a_real_container_behaves() {
    if let Some(target) = real_target("behaviour") {
        behaviour(&target);
    }
}

// What a program's end, a signal and the host's death do to it inside the container.

/// The processes of the target whose whole command line is `program` (a `sleep` and a number): its own, not the
/// shells whose script names it.
fn running_on(exec: &dyn ExecSource, program: &str) -> usize {
    let (head, tail) = program.split_at(program.len() - 2);
    let scan = ExecStart::argv([
        "sh",
        "-c",
        r#"n=0; for p in /proc/[0-9]*; do c=$(tr '\0' ' ' < $p/cmdline 2>/dev/null); case "$c" in "$1$2 ") n=$((n+1));; esac; done; echo $n"#,
        "scan",
        head,
        tail,
    ]);
    let (out, _, exit) = run(exec, scan);
    assert_eq!(exit.code, Some(0));
    String::from_utf8_lossy(&out)
        .trim()
        .parse()
        .expect("a count")
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let limit = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < limit, "{what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn read_out(process: &dyn Process, stream: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        match usize::try_from(process.read(stream, &mut buffer, 50).expect("a read")) {
            Ok(count) => out.extend_from_slice(&buffer[..count]),
            Err(_) => return out,
        }
    }
}

/// The target with a state directory of its own inside its scratch directory.
fn guarded_target(mut target: Target) -> Target {
    target.settings.state_dir = Some(format!("{}/state", target.scratch));
    target
}

fn prepare_state(target: &Target) {
    prepare(target);
    let exec = built::<dyn ExecSource>(&unguarded(target));
    let (_, _, exit) = run(
        &*exec,
        script(&format!("mkdir -p '{}/state'", target.scratch)),
    );
    assert_eq!(exit.code, Some(0));
}

fn files_left(target: &Target) -> String {
    let exec = built::<dyn ExecSource>(&unguarded(target));
    let (out, _, exit) = run(
        &*exec,
        script(&format!(
            "n=0; for f in '{}'/state/ah-*; do [ -e \"$f\" ] && n=$((n+1)); done; echo $n",
            target.scratch
        )),
    );
    assert_eq!(exit.code, Some(0));
    String::from_utf8_lossy(&out).trim().to_owned()
}

fn guard_suite(target: &Target) {
    prepare_state(target);
    let exec = built::<dyn ExecSource>(&target.settings);
    let scan = built::<dyn ExecSource>(&unguarded(target));

    // An ordinary cancel ends the program and what it started.
    let process = exec
        .start(script("sleep 4701 & sleep 4702 & wait"))
        .expect("it starts");
    until("both sleepers run", || {
        running_on(&*scan, "sleep 4701") + running_on(&*scan, "sleep 4702") == 2
    });
    let started = Instant::now();
    let exit = process.kill().expect("a kill");
    assert!(started.elapsed() < PATIENCE, "{:?}", started.elapsed());
    assert!(exit.code == Some(137) || exit.signal == Some(9), "{exit:?}");
    until("both sleepers are gone", || {
        running_on(&*scan, "sleep 4701") + running_on(&*scan, "sleep 4702") == 0
    });
    assert_eq!(process.kill().expect("a second kill"), exit);

    // A signal by the program's id: the program traps it, runs its handler and ends with its own status.
    let process = exec
        .start(script("trap 'echo got; exit 5' TERM; sleep 4703 & wait"))
        .expect("it starts");
    until("it runs", || running_on(&*scan, "sleep 4703") == 1);
    let pid = process.pid().expect("an id").expect("there is one");
    let (_, _, alive) = run(&*exec, script(&format!("kill -0 {pid}")));
    assert_eq!(alive.code, Some(0), "pid {pid} is a process of the target");
    assert!(
        !process
            .signal("no-such-signal")
            .expect("an answer")
            .delivered
    );
    let sent = process.signal("terminate").expect("sent");
    assert!(sent.delivered && !sent.ended, "{sent:?}");
    let exit = process.wait(90_000).expect("a wait").expect("it ended");
    assert_eq!(exit.code, Some(5), "{exit:?}");
    assert!(String::from_utf8_lossy(&read_out(&*process, STDOUT)).contains("got"));
    until("the sleeper is gone", || {
        running_on(&*scan, "sleep 4703") == 0
    });

    // A program that ignores SIGTERM is not ended by it, and is by a kill.
    let process = exec
        .start(script("trap '' TERM; sleep 4704 & sleep 4705; echo late"))
        .expect("it starts");
    until("both run", || {
        running_on(&*scan, "sleep 4704") + running_on(&*scan, "sleep 4705") == 2
    });
    assert!(process.signal("terminate").expect("sent").delivered);
    assert!(
        process.wait(1_500).expect("a wait").is_none(),
        "it ignores SIGTERM"
    );
    let sent = process.signal("kill").expect("sent");
    assert!(sent.delivered && sent.ended, "{sent:?}");
    let exit = process.wait(90_000).expect("a wait").expect("it ended");
    assert!(exit.code == Some(137) || exit.signal == Some(9), "{exit:?}");
    until("both are gone", || {
        running_on(&*scan, "sleep 4704") + running_on(&*scan, "sleep 4705") == 0
    });

    // A time limit is a kill the caller asks for after the deadline.
    let process = exec
        .start(script("sleep 4706 & sleep 4707; echo never"))
        .expect("it starts");
    until("both run", || {
        running_on(&*scan, "sleep 4706") + running_on(&*scan, "sleep 4707") == 2
    });
    let captured = agentic_host_child::capture(&*process, Some(Duration::from_secs(2)), 1024)
        .expect("capture");
    assert!(captured.exit.is_none(), "{captured:?}");
    until("both are gone", || {
        running_on(&*scan, "sleep 4706") + running_on(&*scan, "sleep 4707") == 0
    });

    // What a program's end is: 0, 3 and a signal.
    for (text, code) in [("exit 0", 0), ("exit 3", 3)] {
        let (_, _, exit) = run(&*exec, script(text));
        assert_eq!(exit.code, Some(code), "{text}");
    }
    let (_, _, exit) = run(&*exec, script("kill -KILL $$"));
    assert!(exit.code == Some(137) || exit.signal == Some(9), "{exit:?}");

    // Interrupt and quit reach a program: it ignores what it would ignore with no guard, and no more.
    for (name, number) in [("interrupt", 2), ("quit", 3)] {
        let process = exec
            .start(ExecStart::argv(["sleep", "4708"]))
            .expect("it starts");
        until("it runs", || running_on(&*scan, "sleep 4708") == 1);
        assert!(process.signal(name).expect("sent").delivered);
        let exit = process.wait(90_000).expect("a wait").expect("it ended");
        assert!(
            exit.code == Some(128 + number) || exit.signal == Some(number),
            "{name}: {exit:?}"
        );
    }
    let ignored = || script("grep SigIgn /proc/self/status");
    assert_eq!(
        String::from_utf8_lossy(&run(&*exec, ignored()).0),
        String::from_utf8_lossy(&run(&*scan, ignored()).0)
    );

    // Nothing is said on standard error for a program a signal ended.
    let (_, err, _) = run(&*exec, script("kill -KILL $$"));
    assert_eq!(String::from_utf8_lossy(&err), "");

    // 10 MiB of output arrive whole and in order, standard error apart.
    let process = exec
        .start(script(
            "echo to-err >&2; yes 0123456789abcdef | head -c 10485760",
        ))
        .expect("it starts");
    let (out, err) = std::thread::scope(|scope| {
        let err = scope.spawn(|| read_out(&*process, STDERR));
        let out = read_out(&*process, STDOUT);
        (out, err.join().expect("the reader"))
    });
    let expected: Vec<u8> = "0123456789abcdef\n"
        .bytes()
        .cycle()
        .take(10_485_760)
        .collect();
    assert!(out == expected, "{} bytes of 10485760", out.len());
    assert_eq!(String::from_utf8_lossy(&err).trim(), "to-err");
    assert_eq!(
        process.wait(90_000).expect("a wait").expect("ended").code,
        Some(0)
    );

    // A program that closes its own standard input and then runs on, quiet, is left alone.
    let mut request = script("exec 0<&-; sleep 6; echo still-here");
    request.stdin = true;
    let process = exec.start(request).expect("it starts");
    assert!(process.wait(3_000).expect("a wait").is_none(), "it runs on");
    assert_eq!(read_out(&*process, STDOUT), b"still-here\n");
    assert_eq!(
        process.wait(90_000).expect("a wait").expect("ended").code,
        Some(0)
    );

    // It is not on a terminal: its three streams are pipes, as they were.
    let mut request = script("if [ -t 0 ] || [ -t 1 ] || [ -t 2 ]; then exit 1; fi");
    request.stdin = true;
    let (_, _, exit) = run(&*exec, request);
    assert_eq!(
        exit.code,
        Some(0),
        "a program of the container has no terminal"
    );
    assert!(!matches!(
        registry().offer::<dyn agentic_host::TerminalSource>("container"),
        Some(Ok(_))
    ));

    // Nothing is left of the ones that ended.
    assert_eq!(files_left(target), "0");
    cleanup(target);
}

fn unwritable_state(target: &Target) {
    unwritable_state_at(&ContainerSettings {
        state_dir: Some("/agentic-host-no-such-directory".into()),
        ..target.settings.clone()
    });
}

/// A start under `settings`, whose state directory cannot be written, ends before the program with a line that says so.
fn unwritable_state_at(settings: &ContainerSettings) {
    let exec = built::<dyn ExecSource>(settings);
    let (out, err, exit) = run(&*exec, script("echo ran"));
    assert_eq!(exit.code, Some(126), "{exit:?}");
    assert!(out.is_empty(), "the program did not run");
    let err = String::from_utf8_lossy(&err);
    assert!(
        err.contains("cannot write") && err.contains("state_dir"),
        "the error names the setting: {err}"
    );
}

fn without_the_guard(target: &Target) {
    let settings = ContainerSettings {
        guard: false,
        ..target.settings.clone()
    };
    let exec = built::<dyn ExecSource>(&settings);
    let info = exec.describe().expect("it describes itself");
    for word in ["signals", "kill_tree"] {
        assert!(info.lacks(word), "{word}: {info:?}");
    }
    let (out, _, exit) = run(&*exec, script("echo plain"));
    assert_eq!(String::from_utf8_lossy(&out).trim(), "plain");
    assert_eq!(exit.code, Some(0));
    let process = exec.start(script("sleep 1")).expect("it starts");
    assert!(process.signal("terminate").is_err());
    assert!(process.pid().expect("an answer").is_none());
    process.kill().expect("a kill");
}

/// Without `sh` the guard starts nothing: the engine says so in its own words, and one line more names `guard`.
fn without_sh(settings: &ContainerSettings) {
    let exec = built::<dyn ExecSource>(settings);
    let (_, err, exit) = run(&*exec, ExecStart::argv(["echo", "hello"]));
    let err = String::from_utf8_lossy(&err);
    assert!(matches!(exit.code, Some(126 | 127)), "{exit:?}: {err}");
    assert!(
        err.contains("sh") && err.ends_with("set guard = false to run a program without it\n"),
        "{err}"
    );

    let settings = ContainerSettings {
        guard: false,
        ..settings.clone()
    };
    let exec = built::<dyn ExecSource>(&settings);
    let (out, err, exit) = run(&*exec, ExecStart::argv(["echo", "hello"]));
    assert_eq!(exit.code, Some(0), "{}", String::from_utf8_lossy(&err));
    assert_eq!(out, b"hello\n", "what the line says to do runs the program");
}

#[cfg(unix)]
#[test]
fn the_stand_in_without_sh_names_guard() {
    for container in ["no-sh", "no-sh-docker"] {
        let mut target = stand_in_target("no-sh");
        target.settings.container = Some(container.to_owned());
        without_sh(&target.settings);
    }
}

/// A program that itself ends 127, where `sh` is there, has only what it wrote.
#[cfg(unix)]
#[test]
fn a_program_that_ends_127_is_told_nothing_about_the_guard() {
    let target = stand_in_target("ends-127");
    let exec = built::<dyn ExecSource>(&target.settings);
    let (_, err, exit) = run(&*exec, script("echo mine >&2; exit 127"));
    assert_eq!(exit.code, Some(127));
    assert_eq!(err, b"mine\n");
}

/// The guard's look at how the client ended never makes a read outlast its own wait, and the end of standard error
/// is still told while the program that closed it runs on.
#[cfg(unix)]
#[test]
fn a_program_that_closes_standard_error_and_runs_on_does_not_hold_a_read() {
    use agentic_host::exec::{READ_ENDED, READ_NONE};

    let mut target = stand_in_target("closes-stderr");
    target.settings.kill_wait = agentic_host::Interval::from_secs(10);
    let exec = built::<dyn ExecSource>(&target.settings);
    let process = exec
        .start(script("exec 2>&-; sleep 120"))
        .expect("it starts");
    let mut buffer = [0u8; 64];
    let deadline = Instant::now() + PATIENCE;
    loop {
        let started = Instant::now();
        let count = process.read(STDERR, &mut buffer, 100).expect("a read");
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "a read outlasted its own wait"
        );
        if count == READ_ENDED {
            break;
        }
        assert_eq!(count, READ_NONE);
        assert!(Instant::now() < deadline, "the end was never told");
    }
    assert!(
        process.wait(0).expect("an answer").is_none(),
        "the program runs on"
    );
    process.kill().expect("a kill");
}

/// `AGENTIC_HOST_TEST_NOSH_CONTAINER` names a running container of an image with `echo` and no `sh`.
#[test]
fn a_real_container_without_sh_names_guard() {
    let Ok(container) = std::env::var("AGENTIC_HOST_TEST_NOSH_CONTAINER") else {
        eprintln!("skipped: AGENTIC_HOST_TEST_NOSH_CONTAINER names no container");
        return;
    };
    without_sh(&ContainerSettings {
        container: Some(container),
        engine: std::env::var("AGENTIC_HOST_TEST_ENGINE").ok(),
        probe_timeout: agentic_host::Interval::from_secs(60),
        kill_wait: agentic_host::Interval::from_secs(60),
        ..ContainerSettings::default()
    });
}

#[cfg(target_os = "linux")]
#[test]
fn the_stand_in_ends_what_it_started() {
    guard_suite(&guarded_target(stand_in_target("guard")));
}

#[cfg(target_os = "linux")]
#[test]
fn the_stand_in_says_when_the_state_directory_cannot_be_written() {
    unwritable_state(&stand_in_target("state"));
}

#[cfg(unix)]
#[test]
fn the_stand_in_without_the_guard_lacks_signals() {
    without_the_guard(&stand_in_target("plain"));
}

#[test]
fn a_real_container_ends_what_it_started() {
    if let Some(target) = real_target("ends") {
        guard_suite(&guarded_target(target));
    }
}

#[test]
fn a_real_container_says_when_the_state_directory_cannot_be_written() {
    if let Some(target) = real_target("unwritable") {
        unwritable_state(&target);
    }
}

#[test]
fn a_real_container_without_the_guard_lacks_signals() {
    if let Some(target) = real_target("without") {
        without_the_guard(&target);
    }
}

/// `podman run --read-only --read-only-tmpfs=false -v /state IMAGE sleep 100000` makes such a container (`docker run`
/// takes the same words without `--read-only-tmpfs`).
#[test]
fn a_real_read_only_container_names_state_dir_and_works_with_a_writable_one() {
    let Ok(container) = std::env::var("AGENTIC_HOST_TEST_READONLY_CONTAINER") else {
        assert!(
            std::env::var("AGENTIC_HOST_TEST_REQUIRE_CONTAINER").is_err(),
            "AGENTIC_HOST_TEST_REQUIRE_CONTAINER is set and AGENTIC_HOST_TEST_READONLY_CONTAINER names no container"
        );
        eprintln!("skipped: AGENTIC_HOST_TEST_READONLY_CONTAINER names no container");
        return;
    };
    let Some(mut target) = real_target("readonly") else {
        return;
    };
    target.settings.container = Some(container);

    // The default state directory is `/tmp`, which this container cannot write.
    unwritable_state_at(&target.settings);

    target.settings.state_dir = Some("/state".to_owned());
    let exec = built::<dyn ExecSource>(&target.settings);
    let scan = built::<dyn ExecSource>(&unguarded(&target));
    let (out, err, exit) = run(&*exec, script("echo ran"));
    assert_eq!(String::from_utf8_lossy(&err), "");
    assert_eq!(String::from_utf8_lossy(&out).trim(), "ran");
    assert_eq!(exit.code, Some(0));
    // The guard does its work from there.
    let process = exec
        .start(script("sleep 4801 & sleep 4802 & wait"))
        .expect("it starts");
    let both = || running_on(&*scan, "sleep 4801") + running_on(&*scan, "sleep 4802");
    until("both sleepers run", || both() == 2);
    process.kill().expect("a kill");
    until("both sleepers are gone", || both() == 0);
    until("no file of the guard is left", || {
        let (out, _, _) = run(&*scan, script("ls /state"));
        out.is_empty()
    });
}

/// The host of the next test, run as a process of its own: it starts a program and waits to be killed.
#[test]
fn the_host_that_is_killed() {
    let Ok(role) = std::env::var("AGENTIC_HOST_TEST_HOST_ROLE") else {
        return;
    };
    let mut target = real_target("host").expect("a real container");
    target.scratch = std::env::var("AGENTIC_HOST_TEST_HOST_SCRATCH")
        .expect("the scratch of the test that started this host");
    let target = guarded_target(target);
    let exec = built::<dyn ExecSource>(&target.settings);
    let mut request = match role.as_str() {
        // A program that closes its own standard input and runs on without a word.
        "quiet" => script("exec 0<&-; sleep 4722"),
        _ => script("sleep 4721 & sleep 4722 & wait"),
    };
    request.stdin = role == "quiet";
    let _process = exec.start(request).expect("it starts");
    println!("started");
    std::thread::sleep(Duration::from_secs(600));
}

#[cfg(unix)]
#[test]
fn a_host_that_dies_leaves_nothing_running_in_the_container() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    let Some(target) = real_target("dies") else {
        return;
    };
    let target = guarded_target(target);
    prepare_state(&target);
    let scan = built::<dyn ExecSource>(&unguarded(&target));
    for (role, program) in [("tree", "sleep 4721"), ("quiet", "sleep 4722")] {
        let mut host = Command::new(std::env::current_exe().expect("this test program"))
            .args([
                "--exact",
                "the_host_that_is_killed",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("AGENTIC_HOST_TEST_HOST_ROLE", role)
            .env("AGENTIC_HOST_TEST_HOST_SCRATCH", &target.scratch)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the host starts");
        let lines = BufReader::new(host.stdout.take().expect("a pipe")).lines();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                // The test harness begins the line with the test's own name.
                if line.trim().ends_with("started") {
                    let _ = sender.send(());
                }
            }
        });
        receiver
            .recv_timeout(PATIENCE)
            .expect("the host started its program");
        until("the program runs", || running_on(&*scan, program) == 1);
        host.kill().expect("SIGKILL");
        host.wait().expect("the host is gone");
        // The host never ended it. The keeper inside ends it; each look is an `exec` of its own.
        let limit = Instant::now() + PATIENCE;
        while running_on(&*scan, program) != 0 && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(200));
        }
        assert_eq!(
            running_on(&*scan, program),
            0,
            "{program} still runs {PATIENCE:?} after its host was killed"
        );
        if role == "tree" {
            assert_eq!(running_on(&*scan, "sleep 4722"), 0);
        }
    }
    until("the state files are gone", || files_left(&target) == "0");
    cleanup(&target);
}
