// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

#![doc = include_str!("../README.md")]
#![deny(unsafe_code)]
#![cfg_attr(docsrs, feature(doc_cfg))]

extern crate alloc;

mod exec;
mod files;
mod fs;
mod settings;
mod spawn;
#[cfg(windows)]
#[allow(unsafe_code)]
mod winfs;
#[cfg_attr(
    not(windows),
    allow(
        dead_code,
        reason = "the byte layouts are `winfs`'s and are tested on every platform"
    )
)]
mod winfs_layout;
#[cfg(windows)]
#[allow(unsafe_code)]
mod winproc;

use agentic_host::guatiao::Provider;
use agentic_host::guatiao::library::ProviderError;
use agentic_host::{ExecSource, FilesSource};

pub use agentic_host;
pub use settings::{CollectGuardians, LocalSettings};

/// The id of the provider.
pub const ID: &str = "local";

/// The host's own programs and files, offered through the `host_exec` and `host_files` kinds.
///
/// Programs start in a tree that is always ended; files are reached through directory handles that no name can leave.
#[derive(Debug, Default, Provider)]
#[provider(
    ExecSource,
    FilesSource,
    id = "local",
    name = "local",
    crate = ::agentic_host::guatiao,
    config = LocalSettings
)]
pub struct Local {
    settings: LocalSettings,
}

impl TryFrom<LocalSettings> for Local {
    type Error = ProviderError;

    fn try_from(settings: LocalSettings) -> Result<Self, Self::Error> {
        settings.check()?;
        collect_guardians(&settings)?;
        Ok(Self { settings })
    }
}

impl Local {
    /// Entries one read of a listing returns at most.
    pub(crate) fn list_chunk(&self) -> u64 {
        self.settings.list_chunk
    }
}

/// Starts the sweep that collects the guardians this process adopts, when the settings ask for it.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn collect_guardians(settings: &LocalSettings) -> Result<(), ProviderError> {
    use agentic_host::guatiao::Status;

    let collect = match settings.collect_guardians {
        CollectGuardians::Always => true,
        CollectGuardians::Auto => std::process::id() == 1,
        CollectGuardians::Never => false,
    };
    if collect {
        agentic_host_process::collect_adopted_guardians(core::time::Duration::from_millis(
            settings.collect_guardians_ms,
        ))
        .map_err(|_| {
            ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                "the thread that collects ended guardians did not start",
            )
        })?;
    }
    Ok(())
}

/// Guardians are made and adopted on Linux and Android only.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn collect_guardians(_settings: &LocalSettings) -> Result<(), ProviderError> {
    Ok(())
}

agentic_host::guatiao::local_providers!(
    id = "agentic-host-local",
    version = env!("CARGO_PKG_VERSION"),
    providers = [Local]
);
