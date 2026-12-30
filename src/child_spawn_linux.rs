//! Children by `posix_spawn`, which borrows the memory of this process until the child runs its
//! program. A fork copies the page tables, and then every page this process writes to: 10 ms and
//! more for each child of a large test file. std's `Command` forks for a new session, for
//! descriptors beyond stderr, and to search the PATH of a given environment.
use super::{Channel, Spawned};
use crate::child_stdio::{self, Extra};
use crate::reachable::Reachable;
use serde_json::Value;
use std::ffi::{CStr, CString};
use std::io::{Error, Result};
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::UnixStream;
use std::path::Path;

/// The descriptors of the child by number, and where each comes from.
type Moves = Vec<(i32, OwnedFd)>;

/// Start the child `request` describes. The second value has the parent's ends of its pipes beyond
/// stderr.
pub(crate) fn start(request: &Value, channel: Option<Channel>) -> Result<(Spawned, Vec<Extra>)> {
    let place = child_stdio::channel(request).unwrap_or_default();
    let told = channel.as_ref().map(|channel| channel.environment(place));
    let mut child = Spawned::default();
    let mut moves = standard(request, &mut child)?;
    let beyond = child_stdio::beyond_stderr(request, channel.map(|channel| channel.end))?;
    moves.extend(beyond.moves);
    let environment = environment(&request["env"], told.into_iter().flatten());
    let program = Program::new(request, environment)?;
    let folder = request["cwd"].as_str();
    let folder = folder.map(|path| Reachable::new(path.into()));
    let actions = Actions::new(&moves, folder.as_deref())?;
    let attributes = Attributes::new(request["detached"].as_bool().unwrap_or(false))?;
    child.pid = program.start(&actions, &attributes)? as u32;
    Ok((child, beyond.extras))
}

/// A call that returns its error number.
fn check(code: i32) -> Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(Error::from_raw_os_error(code))
    }
}

/// Stdin, stdout and stderr. An inherited one has its number already.
fn standard(request: &Value, child: &mut Spawned) -> Result<Moves> {
    let above = child_stdio::count(request);
    let mut moves = Moves::new();
    for fd in 0..3 {
        if let Some(from) = source(request, fd, child)? {
            // a number of the child's own would be overwritten before it is copied
            moves.push((fd as i32, child_stdio::reserve(from.as_raw_fd(), above)?));
        }
    }
    Ok(moves)
}

fn source(request: &Value, fd: usize, child: &mut Spawned) -> Result<Option<OwnedFd>> {
    if let Some(given) = request["stdio"][fd].as_i64() {
        let given = i32::try_from(given).unwrap_or(-1);
        return child_stdio::reserve(given, 3).map(Some);
    }
    match crate::process_compat::stdio_mode(request, fd) {
        "inherit" => Ok(None),
        "ignore" => null().map(Some),
        _ => pipe(fd, child).map(Some),
    }
}

fn null() -> Result<OwnedFd> {
    let mut options = std::fs::OpenOptions::new();
    Ok(options.read(true).write(true).open("/dev/null")?.into())
}

/// The child's end; the parent's goes to `child`. As in Node, it is a pair of sockets.
fn pipe(fd: usize, child: &mut Spawned) -> Result<OwnedFd> {
    let (parent, end) = UnixStream::pair()?;
    let parent = OwnedFd::from(parent);
    match fd {
        0 => child.stdin = Some(parent.into()),
        1 => child.stdout = Some(parent.into()),
        _ => child.stderr = Some(parent.into()),
    }
    Ok(end.into())
}

type Variables = Vec<(Vec<u8>, Vec<u8>)>;

