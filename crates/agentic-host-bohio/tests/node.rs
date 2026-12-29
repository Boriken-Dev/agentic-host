// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The `node` provider against a Bohío node: agentic-host's conformance suites run over a link made of memory channels
//! to the node's engines in this process, and over TCP on loopback to a real `bohio serve` with a test peers file.
//!
//! The real node is the `bohio` program `AGENTIC_HOST_TEST_BOHIO` names, built from the Bohío revision this crate pins
//! (`cargo install --git https://github.com/Boriken-Dev/bohio --rev REV --no-default-features --features cli --locked
//! bohio`). Unset, those tests say so and pass, unless `AGENTIC_HOST_TEST_REQUIRE_BOHIO` is set.
//!
//! Every wait has a deadline, the child is killed when its handle drops, and every directory is private and temporary.

#![forbid(unsafe_code)]

#[path = "support/link.rs"]
mod support_link;

use std::io::Read;
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use agentic_host::contract::{self, ContractSettings};
use agentic_host::environment::State;
use agentic_host::guatiao::Status;
use agentic_host::guatiao::library::{Object, ProviderError};
use agentic_host::model::{
    Ending, ExecStart, LineModel, Notice, ProgramSpec, SourceInfo, TerminalOpen,
};
use agentic_host::spawner::{ErrorOutput, READ_TIMED_OUT, SecretBytes, SpawnSpec};
use agentic_host::{Environment, Terminal, TerminalSource, vocab};
use agentic_host_bohio::{Node, NodeSettings};
use bohio::policy::{Grant, Permission};
use bohio_api::testing::{FakeTerminal, FakeTerminalConfig, terminal_link};
use bohio_proto::info::{Info, ShellInfo};
use bohio_proto::shell::ShellKind;
use bohio_proto::signal::Signal;
use cabuya::auth::{Identity, Method};
use coqui_peer::storage::Folder;
use support_link::Link;

/// A temporary directory only this account may use: a node refuses a configuration or data directory another account
/// may change.
fn private_tempdir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary directory");
    bohio::testing::make_private(dir.path()).expect("a private directory");
    dir
}

/// The `bohio` program a serving test runs, or why there is none.
fn bohio_program() -> Option<String> {
    match std::env::var("AGENTIC_HOST_TEST_BOHIO") {
        Ok(path) if !path.is_empty() => Some(path),
        _ => {
            assert!(
                std::env::var_os("AGENTIC_HOST_TEST_REQUIRE_BOHIO").is_none(),
                "AGENTIC_HOST_TEST_BOHIO names no bohio program"
            );
            eprintln!("SKIPPED: AGENTIC_HOST_TEST_BOHIO names no bohio program to serve");
            None
        }
    }
}

/// A wait long enough for any exchange on this machine, short enough to fail a hung test.
const DEADLINE: Duration = Duration::from_secs(60);

/// The shell the test node's programs and terminals run: the machine's own.
const fn shell() -> (&'static str, ShellKind) {
    if cfg!(windows) {
        ("cmd", ShellKind::Cmd)
    } else {
        ("sh", ShellKind::Sh)
    }
}

fn printing() -> ExecStart {
    ExecStart::script(shell().0, "echo agentic-host")
}

/// A terminal source over an environment's terminals, which the terminal suite takes.
struct Terminals<'a>(&'a Node);

impl TerminalSource for Terminals<'_> {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        self.0
            .describe()?
            .terminal
            .ok_or_else(|| ProviderError::unsupported("no terminals"))
    }

    fn open(&self, request: TerminalOpen) -> Result<Object<dyn Terminal>, ProviderError> {
        self.0.open_terminal(request)
    }
}

/// The terminal's program: the machine's shell, kept running by its own prompt.
fn shell_terminal() -> TerminalOpen {
    let mut open = TerminalOpen::default();
    open.program = Some(ProgramSpec::default().shell(shell().0));
    open
}

