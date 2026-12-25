// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a guardian promises, each against a host that is a process of its own: this test program started again in a
//! role, so that it can be killed.
//!
//! Every host and every program a test starts carries that test's number in its command line, and a guardian, a fork
//! of the host, carries the host's: `ps` then says what is left of a test.

#![cfg(unix)]
#![allow(unsafe_code)]

use core::sync::atomic::{AtomicU32, Ordering};
use core::time::Duration;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use agentic_host_process::{OnHostDeath, Signal, on_host_death, signal_group};

const ROLE: &str = "AGENTIC_HOST_TEST_GUARD_ROLE";
const NUMBER: &str = "AGENTIC_HOST_TEST_GUARD_NUMBER";
/// How many hosts each of the two killing tests kills.
const KILLS: &str = "AGENTIC_HOST_TEST_GUARD_KILLS";
/// Longer than any wait between two looks of a guardian, on a machine that is busy.
const SOON: Duration = Duration::from_secs(20);

/// A number no other test and no other run on this machine uses, which is also a time `sleep` takes: over 30 years.
fn number() -> u32 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    1_000_000_000 + (std::process::id() % 10_000_000) * 100 + NEXT.fetch_add(1, Ordering::Relaxed)
}

struct Row {
    pid: i32,
    ppid: i32,
    group: i32,
    zombie: bool,
    command: String,
}

/// Every process of the machine.
fn table() -> Vec<Row> {
    let output = Command::new("ps")
        .args(["-A", "-ww", "-o", "pid=,ppid=,pgid=,state=,args="])
        .output()
        .expect("ps runs");
    let rows: Vec<Row> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some(Row {
                pid: fields.next()?.parse().ok()?,
                ppid: fields.next()?.parse().ok()?,
                group: fields.next()?.parse().ok()?,
                zombie: fields.next()?.starts_with('Z'),
                command: fields.collect::<Vec<_>>().join(" "),
            })
        })
        .collect();
    let me = i32::try_from(std::process::id()).expect("a process ID");
    assert!(
        rows.iter().any(|row| row.pid == me),
        "ps does not list this process: {output:?}"
    );
    rows
}

/// `rows` without the programs: a host, its guardians, and forks of it that have not become a program yet.
fn guardians(rows: &[Row]) -> usize {
    rows.iter()
        .filter(|row| row.command.contains("--skip"))
        .count()
}

/// This test program in `role`, with `number` in its command line.
fn this_program(role: &str, number: u32) -> Command {
    let mut command = Command::new(std::env::current_exe().expect("this program's path"));
    command
        .args(["role", "--exact", "--nocapture", "--skip"])
        .arg(number.to_string())
        .env(ROLE, role)
        .env(NUMBER, number.to_string());
    command
}

/// A host and what it started, all of which end with the test, also one that failed.
struct Host {
    process: Child,
    number: u32,
}

impl Host {
    /// Starts a host in `role` and waits until it says it is ready.
    fn start(role: &str, number: u32) -> Self {
        let process = this_program(role, number)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the host starts");
        let mut host = Self { process, number };
        let mut lines = BufReader::new(host.process.stdout.take().expect("its output"));
        let mut line = String::new();
        while !line.contains("READY") {
            line.clear();
            let read = lines.read_line(&mut line).expect("the host's output");
            assert!(read > 0, "the host ended before it was ready");
        }
        host
    }

    fn kill(&mut self) {
        self.process.kill().expect("the host is killed");
        self.process.wait().expect("the host is collected");
    }

    /// The processes that run with this host's number in their command line, but for the host itself.
    fn left(&self) -> Vec<Row> {
        let number = self.number.to_string();
        let host = i32::try_from(self.process.id()).expect("a process ID");
        table()
            .into_iter()
            .filter(|row| !row.zombie && row.pid != host && row.command.contains(&number))
            .collect()
    }

