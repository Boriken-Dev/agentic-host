// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Why a local program's terminal is over.

#![forbid(unsafe_code)]

use std::process::Command;
use std::time::{Duration, Instant};

use agentic_host::guatiao::library::Object;
use agentic_host::model::Ending;
use agentic_host::{Terminal, vocab};
use agentic_host_child::{Child, Pump};

/// A program of the system's shell as a terminal.
fn terminal(script: &str) -> Object<dyn Terminal> {
    let mut command = if cfg!(windows) {
        Command::new("cmd")
    } else {
        Command::new("sh")
    };
    command
        .arg(if cfg!(windows) { "/c" } else { "-c" })
        .arg(script);
    Child::spawn(command, true, false, Pump::default())
        .expect("the shell starts")
        .into_terminal()
}

#[test]
fn a_terminal_its_caller_ended_says_it_was_closed() {
    let terminal = terminal(if cfg!(windows) {
        "ping -n 30 127.0.0.1 > nul"
    } else {
        "exec sleep 30"
    });
    assert_eq!(terminal.ending().expect("asked"), None, "it goes on");
    terminal.kill().expect("killed");
    assert_eq!(
        terminal.ending().expect("asked"),
        Some(Ending::new(vocab::ending::CLOSED))
    );
}

#[test]
fn a_program_that_came_to_its_own_end_has_no_ending() {
    let terminal = terminal("exit 3");
    let end = Instant::now() + Duration::from_secs(30);
    let exit = loop {
        if let Some(exit) = terminal.exit().expect("asked") {
            break exit;
        }
        assert!(Instant::now() < end, "the program did not end");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(exit.code, Some(3));
    // Ending a program that is over closes nothing.
    terminal.kill().expect("collected");
    assert_eq!(terminal.ending().expect("asked"), None);
}
