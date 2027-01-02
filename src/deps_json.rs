//! `--deps-json <file>`: what every test file that ran depends on, as a documented, versioned
//! list for other programs (docs/CLI.md).
//!
//! The fingerprints are the ones `--since-last-run` records ([`crate::run_history`]). This module
//! adds what its history does not need: the files read through `fs`, the ways a test can reach
//! something no list can name (a child process, a socket, an addon, ...), and the files inside
//! bundled packages. They travel with the fingerprints under [`MARK`] keys, which the history
//! drops. An unknown way out must make a list incomplete, never silently short.
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::cli::FileResult;
use crate::run_history::{self, Fingerprints, CANDIDATE, MISSING, RESOLUTION, UNRESOLVED};

const VERSION: u64 = 1;
/// The environment variable that hands the list's path from the launcher to the runner.
pub(crate) const TARGET: &str = "TURBO_DEPS_JSON";
/// Prefix of the keys only this list reads.
pub(crate) const MARK: &str = "<turbo-test:list>:";
const READ: &str = "<turbo-test:list>:read:";
const CONFIG: &str = "<turbo-test:list>:config:";
const INCOMPLETE: &str = "<turbo-test:list>:incomplete:";

static TRACING: AtomicBool = AtomicBool::new(false);
thread_local! {
    /// The new folders the running test file made: what is in them depends on nothing outside.
    static OWN: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
    /// The descriptors it opened.
    static OPENED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    /// What it copied from elsewhere into a folder of its own, with the times and the mode.
    static COPIED: RefCell<HashSet<PathBuf>> = RefCell::new(HashSet::new());
    /// Whether it moved or linked something after that: a copy can then be at any path.
    static MOVED: Cell<bool> = const { Cell::new(false) };
    /// Its snapshot file.
    static SNAPSHOT: RefCell<PathBuf> = const { RefCell::new(PathBuf::new()) };
}

pub(crate) fn tracing() -> bool {
    TRACING.load(Ordering::Relaxed)
}

/// Start with a test file, forgetting what the previous one made.
pub(crate) fn begin(file: &Path) {
    OWN.with(|own| own.borrow_mut().clear());
    OPENED.with(|opened| opened.borrow_mut().clear());
    COPIED.with(|copied| copied.borrow_mut().clear());
    MOVED.set(false);
    let snapshot = crate::resolved_config::snapshot_path(&crate::vite_watch::absolute(file));
    SNAPSHOT.with(|known| *known.borrow_mut() = snapshot.unwrap_or_default());
}

/// The running test file's list has a gap, for this reason.
pub(crate) fn incomplete(reason: &str) {
    if tracing() {
        run_history::mark(format!("{INCOMPLETE}{reason}"), String::new);
    }
}

/// Mark the run's own inputs (configuration, global setup) in a test file's fingerprints.
pub(crate) fn mark_configs(deps: &mut Fingerprints, global: &Fingerprints) {
    if tracing() {
        let paths = global.keys().filter(|key| !key.starts_with(MARK));
        deps.extend(paths.map(|path| (format!("{CONFIG}{path}"), String::new())));
    }
}

/// Give every result that has a list a gap.
pub(crate) fn mark_all(results: &mut [FileResult], reason: &str) {
    if !tracing() {
        return;
    }
    for deps in results.iter_mut().filter_map(|r| r.dependencies.as_mut()) {
        deps.insert(format!("{INCOMPLETE}{reason}"), String::new());
    }
}

// ---- what a test does through natives ----

