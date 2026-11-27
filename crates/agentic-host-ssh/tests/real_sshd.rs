//! The `ssh` provider against a real OpenSSH server.
//!
//! On Linux the test starts a private `sshd` (no root, loopback, a throwaway host key). On Windows it starts the same
//! inside a WSL distribution (`AGENTIC_HOST_TEST_WSL_DISTRO`, else WSL's default one) and reaches it through WSL's
//! localhost relay. Where there is no `sshd` to start, a test says why it skipped and passes.

use std::io::Write as _;
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use agentic_host::model::{ExecStart, ProgramSpec, TerminalExit, TerminalOpen};
use agentic_host::{ExecSource, Interval, Process, TerminalSource};

/// Makes every server of this process its own: the tests run side by side.
static STARTED: AtomicU64 = AtomicU64::new(0);
use agentic_host_ssh::{Ssh, SshSettings};
use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, PrivateKey};

/// Where distributions put the server and its SFTP subsystem (Fedora and macOS, Debian).
const SSHD_PATHS: &str = "/usr/sbin/sshd /usr/local/sbin/sshd";
const SFTP_PATHS: &str = "/usr/libexec/openssh/sftp-server /usr/lib/openssh/sftp-server";

/// A command that reads a bash script from its standard input where the `sshd` lives.
fn on_host() -> Command {
    if cfg!(windows) {
        let mut command = Command::new("wsl.exe");
        if let Ok(distro) = std::env::var("AGENTIC_HOST_TEST_WSL_DISTRO") {
            command.args(["-d", &distro]);
        }
        command.args(["-e", "bash", "-s"]);
        command
    } else {
        let mut command = Command::new("bash");
        command.arg("-s");
        command
    }
}

/// Runs `script` on the host and answers its standard output.
fn output_of(script: &str) -> Result<String, String> {
    let mut child = on_host()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start the host shell: {error}"))?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .map_err(|error| format!("could not send the script: {error}"))?;
    let output = child
        .wait_with_output()
        .map_err(|error| format!("the host shell failed: {error}"))?;
    let text = String::from_utf8_lossy(&output.stdout).replace('\0', "");
    if output.status.success() {
        Ok(text.trim().to_owned())
    } else {
        Err(format!(
            "exit {:?}: {}{}",
            output.status.code(),
            text.trim(),
            String::from_utf8_lossy(&output.stderr).replace('\0', "")
        ))
    }
}

/// Whether the tests run the system's ssh client instead of the provider's own (`AGENTIC_HOST_TEST_SSH_CLIENT=openssh`).
fn openssh() -> bool {
    std::env::var("AGENTIC_HOST_TEST_SSH_CLIENT").as_deref() == Ok("openssh")
}

struct Sshd {
    dir: String,
    port: u16,
    user: String,
    pin: String,
    known_hosts_line: String,
    key_dir: tempfile::TempDir,
}

