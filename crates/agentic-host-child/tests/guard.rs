// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A guarded program on a machine that is this one: the guard's scripts run by `sh` directly, so what a client's
//! machine would do is done here and seen in the process table. The programs of each test sleep for a number of
//! seconds nobody else uses, which is how a test finds its own.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agentic_host::exec::{STDERR, STDOUT};
use agentic_host::guatiao::library::ProviderError;
use agentic_host::model::{ExecStart, SourceInfo};
use agentic_host::{ExecSource, Process};
use agentic_host_child::posix::Invocation;
use agentic_host_child::{CliExec, Client, Guard, Pump, capture};

/// A client whose machine is this one.
struct Here {
    state_dir: String,
    guard: bool,
}

impl Client for Here {
    fn provider(&self) -> &'static str {
        "here"
    }

    fn pump(&self) -> Pump {
        Pump::default()
    }

    fn exec_info(&self) -> SourceInfo {
        SourceInfo::new("here", &["start"], &[])
    }

    fn probe(&self) -> Result<(), String> {
        Ok(())
    }

    fn probe_ttl(&self) -> Duration {
        Duration::ZERO
    }

    fn exec_command(&self, request: &ExecStart) -> Result<Command, ProviderError> {
        self.exec_command_behind(request, &[])
    }

    fn guard(&self) -> Option<Guard> {
        self.guard
            .then(|| Guard::new(&self.state_dir, Duration::from_secs(5)))
    }

    fn exec_command_behind(
        &self,
        request: &ExecStart,
        behind: &[String],
    ) -> Result<Command, ProviderError> {
        let mut words = behind.to_vec();
        words.extend(Invocation::of(request)?.words(true)?);
        let mut command = Command::new(&words[0]);
        command.args(&words[1..]);
        Ok(command)
    }

    fn inside_command(&self, words: &[String], _stdin: bool) -> Result<Command, ProviderError> {
        let mut command = Command::new(&words[0]);
        command.args(&words[1..]);
        Ok(command)
    }
}

fn source(dir: &Path, guard: bool) -> CliExec<Here> {
    let here = Arc::new(Here {
        state_dir: dir.to_string_lossy().into_owned(),
        guard,
    });
    CliExec::guarded(here)
}

fn script(text: &str) -> ExecStart {
    ExecStart::script("sh", text)
}

/// How many processes have exactly `needle` (a `sleep N`) for a command line: its own, not the shells whose script names it.
fn running(needle: &str) -> usize {
    std::fs::read_dir("/proc")
        .expect("/proc")
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_digit())
        })
        .filter_map(|entry| std::fs::read(entry.path().join("cmdline")).ok())
        .filter(|line| String::from_utf8_lossy(line).replace('\0', " ").trim() == needle)
        .count()
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let limit = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < limit, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn read_all(process: &dyn Process, stream: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        match usize::try_from(process.read(stream, &mut buffer, 50).expect("a read")) {
            Ok(count) => out.extend_from_slice(&buffer[..count]),
            Err(_) => return out,
        }
    }
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ah-child-guard-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