/// What a call of a native means for the list.
#[derive(Clone, Copy)]
enum Way {
    /// Depends on no file, or the resolver records what it loads.
    Known,
    /// Reaches something the list cannot name.
    Out(&'static str),
    /// Reaches it too, unless the operation (argument 0) only resets or polls the transport.
    Operation(&'static str),
    /// Reaches it for this operation (argument 0) only.
    Only(&'static str, &'static str),
    /// Reads the file at argument 0, or looks whether it is there.
    Read,
    /// Depends on more of argument 0 than its content (its times, mode or links).
    Metadata,
    /// The same, of a link itself.
    LinkMetadata,
    /// Either of the two: argument 1 says whether it is of a link itself.
    Stat,
    /// Makes argument 0 the working directory. The relative paths after it are not followed.
    Enter,
    /// Lists the folder at argument 0.
    Folder,
    /// `open` of argument 0 with the flags of argument 1; returns a descriptor.
    Open,
    /// Reads or writes the descriptor at argument 0.
    Descriptor,
    /// The operation (argument 0) on the descriptor at argument 1.
    DescriptorOperation,
    /// Makes, changes or removes argument 0.
    Change,
    /// Copies the file at argument 0 to argument 1.
    Copy,
    /// Moves argument 0 to argument 1, or makes the second name of one file.
    Move,
    /// Makes a link to argument 0 at argument 1.
    Link,
    /// Makes a new folder whose path begins with argument 0, and returns its path.
    NewFolder,
}

const PROGRAMS: &str = "starts programs";
const SOCKETS: &str = "uses sockets or HTTP";
const FOLDERS: &str = "lists folders";
const METADATA: &str = "reads file metadata";
const SPECIAL: &str = "reads something that is not a regular file";
const CHANGES: &str = "changes files outside a temporary folder of its own";
const ADDON: &str = "loads a native addon";
const FONTS: &str = "paints with the fonts of the system";
const HOOKS: &str = "registers module hooks";
const VITE: &str = "loads modules through Vite";
const NAMES: &str = "uses a file name that is not UTF-8";
const DESCRIPTOR: &str = "uses a file descriptor it did not open";

/// The natives that can leave the module graph.
const WAYS: [(&str, Way); 53] = [
    ("__ttSpawnSync", Way::Out(PROGRAMS)),
    ("__ttAsyncProcess", Way::Operation(PROGRAMS)),
    ("__ttTcp", Way::Operation(SOCKETS)),
    ("__ttFsWatch", Way::Out("watches files")),
    ("__ttLegacyAddonRequest", Way::Out(ADDON)),
    ("__ttRasterPaint", Way::Out(FONTS)),
    ("__fs_readdir", Way::Folder),
    ("__fs_stat", Way::Stat),
    ("__fs_access", Way::Metadata),
    ("__fs_realpath", Way::Metadata),
    ("__fs_readlink", Way::LinkMetadata),
    ("__fs_existsSync", Way::Read),
    ("__fs_readFile", Way::Read),
    ("__fs_open", Way::Open),
    ("__fs_read", Way::Descriptor),
    ("__fs_write", Way::Descriptor),
    ("__fs_fdOp", Way::DescriptorOperation),
    ("__fs_writeFile", Way::Change),
    ("__fs_chmod", Way::Change),
    ("__fs_mkdir", Way::Change),
    ("__fs_remove", Way::Change),
    ("__fs_copyFile", Way::Copy),
    ("__fs_rename", Way::Move),
    ("__fs_symlinkSync", Way::Link),
    ("__ttDns", Way::Operation(SOCKETS)),
    ("__ttDatagram", Way::Out(SOCKETS)),
    ("__ttProcessDlopen", Way::Out(ADDON)),
    ("__ttSqlite", Way::Out("uses a database")),
    ("__ttKill", Way::Out("signals other processes")),
    ("__ttStdinRead", Way::Out("reads the standard input")),
    // what a worker does is recorded nowhere: the records belong to the thread of the test file
    ("__ttThreadStart", Way::Out("runs a worker thread")),
    // while hooks are on, modules load without the resolver
    ("__ttHooksOn", Way::Out(HOOKS)),
    ("__ttNodeFile", Way::Out(HOOKS)),
    ("__ttNodePackage", Way::Out(HOOKS)),
    ("__ttNodePackageType", Way::Out(HOOKS)),
    ("__ttNodeModule", Way::Out(HOOKS)),
    ("__ttViteRequest", Way::Out(VITE)),
    ("__ttViteFetch", Way::Out(VITE)),
    ("__ttViteResolve", Way::Out(VITE)),
    ("__ttViteCompile", Way::Out(VITE)),
    ("__ttViteCompileHandle", Way::Out(VITE)),
    ("__ttHeapFacts", Way::Only("write snapshot", CHANGES)),
    (
        "__ttOsFacts",
        Way::Only("user", "reads the account of the user"),
    ),
    ("__ttChdir", Way::Enter),
    ("__fs_statfs", Way::Out(METADATA)),
    ("__fs_utimes", Way::Change),
    ("__fs_chown", Way::Change),
    ("__fs_futimes", Way::Out(CHANGES)),
    ("__fs_fchown", Way::Out(CHANGES)),
    ("__fs_link", Way::Move),
    // only a pipe, a socket or a terminal is waited for
    ("__ttFsWaitOpen", Way::Out(SPECIAL)),
    ("__ttFsWaitRead", Way::Descriptor),
    ("__ttFsWaitWrite", Way::Descriptor),
];

/// The natives known to depend on no file, or on files the resolver records when they load. A
/// native in neither list makes a list incomplete: one added later must be placed first.
const KNOWN: [&str; 150] = [
    // loading: every path goes through the resolver
    "__ttAsyncDone",
    "__ttAsyncEnd",
    "__ttAsyncNeed",
    "__ttAsyncStep",
    "__ttMockMaking",
    "__ttMocksBelow",
    "__ttNativeImport",
    "__ttNodeLoaded",
    "__ttPackageRefusal",
    "__ttRuntimePart",
    "__ttSyncBuiltins",
    "__nativeRequire",
    "__ttCache",
    "__ttImportActual",
    "__ttJestEsmCache",
    "__ttJestEsmDependencies",
    "__ttJestEsmKey",
    "__ttJestEsmLoad",
    "__ttJestEsmNamespace",
    "__ttRegBundled",
    "__ttRegisterMock",
    "__ttRegisterVirtualMock",
    "__ttRequireResolve",
    "__ttRequireStack",
    "__ttResetModules",
    "__ttResolveSpec",
    "__ttRestoreModules",
    "__ttSaveModules",
    "__ttUnmock",
    // values in, values out
    "__ttAesBlocks",
    "__ttBytesToText",
    "__ttConvexCall",
    "__ttConvexDestroy",
    "__ttDeserializer",
    "__ttEncodeInto",
    "__ttIdnaToUnicode",
    "__ttInspectKind",
    "__ttInspectParts",
    "__ttIpcDeserialize",
    "__ttIpcSerialize",
    "__ttIsExternal",
    "__ttIsProxy",
    "__ttMarkUncloneable",
    "__ttNodeHasModuleSyntax",
    "__ttPathBytes",
    "__ttPathOfBytes",
    "__ttRootCertificates",
    "__ttSerializer",
    "__ttStripTypes",
    "__ttTextToBytes",
    "__ttUrlParse",
    "__ttUrlSet",
    "__ttUtf8Length",
    "__ttWebCrypto",
    "__ttWriteText",
    "__ttZlibLevel",
    "__ttZlibLimit",
    "__ttZlibRead",
    "__ttZstdOpen",
    "__fs_openFlags",
    "__ttAesGcm",
    "__ttBlockList",
    "__ttCryptoHashes",
    "__ttDecryptPkcs8",
    "__ttEc",
    "__ttEncryptPkcs8",
    "__ttFastAscii",
    "__ttFastCompare",
    "__ttFastRead",
    "__ttFastWrite",
    "__ttFsGlobMatch",
    "__ttIdnaToAscii",
    "__ttIsIP",
    "__ttIsPromise",
    "__ttLegacyIsNativeError",
    "__ttRandomBytes",
    "__ttRasterFreeze",
    "__ttRsa",
    "__ttSha1",
    "__ttSha256",
    "__ttStructuredClone",
    "__ttTextDecode",
    "__ttTextDecoderId",
    "__ttTextEncoding",
    "__ttV8Deserialize",
    "__ttV8Serialize",
    "__ttX509",
    "__ttZlibClose",
    "__ttZlibOpen",
    "__ttZlibWrite",
    // the state of the isolate and the process
    "__ttCollectGarbage",
    "__ttFactoryFrameGet",
    "__ttFactoryFrameSet",
    "__ttHeapStatistics",
    "__ttLiveLog",
    "__ttLivePassed",
    "__ttLiveSuite",
    "__ttLiveTest",
    "__ttLoopIdle",
    "__ttMemory",
    "__ttNetworkInterfaces",
    "__ttNodeFacts",
    "__ttPriority",
    "__ttProcessEnv",
    "__ttProcessIds",
    "__ttStdinWait",
    "__ttThreadCpuUsage",
    "__ttTtyIs",
    "__ttTtyRaw",
    "__ttTtySize",
    "__ttActivateBackend",
    "__ttAsyncFrameGet",
    "__ttAsyncFrameSet",
    "__ttCallSite",
    "__ttCpuUsage",
    "__ttDrainAsyncHookTasks",
    "__ttHeapUsage",
    "__ttLegacyBindingsChanged",
    "__ttLoadBenchmarkEngine",
    "__ttMoveDocument",
    "__ttPortCreate",
    "__ttPortDetach",
    "__ttPortDetached",
    "__ttPortId",
    "__ttResidentSetSize",
    "__ttResourceUsage",
    "__ttRunMicrotasks",
    "__ttSetPromiseHooks",
    "__ttUmask",
    "__ttUnhandledFrameGet",
    "__ttUnhandledFrameSet",
    "__ttUptime",
    "__ttWrite",
    "log",
    // results of calls that were noted when they started
    "__ttAsyncProcessOutput",
    "__ttDatagramPayload",
    "__ttFsCanWait",
    "__ttFsWaitFinished",
    "__ttFsWaitNext",
    "__ttFsWaitResult",
    // reached only by a worker, and starting one is a gap
    "__ttThreadIsModule",
    "__ttThreadLeave",
    "__ttThreadPost",
    "__ttThreadStop",
    "__ttThreadTake",
    "__ttWireClose",
    "__ttWireClosed",
    "__ttWirePair",
    "__ttWirePost",
    "__ttWireReturn",
    "__ttWireTake",
];

const VM: [&str; 6] = [
    "__ttVmCall",
    "__ttVmCompile",
    "__ttVmCreate",
    "__ttVmFunction",
    "__ttVmNamespace",
    "__ttVmRun",
];

/// Whether somebody has decided what the native `name` means for the list.
#[cfg(test)]
pub(crate) fn is_placed(name: &str) -> bool {
    way_of(name).is_some()
}

/// What calling the native `name` means; `None` when nobody has placed it yet.
fn way_of(name: &str) -> Option<Way> {
    if name == "__fs_mkdtemp" {
        return Some(Way::NewFolder);
    }
    // `vm` runs code the test already has; its imports go through the resolver
    let known = KNOWN.contains(&name) || VM.contains(&name);
    let way = WAYS.iter().find(|(way, _)| *way == name);
    way.map(|(_, way)| *way).or(known.then_some(Way::Known))
}

/// The native to bind as `name`: itself, or while a list is recorded and `name` is not known to
/// be harmless, a function that notes the call first. The one place that sees them all.
pub(crate) fn watched<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    name: &str,
    native: v8::Local<'s, v8::Function>,
) -> v8::Local<'s, v8::Function> {
    if !tracing() || matches!(way_of(name), Some(Way::Known)) {
        return native;
    }
    let name = v8::String::new(scope, name).expect("a short name");
    let data = v8::Array::new_with_elements(scope, &[native.into(), name.into()]);
    v8::Function::builder(crate::native_guard::guarded(call_watched))
        .data(data.into())
        .build(scope)
        .expect("a function of the running context")
}