impl Sshd {
    /// Starts a private `sshd`, or says why it cannot.
    fn start(extra_config: &str) -> Result<Self, String> {
        let found = output_of(&format!(
            "for f in {SSHD_PATHS}; do [ -x $f ] && echo $f && break; done; \
             for f in {SFTP_PATHS}; do [ -x $f ] && echo $f && break; done; \
             command -v ssh-keygen"
        ))
        .map_err(|why| format!("no OpenSSH server to start ({why})"))?;
        let [sshd, sftp_server, _] = found.lines().collect::<Vec<_>>()[..] else {
            return Err(format!(
                "no OpenSSH server to start (found only: {found:?})"
            ));
        };
        let (sshd, sftp_server) = (sshd.to_owned(), sftp_server.to_owned());

        let key_dir = tempfile::tempdir().unwrap();
        let client = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        client
            .write_openssh_file(key_dir.path().join("client_key"), LineEnding::LF)
            .unwrap();
        if openssh() && cfg!(windows) {
            // The system's client refuses a key file another account can read: leave it to this account alone.
            let user = std::env::var("USERNAME").unwrap();
            let status = Command::new("icacls")
                .arg(key_dir.path().join("client_key"))
                .args(["/inheritance:r", "/grant:r", &format!("{user}:F")])
                .output()
                .unwrap()
                .status;
            assert!(status.success(), "icacls");
        }
        let authorized = client.public_key().to_openssh().unwrap();
        assert!(!authorized.contains('\''));

        let user = output_of("id -un")?;
        let dir = format!(
            "/tmp/agentic-host-sshd-{}-{}",
            std::process::id(),
            STARTED.fetch_add(1, Ordering::Relaxed)
        );
        let extra_config = extra_config.replace("@DIR@", &dir);
        let mut last = String::new();
        for attempt in 0..8u16 {
            let port = 20_000
                + u16::try_from(
                    (u64::from(std::process::id()) * 7919
                        + u64::from(attempt) * 104_729
                        + STARTED.load(Ordering::Relaxed) * 211)
                        % 30_000,
                )
                .unwrap();
            if TcpListener::bind(("127.0.0.1", port)).is_err() {
                continue;
            }
            let script = format!(
                r#"set -e
rm -r -f {dir}; mkdir -p {dir}/scratch
ssh-keygen -q -t ed25519 -N '' -f {dir}/host_key
printf '%s\n' '{authorized}' > {dir}/authorized_keys
chmod 600 {dir}/authorized_keys {dir}/host_key
cat > {dir}/sshd_config <<CONFIG
Port {port}
ListenAddress 127.0.0.1
HostKey {dir}/host_key
AuthorizedKeysFile {dir}/authorized_keys
PidFile {dir}/pid
UsePAM no
PasswordAuthentication no
KbdInteractiveAuthentication no
PubkeyAuthentication yes
StrictModes no
AllowTcpForwarding yes
Subsystem sftp {sftp_server}
LogLevel ERROR
{extra_config}
CONFIG
setsid nohup {sshd} -D -f {dir}/sshd_config -E {dir}/log > /dev/null 2>&1 < /dev/null &
# Under a full parallel run the server can take more than a second to write its pid file.
for i in $(seq 1 50); do test -s {dir}/pid && break; sleep 0.2; done
test -s {dir}/pid
echo started
"#
            );
            output_of(&script)?;
            // The server is ready when the port answers.
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline {
                // A client given the target port as its own connects to itself; that is not sshd.
                if TcpStream::connect(("127.0.0.1", port))
                    .is_ok_and(|s| s.local_addr().ok() != s.peer_addr().ok())
                {
                    let pin = output_of(&format!(
                        "awk '{{print $2}}' {dir}/host_key.pub | base64 -d | sha256sum | cut -d' ' -f1"
                    ))?;
                    let public = output_of(&format!("awk '{{print $1, $2}}' {dir}/host_key.pub"))?;
                    return Ok(Self {
                        dir,
                        port,
                        user,
                        pin: format!("sha256:{pin}"),
                        known_hosts_line: format!("[127.0.0.1]:{port} {public}\n"),
                        key_dir,
                    });
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            last = output_of(&format!(
                "cat {dir}/log 2>&1; kill $(cat {dir}/pid 2>/dev/null) 2>/dev/null || true"
            ))
            .unwrap_or_default();
        }
        let _ = output_of(&format!("rm -r -f {dir}"));
        Err(format!("sshd did not come up: {last}"))
    }

    fn identity(&self) -> String {
        self.key_dir
            .path()
            .join("client_key")
            .to_string_lossy()
            .into_owned()
    }

    /// Settings that pin the host key and log in with the key file, with no agent.
    fn settings(&self) -> SshSettings {
        let mut settings = SshSettings::new("127.0.0.1");
        settings.port = u64::from(self.port);
        settings.user = Some(self.user.clone());
        settings.identity = Some(self.identity());
        settings.agent = false;
        settings.reconnect_after = Interval::from_secs(0);
        if openssh() {
            // The system's client keeps its own known_hosts: the file holds this server's key.
            let known = self.key_dir.path().join("known_hosts");
            std::fs::write(&known, &self.known_hosts_line).unwrap();
            settings.client = "openssh".to_owned();
            settings.known_hosts = Some(known.to_string_lossy().replace('\\', "/"));
        } else {
            settings.host_key = Some(self.pin.clone());
        }
        settings
    }

    fn ssh(&self) -> Ssh {
        Ssh::try_from(self.settings()).unwrap()
    }
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = output_of(&format!(
            "kill $(cat {dir}/pid) 2>/dev/null; sleep 0.2; rm -r -f {dir}",
            dir = self.dir
        ));
    }
}

/// A test of what only the provider's own client does says so and passes when the system's client is the one under test.
macro_rules! skip_openssh {
    ($why:expr) => {
        if openssh() {
            eprintln!("SKIPPED: {}", $why);
            return;
        }
    };
}

macro_rules! sshd {
    ($config:expr) => {
        match Sshd::start($config) {
            Ok(server) => server,
            Err(why) => {
                // A run that must prove the real server says so, and a missing one is then a failure.
                assert!(
                    std::env::var_os("AGENTIC_HOST_TEST_REQUIRE_SSHD").is_none(),
                    "no private sshd: {why}"
                );
                eprintln!("SKIPPED: {why}");
                return;
            }
        }
    };
}

struct Done {
    stdout: String,
    stderr: String,
    exit: TerminalExit,
}

fn start(source: &Ssh, words: &[&str]) -> agentic_host::guatiao::library::Object<dyn Process> {
    source
        .start({
            let mut value = ExecStart::default();
            value.argv = words.iter().map(|word| (*word).to_owned()).collect();
            value.stdin = true;
            value
        })
        .unwrap()
}

fn finish(process: &agentic_host::guatiao::library::Object<dyn Process>) -> Done {
    let deadline = Instant::now() + Duration::from_secs(120);
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut open = [true, true];
    let mut buffer = [0_u8; 8192];
    while open.iter().any(|open| *open) {
        assert!(Instant::now() < deadline, "the program never ended");
        for (index, stream) in [1_u8, 2].into_iter().enumerate() {
            if !open[index] {
                continue;
            }
            match process.read(stream, &mut buffer, 50).unwrap() {
                -1 => open[index] = false,
                0 => {}
                count => {
                    let kept = usize::try_from(count).unwrap();
                    let into = if stream == 1 {
                        &mut stdout
                    } else {
                        &mut stderr
                    };
                    into.extend_from_slice(&buffer[..kept]);
                }
            }
        }
    }
    Done {
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
        exit: process.wait(10_000).unwrap().expect("an exit"),
    }
}

fn run(source: &Ssh, script: &str) -> Done {
    let process = start(source, &["sh", "-c", script]);
    process.close_input().unwrap();
    finish(&process)
}

#[test]
fn processes_run_on_a_real_openssh_server() {
    let server = sshd!("");
    let source = server.ssh();

    // The pin is the SHA-256 of the key blob, as `sha256sum` computes it.
    let done = run(&source, "echo out; echo err >&2; exit 3");
    assert_eq!(
        (done.stdout.as_str(), done.stderr.as_str(), done.exit.code),
        ("out\n", "err\n", Some(3))
    );

    // A program that does not exist is the host shell's 127.
    let done = run(&source, "no_such_program_for_agentic_host");
    assert_eq!(done.exit.code, Some(127));
    assert!(done.stderr.contains("not found"), "{}", done.stderr);

    // Quoting survives a real login shell.
    let process = source
        .start({
            let mut value = ExecStart::default();
            value.argv = vec![
                "sh".to_owned(),
                "-c".to_owned(),
                "printf '%s|' \"$@\"".to_owned(),
                "arg0".to_owned(),
                "it's".to_owned(),
                "a b".to_owned(),
                "$HOME".to_owned(),
                String::new(),
            ];
            value
        })
        .unwrap();
    assert_eq!(finish(&process).stdout, "it's|a b|$HOME||");

    // The working directory and the environment.
    let scratch = format!("{}/scratch", server.dir);
    let process = source
        .start({
            let mut value = ExecStart::default();
            value.argv = vec![
                "sh".to_owned(),
                "-c".to_owned(),
                "pwd; echo \"$FROM_AGENTIC_HOST\"".to_owned(),
            ];
            value.cwd = Some(scratch.clone());
            value.env = vec![agentic_host::model::EnvVar::set(
                "FROM_AGENTIC_HOST".to_owned(),
                "set 'quoted' value".to_owned(),
            )];
            value
        })
        .unwrap();
    assert_eq!(
        finish(&process).stdout,
        format!("{scratch}\nset 'quoted' value\n")
    );

    // Standard input.
    let process = start(&source, &["cat"]);
    process.write(b"to the host").unwrap();
    process.close_input().unwrap();
    assert_eq!(finish(&process).stdout, "to the host");
}

#[test]
fn a_signal_and_a_kill_end_a_real_program() {
    skip_openssh!("the system's ssh client sends no signal request");
    let server = sshd!("");
    let source = server.ssh();
    let process = start(&source, &["cat"]);
    std::thread::sleep(Duration::from_millis(500));
    let delivery = process.signal("terminate").unwrap();
    assert!(delivery.delivered);
    let exit = process
        .wait(30_000)
        .unwrap()
        .expect("the host ends a program it signalled");
    assert_eq!(exit.signal, Some(15), "{exit:?}");

    let process = start(&source, &["cat"]);
    std::thread::sleep(Duration::from_millis(500));
    let exit = process.kill().unwrap();
    assert_eq!(exit.signal, Some(9));
}

#[test]
fn a_real_terminal_has_a_size_and_follows_a_resize() {
    skip_openssh!("the system's ssh client cannot resize a terminal");
    let server = sshd!("");
    let source = server.ssh();
    let terminal = source
        .open({
            let mut value = TerminalOpen::default();
            value.program = Some({
                let mut value = ProgramSpec::default();
                value.argv = vec![
                    "sh".to_owned(),
                    "-c".to_owned(),
                    "stty size; read x; stty size; read x; echo done".to_owned(),
                ];
                value
            });
            value.cols = 90;
            value.rows = 25;
            value
        })
        .unwrap();
    let mut heard = String::new();
    let mut buffer = [0_u8; 1024];
    let mut hear = |until: &str| {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !heard.contains(until) {
            assert!(Instant::now() < deadline, "heard {heard:?}");
            match terminal.read(&mut buffer, 100).unwrap() {
                -1 => break,
                0 => {}
                count => heard.push_str(&String::from_utf8_lossy(
                    &buffer[..usize::try_from(count).unwrap()],
                )),
            }
        }
    };
    hear("25 90");
    terminal.resize(120, 40).unwrap();
    terminal.write(b"\n").unwrap();
    hear("40 120");
    terminal.write(b"\n").unwrap();
    hear("done");
}

#[test]
fn a_real_terminal_passes_the_contract_suite() {
    let server = sshd!("");
    let source = server.ssh();
    // The shell's answer to arithmetic is not in its echo of the line, so reading it proves the shell ran it.
    let settings = agentic_host::contract::ContractSettings {
        terminal_input: b"echo agentic-host-contract-$((6*7))\n",
        terminal_output: Some(b"agentic-host-contract-42"),
        ..agentic_host::contract::ContractSettings::default()
    };
    agentic_host::contract::terminal(&source, TerminalOpen::default(), &settings);
}

#[test]
fn a_real_login_shell_is_interactive_and_an_interrupt_reaches_the_foreground_program() {
    let server = sshd!("");
    let source = server.ssh();
    let terminal = source.open(TerminalOpen::default()).unwrap();
    terminal.write(b"echo shell-ok $((6*7))\n").unwrap();
    terminal.write(b"sleep 300\n").unwrap();
    let mut heard = String::new();
    let mut buffer = [0_u8; 1024];
    let deadline = Instant::now() + Duration::from_secs(60);
    while !heard.contains("shell-ok 42") {
        assert!(Instant::now() < deadline, "heard {heard:?}");
        match terminal.read(&mut buffer, 100).unwrap() {
            -1 => break,
            0 => {}
            count => heard.push_str(&String::from_utf8_lossy(
                &buffer[..usize::try_from(count).unwrap()],
            )),
        }
    }
    std::thread::sleep(Duration::from_millis(500));
    assert!(terminal.signal("interrupt").unwrap().delivered);
    terminal.write(b"echo after-interrupt\nexit 5\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    let exit = loop {
        if let Some(exit) = terminal.exit().unwrap() {
            break exit;
        }
        assert!(Instant::now() < deadline, "the shell never ended");
        // Keep reading so the host is not held up on a full window.
        let _ = terminal.read(&mut buffer, 50).unwrap();
    };
    assert_eq!(exit.code, Some(5));
}

#[test]
fn the_default_check_and_known_hosts_work_against_a_real_host_key() {
    skip_openssh!("the system's ssh client checks the host key by its own configuration");
    let server = sshd!("");
    let source = server.ssh();
    assert_eq!(run(&source, "true").exit.code, Some(0));

    // Strict with nothing known: refused, naming the key to pin.
    let mut settings = server.settings();
    settings.host_key = None;
    let known = tempfile::tempdir().unwrap();
    let file = known.path().join("known_hosts");
    settings.known_hosts = Some(file.to_string_lossy().into_owned());
    let unknown = Ssh::try_from(settings.clone()).unwrap();
    let error = unknown
        .start({
            let mut value = ExecStart::default();
            value.argv = vec!["true".to_owned()];
            value
        })
        .expect_err("an unknown host is refused");
    assert!(error.message().contains(&server.pin), "{}", error.message());

    // The real key as ssh-keygen wrote it is in known_hosts: accepted.
    std::fs::write(&file, &server.known_hosts_line).unwrap();
    let known_source = Ssh::try_from(settings).unwrap();
    assert_eq!(run(&known_source, "true").exit.code, Some(0));
}

#[test]
fn the_channel_limit_stays_below_the_servers_and_a_higher_one_is_the_servers_refusal() {
    skip_openssh!(
        "the system's ssh client has one process for each session, not channels of one connection"
    );
    let server = sshd!("MaxSessions 3");
    let mut settings = server.settings();
    settings.max_channels = 8;
    settings.operation_timeout = Interval::from_secs(5);
    let source = Ssh::try_from(settings).unwrap();
    let held: Vec<_> = (0..3).map(|_| start(&source, &["cat"])).collect();
    let error = source
        .start({
            let mut value = ExecStart::default();
            value.argv = vec!["true".to_owned()];
            value
        })
        .expect_err("the fourth session is refused");
    let message = error.message().to_string();
    assert!(
        message.contains("MaxSessions") && message.contains("max_channels"),
        "{message}"
    );
    for process in &held {
        let _ = process.kill();
    }
}

#[test]
fn a_bulk_echo_through_a_real_channel_keeps_its_bytes() {
    // From Windows the relay into WSL has stalled a whole session under full-duplex bulk traffic; the bulk legs run
    // where the server is on the same machine.
    if cfg!(windows) {
        eprintln!(
            "SKIPPED: bulk full-duplex traffic through the Windows-to-WSL relay; it runs inside WSL"
        );
        return;
    }
    let server = sshd!("");
    let source = server.ssh();
    let process = start(&source, &["cat"]);
    let total: usize = 4 * 1024 * 1024;
    let writer = std::thread::scope(|scope| {
        let write = scope.spawn(|| {
            let block = vec![0x5a_u8; 64 * 1024];
            let mut sent = 0;
            while sent < total {
                let take = block.len().min(total - sent);
                let wrote = process.write(&block[..take]).unwrap();
                sent += usize::try_from(wrote).unwrap();
            }
            process.close_input().unwrap();
        });
        let mut got = 0_usize;
        let mut buffer = vec![0_u8; 64 * 1024];
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            assert!(Instant::now() < deadline, "got {got} of {total}");
            match process.read(1, &mut buffer, 100).unwrap() {
                -1 => break,
                0 => {}
                count => {
                    assert!(
                        buffer[..usize::try_from(count).unwrap()]
                            .iter()
                            .all(|b| *b == 0x5a)
                    );
                    got += usize::try_from(count).unwrap();
                }
            }
        }
        write.join().unwrap();
        got
    });
    assert_eq!(writer, total);
}

