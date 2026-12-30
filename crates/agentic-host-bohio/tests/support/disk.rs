// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! This machine's files as a node serves them, with what a test wants to know and to do on the node's side: how many
//! files the node opened, how many it holds open, a disk that takes no byte past a place, and one that fails a write it
//! has done.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use bohio::access::{Capability, Sources};
use bohio_api::guatiao::library::{Object, ProviderError};
use bohio_api::model::{FileStat, OpenModel, SourceInfo, TimeModel, VfsStat};
use bohio_api::{DirReader, Directory, File, FilesSource};

struct Counts {
    opened: AtomicUsize,
    open: AtomicUsize,
    room: AtomicU64,
    fails_after: AtomicBool,
}

/// The node's disk, seen from the test.
#[derive(Clone)]
pub struct Disk {
    files: Arc<dyn FilesSource>,
    counts: Arc<Counts>,
}

impl Disk {
    pub fn new() -> Self {
        Self {
            files: Sources::default()
                .files(None)
                .expect("this machine's files")
                .arc(),
            counts: Arc::new(Counts {
                opened: AtomicUsize::new(0),
                open: AtomicUsize::new(0),
                room: AtomicU64::new(u64::MAX),
                fails_after: AtomicBool::new(false),
            }),
        }
    }

    /// The sources of a node whose files are these.
    pub fn sources(&self) -> Sources {
        Sources::default()
            .with_files("disk", Arc::new(self.clone()))
            .with_access(Capability::Files, ["disk"])
    }

    /// How many files the node opened since this was last asked: one for each stream that reads or writes.
    pub fn opened(&self) -> usize {
        self.counts.opened.swap(0, Ordering::SeqCst)
    }

    /// How many files the node holds open now.
    pub fn open(&self) -> usize {
        self.counts.open.load(Ordering::SeqCst)
    }

    /// From now on no file takes a byte at `room` or after it.
    pub fn full_at(&self, room: u64) {
        self.counts.room.store(room, Ordering::SeqCst);
    }

    /// The next write is done, and then told as failed.
    pub fn fail_after_next(&self) {
        self.counts.fails_after.store(true, Ordering::SeqCst);
    }
}

impl FilesSource for Disk {
    fn describe(&self) -> Result<SourceInfo, ProviderError> {
        self.files.describe()
    }

    fn open_dir(&self, path: &str) -> Result<Object<dyn Directory>, ProviderError> {
        let dir = self.files.open_dir(path)?;
        Ok(Dir(dir, Arc::clone(&self.counts)).into_object())
    }

    fn rename_across(
        &self,
        from_root: &str,
        from: &str,
        to_root: &str,
        to: &str,
        overwrite: bool,
    ) -> Result<(), ProviderError> {
        self.files
            .rename_across(from_root, from, to_root, to, overwrite)
    }
}

struct Dir(Object<dyn Directory>, Arc<Counts>);

impl Directory for Dir {
    fn open_dir(&self, relative: &str) -> Result<Object<dyn Directory>, ProviderError> {
        Ok(Self(self.0.open_dir(relative)?, Arc::clone(&self.1)).into_object())
    }

    fn stat(&self, relative: &str, follow: bool) -> Result<FileStat, ProviderError> {
        self.0.stat(relative, follow)
    }

    fn read_dir(&self, relative: &str) -> Result<Object<dyn DirReader>, ProviderError> {
        self.0.read_dir(relative)
    }

    fn open_file(
        &self,
        relative: &str,
        options: OpenModel,
    ) -> Result<Object<dyn File>, ProviderError> {
        let append = options.append;
        let file = self.0.open_file(relative, options)?;
        self.1.opened.fetch_add(1, Ordering::SeqCst);
        self.1.open.fetch_add(1, Ordering::SeqCst);
        let counts = Arc::clone(&self.1);
        Ok(Held {
            file,
            append,
            counts,
        }
        .into_object())
    }

    fn create_dir(
        &self,
        relative: &str,
        mode: Option<u32>,
        parents: bool,
    ) -> Result<(), ProviderError> {
        self.0.create_dir(relative, mode, parents)
    }

    fn remove_dir(&self, relative: &str) -> Result<(), ProviderError> {
        self.0.remove_dir(relative)
    }

    fn remove_dir_all(&self, relative: &str) -> Result<(), ProviderError> {
        self.0.remove_dir_all(relative)
    }

    fn remove_file(&self, relative: &str) -> Result<(), ProviderError> {
        self.0.remove_file(relative)
    }

    fn rename(&self, from: &str, to: &str, overwrite: bool) -> Result<(), ProviderError> {
        self.0.rename(from, to, overwrite)
    }

    fn hard_link(&self, from: &str, to: &str) -> Result<(), ProviderError> {
        self.0.hard_link(from, to)
    }

    fn symlink(&self, target: &str, link: &str, to_directory: bool) -> Result<(), ProviderError> {
        self.0.symlink(target, link, to_directory)
    }

    fn read_link(&self, relative: &str) -> Result<String, ProviderError> {
        self.0.read_link(relative)
    }

    fn set_times(
        &self,
        relative: &str,
        accessed: Option<TimeModel>,
        modified: Option<TimeModel>,
    ) -> Result<(), ProviderError> {
        self.0.set_times(relative, accessed, modified)
    }

    fn set_mode(&self, relative: &str, mode: u32) -> Result<(), ProviderError> {
        self.0.set_mode(relative, mode)
    }

    fn set_readonly(&self, relative: &str, readonly: bool) -> Result<(), ProviderError> {
        self.0.set_readonly(relative, readonly)
    }

    fn statvfs(&self, relative: &str) -> Result<VfsStat, ProviderError> {
        self.0.statvfs(relative)
    }
}

struct Held {
    file: Object<dyn File>,
    append: bool,
    counts: Arc<Counts>,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.counts.open.fetch_sub(1, Ordering::SeqCst);
    }
}

impl File for Held {
    fn read_at(&self, offset: u64, dst: &mut [u8]) -> Result<u64, ProviderError> {
        self.file.read_at(offset, dst)
    }

    fn write_at(&self, offset: u64, data: &[u8]) -> Result<u64, ProviderError> {
        // An append goes to the end of the file, whatever the offset says.
        let at = if self.append {
            self.file.stat()?.size
        } else {
            offset
        };
        if at + data.len() as u64 > self.counts.room.load(Ordering::SeqCst) {
            return Err(bohio_api::files::failure(
                bohio_api::files::word::IO,
                "the test's disk is full",
            ));
        }
        let wrote = self.file.write_at(offset, data)?;
        if self.counts.fails_after.swap(false, Ordering::SeqCst) {
            return Err(bohio_api::files::failure(
                bohio_api::files::word::IO,
                "the test's disk failed after the write",
            ));
        }
        Ok(wrote)
    }

    fn set_len(&self, len: u64) -> Result<(), ProviderError> {
        self.file.set_len(len)
    }

    fn sync(&self) -> Result<(), ProviderError> {
        self.file.sync()
    }

    fn stat(&self) -> Result<FileStat, ProviderError> {
        self.file.stat()
    }

    fn set_modified(&self, time: TimeModel) -> Result<(), ProviderError> {
        self.file.set_modified(time)
    }

    fn set_mode(&self, mode: u32) -> Result<(), ProviderError> {
        self.file.set_mode(mode)
    }
}