fn left_in(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .expect("the state directory")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_kill_ends_the_program_and_what_it_started_and_leaves_nothing_behind() {
    let dir = scratch("kill");
    let exec = source(&dir, true);
    let process = exec
        .start(script("sleep 4811 & sleep 4812 & wait"))
        .expect("it starts");
    until("both sleepers run", || {
        running("sleep 4811") + running("sleep 4812") >= 2
    });
    let started = Instant::now();
    let exit = process.kill().expect("a kill");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(exit.signal, Some(9), "{exit:?}");
    until("the sleepers are gone", || {
        running("sleep 4811") + running("sleep 4812") == 0
    });
    assert_eq!(process.kill().expect("a second kill"), exit);
    assert_eq!(left_in(&dir), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_signal_reaches_the_program_by_its_id_and_a_program_that_ignores_one_is_ended_by_kill() {
    let dir = scratch("signal");
    let exec = source(&dir, true);

    let process = exec
        .start(script("trap 'echo got; exit 5' TERM; sleep 4813 & wait"))
        .expect("it starts");
    until("the program runs", || running("sleep 4813") == 1);
    let pid = process.pid().expect("an id").expect("there is one");
    assert!(Path::new(&format!("/proc/{pid}")).exists());
    let unknown = process.signal("no-such-signal").expect("an answer");
    assert!(!unknown.delivered);
    let sent = process.signal("terminate").expect("delivered");
    assert!(sent.delivered && !sent.ended, "{sent:?}");
    let exit = process
        .wait(10_000)
        .expect("a wait")
        .expect("it ended with the signal");
    assert_eq!(exit.code, Some(5), "{exit:?}");
    assert!(String::from_utf8_lossy(&read_all(&*process, STDOUT)).contains("got"));
    assert!(!process.signal("kill").expect("an answer").delivered);

    let process = exec
        .start(script("trap '' TERM; sleep 4814 & sleep 4815; echo late"))
        .expect("it starts");
    until("both run", || {
        running("sleep 4814") + running("sleep 4815") == 2
    });
    assert!(process.signal("terminate").expect("sent").delivered);
    assert!(
        process.wait(1_000).expect("a wait").is_none(),
        "it ignores SIGTERM"
    );
    let sent = process.signal("kill").expect("sent");
    assert!(sent.delivered && sent.ended, "{sent:?}");
    let exit = process.wait(10_000).expect("a wait").expect("it ended");
    assert_eq!(exit.signal, Some(9), "{exit:?}");
    until("the sleepers are gone", || {
        running("sleep 4814") + running("sleep 4815") == 0
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn what_the_program_does_with_its_streams_and_its_end_is_what_it_did() {
    let dir = scratch("streams");
    let exec = source(&dir, true);

    for (text, code) in [("exit 0", 0), ("exit 3", 3)] {
        let process = exec.start(script(text)).expect("it starts");
        let exit = process.wait(10_000).expect("a wait").expect("it ended");
        assert_eq!(exit.code, Some(code), "{text}");
    }
    let process = exec.start(script("kill -KILL $$")).expect("it starts");
    let exit = process.wait(10_000).expect("a wait").expect("it ended");
    assert_eq!(exit.signal, Some(9), "{exit:?}");

    // Standard output and standard error apart, 10 MiB of the first through the pipe and back.
    let process = exec
        .start(script(
            "echo to-err >&2; yes 0123456789abcdef | head -c 10485760",
        ))
        .expect("it starts");
    let err = std::thread::scope(|scope| {
        let err = scope.spawn(|| read_all(&*process, STDERR));
        let out = read_all(&*process, STDOUT);
        let expected: Vec<u8> = "0123456789abcdef\n"
            .bytes()
            .cycle()
            .take(10_485_760)
            .collect();
        assert!(out == expected, "{} bytes of 10485760", out.len());
        err.join().expect("the reader")
    });
    assert_eq!(String::from_utf8_lossy(&err).trim(), "to-err");
    assert_eq!(
        process.wait(10_000).expect("a wait").expect("ended").code,
        Some(0)
    );

    // Its own standard input, closed by the caller, and a program that closes its own and then runs on.
    let mut request = ExecStart::argv(["cat"]);
    request.stdin = true;
    let process = exec.start(request).expect("cat starts");
    process.write(b"hello ").expect("input");
    process.write(b"world").expect("input");
    process.close_input().expect("closed");
    assert_eq!(read_all(&*process, STDOUT), b"hello world");
    assert_eq!(
        process.wait(10_000).expect("a wait").expect("ended").code,
        Some(0)
    );

    let mut request = script("exec 0<&-; sleep 3; echo still-here");
    request.stdin = true;
    let process = exec.start(request).expect("it starts");
    assert!(process.wait(1_500).expect("a wait").is_none(), "it runs on");
    assert_eq!(read_all(&*process, STDOUT), b"still-here\n");
    assert_eq!(
        process.wait(10_000).expect("a wait").expect("ended").code,
        Some(0)
    );

    // Without a pipe of input the program's is empty.
    let process = exec.start(script("cat; echo done")).expect("it starts");
    assert_eq!(read_all(&*process, STDOUT), b"done\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_time_limit_ends_the_program_inside() {
    let dir = scratch("limit");
    let exec = source(&dir, true);
    let process = exec
        .start(script("sleep 4816 & sleep 4817; echo never"))
        .expect("it starts");
    until("both run", || {
        running("sleep 4816") + running("sleep 4817") == 2
    });
    let captured = capture(&*process, Some(Duration::from_secs(1)), 1024).expect("a capture");
    assert!(captured.exit.is_none(), "{captured:?}");
    until("the sleepers are gone", || {
        running("sleep 4816") + running("sleep 4817") == 0
    });
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn dropping_a_running_program_ends_it_inside() {
    let dir = scratch("drop");
    let exec = source(&dir, true);
    let process = exec.start(script("sleep 4818")).expect("it starts");
    until("it runs", || running("sleep 4818") == 1);
    drop(process);
    until("it is gone", || running("sleep 4818") == 0);
    assert_eq!(left_in(&dir), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_keeper_whose_pipe_closes_unreleased_ends_the_group_and_a_released_one_does_not() {
    let dir = scratch("keeper");
    let guard = Guard::new(&dir.to_string_lossy(), Duration::from_secs(5));

    // The wrapper runs a program the way a client's machine would; the keeper is the host's other pipe.
    let words = guard.wrapper_words("t1");
    let mut wrapper = Command::new(&words[0]);
    wrapper
        .args(&words[1..])
        .args(["sh", "-c", "sleep 4819 & sleep 4820; true"])
        .stdin(Stdio::null());
    let mut wrapper = wrapper.spawn().expect("the wrapper starts");
    until("both run", || {
        running("sleep 4819") + running("sleep 4820") == 2
    });

    let words = guard.keeper_words("t1", "KILL");
    let mut keeper = Command::new(&words[0])
        .args(&words[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the keeper starts");
    drop(keeper.stdin.take());
    assert!(keeper.wait().expect("the keeper ends").success());
    until("the group is gone", || {
        running("sleep 4819") + running("sleep 4820") == 0
    });
    let status = wrapper.wait().expect("the wrapper ends");
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&status),
        Some(9),
        "{status:?}"
    );

    // Released with a line, the same keeper leaves the program alone.
    let words = guard.wrapper_words("t2");
    let mut wrapper = Command::new(&words[0])
        .args(&words[1..])
        .args(["sleep", "4821"])
        .stdin(Stdio::null())
        .spawn()
        .expect("the wrapper starts");
    until("it runs", || running("sleep 4821") == 1);
    let words = guard.keeper_words("t2", "KILL");
    let mut keeper = Command::new(&words[0])
        .args(&words[1..])
        .stdin(Stdio::piped())
        .spawn()
        .expect("the keeper starts");
    keeper
        .stdin
        .take()
        .expect("a pipe")
        .write_all(b"end\n")
        .expect("released");
    assert!(keeper.wait().expect("the keeper ends").success());
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(running("sleep 4821"), 1, "a released program runs on");
    // `end` says the program is over, so the id's file goes; this one is ended here.
    assert_eq!(left_in(&dir), Vec::<String>::new());
    wrapper.kill().expect("ended");
    wrapper.wait().expect("collected");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_state_directory_that_cannot_be_written_is_said_before_the_program_runs() {
    let dir = scratch("nowrite");
    let missing = dir.join("not-there");
    let exec = source(&missing, true);
    let process = exec.start(script("echo ran")).expect("it starts");
    let exit = process.wait(10_000).expect("a wait").expect("it ended");
    assert_eq!(exit.code, Some(126), "{exit:?}");
    let err = String::from_utf8_lossy(&read_all(&*process, STDERR)).into_owned();
    assert!(
        err.contains("cannot write") && err.contains("state_dir"),
        "{err}"
    );
    assert!(read_all(&*process, STDOUT).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_client_with_no_guard_runs_the_program_itself() {
    let dir = scratch("none");
    let exec = source(&dir, false);
    let process = exec.start(script("echo plain")).expect("it starts");
    assert_eq!(read_all(&*process, STDOUT), b"plain\n");
    assert!(process.pid().expect("an answer").is_none());
    assert!(process.signal("terminate").is_err());
    assert_eq!(left_in(&dir), Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&dir);
}