fn call_watched(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let data = v8::Local::<v8::Array>::try_from(args.data()).expect("set by `watched`");
    let native = data.get_index(scope, 0).expect("the native");
    let native = v8::Local::<v8::Function>::try_from(native).expect("the native");
    let name = data.get_index(scope, 1).expect("its name");
    let way = way_of(&name.to_rust_string_lossy(scope));
    let first = text_of(scope, args.get(0));
    // (it can be the whole content of a file, which says nothing here)
    let second = match way {
        Some(
            Way::Stat | Way::Open | Way::DescriptorOperation | Way::Copy | Way::Move | Way::Link,
        ) => text_of(scope, args.get(1)),
        _ => String::new(),
    };
    before(way, &first, &second);
    let list: Vec<_> = (0..args.length()).map(|i| args.get(i)).collect();
    let made = native.call(scope, args.this().into(), &list);
    if matches!(way, Some(Way::Open | Way::NewFolder)) {
        let text = made.map(|made| text_of(scope, made));
        after(way, &first, text.as_deref());
    }
    if let Some(made) = made {
        rv.set(made);
    }
}

/// An argument as text. A list is text too, so a file name that is none makes it incomplete.
fn text_of(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> String {
    let path = crate::fs_path::plain(scope, value);
    path.into_os_string().into_string().unwrap_or_else(|name| {
        incomplete(NAMES);
        name.to_string_lossy().into_owned()
    })
}

fn before(way: Option<Way>, first: &str, second: &str) {
    let path = Path::new(first);
    match way {
        None => incomplete("uses a function that is not recorded yet"),
        Some(Way::Out(reason)) => incomplete(reason),
        Some(Way::Operation(reason)) => operation(reason, first),
        Some(Way::Only(operation, reason)) if first == operation => incomplete(reason),
        Some(Way::Read) => read(path),
        Some(Way::Open) => open(path, second),
        Some(way) => before_look_or_change(way, path, second),
    }
}

fn before_look_or_change(way: Way, path: &Path, second: &str) {
    match way {
        Way::Metadata => metadata(path, is_missing(path)),
        Way::Enter if is_missing(path) => read(path),
        Way::Enter => incomplete(METADATA),
        Way::Stat if second != "true" => metadata(path, is_missing(path)),
        Way::Stat | Way::LinkMetadata => metadata(path, is_absent(path)),
        _ => before_change(way, path, second),
    }
}

/// The ways of [`before`] that change files, or act on open ones.
fn before_change(way: Way, path: &Path, second: &str) {
    match way {
        Way::Folder => unless_own(path, FOLDERS),
        Way::Change => change(path),
        Way::Copy => {
            read(path);
            change(Path::new(second));
            if !is_own(path) || is_copied(path) {
                let copy = destination(&absolute(Path::new(second)));
                COPIED.with(|copied| copied.borrow_mut().insert(copy));
            }
        }
        Way::Move => {
            change(path);
            change(Path::new(second));
            MOVED.set(COPIED.with(|copied| !copied.borrow().is_empty()));
        }
        Way::Link => link(path, Path::new(second)),
        Way::Descriptor => descriptor(&path.to_string_lossy()),
        Way::DescriptorOperation => descriptor_operation(&path.to_string_lossy(), second),
        _ => {}
    }
}

/// `made`: what the call returned, `None` when it failed.
fn after(way: Option<Way>, first: &str, made: Option<&str>) {
    match (way, made) {
        (Some(Way::Open), Some(descriptor)) => {
            OPENED.with(|opened| opened.borrow_mut().insert(descriptor.into()));
        }
        (Some(Way::NewFolder), Some(folder)) => new_folder(folder),
        // whether it can be made depends on the folder it goes in
        (Some(Way::NewFolder), None) => change(Path::new(first)),
        _ => {}
    }
}

fn operation(reason: &str, operation: &str) {
    if !matches!(operation, "reset" | "poll") {
        incomplete(reason);
    }
}

fn unless_own(path: &Path, reason: &str) {
    if !is_own(path) {
        incomplete(reason);
    }
}

/// A folder in the system's temporary folder is new in every run. One made elsewhere is too, but
/// that it could be made depends on the folder it is in.
fn new_folder(folder: &str) {
    let real = crate::vite_watch::absolute(Path::new(folder));
    let system = crate::vite_watch::absolute(&std::env::temp_dir());
    if real.parent() != Some(&system) {
        unless_own(&real, CHANGES);
    }
    OWN.with(|own| own.borrow_mut().insert(real));
}

/// Whether a change works, and what it leaves, depends on what was there before: only in a
/// folder of its own does the test know. The runner's own snapshot file is listed as such.
fn change(path: &Path) {
    let snapshot = SNAPSHOT.with(|snapshot| {
        let snapshot = snapshot.borrow();
        path == *snapshot || Some(path) == snapshot.parent()
    });
    if !snapshot {
        unless_own(path, CHANGES);
    }
}

/// A link in a folder of its own must not lead out of it: what is behind it is not its own.
fn link(target: &Path, path: &Path) {
    change(path);
    let folder = path.parent().unwrap_or(Path::new("."));
    unless_own(&folder.join(target), CHANGES);
}

fn open(path: &Path, flags: &str) {
    let changing = libc::O_WRONLY | libc::O_RDWR | libc::O_CREAT | libc::O_TRUNC;
    if flags.parse().is_ok_and(|flags: i32| flags & changing == 0) {
        read(path);
    } else {
        change(path);
    }
}

/// 1 and 2 are the output of the run.
fn descriptor(descriptor: &str) {
    let opened = OPENED.with(|opened| opened.borrow().contains(descriptor));
    if !opened && !matches!(descriptor, "1" | "2") {
        incomplete(DESCRIPTOR);
    }
}

fn descriptor_operation(operation: &str, of: &str) {
    match operation {
        "close" => {
            descriptor(of);
            OPENED.with(|opened| opened.borrow_mut().remove(of));
        }
        "fsync" | "fdatasync" => descriptor(of),
        _ => incomplete(METADATA),
    }
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn is_copied(path: &Path) -> bool {
    MOVED.get() || COPIED.with(|copied| copied.borrow().contains(&destination(&absolute(path))))
}

/// Whether `path` is inside a folder the running test file made itself.
fn is_own(path: &Path) -> bool {
    let path = absolute(path);
    let mut above = path.ancestors();
    let real = above.find_map(|dir| crate::canon::canonicalize(dir).ok());
    OWN.with(|own| {
        let own = own.borrow();
        real.is_some_and(|real| real.ancestors().any(|dir| own.contains(dir)))
    })
}

fn is_missing(path: &Path) -> bool {
    says_missing(std::fs::metadata(path))
}

/// Whether there is not even a link at `path`, wherever it may lead.
fn is_absent(path: &Path) -> bool {
    says_missing(std::fs::symlink_metadata(path))
}

fn says_missing(looked: std::io::Result<std::fs::Metadata>) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let error = looked.err();
    error.is_some_and(|error| matches!(error.kind(), NotFound | NotADirectory))
}

/// The real path of `path`. For one that is not there, the path a file made there would have.
fn destination(path: &Path) -> PathBuf {
    fn follow(path: &Path, links: usize) -> PathBuf {
        if let Ok(real) = crate::canon::canonicalize(path) {
            return real;
        }
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
            return path.to_path_buf();
        };
        let folder = follow(folder, links);
        let path = folder.join(name);
        match std::fs::read_link(&path) {
            Ok(target) if links > 0 => follow(&folder.join(target), links - 1),
            _ => path,
        }
    }
    follow(path, 32)
}

