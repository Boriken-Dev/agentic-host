# agentic-host

An agent runs in one place and often works in another: a harness on a workstation edits files and runs builds on a
server over SSH, a phone over adb, a container or a virtual machine. agentic-host is the contract between the program
that runs the agent (the host) and whatever reaches the machine the work happens on (a provider).

## The kinds

| Kind | What it is |
| --- | --- |
| `host_exec` | start a program, stream its input and output, wait for it, signal it, end its whole tree |
| `host_files` | directory handles, positional reads and writes, stat, listing, rename, links and modes |
| `host_terminal` | a console a program runs on |
| `environment` | the place an agent works: its system, path rules, shells and home, what its parts can do, a process spawner, and capabilities of its own |
| `process_spawner` | where a harness itself is started |

Each is a [guatiao](https://github.com/Boriken-Dev/guatiao) kind: a C ABI table, so a provider is a library or a
program in any language guatiao hosts, and `agentic-host.kinds.json` describes every kind and model.

## What a source promises

A source says what it offers and what it lacks (`SourceInfo`), in words a host and a provider share: an SSH source
lacks `kill_tree`, a files source over a shell lacks `confined`. The conformance suite (feature `contract`) runs a
source and fails it when its behaviour and its description disagree, so a host can rely on the words.

## Providers

The providers [Bohío](https://github.com/Boriken-Dev/bohio) already has are offered by `agentic-host-bohio`, one feature
each, from Bohío's own code: this machine (`native`, and `local`, an `environment` over it), a machine over SSH (`ssh`), a serial console (`serial`) and a
machine served by a Bohío node (`node`, an `environment`). Bohío depends on nothing of agentic-host; its kinds and the
host kinds have the same tables, so the bridge only converts.

What Bohío has no provider for is a crate of its own: `agentic-host-adb` (an Android device), `agentic-host-container`
(Docker or Podman), `agentic-host-qemu` (a guest agent) and `agentic-host-wsl` (a distribution, Windows only). Each says
in `describe` what its transport cannot do: adb and containers end only their client, not what it started; the guest
agent streams neither input nor output; adb alone has a terminal.

## Paths

An environment's paths follow its own system, whatever the host runs on: `agentic_host::path::Rules` reads POSIX paths,
or Windows drives and shares compared without case, finds which granted root a path lies under, and says which names a
path means for judging it against places a person protects.

## Reference

- [The Rust API reference](https://boriken-dev.github.io/agentic-host/rust/): every public item of the three crates.
- Each crate's `AGENTS.md`, shipped in the package, is its API header.
