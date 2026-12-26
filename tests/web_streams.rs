//! Web streams as the WHATWG standard has them, and `toWeb` / `fromWeb` between them and
//! node:stream, with Node as the control on the same file and in every way a project is loaded.
#![cfg(unix)]
mod common;
use common::{json_report, repo_root, turbo_test, Project};

/// The fixtures and how many tests each has.
const FIXTURES: [(&str, &str, u64); 3] = [
    (
        "compression.test.cjs",
        include_str!("data/web-streams/compression.test.cjs"),
        7,
    ),
    (
        "streams.test.cjs",
        include_str!("data/web-streams/streams.test.cjs"),
        34,
    ),
    (
        "pipeline.test.cjs",
        include_str!("data/web-streams/pipeline.test.cjs"),
        25,
    ),
];

/// The fixtures, with the repo's installed packages: the Vite host loads vitest from the project.
fn project() -> Project {
    let p = Project::new("web-streams");
    p.file("package.json", r#"{"name":"web-streams"}"#);
    for (name, source, _) in FIXTURES {
        p.file(name, source);
    }
    std::os::unix::fs::symlink(repo_root().join("node_modules"), p.path("node_modules")).unwrap();
    p
}

fn passes(args: &[&str], env: &[(&str, &str)]) {
    let p = project();
    let args = [&["--jobs", "1", "--globals", "--reporter", "json"], args].concat();
    let run = turbo_test(&p.dir, &args, env);
    let report = json_report(&run);
    let tests: u64 = FIXTURES.iter().map(|(_, _, tests)| tests).sum();
    assert_eq!(report["numPassedTests"], tests, "{}", run.all());
    assert_eq!(report["numFailedTests"], 0, "{}", run.all());
}

#[test]
fn node_passes_the_fixtures() {
    let p = project();
    let node = std::process::Command::new("node")
        .arg("--test")
        .args(FIXTURES.map(|(name, _, _)| name))
        .current_dir(&p.dir)
        .output()
        .unwrap();
    let output = String::from_utf8_lossy(&node.stdout);
    assert!(node.status.success(), "{output}");
}

#[test]
fn streams_and_adapters_match_node_in_every_mode() {
    passes(&["--node-features", "22"], &[]);
    passes(&["--node-features", "24"], &[]);
    passes(&[], &[("TURBO_VITE_HOST", "1")]);
    passes(&[], &[("TURBO_VITE_MODULES", "1")]);
}

#[test]
fn streams_and_adapters_match_node_in_jsdom() {
    passes(&["--environment=jsdom"], &[]);
}