#[test]
fn the_exec_contract_holds_against_a_real_openssh_server() {
    let server = sshd!("");
    let start = {
        let mut value = ExecStart::default();
        value.argv = vec!["sh".to_owned(), "-c".to_owned(), "echo contract".to_owned()];
        value
    };
    agentic_host::contract::exec(
        &server.ssh(),
        &start,
        &agentic_host::contract::ContractSettings::default(),
    );
}

fn open_scratch(
    server: &Sshd,
    source: &Ssh,
) -> agentic_host::guatiao::library::Object<dyn agentic_host::Directory> {
    agentic_host::FilesSource::open_dir(source, &format!("{}/scratch", server.dir))
        .expect("the scratch directory opens")
}

#[test]
fn the_files_of_a_real_server_pass_the_contract_suite() {
    let server = sshd!("");
    let source = server.ssh();
    let info = agentic_host::FilesSource::describe(&source).unwrap();
    assert!(info.available, "{info:?}");
    for word in ["atomic_replace", "hard_link", "statvfs", "sync"] {
        assert!(info.offers.contains(&word.to_owned()), "{word}: {info:?}");
    }
    assert!(info.lacks.contains(&"confined".to_owned()));
    agentic_host::contract::files(
        &source,
        &format!("{}/scratch", server.dir),
        &agentic_host::contract::ContractSettings::default(),
    );
}

