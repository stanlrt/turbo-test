//! Run the project's own Vite/Vitest host once to resolve its executable configuration
//! (`scripts/vite-config-host.mjs`), then hand the JSON to the runner through
//! `TURBO_RESOLVED_CONFIG`. The host is not cached across processes: a config may read any
//! project file (J-OS's scans every test file for `vi.mock(`), so its complete input set is not
//! knowable up front. Within a single run, module fetches and resolutions are cached in-process
//! across all worker isolates, equivalent projects share transform caches, and a pool of Node
//! transform workers serves cache misses in parallel without serializing on a single process.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

const HOST: &str = include_str!("../scripts/vite-config-host.mjs");
const GLOBAL_SETUP: &str = include_str!("../scripts/vite-global-setup.mjs");
/// Imported by the host, from the folder it is in.
const MODULE_FETCH: &str = include_str!("../scripts/vite-module-fetch.mjs");
const MODULE_CACHE: &str = include_str!("../scripts/vite-module-cache.mjs");
const GLOB_FOLDERS: &str = include_str!("../scripts/vite-glob-folders.mjs");

pub const CODE_DEFINITION: &str = "'use strict';async (__vite_ssr_exports__,__vite_ssr_import_meta__,__vite_ssr_import__,__vite_ssr_dynamic_import__,__vite_ssr_exportAll__,__vite_ssr_exportName__,__filename,__dirname,module,exports,require)=>{{";
pub const CODE_SUFFIX: &str = "\n}}";

const MAX_POOL_WORKERS: usize = 16;

/// Above Vitest's default teardownTimeout, which the host itself keeps to.
const HOST_EXIT_LIMIT: Duration = Duration::from_secs(12);

fn node() -> String {
    std::env::var("TURBO_NODE").unwrap_or_else(|_| "node".into())
}

/// Write the host's scripts under `out_dir` and return the path of the one to run.
fn write_host(out_dir: &Path) -> Result<PathBuf, String> {
    for (name, source) in [
        ("vite-glob-folders.mjs", GLOB_FOLDERS),
        ("vite-module-cache.mjs", MODULE_CACHE),
        ("vite-module-fetch.mjs", MODULE_FETCH),
        ("vite-global-setup.mjs", GLOBAL_SETUP),
        ("vite-config-host.mjs", HOST),
    ] {
        let script = out_dir.join(name);
        std::fs::write(&script, source)
            .map_err(|e| format!("cannot write {}: {e}", script.display()))?;
    }
    Ok(out_dir.join("vite-config-host.mjs"))
}

/// What the command line says about the configuration.
#[derive(Clone, Copy)]
pub struct Given<'a> {
    pub config: Option<&'a Path>,
    pub mode: Option<&'a str>,
    pub dir: Option<&'a Path>,
    /// `--root`; without it the `root` of the config applies.
    pub root: Option<&'a Path>,
    pub environment: Option<&'a str>,
    /// The host tells why it fails, and does not print it.
    pub tells_failure: bool,
}

/// Resolve the config for a run in `folder` (and an explicit `--config` or `--mode`), write it under `out_dir` and
/// return its path. Any host failure is an error: there is no static fallback.
pub fn resolve(folder: &Path, given: Given, out_dir: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(out_dir)
        .map_err(|e| format!("cannot create {}: {e}", out_dir.display()))?;
    *HOST_OUT_DIR.lock().unwrap_or_else(|e| e.into_inner()) = Some(out_dir.to_path_buf());
    let script = write_host(out_dir)?;
    let (held, config) = hold_host(folder, given, &script)?;
    *HELD.lock().unwrap_or_else(|e| e.into_inner()) = Some(held);
    let resolved = out_dir.join("resolved-config.json");
    if !given.tells_failure {
        crate::resolved_config::parse(&config)?;
    }
    std::fs::write(&resolved, config.trim_end())
        .map_err(|e| format!("cannot write {}: {e}", resolved.display()))?;
    Ok(resolved)
}

/// `--clearCache`: remove the project's caches of transformed modules.
pub fn clear_cache(folder: &Path, given: Given, out_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(out_dir)
        .map_err(|e| format!("cannot create {}: {e}", out_dir.display()))?;
    let script = write_host(out_dir)?;
    let mut command = host_command(folder, given, &script, "--clear");
    let output = command.stderr(Stdio::inherit()).output();
    let _ = std::fs::remove_dir_all(out_dir);
    let output = output.map_err(|e| format!("cannot start the Vite host ({}): {e}", node()))?;
    let reason = clear_failure(&String::from_utf8_lossy(&output.stdout));
    match reason {
        _ if output.status.success() => Ok(()),
        Some(reason) => Err(format!("the cache could not be cleared: {reason}")),
        None => Err(format!("the Vite config host failed ({})", output.status)),
    }
}

/// Why the host did not clear the caches. What Vitest printed is passed on.
fn clear_failure(stdout: &str) -> Option<String> {
    let mut reason = None;
    for line in stdout.lines() {
        match line.strip_prefix(PROTOCOL) {
            Some(reply) => {
                let reply: Value = serde_json::from_str(reply).ok()?;
                reason = reply["failed"].as_str().map(String::from);
            }
            None => println!("{line}"),
        }
    }
    reason
}

/// The host that resolved the configuration. It lives until [`shutdown`], as Vitest's own process
/// does: a config may clean up in `process.on('exit')` what its tests use.
static HELD: Mutex<Option<Service>> = Mutex::new(None);

/// Start the host with `--hold`; what the config and `globalSetup` print to stderr is shown.
fn hold_host(folder: &Path, given: Given, script: &Path) -> Result<(Service, String), String> {
    let mut command = host_command(folder, given, script, "--hold");
    let mut service = start_host(&mut command)?;
    if let Ok(config) = read_protocol_line(&mut service.replies) {
        let Some(why) = failure(&config) else {
            return Ok((service, config));
        };
        end_hosts(vec![service]);
        return Err(why);
    }
    let status = service
        ._child
        .wait()
        .map_err(|e| format!("cannot wait for the Vite config host: {e}"))?;
    Err(format!("the Vite config host failed ({status})"))
}

/// Why the host failed, when its first line says so.
fn failure(first: &str) -> Option<String> {
    let is_failure = first.starts_with("{\"failed\"");
    let reply: Value = is_failure.then(|| serde_json::from_str(first).ok())??;
    Some(reply["failed"].as_str()?.to_string())
}