/// Runs every suite against `environment`, with `root` an empty directory on the node (in its syntax), and says what
/// ran.
fn suites(label: &str, environment: &Node, root: &str) {
    let settings = ContractSettings::default();
    let described = environment.describe().expect("described");
    assert_eq!(
        described.state,
        State::Ready,
        "{label}: {:?}",
        described.detail
    );
    assert!(!described.local, "{label}: a node is another machine");
    assert!(
        described.exec.is_some() && described.files.is_some() && described.terminal.is_some(),
        "{label}: the node serves programs, files and terminals"
    );
    assert!(
        described.spawner.is_some(),
        "{label}: a node that runs programs hands out a spawner"
    );
    let started = Instant::now();
    contract::environment(environment, Some(&printing()), Some(root), &settings);
    println!(
        "{label}: environment suite (description, spawner, exec, files, refusals) passed in {:?}",
        started.elapsed()
    );
    let started = Instant::now();
    contract::terminal(&Terminals(environment), shell_terminal(), &settings);
    println!("{label}: terminal suite passed in {:?}", started.elapsed());
}

/// What a node that serves everything says about itself.
fn info() -> Info {
    let (_, kind) = shell();
    let mut info = Info::default();
    info.protocol = 1;
    info.os = std::env::consts::OS.to_owned();
    info.arch = std::env::consts::ARCH.to_owned();
    info.shells = vec![ShellInfo::new(kind, shell().0)];
    info.filesystem.enabled = true;
    info.filesystem.symlinks = true;
    info.filesystem.unix_modes = cfg!(unix);
    info.filesystem.windows_attributes = cfg!(windows);
    info.filesystem.case_sensitive = cfg!(unix);
    info.filesystem.separator = std::path::MAIN_SEPARATOR.to_string();
    info.exec.enabled = true;
    info.exec.signals = Signal::ALL.to_vec();
    info.shell.enabled = true;
    info.shell.signals = Signal::ALL.to_vec();
    info
}

const GRANT: [Permission; 5] = [
    Permission::Info,
    Permission::FsRead,
    Permission::FsWrite,
    Permission::Exec,
    Permission::Shell,
];

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn an_environment_over_memory_channels_passes_the_suites() {
    let dir = private_tempdir();
    let files = dir.path().join("files");
    std::fs::create_dir_all(&files).expect("a directory");
    let link = Link::new(Grant::allowing(GRANT).with_fs_roots([dir.path()]), info());
    let environment = Node::over(Arc::new(link), NodeSettings::default()).expect("an environment");
    suites("memory", &environment, &text(&files));
}

/// Bohío's fake console, taking the program a node's shell names and running none.
struct Console(FakeTerminal);

impl bohio_api::TerminalSource for Console {
    fn describe(&self) -> Result<bohio_api::model::SourceInfo, ProviderError> {
        let mut info = bohio_api::TerminalSource::describe(&self.0)?;
        info.lacks.retain(|word| word != vocab::terminal::PROGRAMS);
        info.offers.push(vocab::terminal::PROGRAMS.to_owned());
        Ok(info)
    }

    fn open(
        &self,
        mut request: bohio_api::model::TerminalOpen,
    ) -> Result<Object<dyn bohio_api::Terminal>, ProviderError> {
        request.program = None;
        bohio_api::TerminalSource::open(&self.0, request)
    }
}

