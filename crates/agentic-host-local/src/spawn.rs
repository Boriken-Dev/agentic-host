// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Starting a program so its whole tree can be ended, observing it, and finding programs on a search path.
//!
//! The tree rules are `agentic-host-process`'s: a process group, a guardian and a walk of the process table on Unix,
//! a Job Object on Windows. The standard library's `Child` cannot stream standard error apart from standard output
//! and end a tree, so this module starts the child itself.

#![forbid(unsafe_code)]

use alloc::sync::Arc;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};

use agentic_host::model::Delivery;
use agentic_host_process::{OnHostDeath, ProcessTree, Signal};

#[cfg(windows)]
use crate::winproc::{self, Child};

/// The parent's end of a started process's standard input.
#[cfg(unix)]
pub(crate) type Stdin = ChildStdin;
/// The parent's end of a started process's standard output.
#[cfg(unix)]
pub(crate) type Stdout = ChildStdout;
/// The parent's end of a started process's standard error.
#[cfg(unix)]
pub(crate) type Stderr = ChildStderr;
/// The parent's end of a started process's standard input.
#[cfg(windows)]
pub(crate) type Stdin = std::io::PipeWriter;
/// The parent's end of a started process's standard output.
#[cfg(windows)]
pub(crate) type Stdout = std::io::PipeReader;
/// The parent's end of a started process's standard error.
#[cfg(windows)]
pub(crate) type Stderr = std::io::PipeReader;

/// How a process ended, as the operating system reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProcessExit {
    /// The exit code, when it ended by itself.
    pub(crate) code: Option<i32>,
    /// The signal that ended it, on Unix.
    pub(crate) signal: Option<i32>,
}

/// Changes to the environment a program starts with.
#[derive(Debug, Clone, Default)]
pub(crate) struct Env {
    /// Start from an empty environment.
    pub(crate) clear: bool,
    /// Variables set (`Some`) or removed (`None`), applied in this order.
    pub(crate) changes: Vec<(OsString, Option<OsString>)>,
}

/// What to start.
#[derive(Debug)]
pub(crate) struct Spec {
    /// The program; looked up on `PATH` when it names no directory. Never run through a shell.
    pub(crate) program: OsString,
    /// Its arguments.
    pub(crate) args: Vec<OsString>,
    /// An argument line handed to the process as written, for `cmd /C` on Windows.
    pub(crate) raw_args: Option<OsString>,
    /// The working directory; the caller's when absent.
    pub(crate) cwd: Option<PathBuf>,
    /// Changes to the environment.
    pub(crate) env: Env,
    /// Whether standard input is a pipe; otherwise it is empty.
    pub(crate) stdin: bool,
    /// What happens to the process's tree if this process dies without ending it.
    pub(crate) on_host_death: OnHostDeath,
    /// Start the process with SIGINT, SIGQUIT and SIGHUP at their default action, not what this process inherited
    /// (Unix).
    pub(crate) reset_signals: bool,
    /// How many times the process table is read again for descendants a stopped parent had just started (Unix).
    pub(crate) tree_scans: usize,
}

/// A started process and its pipes.
#[derive(Debug)]
pub(crate) struct Spawned {
    /// Ends and observes the process; ends the whole tree when the last handle drops.
    pub(crate) control: Arc<Control>,
    /// Standard input, when asked for.
    pub(crate) stdin: Option<Stdin>,
    /// Standard output.
    pub(crate) stdout: Stdout,
    /// Standard error.
    pub(crate) stderr: Stderr,
}

fn exit_of(status: std::process::ExitStatus) -> ProcessExit {
    #[cfg(unix)]
    let signal = std::os::unix::process::ExitStatusExt::signal(&status);
    #[cfg(not(unix))]
    let signal = None;
    ProcessExit {
        code: status.code(),
        signal,
    }
}

