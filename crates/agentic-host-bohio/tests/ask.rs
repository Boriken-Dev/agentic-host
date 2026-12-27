// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a Bohío terminal source asks reaches the host's asker through the bridge, its answer comes back, and what the
//! session has to tell the person, its serial line and why it ended come through.

#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use agentic_host::guatiao::library::{Object, ProviderError};
use agentic_host::guatiao::{Map, Status, Text, TryAsRef};
use agentic_host::model::{Ending, LineModel, Notice, TerminalOpen};
use agentic_host::{Asked, Asker, Question, TerminalSource, vocab};
use agentic_host_bohio::TerminalBridge;
use bohio_api::testing::{FakeTerminal, FakeTerminalConfig, terminal_link};

/// What the Bohío source was told by the asker it was given.
#[derive(Debug, Default)]
struct Told {
    who: String,
    answered_by: String,
    outcome: Option<String>,
    password: Option<String>,
}

/// A Bohío terminal source that asks for a password before it opens `inner`'s terminal.
struct Asking {
    inner: FakeTerminal,
    told: Arc<Mutex<Told>>,
}

impl bohio_api::TerminalSource for Asking {
    fn describe(&self) -> Result<bohio_api::model::SourceInfo, ProviderError> {
        bohio_api::TerminalSource::describe(&self.inner)
    }

    fn open(
        &self,
        _request: bohio_api::model::TerminalOpen,
    ) -> Result<Object<dyn bohio_api::Terminal>, ProviderError> {
        Err(ProviderError::new(
            Status::GUATIAO_ERR_BAD_VALUE,
            "this source opens only for an asker",
        ))
    }

    fn open_asking(
        &self,
        request: bohio_api::model::TerminalOpen,
        asker: Object<dyn bohio_api::Asker>,
    ) -> Result<Object<dyn bohio_api::Terminal>, ProviderError> {
        let question = bohio_api::Question::new("password", "Password\u{1b}[2J for\u{202e} root")
            .at("machine.invalid:22", "root")
            .said(Some("a banner\u{7}".to_owned()));
        let asked = asker.ask(question)?;
        let outcome = asked.outcome(1_000)?;
        let values = asked.values()?;
        let password = values
            .get("password")
            .and_then(|value| TryAsRef::<Text>::try_as_ref(value))
            .map(|text| (**text).to_owned());
        *self.told.lock().unwrap_or_else(PoisonError::into_inner) = Told {
            who: asker.who()?,
            answered_by: asker.answered_by()?,
            outcome,
            password,
        };
        bohio_api::TerminalSource::open(&self.inner, request)
    }
}

/// The host's side: a run that answers by program, and keeps what it was asked.
struct Run {
    asked: Arc<Mutex<Vec<Question>>>,
    withdrawn: Arc<AtomicBool>,
}

impl Asker for Run {
    fn who(&self) -> Result<String, ProviderError> {
        Ok("run:42".to_owned())
    }

    fn answered_by(&self) -> Result<String, ProviderError> {
        Ok(vocab::ask::PROGRAM.to_owned())
    }

    fn ask(&self, question: Question) -> Result<Object<dyn Asked>, ProviderError> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(question);
        Ok(Asked::into_object(Answer(Arc::clone(&self.withdrawn))))
    }
}

/// An answered question, which says when it is let go.
struct Answer(Arc<AtomicBool>);

impl Asked for Answer {
    fn outcome(&self, _wait_ms: u64) -> Result<Option<String>, ProviderError> {
        Ok(Some(vocab::ask::ANSWERED.to_owned()))
    }

