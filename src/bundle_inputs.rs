//! What a cached bundle was made of.
//!
//! A bundle holds many files, and its cache key can name only what is known before bundling: the
//! entry. So every cached bundle ends with a list of its inputs (the files in it, and the paths
//! that were looked at to find them), and is served only while all of them are as they were. The
//! list is a comment on the last line of the bundle's own file: the two are published by one
//! rename and can never be told apart or mixed up. A bundle without a list is not served.
//!
//! On a hit each input costs one `stat`. Its content is read only when its size is the same and
//! its times are not (a package that was installed again, a cache restored on another machine).
//! On Unix the change time gives away an edit that keeps the size and the modification time;
//! Windows has none, so there such an edit is not seen.
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

const MARK: &str = "\n//# turbo-test-inputs=";
/// An edit this soon after another can leave a file with the same times.
const UNSETTLED: Duration = Duration::from_secs(2);
/// How far the clock of a file system can be behind the system's.
const COARSE_CLOCK: Duration = Duration::from_millis(10);

/// The state of one input.
#[derive(Clone, Debug, PartialEq)]
enum State {
    Missing,
    Folder,
    File {
        len: u64,
        /// Modified and changed, in ns; 0 and 0 while an edit could still leave them the same.
        times: (u64, u64),
        hash: u64,
        /// Where the path leads when a link is in it.
        real: Option<String>,
    },
}

/// How an input is, compared with its recorded state.
enum Check {
    Same,
    /// The same content with other times.
    Moved(State),
    Changed,
}

fn nanos(time: SystemTime) -> u64 {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)
}

fn times(meta: &std::fs::Metadata) -> (u64, u64) {
    let modified = meta.modified().map_or(0, nanos);
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        let ns = i128::from(meta.ctime()) * 1_000_000_000 + i128::from(meta.ctime_nsec());
        u64::try_from(ns).unwrap_or(0)
    };
    #[cfg(not(unix))]
    let changed = 0;
    (modified, changed)
}

fn hash(bytes: &[u8]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

fn real_path(path: &Path) -> Option<String> {
    let real = crate::canon::canonicalize(path).ok()?;
    (real != path).then(|| real.to_string_lossy().into_owned())
}

fn is_absent(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

/// The state of `path` now, with the content `read` earlier when it is known. `None` when it
/// cannot be told.
fn observe(path: &Path, read: Option<&[u8]>) -> Option<State> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(error) => return is_absent(&error).then_some(State::Missing),
    };
    if !meta.is_file() {
        return Some(State::Folder);
    }
    let hash = match read {
        Some(bytes) => hash(bytes),
        None => hash(&std::fs::read(path).ok()?),
    };
    let (modified, changed) = times(&meta);
    let settled = nanos(SystemTime::now() - UNSETTLED) > modified.max(changed);
    Some(State::File {
        len: read.map_or(meta.len(), |bytes| bytes.len() as u64),
        times: if settled { (modified, changed) } else { (0, 0) },
        hash,
        real: real_path(path),
    })
}

fn check(path: &Path, recorded: &State) -> Check {
    let meta = std::fs::metadata(path);
    let same = match (recorded, &meta) {
        (State::Missing, Err(error)) => is_absent(error),
        (State::Folder, Ok(meta)) => !meta.is_file(),
        (State::File { len, .. }, Ok(meta)) if meta.is_file() && meta.len() == *len => {
            return check_file(path, recorded, times(meta));
        }
        _ => false,
    };
    if same {
        Check::Same
    } else {
        Check::Changed
    }
}

/// `check` of a file whose size is the same.
fn check_file(path: &Path, recorded: &State, now: (u64, u64)) -> Check {
    let State::File { times, real, .. } = recorded else {
        return Check::Changed;
    };
    if *times == now && (real.is_none() || *real == real_path(path)) {
        return Check::Same;
    }
    let content = |state: &State| match state {
        State::File { hash, real, .. } => Some((*hash, real.clone())),
        _ => None,
    };
    match observe(path, None) {
        Some(state) if state == *recorded => Check::Same,
        Some(state) if content(&state) == content(recorded) => Check::Moved(state),
        _ => Check::Changed,
    }
}

fn to_json(path: &str, state: &State) -> Value {
    match state {
        State::Missing => json!([path]),
        State::Folder => json!([path, "folder"]),
        State::File {
            len,
            times,
            hash,
            real,
        } => json!([path, len, times.0, times.1, hash, real]),
    }
}

fn file_from_json(entry: &Value) -> Option<State> {
    Some(State::File {
        len: entry[1].as_u64()?,
        times: (entry[2].as_u64()?, entry[3].as_u64()?),
        hash: entry[4].as_u64()?,
        real: entry[5].as_str().map(str::to_string),
    })
}

fn from_json(entry: &Value) -> Option<(String, State)> {
    let path = entry[0].as_str()?.to_string();
    let state = match entry.as_array()?.len() {
        1 => State::Missing,
        2 => State::Folder,
        _ => file_from_json(entry)?,
    };
    Some((path, state))
}

/// The inputs of a bundle while it is made.
pub(crate) struct Inputs {
    started: SystemTime,
    /// `None`: its state cannot be told, so the bundle is not cached.
    seen: BTreeMap<PathBuf, Option<State>>,
}

impl Inputs {
    pub(crate) fn new() -> Self {
        Inputs {
            started: SystemTime::now(),
            seen: BTreeMap::new(),
        }
    }

    /// A path that was looked at just now.
    pub(crate) fn add(&mut self, path: &Path) {
        if !self.seen.contains_key(path) {
            self.seen.insert(path.to_path_buf(), observe(path, None));
        }
    }

