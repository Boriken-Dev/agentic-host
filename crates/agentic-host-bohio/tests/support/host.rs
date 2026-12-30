// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A node of Bohío served in this process on loopback TCP: the real listener, the real proof and sealed link, and every
//! engine, with the peers and their grants held in memory. Each test starts its own and the node ends when it drops.

#![allow(dead_code, reason = "each test binary uses some of these")]

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use bohio::access::Sources;
use bohio::config::{ListenConfig, NodeConfig};
use bohio::node::{MemoryGrants, MemoryKeys, Node};
use bohio::policy::Grant;
use bohio_client::connect::Connection;
use bohio_client::dial::Address;
use bohio_client::link::Settings;
use cabuya::auth::{Identity, Method, Proof, Trust};
use coqui_peer::PeerId;

/// A running node, stopped and joined when dropped.
pub struct Host {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    address: SocketAddr,
    id: PeerId,
    keys: Arc<MemoryKeys>,
    grants: Arc<MemoryGrants>,
}

impl Host {
    /// A node with `config`, listening on a free loopback port.
    pub fn start(config: NodeConfig) -> Self {
        let identity = Identity::generate(Method::DEFAULT).expect("an identity");
        Self::start_as(config, identity, "tcp://127.0.0.1:0")
    }

    /// As [`Host::start`], serving from `sources`.
    pub fn start_serving(config: NodeConfig, sources: Sources) -> Self {
        let identity = Identity::generate(Method::DEFAULT).expect("an identity");
        Self::serve(config, identity, "tcp://127.0.0.1:0", sources)
    }

    /// A node with `config` that proves itself as `identity` and listens at `endpoint`.
    pub fn start_as(config: NodeConfig, identity: Identity, endpoint: &str) -> Self {
        Self::serve(config, identity, endpoint, Sources::default())
    }

    fn serve(config: NodeConfig, identity: Identity, endpoint: &str, sources: Sources) -> Self {
        let id = identity.peer_id();
        let keys = Arc::new(MemoryKeys::new());
        let grants = Arc::new(MemoryGrants::new());
        let node = Arc::new(
            Node::new(config.clone(), identity, keys.clone(), grants.clone())
                .expect("the node is built")
                .with_path(std::env::var_os("PATH").unwrap_or_default())
                .with_sources(sources),
        );
        let entry = ListenConfig {
            endpoint: endpoint.to_owned(),
            ..ListenConfig::default()
        };
        let listener =
            bohio::listen::bind(&entry, &config.link.settings(), None).expect("the listener binds");
        let address: SocketAddr = listener
            .address()
            .to_string()
            .strip_prefix("tcp://")
            .expect("a tcp endpoint")
            .parse()
            .expect("an address");
        let stop = Arc::new(AtomicBool::new(false));
        let thread = thread::spawn({
            let stop = Arc::clone(&stop);
            move || {
                let _ = node.serve_listening(&listener, &stop);
            }
        });
        Self {
            stop,
            thread: Some(thread),
            address,
            id,
            keys,
            grants,
        }
    }

    /// Where the node listens, as an endpoint a client dials.
    pub fn endpoint(&self) -> String {
        format!("tcp://{}", self.address)
    }

    /// The id the node proves.
    pub const fn id(&self) -> PeerId {
        self.id
    }

    /// Accepts `peer`, holding `grant`.
    pub fn accept(&self, peer: PeerId, grant: Grant) {
        self.keys.accept(peer);
        self.grants.set(peer, grant);
    }

    /// A new peer holding `grant`, linked to the node with the client's default settings.
    pub fn link(&self, grant: Grant) -> Connection {
        self.link_with(grant, &Settings::default())
    }

    /// As [`Host::link`], with the link settings `settings`.
    pub fn link_with(&self, grant: Grant, settings: &Settings) -> Connection {
        let identity = Identity::generate(Method::DEFAULT).expect("an identity");
        self.link_as(identity, grant, settings)
    }

    /// As [`Host::link_with`], for the peer `identity`, whose grant [`Host::accept`] may change afterwards.
    pub fn link_as(&self, identity: Identity, grant: Grant, settings: &Settings) -> Connection {
        self.accept(identity.peer_id(), grant);
        let proof = Proof::builder(identity)
            .responders(Trust::pinned([self.id]))
            .build()
            .expect("a proof");
        let address = Address::parse(&self.endpoint()).expect("an address");
        let mut opening = settings.opening();
        opening.within = Duration::from_secs(10);
        Connection::connect(&address, &opening, &proof, settings).expect("the link is up")
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
