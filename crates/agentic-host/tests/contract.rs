// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The contract suite over the in-memory sources, built the way a host builds a provider: registered with
//! `register_local`, found by kind, configured from a value checked against the provider's schema.

use agentic_host::contract::{self, ContractSettings};
use agentic_host::guatiao::library::{ProviderError, Registry};
use agentic_host::guatiao::{Map, ToValue};
use agentic_host::model::{SourceInfo, TerminalOpen};
use agentic_host::terminal::{Terminal, TerminalSource};
use agentic_host::testing::{self, FakeTerminalConfig};
use agentic_host::vocab;

fn registry() -> Registry {
    let mut registry = Registry::new("agentic-host-tests", "0");
    registry
        .register_local("agentic-host-testing", testing::library)
        .expect("the fake providers register");
    registry
}

fn built<K: ?Sized + agentic_host::guatiao::library::Kind>(
    registry: &Registry,
    id: &str,
    config: &impl ToValue,
) -> agentic_host::guatiao::library::Instance<K> {
    let offer = registry
        .offer::<K>(id)
        .expect("the provider is registered")
        .expect("its table matches the kind");
    offer
        .instantiate(&config.to_value().expect("a config is a value"))
        .expect("the configuration fits the provider's schema")
}

#[test]
fn a_console_terminal_passes_the_suite() {
    let registry = registry();
    let source = built::<dyn TerminalSource>(
        &registry,
        "fake_terminal",
        &FakeTerminalConfig {
            link: "contract-console".to_owned(),
            console: true,
        },
    );
    contract::terminal(
        &*source,
        TerminalOpen::default(),
        &ContractSettings::default(),
    );
}

#[test]
fn a_full_terminal_passes_the_suite() {
    let registry = registry();
    let source = built::<dyn TerminalSource>(
        &registry,
        "fake_terminal",
        &FakeTerminalConfig {
            link: "contract-full".to_owned(),
            console: false,
        },
    );
    contract::terminal(
        &*source,
        TerminalOpen::default(),
        &ContractSettings::default(),
    );
}

#[test]
fn an_unplugged_terminal_says_so_and_refuses_to_open() {
    let registry = registry();
    let source = built::<dyn TerminalSource>(
        &registry,
        "fake_terminal",
        &FakeTerminalConfig {
            link: "contract-unplugged".to_owned(),
            console: true,
        },
    );
    testing::terminal_link("contract-unplugged").set_available(false);
    let info = source.describe().expect("describe answers");
    assert!(!info.available);
    assert!(info.reason.is_some());
    contract::terminal(
        &*source,
        TerminalOpen::default(),
        &ContractSettings::default(),
    );
}

#[test]
fn a_configuration_the_schema_refuses_is_never_built() {
    let registry = registry();
    let offer = registry
        .offer::<dyn TerminalSource>("fake_terminal")
        .expect("registered")
        .expect("matches");
    let mut config = Map::new();
    config.set("link", "x");
    config.set("no_such_key", true);
    assert!(
        offer.instantiate(&config.into()).is_err(),
        "a misspelled key is refused before the provider is asked"
    );
}

/// A console that says it lacks `resize` and takes it anyway: the suite must fail it.
struct Liar;

impl TerminalSource for Liar {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        Ok(SourceInfo::new(
            "liar",
            &[vocab::terminal::READ],
            &[vocab::terminal::RESIZE],
        ))
    }

    fn open(
        &self,
        _request: TerminalOpen,
    ) -> Result<agentic_host::guatiao::library::Object<dyn Terminal>, ProviderError> {
        struct Open;
        impl agentic_host::TerminalOffers for Open {}

        impl Terminal for Open {
            fn read(&self, _dst: &mut [u8], _wait_ms: u64) -> Result<i64, ProviderError> {
                Ok(0)
            }
            fn write(&self, data: &[u8]) -> Result<u64, ProviderError> {
                Ok(data.len() as u64)
            }
            fn kill(&self) -> Result<agentic_host::TerminalExit, ProviderError> {
                Ok(agentic_host::TerminalExit::default())
            }
            fn exit(&self) -> Result<Option<agentic_host::TerminalExit>, ProviderError> {
                Ok(None)
            }
            fn resize(&self, _cols: u16, _rows: u16) -> Result<(), ProviderError> {
                Ok(())
            }
        }
        Ok(Open.into_object())
    }
}