/// The command line of the run, which a config can read as `process.argv`.
pub static RUN_ARGS: OnceLock<Vec<String>> = OnceLock::new();

fn host_command(folder: &Path, given: Given, script: &Path, task: &str) -> Command {
    let mut command = Command::new(node());
    command
        .arg(script)
        .arg(folder)
        .arg(task)
        .arg("--argv")
        .arg(json!(RUN_ARGS.get()).to_string())
        .current_dir(folder);
    if let Some(config) = given.config {
        command.arg("--config").arg(config);
    }
    if let Some(mode) = given.mode {
        command.arg("--mode").arg(mode);
    }
    if let Some(dir) = given.dir {
        command.arg("--dir").arg(dir);
    }
    if let Some(root) = given.root {
        command.arg("--root").arg(root);
    }
    if let Some(environment) = given.environment {
        command.arg("--environment").arg(environment);
    }
    if given.tells_failure {
        command.arg("--tell-failure");
    }
    command
}

/// The host with a pipe for the requests and one for the replies. What it prints is shown.
fn start_host(command: &mut Command) -> Result<Service, String> {
    let failed = |e| format!("cannot start the Vite host ({}): {e}", node());
    command.stderr(Stdio::inherit());
    let (_child, requests, replies) = spawn_with_pipes(command).map_err(failed)?;
    Ok(Service {
        _child,
        requests,
        replies: BufReader::new(replies),
    })
}

type Requests = Box<dyn Write + Send>;
type Replies = Box<dyn Read + Send>;

/// The two pipes are not stdin and stdout, and the host is told their numbers: a setup or a process of
/// its own can read stdin and print to stdout, also a part of a line, and needs no reader there.
#[cfg(unix)]
fn spawn_with_pipes(command: &mut Command) -> std::io::Result<(Child, Requests, Replies)> {
    use std::os::fd::{AsFd, AsRawFd};
    use std::os::unix::process::CommandExt;
    let (theirs, requests) = std::io::pipe()?;
    let (replies, writer) = std::io::pipe()?;
    let pipes = [theirs.as_raw_fd(), writer.as_raw_fd()];
    command.stdin(Stdio::null());
    command.stdout(std::io::stderr().as_fd().try_clone_to_owned()?);
    command
        .arg("--pipes")
        .arg(format!("{},{}", pipes[0], pipes[1]));
    let dies_too = dies_with_this_thread();
    // SAFETY: fcntl, prctl and getppid are async-signal-safe, and both ends are open until the child has
    // started.
    unsafe {
        command.pre_exec(move || {
            dies_too()?;
            pipes
                .iter()
                .try_for_each(|fd| match libc::fcntl(*fd, libc::F_SETFD, 0) {
                    -1 => Err(std::io::Error::last_os_error()),
                    _ => Ok(()),
                })
        });
    }
    Ok((command.spawn()?, Box::new(requests), Box::new(replies)))
}

/// For the child: end when the runner ends in any way, also while a config never stops. The signal comes at
/// the end of the thread that starts the child, so only the main thread asks for it. (The host looks at
/// its parent too, for other systems.)
#[cfg(target_os = "linux")]
fn dies_with_this_thread() -> impl Fn() -> std::io::Result<()> + Send + Sync + 'static {
    let is_main = std::thread::current().name() == Some("main");
    let runner = std::process::id();
    move || {
        // SAFETY: prctl and getppid only read their arguments.
        let (set, parent) = match is_main {
            true => unsafe {
                (
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM),
                    libc::getppid(),
                )
            },
            false => return Ok(()),
        };
        match set == 0 && parent as u32 == runner {
            true => Ok(()),
            false => Err(std::io::ErrorKind::BrokenPipe.into()),
        }
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
fn dies_with_this_thread() -> impl Fn() -> std::io::Result<()> + Send + Sync + 'static {
    || Ok(())
}

#[cfg(not(unix))]
fn spawn_with_pipes(command: &mut Command) -> std::io::Result<(Child, Requests, Replies)> {
    let command = command.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.spawn()?;
    let missing = || std::io::Error::from(std::io::ErrorKind::BrokenPipe);
    let stdin = child.stdin.take().ok_or_else(missing)?;
    let stdout = child.stdout.take().ok_or_else(missing)?;
    Ok((child, Box::new(stdin), Box::new(stdout)))
}

/// End hosts by the end of the requests, so that their close hooks and exit handlers run; one that
/// does not end in time is killed.
fn end_hosts(services: Vec<Service>) {
    let end = |service: Service| {
        let Service {
            _child,
            mut replies,
            ..
        } = service;
        std::thread::spawn(move || while read_protocol_line(&mut replies).is_ok() {});
        _child
    };
    let children: Vec<Child> = services.into_iter().map(end).collect();
    let deadline = Instant::now() + HOST_EXIT_LIMIT;
    for mut child in children {
        wait_for_end(&mut child, deadline);
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn wait_for_end(child: &mut Child, deadline: Instant) -> Option<ExitStatus> {
    loop {
        match child.try_wait() {
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(2));
            }
            status => return status.ok().flatten(),
        }
    }
}

/// Whether a host that no longer answers has ended with an error, as Vitest ends its own process for a
/// promise that nobody handled.
fn ended_with_error(service: &mut Service) -> bool {
    let status = wait_for_end(&mut service._child, Instant::now() + HOST_EXIT_LIMIT);
    status.is_some_and(|status| !status.success())
}

/// What the `globalSetup` of each project gave to `inject`.
static PROVIDED: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);

pub fn provided(project: &str) -> Option<String> {
    PROVIDED.read().ok()?.as_ref()?.get(project).cloned()
}

/// Run the `globalSetup` of the projects that have one of `files`, in the host that holds Vitest.
/// The variables it sets are those of the tests. The host has shown why one fails.
pub fn global_setup(files: &[PathBuf]) -> Result<(), String> {
    let Some(resolved) = crate::resolved_config::active().filter(|r| r.global_setup) else {
        return Ok(());
    };
    let mut names: Vec<&str> = files
        .iter()
        .flat_map(|file| resolved.projects_of(file))
        .map(|project| resolved.projects[*project].name.as_str())
        .collect();
    names.sort_unstable();
    names.dedup();
    let reply = ask_main_host(&json!({"op": "globalSetup", "projects": names}))?;
    if reply["failed"] == true {
        return Err("globalSetup failed".into());
    }
    for (name, value) in reply["env"].as_object().into_iter().flatten() {
        match value.as_str() {
            Some(value) => std::env::set_var(name, value),
            None => std::env::remove_var(name),
        }
    }
    let given = serde_json::from_value(reply["provided"].clone());
    *PROVIDED.write().unwrap_or_else(|e| e.into_inner()) = given.ok();
    Ok(())
}

