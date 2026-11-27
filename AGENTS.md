# agentic-host — repository orientation

| Shipped header | Covers |
| --- | --- |
| [`crates/agentic-host/AGENTS.md`](crates/agentic-host/AGENTS.md) | the kinds, models, vocabularies, paths and the feature modules |
| [`crates/agentic-host-process/AGENTS.md`](crates/agentic-host-process/AGENTS.md) | process trees |
| [`crates/agentic-host-bohio/AGENTS.md`](crates/agentic-host-bohio/AGENTS.md) | Bohío's providers on the host kinds: `native`, `ssh`, `serial`, `node`, the adapters and their settings |

## Layout

| Path | Responsibility |
| --- | --- |
| `crates/agentic-host/` | the contract: guatiao kinds and models, `path`, and the `contract`, `emulate`, `spawner`, `testing` features; `agentic-host.kinds.json` |
| `crates/agentic-host-process/` | ending a process tree whole; depends on no crate of the family |
| `crates/agentic-host-bohio/` | Bohío's providers (this machine, SSH, a serial console, a Bohío node) on the host kinds, one feature each; depends on Bohío by git revision, never the other way |
| `docs/`, `mkdocs.yml` | the narrative site; the Rust reference is published under `/rust/` |

## Commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
GUATIAO_WRITE_HEADER=1 cargo test -p agentic-host --test kinds   # after a change to a kind, with the pinned hashes
```

The bridge's tests against real servers skip unless the server is there: a private `sshd` (Linux, or WSL on Windows),
`socat` for the serial line, and a `bohio` program for the node, named by `AGENTIC_HOST_TEST_BOHIO` (built from the
pinned Bohío revision: `cargo install --git https://github.com/Boriken-Dev/bohio --rev REV --no-default-features
--features cli --locked --root DIR bohio`). `AGENTIC_HOST_TEST_REQUIRE_SSHD=1` and `AGENTIC_HOST_TEST_REQUIRE_BOHIO=1`
make a missing one a failure.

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