#[test]
fn a_real_server_replaces_links_and_reports_what_it_holds() {
    use agentic_host::model::OpenModel;
    let server = sshd!("");
    let source = server.ssh();
    let scratch = format!("{}/scratch", server.dir);
    let directory = open_scratch(&server, &source);
    let write = |name: &str, bytes: &[u8]| {
        let file = directory
            .open_file(name, {
                let mut value = OpenModel::default();
                value.write = true;
                value.create = true;
                value.truncate = true;
                value.mode = Some(0o640);
                value
            })
            .unwrap();
        file.write_at(0, bytes).unwrap();
        file.sync().unwrap();
    };
    write("one", b"first");
    write("two", b"second");
    // posix-rename replaces in one step; the plain rename refuses.
    assert!(directory.rename("one", "two", false).is_err());
    directory.rename("one", "two", true).unwrap();
    assert!(directory.stat("one", false).is_err());
    assert_eq!(directory.stat("two", false).unwrap().size, 5);
    assert_eq!(directory.stat("two", false).unwrap().mode, Some(0o640));
    // A hard link, a link with an absolute target and one with a relative target.
    directory.hard_link("two", "hard").unwrap();
    assert_eq!(directory.stat("hard", false).unwrap().size, 5);
    directory
        .symlink(&format!("{scratch}/two"), "abs", false)
        .unwrap();
    assert_eq!(
        directory.read_link("abs").unwrap(),
        format!("{scratch}/two")
    );
    assert_eq!(directory.stat("abs", true).unwrap().size, 5);
    assert_eq!(directory.stat("abs", false).unwrap().kind, "symlink");
    directory.symlink("two", "rel", false).unwrap();
    assert_eq!(directory.read_link("rel").unwrap(), "two");
    // The server's own errors, told apart.
    let word = |error: agentic_host::guatiao::library::ProviderError| {
        agentic_host::files::failure_kind(&error).map(str::to_owned)
    };
    directory.create_dir("full", None, false).unwrap();
    write("full/x", b"x");
    assert_eq!(
        word(directory.remove_dir("full").unwrap_err()).as_deref(),
        Some("not_empty")
    );
    assert_eq!(
        word(directory.create_dir("full", None, false).unwrap_err()).as_deref(),
        Some("exists")
    );
    assert_eq!(
        word(directory.remove_file("full").unwrap_err()).as_deref(),
        Some("is_a_directory")
    );
    assert_eq!(
        word(directory.remove_dir("two").unwrap_err()).as_deref(),
        Some("not_a_directory")
    );
    assert_eq!(
        word(directory.stat("missing", true).unwrap_err()).as_deref(),
        Some("not_found")
    );
    // Attributes: mode, times and the space.
    directory.set_mode("two", 0o600).unwrap();
    assert_eq!(directory.stat("two", false).unwrap().mode, Some(0o600));
    directory.set_readonly("two", true).unwrap();
    assert!(directory.stat("two", false).unwrap().readonly);
    directory
        .set_times(
            "two",
            None,
            Some(agentic_host::model::TimeModel::new(1_000_000_000, 0)),
        )
        .unwrap();
    assert_eq!(
        directory
            .stat("two", false)
            .unwrap()
            .modified
            .map(|time| time.secs),
        Some(1_000_000_000)
    );
    assert!(directory.statvfs(".").unwrap().blocks > 0);
    // A listing carries each entry's attributes.
    let reader = directory.read_dir(".").unwrap();
    let mut entries = Vec::new();
    loop {
        let page = reader.next(1000).unwrap();
        if page.is_empty() {
            break;
        }
        entries.extend(page);
    }
    let two = entries.iter().find(|entry| entry.name == "two").unwrap();
    assert_eq!(two.stat.as_ref().unwrap().size, 5);
    assert!(entries.iter().all(|entry| entry.stat.is_some()));
    directory.remove_dir_all("full").unwrap();
}

