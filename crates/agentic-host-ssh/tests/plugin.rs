//! The ssh provider as a library: the file `agentic-host-ssh-plugin` builds is mapped, offers provider `ssh`, and what it
//! builds meets the exec contract across the C ABI against an in-process server.

use std::path::PathBuf;

use agentic_host::ExecSource;
use agentic_host::guatiao::ToValue;
use agentic_host::guatiao::library::{Loading, Registry};
use agentic_host::model::ExecStart;

mod support;
use support::{FakeSsh, shell_available};

/// Where cargo put the dev-dependency's library: beside this test binary, or one directory up.
fn built() -> PathBuf {
    let exe = std::env::current_exe().expect("a test binary knows its own path");
    let deps = exe.parent().expect("the test binary is in a directory");
    let file = format!(
        "{}agentic_host_ssh_plugin{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    [
        deps.to_path_buf(),
        deps.parent().map(PathBuf::from).unwrap_or_default(),
    ]
    .into_iter()
    .map(|dir| dir.join(&file))
    .find(|candidate| candidate.is_file())
    .unwrap_or_else(|| panic!("{file} is not beside {}", deps.display()))
}

#[test]
fn the_library_offers_ssh_and_what_it_builds_passes_the_exec_contract() {
    if !shell_available() {
        eprintln!("SKIPPED: no `sh` on PATH for the in-process SSH server to run commands");
        return;
    }
    let mut registry = Registry::new("agentic-host-ssh-tests", "0");
    let file = built();
    match registry.load_file(&file).expect("the library loads") {
        Loading::Loaded(_) => {}
        Loading::Skipped(why) => panic!("the library was skipped: {why:?}"),
    }
    let server = FakeSsh::start();
    let source = registry
        .offer::<dyn ExecSource>("ssh")
        .expect("the library offers ssh")
        .expect("its table matches the kind")
        .instantiate(&server.settings().to_value().expect("settings are a value"))
        .expect("the settings fit the provider's schema");
    let start = {
        let mut value = ExecStart::default();
        value.argv = vec!["sh".to_owned(), "-c".to_owned(), "echo contract".to_owned()];
        value
    };
    agentic_host::contract::exec(
        &*source,
        &start,
        &agentic_host::contract::ContractSettings::default(),
    );
}
