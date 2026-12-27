//! A Vitest configuration resolved by the project's own Vite/Vitest host
//! (`scripts/vite-config-host.mjs`), read from the JSON file named by `TURBO_RESOLVED_CONFIG`.
//!
//! When it is present it is the only configuration source: the project of every test file,
//! its environment, isolation, setup files, timeouts, env and aliases come from it, and the
//! static config readers and the content-based DOM heuristic are not consulted. A file outside
//! every project, or an environment the runner does not implement, is an error.
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

pub const SCHEMA: &str = "jos-vitest-config/2";
/// The environments the runner implements. Anything else fails the file explicitly.
pub const ENVIRONMENTS: &[&str] = &["node", "jsdom", "happy-dom", "edge-runtime"];

#[derive(Debug, Clone)]
pub struct Project {
    pub name: String,
    pub root: PathBuf,
    pub environment: String,
    pub isolate: bool,
    pub globals: bool,
    pub setup_files: Vec<PathBuf>,
    pub test_timeout: Option<u64>,
    pub hook_timeout: Option<u64>,
    pub env: Vec<(String, String)>,
    pub files: Vec<PathBuf>,
    /// Its `resolve.alias` as `TURBO_ALIAS` has it, without those with a regular expression.
    pub aliases: String,
    pub raw: Value,
}

#[derive(Debug)]
pub struct Resolved {
    pub root: PathBuf,
    pub projects: Vec<Project>,
    /// Whether a project, or the root project, has a `globalSetup`.
    pub global_setup: bool,
    /// `test.coverage` of the root config.
    pub coverage: Value,
    /// The config was resolved because its text did not tell everything, not because the user asked
    /// for Vite: the run differs from one that parses the config in nothing but the settings.
    pub is_automatic: bool,
    /// The seed that the run prints: something runs in a random order.
    pub seed: Option<f64>,
    /// The projects of each file; one that several select runs in each.
    by_file: HashMap<PathBuf, Vec<usize>>,
    env_cache: RwLock<HashMap<(usize, PathBuf), String>>,
}

/// A test file, and its project in a run with a resolved config.
pub type FileRun = (PathBuf, Option<usize>);

thread_local! {
    /// The project whose files this thread runs now.
    static CURRENT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// This thread goes on with a file of `project`: what is asked about the file is what that project says.
pub fn enter(project: Option<usize>) {
    CURRENT.with(|current| current.set(project));
}

/// `files`, each once for every project that selects it.
pub fn runs(files: Vec<PathBuf>) -> Vec<FileRun> {
    let projects = |file: &Path| active().map_or(&[][..], |it| it.projects_of(file));
    let run = |file: PathBuf| match projects(&file) {
        [] => vec![(file, None)],
        projects => projects
            .iter()
            .map(|it| (file.clone(), Some(*it)))
            .collect(),
    };
    files.into_iter().flat_map(run).collect()
}

/// The name of a project that a run of a file has.
pub fn name_of(project: Option<usize>) -> &'static str {
    let project = project.and_then(|it| active()?.projects.get(it));
    project.map_or("", |it| it.name.as_str())
}

static RESOLVED: OnceLock<Option<Resolved>> = OnceLock::new();

fn canonical(path: &Path) -> PathBuf {
    crate::canon::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// The aliases of a project whose `find` is a string: `find U+001F replacement`.
pub fn alias_records(project: &Value) -> Vec<String> {
    let aliases = project["resolve"]["alias"].as_array().into_iter().flatten();
    let record = |alias: &Value| {
        let replacement = alias["replacement"].as_str().unwrap_or_default();
        Some(format!("{}\u{1f}{replacement}", alias["find"].as_str()?))
    };
    aliases.filter_map(record).collect()
}

fn project(value: &Value) -> Result<Project, String> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).map(String::from);
    let environment = text("environment").unwrap_or_else(|| "node".into());
    let env = value
        .get("env")
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.as_str().map_or_else(|| v.to_string(), String::from),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let mut files: Vec<PathBuf> = strings(&value["files"])
        .into_iter()
        .map(PathBuf::from)
        .collect();
    files.sort();
    Ok(Project {
        name: text("name").unwrap_or_default(),
        root: PathBuf::from(text("root").ok_or("resolved project has no root")?),
        environment,
        isolate: value
            .get("isolate")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        globals: value
            .get("globals")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        setup_files: strings(&value["setupFiles"])
            .into_iter()
            .map(PathBuf::from)
            .collect(),
        test_timeout: value.get("testTimeout").and_then(Value::as_u64),
        hook_timeout: value.get("hookTimeout").and_then(Value::as_u64),
        env,
        files,
        aliases: alias_records(value).join("\u{1e}"),
        raw: value.clone(),
    })
}

/// The projects of each file, by its path and by its real one.
fn files_of(projects: &[Project]) -> HashMap<PathBuf, Vec<usize>> {
    let mut by_file: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    for (index, p) in projects.iter().enumerate() {
        for file in p.files.iter().flat_map(|it| [it.clone(), canonical(it)]) {
            let projects = by_file.entry(file).or_default();
            if projects.last() != Some(&index) {
                projects.push(index);
            }
        }
    }
    by_file
}