/// The variables of `given`, or without one those of this process; `added` replaces its own.
fn environment(given: &Value, added: impl Iterator<Item = (&'static str, String)>) -> Variables {
    let mut variables: Variables = match given.as_object() {
        Some(given) => given
            .iter()
            .map(|(name, value)| {
                let value = value.as_str().unwrap_or_default();
                (name.clone().into_bytes(), value.as_bytes().to_vec())
            })
            .collect(),
        None => std::env::vars_os()
            .map(|(name, value)| (name.into_vec(), value.into_vec()))
            .collect(),
    };
    for (name, value) in added {
        variables.retain(|(other, _)| other != name.as_bytes());
        variables.push((name.into(), value.into_bytes()));
    }
    variables
}

/// A list of C strings, which ends with a null pointer.
struct Strings(Vec<CString>);
impl Strings {
    fn pointers(&self) -> Vec<*mut libc::c_char> {
        let all = self.0.iter().map(|text| text.as_ptr().cast_mut());
        all.chain([std::ptr::null_mut()]).collect()
    }
}

struct Program {
    /// Where it can be, in the order of the PATH.
    places: Vec<CString>,
    arguments: Strings,
    environment: Strings,
}
impl Program {
    fn new(request: &Value, variables: Variables) -> Result<Self> {
        let file = request["file"].as_str().unwrap_or_default();
        let path = variables.iter().find(|(name, _)| name == b"PATH");
        let path = path.map_or(&b"/bin:/usr/bin"[..], |(_, value)| value);
        let name = request["argv0"].as_str().unwrap_or(file);
        let arguments = request["args"].as_array().into_iter().flatten();
        let arguments = arguments.map(|argument| argument.as_str().unwrap_or_default());
        Ok(Self {
            places: places(file.as_bytes(), path)?,
            arguments: Strings(
                [name]
                    .into_iter()
                    .chain(arguments)
                    .map(CString::new)
                    .collect::<std::result::Result<_, _>>()?,
            ),
            environment: Strings(
                variables
                    .into_iter()
                    .map(|(name, value)| CString::new([&name[..], b"=", &value].concat()))
                    .collect::<std::result::Result<_, _>>()?,
            ),
        })
    }
    /// The first place that has the program, as execvp looks for it: one that may not be run is
    /// passed over, but it is the error when no other place has it.
    fn start(&self, actions: &Actions, attributes: &Attributes) -> Result<i32> {
        let mut missing = Error::from_raw_os_error(libc::ENOENT);
        for place in &self.places {
            match self.start_at(place, actions, attributes) {
                Err(error) if passed_over(&error) => {
                    if missing.raw_os_error() != Some(libc::EACCES) {
                        missing = error;
                    }
                }
                started => return started,
            }
        }
        Err(missing)
    }
    fn start_at(&self, place: &CStr, actions: &Actions, attributes: &Attributes) -> Result<i32> {
        let arguments = self.arguments.pointers();
        let started = self.call(place, &arguments, actions, attributes);
        match started {
            // a script without a first line that names its interpreter
            Err(error) if error.raw_os_error() == Some(libc::ENOEXEC) => {
                let shell = c"/bin/sh";
                let head = [shell.as_ptr().cast_mut(), place.as_ptr().cast_mut()];
                let arguments = [&head, &arguments[1..]].concat();
                self.call(shell, &arguments, actions, attributes)
            }
            started => started,
        }
    }
    fn call(
        &self,
        place: &CStr,
        arguments: &[*mut libc::c_char],
        actions: &Actions,
        attributes: &Attributes,
    ) -> Result<i32> {
        let environment = self.environment.pointers();
        let mut pid = 0;
        // SAFETY: the lists end with a null pointer, and all that they point to outlives the call.
        check(unsafe {
            libc::posix_spawn(
                &mut pid,
                place.as_ptr(),
                &actions.0,
                &attributes.0,
                arguments.as_ptr(),
                environment.as_ptr(),
            )
        })?;
        Ok(pid)
    }
}

fn passed_over(error: &Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EACCES | libc::ENOENT | libc::ENOTDIR)
    )
}

/// A name with a slash is a path. Another one is looked for in the directories of `path`; an empty
/// one there is the working directory, where the name is enough.
fn places(file: &[u8], path: &[u8]) -> Result<Vec<CString>> {
    if file.is_empty() || file.contains(&b'/') {
        return Ok(vec![CString::new(file)?]);
    }
    let mut places = Vec::new();
    for directory in path.split(|byte| *byte == b':') {
        let place = executable_path(directory, file)?;
        // a relative one starts at the child's working directory, so only the child can look
        if !directory.starts_with(b"/") || !missing(&place) {
            places.push(place);
        }
    }
    Ok(places)
}

