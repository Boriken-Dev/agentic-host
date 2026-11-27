# agentic-host-ssh

An [agentic-host](https://github.com/Boriken-Dev/agentic-host) provider: a machine reached over SSH, with nothing installed on it.
Its terminal (`host_terminal`), its processes (`host_exec`) and, with SFTP, its files (`host_files`) are one source with one connection;
`Connection` is the same connection as a library (a command's output, the host's system, a channel to a unix socket, reverse forwards).
Host keys are strict, trust-on-first-use or pinned; logins use the agent, a key file or a password held by reference; the pure-Rust client
(`russh`) or the system's `ssh` program can speak. `AGENTS.md` lists every setting.

Licence MPL-2.0.