/// Run the teardowns, for as long as they take. An error too when something that the config or a setup
/// left running has failed.
pub fn global_teardown() -> Result<(), String> {
    let Some(resolved) = crate::resolved_config::active() else {
        return Ok(());
    };
    let end = json!({"op": "globalTeardown"});
    let reply = match ask_main_host(&end) {
        Err(_) if with_main_host(ended_with_error) == Some(true) => {
            return Err("the process that loads the config has ended with an error".into());
        }
        // (a config can end its process, and has nothing to tear down)
        Err(_) if !resolved.global_setup => return Ok(()),
        reply => reply?,
    };
    if reply["uncaught"] == true || workers_failed(&end) {
        return Err("an error in the process that loads the config was not caught".into());
    }
    if reply["failed"] == true {
        return Err("globalSetup or its teardown failed".into());
    }
    Ok(())
}

/// Whether an error was not caught in one of the other hosts that load the config.
fn workers_failed(end: &Value) -> bool {
    let failed = |slot: &Mutex<Option<Service>>| {
        let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
        slot.as_mut()
            .is_some_and(|it| match send_locked(it, &end.to_string()) {
                Ok(reply) => {
                    serde_json::from_str(&reply).is_ok_and(|reply: Value| reply["uncaught"] == true)
                }
                Err(_) => ended_with_error(it),
            })
    };
    // (each is asked, so that none is left with an error)
    let failures: Vec<bool> = pool().iter().skip(1).map(failed).collect();
    failures.contains(&true)
}

fn with_main_host<T>(run: impl FnOnce(&mut Service) -> T) -> Option<T> {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let mut serving = pool()[0].lock().unwrap_or_else(|e| e.into_inner());
    held.as_mut().or(serving.as_mut()).map(run)
}

/// A request to the host that resolved the configuration.
fn ask_main_host(message: &Value) -> Result<Value, String> {
    let reply = with_main_host(|it| send_locked(it, &message.to_string()));
    let reply = reply.ok_or("the Vite host is not running")??;
    let reply: Value = serde_json::from_str(&reply).map_err(|e| format!("host reply: {e}"))?;
    match reply["error"]["message"].as_str() {
        Some(error) => Err(error.into()),
        None => Ok(reply),
    }
}

/// Whether the user's config has options of `test`: a `vite.config` can be that of an app alone.
pub fn has_test(resolved: &Path) -> bool {
    let text = std::fs::read_to_string(resolved).unwrap_or_default();
    let config: Value = serde_json::from_str(&text).unwrap_or_default();
    config["hasTest"] == true
}

/// The `processEnv` changes the host recorded: `(name, Some(value))` set, `(name, None)` removed.
pub fn process_env(resolved: &Path) -> Option<Vec<(String, Option<String>)>> {
    let text = std::fs::read_to_string(resolved).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(
        json.get("processEnv")?
            .as_object()?
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().map(String::from)))
            .collect(),
    )
}

struct Service {
    _child: Child,
    requests: Requests,
    replies: BufReader<Replies>,
}

#[derive(Clone)]
struct ServeSpec {
    /// The folder of the run.
    folder: PathBuf,
    root: Option<PathBuf>,
    environment: Option<String>,
    config: Option<PathBuf>,
    mode: Option<String>,
    dir: Option<PathBuf>,
    script: PathBuf,
}
impl ServeSpec {
    fn given(&self) -> Given<'_> {
        Given {
            config: self.config.as_deref(),
            mode: self.mode.as_deref(),
            dir: self.dir.as_deref(),
            root: self.root.as_deref(),
            environment: self.environment.as_deref(),
            tells_failure: false,
        }
    }
}

fn pool() -> &'static [Mutex<Option<Service>>; MAX_POOL_WORKERS] {
    static POOL: OnceLock<[Mutex<Option<Service>>; MAX_POOL_WORKERS]> = OnceLock::new();
    POOL.get_or_init(|| std::array::from_fn(|_| Mutex::new(None)))
}

fn slot_ready() -> &'static [AtomicBool; MAX_POOL_WORKERS] {
    static READY: OnceLock<[AtomicBool; MAX_POOL_WORKERS]> = OnceLock::new();
    READY.get_or_init(|| std::array::from_fn(|_| AtomicBool::new(false)))
}

fn slot_spawned() -> &'static [AtomicBool; MAX_POOL_WORKERS] {
    static SPAWNED: OnceLock<[AtomicBool; MAX_POOL_WORKERS]> = OnceLock::new();
    SPAWNED.get_or_init(|| std::array::from_fn(|_| AtomicBool::new(false)))
}

static SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
static SERVE_SPEC: Mutex<Option<ServeSpec>> = Mutex::new(None);
static HOST_OUT_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static POOL_THREADS: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());
static PROJECT_ALIASES: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);

fn idle_queue() -> &'static (Mutex<VecDeque<usize>>, Condvar) {
    static IDLE: OnceLock<(Mutex<VecDeque<usize>>, Condvar)> = OnceLock::new();
    IDLE.get_or_init(|| {
        (
            Mutex::new(VecDeque::with_capacity(MAX_POOL_WORKERS)),
            Condvar::new(),
        )
    })
}

fn mark_slot_ready(idx: usize) {
    slot_ready()[idx].store(true, Ordering::Release);
    let (lock, cvar) = idle_queue();
    lock.lock().unwrap().push_back(idx);
    cvar.notify_one();
}

struct CheckedOutSlot {
    idx: usize,
}

impl Drop for CheckedOutSlot {
    fn drop(&mut self) {
        if !SHUTTING_DOWN.load(Ordering::Acquire) && slot_ready()[self.idx].load(Ordering::Acquire)
        {
            let (lock, cvar) = idle_queue();
            lock.lock().unwrap().push_back(self.idx);
            cvar.notify_one();
        }
    }
}