    /// A file whose content was read as `bytes`.
    pub(crate) fn add_read(&mut self, path: &Path, bytes: &[u8]) {
        let state = observe(path, Some(bytes));
        self.seen.insert(path.to_path_buf(), state);
    }

    /// The manifests that can say how the code in `file` is read: those of the folders from it
    /// up to its package's.
    pub(crate) fn add_manifests(&mut self, file: &Path) {
        for folder in file.ancestors().skip(1) {
            let manifest = folder.join("package.json");
            self.add(&manifest);
            if !matches!(self.seen.get(&manifest), Some(Some(State::Missing))) {
                break;
            }
        }
    }

    /// The inputs named by the metafile esbuild wrote for a run in `root` that began at
    /// `started`, and the paths it tries before the ones it found. `None` when a file changed
    /// since: esbuild may have read it before that.
    pub(crate) fn from_metafile(text: &str, root: &Path, started: SystemTime) -> Option<Self> {
        let meta: Value = serde_json::from_str(text).ok()?;
        let mut inputs = Inputs {
            started,
            seen: BTreeMap::new(),
        };
        for (name, input) in meta["inputs"].as_object()? {
            let file = root.join(name);
            inputs.add(&file);
            inputs.add_manifests(&file);
            for import in input["imports"].as_array()? {
                inputs.add_import(&file, root, import);
            }
        }
        inputs.is_unchanged().then_some(inputs)
    }

    fn add_import(&mut self, importer: &Path, root: &Path, import: &Value) {
        if import["external"].as_bool() == Some(true) {
            return;
        }
        let found = root.join(import["path"].as_str().unwrap_or_default());
        let original = import["original"].as_str().unwrap_or_default();
        if original.starts_with('.') {
            let named = importer.parent().unwrap_or(root).join(original);
            self.add(&named); // when it is a link, where it leads
            if !named.is_file() {
                self.add_tries(&named);
            }
        } else {
            // an alias: only what it led to is known
            self.add_tries(&found.with_extension(""));
        }
        self.add(&found);
    }

    /// Every path esbuild tries for an import of `base` without an extension.
    fn add_tries(&mut self, base: &Path) {
        const EXTENSIONS: [&str; 6] = [".tsx", ".ts", ".jsx", ".js", ".css", ".json"];
        self.add(base);
        self.add(&base.join("package.json"));
        for extension in EXTENSIONS {
            let mut file = base.as_os_str().to_os_string();
            file.push(extension);
            self.add(Path::new(&file));
            self.add(&base.join(format!("index{extension}")));
        }
    }

    /// The tsconfig esbuild used for `file`, with what it extends, and the nearer ones that are
    /// not there.
    pub(crate) fn add_tsconfig(&mut self, file: &Path, tsconfig: &Path) {
        for folder in file.ancestors().skip(1) {
            let nearest = folder.join("tsconfig.json");
            self.add(&nearest);
            if nearest == tsconfig {
                break;
            }
        }
        for config in crate::ts_cjs_interop::chain(tsconfig) {
            self.add(&config);
        }
    }

    fn is_unchanged(&self) -> bool {
        let limit = nanos(self.started - COARSE_CLOCK);
        let files = self.seen.keys();
        let mut changes = files.filter_map(|path| std::fs::metadata(path).ok());
        changes.all(|meta| {
            let (modified, changed) = times(&meta);
            meta.is_dir() || modified.max(changed) < limit
        })
    }

    /// The comment that ends the bundle.
    fn trailer(&self) -> Option<String> {
        let mut entries = Vec::with_capacity(self.seen.len());
        for (path, state) in &self.seen {
            entries.push(to_json(path.to_str()?, state.as_ref()?));
        }
        Some(trailer(entries))
    }
}

fn trailer(entries: Vec<Value>) -> String {
    let list = Value::from(entries).to_string();
    // the two characters JSON leaves as they are and a JavaScript comment ends at
    let list = list.replace('\u{2028}', "\\u2028");
    format!("{MARK}{}", list.replace('\u{2029}', "\\u2029"))
}

/// The bundle cached at `cache`, unless one of its inputs changed.
pub(crate) fn read(cache: &Path) -> Option<String> {
    let mut text = std::fs::read_to_string(cache).ok()?;
    let at = text.rfind(MARK)?;
    let list: Vec<Value> = serde_json::from_str(&text[at + MARK.len()..]).ok()?;
    let entries = list.iter().map(current).collect::<Option<Vec<Value>>>()?;
    text.truncate(at);
    if entries != list {
        // the next run compares times again
        crate::runner::write_atomic(cache, &format!("{text}{}", trailer(entries)));
    }
    Some(text)
}

/// The entry of an input as it is now, `None` when it changed.
fn current(entry: &Value) -> Option<Value> {
    let (path, state) = from_json(entry)?;
    match check(Path::new(&path), &state) {
        Check::Same => Some(entry.clone()),
        Check::Moved(state) => Some(to_json(&path, &state)),
        Check::Changed => None,
    }
}

/// Cache `code`, made of `inputs`, at `cache`.
pub(crate) fn write(cache: &Path, code: &str, inputs: &Inputs) {
    if let Some(trailer) = inputs.trailer() {
        crate::runner::write_atomic(cache, &format!("{code}{trailer}"));
    }
}

/// End the bundle in the file `bundle`, which is not published yet, with `inputs`.
pub(crate) fn append(bundle: &Path, inputs: &Inputs) {
    use std::io::Write;
    let file = std::fs::OpenOptions::new().append(true).open(bundle);
    if let (Ok(mut file), Some(trailer)) = (file, inputs.trailer()) {
        // a cut-off list does not parse, and then the bundle is not served
        let _ = file.write_all(trailer.as_bytes());
    }
}

#[cfg(all(test, unix))]
#[path = "bundle_inputs_tests.rs"]
mod tests;