fn read(path: &Path) {
    let path = absolute(path);
    if is_own(&path) {
        return;
    }
    if !path.is_file() && !is_missing(&path) {
        return incomplete(SPECIAL);
    }
    run_history::mark(format!("{READ}{}", path.to_string_lossy()), || state(&path));
}

/// Only that nothing is there can be listed; the rest differs between machines.
fn metadata(path: &Path, missing: bool) {
    if missing {
        read(path);
    } else if is_copied(path) {
        incomplete(METADATA); // of its source
    } else {
        unless_own(path, METADATA);
    }
}

/// A file's fingerprint now, [`MISSING`], or nothing when it cannot be read.
fn state(path: &Path) -> String {
    match run_history::fingerprint(path) {
        Some(print) => print,
        None if is_missing(path) => MISSING.into(),
        None => String::new(),
    }
}

// ---- the list ----

#[derive(Clone, Debug, PartialEq)]
struct Dep {
    kind: &'static str,
    /// `None`: looked for and not there.
    hash: Option<String>,
    /// Where a symbolic link in the path leads.
    target: Option<String>,
}

#[derive(Default)]
struct Test {
    failed: bool,
    why: BTreeSet<String>,
    deps: BTreeMap<String, Dep>,
}

/// What a key of the recorded fingerprints stands for.
enum Entry<'a> {
    Gap(&'a str),
    Read(&'a str),
    Candidate(&'a str),
    Link(&'a str),
    Module(&'a str),
    /// Nothing to list: which inputs are configuration, and the history's own marker of an
    /// unresolved import (the list has a [`Entry::Gap`] with its name).
    Other,
}

impl Entry<'_> {
    fn of(key: &str) -> Entry<'_> {
        type Make = for<'a> fn(&'a str) -> Entry<'a>;
        const PREFIXES: [(&str, Make); 6] = [
            (INCOMPLETE, |reason| Entry::Gap(reason)),
            (READ, |path| Entry::Read(path)),
            (CANDIDATE, |path| Entry::Candidate(path)),
            (RESOLUTION, |path| Entry::Link(path)),
            (CONFIG, |_| Entry::Other),
            (UNRESOLVED, |_| Entry::Other),
        ];
        let mut prefixes = PREFIXES.into_iter();
        let known = prefixes.find_map(|(prefix, make)| key.strip_prefix(prefix).map(make));
        known.unwrap_or(Entry::Module(key))
    }
}

/// A file as it is after the run, and the files its text imports by a relative path.
struct Scanned {
    state: String,
    imports: Vec<PathBuf>,
    /// What resolving them looked for before it found them.
    probed: Vec<PathBuf>,
    /// Why its imports are not all it reads.
    gap: Option<&'static str>,
}

/// The files a tsconfig extends or references (`None`: not found), and what finding them read.
type Linked = (Vec<Option<PathBuf>>, Fingerprints);

/// The list of one run.
pub struct Report {
    target: PathBuf,
    root: PathBuf,
    real_root: PathBuf,
    cache: PathBuf,
    started: u128,
    imports: crate::bundler::RelativeImports,
    scanned: HashMap<PathBuf, Scanned>,
    tsconfigs: HashMap<PathBuf, Linked>,
    /// Paths and their [`destination`].
    destinations: RefCell<HashMap<PathBuf, PathBuf>>,
    tests: BTreeMap<String, Test>,
}

fn nanos(time: SystemTime) -> u128 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

/// The content hash in a fingerprint (`<modification time>:<sha256>`); a marker has none.
fn content_hash(print: &str) -> Option<&str> {
    let (time, hash) = print.split_once(':')?;
    time.parse::<u128>().ok().map(|_| hash)
}

/// The kind of a path that `kind` readers used.
fn kind_of(path: &Path, kind: &'static str) -> &'static str {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if name == "package.json" || name.starts_with("tsconfig") && name.ends_with(".json") {
        "config"
    } else if name.ends_with(".snap") {
        "file"
    } else {
        kind
    }
}

/// Whether `path` may hold code: a package can name a file of any extension, or of none.
fn is_script(path: &Path) -> bool {
    let ext = path.extension().unwrap_or_default().to_string_lossy();
    let data = [
        "json", "node", "wasm", "css", "scss", "sass", "less", "styl", "svg", "png", "jpg", "jpeg",
        "gif", "webp", "snap",
    ];
    !data.contains(&&*ext)
}

fn in_node_modules(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str() == "node_modules")
}

impl Test {
    fn gap(&mut self, reason: &str) {
        self.why.insert(reason.into());
    }

    fn insert(&mut self, name: String, dep: Dep) {
        use std::collections::btree_map::Entry;
        match self.deps.entry(name) {
            Entry::Vacant(entry) => {
                entry.insert(dep);
            }
            Entry::Occupied(mut entry) => {
                let known = entry.get_mut();
                let changed =
                    known.hash != dep.hash || (known.kind == "missing") != (dep.kind == "missing");
                if dep.kind == "config" || known.kind == "file" {
                    *known = dep;
                }
                if changed {
                    self.why.insert("a file changed during the run".into());
                }
            }
        }
    }
}

impl Report {
    /// The list `--deps-json` asked for. The variable is taken out of the environment: a
    /// turbo-test that a test starts must not write to the same file.
    pub(crate) fn requested() -> Option<Report> {
        let target = PathBuf::from(std::env::var_os(TARGET)?);
        std::env::remove_var(TARGET);
        TRACING.store(true, Ordering::Relaxed);
        forget(&target);
        let root = std::env::var_os("TURBO_RUN_HISTORY_ROOT").map(PathBuf::from);
        Some(Report::new(target, root.unwrap_or_default()))
    }

    fn new(target: PathBuf, root: PathBuf) -> Report {
        let real =
            |path: &Path| crate::canon::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        Report {
            real_root: real(&root),
            cache: real(&crate::runner::cache_dir()),
            started: nanos(SystemTime::now()),
            imports: crate::bundler::RelativeImports::new(),
            scanned: HashMap::new(),
            tsconfigs: HashMap::new(),
            destinations: RefCell::default(),
            tests: BTreeMap::new(),
            target,
            root,
        }
    }

    /// `path` as the list names it: relative to the root with `/`, absolute outside it.
    fn name(&self, path: &Path) -> String {
        let inside = path
            .strip_prefix(&self.root)
            .or_else(|_| path.strip_prefix(&self.real_root));
        let name = inside.unwrap_or(path).to_string_lossy();
        name.replace(std::path::MAIN_SEPARATOR, "/")
    }

    /// Add the results of a project's run, `files[result.idx]` being their test files.
    pub(crate) fn add(&mut self, files: &[PathBuf], results: &[FileResult]) {
        for result in results {
            let (Some(file), Some(deps)) = (files.get(result.idx), &result.dependencies) else {
                continue;
            };
            let file = crate::vite_watch::absolute(file);
            let name = self.name(&file);
            // a file that ran in several projects has one entry
            let mut test = self.tests.remove(&name).unwrap_or_default();
            test.failed |= result.failed_file || !result.unhandled_errors.is_empty();
            partial_reasons(&mut test, &file, result);
            self.add_deps(&mut test, deps);
            self.add_configs(&mut test, &file);
            self.tests.insert(name, test);
        }
    }

    fn add_deps(&mut self, test: &mut Test, deps: &Fingerprints) {
        self.add_entries(test, deps);
        self.add_package_files(test, deps);
    }

    fn add_entries(&mut self, test: &mut Test, deps: &Fingerprints) {
        // in a fixed order: which of two states of a changed file is listed must not vary
        for (key, value) in deps.iter().collect::<BTreeMap<_, _>>() {
            match Entry::of(key) {
                Entry::Gap(reason) => test.gap(reason),
                Entry::Read(path) => self.add_file(test, Path::new(path), value, "file"),
                Entry::Candidate(path) => self.add_candidate(test, Path::new(path), value),
                Entry::Link(path) => self.add_link(test, Path::new(path), value, deps),
                Entry::Module(path) => self.add_module(test, Path::new(path), value, deps),
                Entry::Other => {}
            }
        }
    }

    fn add_module(&self, test: &mut Test, path: &Path, value: &str, deps: &Fingerprints) {
        if path.as_os_str().is_empty() {
            return; // the run's own inputs are recorded without a test file
        }
        let config = deps.contains_key(&format!("{CONFIG}{}", path.to_string_lossy()));
        if path.extension().is_some_and(|ext| ext == "node") {
            test.gap(ADDON);
        }
        self.add_file(test, path, value, if config { "config" } else { "module" });
    }

    /// A path in a known state, unless turbo-test generated it (from inputs listed themselves).
    fn add_file(&self, test: &mut Test, path: &Path, value: &str, kind: &'static str) {
        if path.starts_with(&self.cache) {
            return;
        }
        if value == MISSING {
            return self.add_missing(test, path);
        }
        match content_hash(value) {
            Some(hash) => self.insert(test, path, kind_of(path, kind), Some(hash.into())),
            None => test.gap("a dependency could not be read"),
        }
    }

    fn insert(&self, test: &mut Test, path: &Path, kind: &'static str, hash: Option<String>) {
        let name = self.name(path);
        let mut destinations = self.destinations.borrow_mut();
        let known = destinations.entry(path.to_path_buf());
        let real = known.or_insert_with(|| destination(path));
        let target = Some(self.name(real)).filter(|target| *target != name);
        test.insert(name, Dep { kind, hash, target });
    }

    /// Below a file nothing can be: then that file decides that `path` is missing.
    fn add_missing(&self, test: &mut Test, path: &Path) {
        self.insert(test, path, "missing", None);
        let above = path.ancestors().skip(1).find(|above| !is_missing(above));
        if let Some(file) = above.filter(|above| !above.is_dir()) {
            self.add_file(test, file, &state(file), "file");
        }
    }

    /// A path the resolver tried before the one it took. A folder there is not the file it
    /// looked for either.
    fn add_candidate(&mut self, test: &mut Test, path: &Path, value: &str) {
        match value {
            MISSING => self.add_file(test, path, MISSING, "missing"),
            "directory" => self.insert(test, path, "folder", None),
            _ => {
                let state = self.late(test, path);
                self.add_file(test, path, &state, "module");
            }
        }
    }

    /// A path that crossed a symbolic link; the link's own identity is its `target`.
    fn add_link(&mut self, test: &mut Test, path: &Path, target: &str, deps: &Fingerprints) {
        if target == MISSING {
            return self.add_file(test, path, MISSING, "missing");
        }
        let state = match deps.get(target) {
            Some(state) => state.clone(),
            None => self.late(test, Path::new(target)),
        };
        self.add_file(test, path, &state, "module");
    }

    /// The state of a file the run did not fingerprint when it read it.
    fn late(&mut self, test: &mut Test, path: &Path) -> String {
        let state = self.scan(path).state.clone();
        let changed = state
            .split_once(':')
            .and_then(|(time, _)| time.parse().ok());
        if changed.is_some_and(|time: u128| time >= self.started) {
            test.gap("a file changed during the run");
        }
        state
    }

    fn scan(&mut self, path: &Path) -> &Scanned {
        let imports = &self.imports;
        self.scanned
            .entry(path.to_path_buf())
            .or_insert_with(|| scan(path, imports))
    }

    /// A package loads as one bundle, so its inner files never pass the resolver: follow the
    /// relative imports of every module.
    fn add_package_files(&mut self, test: &mut Test, deps: &Fingerprints) {
        let modules = deps.keys().map(PathBuf::from);
        let modules: Vec<_> = modules
            .filter(|p| p.is_absolute() && is_script(p))
            .collect();
        for path in self.reached(modules) {
            self.add_scanned(test, &path, deps);
        }
    }

    fn add_scanned(&mut self, test: &mut Test, path: &Path, deps: &Fingerprints) {
        let scanned = self.scan(path);
        let (gap, probed) = (scanned.gap, scanned.probed.clone());
        if let Some(reason) = gap {
            test.gap(reason);
        }
        for path in &probed {
            self.add_candidate(test, path, &run_history::candidate(path));
        }
        if !deps.contains_key(&*path.to_string_lossy()) {
            let state = self.late(test, path);
            self.add_file(test, path, &state, "module");
        }
    }

    /// `files` and every file their relative imports reach.
    fn reached(&mut self, files: Vec<PathBuf>) -> Vec<PathBuf> {
        let mut seen: HashSet<_> = files.iter().cloned().collect();
        let mut pending = files;
        let mut reached = Vec::new();
        while let Some(path) = pending.pop() {
            let imports = &self.scan(&path).imports;
            pending.extend(
                imports
                    .iter()
                    .filter(|p| seen.insert((*p).clone()))
                    .cloned(),
            );
            reached.push(path);
        }
        reached
    }

    /// The configuration files between the root and the test and beside its modules.
    fn add_configs(&mut self, test: &mut Test, file: &Path) {
        let mut pending: Vec<PathBuf> = Vec::new();
        for name in run_history::config_names() {
            pending.extend(self.folders(file).map(|dir| dir.join(name)));
        }
        let modules = test.deps.iter().filter(|(_, dep)| dep.kind == "module");
        let modules: Vec<_> = modules.map(|(name, _)| self.real_root.join(name)).collect();
        for module in modules.iter().filter(|path| !in_node_modules(path)) {
            for name in ["package.json", "tsconfig.json"] {
                pending.extend(self.folders(module).map(|dir| dir.join(name)));
            }
        }
        for path in pending.into_iter().collect::<BTreeSet<_>>() {
            self.add_config(test, &path);
        }
        self.add_tsconfig_chains(test);
    }

    fn folders<'a>(&'a self, file: &'a Path) -> impl Iterator<Item = &'a Path> {
        let above = |dir: &&Path| *dir != self.real_root;
        file.ancestors().skip(1).take_while(above)
    }

    fn add_config(&mut self, test: &mut Test, path: &Path) {
        let known = test.deps.get(&self.name(path));
        if known.is_none_or(|dep| dep.hash.is_some() && dep.kind != "config") {
            let state = self.late(test, path);
            self.add_file(test, path, &state, "config");
        }
    }

    /// Every file a tsconfig extends or references, whatever its name and wherever it is.
    fn add_tsconfig_chains(&mut self, test: &mut Test) {
        let names = test.deps.iter().filter(|(name, dep)| {
            dep.hash.is_some() && is_tsconfig(name) && !in_node_modules(Path::new(name))
        });
        let mut pending: Vec<_> = names.map(|(name, _)| self.real_root.join(name)).collect();
        let mut seen = HashSet::new();
        while let Some(path) = pending.pop() {
            if !seen.insert(path.clone()) {
                continue;
            }
            self.add_config(test, &path);
            for next in self.add_linked(test, &path) {
                match next {
                    Some(next) => pending.push(next),
                    None => test.gap("a tsconfig names a file that was not found"),
                }
            }
        }
    }

    /// The files the tsconfig at `path` names, after listing what finding them read.
    fn add_linked(&mut self, test: &mut Test, path: &Path) -> Vec<Option<PathBuf>> {
        let find = || run_history::recorded(|| crate::ts_cjs_interop::linked(path));
        let known = self.tsconfigs.entry(path.to_path_buf());
        let (linked, inputs) = known.or_insert_with(find).clone();
        self.add_entries(test, &inputs);
        for key in inputs.keys() {
            if let Entry::Module(path) = Entry::of(key) {
                self.late(test, Path::new(path));
            }
        }
        linked
    }

    fn json(&self) -> Value {
        let tests: Vec<_> = self
            .tests
            .iter()
            .map(|(file, t)| test_json(file, t))
            .collect();
        let root = self.real_root.to_string_lossy();
        json!({ "version": VERSION, "root": root, "tests": tests })
    }

    /// Write the list, whole or not at all. Returns the exit code.
    pub(crate) fn write(&self) -> i32 {
        write_list(&self.target, &self.json())
    }
}

fn is_tsconfig(name: &str) -> bool {
    kind_of(Path::new(name), "") == "config" && !name.ends_with("package.json")
}

fn scan(path: &Path, imports: &crate::bundler::RelativeImports) -> Scanned {
    let text = std::fs::read_to_string(path).ok();
    let text = text.filter(|_| is_script(path)).unwrap_or_default();
    let (imports, mut probed) = imports.of(path, &text);
    if !in_node_modules(path) {
        probed.clear(); // loaded file by file: the resolver recorded what it looked for
    }
    Scanned {
        state: state(path),
        imports,
        probed,
        gap: source_gap(path, &text),
    }
}

fn source_gap(path: &Path, text: &str) -> Option<&'static str> {
    // (as the runner looks for it: `(import.meta as any).glob` counts too)
    if !in_node_modules(path) && text.contains("import.meta") && text.contains("glob") {
        return Some("expands import.meta.glob");
    }
    let vue = path.extension().is_some_and(|ext| ext == "vue");
    let external = |block: &str| {
        let mut tags = text.split(block).skip(1);
        tags.any(|rest| rest.split('>').next().unwrap_or("").contains("src"))
    };
    let blocks = ["<script", "<template", "<style"];
    (vue && blocks.into_iter().any(external)).then_some("a component keeps a block in another file")
}

