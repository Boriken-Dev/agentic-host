// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The local provider's settings: every bound has a default and no floor but the value that cannot work.

#![forbid(unsafe_code)]

use agentic_host::guatiao::library::ProviderError;
use agentic_host::guatiao::{FromValue, Schema, Status, ToValue};

/// Whether the host collects the guardians it adopts (see [`LocalSettings::collect_guardians`]).
#[derive(ToValue, FromValue, Schema, Debug, Clone, Copy, Default, PartialEq, Eq)]
#[map(crate = ::agentic_host::guatiao, rename_all = "snake_case")]
#[non_exhaustive]
pub enum CollectGuardians {
    /// Collect when this host is process 1.
    #[default]
    Auto,
    /// Collect whatever this host's process id is.
    Always,
    /// Never collect.
    Never,
}

/// How the local provider behaves. Every key is optional.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::agentic_host::guatiao)]
#[non_exhaustive]
pub struct LocalSettings {
    /// Bytes of one read of a program's output. At least 1: a read of no bytes never sees any output. Default `16384`.
    #[map(default = 16_384)]
    pub read_chunk: u64,
    /// Chunks of output a program's pipe holds ahead of the reader; its reader waits when they are full, so nothing
    /// buffers without bound. At least 1: output would have nowhere to wait. Default `16`.
    #[map(default = 16)]
    pub queue_chunks: u64,
    /// Directory entries one read of a listing returns at most. At least 1: a listing would never return an entry.
    /// Default `256`.
    #[map(default = 256)]
    pub list_chunk: u64,
    /// Milliseconds between two looks at a program that `wait` is waiting for. `0` looks without pause. Default `2`.
    #[map(default = 2)]
    pub wait_poll_ms: u64,
    /// How many times the process table is read again when a program's tree is killed, to find processes a stopped
    /// parent had just started (Unix). Each round finds the children of the last round's, so this is the depth of a
    /// chain of forks caught in one stop, not a limit on the tree's size; a deeper chain is ended by the process
    /// group's own kill. `0` kills the process group only. Default `16`.
    #[map(default = 16)]
    pub tree_scans: u64,
    /// Whether the host collects the guardians it adopts when its programs end (Linux and Android). The host is their
    /// parent only where it is process 1, a container's entrypoint, or a child subreaper, and there each ended
    /// program would leave one as a zombie for good. `auto` collects when the host is process 1, `always` and
    /// `never` decide whatever its id is. Only guardians are collected: a program's own orphans still need an init.
    /// Default `auto`.
    #[map(default)]
    pub collect_guardians: CollectGuardians,
    /// Milliseconds between two sweeps for ended guardians, when they are collected. At least 1. Default `1000`.
    #[map(default = 1_000)]
    pub collect_guardians_ms: u64,
}

impl Default for LocalSettings {
    fn default() -> Self {
        Self {
            read_chunk: 16_384,
            queue_chunks: 16,
            list_chunk: 256,
            wait_poll_ms: 2,
            tree_scans: 16,
            collect_guardians: CollectGuardians::Auto,
            collect_guardians_ms: 1_000,
        }
    }
}

impl LocalSettings {
    /// An error naming the key when a value cannot work.
    pub(crate) fn check(&self) -> Result<(), ProviderError> {
        let refuse = |message: &str| ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, message);
        if self.read_chunk == 0 {
            return Err(refuse(
                "read_chunk is 0: a read of no bytes never sees any output",
            ));
        }
        if self.queue_chunks == 0 {
            return Err(refuse("queue_chunks is 0: output has nowhere to wait"));
        }
        if self.list_chunk == 0 {
            return Err(refuse("list_chunk is 0: a listing never returns an entry"));
        }
        if self.collect_guardians_ms == 0 {
            return Err(refuse(
                "collect_guardians_ms is 0: the sweep would never rest",
            ));
        }
        Ok(())
    }
}
