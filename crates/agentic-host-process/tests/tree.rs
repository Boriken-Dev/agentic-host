// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A tree is ended with its program, on the platform the test runs on.

#[cfg(windows)]
use core::time::Duration;
use std::process::Command;
#[cfg(windows)]
use std::time::Instant;

use agentic_host_process::{OnHostDeath, ProcessTree};

#[cfg(unix)]
#[test]
fn killing_the_tree_ends_the_program_and_what_it_started() {
    use std::os::unix::process::ExitStatusExt;

    let mut command = Command::new("sh");
    command.args(["-c", "sleep 60 & sleep 60"]);
    agentic_host_process::on_host_death(&mut command, OnHostDeath::Kill).expect("a group");
    let mut child = command.spawn().expect("sh starts");
    let tree = ProcessTree::of(Some(child.id()), 3).expect("a tree");
    tree.kill(true).expect("the tree is killed");
    let status = child.wait().expect("the program is collected");
    assert_eq!(status.signal(), Some(9), "the program ended by SIGKILL");
    assert!(!tree.running());
}

#[cfg(unix)]
#[test]
fn a_program_id_that_cannot_lead_a_group_is_refused() {
    for pid in [None, Some(0), Some(1), Some(u32::MAX)] {
        assert!(ProcessTree::of(pid, 3).is_err(), "{pid:?}");
    }
    assert!(!agentic_host_process::signal_group(
        0,
        agentic_host_process::Signal::Kill
    ));
    assert!(!agentic_host_process::signal_group(
        1,
        agentic_host_process::Signal::Kill
    ));
}

#[cfg(unix)]
#[test]
fn a_signal_reaches_the_group_and_is_handled_by_the_program() {
    use agentic_host_process::{Signal, signal_group};

    let mut command = Command::new("sh");
    command.args(["-c", "sleep 60 & wait"]);
    agentic_host_process::on_host_death(&mut command, OnHostDeath::Leave).expect("a group");
    let mut child = command.spawn().expect("sh starts");
    assert!(signal_group(child.id(), Signal::Terminate));
    let status = child.wait().expect("the program is collected");
    assert!(!status.success());
    // What is left in the group goes with it.
    let _ = agentic_host_process::kill_tree(child.id(), 3);
}

#[cfg(windows)]
#[test]
fn killing_the_job_ends_the_program_and_what_it_started() {
    let tree = ProcessTree::new().expect("a job");
    let mut child = Command::new("cmd")
        .args(["/C", "ping -n 60 127.0.0.1 >nul"])
        .spawn()
        .expect("cmd starts");
    tree.assign(&child).expect("the program joins the job");
    // The job holds cmd and the ping it started, or only cmd when ping had not started yet.
    assert!(tree.running());
    tree.kill(true).expect("the job is terminated");
    child.wait().expect("the program is collected");
    let until = Instant::now() + Duration::from_secs(10);
    while tree.running() {
        assert!(Instant::now() < until, "a process of the job still runs");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(windows)]
#[test]
fn closing_a_job_ends_its_processes_unless_it_was_made_to_leave_them() {
    for (policy, ends) in [(OnHostDeath::Kill, true), (OnHostDeath::Leave, false)] {
        let tree = ProcessTree::with_host_death(policy).expect("a job");
        let mut child = Command::new("cmd")
            .args(["/C", "ping -n 8 127.0.0.1 >nul"])
            .spawn()
            .expect("cmd starts");
        tree.assign(&child).expect("the program joins the job");
        drop(tree);
        let until = Instant::now() + Duration::from_secs(5);
        let mut ended = false;
        while Instant::now() < until {
            if child.try_wait().expect("a status").is_some() {
                ended = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(ended, ends, "{policy:?}");
        let _ = child.kill();
        let _ = child.wait();
    }
}
