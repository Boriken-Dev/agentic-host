// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Every slot of the Bohío kinds the bridge adapts is forwarded by the adapter of its kind.
//!
//! The adapters write each slot by hand (a slot left out answers its default: a kind that grows a slot with one is
//! silently cut off at the bridge). The slots are what the pinned `bohio-api` describes (`description()` of each kind's
//! table, the text `bohio-api.kinds.json` holds); what an adapter forwards is the methods of its `impl` in
//! `src/adapt.rs`, which this reads. A slot with no method fails with the adapter's name and the slot's.

#![forbid(unsafe_code)]

use bohio_api::exec::{ExecSourceVtable, ProcessVtable};
use bohio_api::files::{DirReaderVtable, DirectoryVtable, FileVtable, FilesSourceVtable};
use bohio_api::terminal::{TerminalSourceVtable, TerminalVtable};

/// The adapters' file.
const ADAPT: &str = include_str!("../src/adapt.rs");

/// What `description` says of one kind: its name and its slots' names.
fn slots_of(description: &str) -> (String, Vec<String>) {
    let kind: serde_json::Value = serde_json::from_str(description).expect("a description is JSON");
    let name = kind["name"].as_str().expect("a kind has a name").to_owned();
    let slots = kind["slots"]
        .as_array()
        .expect("a kind has slots")
        .iter()
        .map(|slot| slot["name"].as_str().expect("a slot has a name").to_owned())
        .collect();
    (name, slots)
}

/// The methods `impl [::]agentic_host::TRAIT for TYPE { ... }` writes, `None` when the file has no such impl.
fn forwarded(source: &str, host_trait: &str, implementor: &str) -> Option<Vec<String>> {
    let header = format!("agentic_host::{host_trait} for {implementor} {{");
    let lines: Vec<&str> = source.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.trim_start().starts_with("impl ") && line.contains(&header))?;
    let indent = lines[start].len() - lines[start].trim_start().len();
    let mut methods = Vec::new();
    for line in &lines[start + 1..] {
        let here = line.len() - line.trim_start().len();
        if here == indent && line.trim_start().starts_with('}') {
            break;
        }
        if here == indent + 4
            && let Some(rest) = line.trim_start().strip_prefix("fn ")
        {
            let name = rest.split(['(', '<']).next().unwrap_or_default();
            methods.push(name.to_owned());
        }
    }
    Some(methods)
}

/// The slots of `description`'s kind, less the methods each of `implementors` writes in `source`.
fn missing(
    source: &str,
    description: &str,
    host_trait: &str,
    implementors: &[&str],
) -> Vec<String> {
    let (kind, slots) = slots_of(description);
    let mut gaps = Vec::new();
    for implementor in implementors {
        let Some(methods) = forwarded(source, host_trait, implementor) else {
            gaps.push(format!(
                "{implementor} has no `impl agentic_host::{host_trait}` ({kind})"
            ));
            continue;
        };
        for slot in &slots {
            if !methods.contains(slot) {
                gaps.push(format!(
                    "{implementor} does not forward the slot `{slot}` of {kind}"
                ));
            }
        }
    }
    gaps
}

/// Each Bohío kind the bridge adapts, the host trait of the same name, and the adapters written for it.
fn adapted() -> Vec<(String, &'static str, &'static [&'static str])> {
    vec![
        (
            ExecSourceVtable::description(),
            "ExecSource",
            &["ExecBridge", "$provider"],
        ),
        (ProcessVtable::description(), "Process", &["ProcessBridge"]),
        (
            FilesSourceVtable::description(),
            "FilesSource",
            &["FilesBridge", "$provider"],
        ),
        (
            DirectoryVtable::description(),
            "Directory",
            &["DirectoryBridge"],
        ),
        (
            DirReaderVtable::description(),
            "DirReader",
            &["DirReaderBridge"],
        ),
        (FileVtable::description(), "File", &["FileBridge"]),
        (
            TerminalSourceVtable::description(),
            "TerminalSource",
            &["TerminalBridge", "$provider"],
        ),
        (
            TerminalVtable::description(),
            "Terminal",
            &["TerminalSessionBridge"],
        ),
    ]
}

#[test]
fn every_slot_of_an_adapted_kind_is_forwarded_by_its_adapters() {
    let mut gaps = Vec::new();
    for (description, host_trait, implementors) in adapted() {
        gaps.extend(missing(ADAPT, &description, host_trait, implementors));
    }
    assert!(gaps.is_empty(), "{}", gaps.join("\n"));
}

#[test]
fn a_slot_that_is_not_written_is_named() {
    // The adapter of `Process`, less its `pid`: the test says which one is missing.
    let cut = ADAPT.replace(
        "    fn pid(&self) -> Result<Option<u64>, ProviderError> {\n        self.0.pid()\n    }\n\n    fn signal(&self, name: &str) -> Result<host::Delivery, ProviderError> {\n        convert(&self.0.signal(name)?)\n    }\n}\n\n/// A Bohío files source",
        "    fn signal(&self, name: &str) -> Result<host::Delivery, ProviderError> {\n        convert(&self.0.signal(name)?)\n    }\n}\n\n/// A Bohío files source",
    );
    assert_ne!(cut, ADAPT, "the cut found its place in adapt.rs");
    let gaps = missing(
        &cut,
        &ProcessVtable::description(),
        "Process",
        &["ProcessBridge"],
    );
    assert_eq!(
        gaps,
        ["ProcessBridge does not forward the slot `pid` of bohio_exec_process"]
    );
}

#[test]
fn the_slots_are_read_from_the_description() {
    let (name, slots) = slots_of(&TerminalSourceVtable::description());
    assert_eq!(name, "bohio_terminal");
    assert!(slots.contains(&"describe".to_owned()) && slots.contains(&"open".to_owned()));
    // The macro that writes a provider's kinds is read too.
    let methods = forwarded(ADAPT, "TerminalSource", "$provider").expect("the macro's impl");
    assert!(methods.contains(&"open".to_owned()), "{methods:?}");
}
