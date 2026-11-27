# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- `agentic-host`: the guatiao kinds of where an agent's work runs. `host_exec` (`ExecSource`, `Process`: programs with
  streamed standard input, output and error, exit status, signals and tree kill), `host_files` (`FilesSource`,
  `Directory`, `File`, `DirReader`: directory handles, positional reads and writes, stat, rename, links, modes) and
  `host_terminal` (`TerminalSource`, `Terminal`), each source saying what it offers and lacks in `SourceInfo`; the
  `environment` kind (`EnvironmentInfo` with the system, path syntax, shells, home, working directory and what its
  programs, files and terminals can do, a `ProcessSpawner`, and open capabilities reached by `call`); the
  `process_spawner` and `spawned_process` kinds. `agentic-host.kinds.json` describes every kind and model for a
  provider in another language.
- `agentic_host::path`: path text by the rules of the system it names on any host (POSIX, or Windows drives and
  shares compared without case): `Rules::locate` under granted roots, `check_link_target`, and `place` for judging a
  path against protected places.
- `agentic_host::files::{read_to_end, write_replacing, list}`: whole-file helpers over a directory handle.
- Features: `contract` (the conformance suite every provider passes: `contract::{exec, files, terminal}`), `emulate`
  (`ShellFiles`, files over any exec source through a POSIX shell), `spawner` (`ExecSpawner`, a process spawner over
  any exec source, with an optional terminal source and private directory) and `testing` (an in-memory terminal).
- `agentic-host-process`: a program's process tree, ended whole (process groups on Unix, Job Objects on Windows).
- `agentic-host-local`: the exec and files sources of the machine the host runs on.