fn build_project_aliases(first_json: &str) {
    let Ok(json) = serde_json::from_str::<Value>(first_json) else {
        return;
    };
    let Some(projects) = json.get("projects").and_then(Value::as_array) else {
        return;
    };
    // What the options of a plugin are, only the plugin knows. Projects have the same plugins when
    // these come from the same config file, and never when they have some of their own.
    let mut seen: HashMap<String, String> = HashMap::new();
    let mut aliases: HashMap<String, String> = HashMap::new();
    for p in projects {
        let Some(name) = p.get("name").and_then(Value::as_str) else {
            continue;
        };
        let sig = serde_json::to_string(&json!({
            "root": p.get("root"),
            "environment": p.get("environment"),
            "deps": p.get("deps"),
            "resolve": p.get("resolve"),
            "define": p.get("define"),
            "mode": p.get("mode"),
            "envPrefix": p.get("envPrefix"),
            "plugins": p.get("plugins"),
            "env": p.get("env"),
            "configFile": p.get("configFile"),
            "own": (p["ownPlugins"] == true).then_some(name),
        }))
        .unwrap_or_default();
        if let Some(canon) = seen.get(&sig) {
            aliases.insert(name.to_string(), canon.clone());
        } else {
            seen.insert(sig, name.to_string());
        }
    }
    *PROJECT_ALIASES.write().unwrap() = Some(aliases);
}

fn canonical_project_name(project: &str) -> String {
    PROJECT_ALIASES
        .read()
        .ok()
        .and_then(|g| g.as_ref().and_then(|m| m.get(project).cloned()))
        .unwrap_or_else(|| project.to_string())
}

fn spawn_host_child(
    folder: &Path,
    given: Given,
    script: &Path,
    worker_only: bool,
) -> Result<(Service, String), String> {
    let mut command = host_command(folder, given, script, "--serve");
    if worker_only {
        command.arg("--worker");
    }
    let mut service = start_host(&mut command)?;
    let first = read_protocol_line(&mut service.replies)
        .map_err(|e| format!("the Vite host did not resolve the configuration: {e}"))?;
    if let Some(reason) = unsupported(&first) {
        end_hosts(vec![service]);
        return Err(reason);
    }
    Ok((service, first))
}

/// Why the project's Vite cannot serve modules, when the host says so in its first line.
fn unsupported(first: &str) -> Option<String> {
    let reply: Value = serde_json::from_str(first).ok()?;
    Some(reply.get("unsupported")?.as_str()?.to_string())
}

/// Start the host as the run's transform service (`--serve`): it resolves the configuration
/// (its first stdout line, written under `out_dir`), pre-spawns pool workers concurrently when
/// requested, and then answers module requests until the process exits. Returns the resolved
/// config's path.
pub fn serve(
    folder: &Path,
    given: Given,
    out_dir: &Path,
    prewarm_workers: usize,
) -> Result<PathBuf, String> {
    reset_service();
    std::fs::create_dir_all(out_dir)
        .map_err(|e| format!("cannot create {}: {e}", out_dir.display()))?;
    *HOST_OUT_DIR.lock().unwrap_or_else(|e| e.into_inner()) = Some(out_dir.to_path_buf());
    let script = write_host(out_dir)?;
    let spec = ServeSpec {
        folder: folder.to_path_buf(),
        root: given.root.map(Path::to_path_buf),
        environment: given.environment.map(String::from),
        config: given.config.map(Path::to_path_buf),
        mode: given.mode.map(String::from),
        dir: given.dir.map(Path::to_path_buf),
        script: script.clone(),
    };
    *SERVE_SPEC.lock().unwrap() = Some(spec);
    slot_spawned()[0].store(true, Ordering::Release);
    spawn_pool_range(1, prewarm_workers.min(MAX_POOL_WORKERS));
    let (service, first) = match spawn_host_child(folder, given, &script, false) {
        Ok(res) => res,
        Err(err) => {
            shutdown();
            return Err(err);
        }
    };
    crate::resolved_config::parse(&first)?;
    build_project_aliases(&first);
    let resolved = out_dir.join("resolved-config.json");
    std::fs::write(&resolved, first.trim_end())
        .map_err(|e| format!("cannot write {}: {e}", resolved.display()))?;
    *pool()[0].lock().unwrap() = Some(service);
    mark_slot_ready(0);
    Ok(resolved)
}

fn reset_service() {
    SHUTTING_DOWN.store(false, Ordering::Release);
    clear_caches();
    for flag in slot_ready() {
        flag.store(false, Ordering::Release);
    }
    for flag in slot_spawned() {
        flag.store(false, Ordering::Release);
    }
    idle_queue().0.lock().unwrap().clear();
}

fn spawn_pool_range(start: usize, target: usize) {
    let Some(spec) = SERVE_SPEC.lock().unwrap().clone() else {
        return;
    };
    let mut threads = POOL_THREADS.lock().unwrap();
    for idx in start..target.min(MAX_POOL_WORKERS) {
        if slot_spawned()[idx].swap(true, Ordering::AcqRel) {
            continue;
        }
        let spec = spec.clone();
        threads.push(std::thread::spawn(move || {
            if SHUTTING_DOWN.load(Ordering::Acquire) {
                return;
            }
            if let Ok((svc, _ready)) =
                spawn_host_child(&spec.folder, spec.given(), &spec.script, true)
            {
                if SHUTTING_DOWN.load(Ordering::Acquire) {
                    end_hosts(vec![svc]);
                    return;
                }
                *pool()[idx].lock().unwrap() = Some(svc);
                mark_slot_ready(idx);
            }
        }));
    }
}

/// Spawn additional Node transform host workers in the background for large/multi-worker runs so
/// 30 worker threads do not serialize behind a single Node process. Single-file and small runs
/// keep just the primary worker. Non-blocking: tests begin immediately on worker 0 while extra
/// workers boot concurrently in ~2s.
pub fn warm_pool(jobs: usize, file_count: usize) {
    if file_count < 16 || jobs < 4 {
        return;
    }
    let cap = if file_count >= 256 {
        (jobs / 2).clamp(8, MAX_POOL_WORKERS)
    } else if file_count >= 128 {
        8
    } else {
        6
    };
    let target = jobs.min(cap);
    spawn_pool_range(1, target);
}