#[test]
fn a_large_file_goes_to_a_real_server_and_comes_back_whole() {
    use agentic_host::model::OpenModel;
    let server = sshd!("");
    let source = server.ssh();
    let directory = open_scratch(&server, &source);
    let size: usize = 32 * 1024 * 1024 + 7;
    let pattern = |at: usize| ((at.wrapping_mul(2_654_435_761) >> 13) & 0xff) as u8;
    let file = directory
        .open_file("large.bin", {
            let mut value = OpenModel::default();
            value.write = true;
            value.create = true;
            value.truncate = true;
            value
        })
        .unwrap();
    let mut block = vec![0_u8; 256 * 1024];
    let mut at = 0_usize;
    while at < size {
        let take = block.len().min(size - at);
        for (index, byte) in block[..take].iter_mut().enumerate() {
            *byte = pattern(at + index);
        }
        assert_eq!(
            file.write_at(at as u64, &block[..take]).unwrap(),
            take as u64
        );
        at += take;
    }
    file.sync().unwrap();
    drop(file);
    assert_eq!(
        directory.stat("large.bin", false).unwrap().size,
        size as u64
    );
    let file = directory
        .open_file("large.bin", {
            let mut value = OpenModel::default();
            value.read = true;
            value
        })
        .unwrap();
    let mut at = 0_usize;
    while at < size {
        let got = usize::try_from(file.read_at(at as u64, &mut block).unwrap()).unwrap();
        assert!(got > 0, "the file ended at {at} of {size}");
        for (index, byte) in block[..got].iter().enumerate() {
            assert_eq!(*byte, pattern(at + index), "byte {}", at + index);
        }
        at += got;
    }
    assert_eq!(file.read_at(size as u64, &mut block).unwrap(), 0);
}

