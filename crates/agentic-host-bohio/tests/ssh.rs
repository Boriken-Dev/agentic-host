// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Bohío's ssh provider through the bridge passes the exec, files and terminal suites against a real OpenSSH server.
//!
//! On Linux the test starts a private `sshd` (no root, loopback, a throwaway host key and a throwaway client key, never
//! a person's). On Windows it starts the same inside a WSL distribution (`AGENTIC_HOST_TEST_WSL_DISTRO`, else WSL's
//! default one) and reaches it through WSL's localhost relay. Where there is no `sshd` to start, a test says why it
//! skipped and passes, unless `AGENTIC_HOST_TEST_REQUIRE_SSHD` is set.

use std::io::Write as _;
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use agentic_host::contract::{self, ContractSettings};
use agentic_host::guatiao::ToValue;
use agentic_host::guatiao::library::Registry;
use agentic_host::model::{ExecStart, TerminalOpen};
use agentic_host::{ExecSource, FilesSource, TerminalSource};
use agentic_host_bohio::{Ssh, SshSettings};

/// Makes every server of this process its own: the tests run side by side.
static STARTED: AtomicU64 = AtomicU64::new(0);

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
        .expect("piped")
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

struct Sshd {
    dir: String,
    port: u16,
    user: String,
    pin: String,
    key_dir: tempfile::TempDir,
}