/// One request line to the transform service and its reply line.
const PROTOCOL: &str = "\u{1}jos ";

/// The next protocol line from the host. Where the replies share its stdout, what comes before the
/// prefix is something else's, and is shown.
fn read_protocol_line(replies: &mut impl BufRead) -> Result<String, String> {
    loop {
        let mut line = Vec::new();
        let read = replies
            .read_until(b'\n', &mut line)
            .map_err(|e| format!("read: {e}"))?;
        if read == 0 {
            return Err("the Vite host exited".into());
        }
        let line = String::from_utf8_lossy(&line);
        let (printed, reply) = match line.split_once(PROTOCOL) {
            Some((printed, reply)) => (printed, Some(reply.to_string())),
            None => (&*line, None),
        };
        crate::cli::write_stderr(printed);
        if let Some(reply) = reply {
            return Ok(reply);
        }
    }
}

fn send_locked(service: &mut Service, message: &str) -> Result<String, String> {
    service
        .requests
        .write_all(message.as_bytes())
        .and_then(|()| service.requests.write_all(b"\n"))
        .and_then(|()| service.requests.flush())
        .map_err(|e| format!("write: {e}"))?;
    read_protocol_line(&mut service.replies)
}

fn checkout_ready_slot() -> Result<CheckedOutSlot, String> {
    let (lock, cvar) = idle_queue();
    let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if SHUTTING_DOWN.load(Ordering::Acquire) {
            return Err("the Vite transform service is not running".into());
        }
        if let Some(idx) = q.pop_front() {
            if slot_ready()[idx].load(Ordering::Acquire) {
                return Ok(CheckedOutSlot { idx });
            }
            continue;
        }
        if !slot_ready().iter().any(|f| f.load(Ordering::Acquire)) {
            return Err("the Vite transform service is not running".into());
        }
        q = cvar.wait(q).unwrap_or_else(|e| e.into_inner());
    }
}

pub fn request(message: &str) -> Result<String, String> {
    let t = crate::perf_profile::start();
    let slot = checkout_ready_slot()?;
    let lock_ns = t.map(|t| t.elapsed().as_nanos() as u64).unwrap_or(0);
    let mut guard = pool()[slot.idx].lock().unwrap_or_else(|e| e.into_inner());
    let rpc_t = crate::perf_profile::start();
    let service = guard
        .as_mut()
        .ok_or("the Vite transform service is not running")?;
    let reply = send_locked(service, message);
    if reply.is_err() {
        slot_ready()[slot.idx].store(false, Ordering::Release);
        if let Some(mut dead) = guard.take() {
            drop(dead.requests);
            drop(dead.replies);
            let _ = dead._child.kill();
            let _ = dead._child.wait();
        }
    }
    drop(guard);
    drop(slot);
    record_request(message, &reply, lock_ns, rpc_t);
    reply
}

fn record_request(
    message: &str,
    reply: &Result<String, String>,
    lock_ns: u64,
    rpc_t: Option<Instant>,
) {
    if let Some(rpc_t) = rpc_t {
        let rpc_ns = rpc_t.elapsed().as_nanos() as u64;
        let bytes = reply.as_ref().map(|r| r.len() as u64).unwrap_or(0);
        if message.contains("\"op\":\"fetch\"") {
            crate::perf_profile::VITE_FETCH_LOCK.add(lock_ns, 0);
            crate::perf_profile::VITE_FETCH_RPC.add(rpc_ns, bytes);
        } else if message.contains("\"op\":\"resolve\"") {
            crate::perf_profile::VITE_RESOLVE_LOCK.add(lock_ns, 0);
            crate::perf_profile::VITE_RESOLVE_RPC.add(rpc_ns, bytes);
        } else if message.contains("\"op\":\"uncovered\"") {
            crate::perf_profile::VITE_UNCOVERED.add(rpc_ns, bytes);
        }
    }
}

// ---- Cross-isolate module, fetch, resolve, and bytecode cache ---------------------------------

#[derive(Clone, Debug)]
pub struct CachedViteError {
    pub name: Option<String>,
    pub message: String,
    pub stack: Option<String>,
    pub code: Option<String>,
    pub frame: Option<String>,
}

#[derive(Clone)]
pub enum CachedFetch {
    External {
        externalize: String,
        module_type: String,
    },
    Inlined {
        handle: usize,
        id: String,
        file: String,
        url: String,
    },
}

#[derive(Clone)]
pub struct CachedResolve {
    pub id: Option<String>,
    pub external: Option<serde_json::Value>,
}

pub struct InlinedModule {
    pub handle: usize,
    /// Whose module it is: the project and the Vite environment.
    pub owner: (String, String),
    pub id: String,
    pub file: String,
    pub filename: String,
    pub wrapped: Cow<'static, str>,
    pub one_byte: Option<&'static [u8]>,
    pub prefix_len: usize,
    pub is_empty_code: bool,
    pub transformed_sha256: String,
    pub map_bytes: Option<Vec<u8>>,
    pub code_cache: RwLock<Option<Arc<[u8]>>>,
    pub jos_recorded: AtomicBool,
    pub(crate) record_jos: bool,
    pub(crate) counters: Option<Arc<crate::jos_run::counters::Plan>>,
}

impl InlinedModule {
    pub fn store_code_cache(&self, bytes: &[u8], consumed: Option<usize>) {
        let mut slot = self.code_cache.write().unwrap();
        let cur_len = slot.as_ref().map_or(0, |b| b.len());
        if bytes.len() <= cur_len.max(consumed.unwrap_or(0)) {
            return;
        }
        *slot = Some(Arc::from(bytes));
    }

    pub fn reject_code_cache(&self) {
        let mut slot = self.code_cache.write().unwrap();
        *slot = None;
    }
}

const SHARDS: usize = 64;

type FetchKey = (String, String, String, String);
type FetchResult = Result<CachedFetch, CachedViteError>;
type ResolveKey = (String, String, String, String);
type ResolveResult = Result<CachedResolve, CachedViteError>;
type ModIdKey = (String, String, String);

struct Sharded<K, V> {
    shards: [RwLock<HashMap<K, V>>; SHARDS],
}

impl<K: Eq + Hash, V: Clone> Sharded<K, V> {
    fn new() -> Self {
        Self {
            shards: std::array::from_fn(|_| RwLock::new(HashMap::new())),
        }
    }