#[test]
fn forwarding_without_trust_is_refused_when_the_source_is_built() {
    skip_openssh!("X forwarding needs the russh client");
    let mut settings = SshSettings::new("example.invalid");
    settings.x11_forward = true;
    let error = Ssh::try_from(settings).expect_err("refused");
    assert!(
        error.message().contains("x11_trusted"),
        "{}",
        error.message()
    );
}

// ---------------------------------------------------------------------------------------------------------------
// The connection as a library.

#[test]
fn a_connection_runs_a_command_and_names_the_hosts_system() {
    let server = sshd!("");
    let connection = agentic_host_ssh::Connection::new(&server.settings()).unwrap();

    let found = connection.run("echo hello; exit 3", 1024).unwrap();
    assert_eq!(found.stdout, b"hello\n");
    assert!(!found.truncated);
    assert_eq!(found.exit.unwrap().code, Some(3));

    let cut = connection.run("echo hello", 2).unwrap();
    assert_eq!(cut.stdout, b"he");
    assert!(cut.truncated);

    let platform = connection.platform().unwrap();
    assert_eq!(platform.os.as_deref(), Some("linux"));
    assert!(platform.arch.is_some(), "{platform:?}");
}

#[test]
fn the_key_trusted_at_first_contact_is_there_to_pin() {
    skip_openssh!("the system's client keeps its own known_hosts");
    let server = sshd!("");
    let mut settings = server.settings();
    settings.host_key = None;
    settings.host_key_check = "tofu".to_owned();
    let known = server.key_dir.path().join("empty_known_hosts");
    std::fs::write(&known, "").unwrap();
    settings.known_hosts = Some(known.to_string_lossy().replace('\\', "/"));
    let connection = agentic_host_ssh::Connection::new(&settings).unwrap();
    assert_eq!(connection.trusted_host_key(), None);
    connection.run("true", 16).unwrap();
    assert_eq!(connection.trusted_host_key(), Some(server.pin.clone()));
}

