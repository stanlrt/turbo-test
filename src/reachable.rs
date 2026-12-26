//! The path of a file call: the one that a test knows, and the one that the system takes for it.
//!
//! In Node a relative path starts at the working directory of the process. Here a test has a working
//! directory of its own (`process.chdir` in src/runtime.js), so its relative paths are made absolute.
//! Linux refuses a path of `PATH_MAX` bytes. A call with such a path starts at the open directory of
//! the test instead (`/proc/self/fd/<fd>/<rest>`). That name lives as long as the call: JavaScript,
//! errors and results have the full path.

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Derefs to the path for the system. It is no `AsRef<Path>`, so that nothing takes that path for the
/// one to show, which is `full()`.
pub(crate) struct Reachable {
    full: PathBuf,
    /// With the directory that it starts at, which stays open for as long.
    short: Option<(PathBuf, Arc<platform::Descriptor>)>,
}

impl Reachable {
    pub(crate) fn new(full: PathBuf) -> Self {
        let short = platform::short(&full);
        Self { full, short }
    }

    pub(crate) fn full(&self) -> &Path {
        &self.full
    }

    /// The full path of `parent`, which is one of `self.ancestors()`.
    pub(crate) fn full_parent<'a>(&'a self, parent: &'a Path) -> &'a Path {
        if self.short.is_none() {
            return parent;
        }
        let below = self.components().count() - parent.components().count();
        self.full.ancestors().nth(below).unwrap_or(parent)
    }
}

impl Deref for Reachable {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.short.as_ref().map_or(&self.full, |(path, _)| path)
    }
}

/// The working directory is that of the process again.
pub(crate) fn reset() {
    platform::reset();
}

/// Make `path` the working directory of the test on this thread. Returns its real path.
pub(crate) fn enter(path: &Path) -> std::io::Result<PathBuf> {
    platform::enter(path)
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::{Arc, Path, PathBuf};

    pub(super) type Descriptor = ();

    pub(super) fn short(_: &Path) -> Option<(PathBuf, Arc<Descriptor>)> {
        None
    }

    pub(super) fn reset() {}

    pub(super) fn enter(path: &Path) -> std::io::Result<PathBuf> {
        crate::canon::canonicalize(path)
    }
}

#[cfg(target_os = "linux")]
#[path = "reachable_linux.rs"]
mod platform;

#[cfg(all(test, target_os = "linux"))]
#[path = "reachable_tests.rs"]
mod tests;
