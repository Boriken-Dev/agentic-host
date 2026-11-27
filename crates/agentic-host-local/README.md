# agentic-host-local

[![Version](https://img.shields.io/crates/v/agentic-host-local.svg)](https://crates.io/crates/agentic-host-local)
[![Rust version](https://img.shields.io/crates/msrv/agentic-host-local.svg)](https://crates.io/crates/agentic-host-local)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/agentic-host/blob/main/LICENSE)
[![Docs](https://img.shields.io/docsrs/agentic-host-local)](https://docs.rs/agentic-host-local)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/agentic-host/test.yaml)](https://github.com/Boriken-Dev/agentic-host/actions/workflows/test.yaml)

The machine a host runs on, as a source of the `agentic-host` kinds: an exec source whose **programs start in a tree
that is always ended** (and ended with the host), and a files source whose **names cannot leave the directory they
are resolved against**. It is a guatiao provider, `local`, with typed settings; every bound is a setting with a
default. See the [kinds](https://docs.rs/agentic-host).

## Features

- `host_exec`: programs from an argument vector or a shell script (`sh`, `bash`, `zsh`, `powershell`, `pwsh`,
  `cmd`), with standard input, standard output and error apart, a working directory, an ordered environment, a listed
  program found on the host's own `PATH`, signals by name and the exit status. Output is served through bounded
  queues, so a slow reader holds the program back instead of the host's memory.
- `host_files`: directory handles over the host's file system, with symbolic and hard links, times, permission bits
  (Unix) or the read-only attribute (Windows), an atomic replace and flushing to the medium.
- `describe` says what it offers and lacks (`kill_tree`, `confined`, `posix_paths` only where true).
- Not here: a terminal source, grants, roots policy, any wire protocol, display forwarding.

## Installation

```sh
cargo add agentic-host-local
```

No Cargo features.

## Quick start

Register the provider and build a source from a configuration the schema checks:

```rust
use agentic_host_local::agentic_host::guatiao::library::Registry;
use agentic_host_local::agentic_host::guatiao::ToValue;
use agentic_host_local::agentic_host::{ExecSource, FilesSource};
use agentic_host_local::LocalSettings;

let mut registry = Registry::new("my-host", "0");
registry.register_local("agentic-host-local", agentic_host_local::library)?;

let config = LocalSettings::default().to_value()?;
let exec = registry
    .offer::<dyn ExecSource>("local")
    .ok_or("the local provider offers no exec source")??
    .instantiate(&config)?;
assert!(exec.describe()?.available);

let files = registry
    .offer::<dyn FilesSource>("local")
    .ok_or("the local provider offers no files source")??
    .instantiate(&config)?;
assert!(files.describe()?.offers.iter().any(|word| word == "confined"));
# Ok::<(), Box<dyn std::error::Error>>(())
```

## API overview

| Item | What |
| --- | --- |
| `Local` | the provider: `ExecSource` and `FilesSource` for this machine |
| `LocalSettings`, `CollectGuardians` | its typed settings |
| `library` | the guatiao library entry point for `Registry::register_local` |
| `ID` | the provider id, `local` |

## Development

```sh
cargo fmt --all --check
cargo clippy -p agentic-host-local --all-targets --all-features -- -D warnings
cargo test -p agentic-host-local --all-features
cargo check -p agentic-host-local --target aarch64-linux-android
```

The tests run the `agentic_host::contract` suites against the provider in a temporary directory, with no network.
On Unix the files suite also runs over `agentic_host::emulate::ShellFiles` built on this exec source.

### Releasing

Not published: the crate is released with the family it belongs to.

## License

[MPL-2.0](https://github.com/Boriken-Dev/agentic-host/blob/main/LICENSE)