#[test]
fn a_reverse_forward_carries_the_hosts_connections_here() {
    skip_openssh!("a reverse forward needs the connection the provider keeps");
    let server = sshd!("");
    let connection = agentic_host_ssh::Connection::new(&server.settings()).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let target = listener.local_addr().unwrap().to_string();
    let serving = std::thread::spawn(move || {
        use std::io::{BufRead as _, BufReader};
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream.try_clone().unwrap())
            .read_line(&mut line)
            .unwrap();
        (&stream)
            .write_all(format!("pong:{}", line.trim()).as_bytes())
            .unwrap();
    });
    let forward = connection.reverse_forward("127.0.0.1", 0, &target).unwrap();
    assert_ne!(forward.remote_port(), 0);
    let port = forward.remote_port();
    let answer = output_of(&format!(
        "exec 3<>/dev/tcp/127.0.0.1/{port}; echo ping >&3; read -t 10 line <&3; echo \"$line\""
    ))
    .unwrap();
    assert_eq!(answer, "pong:ping");
    serving.join().unwrap();

    forward.close();
    let after = output_of(&format!(
        "(exec 3<>/dev/tcp/127.0.0.1/{port}) 2>/dev/null && echo open || echo closed"
    ))
    .unwrap();
    assert_eq!(after, "closed");
}