pub fn parse(text: &str) -> Result<Resolved, String> {
    let json: Value =
        serde_json::from_str(text).map_err(|e| format!("invalid resolved config: {e}"))?;
    if json.get("schema").and_then(Value::as_str) != Some(SCHEMA) {
        return Err(format!("resolved config schema is not {SCHEMA}"));
    }
    let projects = json["projects"]
        .as_array()
        .ok_or("resolved config has no projects")?
        .iter()
        .map(project)
        .collect::<Result<Vec<_>, _>>()?;
    let by_file = files_of(&projects);
    Ok(Resolved {
        root: PathBuf::from(json["root"].as_str().ok_or("resolved config has no root")?),
        projects,
        global_setup: json["globalSetup"] == true,
        coverage: json["coverage"].clone(),
        seed: json["seed"].as_f64(),
        is_automatic: false,
        by_file,
        env_cache: RwLock::new(HashMap::new()),
    })
}

fn load() -> Option<Resolved> {
    let path = std::env::var_os("TURBO_RESOLVED_CONFIG")?;
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("turbo-test: cannot read TURBO_RESOLVED_CONFIG {path:?}: {e}"));
    Some(parse(&text).unwrap_or_else(|e| panic!("turbo-test: {e}")))
}

/// Use the resolved config in the file `path`, which Vitest was asked for automatically. The
/// environment does not name it: a program that a test starts may run other tests.
pub fn adopt(path: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let resolved = parse(&text)?;
    let _ = RESOLVED.set(Some(Resolved {
        is_automatic: true,
        ..resolved
    }));
    Ok(())
}

static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The project's Vitest is asked for the config. What it answers, also that it cannot, depends on code.
pub fn asking() {
    ASKED.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub fn was_asked() -> bool {
    ASKED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the run has a resolved config that it asked for by itself, or none.
pub fn is_plain_run() -> bool {
    active().is_none_or(|resolved| resolved.is_automatic)
}

/// The resolved configuration of this run, if the run has one.
pub fn active() -> Option<&'static Resolved> {
    RESOLVED.get_or_init(load).as_ref()
}

impl Resolved {
    /// Record the config file of every project, whatever its name and folder, as an input of the run.
    pub fn capture_configs(&self) {
        let files = self.projects.iter();
        let files = files.filter_map(|project| project.raw["configFile"].as_str());
        for file in files.collect::<std::collections::BTreeSet<_>>() {
            crate::run_history::capture_loaded_config(Path::new(file));
        }
    }

    pub fn projects_of(&self, file: &Path) -> &[usize] {
        let projects = self.by_file.get(file);
        let projects = projects.or_else(|| self.by_file.get(&canonical(file)));
        projects.map_or(&[], Vec::as_slice)
    }

    /// The project that this thread runs `file` in, else the first one that has it.
    pub fn project_index_of(&self, file: &Path) -> Option<usize> {
        let projects = self.projects_of(file);
        let current = CURRENT.with(std::cell::Cell::get);
        let current = current.filter(|it| projects.contains(it));
        current.or_else(|| projects.first().copied())
    }

    pub fn project_of(&self, file: &Path) -> Option<&Project> {
        self.project_index_of(file).map(|i| &self.projects[i])
    }

    /// Cached per-file environment (`@vitest-environment` pragma, else project's default),
    /// reading the file from disk at most once per run.
    pub fn file_env_of(&self, file: &Path) -> Option<String> {
        let index = self.project_index_of(file)?;
        let key = (index, file.to_path_buf());
        if let Some(env) = self.env_cache.read().unwrap().get(&key) {
            return Some(env.clone());
        }
        let project = &self.projects[index];
        let source = std::fs::read_to_string(file).unwrap_or_default();
        let env = file_environment(project, &source);
        self.env_cache.write().unwrap().insert(key, env.clone());
        Some(env)
    }

    /// The `url` in the project's `test.environmentOptions` for `environment`.
    pub fn environment_url(&self, file: &Path, environment: &str) -> Option<String> {
        let options = &self.project_of(file)?.raw["environmentOptions"];
        let url = options[crate::page_url::options_key(environment)]["url"].as_str()?;
        Some(url.to_string())
    }

    /// Schedule grouping key: `(isolate, project_index, effective_environment)`.
    pub fn schedule_group_of(&self, file: &Path) -> Option<(bool, usize, String)> {
        let idx = self.project_index_of(file)?;
        let project = &self.projects[idx];
        let env = self
            .file_env_of(file)
            .unwrap_or_else(|| project.environment.clone());
        Some((project.isolate, idx, env))
    }

    /// Every selected test file, sorted canonically so `--shard i/n` is identical across runs.
    pub fn files(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self
            .projects
            .iter()
            .flat_map(|p| p.files.iter().cloned())
            .collect();
        out.sort();
        out.dedup();
        out
    }
}

impl Resolved {
    /// The files whose types Vitest checks.
    pub fn type_tests(&self) -> Vec<PathBuf> {
        let lists = self.projects.iter().map(|it| strings(&it.raw["typeTests"]));
        lists.flatten().map(PathBuf::from).collect()
    }
}

/// The project of `file` under the active resolved config. `None` when the run has no resolved
/// config; a file outside every project of a resolved run is a hard error.
pub fn project_for(file: &Path) -> Option<&'static Project> {
    let resolved = active()?;
    Some(resolved.project_of(file).unwrap_or_else(|| {
        panic!(
            "turbo-test: {} is not a test file of any resolved project",
            file.display()
        )
    }))
}

