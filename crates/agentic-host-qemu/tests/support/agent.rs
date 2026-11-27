// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A stand-in for the QEMU guest agent: its line protocol on a loopback port, programs run on this machine.
//! Like the real agent it returns a program's output only once the program has exited, and takes its input at start.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use data_encoding::BASE64;
use serde_json::{Value, json};

struct Finished {
    code: Option<i32>,
    signal: Option<i32>,
    out: Vec<u8>,
    err: Vec<u8>,
}

type Table = Arc<Mutex<HashMap<i64, Arc<Mutex<Option<Finished>>>>>>;

/// A running stand-in; it stops listening when dropped.
pub struct Agent {
    address: std::net::SocketAddr,
    stop: Arc<AtomicBool>,
}

impl Agent {
    /// `host:port`, as the provider's `address` setting spells it.
    pub fn address(&self) -> String {
        self.address.to_string()
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

pub fn serve() -> Agent {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    listener
        .set_nonblocking(true)
        .expect("a non-blocking listener");
    let address = listener.local_addr().expect("its address");
    let stop = Arc::new(AtomicBool::new(false));
    let table: Table = Arc::default();
    let flag = Arc::clone(&stop);
    thread::spawn(move || {
        while !flag.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false).expect("a blocking stream");
                    let table = Arc::clone(&table);
                    thread::spawn(move || connection(stream, &table));
                }
                Err(_) => thread::sleep(Duration::from_millis(10)),
            }
        }
    });
    Agent { address, stop }
}

fn connection(stream: TcpStream, table: &Table) {
    let mut writer = stream.try_clone().expect("a second handle");
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).unwrap_or(0) == 0 {
            return;
        }
        let start = line
            .iter()
            .position(|&byte| byte != 0xFF)
            .unwrap_or(line.len());
        let text = String::from_utf8_lossy(&line[start..]).trim().to_owned();
        if text.is_empty() {
            continue;
        }
        let Ok(request) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        let arguments = &request["arguments"];
        let reply = match request["execute"].as_str().unwrap_or_default() {
            "guest-sync-delimited" => {
                let mut bytes = vec![0xFF];
                bytes
                    .extend_from_slice(json!({ "return": arguments["id"] }).to_string().as_bytes());
                bytes.push(b'\n');
                if writer.write_all(&bytes).is_err() {
                    return;
                }
                continue;
            }
            "guest-ping" => json!({ "return": {} }),
            "guest-get-osinfo" => json!({ "return": { "id": "stand-in", "machine": "x86_64" } }),
            "guest-exec" => exec(arguments, table),
            "guest-exec-status" => status(arguments, table),
            other => {
                json!({ "error": { "class": "CommandNotFound", "desc": format!("the command {other} has not been found") } })
            }
        };
        if writeln!(writer, "{reply}").is_err() {
            return;
        }
    }
}

fn exec(arguments: &Value, table: &Table) -> Value {
    let path = arguments["path"].as_str().unwrap_or_default();
    let args: Vec<&str> = arguments["arg"]
        .as_array()
        .map(|words| words.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let input = arguments["input-data"]
        .as_str()
        .and_then(|text| BASE64.decode(text.as_bytes()).ok());
    let mut command = Command::new(path);
    command
        .args(&args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let why = if error.kind() == std::io::ErrorKind::NotFound {
                "No such file or directory".to_owned()
            } else {
                error.to_string()
            };
            return json!({ "error": { "class": "GenericError", "desc": format!("Failed to execute child process \u{201c}{path}\u{201d} ({why})") } });
        }
    };
    let pid = i64::from(child.id());
    let slot: Arc<Mutex<Option<Finished>>> = Arc::default();
    table
        .lock()
        .expect("the table")
        .insert(pid, Arc::clone(&slot));
    thread::spawn(move || {
        if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
            let _ = stdin.write_all(&input);
        }
        let mut stdout = child.stdout.take().expect("piped");
        let mut stderr = child.stderr.take().expect("piped");
        let err = thread::spawn(move || {
            let mut data = Vec::new();
            let _ = stderr.read_to_end(&mut data);
            data
        });
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        let err = err.join().unwrap_or_default();
        let status = child.wait().expect("the program is collected");
        *slot.lock().expect("the slot") = Some(Finished {
            code: status.code(),
            signal: status.signal(),
            out,
            err,
        });
    });
    json!({ "return": { "pid": pid } })
}

fn status(arguments: &Value, table: &Table) -> Value {
    let pid = arguments["pid"].as_i64().unwrap_or_default();
    let Some(slot) = table.lock().expect("the table").get(&pid).cloned() else {
        return json!({ "error": { "class": "GenericError", "desc": format!("PID {pid} does not exist") } });
    };
    let done = slot.lock().expect("the slot");
    let Some(done) = done.as_ref() else {
        return json!({ "return": { "exited": false } });
    };
    let mut reply = json!({
        "exited": true,
        "out-data": BASE64.encode(&done.out),
        "err-data": BASE64.encode(&done.err),
        "out-truncated": false,
        "err-truncated": false,
    });
    if let Some(code) = done.code {
        reply["exitcode"] = json!(code);
    }
    if let Some(signal) = done.signal {
        reply["signal"] = json!(signal);
    }
    json!({ "return": reply })
}