/// Starts `spec` in a tree of its own.
///
/// On Windows the child inherits its three standard streams and no other handle of this process.
pub(crate) fn spawn(spec: &Spec) -> io::Result<Spawned> {
    #[cfg(unix)]
    let mut child = {
        let mut command = Command::new(&spec.program);
        command.args(&spec.args);
        let _ = &spec.raw_args;
        if let Some(cwd) = &spec.cwd {
            command.current_dir(cwd);
        }
        if spec.env.clear {
            command.env_clear();
        }
        for (name, value) in &spec.env.changes {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        command
            .stdin(if spec.stdin {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if spec.reset_signals {
            agentic_host_process::reset_signals(&mut command);
        }
        agentic_host_process::on_host_death(&mut command, spec.on_host_death)?;
        command.spawn()?
    };
    #[cfg(unix)]
    let tree = match ProcessTree::of(Some(child.id()), spec.tree_scans) {
        Ok(tree) => tree,
        Err(error) => {
            // Nothing can end this tree later, so end the child now.
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    #[cfg(unix)]
    let (stdin, stdout, stderr) = {
        let stdin = child.stdin.take();
        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            let _ = tree.kill(true);
            let _ = child.wait();
            return Err(io::Error::other("the child's pipes are missing"));
        };
        (stdin, stdout, stderr)
    };
    #[cfg(windows)]
    let (
        tree,
        winproc::Started {
            child,
            stdin,
            stdout,
            stderr,
        },
    ) = {
        // The process starts inside the job, so nothing it starts at once is outside it.
        let _ = (spec.reset_signals, spec.tree_scans);
        let tree = ProcessTree::with_host_death(spec.on_host_death)?;
        let started = winproc::start(spec, &tree)?;
        (tree, started)
    };
    Ok(Spawned {
        control: Arc::new(Control {
            inner: Mutex::new(Inner {
                child,
                tree,
                exit: None,
                collected: false,
            }),
        }),
        stdin,
        stdout,
        stderr,
    })
}

/// Observes and ends one process and its tree.
#[derive(Debug)]
pub(crate) struct Control {
    inner: Mutex<Inner>,
}

#[derive(Debug)]
struct Inner {
    child: Child,
    tree: ProcessTree,
    /// Set once the process is known to have exited.
    exit: Option<ProcessExit>,
    /// Whether the child has been waited for, after which its id may be another process's.
    collected: bool,
}

/// How an exited process ended, without collecting it (Unix), so its group can still be signalled: its id and its
/// group's are its own until it is collected.
#[cfg(unix)]
fn poll_exit(id: u32) -> io::Result<Option<ProcessExit>> {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    let pid = i32::try_from(id)
        .ok()
        .and_then(Pid::from_raw)
        .ok_or_else(|| io::Error::other("not a process id"))?;
    let status = waitid(
        WaitId::Pid(pid),
        WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
    )?;
    Ok(status.map(|status| ProcessExit {
        code: status.exit_status(),
        signal: status.terminating_signal(),
    }))
}

fn delivered() -> Delivery {
    Delivery {
        delivered: true,
        ended: false,
        message: None,
    }
}

fn refused(reason: &str) -> Delivery {
    Delivery {
        delivered: false,
        ended: false,
        message: Some(reason.to_owned()),
    }
}

fn tree_ended(note: Option<&str>) -> Delivery {
    Delivery {
        delivered: true,
        ended: true,
        message: note.map(str::to_owned),
    }
}

impl Control {
    /// The process id.
    pub(crate) fn id(&self) -> u32 {
        self.lock().child.id()
    }

    /// How the process ended, or `None` while it runs. On Unix an ended process stays uncollected until
    /// [`Control::kill`] so its group can still be signalled.
    pub(crate) fn try_wait(&self) -> io::Result<Option<ProcessExit>> {
        let mut inner = self.lock();
        if let Some(exit) = inner.exit {
            return Ok(Some(exit));
        }
        #[cfg(unix)]
        let exit = poll_exit(inner.child.id())?;
        #[cfg(windows)]
        let exit = inner.child.try_wait()?.map(exit_of);
        if let Some(exit) = exit {
            inner.exit = Some(exit);
            #[cfg(windows)]
            {
                inner.collected = true;
            }
        }
        Ok(exit)
    }

    /// Delivers `signal` to the program. `kill` ends the whole tree; on Unix any other signal goes to the program's
    /// process group; on Windows `terminate` ends the tree (there is no `SIGTERM`), `interrupt` is a break event when
    /// the host has a console and every other signal is not delivered.
    pub(crate) fn signal(&self, signal: Signal) -> Delivery {
        if signal == Signal::Kill {
            return match self.kill() {
                Ok(_) => tree_ended(None),
                Err(_) => refused("the process could not be ended"),
            };
        }
        #[cfg(unix)]
        {
            let inner = self.lock();
            if inner.collected {
                return refused("the process has ended");
            }
            if agentic_host_process::signal_group(inner.child.id(), signal) {
                delivered()
            } else {
                refused("no process is left to receive it")
            }
        }
        #[cfg(windows)]
        {
            match signal {
                Signal::Terminate => match self.kill() {
                    Ok(_) => tree_ended(Some("Windows has no SIGTERM: the process tree was ended")),
                    Err(_) => refused("the process could not be ended"),
                },
                Signal::Interrupt => {
                    let inner = self.lock();
                    if inner.collected {
                        return refused("the process has ended");
                    }
                    match inner.child.interrupt() {
                        Ok(()) => delivered(),
                        Err(_) => refused("this host has no console to deliver a break through"),
                    }
                }
                _ => refused("Windows has no such signal"),
            }
        }
    }

    /// Ends the whole tree, collects the process and returns how it ended. Repeatable.
    pub(crate) fn kill(&self) -> io::Result<ProcessExit> {
        let mut inner = self.lock();
        let inner = &mut *inner;
        if inner.collected {
            // The process is gone, and on Windows terminating the job still ends what it left behind.
            #[cfg(windows)]
            let _ = inner.tree.kill(false);
        } else {
            // Called while the child is not yet collected: a collected child's id, and its group's, may belong to
            // another process.
            let _ = inner.tree.kill(true);
            let status = inner.child.wait()?;
            inner.collected = true;
            if inner.exit.is_none() {
                inner.exit = Some(exit_of(status));
            }
        }
        inner
            .exit
            .ok_or_else(|| io::Error::other("the process has no exit status"))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

/// Looks for `program` in the directories of `path`, as a shell would: a name with a directory is taken as it is. On
/// Windows `.exe` is tried when the name has no extension.
pub(crate) fn find_program(program: &str, path: &OsStr) -> Option<PathBuf> {
    if program.is_empty() {
        return None;
    }
    let names: Vec<String> = if cfg!(windows) && Path::new(program).extension().is_none() {
        vec![format!("{program}.exe"), program.to_owned()]
    } else {
        vec![program.to_owned()]
    };
    std::env::split_paths(path)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|candidate| candidate.is_file())
}

/// The absolute path a program a grant lists names, looked up in the directories of `path` (the host's own search
/// path): an absolute name is taken as it is, a bare name is searched for, and any other name is refused, since a
/// relative path would resolve against a directory the requester can choose. `None` when there is no such file.
pub(crate) fn resolve_listed(program: &str, path: &OsStr) -> Option<PathBuf> {
    let named = Path::new(program);
    let found = if named.is_absolute() {
        named.is_file().then(|| named.to_owned())
    } else if named.components().count() == 1 {
        find_program(program, path)
    } else {
        None
    }?;
    std::path::absolute(found).ok()
}

/// Whether `path` names a batch file as Windows reads it: by its extension without case, after the trailing dots and
/// spaces Windows drops from a name (`x.bat.` is `x.bat`).
#[must_use]
#[cfg_attr(
    not(windows),
    allow(
        dead_code,
        reason = "only Windows runs a batch file through cmd; the test reads it everywhere"
    )
)]
pub(crate) fn is_batch(path: &Path) -> bool {
    let name = path.file_name().map(|name| name.to_string_lossy());
    name.as_deref()
        .map(|name| name.trim_end_matches(['.', ' ']))
        .and_then(|name| name.rsplit_once('.'))
        .is_some_and(|(_, extension)| {
            extension.eq_ignore_ascii_case("bat") || extension.eq_ignore_ascii_case("cmd")
        })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::is_batch;

    #[test]
    fn a_batch_file_is_known_by_the_name_windows_reads() {
        for name in [
            "a.bat",
            "a.CMD",
            "dir/a.bat",
            "a.bat.",
            "a.cmd. .",
            "a.Bat ",
        ] {
            assert!(is_batch(Path::new(name)), "{name}");
        }
        for name in ["a.exe", "bat", "a.batx", "a.bat.exe", "", "a."] {
            assert!(!is_batch(Path::new(name)), "{name}");
        }
    }
}
