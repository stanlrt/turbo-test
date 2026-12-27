//! Who reads the config: this runner, when it is a literal (`certain_config`), else the project's own
//! Vitest, once at the start. The run then goes on with the settings that Vitest resolved, and this
//! runner still loads the modules itself. `TURBO_VITE_HOST=1` and `TURBO_VITE_MODULES=1` always ask.

use super::*;
use crate::certain_config::Doubt;
use crate::vite_host::Given;

/// Said at the end of a run that goes on without some settings.
static UNREAD: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub fn unread_note() -> Option<String> {
    UNREAD.get().cloned()
}

/// The part of the command line that Vitest needs to resolve the config.
struct Flags {
    config: Option<PathBuf>,
    dir: Option<PathBuf>,
    root: Option<PathBuf>,
    mode: Option<String>,
    environment: Option<String>,
}

impl Flags {
    fn of(args: &[String], cwd: &Path) -> Self {
        let path = |names: &[&str]| {
            let path = named_value(args, names);
            path.map(|path| absolute_in(cwd, Path::new(&path)))
        };
        Flags {
            config: path(&["--config", "-c"]),
            dir: path(&["--dir"]),
            root: path(&["--root", "-r"]),
            mode: named_value(args, &["--mode"]),
            environment: named_value(args, &["--environment"]),
        }
    }

    fn given(&self, tells_failure: bool) -> Given<'_> {
        Given {
            config: self.config.as_deref(),
            mode: self.mode.as_deref(),
            dir: self.dir.as_deref(),
            root: self.root.as_deref(),
            environment: self.environment.as_deref(),
            tells_failure,
        }
    }
}

/// Where the host's files are.
fn host_folder() -> PathBuf {
    let base = std::env::var_os("TURBO_CACHE_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    base.join(format!("vite-host-{}", std::process::id()))
}

/// Resolve the config of the run where that is needed. An already named resolved config
/// (`TURBO_RESOLVED_CONFIG`) is used as is.
pub fn read_config(raw: &[String], cwd: &Path) {
    let args = canonical_argv(raw);
    let flags = Flags::of(&args, cwd);
    crate::vite_host::RUN_ARGS.get_or_init(|| raw.to_vec());
    let is_named = std::env::var_os("TURBO_RESOLVED_CONFIG").is_some();
    if is_wanted() && !is_named {
        return always_ask(&args, &flags, cwd);
    }
    if let Some(mode) = flags.mode.clone() {
        MODE.get_or_init(|| mode);
    }
    let doubts = doubts(&args, &flags, cwd);
    if is_named || doubts.is_empty() {
        return;
    }
    ask(&doubts, &flags, cwd);
}

/// Take the settings from the project's Vitest, unless its config is that of an app beside Jest.
fn ask(doubts: &[Doubt], flags: &Flags, cwd: &Path) {
    crate::resolved_config::asking();
    let ask = || crate::vite_host::resolve(cwd, flags.given(true), &host_folder());
    let resolved = told_when_slow(ask);
    let is_beside_jest = is_beside_jest(flags, cwd);
    let adopted = resolved.and_then(|path| {
        let is_of_vitest = !is_beside_jest || crate::vite_host::has_test(&path);
        if is_of_vitest {
            crate::resolved_config::adopt(&path)?;
            take_process_env(&path);
        }
        Ok(is_of_vitest)
    });
    if adopted != Ok(true) {
        crate::vite_host::shutdown();
    }
    if let Err(error) = adopted {
        without_vitest(doubts, &short(&error), is_beside_jest);
    }
}

/// Say what the run waits for when that takes long.
fn told_when_slow<T>(work: impl FnOnce() -> T) -> T {
    let (_done, waits) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        let limit = std::time::Duration::from_secs(10);
        if waits.recv_timeout(limit) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            eprintln!(
                "turbo-test: still waiting for the project's own Vitest, which reads the config"
            );
        }
    });
    work()
}

fn is_wanted() -> bool {
    std::env::var("TURBO_VITE_HOST").as_deref() == Ok("1") || crate::vite_modules::enabled()
}

/// `TURBO_VITE_HOST=1` or `TURBO_VITE_MODULES=1`.
fn always_ask(args: &[String], flags: &Flags, cwd: &Path) {
    let stop = |error: String| -> ! {
        eprintln!("turbo-test: {error}");
        crate::vite_host::shutdown();
        std::process::exit(1);
    };
    let (given, out) = (flags.given(false), host_folder());
    if args.iter().any(|arg| arg == "--clearCache") {
        match crate::vite_host::clear_cache(cwd, given, &out) {
            Ok(()) => std::process::exit(0),
            Err(error) => stop(error),
        }
    }
    let resolved = told_when_slow(|| match crate::vite_modules::enabled() {
        true => crate::vite_host::serve(cwd, given, &out, 1),
        false => crate::vite_host::resolve(cwd, given, &out),
    });
    match resolved {
        Ok(path) => {
            take_process_env(&path);
            std::env::set_var("TURBO_RESOLVED_CONFIG", path);
        }
        Err(error) => stop(error),
    }
}

/// The host's changes to process.env (Vitest's own variables, a config's TZ) are what Vitest's
/// workers inherit: the runner starts from the same environment.
fn take_process_env(resolved: &Path) {
    let changes = crate::vite_host::process_env(resolved);
    for (key, value) in changes.into_iter().flatten() {
        match value {
            Some(value) => std::env::set_var(key, value),
            None => std::env::remove_var(key),
        }
    }
}