    fn shard_for(&self, key: &K) -> &RwLock<HashMap<K, V>> {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        &self.shards[(hasher.finish() as usize) % SHARDS]
    }

    fn get(&self, key: &K) -> Option<V> {
        self.shard_for(key).read().unwrap().get(key).cloned()
    }

    fn insert(&self, key: K, val: V) {
        self.shard_for(&key).write().unwrap().insert(key, val);
    }

    fn clear(&self) {
        for shard in &self.shards {
            shard.write().unwrap().clear();
        }
    }
}

fn fetch_cache() -> &'static Sharded<FetchKey, FetchResult> {
    static CACHE: OnceLock<Sharded<FetchKey, FetchResult>> = OnceLock::new();
    CACHE.get_or_init(Sharded::new)
}

fn resolve_cache() -> &'static Sharded<ResolveKey, ResolveResult> {
    static CACHE: OnceLock<Sharded<ResolveKey, ResolveResult>> = OnceLock::new();
    CACHE.get_or_init(Sharded::new)
}

fn modules_by_id() -> &'static RwLock<HashMap<ModIdKey, usize>> {
    static MAP: OnceLock<RwLock<HashMap<ModIdKey, usize>>> = OnceLock::new();
    MAP.get_or_init(|| RwLock::new(HashMap::new()))
}

fn modules_list() -> &'static RwLock<Vec<Arc<InlinedModule>>> {
    static LIST: OnceLock<RwLock<Vec<Arc<InlinedModule>>>> = OnceLock::new();
    LIST.get_or_init(|| RwLock::new(Vec::new()))
}

struct FetchFlight {
    state: Mutex<Option<FetchResult>>,
    cvar: Condvar,
}

type FlightShards = [Mutex<HashMap<FetchKey, Arc<FetchFlight>>>; SHARDS];

fn fetch_flights() -> &'static FlightShards {
    static FLIGHTS: OnceLock<FlightShards> = OnceLock::new();
    FLIGHTS.get_or_init(|| std::array::from_fn(|_| Mutex::new(HashMap::new())))
}

fn flight_shard(key: &FetchKey) -> &'static Mutex<HashMap<FetchKey, Arc<FetchFlight>>> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    &fetch_flights()[(hasher.finish() as usize) % SHARDS]
}

struct FlightOwner {
    key: FetchKey,
    flight: Arc<FetchFlight>,
    completed: bool,
}

impl FlightOwner {
    fn finish(mut self, result: &FetchResult) {
        {
            let mut st = self.flight.state.lock().unwrap();
            *st = Some(result.clone());
        }
        flight_shard(&self.key).lock().unwrap().remove(&self.key);
        self.flight.cvar.notify_all();
        self.completed = true;
    }
}

impl Drop for FlightOwner {
    fn drop(&mut self) {
        if !self.completed {
            {
                let mut st = self.flight.state.lock().unwrap();
                if st.is_none() {
                    *st = Some(Err(CachedViteError {
                        name: None,
                        message: "aborted Vite fetch flight".into(),
                        stack: None,
                        code: None,
                        frame: None,
                    }));
                }
            }
            flight_shard(&self.key).lock().unwrap().remove(&self.key);
            self.flight.cvar.notify_all();
        }
    }
}

fn clear_caches() {
    fetch_cache().clear();
    for shard in fetch_flights() {
        shard.lock().unwrap().clear();
    }
    resolve_cache().clear();
    modules_by_id().write().unwrap().clear();
    modules_list().write().unwrap().clear();
}

pub fn get_module(handle: usize) -> Option<Arc<InlinedModule>> {
    modules_list().read().unwrap().get(handle).cloned()
}

fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn inline_map(code: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let marker = "//# sourceMappingURL=data:application/json";
    let pos = code.rfind(marker)?;
    let data = code[pos + marker.len()..].lines().next()?;
    let (_, encoded) = data.split_once(";base64,")?;
    base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .ok()
}

fn parse_vite_error(reply: &Value) -> Option<CachedViteError> {
    let err = reply.get("error")?;
    Some(CachedViteError {
        name: err.get("name").and_then(Value::as_str).map(String::from),
        message: err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Vite host error")
            .to_string(),
        stack: err.get("stack").and_then(Value::as_str).map(String::from),
        code: err.get("code").and_then(Value::as_str).map(String::from),
        frame: err.get("frame").and_then(Value::as_str).map(String::from),
    })
}

#[inline]
fn canonical_fetch_importer<'a>(url: &str, importer: &'a str) -> &'a str {
    if url.starts_with('/')
        || url.starts_with("file://")
        || url.starts_with("data:")
        || url.starts_with("node:")
    {
        ""
    } else {
        importer
    }
}

fn module_metadata(code: &str, coverage_map: Option<&Value>) -> (String, Option<Vec<u8>>) {
    let jos = crate::jos_run::enabled();
    let transformed_sha256 = if jos {
        hex_sha256(code.as_bytes())
    } else {
        String::new()
    };
    let map_bytes = if jos || crate::location::enabled() {
        coverage_map
            .filter(|v| !v.is_null())
            .and_then(|v| serde_json::to_vec(v).ok())
            .or_else(|| inline_map(code))
    } else {
        None
    };
    (transformed_sha256, map_bytes)
}

fn intern_module(key: ModIdKey, file: &str, code: &str, coverage_map: Option<&Value>) -> usize {
    if let Some(&handle) = modules_by_id().read().unwrap().get(&key) {
        return handle;
    }

    // Parsing the transform must not block workers fetching unrelated modules.
    let filename = key.2.strip_prefix("mock:").unwrap_or(&key.2).to_string();
    let record_jos = crate::jos_run::counters::recordable(file, &filename);
    let is_empty_code = code.trim().is_empty();
    let (wrapped_string, counters) = match crate::jos_run::counters::prepare(record_jos, code) {
        Some((wrapped, plan)) => (wrapped, Some(plan)),
        None => (format!("{CODE_DEFINITION}{code}{CODE_SUFFIX}"), None),
    };
    let (transformed_sha256, map_bytes) = module_metadata(code, coverage_map);
    let mut by_id = modules_by_id().write().unwrap();
    if let Some(&handle) = by_id.get(&key) {
        return handle;
    }
    let (wrapped, one_byte): (Cow<'static, str>, Option<&'static [u8]>) =
        if wrapped_string.is_ascii() {
            let leaked: &'static str = Box::leak(wrapped_string.into_boxed_str());
            (Cow::Borrowed(leaked), Some(leaked.as_bytes()))
        } else {
            (Cow::Owned(wrapped_string), None)
        };
    let mut list = modules_list().write().unwrap();
    let handle = list.len();
    list.push(Arc::new(InlinedModule {
        handle,
        owner: (key.0.clone(), key.1.clone()),
        id: key.2.clone(),
        file: file.to_string(),
        record_jos,
        filename,
        wrapped,
        one_byte,
        prefix_len: counters
            .as_ref()
            .map_or(CODE_DEFINITION.len(), |p| p.prefix),
        counters,
        is_empty_code,
        transformed_sha256,
        map_bytes,
        code_cache: RwLock::new(None),
        jos_recorded: AtomicBool::new(false),
    }));
    by_id.insert(key, handle);
    handle
}