/// Asks `terminal` again until `done` takes what it answers.
fn until<T: std::fmt::Debug>(
    what: &str,
    mut ask: impl FnMut() -> T,
    done: impl Fn(&T) -> bool,
) -> T {
    let end = Instant::now() + DEADLINE;
    loop {
        let answer = ask();
        if done(&answer) {
            return answer;
        }
        assert!(Instant::now() < end, "{what}: {answer:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_nodes_serial_line_is_a_terminals_break_settings_notices_and_ending() {
    let console = FakeTerminal::try_from(FakeTerminalConfig {
        link: "node-line".to_owned(),
        console: true,
    })
    .expect("the fake console");
    let mut facts = info();
    let mut source = bohio_proto::info::SourceEntry::default();
    source.name = "test".to_owned();
    source.default = true;
    source.available = true;
    source.offers = vec![
        vocab::terminal::BREAK.to_owned(),
        vocab::terminal::LINE.to_owned(),
    ];
    facts.access.terminal = vec![source];
    let link = Link::new(Grant::allowing(GRANT), facts).with_terminal(Arc::new(Console(console)));
    let node = Node::over(Arc::new(link), NodeSettings::default()).expect("an environment");
    let offered = node
        .describe()
        .expect("described")
        .terminal
        .expect("terminals");
    assert!(
        offered
            .offers
            .iter()
            .any(|word| word == vocab::terminal::BREAK)
            && offered
                .offers
                .iter()
                .any(|word| word == vocab::terminal::LINE),
        "{offered:?}"
    );
    let fake = terminal_link("node-line");
    let terminal = node.open_terminal(shell_terminal()).expect("opened");

    terminal.send_break(7).expect("a Break");
    assert_eq!(fake.breaks(), [7]);
    let long = terminal
        .send_break(60_000)
        .expect_err("longer than a node holds one");
    assert_eq!(long.status, Status::GUATIAO_ERR_BAD_VALUE, "{long:?}");

    let line = terminal.line().expect("the line");
    assert_eq!(line, LineModel::default().baud_rate(115_200).parity("none"));
    let changed = terminal
        .set_line(LineModel::default().baud_rate(9_600))
        .expect("changed");
    assert_eq!(
        changed,
        LineModel::default().baud_rate(9_600).parity("none")
    );
    let past = terminal
        .set_line(LineModel::default().data_bits(4_000))
        .expect_err("more data bits than the wire carries");
    assert_eq!(past.status, Status::GUATIAO_ERR_BAD_VALUE, "{past:?}");

    fake.say(bohio_api::model::Notice {
        severity: vocab::severity::WARNING.to_owned(),
        code: "not_encrypted".to_owned(),
        text: "this line is not encrypted".to_owned(),
    });
    fake.device_writes(b"x");
    let mut buffer = [0_u8; 16];
    let told = until(
        "the notice",
        || {
            let _ = terminal.read(&mut buffer, 20);
            terminal.notices().expect("notices")
        },
        |told| !told.is_empty(),
    );
    assert_eq!(
        told,
        [Notice::new(
            "warning",
            "not_encrypted",
            "this line is not encrypted"
        )]
    );

    assert_eq!(terminal.ending().expect("asked"), None, "it goes on");
    fake.end_with(bohio_api::model::Ending {
        why: vocab::ending::LOST.to_owned(),
        text: Some("the adapter was pulled out".to_owned()),
    });
    until(
        "the end",
        || terminal.read(&mut buffer, 20).expect("read"),
        |read| *read == -1,
    );
    assert_eq!(
        terminal.ending().expect("asked"),
        Some(Ending::new(vocab::ending::LOST).text("the adapter was pulled out"))
    );

    // Ended by the caller: closed.
    fake.device_reopens();
    let terminal = node.open_terminal(shell_terminal()).expect("opened again");
    terminal.kill().expect("killed");
    assert_eq!(
        terminal.ending().expect("asked").map(|ending| ending.why),
        Some(vocab::ending::CLOSED.to_owned())
    );
}

/// A child process whose output is read on a thread and which is killed when dropped.
struct Proc {
    child: Child,
    stdout: Arc<Mutex<Vec<u8>>>,
    reader: Option<JoinHandle<()>>,
}

impl Proc {
    fn start(program: &str, args: &[&str]) -> Self {
        let mut child = Command::new(program)
            .args(args)
            .env_remove("BOHIO_CONFIG")
            .env("BOHIO_LOG", "warn")
            .env("NO_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("the binary starts");
        let stdout = Arc::new(Mutex::new(Vec::new()));
        let reader = {
            let (mut source, sink) = (child.stdout.take().expect("piped"), Arc::clone(&stdout));
            thread::spawn(move || {
                let mut buffer = [0_u8; 4096];
                while let Ok(count) = source.read(&mut buffer) {
                    if count == 0 {
                        break;
                    }
                    sink.lock()
                        .expect("a lock")
                        .extend_from_slice(&buffer[..count]);
                }
            })
        };
        Self {
            child,
            stdout,
            reader: Some(reader),
        }
    }

    /// The rest of the first output line that starts with `prefix`, waiting for it.
    fn expect_line(&mut self, prefix: &str) -> String {
        let until = Instant::now() + DEADLINE;
        loop {
            let out = String::from_utf8_lossy(&self.stdout.lock().expect("a lock")).into_owned();
            if let Some(rest) = out.lines().find_map(|line| line.strip_prefix(prefix)) {
                return rest.trim().to_owned();
            }
            assert!(
                self.child.try_wait().expect("asked").is_none(),
                "the node ended before printing `{prefix}`: {out}"
            );
            assert!(Instant::now() < until, "no `{prefix}` line: {out}");
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

/// Whether something accepts connections at `address`, refusing a socket that connected to itself.
fn reachable(address: SocketAddr) -> bool {
    let until = Instant::now() + DEADLINE;
    while Instant::now() < until {
        if let Ok(stream) = TcpStream::connect_timeout(&address, Duration::from_secs(2))
            && stream.local_addr().ok() != stream.peer_addr().ok()
        {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    false
}

fn toml_path(path: &Path) -> String {
    format!("'{}'", path.display())
}

/// A `bohio serve` on loopback with a test peers file granting the client key `client`.
struct Serving {
    _node: Proc,
    endpoint: String,
    host: String,
}

fn serve(program: &str, dir: &Path, client: &str, roots: &Path, allow: &str) -> Serving {
    let config = dir.join("host.cfg");
    std::fs::write(
        &config,
        format!(
            "[service]\nname = \"test-host\"\ndata_dir = {}\n[link]\nrecheck = \"1s\"\n",
            toml_path(&dir.join("host-data"))
        ),
    )
    .expect("the configuration is written");
    let peers = dir.join("peers.cfg");
    std::fs::write(
        &peers,
        format!(
            "[peer.\"{client}\"]\nallow = [{allow}]\nfs_roots = [{}]\n",
            toml_path(roots)
        ),
    )
    .expect("the peers file is written");
    let mut node = Proc::start(
        program,
        &[
            "serve",
            "--config",
            &text(&config),
            "--config",
            &text(&peers),
            "--listen",
            "tcp://127.0.0.1:0",
        ],
    );
    let endpoint = node.expect_line("listening ");
    let host = node.expect_line("host ");
    let address: SocketAddr = endpoint
        .strip_prefix("tcp://")
        .expect("a tcp endpoint")
        .parse()
        .expect("an address");
    assert!(reachable(address), "the node does not answer on {address}");
    Serving {
        _node: node,
        endpoint,
        host,
    }
}

const ALLOWED: &str = "\"info\", \"fs.read\", \"fs.write\", \"exec\", \"shell\"";

fn settings_for(serving: &Serving, identity: &Path) -> NodeSettings {
    let mut settings = NodeSettings::default();
    settings.endpoint = Some(serving.endpoint.clone());
    settings.server = Some(serving.host.clone());
    settings.identity = Some(text(identity));
    settings
}

#[test]
fn an_environment_over_a_serving_node_passes_the_suites() {
    let Some(program) = bohio_program() else {
        return;
    };
    let dir = private_tempdir();
    let root = dir.path().join("root");
    let files = root.join("files");
    let state = root.join("state");
    for each in [&files, &state] {
        std::fs::create_dir_all(each).expect("a directory");
    }
    // The client key is made here, never one of a person's: its file is read by the provider.
    let identity = dir.path().join("client-identity");
    let client =
        Identity::open_or_create(&Folder::at(dir.path()), "client-identity", Method::DEFAULT)
            .expect("a client key")
            .peer_id()
            .to_string();
    let serving = serve(&program, dir.path(), &client, &root, ALLOWED);

    let mut settings = settings_for(&serving, &identity);
    settings.state_dir = Some(text(&state));
    let environment = Node::try_from(settings).expect("an environment");
    suites("serve", &environment, &text(&files));

    // The spawner runs a program with its output apart from its error, and keeps a private file.
    let spawner = environment.spawner().expect("a spawner");
    let info = spawner.describe().expect("described");
    assert!(info.files && !info.local && info.separate_error && info.terminal);
    let script = if cfg!(windows) {
        "echo out& echo err 1>&2"
    } else {
        "echo out; echo err >&2"
    };
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        ("cmd", &["/d", "/c", script])
    } else {
        ("sh", &["-c", script])
    };
    let mut spec = SpawnSpec::new(program);
    for arg in args {
        spec = spec.arg(*arg);
    }
    let process = spawner
        .spawn(spec.error_output(ErrorOutput::Separate))
        .expect("spawned");
    let until = Instant::now() + Duration::from_secs(20);
    let mut seen = Vec::new();
    let mut buffer = [0_u8; 64];
    while Instant::now() < until {
        match process.read(&mut buffer, 100).expect("a read") {
            0 => break,
            READ_TIMED_OUT => {}
            count => seen.extend_from_slice(&buffer[..usize::try_from(count).expect("a count")]),
        }
    }
    assert!(String::from_utf8_lossy(&seen).contains("out"), "{seen:?}");
    spawner
        .write_file(
            "note.txt",
            agentic_host::guatiao::Secret::new(SecretBytes::new(b"kept".to_vec())),
            true,
        )
        .unwrap_or_else(|error| panic!("a private file is written: {}", error.message()));
    let read = spawner.read_file("note.txt", 64).expect("read back");
    assert_eq!(read.expose().as_slice(), b"kept");
}

#[test]
fn an_unpinned_node_a_missing_key_and_a_refused_key_are_said_in_describe() {
    let Some(program) = bohio_program() else {
        return;
    };
    let dir = private_tempdir();
    let root = dir.path().join("root");
    std::fs::create_dir_all(&root).expect("a directory");
    let identity = dir.path().join("client-identity");
    let client =
        Identity::open_or_create(&Folder::at(dir.path()), "client-identity", Method::DEFAULT)
            .expect("a client key")
            .peer_id()
            .to_string();
    let serving = serve(&program, dir.path(), &client, &root, ALLOWED);

    // The provider needs a pin or an explicit refusal to pin, an endpoint and a key file.
    let mut settings = settings_for(&serving, &identity);
    settings.server = None;
    assert!(Node::try_from(settings.clone()).is_err(), "a pin is needed");
    settings.unpinned = true;
    assert!(Node::try_from(settings).is_ok());
    assert!(
        Node::try_from(NodeSettings::default()).is_err(),
        "an endpoint is needed"
    );

    // A client key the node has not been told about is not accepted: the node ends the link, and the environment is
    // waiting for an operator rather than down.
    let stranger = dir.path().join("stranger-identity");
    let environment = Node::try_from(settings_for(&serving, &stranger)).expect("an environment");
    let described = environment.describe().expect("described");
    assert_eq!(described.state, State::Waiting, "{:?}", described.detail);
    assert!(environment.open_dir(&text(&root)).is_err());

    // The waiting state carries the id the node sees for that key and the command that approves it, and the words are
    // built from them.
    let stranger_id = Identity::open_or_create(
        &Folder::at(dir.path()),
        "stranger-identity",
        Method::DEFAULT,
    )
    .expect("the key the provider made")
    .peer_id()
    .to_string();
    let approval = described.approval.clone().expect("an approval to ask for");
    assert_eq!(approval.client, stranger_id);
    assert_eq!(
        approval.allow,
        ["info", "fs.read", "fs.write", "exec", "shell"]
    );
    assert_eq!(
        approval.command,
        format!("bohio peer approve {stranger_id} --allow info,fs.read,fs.write,exec,shell")
    );
    let words = described.detail.clone().expect("words for a person");
    assert!(words.contains(&approval.command), "{words}");

    // Run on the node, as its operator would, the command approves exactly that key.
    let mut words = approval.command.split_whitespace();
    assert_eq!(words.next(), Some("bohio"));
    let output = Command::new(&program)
        .args(words)
        .args(["--config", &text(&dir.path().join("host.cfg"))])
        .args(["--config", &text(&dir.path().join("peers.cfg"))])
        .env_remove("BOHIO_CONFIG")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .output()
        .expect("the command runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let until = Instant::now() + DEADLINE;
    loop {
        let again = environment.describe().expect("described");
        if again.state == State::Ready {
            assert!(again.approval.is_none());
            break;
        }
        assert!(
            Instant::now() < until,
            "the approved key is still {:?}: {:?}",
            again.state,
            again.detail
        );
        thread::sleep(Duration::from_millis(200));
    }

    // Nothing listens at a closed port: down.
    let mut closed = settings_for(&serving, &identity);
    closed.endpoint = Some("tcp://127.0.0.1:1".to_owned());
    let environment = Node::try_from(closed).expect("an environment");
    assert_eq!(
        environment.describe().expect("described").state,
        State::Down
    );

    // A grant without `info` leaves the node unknown.
    std::fs::create_dir_all(dir.path().join("quiet")).expect("a directory");
    let quiet = serve(
        &program,
        &dir.path().join("quiet"),
        &client,
        &root,
        "\"fs.read\"",
    );
    let environment = Node::try_from(settings_for(&quiet, &identity)).expect("an environment");
    let described = environment.describe().expect("described");
    assert_eq!(described.state, State::Waiting, "{:?}", described.detail);
    let approval = described.approval.expect("an approval to ask for");
    assert_eq!(approval.client, client);
    assert!(
        described
            .detail
            .is_some_and(|words| words.contains(&approval.command))
    );
}
