# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- `model::UNNAMED_SIGNAL` (-1): the `signal` of an exit a signal ended and the source cannot name.

- `agentic_host::Interval`: the type of a provider setting that is a length of time (`5`, `500ms`, `30s`, `5m`, `1h`), read
  one way by every provider.
- `agentic-host`: the guatiao kinds of where an agent's work runs. `host_exec` (`ExecSource`, `Process`: programs with
  streamed standard input, output and error, exit status, signals and tree kill), `host_files` (`FilesSource`,
  `Directory`, `File`, `DirReader`: directory handles, positional reads and writes, stat, rename, links, modes) and
  `host_terminal` (`TerminalSource`, `Terminal`), each source saying what it offers and lacks in `SourceInfo`; the
  `environment` kind (`EnvironmentInfo` with the system, path syntax, shells, home, working directory, the spawner it
  hands out and what its programs, files and terminals can do, a `ProcessSpawner`, and open capabilities reached by
  `call`); the `process_spawner` and `spawned_process` kinds. `agentic-host.kinds.json` describes every kind and model
  for a provider in another language.
- Every model is `#[non_exhaustive]` and made with constructors and setters (`ExecStart::argv`, `ExecStart::script`,
  `EnvVar::set`, `FileStat::new`, `OpenModel::read_only`, ...). An environment variable's value is a guatiao `Secret`,
  and `ExecStart`'s and `ProgramSpec`'s `Debug` count their words instead of showing them.
- `exec::READ_NONE`, `exec::READ_ENDED` and `exec::ReadCount`, which reads and writes the read counts of both process
  kinds.
- `agentic_host::path`: path text by the rules of the system it names on any host (POSIX, or Windows drives and
  shares compared without case): `Rules::locate` under granted roots (Windows reserved names refused),
  `check_link_target` (`..` only as a leading run), `place` for judging a path against protected places, and `split`
  into parent and name. The module documents what text-only rules cannot tell.
- `agentic_host::files::{read_to_end, write_replacing, list}`: whole-file helpers over a directory handle;
  `write_replacing` takes `WriteOptions` (replace in one step, make parents; both on by default), `list` sorts by name
  and `read_to_end` wipes the buffers it leaves behind.
- Features: `contract` (the conformance suite every provider passes: `contract::{exec, files, terminal, environment}`),
  `emulate` (`ShellFiles`, files over any exec source through a POSIX shell), `spawner` (`ExecSpawner`, a process
  spawner over any exec source, with an optional terminal source and private directory) and `testing` (an in-memory
  terminal).
- `agentic-host-process`: a program's process tree, ended whole (process groups on Unix, Job Objects on Windows).
- `agentic-host-local`: the exec and files sources of the machine the host runs on.
- `agentic-host-ssh` (and `agentic-host-ssh-plugin`, the same provider as a library): a machine reached over SSH as one
  source of `host_terminal`, `host_exec` and `host_files`, over the pure-Rust `russh` client or the system's `ssh`;
  SFTP files; the agent, key files and passwords held by reference; strict, trust-on-first-use or pinned host keys;
  X11 forwarding. `Connection` is the same connection as a library: a command's output, the host's system
  (`uname -sm`), a channel to a unix socket, reverse forwards that survive a reconnect, and the key trusted at first
  contact. A host name that starts with `-` is refused.
