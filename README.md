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
- **Bohío's providers** (`agentic-host-bohio`, one feature each): this machine (`native`, and `local`, which composes it into an `environment`), another machine over SSH
  (`ssh`: programs, SFTP files, terminals), a serial console (`serial`) and a machine served by a Bohío node (`node`, an
  `environment`), all from [Bohío](https://github.com/Boriken-Dev/bohio)'s own code.
- **Providers for what Bohío lacks**, one crate each: an Android device over adb (`agentic-host-adb`), a running
  Docker or Podman container (`agentic-host-container`), a QEMU guest through its guest agent (`agentic-host-qemu`) and
  a WSL distribution (`agentic-host-wsl`, Windows only). `agentic-host-child` is what adb, container and wsl share:
  a local client program as a process, with its tree ended whole.

## Installation

```toml
[dependencies]
agentic-host = { git = "https://github.com/Boriken-Dev/agentic-host" }
agentic-host-bohio = { git = "https://github.com/Boriken-Dev/agentic-host", features = ["native"] }
```

Each crate's README lists its features.

## Quick start

See [`crates/agentic-host/README.md`](https://github.com/Boriken-Dev/agentic-host/blob/main/crates/agentic-host/README.md)
for the contract and [`crates/agentic-host-bohio/README.md`](https://github.com/Boriken-Dev/agentic-host/blob/main/crates/agentic-host-bohio/README.md)
for a provider.

## API overview

| Crate | Purpose |
| --- | --- |
| [`agentic-host`](https://github.com/Boriken-Dev/agentic-host/tree/main/crates/agentic-host) | the kinds, models, vocabularies, path rules and the conformance suite |
| [`agentic-host-process`](https://github.com/Boriken-Dev/agentic-host/tree/main/crates/agentic-host-process) | process trees ended whole, with no dependency on the kinds |
| [`agentic-host-bohio`](https://github.com/Boriken-Dev/agentic-host/tree/main/crates/agentic-host-bohio) | Bohío's providers on the host kinds: `native`, `ssh`, `serial`, `node` |
| [`agentic-host-child`](https://github.com/Boriken-Dev/agentic-host/tree/main/crates/agentic-host-child) | a local client program as a `host_exec` process or a `host_terminal` session, the POSIX words of a request |
| [`agentic-host-adb`](https://github.com/Boriken-Dev/agentic-host/tree/main/crates/agentic-host-adb) | an Android device over adb: programs, files, terminals |
| [`agentic-host-container`](https://github.com/Boriken-Dev/agentic-host/tree/main/crates/agentic-host-container) | a running Docker or Podman container: programs, files |
| [`agentic-host-qemu`](https://github.com/Boriken-Dev/agentic-host/tree/main/crates/agentic-host-qemu) | a QEMU guest through its guest agent: programs, files |
| [`agentic-host-wsl`](https://github.com/Boriken-Dev/agentic-host/tree/main/crates/agentic-host-wsl) | a WSL distribution through `wsl.exe` (Windows only): programs, files |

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
