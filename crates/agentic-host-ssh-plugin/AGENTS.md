# `agentic-host-ssh-plugin` — API header

A `cdylib` and nothing else: no Rust API. It exports guatiao's entry symbol and declares the whole `ssh` provider
(`agentic_host_ssh::Ssh`: its terminal, exec and files kinds); a host that maps the file offers provider `ssh` (settings:
`crates/agentic-host-ssh/AGENTS.md`).

- Library id `agentic-host-ssh-plugin`, version the workspace's. Provider id `ssh`.
- A library has its own copy of `tracing`, with no subscriber: the `non-default:` lines of its sources are logged only when the
  provider is linked into the host program.
- Not the workspace's lints: the entry symbols are `no_mangle`, so the crate holds the `unsafe` code guatiao's `providers!` macro
  generates (guatiao's, not this repository's). Nothing depends on this crate except tests that load it.
