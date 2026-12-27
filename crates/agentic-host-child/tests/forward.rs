// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `forward_kinds!` hands the provider's terminal source what it was given, the asker too.

#![forbid(unsafe_code)]

use std::sync::Arc;

use agentic_host::ask::Nobody;
use agentic_host::guatiao::library::{Object, ProviderError};
use agentic_host::model::{ExecStart, SourceInfo, TerminalOpen};
use agentic_host::{Asker, Directory, ExecSource, FilesSource, Process, Terminal, TerminalSource};

/// A source that says which of its openings was called.
struct Which;

impl ExecSource for Which {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        Err(ProviderError::unsupported("exec"))
    }

    fn start(&self, _request: ExecStart) -> Result<Object<dyn Process>, ProviderError> {
        Err(ProviderError::unsupported("exec"))
    }
}

impl FilesSource for Which {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        Err(ProviderError::unsupported("files"))
    }

    fn open_dir(&self, _path: &str) -> Result<Object<dyn Directory>, ProviderError> {
        Err(ProviderError::unsupported("files"))
    }
}

impl TerminalSource for Which {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        Err(ProviderError::unsupported("terminal"))
    }

    fn open(&self, _request: TerminalOpen) -> Result<Object<dyn Terminal>, ProviderError> {
        Err(ProviderError::unsupported("opened without asking"))
    }

    fn open_asking(
        &self,
        _request: TerminalOpen,
        _asker: Object<dyn Asker>,
    ) -> Result<Object<dyn Terminal>, ProviderError> {
        Err(ProviderError::unsupported("opened with the asker"))
    }
}

struct Provider {
    exec: Arc<Which>,
    files: Arc<Which>,
    terminal: Arc<Which>,
}

agentic_host_child::forward_kinds!(Provider, terminal);

#[test]
fn a_provider_forwards_the_asker_to_its_terminal_source() {
    let provider = Provider {
        exec: Arc::new(Which),
        files: Arc::new(Which),
        terminal: Arc::new(Which),
    };

    let asker = Asker::into_object(Nobody);
    let error = TerminalSource::open_asking(&provider, TerminalOpen::default(), asker)
        .expect_err("the fake opens nothing");

    assert_eq!(error.message(), "opened with the asker");
}