pub fn fetch_module_structured(
    project: &str,
    env: &str,
    url: &str,
    importer: &str,
) -> Result<CachedFetch, CachedViteError> {
    let eff_project = canonical_project_name(project);
    let canon_imp = canonical_fetch_importer(url, importer);
    let key: FetchKey = (
        eff_project.clone(),
        env.to_string(),
        url.to_string(),
        canon_imp.to_string(),
    );
    if let Some(cached) = fetch_cache().get(&key) {
        crate::perf_profile::VITE_FETCH_HIT.inc();
        return cached;
    }

    let owner = {
        let mut flights = flight_shard(&key).lock().unwrap();
        if let Some(cached) = fetch_cache().get(&key) {
            crate::perf_profile::VITE_FETCH_HIT.inc();
            return cached;
        }
        if let Some(existing) = flights.get(&key).cloned() {
            drop(flights);
            let mut st = existing.state.lock().unwrap();
            while st.is_none() {
                st = existing.cvar.wait(st).unwrap();
            }
            crate::perf_profile::VITE_FETCH_HIT.inc();
            return st.clone().unwrap();
        }
        let flight = Arc::new(FetchFlight {
            state: Mutex::new(None),
            cvar: Condvar::new(),
        });
        flights.insert(key.clone(), Arc::clone(&flight));
        FlightOwner {
            key: key.clone(),
            flight,
            completed: false,
        }
    };

    let res = fetch_module_rpc(eff_project, env, url, importer);
    fetch_cache().insert(key, res.clone());
    owner.finish(&res);
    res
}

fn fetch_module_rpc(eff_project: String, env: &str, url: &str, importer: &str) -> FetchResult {
    let t_lock = crate::perf_profile::start();
    let slot = checkout_ready_slot().map_err(|msg| CachedViteError {
        name: None,
        message: msg,
        stack: None,
        code: None,
        frame: None,
    })?;
    let lock_ns = t_lock.map(|t| t.elapsed().as_nanos() as u64).unwrap_or(0);
    let mut guard = pool()[slot.idx].lock().unwrap_or_else(|e| e.into_inner());

    let rpc_t = crate::perf_profile::start();
    let service = guard.as_mut().ok_or_else(|| CachedViteError {
        name: None,
        message: "the Vite transform service is not running".into(),
        stack: None,
        code: None,
        frame: None,
    })?;
    let msg = json!({
        "project": eff_project,
        "env": env,
        "op": "fetch",
        "url": url,
        "importer": importer,
        // the map also places a test file's tests (`--includeTaskLocation`)
        "needCovMap": crate::jos_run::enabled() || crate::location::enabled(),
    })
    .to_string();
    let raw = send_locked(service, &msg).map_err(|msg| CachedViteError {
        name: None,
        message: msg,
        stack: None,
        code: None,
        frame: None,
    })?;
    if let Some(rpc_t) = rpc_t {
        crate::perf_profile::VITE_FETCH_LOCK.add(lock_ns, 0);
        crate::perf_profile::VITE_FETCH_RPC
            .add(rpc_t.elapsed().as_nanos() as u64, raw.len() as u64);
    }
    drop(guard);
    // This host can now return a cachedId. Publish the module handle before
    // letting it serve the next request. Other hosts remain available.
    let result = parse_fetch_reply(eff_project, env, url, &raw);
    drop(slot);
    result
}

fn parse_fetch_reply(eff_project: String, env: &str, url: &str, raw: &str) -> FetchResult {
    let reply: Value = serde_json::from_str(raw).map_err(|e| CachedViteError {
        name: None,
        message: format!(
            "unreadable Vite host reply to fetch {url}: {e}: {}",
            raw.chars().take(200).collect::<String>()
        ),
        stack: None,
        code: None,
        frame: None,
    })?;
    if let Some(err) = parse_vite_error(&reply) {
        return Err(err);
    }
    if let Some(externalize) = reply.get("externalize").and_then(Value::as_str) {
        let module_type = reply
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("module")
            .to_string();
        return Ok(CachedFetch::External {
            externalize: externalize.to_string(),
            module_type,
        });
    }
    if let Some(cached_id) = reply.get("cachedId").and_then(Value::as_str) {
        let mod_key = (eff_project.clone(), env.to_string(), cached_id.to_string());
        let handle = *modules_by_id()
            .read()
            .unwrap()
            .get(&mod_key)
            .ok_or_else(|| CachedViteError {
                name: None,
                message: format!("missing cached module for id {cached_id}"),
                stack: None,
                code: None,
                frame: None,
            })?;
        let module = get_module(handle).ok_or_else(|| CachedViteError {
            name: None,
            message: format!("missing cached module handle {handle}"),
            stack: None,
            code: None,
            frame: None,
        })?;
        return Ok(CachedFetch::Inlined {
            handle,
            id: module.id.clone(),
            file: module.file.clone(),
            url: cached_id.to_string(),
        });
    }

    inlined_reply(eff_project, env, url, &reply)
}

