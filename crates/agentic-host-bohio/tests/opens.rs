// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a host sees when it starts programs faster than a link lets streams begin or end: a program is a stream, so a
//! link holds as many programs at once as its `max_streams`, and the node refuses an open past `max_pending_opens` (opens
//! nothing has accepted yet) and `max_opens_per_minute`. A refusal for want of room is asked for again for `open_retry`
//! and told as busy when it stays; a refusal for a grant is final and told as denied.
//!
//! The node is Bohío's own, served in this process over loopback TCP.

#![forbid(unsafe_code)]

#[path = "support/host.rs"]
mod support_host;

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use agentic_host::Environment;
use agentic_host::Interval;
use agentic_host::guatiao::Status;
use agentic_host::model::ExecStart;
use agentic_host_bohio::{Node, NodeSettings};
use bohio::config::{LinkConfig, NodeConfig};
use bohio::policy::{Grant, Permission};
use bohio_client::link::Settings;
use support_host::Host;

const SHELL: &str = if cfg!(windows) { "cmd" } else { "sh" };

const GRANT: [Permission; 5] = [
    Permission::Info,
    Permission::FsRead,
    Permission::FsWrite,
    Permission::Exec,
    Permission::Shell,
];

fn node(
    config: NodeConfig,
    link: &Settings,
    grant: impl IntoIterator<Item = Permission>,
    settings: NodeSettings,
) -> (Host, Node) {
    let host = Host::start(config);
    let link = host.link_with(Grant::allowing(grant), link);
    let node = Node::over(Arc::new(link), settings).expect("an environment");
    (host, node)
}

fn quick() -> ExecStart {
    ExecStart::script(SHELL, "exit 0")
}

fn pause(seconds: u32) -> ExecStart {
    ExecStart::script(
        SHELL,
        if cfg!(windows) {
            format!("ping -n {} 127.0.0.1 > nul", seconds + 1)
        } else {
            format!("sleep {seconds}")
        },
    )
}

#[test]
fn a_burst_the_node_refuses_as_over_a_limit_starts_every_program_in_the_end() {
    // The node takes 8 opens nothing has accepted yet; 14 clients at once (fewer than the programs it runs at once) are over
    // that, and the ones past it are told "over a limit".
    let (_host, node) = node(
        NodeConfig::default(),
        &Settings::default(),
        GRANT,
        NodeSettings::default(),
    );
    let node = Arc::new(node);
    let failed: Vec<String> = thread::scope(|scope| {
        let clients: Vec<_> = (0..14)
            .map(|_| {
                let node = Arc::clone(&node);
                scope.spawn(move || match node.start(quick()) {
                    Ok(process) => process.wait(30_000).err().map(|e| e.message().to_owned()),
                    Err(error) => Some(format!("{:?}: {}", error.status, error.message())),
                })
            })
            .collect();
        clients
            .into_iter()
            .filter_map(|client| client.join().expect("a client"))
            .collect()
    });
    assert!(
        failed.is_empty(),
        "{} of 14 failed: {failed:?}",
        failed.len()
    );
}

#[test]
fn a_program_past_the_streams_the_link_holds_starts_when_one_of_them_ends() {
    // Three streams at once: two the node's own calls keep and one program. The next program waits for room.
    let mut link = Settings::default();
    link.max_streams = 3;
    let (_host, node) = node(NodeConfig::default(), &link, GRANT, NodeSettings::default());
    let first = node.start(pause(1)).expect("the first program");
    let began = Instant::now();
    let second = node
        .start(quick())
        .expect("the second program waits until a stream ends and then starts");
    assert!(
        began.elapsed() > Duration::from_millis(300),
        "it had to wait for room: {:?}",
        began.elapsed()
    );
    first.wait(30_000).expect("it ends");
    second.wait(30_000).expect("it ends");
}

#[test]
fn room_that_does_not_come_is_told_as_busy_and_never_as_denied() {
    let mut link = Settings::default();
    link.max_streams = 3;
    let mut settings = NodeSettings::default();
    settings.open_retry = Interval::from_secs(1);
    let (_host, node) = node(NodeConfig::default(), &link, GRANT, settings);
    let _held = node.start(pause(20)).expect("a program");
    let began = Instant::now();
    let error = node.start(quick()).expect_err("no room");
    assert_eq!(
        error.status,
        Status::GUATIAO_ERR_BUSY,
        "{}",
        error.message()
    );
    assert!(error.message().contains("no room"), "{}", error.message());
    assert!(!error.message().contains("denied"), "{}", error.message());
    assert!(
        began.elapsed() >= Duration::from_millis(800),
        "it was asked for again: {:?}",
        began.elapsed()
    );
}

#[test]
fn opens_a_minute_the_node_allows_are_told_as_busy_and_never_as_denied() {
    let config = NodeConfig {
        link: LinkConfig {
            max_opens_per_minute: 6,
            ..LinkConfig::default()
        },
        ..NodeConfig::default()
    };
    let mut settings = NodeSettings::default();
    settings.open_retry = Interval::from_secs(1);
    let (_host, node) = node(config, &Settings::default(), GRANT, settings);
    let mut refused = Vec::new();
    for _ in 0..12 {
        match node.start(quick()) {
            Ok(process) => {
                process.wait(30_000).expect("it ends");
            }
            Err(error) => refused.push(error),
        }
    }
    assert!(!refused.is_empty(), "the node's limit was met");
    for error in &refused {
        assert_eq!(
            error.status,
            Status::GUATIAO_ERR_BUSY,
            "{}",
            error.message()
        );
        assert!(!error.message().contains("denied"), "{}", error.message());
    }
}