    /// Waits until `done` accepts what is left.
    fn wait_for(&self, what: &str, done: impl Fn(&[Row]) -> bool) {
        let until = Instant::now() + SOON;
        loop {
            let rows = self.left();
            if done(&rows) {
                return;
            }
            assert!(
                Instant::now() < until,
                "{what}: {} processes are left, {} of them guardians: {:?}",
                rows.len(),
                guardians(&rows),
                rows.iter()
                    .take(4)
                    .map(|row| (row.pid, row.group, &row.command))
                    .collect::<Vec<_>>()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        if std::thread::panicking() {
            for row in self.left() {
                // SAFETY: `kill` takes two integers; the process carries this test's number.
                unsafe { libc::kill(row.pid, libc::SIGKILL) };
            }
        }
    }
}

/// `script` for `sh`, guarded, with the number as `$1`.
fn guarded(script: &str, number: &str) -> Command {
    let mut command = Command::new("sh");
    command.args(["-c", script, "sh", number]);
    on_host_death(&mut command, OnHostDeath::Kill).expect("a guardian");
    command
}

fn ready() {
    println!("READY");
    std::io::stdout().flush().expect("standard output");
}

/// Waits to be killed; ends by itself if the test that started this host is gone.
fn stay() {
    let _ = std::io::stdin().read(&mut [0]);
}

fn entries(directory: &str) -> usize {
    std::fs::read_dir(directory).map_or(0, Iterator::count)
}

/// Not a test of its own: what a process started by [`this_program`] does.
// A host that is killed collects nothing.
#[allow(clippy::zombie_processes)]
#[test]
fn role() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    let number = std::env::var(NUMBER).expect("a number");
    match role.as_str() {
        "starts-many" => {
            let start = || {
                let mut command = Command::new("true");
                on_host_death(&mut command, OnHostDeath::Kill).expect("a guardian");
                command
                    .spawn()
                    .expect("true starts")
                    .wait()
                    .expect("it ends");
            };
            // The pipe to the guardians is opened by the first start.
            start();
            let before = (entries("/proc/self/task"), entries("/dev/fd"));
            for _ in 0..1000 {
                start();
            }
            for _ in 0..20 {
                let mut command = Command::new("/nonexistent/program");
                on_host_death(&mut command, OnHostDeath::Kill).expect("a guardian");
                assert!(command.spawn().is_err());
            }
            let after = (entries("/proc/self/task"), entries("/dev/fd"));
            assert_eq!(before, after, "threads and descriptors of the host");
            let me = i32::try_from(std::process::id()).expect("a process ID");
            let zombies = table()
                .iter()
                .filter(|row| row.ppid == me && row.zombie)
                .count();
            assert_eq!(zombies, 0, "ended processes the host has not collected");
            ready();
            stay();
        }
        "leader-ends" => {
            let mut program = guarded("sleep $1 & exit 0", &number)
                .spawn()
                .expect("sh starts");
            program.wait().expect("sh ends");
            ready();
            stay();
        }
        "leader-ends-then-the-rest" => {
            let mut program = guarded("sleep 3 & exit 0", &number)
                .spawn()
                .expect("sh starts");
            program.wait().expect("sh ends");
            ready();
            stay();
        }
        "one-leaves" => {
            let leaver = std::env::current_exe().expect("this program's path");
            let mut program = guarded("\"$LEAVER\" role --exact --nocapture & exit 0", &number);
            // The test stops reading this host's output once it is ready.
            program
                .env("LEAVER", leaver)
                .env(ROLE, "leaver")
                .stdout(Stdio::null());
            program.spawn().expect("sh starts").wait().expect("sh ends");
            ready();
            stay();
        }
        "leaver" => {
            // SAFETY: `setsid` takes no arguments; this process leads no group, so it cannot fail.
            assert!(unsafe { libc::setsid() } > 0);
            panic!("{}", Command::new("sleep").arg(&number).exec());
        }
        "outlives-signals" => {
            let mut program = guarded(
                "trap '' TERM INT HUP QUIT USR1 USR2; echo up; sleep $1",
                &number,
            )
            .stdout(Stdio::piped())
            .spawn()
            .expect("sh starts");
            let mut up = [0; 2];
            let output = program.stdout.as_mut().expect("its output");
            output.read_exact(&mut up).expect("sh says it is up");
            for signal in Signal::ALL {
                if signal != Signal::Kill {
                    assert!(signal_group(program.id(), signal), "{signal:?}");
                }
            }
            ready();
            stay();
        }
        "starts-until-killed" => {
            ready();
            for _ in 0..4 {
                guarded("sleep $1 & sleep $1", &number)
                    .spawn()
                    .expect("sh starts");
            }
            stay();
        }
        "waits-for-all" => {
            // SAFETY: a null pointer asks for no status.
            let waited = unsafe { libc::waitpid(-1, core::ptr::null_mut(), 0) };
            assert_eq!(waited, -1, "a child this program did not start");
        }
        role => panic!("{role} is no role"),
    }
}

#[test]
fn programs_that_ended_leave_no_guardian_thread_zombie_or_descriptor() {
    let mut host = Host::start("starts-many", number());
    host.wait_for("every program ended", |rows| rows.is_empty());
    host.kill();
}

#[test]
fn a_program_the_leader_leaves_behind_is_guarded_until_the_host_ends() {
    let mut host = Host::start("leader-ends", number());
    // Several looks of the guardian, up to the longest wait between two.
    std::thread::sleep(Duration::from_millis(2500));
    let rows = host.left();
    assert_eq!(rows.len(), 2, "the program and its guardian");
    assert_eq!(guardians(&rows), 1);
    assert_eq!(rows[0].group, rows[1].group, "the guardian is in the group");
    host.kill();
    host.wait_for("the host was killed", <[Row]>::is_empty);
}

#[test]
fn a_guardian_ends_after_the_last_program_of_the_group() {
    let mut host = Host::start("leader-ends-then-the-rest", number());
    assert_eq!(guardians(&host.left()), 1, "a program is left in the group");
    host.wait_for("the group ended", <[Row]>::is_empty);
    host.kill();
}

#[test]
fn a_program_that_left_the_group_keeps_no_guardian() {
    let mut host = Host::start("one-leaves", number());
    host.wait_for("the group ended", |rows| {
        rows.len() == 1 && guardians(rows) == 0
    });
    host.kill();
    let rows = host.left();
    assert_eq!(rows.len(), 1, "what left the group is out of reach");
    // SAFETY: `kill` takes two integers; the process is the `sleep` this test started.
    unsafe { libc::kill(rows[0].pid, libc::SIGKILL) };
}

#[test]
fn a_signal_the_program_outlives_leaves_it_its_guardian() {
    let mut host = Host::start("outlives-signals", number());
    host.wait_for("the program sleeps", |rows| {
        rows.iter().any(|row| row.command.starts_with("sleep"))
    });
    host.kill();
    host.wait_for("the host was killed", <[Row]>::is_empty);
}

/// Kills hosts in `role`, each a little later after it was ready than the one before, `span` in all.
fn kill_hosts(role: &str, span: Duration) {
    let kills: u32 = std::env::var(KILLS).map_or(200, |count| count.parse().expect("a number"));
    let number = number();
    for round in 0..kills {
        let mut host = Host::start(role, number);
        let until = Instant::now() + span * round / kills;
        while Instant::now() < until {
            core::hint::spin_loop();
        }
        host.kill();
        if round % 20 == 19 || round + 1 == kills {
            host.wait_for("every host was killed", <[Row]>::is_empty);
        }
    }
}

#[test]
fn a_host_killed_at_any_step_of_a_start_leaves_nothing() {
    kill_hosts("starts-until-killed", Duration::from_millis(12));
}

#[test]
fn a_host_killed_while_a_guardian_looks_at_its_group_leaves_nothing() {
    kill_hosts("leader-ends", Duration::from_millis(40));
}

#[test]
fn a_program_that_waits_for_all_its_children_never_waits_for_its_guardian() {
    let mut command = this_program("waits-for-all", number());
    on_host_death(&mut command, OnHostDeath::Kill).expect("a guardian");
    let output = command.output().expect("the program starts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_guardian_holds_no_descriptor_of_the_host() {
    let (mut ours, theirs) = std::os::unix::net::UnixStream::pair().expect("a pair of sockets");
    ours.set_read_timeout(Some(SOON)).expect("a time limit");
    let mut command = Command::new("sleep");
    command.arg(number().to_string());
    on_host_death(&mut command, OnHostDeath::Kill).expect("a guardian");
    let mut child = command.spawn().expect("sleep starts");
    drop(theirs);
    let read = ours.read(&mut [0]);
    agentic_host_process::kill_tree(child.id(), 3).expect("a tree");
    child.wait().expect("it is collected");
    assert_eq!(read.expect("the other end is closed"), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn a_program_starts_with_no_signal_blocked() {
    let mut command = Command::new("grep");
    command.args(["SigBlk", "/proc/self/status"]);
    on_host_death(&mut command, OnHostDeath::Kill).expect("a guardian");
    let output = command.output().expect("grep starts");
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert_eq!(
        said.split_whitespace().nth(1),
        Some("0000000000000000"),
        "{said}"
    );
}
