# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- `ShellFilesSettings::hard_links` (default `true`) and `AdbSettings::hard_links` (default `false`): the `adb` provider's
  files now lack `hard_link`, which an unrooted Android's shell may not make, unless the setting turns it on.
- `Terminal::send_break`, `line`, `set_line` and `ending` (generation 2, each with a default, so an implementor changes
  nothing), the models `LineModel` and `Ending`, the word `terminal::LINE` and `vocab::ending`, as Bohío's terminals have
  them. `agentic-host-bohio`'s bridge forwards all four; the `node` provider's terminals carry them and the node's
  notices, and offer `break` and `line` when the node's default terminal source does. A local program's terminal
  (`ChildTerminal`, which the adb, container and WSL providers use) says `closed` after `kill`. The terminal suite checks
  that a Break and a line are offered or answer `unsupported`, and that a terminal that goes on has no ending. No earlier
  slot moved: each kind's floor hash and earlier generations are what they were.
- `EnvVar::name` is marked as what names a variable in a list (`x-identity` in its schema), so a form's redacted copy of
  `env` takes each value back to the variable of that name.
- `agentic_host::ask`: the `host_asker` and `host_asked` object kinds and the models `Question` and `Identity`, by which a
  terminal source asks whoever opens a terminal. `TerminalSource::open_asking` (generation 1; by default `open`) takes
  the asker, `Terminal::notices` (generation 1; by default none) says what a person should be told, with the model
  `Notice`; the words `terminal::ASKS`, `vocab::ask` and `vocab::severity`. `agentic-host-bohio`'s bridge forwards both to
  Bohío's sources: `who()` reaches them as the host says it, and each question reaches the host cleaned. No earlier slot
  moved: each kind's floor hash is what it was.
- `ProcessSpawner`, `SpawnedProcess`, `Process`, `Terminal` and `File` are guatiao wrapper kinds. **Source change for an
  implementor:** beside `impl Process for X`, write `impl ProcessOffers for X {}` (the same for each of the five), or
  implement `ProcessWrapper` when the calls pass on to another of the kind.
- A container image with no `sh`, run guarded, says so on standard error in one line that names the setting `guard`.
- `agentic_host::environment::Approval { client, allow, command }` and `EnvironmentInfo::approval`: what a waiting environment
  needs from its operator as data. `agentic-host-bohio`'s `bohio` environment fills it with the id the node sees for the
  client's key, the permissions it needs (`info`, `fs.read`, `fs.write`, `exec`, `shell`) and the exact `bohio peer approve`
  command, and builds `detail` from them; a test runs that command on a real node and the environment becomes ready.
- `ExecStart::cgroup` (absent `false`): a program starts in a cgroup of its own that ends with its tree (Linux, cgroup v2), as Bohío's `ExecStart` has it; a source that cannot ignores it.
- `agentic_host::composed::Composed` (feature `spawner`): an `Environment` made of an exec source, a files source and a terminal
  source, with a spawner over the programs; the facts of the machine are given, the parts are described as the sources
  describe themselves, and one that is not available is left out. `agentic-host-bohio`'s `local` provider (feature `local`,
  `Local`, `LocalSettings`) is this over `native`: the computer the host runs on, with its system, path syntax, shells, home
  and working directory read as they are, run through the environment suite on Linux and Windows.
