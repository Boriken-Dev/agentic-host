# `agentic-host-local` — API header

Header-file-style reference for the `agentic-host-local` crate: every public item with its signature, contract and
gotchas, so the crate can be used without reading its source. It ships inside the package and is self-contained.
Development documentation lives with the source at <https://github.com/Boriken-Dev/agentic-host>.

No Cargo features. MSRV Rust 1.89. A default build depends on `agentic-host` (re-exported as
`agentic_host_local::agentic_host`, with its `guatiao`), `agentic-host-process`, `cap-std`, `cap-fs-ext`, and `rustix`
on Unix or `windows-sys` on Windows. Version `0.0.0-alpha.0`, not published.

Imports: the crate root holds `Local`, `ID`, `LocalSettings`, `CollectGuardians`, the generated `library` (a
guatiao library entry point for `Registry::register_local`) and the re-export `agentic_host`.

`unsafe` is in `winfs.rs` and `winproc.rs` only (Windows system calls with no safe wrapper); `tests/unsafe_files.rs`
lists them with the reason and fails on any other file. Every other file is `#![forbid(unsafe_code)]`.

## The provider (`agentic_host_local::Local`)

```rust
pub const ID: &str = "local";
#[derive(Debug, Default, Provider)] pub struct Local { /* private */ }   // kinds: host_exec, host_files; config: LocalSettings
impl TryFrom<LocalSettings> for Local { type Error = ProviderError; }     // Err(BAD_VALUE) names the key that cannot work
agentic_host_local::library                                               // register_local("agentic-host-local", library); provider id "local"
```

It serves the machine the host runs on and no other. It has no terminal source, no environment and no process
spawner; the host's grants (programs, roots, environment) are decided before a request reaches it.

## Settings (`LocalSettings`)

Typed, from a guatiao value; every key optional; an unknown key is refused. `#[non_exhaustive]`: build it from
`Default` and set fields.

| Key | Default | Meaning |
| --- | --- | --- |
| `read_chunk` | `16384` | bytes of one read of a program's output; at least 1 |
| `queue_chunks` | `16` | chunks a program's pipe holds ahead of its reader (the program waits when full); at least 1 |
| `list_chunk` | `256` | entries one directory read returns at most; at least 1 |
| `wait_poll_ms` | `2` | milliseconds between looks at a program `wait` waits for; `0` looks without pause |
| `tree_scans` | `16` | process-table rereads when a tree is killed (Unix); `0` kills the group only |
| `collect_guardians` | `auto` | `auto` (when the host is process 1), `always`, `never` (Linux, Android) |
| `collect_guardians_ms` | `1000` | milliseconds between sweeps for ended guardians; at least 1 |

## `host_exec` (`ExecSource for Local`)

- `describe` offers `start`, `stdin`, `stderr`, `shell`, `cwd`, `env`, `listed`, `kill_tree`, `exit_status`,
  `signals`; lacks `x11_forward`, and on Windows `signal_names` (see Gotchas).
- `start(ExecStart)`: runs `argv` (never through a shell) or `shell` + `script` (`sh`, `bash`, `zsh`, `powershell`,
  `pwsh`, `cmd`; another kind is `BAD_VALUE`). `listed` resolves `argv[0]` on `request.path` only (an absolute name
  is taken as it is; a name with a directory part is refused as `NOT_FOUND`). A missing program or working directory
  is `NOT_FOUND`; refusal by the system is `denied: ...`; anything else `io: ...`. Environment changes apply in the
  order given, a `None` value removes. `on_host_death` is `kill` (default, also for an unknown word), `term` or
  `leave`. `reset_signals` defaults to true (Unix).
- The program runs in a tree of its own (a process group and guardian on Unix, a Job Object on Windows). Standard
  input is a pipe only with `stdin`; otherwise empty.
- `Process::read(stream, dst, wait_ms)`: `1` standard output, any other stream is standard error; bytes read, `0`
  when none came in time, `-1` when the stream has ended. Output is served from bounded queues.
- `Process::write` takes all of `data` or fails `GONE`; `close_input` ends standard input.
- `Process::wait(ms)` answers the exit without collecting it on Unix; `kill` ends the whole tree, collects the
  process and answers how it ended, the same every time; dropping the process ends the tree.
- `Process::signal(name)`: Unix delivers every word to the process group (`kill` ends the tree). Windows ends the tree
  for `terminate` and `kill`, sends a break for `interrupt` only when the host has a console, and delivers no other.
  An unknown word is `BAD_VALUE`.
- `Process::pid` is the program's process ID.

## `host_files` (`FilesSource for Local`)

- `describe` offers `read`, `write`, `confined`, `symlink`, `hard_link`, `set_times`, `atomic_replace`, `sync`; Unix
  also `set_mode` and `posix_paths`, Windows `set_readonly`; lacks `statvfs` and `list_stats`.
- `open_dir(path)` opens an absolute path of the host's own syntax as a directory handle; every name below it is
  resolved against that handle and cannot leave it (`openat2` with `RESOLVE_BENEATH` on Linux, a walk with
  `O_NOFOLLOW` elsewhere on Unix, relative `NtCreateFile` calls on Windows). A name that would leave is
  `outside_root`.
- `rename_across(from_root, from, to_root, to, overwrite)` renames between two roots opened by path; without
  `overwrite` the target is never replaced where the system has an atomic call (`renameat2` `NOREPLACE`, `renamex_np`,
  `MoveFileExW`), and only FreeBSD and filesystems that refuse the flag have a check-then-rename gap.
- Failures carry a word at the start of the message (`not_found: ...`, `exists`, `not_empty`...), as
  `agentic_host::files` defines.
- Opening a file on Unix is non-blocking and refuses anything that is not a regular file (`invalid`).
- `read_dir` entries carry no attributes (`stat` is `None`): the host asks. A name that is not text is listed
  `unnamed`.

## Errors

`ProviderError` statuses: `NOT_FOUND`, `BAD_VALUE`, `GONE` (input closed), `INTERNAL` (`io`), `UNSUPPORTED`. A files
failure's message begins with its word.

## Gotchas

- `describe` on Windows lacks `signal_names` (not a vocabulary word: it says only `hangup`, `quit`, `user1`, `user2`
  are not delivered there).
- A batch file (`.bat`, `.cmd`) is refused when started directly on Windows (`io`): run it through `cmd`.
- On Windows a program inherits its three standard streams and nothing else of the host.
- A listed program is resolved on the request's `path`, never on the environment the request sets.
- Contract tests need a host that can run `sh` (Unix) or `cmd` and `findstr` (Windows).
