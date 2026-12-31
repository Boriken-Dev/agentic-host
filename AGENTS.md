# agentic-host — repository orientation

| Shipped header | Covers |
| --- | --- |
| [`crates/agentic-host/AGENTS.md`](crates/agentic-host/AGENTS.md) | the kinds, models, vocabularies, paths and the feature modules |
| [`crates/agentic-host-process/AGENTS.md`](crates/agentic-host-process/AGENTS.md) | process trees |
| [`crates/agentic-host-bohio/AGENTS.md`](crates/agentic-host-bohio/AGENTS.md) | Bohío's providers on the host kinds: `native`, `local`, `ssh`, `serial`, `node`, the adapters and their settings |
| [`crates/agentic-host-child/AGENTS.md`](crates/agentic-host-child/AGENTS.md) | a local client program as a process or terminal, `Client`/`CliExec`, POSIX request words |
| [`crates/agentic-host-adb/AGENTS.md`](crates/agentic-host-adb/AGENTS.md) | an Android device over adb |
| [`crates/agentic-host-container/AGENTS.md`](crates/agentic-host-container/AGENTS.md) | a Docker or Podman container |
| [`crates/agentic-host-qemu/AGENTS.md`](crates/agentic-host-qemu/AGENTS.md) | a QEMU guest through its guest agent |
| [`crates/agentic-host-wsl/AGENTS.md`](crates/agentic-host-wsl/AGENTS.md) | a WSL distribution through `wsl.exe` (Windows only) |

## Layout

| Path | Responsibility |
| --- | --- |
| `crates/agentic-host/` | the contract: guatiao kinds and models, `path`, and the `contract`, `emulate`, `spawner`, `testing` features; `agentic-host.kinds.json` |
| `crates/agentic-host-process/` | ending a process tree whole; depends on no crate of the family |
| `crates/agentic-host-bohio/` | Bohío's providers (this machine, SSH, a serial console, a Bohío node) on the host kinds, one feature each; depends on Bohío by git revision, never the other way |
| `crates/agentic-host-child/` | a local client program as a `host_exec` process or `host_terminal` session; the POSIX words of a request; depends on the contract and `agentic-host-process` |
| `crates/agentic-host-{adb,container,qemu,wsl}/` | the providers Bohío has none of, one crate each, on the host kinds; the first, second and last drive a command-line client through `agentic-host-child`, the third speaks the guest agent's protocol; `wsl` builds only on Windows |
| `docs/`, `mkdocs.yml` | the narrative site; the Rust reference is published under `/rust/` |

## Commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
GUATIAO_WRITE_HEADER=1 cargo test -p agentic-host --test kinds   # after a change to a kind, with the pinned hashes
```

`agentic-host-process`'s guardian tests kill hosts at every step of a start, 200 for each of two tests;
`AGENTIC_HOST_TEST_GUARD_KILLS=5000` kills that many. They read the process table with `ps`.

Each provider's tests run the suites against a stand-in of its client (a script) and, where the real target is named, against it:
`AGENTIC_HOST_TEST_ADB_SERIAL` (a device or Waydroid, never a phone; `AGENTIC_HOST_TEST_ADB`), `AGENTIC_HOST_TEST_CONTAINER`
(a throwaway container; `AGENTIC_HOST_TEST_ENGINE`), `qemu-ga` (started on a private socket when installed;
`AGENTIC_HOST_TEST_QEMU_GA`) and `AGENTIC_HOST_TEST_WSL_DISTRO` (a distribution, Windows). Each has a
`AGENTIC_HOST_TEST_REQUIRE_...` that makes a missing target a failure. Waydroid's adb answers only from inside WSL.

The bridge's tests against real servers skip unless the server is there: a private `sshd` (Linux, or WSL on Windows),
`socat` for the serial line, and a `bohio` program for the node, named by `AGENTIC_HOST_TEST_BOHIO` (built from the
pinned Bohío revision: `cargo install --git https://github.com/Boriken-Dev/bohio --rev REV --no-default-features
--features cli --locked --root DIR bohio`; those tests are ignored, `-- --ignored` runs them).
`AGENTIC_HOST_TEST_REQUIRE_SSHD=1` makes a missing `sshd` a failure.

## Rules

- The contract crate stays small: guatiao only, no providers, no async runtime. A provider is a crate of its own.
- What Bohío already provides is offered through `agentic-host-bohio`, never copied here. The bridge depends on Bohío by
  git revision; Bohío depends on nothing of this repository. The `bohio_*` and `host_*` kinds keep equal table hashes.
- Every method blocks and takes `&self`; an async facade, if any, sits on top in the consumer.
- A kind grows only by appending defaulted methods; a table hash moves only in a commit meant to break providers.
- Every bound is a setting with a default and no floor; settings are typed guatiao models.
- A source says what it offers and lacks, and the conformance suite holds it to that; a provider's tests run the suite.
- `unsafe` lives only in the files a test lists; every other module forbids it.
- Comments describe the code as it is and name nothing outside this repository. Files are LF.
- MSRV 1.89; MPL-2.0; contributors sign `CLA.md`.

## CI and release

`test.yml` runs on dispatch and on a `ci-*` tag (fmt, clippy, tests and docs on Linux, Windows and macOS, stable and
1.89). `docs.yml` builds the site strictly and deploys Pages. `release.yml` gates a source release on both. Pushing a
`v*` tag needs the maintainer's go-ahead for that release.