#[test]
fn a_unix_socket_on_the_host_is_a_stream() {
    skip_openssh!("a channel to a socket needs the connection the provider keeps");
    use std::io::Read as _;
    let server = sshd!("");
    if output_of("command -v python3").is_err() {
        eprintln!("SKIPPED: the host has no python3 to listen on a unix socket");
        return;
    }
    let socket = format!("{}/echo.sock", server.dir);
    output_of(&format!(
        "cat > {dir}/listen.py <<'PY'\n\
import os, socket, sys\n\
path = sys.argv[1]\n\
s = socket.socket(socket.AF_UNIX)\n\
s.bind(path)\n\
s.listen(1)\n\
c, _ = s.accept()\n\
data = c.recv(64)\n\
c.sendall(b'echo:' + data)\n\
c.close()\n\
PY\n\
setsid nohup python3 {dir}/listen.py {socket} > /dev/null 2>&1 < /dev/null &\n\
for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do [ -S {socket} ] && break; sleep 0.25; done\n\
[ -S {socket} ]",
        dir = server.dir
    ))
    .unwrap();
    let connection = agentic_host_ssh::Connection::new(&server.settings()).unwrap();
    let mut stream = connection.open_socket(&socket, 16).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream.write_all(b"hi").unwrap();
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).unwrap();
    assert_eq!(answer, b"echo:hi");
    let missing = connection
        .open_socket(&format!("{}/none.sock", server.dir), 16)
        .unwrap_err();
    assert!(
        missing.message().contains("none.sock"),
        "{}",
        missing.message()
    );
}