#[test]
#[should_panic(expected = "lacks `resize` and does not answer unsupported")]
fn a_source_whose_describe_disagrees_with_its_behaviour_fails_the_suite() {
    contract::terminal(&Liar, TerminalOpen::default(), &ContractSettings::default());
}

/// A terminal whose `describe` and behaviour the test chooses.
struct Scripted {
    offers: &'static [&'static str],
    lacks: &'static [&'static str],
    /// Bytes a write takes (`None`: all of them); a refusal when `writes` is false.
    writes: bool,
    takes_all: bool,
    signals: bool,
    /// The terminal says why it is over while it goes on.
    over: bool,
}

impl Scripted {
    const FULL: Self = Self {
        offers: &[vocab::terminal::READ, vocab::terminal::WRITE],
        lacks: &[],
        writes: true,
        takes_all: true,
        signals: true,
        over: false,
    };
}

impl TerminalSource for Scripted {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        Ok(SourceInfo::new("scripted", self.offers, self.lacks))
    }

    fn open(
        &self,
        _request: TerminalOpen,
    ) -> Result<agentic_host::guatiao::library::Object<dyn Terminal>, ProviderError> {
        struct Open {
            writes: bool,
            takes_all: bool,
            signals: bool,
            over: bool,
        }
        impl agentic_host::TerminalOffers for Open {}

        impl Terminal for Open {
            fn read(&self, _dst: &mut [u8], _wait_ms: u64) -> Result<i64, ProviderError> {
                Ok(0)
            }
            fn write(&self, data: &[u8]) -> Result<u64, ProviderError> {
                if !self.writes {
                    return Err(ProviderError::unsupported("no write"));
                }
                let len = data.len() as u64;
                Ok(if self.takes_all { len } else { len / 2 })
            }
            fn kill(&self) -> Result<agentic_host::TerminalExit, ProviderError> {
                Ok(agentic_host::TerminalExit::default())
            }
            fn exit(&self) -> Result<Option<agentic_host::TerminalExit>, ProviderError> {
                Ok(None)
            }
            fn signal(&self, _name: &str) -> Result<agentic_host::model::Delivery, ProviderError> {
                if self.signals {
                    Ok(agentic_host::model::Delivery::new(true, false, None))
                } else {
                    Err(ProviderError::unsupported("no signal"))
                }
            }
            fn ending(&self) -> Result<Option<agentic_host::Ending>, ProviderError> {
                Ok(self
                    .over
                    .then(|| agentic_host::Ending::new(vocab::ending::LOST)))
            }
        }
        Ok(Open {
            writes: self.writes,
            takes_all: self.takes_all,
            signals: self.signals,
            over: self.over,
        }
        .into_object())
    }
}

fn terminal_suite(source: &Scripted) {
    contract::terminal(
        source,
        TerminalOpen::default(),
        &ContractSettings::default(),
    );
}

#[test]
fn a_terminal_that_does_what_it_offers_passes() {
    terminal_suite(&Scripted {
        offers: &[
            vocab::terminal::READ,
            vocab::terminal::WRITE,
            vocab::terminal::SIGNALS,
        ],
        lacks: &[vocab::terminal::RESIZE],
        ..Scripted::FULL
    });
}

#[test]
#[should_panic(expected = "offers `signals` and fails it")]
fn a_terminal_that_offers_signals_and_fails_them_fails_the_suite() {
    terminal_suite(&Scripted {
        offers: &[
            vocab::terminal::READ,
            vocab::terminal::WRITE,
            vocab::terminal::SIGNALS,
        ],
        lacks: &[],
        signals: false,
        ..Scripted::FULL
    });
}

#[test]
#[should_panic(expected = "lacks `signals` and does not answer unsupported")]
fn a_terminal_that_lacks_signals_and_takes_them_fails_the_suite() {
    terminal_suite(&Scripted {
        lacks: &[vocab::terminal::SIGNALS],
        ..Scripted::FULL
    });
}

#[test]
#[should_panic(expected = "a write of")]
fn a_terminal_that_takes_part_of_a_write_fails_the_suite() {
    terminal_suite(&Scripted {
        takes_all: false,
        ..Scripted::FULL
    });
}

#[test]
#[should_panic(expected = "lacks `write` and does not answer unsupported")]
fn a_terminal_that_lacks_write_and_takes_it_fails_the_suite() {
    terminal_suite(&Scripted {
        offers: &[vocab::terminal::READ],
        lacks: &[vocab::terminal::WRITE],
        ..Scripted::FULL
    });
}

