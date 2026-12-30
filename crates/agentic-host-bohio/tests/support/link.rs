// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A link to a Bohío node's engines in this process: each stream the client opens is a pair of memory channels, with
//! the engine (control, file reads and writes, programs, shells) served on a thread of its own, as the node serves
//! them on a proven link.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use bohio::config::{
    CompressionConfig, DeltaConfig, ExecutionConfig, FilesystemConfig, HashConfig, ShellConfig,
};
use bohio::limit::Slots;
use bohio::policy::Grant;
use bohio::{control, exec, fs, shell};
use bohio_client::relay::Plain;
use bohio_client::{Error, Open};
use bohio_proto::info::Info;
use bohio_proto::protocol;
use cabuya::mux::LinkStream;
use coqui_transport::frame::LengthPrefix;
use coqui_transport::{Channel, StreamChannel, StreamChannelBuilder, memory};

/// The peer id the engines see.
const PEER: &str = "test-peer";

/// The host side of the link: what the node would hold for one peer.
pub struct Link {
    grant: Arc<Grant>,
    config: Arc<ExecutionConfig>,
    slots: Arc<Slots>,
    files: Arc<FilesystemConfig>,
    transfers: Arc<Slots>,
    follows: Arc<Slots>,
    shells: Arc<ShellConfig>,
    sessions: Arc<Slots>,
    /// What `info` answers.
    pub info: Arc<Info>,
    path: Arc<std::ffi::OsString>,
    sources: Arc<bohio::access::Sources>,
    served: Mutex<Vec<JoinHandle<()>>>,
}

impl Link {
    /// A node that grants `grant`, with every setting at its default.
    pub fn new(grant: Grant, info: Info) -> Self {
        let config = ExecutionConfig::default();
        let files = FilesystemConfig::default();
        let shells = ShellConfig::default();
        Self {
            grant: Arc::new(grant),
            slots: Arc::new(Slots::with_share(
                config.max_processes,
                config.max_processes_per_peer,
            )),
            transfers: Arc::new(Slots::with_share(
                files.max_transfers,
                files.max_transfers_per_peer,
            )),
            follows: Arc::new(Slots::with_share(
                files.max_follows,
                files.max_follows_per_peer,
            )),
            sessions: Arc::new(Slots::with_share(
                shells.max_sessions,
                shells.max_sessions_per_peer,
            )),
            config: Arc::new(config),
            files: Arc::new(files),
            shells: Arc::new(shells),
            info: Arc::new(info),
            path: Arc::new(std::env::var_os("PATH").unwrap_or_default()),
            sources: Arc::new(bohio::access::Sources::default()),
            served: Mutex::new(Vec::new()),
        }
    }

    /// The same node with `source` as its default terminal source.
    pub fn with_terminal(mut self, source: Arc<dyn bohio_api::TerminalSource>) -> Self {
        self.sources = Arc::new(
            bohio::access::Sources::default()
                .with_terminal("test", source)
                .with_access(bohio::access::Capability::Terminal, ["test"]),
        );
        self
    }
}

fn channel(stream: memory::Stream) -> StreamChannel {
    StreamChannelBuilder::new()
        .codec(LengthPrefix::u32_be())
        .stream(stream)
        // A channel that reads ahead or queues without bound would hide a transfer's own memory.
        .pending(4)
        .queued_bytes(1024 * 1024)
        // Closing a channel whose peer reads nothing waits this long; a test that abandons one must not wait 30 s.
        .send_limit(Duration::from_secs(8))
        .linger(Duration::from_millis(50))
        .build()
        .expect("the channel starts")
}

impl Open for Link {
    fn open(&self, protocol_name: &str, metadata: &[u8]) -> Result<Box<dyn LinkStream>, Error> {
        let (host_end, client_end) = memory::pipe(64 * 1024);
        let host: Arc<dyn Channel> = Arc::new(channel(host_end));
        let metadata = metadata.to_vec();
        let name = protocol_name.to_owned();
        let (grant, config, slots, path) = (
            Arc::clone(&self.grant),
            Arc::clone(&self.config),
            Arc::clone(&self.slots),
            Arc::clone(&self.path),
        );
        let (files, transfers, follows, info) = (
            Arc::clone(&self.files),
            Arc::clone(&self.transfers),
            Arc::clone(&self.follows),
            Arc::clone(&self.info),
        );
        let (shells, sessions) = (Arc::clone(&self.shells), Arc::clone(&self.sessions));
        let sources = Arc::clone(&self.sources);
        let handle = std::thread::spawn(move || {
            match name.as_str() {
                protocol::EXEC => {
                    let context = exec::Context {
                        grant: &grant,
                        config: &config,
                        compression: &CompressionConfig::default(),
                        slots: &slots,
                        peer: PEER,
                        path: &path,
                        sources: &sources,
                    };
                    let _ = exec::serve(Arc::clone(&host), &metadata, &context);
                }
                protocol::SHELL => {
                    let context = shell::Context {
                        grant: &grant,
                        config: &shells,
                        slots: &sessions,
                        peer: PEER,
                        path: &path,
                        sources: &sources,
                    };
                    let _ = shell::serve(Arc::clone(&host), &metadata, &context);
                }
                _ => {
                    let files_source = sources.files(None).expect("native files").arc();
                    let now = || Ok((*grant).clone());
                    let context = fs::Context {
                        source: fs::FilesRef::of(&files_source),
                        grant: &grant,
                        config: &files,
                        hash: &HashConfig::default(),
                        delta: &DeltaConfig::default(),
                        compression: &CompressionConfig::default(),
                        peer: PEER,
                        slots: &transfers,
                        follows: &follows,
                        current: Some(control::Current(&now)),
                    };
                    match name.as_str() {
                        protocol::CONTROL => {
                            // As the node does when it reads a grant: the defaults need no naming.
                            let defaults = ["native", "test"];
                            let access = |grant: &Grant| {
                                sources.info(&grant.clone().with_default_sources(defaults))
                            };
                            let context = control::Context {
                                gui: None,
                                access: Some(control::AccessProbe(&access)),
                                files: None,
                                filesystem: context,
                                info: &info,
                                current: None,
                                sessions: None,
                                path: Some(path.as_os_str()),
                            };
                            control::serve(&host, &context);
                        }
                        protocol::READ => {
                            let _ = fs::serve_read(Arc::clone(&host), &metadata, &context);
                        }
                        protocol::WRITE => {
                            let _ = fs::serve_write(Arc::clone(&host), &metadata, &context);
                        }
                        other => panic!("the test link does not serve {other}"),
                    }
                }
            }
            host.close();
        });
        self.served
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(handle);
        Ok(Box::new(Plain(channel(client_end))))
    }
}