    fn values(&self) -> Result<Map, ProviderError> {
        let mut values = Map::new();
        values.set("password", "not-a-real-password");
        Ok(values)
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn asking(link: &str) -> (TerminalBridge, Arc<Mutex<Told>>) {
    let inner = FakeTerminal::try_from(FakeTerminalConfig {
        link: link.to_owned(),
        console: false,
    })
    .expect("the fake terminal");
    let told = Arc::new(Mutex::new(Told::default()));
    let source = Asking {
        inner,
        told: Arc::clone(&told),
    };
    (TerminalBridge::new(Arc::new(source)), told)
}

#[test]
fn a_bohio_source_asks_the_hosts_asker_and_gets_its_answer() {
    let (bridge, told) = asking("bridge-asks");
    let asked = Arc::new(Mutex::new(Vec::new()));
    let withdrawn = Arc::new(AtomicBool::new(false));
    let run = Run {
        asked: Arc::clone(&asked),
        withdrawn: Arc::clone(&withdrawn),
    };

    bridge
        .open_asking(TerminalOpen::default(), Asker::into_object(run))
        .expect("the source opens once it is answered")
        .kill()
        .expect("killed");

    let told = told.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(
        told.who, "run:42",
        "whose answers these are, as the host says"
    );
    assert_eq!(told.answered_by, "program");
    assert_eq!(told.outcome.as_deref(), Some("answered"));
    assert_eq!(told.password.as_deref(), Some("not-a-real-password"));
    let asked = asked.lock().unwrap_or_else(PoisonError::into_inner);
    let [question] = asked.as_slice() else {
        panic!("one question, got {asked:?}");
    };
    assert_eq!(question.kind, "password");
    assert_eq!(question.title, "Password[2J for root", "cleaned");
    assert_eq!(question.said.as_deref(), Some("a banner"), "cleaned");
    assert_eq!(question.machine.as_deref(), Some("machine.invalid:22"));
    assert_eq!(question.account.as_deref(), Some("root"));
    assert!(
        withdrawn.load(Ordering::SeqCst),
        "the source let go of the question, so the host's was let go too"
    );
}

#[test]
fn what_a_bohio_session_tells_the_person_comes_through() {
    let (bridge, _told) = asking("bridge-notices");
    let asker = Asker::into_object(Run {
        asked: Arc::default(),
        withdrawn: Arc::default(),
    });
    let terminal = bridge
        .open_asking(TerminalOpen::default(), asker)
        .expect("opened");
    terminal_link("bridge-notices").say(bohio_api::model::Notice {
        severity: vocab::severity::WARNING.to_owned(),
        code: "not_encrypted".to_owned(),
        text: "this line is not encrypted".to_owned(),
    });

    assert_eq!(
        terminal.notices().expect("notices"),
        [Notice::new(
            "warning",
            "not_encrypted",
            "this line is not encrypted"
        )]
    );
    assert_eq!(
        terminal.notices().expect("notices"),
        [],
        "each is told once"
    );
    terminal.kill().expect("killed");
}

#[test]
fn a_bohio_lines_break_settings_and_ending_come_through() {
    let inner = FakeTerminal::try_from(FakeTerminalConfig {
        link: "bridge-line".to_owned(),
        console: true,
    })
    .expect("the fake console");
    let terminal = TerminalBridge::new(Arc::new(inner))
        .open(TerminalOpen::default())
        .expect("opened");
    let link = terminal_link("bridge-line");

    terminal.send_break(7).expect("a Break");
    assert_eq!(link.breaks(), [7]);

    let line = terminal.line().expect("the line");
    assert_eq!(line, LineModel::default().baud_rate(115_200).parity("none"));
    let changed = terminal
        .set_line(LineModel::default().baud_rate(9_600))
        .expect("changed");
    assert_eq!(
        changed,
        LineModel::default().baud_rate(9_600).parity("none")
    );
    let refused = terminal
        .set_line(LineModel::default().parity("mark"))
        .expect_err("a parity no line has");
    assert_eq!(refused.status, Status::GUATIAO_ERR_BAD_VALUE, "{refused:?}");

    assert_eq!(terminal.ending().expect("asked"), None, "it goes on");
    link.end_with(bohio_api::model::Ending {
        why: vocab::ending::LOST.to_owned(),
        text: Some("the adapter was pulled out".to_owned()),
    });
    let mut buffer = [0_u8; 16];
    assert_eq!(terminal.read(&mut buffer, 1_000).expect("read"), -1);
    assert_eq!(
        terminal.ending().expect("asked"),
        Some(Ending::new(vocab::ending::LOST).text("the adapter was pulled out"))
    );
}