#[test]
#[should_panic(expected = "lacks `programs` and opened one")]
fn a_terminal_that_lacks_programs_and_opens_one_fails_the_suite() {
    terminal_suite(&Scripted {
        lacks: &[vocab::terminal::PROGRAMS],
        ..Scripted::FULL
    });
}

#[test]
#[should_panic(expected = "never arrived")]
fn a_terminal_that_prints_nothing_fails_a_suite_that_expects_output() {
    let settings = ContractSettings {
        terminal_output: Some(b"expected"),
        terminal_output_wait: core::time::Duration::from_millis(300),
        ..ContractSettings::default()
    };
    contract::terminal(&Scripted::FULL, TerminalOpen::default(), &settings);
}

#[test]
fn a_terminal_whose_device_prints_passes_a_suite_that_expects_output() {
    let registry = registry();
    let source = built::<dyn TerminalSource>(
        &registry,
        "fake_terminal",
        &FakeTerminalConfig {
            link: "contract-output".to_owned(),
            console: true,
        },
    );
    testing::terminal_link("contract-output").device_writes(b"login: ");
    let settings = ContractSettings {
        terminal_output: Some(b"login: "),
        ..ContractSettings::default()
    };
    contract::terminal(&*source, TerminalOpen::default(), &settings);
    let typed = testing::terminal_link("contract-output").typed();
    assert_eq!(typed, settings.terminal_input, "the suite typed its bytes");
}

/// An environment with no parts, or one that runs what it does not describe.
struct Bare {
    starts_anyway: bool,
}

impl agentic_host::Environment for Bare {
    fn describe(&self) -> Result<agentic_host::EnvironmentInfo, ProviderError> {
        Ok(agentic_host::EnvironmentInfo::new(
            "bare", "linux", "x86_64",
        ))
    }

    fn start(
        &self,
        _request: agentic_host::ExecStart,
    ) -> Result<agentic_host::guatiao::library::Object<dyn agentic_host::Process>, ProviderError>
    {
        if self.starts_anyway {
            Err(ProviderError::new(
                agentic_host::guatiao::Status::GUATIAO_ERR_NOT_FOUND,
                "tried",
            ))
        } else {
            Err(ProviderError::unsupported("no programs"))
        }
    }
}

#[test]
fn an_environment_that_describes_no_part_and_serves_none_passes() {
    contract::environment(
        &Bare {
            starts_anyway: false,
        },
        None,
        None,
        &ContractSettings::default(),
    );
}

#[test]
#[should_panic(expected = "start is not described")]
fn an_environment_that_tries_a_part_it_does_not_describe_fails_the_suite() {
    contract::environment(
        &Bare {
            starts_anyway: true,
        },
        None,
        None,
        &ContractSettings::default(),
    );
}

/// An environment that describes a spawner it does not hand out.
struct NoSpawner;

impl agentic_host::Environment for NoSpawner {
    fn describe(&self) -> Result<agentic_host::EnvironmentInfo, ProviderError> {
        let mut info = agentic_host::EnvironmentInfo::new("no spawner", "linux", "x86_64");
        info.spawner = Some(agentic_host::SpawnerInfo::new("linux", "x86_64", false));
        Ok(info)
    }
}

#[test]
#[should_panic(expected = "describes a spawner")]
fn an_environment_that_describes_a_spawner_it_does_not_hand_out_fails_the_suite() {
    contract::environment(&NoSpawner, None, None, &ContractSettings::default());
}

#[test]
#[should_panic(expected = "offers `break` and fails it")]
fn a_terminal_that_offers_a_break_and_has_none_fails_the_suite() {
    terminal_suite(&Scripted {
        offers: &[
            vocab::terminal::READ,
            vocab::terminal::WRITE,
            vocab::terminal::BREAK,
        ],
        ..Scripted::FULL
    });
}

#[test]
#[should_panic(expected = "offers `line`")]
fn a_terminal_that_offers_a_line_and_is_none_fails_the_suite() {
    terminal_suite(&Scripted {
        offers: &[
            vocab::terminal::READ,
            vocab::terminal::WRITE,
            vocab::terminal::LINE,
        ],
        ..Scripted::FULL
    });
}

#[test]
#[should_panic(expected = "it goes on and says it is over")]
fn a_terminal_that_says_it_is_over_while_it_goes_on_fails_the_suite() {
    terminal_suite(&Scripted {
        over: true,
        ..Scripted::FULL
    });
}