fn executable_path(directory: &[u8], file: &[u8]) -> Result<CString> {
    let slash: &[u8] = if directory.is_empty() { b"" } else { b"/" };
    Ok(CString::new([directory, slash, file].concat())?)
}

/// Nothing is there. A directory that may not be searched is another matter: the start fails with it.
fn missing(place: &CStr) -> bool {
    // SAFETY: a valid C string.
    let found = unsafe { libc::access(place.as_ptr(), libc::F_OK) } == 0;
    !found
        && matches!(
            Error::last_os_error().raw_os_error(),
            Some(libc::ENOENT | libc::ENOTDIR)
        )
}

/// What the child does before it runs its program.
struct Actions(libc::posix_spawn_file_actions_t);
impl Actions {
    fn new(moves: &Moves, cwd: Option<&Path>) -> Result<Self> {
        let mut raw = MaybeUninit::uninit();
        // SAFETY: a successful call initializes the value.
        let mut actions = unsafe {
            check(libc::posix_spawn_file_actions_init(raw.as_mut_ptr()))?;
            Self(raw.assume_init())
        };
        // (first, as the path can start at a descriptor that a move replaces)
        if let Some(cwd) = cwd {
            let cwd = CString::new(cwd.as_os_str().as_bytes())?;
            // SAFETY: the value is initialized, and the call copies the string.
            check(unsafe {
                libc::posix_spawn_file_actions_addchdir_np(&mut actions.0, cwd.as_ptr())
            })?;
        }
        for (fd, from) in moves {
            // SAFETY: the value is initialized; the descriptors are only numbers here.
            check(unsafe {
                libc::posix_spawn_file_actions_adddup2(&mut actions.0, from.as_raw_fd(), *fd)
            })?;
        }
        Ok(actions)
    }
}
impl Drop for Actions {
    fn drop(&mut self) {
        // SAFETY: initialized in `new`, and destroyed once.
        unsafe { libc::posix_spawn_file_actions_destroy(&mut self.0) };
    }
}

struct Attributes(libc::posix_spawnattr_t);
impl Attributes {
    /// As libuv starts a child: every signal has its default action, and none is blocked. A detached
    /// child leads a session of its own, away from the terminal. Any other leads a process group,
    /// which ends with the test file.
    fn new(detached: bool) -> Result<Self> {
        let mut raw = MaybeUninit::uninit();
        // SAFETY: a successful call initializes the value.
        let mut attributes = unsafe {
            check(libc::posix_spawnattr_init(raw.as_mut_ptr()))?;
            Self(raw.assume_init())
        };
        let group = if detached {
            libc::POSIX_SPAWN_SETSID
        } else {
            libc::POSIX_SPAWN_SETPGROUP as libc::c_short
        };
        let signals = libc::POSIX_SPAWN_SETSIGDEF | libc::POSIX_SPAWN_SETSIGMASK;
        let raw = &mut attributes.0;
        // SAFETY: the values are initialized; the signal sets are filled before they are read.
        unsafe {
            check(libc::posix_spawnattr_setflags(
                raw,
                group | signals as libc::c_short,
            ))?;
            check(libc::posix_spawnattr_setpgroup(raw, 0))?;
            let mut set = MaybeUninit::uninit();
            libc::sigemptyset(set.as_mut_ptr());
            check(libc::posix_spawnattr_setsigmask(raw, set.as_ptr()))?;
            libc::sigfillset(set.as_mut_ptr());
            check(libc::posix_spawnattr_setsigdefault(raw, set.as_ptr()))?;
        }
        Ok(attributes)
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: initialized in `new`, and destroyed once.
        unsafe { libc::posix_spawnattr_destroy(&mut self.0) };
    }
}