/// Whether `source` may mark tests with `.only`, the option `only`, `fit` or `fdescribe`.
fn uses_only(source: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '.');
    let focused = |call: &str| {
        let mut calls = source.match_indices(call);
        calls.any(|(at, _)| !source[..at].ends_with(word))
    };
    run_history::mentions_only(source)
        || focused("fit(")
        || focused("fdescribe(")
        || focused("only:")
}

/// Why a file that ran did not run all of its tests, once.
fn partial_reasons(test: &mut Test, file: &Path, result: &FileResult) {
    let source = std::fs::read_to_string(file).unwrap_or_default();
    for (partial, reason) in [
        (result.load_error, "the file did not load"),
        (
            crate::cli::is_partial_run(),
            "only the tests that match a name pattern or a tags filter ran",
        ),
        (uses_only(&source), "only the tests marked with .only ran"),
        (
            result.tests.iter().any(|test| test.retry_count > 0),
            "a test was retried",
        ),
        (
            std::env::var_os("TURBO_EVALUATED_MAPPER").is_some()
                || crate::plugin_transforms::vite_enabled()
                || crate::resolved_config::active().is_some()
                || crate::resolved_config::was_asked(),
            "the config file was run to read it",
        ),
    ] {
        if partial {
            test.gap(reason);
        }
    }
}

