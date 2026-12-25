// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A TCP forward through a Bohío node keeps the end of a reply: a target answers with 1 MiB and closes its side in order
//! right after the last byte, and every byte reaches the local client, compared by hash. The node is Bohío's own, served
//! in this process over loopback TCP and a sealed link; the forward is `bohio_client::forward::listen_tcp`, as a client
//! that reaches a target through a node runs it.
//!
//! Every wait has a deadline, and every socket is on loopback.

#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use bohio::config::NodeConfig;
use bohio::policy::{Grant, Permission};
use bohio_client::forward::{ForwardSettings, Target, listen_tcp};
use socket2::{Domain, Socket, Type};

#[path = "support/host.rs"]
mod support_host;

use support_host::Host;

/// The bytes of every reply.
const REPLY: usize = 1024 * 1024;

/// A wait long enough for any exchange on this machine, short enough to fail a hung test.
const WAIT: Duration = Duration::from_secs(60);

/// The reply of connection `which`: bytes a short copy or a swap would show.
fn reply(which: u64) -> Vec<u8> {
    let mut state = which.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut bytes = Vec::with_capacity(REPLY);
    while bytes.len() < REPLY {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        bytes.extend_from_slice(&state.to_le_bytes());
    }
    bytes.truncate(REPLY);
    bytes
}

/// FNV-1a, 64 bits.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A target that reads which reply is asked for, writes it and closes its side in order at once, for as many
/// connections as come.
fn target(listener: TcpListener, stop: &AtomicBool) {
    listener.set_nonblocking(true).expect("non-blocking");
    thread::scope(|scope| {
        while !stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut connection, _)) => {
                    scope.spawn(move || {
                        connection.set_nonblocking(false).expect("blocking");
                        connection
                            .set_read_timeout(Some(WAIT))
                            .expect("a read timeout");
                        let mut which = [0_u8; 8];
                        if connection.read_exact(&mut which).is_err() {
                            return;
                        }
                        let bytes = reply(u64::from_le_bytes(which));
                        if connection.write_all(&bytes).is_ok() {
                            let _ = connection.shutdown(Shutdown::Write);
                        }
                    });
                }
                Err(_) => thread::sleep(Duration::from_millis(2)),
            }
        }
    });
}

/// One client of the forward: asks for reply `which`, reads to the end of the stream (a slow reader with a small buffer, so
/// the forward's writes to this socket wait) and says what arrived.
fn fetch(forward: SocketAddr, which: u64) -> Result<(), String> {
    // A small receive buffer, so the forward's writes to this socket wait for the reader and the stream is over long before
    // its last bytes are written.
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None)
        .map_err(|error| format!("{which}: socket: {error}"))?;
    socket
        .set_recv_buffer_size(16 * 1024)
        .map_err(|error| format!("{which}: buffer: {error}"))?;
    socket
        .connect_timeout(&forward.into(), Duration::from_secs(10))
        .map_err(|error| format!("{which}: connect: {error}"))?;
    let mut connection = TcpStream::from(socket);
    connection
        .set_read_timeout(Some(WAIT))
        .map_err(|error| error.to_string())?;
    connection
        .write_all(&which.to_le_bytes())
        .map_err(|error| format!("{which}: request: {error}"))?;
    // The request is all there is to say: its end goes to the target, as a client that asks once and then only listens does.
    connection
        .shutdown(Shutdown::Write)
        .map_err(|error| format!("{which}: finish: {error}"))?;
    let mut got = Vec::with_capacity(REPLY);
    let mut chunk = [0_u8; 16 * 1024];
    let mut reads = 0_u32;
    loop {
        match connection.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => got.extend_from_slice(&chunk[..count]),
            Err(error) => {
                return Err(format!(
                    "{which}: read failed after {} of {REPLY} bytes: {error}",
                    got.len()
                ));
            }
        }
        reads += 1;
        if reads.is_multiple_of(4) {
            thread::sleep(Duration::from_millis(1));
        }
    }
    let want = reply(which);
    if got.len() != REPLY {
        return Err(format!("{which}: {} of {REPLY} bytes arrived", got.len()));
    }
    if hash(&got) != hash(&want) {
        return Err(format!("{which}: the bytes differ"));
    }
    Ok(())
}

/// Runs `body` with a forward from a local port to a target that answers as above, and stops all three.
fn with_forward(body: impl FnOnce(SocketAddr)) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let node = Host::start(NodeConfig::default());
    let rule = format!("127.0.0.1:{port}");
    let link =
        node.link(Grant::allowing([Permission::ForwardConnect]).with_connect([rule.as_str()]));
    let local = TcpListener::bind("127.0.0.1:0").expect("a port");
    let forward = local.local_addr().expect("an address");
    let stop = AtomicBool::new(false);
    let settings = ForwardSettings::default();
    let to = Target::Tcp {
        host: "127.0.0.1".to_owned(),
        port,
    };
    let (done, finished) = mpsc::channel::<()>();
    thread::scope(|scope| {
        scope.spawn(|| target(listener, &stop));
        scope.spawn(|| {
            let _ = listen_tcp(&link, &local, &to, &settings, &stop, &|error| {
                eprintln!("the forward could not connect: {error:?}");
            });
        });
        // The watchdog ends a hung run by naming it, where the harness would wait for its own limit.
        scope.spawn(move || {
            if finished.recv_timeout(Duration::from_secs(600))
                == Err(mpsc::RecvTimeoutError::Timeout)
            {
                eprintln!("the forward test is hung");
                std::process::exit(101);
            }
        });
        body(forward);
        stop.store(true, Ordering::SeqCst);
        drop(done);
    });
}

fn failures(results: impl IntoIterator<Item = Result<(), String>>) -> Vec<String> {
    results.into_iter().filter_map(Result::err).collect()
}

#[test]
fn a_reply_closed_in_order_right_after_its_last_byte_arrives_whole_two_hundred_times() {
    with_forward(|forward| {
        let started = Instant::now();
        let failed = failures((0..200).map(|which| fetch(forward, which)));
        println!(
            "200 replies of 1 MiB, one at a time, in {:?}",
            started.elapsed()
        );
        assert!(
            failed.is_empty(),
            "{} of 200 failed: {failed:?}",
            failed.len()
        );
    });
}

#[test]
fn eight_forwarded_replies_at_once_arrive_whole_two_hundred_times() {
    with_forward(|forward| {
        let started = Instant::now();
        let failed: Vec<String> = thread::scope(|scope| {
            let clients: Vec<_> = (0..8_u64)
                .map(|client| {
                    scope.spawn(move || {
                        failures((0..25).map(|round| fetch(forward, client * 100 + round)))
                    })
                })
                .collect();
            clients
                .into_iter()
                .flat_map(|client| client.join().expect("a client"))
                .collect()
        });
        println!(
            "200 replies of 1 MiB, 8 at once, in {:?}",
            started.elapsed()
        );
        assert!(
            failed.is_empty(),
            "{} of 200 failed: {failed:?}",
            failed.len()
        );
    });
}
