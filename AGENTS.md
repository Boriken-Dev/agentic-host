# agentic-host — repository orientation

| Shipped header | Covers |
| --- | --- |
| [`crates/agentic-host/AGENTS.md`](crates/agentic-host/AGENTS.md) | the kinds, models, vocabularies, paths and the feature modules |
| [`crates/agentic-host-process/AGENTS.md`](crates/agentic-host-process/AGENTS.md) | process trees |
| [`crates/agentic-host-local/AGENTS.md`](crates/agentic-host-local/AGENTS.md) | the local providers |
| [`crates/agentic-host-ssh/AGENTS.md`](crates/agentic-host-ssh/AGENTS.md) | the `ssh` provider and `Connection`, its settings and gotchas |
| [`crates/agentic-host-ssh-plugin/AGENTS.md`](crates/agentic-host-ssh-plugin/AGENTS.md) | the `ssh` provider as a library a host maps |

## Layout

| Path | Responsibility |
| --- | --- |
| `crates/agentic-host/` | the contract: guatiao kinds and models, `path`, and the `contract`, `emulate`, `spawner`, `testing` features; `agentic-host.kinds.json` |
| `crates/agentic-host-process/` | ending a process tree whole; depends on no crate of the family |
| `crates/agentic-host-local/` | exec and files of the machine the host runs on, as guatiao providers |
| `crates/agentic-host-ssh/` | terminal, exec and files of a machine reached over SSH (russh or the system's `ssh`, SFTP), and `Connection` as a library |
| `crates/agentic-host-ssh-plugin/` | the `ssh` provider as a `cdylib` |
| `docs/`, `mkdocs.yml` | the narrative site; the Rust reference is published under `/rust/` |

## Commands

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
GUATIAO_WRITE_HEADER=1 cargo test -p agentic-host --test kinds   # after a change to a kind, with the pinned hashes
```

## Rules

- The contract crate stays small: guatiao only, no providers, no async runtime. A provider is a crate of its own.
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
