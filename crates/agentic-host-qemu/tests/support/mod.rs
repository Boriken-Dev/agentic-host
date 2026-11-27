// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the tests share: the stand-in agent, a program found on the `PATH`, and a started `qemu-ga` that is ended and
//! removed when the test is done.

pub mod agent;

/// A program started by a test, ended with its scratch directory.
pub struct Reaper {
    pub child: std::process::Child,
    pub dir: std::path::PathBuf,
}

impl Drop for Reaper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The path of `program` when a directory of the `PATH` holds it.
pub fn find_on_path(program: &str) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
        .map(|candidate| candidate.to_string_lossy().into_owned())
}