#[test]
fn a_refusal_for_a_grant_is_told_as_denied_at_once_and_never_asked_for_again() {
    let (_host, node) = node(
        NodeConfig::default(),
        &Settings::default(),
        [Permission::Info, Permission::FsRead],
        NodeSettings::default(),
    );
    let began = Instant::now();
    let error = node.start(quick()).expect_err("the grant lacks exec");
    assert!(error.message().contains("denied"), "{}", error.message());
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "it was not asked for again: {:?}",
        began.elapsed()
    );
}

#[test]
fn the_retry_is_what_makes_room_a_live_stream_holds_wait_and_without_it_the_program_is_told_busy() {
    // The streams held here are alive, not ended: the link has no room for another until one of them ends.
    let mut link = Settings::default();
    link.max_streams = 3;
    let mut settings = NodeSettings::default();
    settings.open_retry = Interval::from_secs(0);
    let (_host, node) = node(NodeConfig::default(), &link, GRANT, settings);
    // The node's own calls end their streams a moment after they are answered; the held program starts once they have.
    let held = (0..50).find_map(|_| {
        node.start(pause(5)).ok().or_else(|| {
            thread::sleep(Duration::from_millis(100));
            None
        })
    });
    let _held = held.expect("a program, once the node's own streams ended");
    let error = node
        .start(quick())
        .expect_err("no room, and no asking again");
    assert_eq!(
        error.status,
        Status::GUATIAO_ERR_BUSY,
        "{}",
        error.message()
    );
}

/// The parts an environment describes: programs, a spawner, files and terminals.
fn parts(node: &Node) -> [bool; 4] {
    let described = node.describe().expect("described");
    assert_eq!(described.state, agentic_host::environment::State::Ready);
    [
        described.exec.is_some(),
        described.spawner.is_some(),
        described.files.is_some(),
        described.terminal.is_some(),
    ]
}

#[test]
fn a_node_describes_what_it_grants_this_peer_and_asks_the_grant_each_time() {
    use agentic_host::contract::{self, ContractSettings};
    use cabuya::auth::{Identity, Method};

    let host = Host::start(NodeConfig::default());
    let identity = Identity::generate(Method::DEFAULT).expect("an identity");
    let peer = identity.peer_id();
    let link = host.link_as(
        identity,
        Grant::allowing([Permission::Info]),
        &Settings::default(),
    );
    let node = Node::over(Arc::new(link), NodeSettings::default()).expect("an environment");
    assert_eq!(parts(&node), [false; 4], "a grant of `info` alone");
    // Each part it does not describe refuses as the suite asks.
    contract::environment(
        &node,
        Some(&quick()),
        Some("."),
        &ContractSettings::default(),
    );
    for error in [
        node.start(quick()).map(drop).expect_err("no programs"),
        node.spawner().map(drop).expect_err("no spawner"),
        node.open_dir(".").map(drop).expect_err("no files"),
        node.open_terminal(agentic_host::model::TerminalOpen::default())
            .map(drop)
            .expect_err("no terminals"),
    ] {
        assert_eq!(error.status, Status::GUATIAO_ERR_UNSUPPORTED);
        assert_eq!(
            agentic_host::files::failure_kind(&error),
            Some(agentic_host::files::word::DENIED)
        );
        assert!(error.message().contains("grant"), "{}", error.message());
    }

    // The link stays; the node's operator changes the grant.
    for (allowed, described) in [
        (Permission::Exec, [true, true, false, false]),
        (Permission::FsRead, [false, false, true, false]),
        (Permission::FsWrite, [false, false, true, false]),
        (Permission::Shell, [false, false, false, true]),
    ] {
        host.accept(peer, Grant::allowing([Permission::Info, allowed]));
        assert_eq!(parts(&node), described, "{allowed:?}");
    }
    host.accept(peer, Grant::allowing(GRANT));
    assert_eq!(parts(&node), [true; 4]);
    let spawner = node.spawner().expect("a spawner");
    assert!(spawner.describe().expect("described").terminal);
    host.accept(peer, Grant::allowing([Permission::Info, Permission::Exec]));
    let spawner = node.spawner().expect("a spawner");
    assert!(
        !spawner.describe().expect("described").terminal,
        "a spawner has the terminals the grant reaches"
    );
}

#[test]
fn a_part_the_node_does_not_serve_is_unsupported_and_not_denied() {
    use agentic_host::files::{failure_kind, word};

    let mut config = NodeConfig::default();
    config.execution.enabled = false;
    config.filesystem.enabled = false;
    config.shell.enabled = false;
    let (_host, node) = node(config, &Settings::default(), GRANT, NodeSettings::default());
    assert_eq!(parts(&node), [false; 4]);
    for error in [
        node.start(quick()).map(drop).expect_err("no programs"),
        node.open_dir(".").map(drop).expect_err("no files"),
    ] {
        assert_eq!(error.status, Status::GUATIAO_ERR_UNSUPPORTED);
        assert_eq!(failure_kind(&error), Some(word::UNSUPPORTED), "{error:?}");
    }
}