/// What the text of the run's Vitest config leaves open, without what the command line decides.
fn doubts(args: &[String], flags: &Flags, cwd: &Path) -> Vec<Doubt> {
    let root = flags.root.as_deref().unwrap_or(cwd);
    let is_bench = args.first().is_some_and(|arg| arg == "bench");
    let config = find_config(root, flags.config.as_deref()).filter(|_| !is_bench);
    let workspace = workspace_in(root).filter(|_| !is_bench).map(|path| Doubt {
        setting: "projects".into(),
        place: crate::certain_config::place("", &path, 0),
    });
    let Some((path, config)) = config.and_then(|it| Some((it.source.clone()?, it))) else {
        return workspace.into_iter().collect();
    };
    let is_of_app = is_beside_jest(flags, cwd) && !names_test(&config.text);
    if is_of_app || forced_jest_default(&path, &config.text).is_some() {
        return Vec::new();
    }
    let mut doubts = crate::certain_config::doubts(&config.text, &path);
    doubts.retain(|doubt| !is_given(args, &doubt.setting));
    // the folder of the tests is the root of the run, and `--dir` leaves the config as it is
    let other = |setting: &str| Doubt {
        setting: setting.into(),
        place: crate::certain_config::place("", &path, 0),
    };
    if config.dir != root {
        doubts.push(other("root"));
    }
    if flags.dir.is_some() {
        doubts.push(other("*"));
    }
    doubts.extend(workspace);
    doubts
}

/// The file that Vitest 1 to 3 read projects from. (A later one does not, and it is asked all the same.)
fn workspace_in(root: &Path) -> Option<PathBuf> {
    let extensions = ["ts", "mts", "cts", "js", "mjs", "cjs", "json"];
    let paths = extensions.map(|it| root.join(format!("vitest.workspace.{it}")));
    paths.into_iter().find(|path| path.is_file())
}

/// Whether the run has the config of an app (`vite.config.ts`) and one of Jest.
fn is_beside_jest(flags: &Flags, cwd: &Path) -> bool {
    let root = flags.root.as_deref().unwrap_or(cwd);
    let path = find_config(root, flags.config.as_deref()).and_then(|config| config.source);
    let name = path.as_deref().and_then(Path::file_name);
    let is_of_vitest = name.is_some_and(|it| it.to_string_lossy().starts_with("vitest."));
    !is_of_vitest && jest_config_text_in(root).is_some()
}

/// Whether the word `test` is in the text. Without it the config of an app has no tests, and with it the
/// answer of Vitest tells (`vite_host::has_test`).
fn names_test(text: &str) -> bool {
    let mut words = text.split(|it: char| !it.is_alphanumeric() && it != '_' && it != '$');
    words.any(|word| word == "test")
}

/// Whether a flag replaces the setting.
fn is_given(args: &[String], setting: &str) -> bool {
    let names = match setting {
        it if it.starts_with("coverage") => vec!["--no-coverage".to_string()],
        "testNamePattern" => vec!["-t".to_string(), format!("--{setting}")],
        it => vec![format!("--{it}"), format!("--no-{it}")],
    };
    let is_name = |arg: &String| {
        let name = arg.split_once('=').map_or(arg.as_str(), |(name, _)| name);
        names.iter().any(|it| it == name)
    };
    args.iter().any(is_name)
}

/// The first line of an error, and the next one when that says what it is about.
fn short(error: &str) -> String {
    let colors = fancy_regex::Regex::new("\u{1b}\\[[0-9;]*m").expect("a valid pattern");
    let error = colors.replace_all(error, "");
    let mut lines = error.lines().map(str::trim).filter(|it| !it.is_empty());
    let first = lines.next().unwrap_or_default().to_string();
    let next = lines.next().filter(|_| first.ends_with(':'));
    let line = next.map_or(first.clone(), |next| format!("{first} {next}"));
    line.chars().take(300).collect()
}

/// Vitest cannot read the config. The run stops when a setting could hide tests or failures, unless
/// Jest runs the tests (`is_of_jest`): Vitest is not there then.
fn without_vitest(doubts: &[Doubt], error: &str, is_of_jest: bool) {
    let label = |doubt: &Doubt| match doubt.setting.as_str() {
        "" => "test".to_string(),
        setting => format!("test.{setting}"),
    };
    let why = |doubt: &Doubt| {
        format!(
            "{} is no literal, and the project's own Vitest, which reads such a config, failed: {error}",
            doubt.place
        )
    };
    let mut decisive = doubts.iter().filter(|doubt| doubt.is_decisive());
    if let Some(doubt) = decisive.next().filter(|_| !is_of_jest) {
        let flag = flag_of(&doubt.setting);
        eprintln!(
            "turbo-test: cannot read {} from the config, so tests or failures could be missed: {}{flag}",
            label(doubt),
            why(doubt)
        );
        std::process::exit(1);
    }
    let names: Vec<String> = doubts.iter().map(label).collect();
    let note = format!(
        "turbo-test: warning: cannot read {} from the config, so the tests can run without: {}",
        names.join(", "),
        why(&doubts[0])
    );
    let _ = UNREAD.set(note);
}

/// The way out on the command line, where there is one.
fn flag_of(setting: &str) -> String {
    let flags = match setting {
        "allowOnly" => "--allowOnly or --no-allowOnly",
        "strictTags" => "--strictTags or --no-strictTags",
        "testNamePattern" => "--testNamePattern",
        "tagsFilter" => "--tagsFilter",
        "dir" => "--dir",
        it if it.starts_with("coverage") => "--no-coverage",
        _ => return String::new(),
    };
    format!(". Pass {flags} on the command line instead")
}
