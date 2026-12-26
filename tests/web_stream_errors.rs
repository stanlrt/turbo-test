//! Errors and backpressure through web TransformStreams and pipes, with Node as the control on the
//! same files.
#![cfg(unix)]
mod common;
use common::{json_report, turbo_test, Project};

const FIXTURES: [(&str, &str); 2] = [
    (
        "errors.test.cjs",
        include_str!("data/web-streams/errors.test.cjs"),
    ),
    (
        "backpressure.test.cjs",
        include_str!("data/web-streams/backpressure.test.cjs"),
    ),
];

fn project() -> Project {
    let p = Project::new("web-stream-errors");
    for (name, source) in FIXTURES {
        p.file(name, source);
    }
    p
}

#[test]
fn node_passes_the_fixtures() {
    let p = project();
    let node = std::process::Command::new("node")
        .arg("--test")
        .args(FIXTURES.map(|(name, _)| name))
        .current_dir(&p.dir)
        .output()
        .unwrap();
    let output = String::from_utf8_lossy(&node.stdout);
    assert!(node.status.success(), "{output}");
}

#[test]
fn transforms_and_pipes_match_node_in_node_and_jsdom() {
    for env in ["--environment=node", "--environment=jsdom"] {
        let p = project();
        let args = ["--jobs", "1", "--globals", "--reporter", "json", env];
        let run = turbo_test(&p.dir, &args, &[]);
        let report = json_report(&run);
        assert_eq!(report["numPassedTests"], 16, "{env}: {}", run.all());
        assert_eq!(report["numFailedTests"], 0, "{env}: {}", run.all());
    }
}
