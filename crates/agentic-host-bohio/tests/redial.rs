// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `node` provider dials its node again after the node was restarted, whichever call comes first and however many
//! come at once.
//!
//! The node is Bohío's own, served in this process over loopback TCP. Every call runs on a thread with a time limit, so
//! one that waits for ever fails its test.

#![forbid(unsafe_code)]

#[path = "support/host.rs"]
mod support_host;

use std::sync::{Arc, Barrier, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use agentic_host::environment::State;
use agentic_host::guatiao::library::ProviderError;
use agentic_host::model::ExecStart;
use agentic_host::{Environment, Interval};
use agentic_host_bohio::{Node, NodeSettings};
use bohio::config::NodeConfig;
use bohio::policy::{Grant, Permission};
use cabuya::auth::{Identity, Method};
use coqui_peer::storage::Folder;
use support_host::Host;

const SHELL: &str = if cfg!(windows) { "cmd" } else { "sh" };
const LIMIT: Duration = Duration::from_secs(30);

/// A node that can be restarted where it listens with the key it has, and an environment that dials it.
struct Restarted {
    host: Option<Host>,
    node: Arc<Node>,
    dir: tempfile::TempDir,
}

impl Restarted {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("a temporary directory");
        bohio::testing::make_private(dir.path()).expect("a private directory");
        let host = Self::serve(&dir, "tcp://127.0.0.1:0");
        let mut settings = NodeSettings::default();
        settings.endpoint = Some(host.endpoint());
        settings.server = Some(host.id().to_string());
        settings.identity = Some(dir.path().join("client.key").display().to_string());
        settings.reconnect_after = Interval::from_millis(100);
        let node = Arc::new(Node::try_from(settings).expect("an environment"));
        Self {
            host: Some(host),
            node,
            dir,
        }
    }

    fn key(dir: &tempfile::TempDir, name: &str) -> Identity {
        Identity::open_or_create(&Folder::at(dir.path()), name, Method::DEFAULT).expect("a key")
    }

    fn serve(dir: &tempfile::TempDir, endpoint: &str) -> Host {
        let host = Host::start_as(NodeConfig::default(), Self::key(dir, "node.key"), endpoint);
        let grant = Grant::allowing([
            Permission::Info,
            Permission::FsRead,
            Permission::FsWrite,
            Permission::Exec,
            Permission::Shell,
        ])
        .with_fs_roots([dir.path()]);
        host.accept(Self::key(dir, "client.key").peer_id(), grant);
        host
    }

    fn restart(&mut self) {
        let endpoint = self.host.take().expect("a running node").endpoint();
        self.host = Some(Self::serve(&self.dir, &endpoint));
    }

    /// One call of `kind` on the environment, on a thread of its own.
    fn ask(&self, kind: Kind) -> impl FnOnce() + Send + 'static {
        let (node, dir) = (
            Arc::clone(&self.node),
            self.dir.path().display().to_string(),
        );
        move || answered(kind, &node, &dir)
    }
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Command,
    File,
    Describe,
}

impl Kind {
    fn call(self, node: &Node, dir: &str) -> Result<(), ProviderError> {
        match self {
            Self::Command => node
                .start(ExecStart::script(SHELL, "exit 0"))?
                .wait(30_000)
                .map(drop),
            Self::File => node.open_dir(dir).map(drop),
            Self::Describe => {
                let info = node.describe()?;
                if info.state == State::Ready {
                    Ok(())
                } else {
                    Err(agentic_host::unavailable(&info.detail.unwrap_or_default()))
                }
            }
        }
    }
}

/// Makes the call until it is answered: one that meets the link as it ends says so, and the next dials again.
fn answered(kind: Kind, node: &Node, dir: &str) {
    let began = Instant::now();
    while let Err(error) = kind.call(node, dir) {
        assert!(began.elapsed() < LIMIT, "{kind:?}: {}", error.message());
        thread::sleep(Duration::from_millis(50));
    }
}

/// Runs `work` on a thread of its own and fails when it has not ended in time.
fn within(what: &str, work: impl FnOnce() + Send + 'static) {
    let (ended, end) = mpsc::channel();
    let thread = thread::spawn(move || {
        work();
        let _ = ended.send(());
    });
    match end.recv_timeout(LIMIT * 2) {
        Err(mpsc::RecvTimeoutError::Timeout) => panic!("{what} never ended"),
        _ => thread.join().expect(what),
    }
}

#[test]
fn a_node_that_is_not_there_is_down_and_one_that_ends_the_link_is_waiting() {
    let mut machine = Restarted::new();
    // Dropping the node ends it: nothing listens where the environment dials.
    let endpoint = machine.host.take().expect("a running node").endpoint();
    let described = machine.node.describe().expect("described");
    assert_eq!(described.state, State::Down, "{:?}", described.detail);
    assert!(described.approval.is_none());
    let words = described.detail.expect("words");
    assert!(words.contains("does not answer"), "{words}");

    // A node is there again, and has never been told of this key. It is dialed once `reconnect_after` has passed.
    let host = Host::start_as(
        NodeConfig::default(),
        Restarted::key(&machine.dir, "node.key"),
        &endpoint,
    );
    thread::sleep(Duration::from_millis(200));
    let described = machine.node.describe().expect("described");
    assert_eq!(described.state, State::Waiting, "{:?}", described.detail);
    assert!(described.approval.is_some());
    drop(host);
}

#[test]
fn a_command_is_the_first_call_after_the_node_was_restarted() {
    let mut machine = Restarted::new();
    within("the first command", machine.ask(Kind::Command));
    machine.restart();
    within("the command after the restart", machine.ask(Kind::Command));
}

#[test]
fn a_file_is_the_first_call_after_the_node_was_restarted() {
    let mut machine = Restarted::new();
    within("the first directory", machine.ask(Kind::File));
    machine.restart();
    within("the directory after the restart", machine.ask(Kind::File));
}

#[test]
fn many_calls_at_once_after_the_node_was_restarted_are_all_answered() {
    let mut machine = Restarted::new();
    let kinds = [Kind::Command, Kind::File, Kind::Describe];
    within("the first command", machine.ask(Kind::Command));
    for round in 0..5 {
        machine.restart();
        let together = Arc::new(Barrier::new(9));
        let calls: Vec<_> = (0..9)
            .map(|at| {
                let (ask, together) = (machine.ask(kinds[at % 3]), Arc::clone(&together));
                move || {
                    together.wait();
                    ask();
                }
            })
            .collect();
        within(&format!("round {round} of nine calls at once"), move || {
            let threads: Vec<_> = calls.into_iter().map(thread::spawn).collect();
            for thread in threads {
                thread.join().expect("a call");
            }
        });
    }
}