impl Sshd {
    /// Starts a private `sshd` with a client key made for it, or says why it cannot.
    fn start() -> Result<Self, String> {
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
        let user = output_of("id -un")?;
        // Each server of this process has a number of its own, which names its directory and spreads its ports.
        let serial = STARTED.fetch_add(1, Ordering::Relaxed);
        let dir = format!(
            "/tmp/agentic-host-bohio-sshd-{}-{serial}",
            std::process::id()
        );

        // The client key is made where the server is and handed to the provider as a file of this machine.
        let private = output_of(&format!(
            "set -e; rm -r -f {dir}; mkdir -p {dir}/scratch; \
             ssh-keygen -q -t ed25519 -N '' -C agentic-host-bohio-test -f {dir}/client_key; \
             cp {dir}/client_key.pub {dir}/authorized_keys; chmod 600 {dir}/authorized_keys; cat {dir}/client_key"
        ))?;
        let key_dir = tempfile::tempdir().map_err(|error| error.to_string())?;
        std::fs::write(key_dir.path().join("client_key"), format!("{private}\n"))
            .map_err(|error| error.to_string())?;

        let mut last = String::new();
        for attempt in 0..8u16 {
            let port = 20_000
                + u16::try_from(
                    (u64::from(std::process::id()) * 7919
                        + u64::from(attempt) * 104_729
                        + serial * 211)
                        % 30_000,
                )
                .expect("below the range");
            if TcpListener::bind(("127.0.0.1", port)).is_err() {
                continue;
            }
            let script = format!(
                r#"set -e
rm -f {dir}/host_key {dir}/host_key.pub {dir}/pid
ssh-keygen -q -t ed25519 -N '' -f {dir}/host_key
chmod 600 {dir}/host_key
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
Subsystem sftp {sftp_server}
LogLevel ERROR
CONFIG
setsid nohup {sshd} -D -f {dir}/sshd_config -E {dir}/log > /dev/null 2>&1 < /dev/null &
for i in $(seq 1 50); do test -s {dir}/pid && break; sleep 0.2; done
test -s {dir}/pid
echo started
"#
            );
            // Two servers can pick a port in the same instant; the one that loses tries the next.
            if let Err(why) = output_of(&script) {
                last = why;
                continue;
            }
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline {
                // A client given the target port as its own connects to itself; that is not sshd.
                if TcpStream::connect(("127.0.0.1", port))
                    .is_ok_and(|s| s.local_addr().ok() != s.peer_addr().ok())
                {
                    let pin = output_of(&format!(
                        "awk '{{print $2}}' {dir}/host_key.pub | base64 -d | sha256sum | cut -d' ' -f1"
                    ))?;
                    return Ok(Self {
                        dir,
                        port,
                        user,
                        pin: format!("sha256:{pin}"),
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

    /// Settings that pin the host key and log in with the scratch key file, with no agent.
    fn settings(&self) -> SshSettings {
        let mut settings = SshSettings::new("127.0.0.1");
        settings.port = u64::from(self.port);
        settings.user = Some(self.user.clone());
        settings.identity = Some(
            self.key_dir
                .path()
                .join("client_key")
                .to_string_lossy()
                .into_owned(),
        );
        settings.agent = false;
        settings.host_key = Some(self.pin.clone());
        settings.reconnect_after = bohio_api::Interval::from_secs(0);
        settings
    }

    fn ssh(&self) -> Ssh {
        Ssh::try_from(self.settings()).expect("the settings work")
    }

    fn scratch(&self) -> String {
        format!("{}/scratch", self.dir)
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

macro_rules! sshd {
    () => {
        match Sshd::start() {
            Ok(server) => server,
            Err(why) => {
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

fn echo() -> ExecStart {
    ExecStart::argv(["sh", "-c", "echo contract"])
}

#[test]
fn the_exec_suite_passes_against_a_real_server() {
    let server = sshd!();
    contract::exec(&server.ssh(), &echo(), &ContractSettings::default());
}

#[test]
fn the_files_suite_passes_against_a_real_server() {
    let server = sshd!();
    let source = server.ssh();
    let info = FilesSource::describe(&source).expect("described");
    assert!(info.available, "{info:?}");
    assert!(info.lacks("confined"), "SFTP resolves names by path");
    contract::files(&source, &server.scratch(), &ContractSettings::default());
}

#[test]
fn the_terminal_suite_passes_against_a_real_server() {
    let server = sshd!();
    // The shell's answer to arithmetic is not in its echo of the line, so reading it proves the shell ran it.
    let settings = ContractSettings {
        terminal_input: b"echo agentic-host-bohio-$((6*7))\n",
        terminal_output: Some(b"agentic-host-bohio-42"),
        ..ContractSettings::default()
    };
    contract::terminal(&server.ssh(), TerminalOpen::default(), &settings);
}

#[test]
fn a_provider_built_from_a_value_runs_a_program_with_its_environment() {
    let server = sshd!();
    let mut registry = Registry::new("agentic-host-bohio-tests", "0");
    registry
        .register_local("agentic-host-bohio-ssh", agentic_host_bohio::ssh::library)
        .expect("the ssh provider registers");
    let source = registry
        .offer::<dyn ExecSource>("ssh")
        .expect("registered")
        .expect("its table matches the kind")
        .instantiate(&server.settings().to_value().expect("a value"))
        .expect("the settings fit the schema");
    let process = source
        .start(
            ExecStart::argv(["sh", "-c", "pwd; echo \"$FROM_THE_BRIDGE\""])
                .cwd(server.scratch())
                .env(agentic_host::model::EnvVar::set(
                    "FROM_THE_BRIDGE",
                    "set 'quoted' value",
                )),
        )
        .expect("started");
    let until = Instant::now() + Duration::from_secs(60);
    let mut out = Vec::new();
    let mut buffer = [0_u8; 256];
    loop {
        assert!(Instant::now() < until, "the program never ended");
        match process.read(1, &mut buffer, 100).expect("a read") {
            -1 => break,
            0 => {}
            count => out.extend_from_slice(&buffer[..usize::try_from(count).expect("a count")]),
        }
    }
    assert_eq!(
        String::from_utf8_lossy(&out),
        format!("{}\nset 'quoted' value\n", server.scratch())
    );
    let exit = process.wait(10_000).expect("waited").expect("an exit");
    assert_eq!(exit.code, Some(0));
    assert!(TerminalSource::describe(&*registry_terminal(&registry, &server)).is_ok());
}

fn registry_terminal(
    registry: &Registry,
    server: &Sshd,
) -> agentic_host::guatiao::library::Instance<dyn TerminalSource> {
    registry
        .offer::<dyn TerminalSource>("ssh")
        .expect("registered")
        .expect("its table matches the kind")
        .instantiate(&server.settings().to_value().expect("a value"))
        .expect("the settings fit the schema")
}

#[test]
fn a_kill_ends_a_real_program_and_reports_the_signal() {
    let server = sshd!();
    let process = server
        .ssh()
        .start(ExecStart::argv(["cat"]).stdin(true))
        .expect("started");
    std::thread::sleep(Duration::from_millis(500));
    let exit = process.kill().expect("killed");
    assert_eq!(exit.signal, Some(9), "{exit:?}");
    assert_eq!(process.kill().expect("again"), exit);
}