fn dep_json(path: &str, dep: &Dep) -> Value {
    let mut entry = json!({ "path": path, "kind": dep.kind });
    if let Some(hash) = &dep.hash {
        entry["hash"] = json!(hash);
    }
    if let Some(target) = &dep.target {
        entry["target"] = json!(target);
    }
    entry
}

fn test_json(file: &str, test: &Test) -> Value {
    json!({
        "file": file,
        "result": if test.failed { "failed" } else { "passed" },
        "complete": test.why.is_empty(),
        "why": test.why,
        "deps": test.deps.iter().map(|(path, dep)| dep_json(path, dep)).collect::<Vec<_>>(),
    })
}

/// Why the list must not be written to `target`.
pub(crate) fn refusal(target: &Path) -> Option<String> {
    (!is_replaceable(target)).then(|| {
        format!(
            "turbo-test: --deps-json: '{}' exists and is not a list from an earlier run; it is left as it is",
            target.display()
        )
    })
}

/// Whether the list may be written to `path`: nothing is there, an empty file, or an earlier list.
fn is_replaceable(path: &Path) -> bool {
    let Ok(there) = std::fs::metadata(path) else {
        return is_missing(path);
    };
    there.is_file() && (there.len() == 0 || is_list(path))
}

fn is_list(path: &Path) -> bool {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let list: Value = serde_json::from_str(&text).unwrap_or_default();
    list["version"].is_u64() && list["root"].is_string() && list["tests"].is_array()
}

