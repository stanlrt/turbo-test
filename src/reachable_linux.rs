//! The working directory of a test, and the paths that start at it.
use std::cell::RefCell;
use std::ffi::{CString, OsStr, OsString};
use std::io::{Error, Result};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

pub(super) type Descriptor = OwnedFd;

/// A path of this many bytes is refused: the limit counts the null byte at the end.
const TOO_LONG: usize = libc::PATH_MAX as usize;
/// As many links as the system itself follows in one path.
const MOST_LINKS: usize = 40;

struct Folder {
    /// Without links.
    path: PathBuf,
    /// Only of a directory whose path is too long, which cannot be opened by it.
    descriptor: Option<Arc<OwnedFd>>,
}

thread_local! {
    static FOLDER: RefCell<Option<Folder>> = const { RefCell::new(None) };
}

fn is_too_long(path: &Path) -> bool {
    path.as_os_str().len() >= TOO_LONG
}

pub(super) fn reset() {
    let folder = std::env::current_dir().ok().map(|path| Folder {
        path,
        descriptor: None,
    });
    FOLDER.set(folder);
}

pub(super) fn short(full: &Path) -> Option<(PathBuf, Arc<OwnedFd>)> {
    if !is_too_long(full) || !full.is_absolute() {
        return None;
    }
    FOLDER.with_borrow(|folder| {
        let folder = folder.as_ref()?;
        let descriptor = folder.open().ok()?;
        let start = PathBuf::from(format!("/proc/self/fd/{}", descriptor.as_raw_fd()));
        Some((start.join(relative(&folder.path, full)), descriptor))
    })
}

pub(super) fn enter(path: &Path) -> Result<PathBuf> {
    let folder = match crate::canon::canonicalize(path) {
        Err(error) if error.raw_os_error() == Some(libc::ENAMETOOLONG) => walk(path)?,
        real => Folder {
            path: real?,
            descriptor: None,
        },
    };
    let path = folder.path.clone();
    FOLDER.set(Some(folder));
    Ok(path)
}

impl Folder {
    fn open(&self) -> Result<Arc<OwnedFd>> {
        match &self.descriptor {
            Some(descriptor) => Ok(Arc::clone(descriptor)),
            None => open_at(None, self.path.as_os_str()).map(Arc::new),
        }
    }
}

/// `to` as seen from the directory `from`. What follows `from` in it stays as it is written.
pub(super) fn relative(from: &Path, to: &Path) -> PathBuf {
    let bytes = to.as_os_str().as_bytes();
    let below = bytes.strip_prefix(from.as_os_str().as_bytes());
    if let Some([b'/', rest @ ..]) = below {
        let slashes = rest.iter().take_while(|byte| **byte == b'/').count();
        return Path::new(".").join(OsStr::from_bytes(&rest[slashes..]));
    }
    // `from` itself and those above it go by their names, as `.` and `..` can be neither renamed nor
    // removed. Only a path that ends with a dot is the open directory, whatever its name is by now.
    let parent = to
        .parent()
        .filter(|_| from.starts_with(to) && !bytes.ends_with(b"/."));
    let way = match parent.zip(to.file_name()) {
        Some((parent, name)) => steps(from, parent).join(name),
        None => steps(from, to),
    };
    // with a slash or a dot at its end, a path names a folder and nothing else
    match bytes {
        _ if from.starts_with(to) => way,
        [.., b'/'] => way.join(""),
        [.., b'/', b'.'] => way.join("."),
        _ => way,
    }
}

/// The way from one directory to another: up, and then down.
fn steps(from: &Path, to: &Path) -> PathBuf {
    let (mut from, mut to) = (from.components().peekable(), to.components().peekable());
    while from.peek().is_some() && from.peek() == to.peek() {
        from.next();
        to.next();
    }
    let up = from.map(|_| Component::ParentDir);
    [Component::CurDir]
        .into_iter()
        .chain(up)
        .chain(to)
        .collect()
}

fn walk(path: &Path) -> Result<Folder> {
    FOLDER.with_borrow(|folder| {
        let missing = || Error::from_raw_os_error(libc::ENOENT);
        let folder = folder.as_ref().ok_or_else(missing)?;
        let way = relative(&folder.path, &folder.path.join(path));
        let mut walk = Walk {
            at: folder.open()?,
            real: folder.path.clone(),
            left: parts(&way).collect(),
            links: 0,
        };
        while let Some(part) = walk.left.pop() {
            walk.step(&part)?;
        }
        let descriptor = is_too_long(&walk.real).then_some(walk.at);
        Ok(Folder {
            path: walk.real,
            descriptor,
        })
    })
}

/// The names in `path` and its `..`, the last one first.
fn parts(path: &Path) -> impl Iterator<Item = OsString> + '_ {
    let steps = path.components().rev();
    let steps = steps.filter(|part| matches!(part, Component::Normal(_) | Component::ParentDir));
    steps.map(|part| part.as_os_str().to_owned())
}

/// The way to a directory, one name at a time, as the whole path is too long for one call.
struct Walk {
    at: Arc<OwnedFd>,
    /// The path of `at`.
    real: PathBuf,
    /// The names to come, the next one last.
    left: Vec<OsString>,
    links: usize,
}

impl Walk {
    fn step(&mut self, part: &OsStr) -> Result<()> {
        if let Some(target) = link_at(&self.at, part)? {
            return self.follow(&target);
        }
        self.at = Arc::new(open_at(Some(&self.at), part)?);
        if part == ".." {
            self.real.pop();
        } else {
            self.real.push(part);
        }
        Ok(())
    }

    fn follow(&mut self, target: &Path) -> Result<()> {
        self.links += 1;
        if self.links > MOST_LINKS {
            return Err(Error::from_raw_os_error(libc::ELOOP));
        }
        if target.is_absolute() {
            self.real = PathBuf::from("/");
            self.at = Arc::new(open_at(None, self.real.as_os_str())?);
        }
        self.left.extend(parts(target));
        Ok(())
    }
}

/// Open a directory, itself and not where a link leads.
fn open_at(folder: Option<&OwnedFd>, path: &OsStr) -> Result<OwnedFd> {
    let path = CString::new(path.as_bytes())?;
    let at = folder.map_or(libc::AT_FDCWD, AsRawFd::as_raw_fd);
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: the path ends with a null byte, and a new descriptor has no other owner.
    unsafe {
        match libc::openat(at, path.as_ptr(), flags) {
            -1 => Err(Error::last_os_error()),
            fd => Ok(OwnedFd::from_raw_fd(fd)),
        }
    }
}

/// Where the link `name` leads. None for what is no link.
fn link_at(folder: &OwnedFd, name: &OsStr) -> Result<Option<PathBuf>> {
    let name = CString::new(name.as_bytes())?;
    let mut target = vec![0u8; TOO_LONG];
    let (at, room) = (folder.as_raw_fd(), target.len());
    // SAFETY: the name ends with a null byte, and `target` has `room` bytes.
    let length = unsafe { libc::readlinkat(at, name.as_ptr(), target.as_mut_ptr().cast(), room) };
    if let Ok(length) = usize::try_from(length) {
        target.truncate(length);
        return Ok(Some(OsString::from_vec(target).into()));
    }
    let error = Error::last_os_error();
    if error.raw_os_error() == Some(libc::EINVAL) {
        return Ok(None);
    }
    Err(error)
}