/// The file of the snapshots of the test file `file`: the one that the config's
/// `resolveSnapshotPath` names, else the one in the folder `__snapshots__` beside it.
pub fn snapshot_path(file: &Path) -> Option<PathBuf> {
    let named = || {
        let paths = &active()?.project_of(file)?.raw["snapshotPaths"];
        let path = |file: &Path| paths[file.to_string_lossy().as_ref()].as_str();
        path(file)
            .or_else(|| path(&canonical(file)))
            .map(PathBuf::from)
    };
    let mut name = file.file_name()?.to_os_string();
    name.push(".snap");
    let beside = file.parent()?.join("__snapshots__").join(name);
    Some(named().unwrap_or(beside))
}

/// Vitest's environment rule: the first `@vitest-environment <name>` (or jest-) match anywhere
/// in the file, else the project's. Unknown names are returned as is; [`check_environment`]
/// rejects them.
pub fn file_environment(project: &Project, source: &str) -> String {
    pragma(source).unwrap_or_else(|| project.environment.clone())
}

fn pragma(source: &str) -> Option<String> {
    for marker in ["@vitest-environment", "@jest-environment"] {
        let mut from = 0;
        while let Some(i) = source[from..].find(marker) {
            let at = from + i + marker.len();
            from = at;
            let rest = &source[at..];
            if rest.starts_with('-') {
                continue; // `-options`
            }
            let trimmed = rest.trim_start();
            if trimmed.len() == rest.len() {
                continue;
            }
            let name: String = trimmed
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    None
}

pub fn check_environment(name: &str) -> Result<(), String> {
    if ENVIRONMENTS.contains(&name) {
        Ok(())
    } else {
        Err(format!(
            "unsupported test environment \"{name}\" (supported: {})",
            ENVIRONMENTS.join(", ")
        ))
    }
}

pub fn is_dom(name: &str) -> bool {
    matches!(name, "jsdom" | "happy-dom")
}

/// Whether a resolved project's `server.deps.inline` regular expressions match `path`.
pub fn inline_regex_matches(path: &str) -> bool {
    static PATTERNS: OnceLock<Vec<fancy_regex::Regex>> = OnceLock::new();
    let patterns =
        PATTERNS.get_or_init(|| {
            active()
                .into_iter()
                .flat_map(|r| r.projects.iter())
                .flat_map(|p| {
                    p.raw["deps"]["inline"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                })
                .filter_map(|entry| {
                    let source = entry.get("regex")?.as_str()?;
                    let flags = entry
                        .get("flags")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let prefix = if flags.contains('i') { "(?i)" } else { "" };
                    Some(fancy_regex::Regex::new(&format!("{prefix}{source}")).unwrap_or_else(|e| {
                    panic!("turbo-test: unsupported deps.inline pattern /{source}/{flags}: {e}")
                }))
                })
                .collect()
        });
    patterns.iter().any(|p| p.is_match(path).unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_config_of_an_older_host_is_refused() {
        let old = r#"{"schema":"jos-vitest-config/1","root":"/r","projects":[]}"#;
        assert_eq!(
            parse(old).unwrap_err(),
            format!("resolved config schema is not {SCHEMA}")
        );
    }

    #[test]
    fn parse_sorts_files_deterministically_for_sharding() {
        let mk = |files: &[&str]| {
            let list: String = files
                .iter()
                .map(|f| format!("\"{f}\""))
                .collect::<Vec<_>>()
                .join(",");
            format!(
                r#"{{"schema":"{SCHEMA}","root":"/r","projects":[{{"name":"p1","root":"/r","environment":"node","isolate":true,"globals":false,"setupFiles":[],"files":[{list}]}}]}}"#
            )
        };
        let a = parse(&mk(&["/r/c.test.ts", "/r/a.test.ts", "/r/b.test.ts"])).unwrap();
        let b = parse(&mk(&["/r/b.test.ts", "/r/c.test.ts", "/r/a.test.ts"])).unwrap();
        assert_eq!(a.files(), b.files());
        assert_eq!(
            a.files(),
            vec![
                PathBuf::from("/r/a.test.ts"),
                PathBuf::from("/r/b.test.ts"),
                PathBuf::from("/r/c.test.ts"),
            ]
        );
    }
}
