// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The files allowed to hold `unsafe`, and why. Any other file holding it, a listed file that stops needing it, or
//! a file that neither lists nor forbids it fails this test.

use std::path::Path;

/// Each file allowed `unsafe`, with what needs it and what was ruled out.
const ALLOWED: [(&str, &str); 3] = [
    (
        "guard.rs",
        "fork, pre_exec, dlsym(_Fork), close_range and pipe2: a guardian is made between fork and exec, where \
         `std` offers no hook for a second process; `rustix` has no safe fork; poll, pidfd_open, kqueue, setpgid \
         and sigprocmask: what it waits with there, where only system calls may be made",
    ),
    (
        "unix.rs",
        "killpg and kill by process ID: `std` kills only a child it holds, never a group or a process found by parent",
    ),
    (
        "windows.rs",
        "Job Object calls and the handle's Send and Sync: `std` has no Job Object API",
    ),
];

fn holds_unsafe(source: &str) -> bool {
    source
        .lines()
        .map(str::trim_start)
        .filter(|line| !line.starts_with("//"))
        .any(|line| {
            [
                "unsafe {",
                "unsafe{",
                "unsafe fn",
                "unsafe impl",
                "unsafe extern",
                "unsafe trait",
            ]
            .iter()
            .any(|pattern| line.contains(pattern))
        })
}

#[test]
fn only_the_listed_files_hold_unsafe() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut seen = 0;
    for entry in std::fs::read_dir(&src).expect("the source directory") {
        let path = entry.expect("an entry").path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a text name")
            .to_owned();
        let source = std::fs::read_to_string(&path).expect("a source file");
        seen += 1;
        let listed = ALLOWED.iter().any(|(file, _)| *file == name);
        if name == "lib.rs" {
            assert!(
                source.contains("#![deny(unsafe_code)]"),
                "lib.rs denies unsafe code for the crate"
            );
            assert!(!holds_unsafe(&source), "lib.rs holds unsafe");
        } else if listed {
            assert!(
                holds_unsafe(&source),
                "{name} is listed as holding unsafe and no longer does: remove it from the list"
            );
            let module = name.trim_end_matches(".rs");
            let lib = std::fs::read_to_string(src.join("lib.rs")).expect("lib.rs");
            assert!(
                lib.contains(&format!("#[allow(unsafe_code)]\nmod {module};")),
                "lib.rs does not allow unsafe code in {module} alone"
            );
        } else {
            assert!(
                !holds_unsafe(&source),
                "{name} holds unsafe and is not in the list of allowed files"
            );
            assert!(
                source.contains("#![forbid(unsafe_code)]"),
                "{name} holds none and must say so with #![forbid(unsafe_code)]"
            );
        }
    }
    assert!(seen > ALLOWED.len(), "the source directory was not read");
}
