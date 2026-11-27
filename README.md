# agentic-host

[![Version](https://img.shields.io/crates/v/agentic-host.svg)](https://crates.io/crates/agentic-host)
[![Rust version](https://img.shields.io/crates/msrv/agentic-host.svg)](https://crates.io/crates/agentic-host)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/agentic-host/blob/main/LICENSE)
[![Docs](https://img.shields.io/badge/docs-site-blue.svg)](https://boriken-dev.github.io/agentic-host/)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/agentic-host/test.yml)](https://github.com/Boriken-Dev/agentic-host/actions/workflows/test.yml)

**One contract for where an agent's work runs: run programs, read and write files and open terminals on this machine
or another, the same way for every host and every provider.** An agent host (a harness runner, a remote-hands
service, a node that serves a machine) uses the kinds; a provider (local, SSH, adb, a container, a guest agent)
implements them as a [guatiao](https://github.com/Boriken-Dev/guatiao) plugin in any language. See the
[documentation](https://boriken-dev.github.io/agentic-host/).

> **Status: alpha.** `0.0.0-alpha.0` is a pre-release: the API may change in any release before 1.0.

## Features

- **The kinds** (`agentic-host`): `host_exec`, `host_files`, `host_terminal`, the `environment` an agent works in and the
  `process_spawner` a harness starts through, with path rules by the system named and a conformance suite.
- **Process trees** (`agentic-host-process`): a program and everything it started, ended whole.
- **This machine** (`agentic-host-local`): the exec and files sources of the machine the host runs on.
- **Another machine over SSH** (`agentic-host-ssh`): its terminal, programs and SFTP files, with strict, trust-on-first-use or pinned host keys.

## Installation

```toml
[dependencies]
agentic-host = { git = "https://github.com/Boriken-Dev/agentic-host" }
agentic-host-local = { git = "https://github.com/Boriken-Dev/agentic-host" }
```

Each crate's README lists its features.

## Quick start

See [`crates/agentic-host/README.md`](https://github.com/Boriken-Dev/agentic-host/blob/main/crates/agentic-host/README.md)
for the contract and [`crates/agentic-host-local/README.md`](https://github.com/Boriken-Dev/agentic-host/blob/main/crates/agentic-host-local/README.md)
for a provider.

## API overview

| Crate | Purpose |
| --- | --- |
| [`agentic-host`](https://github.com/Boriken-Dev/agentic-host/tree/main/crates/agentic-host) | the kinds, models, vocabularies, path rules and the conformance suite |
| [`agentic-host-process`](https://github.com/Boriken-Dev/agentic-host/tree/main/crates/agentic-host-process) | process trees ended whole, with no dependency on the kinds |
| [`agentic-host-local`](https://github.com/Boriken-Dev/agentic-host/tree/main/crates/agentic-host-local) | the local exec and files providers |
| [`agentic-host-ssh`](https://github.com/Boriken-Dev/agentic-host/tree/main/crates/agentic-host-ssh) | the `ssh` provider (terminal, exec, files) and its `Connection` |

## Development

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
```

### Releasing

Nothing is published yet. A release is a `v*` tag, pushed only with the maintainer's go-ahead for that release.

## License

[MPL-2.0](https://github.com/Boriken-Dev/agentic-host/blob/main/LICENSE). Contributors sign the
[CLA](https://github.com/Boriken-Dev/agentic-host/blob/main/CLA.md) once.