fn inlined_reply(eff_project: String, env: &str, url: &str, reply: &Value) -> FetchResult {
    let id = reply
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| CachedViteError {
            name: None,
            message: format!("missing id in fetch reply for {url}"),
            stack: None,
            code: None,
            frame: None,
        })?
        .to_string();
    let file = reply
        .get("file")
        .and_then(Value::as_str)
        .unwrap_or(&id)
        .to_string();
    let mod_url = reply
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or(url)
        .to_string();
    let code = reply
        .get("code")
        .and_then(Value::as_str)
        .ok_or_else(|| CachedViteError {
            name: None,
            message: format!("missing code in fetch reply for {url}"),
            stack: None,
            code: None,
            frame: None,
        })?;
    let cov_map = reply.get("coverageMap");

    let mod_key = (eff_project, env.to_string(), id.clone());
    let handle = intern_module(mod_key, &file, code, cov_map);
    Ok(CachedFetch::Inlined {
        handle,
        id,
        file,
        url: mod_url,
    })
}

/// The source map of a module's transform, as JSON.
pub fn module_map(module: &InlinedModule) -> Option<Vec<u8>> {
    let (project, env) = &module.owner;
    let message = json!({ "op": "map", "project": project, "env": env, "url": module.id });
    let reply: Value = serde_json::from_str(&request(&message.to_string()).ok()?).ok()?;
    let map = reply.get("map").filter(|map| map.is_object())?;
    serde_json::to_vec(map).ok()
}

pub fn resolve_id_structured(
    project: &str,
    env: &str,
    raw: &str,
    importer: &str,
) -> Result<CachedResolve, CachedViteError> {
    let eff_project = canonical_project_name(project);
    let key: ResolveKey = (
        eff_project.clone(),
        env.to_string(),
        raw.to_string(),
        importer.to_string(),
    );
    if let Some(cached) = resolve_cache().get(&key) {
        crate::perf_profile::VITE_RESOLVE_HIT.inc();
        return cached;
    }
    let t_lock = crate::perf_profile::start();
    let slot = checkout_ready_slot().map_err(|msg| CachedViteError {
        name: None,
        message: msg,
        stack: None,
        code: None,
        frame: None,
    })?;
    let lock_ns = t_lock.map(|t| t.elapsed().as_nanos() as u64).unwrap_or(0);
    if let Some(cached) = resolve_cache().get(&key) {
        crate::perf_profile::VITE_RESOLVE_HIT.inc();
        return cached;
    }
    let mut guard = pool()[slot.idx].lock().unwrap_or_else(|e| e.into_inner());
    let rpc_t = crate::perf_profile::start();
    let service = guard.as_mut().ok_or_else(|| CachedViteError {
        name: None,
        message: "the Vite transform service is not running".into(),
        stack: None,
        code: None,
        frame: None,
    })?;
    let msg = json!({
        "project": eff_project,
        "env": env,
        "op": "resolve",
        "id": raw,
        "importer": importer,
    })
    .to_string();
    let raw_reply = send_locked(service, &msg).map_err(|e| CachedViteError {
        name: None,
        message: e,
        stack: None,
        code: None,
        frame: None,
    })?;
    if let Some(rpc_t) = rpc_t {
        crate::perf_profile::VITE_RESOLVE_LOCK.add(lock_ns, 0);
        crate::perf_profile::VITE_RESOLVE_RPC
            .add(rpc_t.elapsed().as_nanos() as u64, raw_reply.len() as u64);
    }
    drop(guard);
    drop(slot);

    cache_resolution(key, raw, &raw_reply)
}

fn cache_resolution(key: ResolveKey, raw: &str, raw_reply: &str) -> ResolveResult {
    let reply: Value = serde_json::from_str(raw_reply).map_err(|e| CachedViteError {
        name: None,
        message: format!("unreadable Vite host reply to resolve {raw}: {e}"),
        stack: None,
        code: None,
        frame: None,
    })?;
    if let Some(err) = parse_vite_error(&reply) {
        resolve_cache().insert(key, Err(err.clone()));
        return Err(err);
    }
    let entry = CachedResolve {
        id: reply.get("id").and_then(Value::as_str).map(String::from),
        external: reply.get("external").cloned().filter(|v| !v.is_null()),
    };
    resolve_cache().insert(key, Ok(entry.clone()));
    Ok(entry)
}

/// Query all ready host workers' Node-side profile summaries if `TURBO_PROFILE=1`.
pub fn profile_summary() -> Option<String> {
    if !crate::perf_profile::enabled() {
        return None;
    }
    let p = pool();
    let ready = slot_ready();
    let mut parts = Vec::new();
    for i in 0..MAX_POOL_WORKERS {
        if ready[i].load(Ordering::Acquire) {
            if let Some(service) = p[i].lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                if let Ok(reply) = send_locked(service, r#"{"op":"profile"}"#) {
                    parts.push(format!("worker[{i}]: {}", reply.trim()));
                }
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n  "))
}

/// End the requests of all transform services and reap all child processes cleanly.
pub fn shutdown() {
    SHUTTING_DOWN.store(true, Ordering::Release);
    idle_queue().1.notify_all();
    let threads: Vec<_> = POOL_THREADS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .drain(..)
        .collect();
    for t in threads {
        let _ = t.join();
    }
    let held = HELD.lock().unwrap_or_else(|p| p.into_inner()).take();
    let serving = pool()
        .iter()
        .filter_map(|slot| slot.lock().unwrap_or_else(|p| p.into_inner()).take());
    end_hosts(held.into_iter().chain(serving).collect());
    for flag in slot_ready() {
        flag.store(false, Ordering::Release);
    }
    for flag in slot_spawned() {
        flag.store(false, Ordering::Release);
    }
    *SERVE_SPEC.lock().unwrap_or_else(|e| e.into_inner()) = None;
    if let Some(dir) = HOST_OUT_DIR
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flight_owner_drop_without_finish_notifies_waiters_with_error() {
        let key: FetchKey = ("p".into(), "ssr".into(), "/x.ts".into(), String::new());
        let flight = Arc::new(FetchFlight {
            state: Mutex::new(None),
            cvar: Condvar::new(),
        });
        let owner = FlightOwner {
            key: key.clone(),
            flight: Arc::clone(&flight),
            completed: false,
        };
        flight_shard(&key)
            .lock()
            .unwrap()
            .insert(key.clone(), Arc::clone(&flight));
        drop(owner);
        assert!(!flight_shard(&key).lock().unwrap().contains_key(&key));
        let st = flight.state.lock().unwrap();
        assert!(matches!(&*st, Some(Err(e)) if e.message.contains("aborted")));
    }
}