- `agentic-host-adb`, `agentic-host-container`, `agentic-host-qemu` and `agentic-host-wsl`: the providers Bohío has none of, one
  crate each, on the host kinds. An Android device over `adb` (programs, files, and terminals on `adb shell -tt`), a
  running Docker or Podman container (programs and files through `exec`), a QEMU guest through its guest agent (programs
  and files over `guest-exec`; no streamed input or output, said in `describe`) and a WSL distribution through
  `wsl.exe` (programs and files; Windows only, with `path::unc` and `path::posix_of` for the `\wsl.localhost\` names). Each
  says in `describe` what its transport lacks, and the suites hold it to that.
- `agentic-host-child`: a program started on this machine as a `host_exec` process or `host_terminal` session in a tree
  that is ended whole (`Child`), the client-driven sources the first three of those providers are built from (`Client`,
  `CliExec`, `CliTerminal`) and the POSIX words of a request (`posix::Invocation`).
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
- `agentic-host-bohio`: Bohío's providers on the host kinds, one feature each, from Bohío's own code by git revision:
  `native` (this machine: programs in a tree that is always ended, confined files, a pseudo-terminal), `ssh` (programs,
  SFTP files and terminals over russh or the system's `ssh`), `serial` (a console on a serial line) and `node` (a machine
  served by a Bohío node, as an `environment` with a spawner, over its authenticated link). `ExecBridge`, `FilesBridge`
  and `TerminalBridge` turn any Bohío exec, files or terminal source into the host kind. A test holds the `bohio_*` and
  `host_*` table hashes, model schemas and shared words equal.

### Changed

- `bohio` at 54a72a85 and `guatiao` at 7dd8d3e2; `cabuya`, `coqui-peer` and `coqui-transport` stay where they were.
- `agentic-host-bohio`: as Bohío's now does, the `ssh` provider takes `connect_to` (`HOST:PORT` to connect to in place
  of `host` and `port`, under whose names the host's key is still checked) and reads `known_hosts` as OpenSSH does.
- `bohio` at e7e3f820, `guatiao` at 0f8ef9ac, `cabuya` at 3a14c251, `coqui-peer` at 02f191f3 and `coqui-transport` at
  294c3784. A `cabuya` link of this set was not tried against the one before: move both ends together. Bohío's client,
  which `agentic-host-bohio` offers again as `node::bohio_client`, dials `cabuya::address` addresses now
  (`dial::Address`, `dial::Opening`, `Error::Unreached`).
- **Breaking:** `agentic-host-bohio`: the `node` provider refuses a `serial://` or `stdio://` endpoint when it is built,
  where it opened either before. One opens a device of this machine and the other starts a program, and the settings may
  come from somebody else.
- `agentic-host-bohio`: a node's name is resolved each time it is dialed, not when the provider is built, and each of its
  addresses is tried: a provider is built for a name that does not resolve and describes it as `Down`.
- `bohio` at 4687d436, `guatiao` at 66e2cbd9, `cabuya` at 8ae5fbe8, `coqui-transport` at c8b38297 and `coqui-peer` at
  9e9f2066: one set, one copy of each library in a build, with no `[patch.crates-io]` line for `coqui-peer`. cabuya no longer
  polls a link that is idle.
- `agentic-host-bohio`: every setting of the `ssh` and `serial` providers has a title for a form, and those a person seldom
  changes (times, limits, the DTR and RTS lines) are marked advanced. No key, default or table hash changed.
- `agentic-host-process`: a program's guardian (Unix) ends once no process of the program's group is left, not only with
  the host: a host that lives on kept one process for every program that had ended by itself, each holding a copy of the
  memory the host wrote since. What a program leaves behind in its group is guarded as before.
- `NodeSettings::unpinned` is described as what it is: a setting off its default (a pin is required by default) that accepts whatever key the node proves and is logged as `non-default:`. The behaviour is unchanged.
- `bohio`, `guatiao`, `cabuya`, `coqui-peer` and `coqui-transport` at their current revisions. Bohío names rsync's rolling checksum `rolling` and its transfer profile `small-host`.
- `bohio` at 25c7ff51, `cabuya` at 75a62bcd and `guatiao` at db837c57: a TCP forward through a node keeps the end of a reply that both sides closed in order, credit for what a stream has read goes back by half windows, and ended streams make room for new ones; a node and a provider program built on different guatiao wires refuse each other when they connect. A test forwards 1 MiB replies 200 times, one at a time and 8 at once, and compares them by hash.

### Fixed

- `agentic-host-bohio`: a file handle of the `node` provider reads and writes over one stream while it goes on where its last
  call ended. Each opened its own, so writing 100 MB in 64 KiB pieces was 1,600 streams and reading it 800, past the
  node's 600 in a minute. `write_at` still answers once the node says the bytes are in the file, and a read or write
  elsewhere in the file is a stream of its own as before. `NodeSettings::kept_streams` (default `8`) is the most handles that
  keep a stream open, and `0` keeps none; they are closed when the link or the node has no room for another stream. Bytes on
  their way on an open stream (1 MiB by default) go stale after another writer's change, as those of `read_ahead` do;
  `read_ahead = 0` asks for each read anew. A read past the bytes held is short only at the end of the file.
- `agentic-host-bohio`: the `node` provider describes programs, files, terminals and the spawner when this peer's grant reaches
  them, asked at every `describe`; a peer with `info` alone was told all of them were there. A part that is not described
  refuses as `denied`, with status `UNSUPPORTED` and the permission the grant lacks.
- `agentic-host-bohio`: the `node` provider dials a node again whichever call comes first after the node was restarted. A program,
  a directory, a terminal or a `call` asked for before `describe` waited for ever, holding every later call on that
  environment.
- `agentic-host-container`: a program started with `docker exec` or `podman exec` no longer goes on in the container when
  its client is ended. It starts through a small `sh` guard that keeps its group's id: a cancel, a time limit, a drop,
  `kill`, `signal` and `kill_tree` reach the program and what it started, `pid` answers its id in the container, and a host
  that dies (SIGKILL included) has the group ended within seconds by a keeper holding a pipe. `describe` now offers
  `signals` and `kill_tree`; the program's streams, status and (absent) terminal are as they were, and a program a signal ended
  still ends 128 plus the signal. Needs `sh` and a writable `state_dir` (`/tmp`) in the container, and `setsid` only where the engine
  does not start a command as a group's leader; where `state_dir` cannot be written the program does not run, and the
  start ends 126 with a line on standard error naming the setting. `guard = false` runs programs as before. `ContainerSettings` gains `guard`,
  `state_dir` and `inside_wait`. What a host killed earlier left running is not looked for.
- `agentic-host-child`: `Guard`, `CliExec::guarded` and `Client::{guard, exec_command_behind, inside_command}` (the
  client's way to end what it started on its machine); `Client` implementors have defaults for the new methods.
- `agentic-host-bohio`: a test (`tests/slots.rs`) reads the slots of Bohío's exec, files and terminal kinds as pinned and fails,
  naming the adapter and the slot, for one `src/adapt.rs` does not forward.
- `agentic-host-bohio`: a program, terminal or file stream the link or the node had no room for was told as `denied` ('the peer's grant lacks what this needs', for a node that was over a limit) or as the link being down (for a link that held as many streams as it allows), and the link was made again. It is now asked for again for `open_retry` (default `10s`) and, when no room comes, told as `BUSY` with "no room for another stream". Only those two refusals are told apart and tried again: a refusal for a grant is `denied` at once. A link that has `NoProgress` is no longer taken for a lost one, and after a stream that opened it is told "the node did not answer" (not `BUSY`, since nobody knows whether it ran) and never asked for again, since a program may already run.
- `agentic-host-process`: a signal sent to a program's group (`signal_group`, a terminal's `Ctrl-C`) ended the guardian
  too, so a program that handles the signal ran on without one and outlived a killed host. A guardian blocks every signal.
