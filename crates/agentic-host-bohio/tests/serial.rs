// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Bohío's serial provider through the bridge passes the terminal suite on a pseudo-terminal pair whose far end echoes
//! what it is sent (`socat`, which stands in for a serial line on Unix). Without `socat` the test says so and passes.

#![cfg(unix)]

use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use agentic_host::TerminalSource;
use agentic_host::contract::{self, ContractSettings};
use agentic_host::model::{ProgramSpec, TerminalOpen};
use agentic_host_bohio::{Serial, SerialConfig};

/// The far end of the line: `socat` echoing everything back. Killed when dropped.
struct Line {
    child: Child,
    _dir: tempfile::TempDir,
    path: String,
}

impl Line {
    fn start() -> Result<Self, String> {
        let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
        let path = dir.path().join("tty").to_string_lossy().into_owned();
        let child = Command::new("socat")
            .args([&format!("PTY,raw,echo=0,link={path}"), "EXEC:cat"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("no socat to stand in for a serial line: {error}"))?;
        let until = Instant::now() + Duration::from_secs(10);
        while !std::path::Path::new(&path).exists() {
            if Instant::now() > until {
                return Err("socat made no pseudo-terminal".to_owned());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(Self {
            child,
            _dir: dir,
            path,
        })
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn a_serial_console_passes_the_terminal_suite_and_refuses_a_program() {
    let line = match Line::start() {
        Ok(line) => line,
        Err(why) => {
            eprintln!("SKIPPED: {why}");
            return;
        }
    };
    // Bohío's documented defaults, with the line's path.
    let config = SerialConfig {
        path: line.path.clone(),
        baud_rate: 115_200,
        data_bits: 8,
        parity: "none".to_owned(),
        stop_bits: 1,
        flow_control: "none".to_owned(),
        dtr: None,
        rts: None,
        reopen_after: bohio_api::Interval::from_secs(1),
        write_stall: bohio_api::Interval::from_secs(5),
        queue_bytes: 65_536,
    };
    let serial = Serial::try_from(config).expect("the settings work");
    let info = serial.describe().expect("described");
    for word in ["programs", "resize", "signals", "exit_status"] {
        assert!(info.lacks(word), "a console lacks `{word}`: {info:?}");
    }
    let settings = ContractSettings {
        terminal_input: b"agentic-host-bohio-serial\n",
        terminal_output: Some(b"agentic-host-bohio-serial"),
        ..ContractSettings::default()
    };
    contract::terminal(&serial, TerminalOpen::default(), &settings);

    let mut open = TerminalOpen::default();
    open.program = Some(ProgramSpec::default().shell("sh"));
    assert!(
        serial.open(open).map(|terminal| terminal.kill()).is_err(),
        "a console starts no program"
    );
}