/// Remove the list of an earlier run: one that crashes must not leave it behind.
pub(crate) fn forget(target: &Path) {
    if is_list(target) {
        let _ = std::fs::remove_file(destination(target));
    }
}

/// The list of a run that had no test file to run. Returns the exit code.
pub(crate) fn write_empty(target: &Path, root: &Path) -> i32 {
    Report::new(target.to_path_buf(), root.to_path_buf()).write()
}

fn write_list(target: &Path, list: &Value) -> i32 {
    // a link stays: the list goes to the file it leads to
    let file = destination(target);
    let mut temporary = file.as_os_str().to_os_string();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let folder = file.parent().map_or(Ok(()), std::fs::create_dir_all);
    let written = folder
        .and_then(|()| std::fs::write(&temporary, list.to_string()))
        .and_then(|()| replace(&file, Path::new(&temporary)));
    let Err(error) = written else { return 0 };
    let _ = std::fs::remove_file(&temporary);
    eprintln!(
        "turbo-test: failed to write --deps-json '{}': {error}",
        target.display()
    );
    1
}

/// Put `new` in the place of `file`, unless a test has written something else there.
fn replace(file: &Path, new: &Path) -> std::io::Result<()> {
    if !is_replaceable(file) {
        return Err(std::io::Error::other(
            "it exists and is not a list from an earlier run",
        ));
    }
    if let Ok(old) = std::fs::metadata(file) {
        std::fs::set_permissions(new, old.permissions())?;
    }
    std::fs::rename(new, file)
}

#[cfg(all(test, unix))]
#[path = "deps_json_tests.rs"]
mod tests;
