//! A client can end its side of an HTTP connection with its request, and still gets the answer.
#![cfg(unix)]
mod common;
use common::{json_report, turbo_test, Project};
use std::process::Command;

#[test]
fn a_client_that_ends_its_side_gets_its_answer() {
    let p = Project::new("http-half-closed");
    p.with_esbuild();
    p.file("package.json", r#"{"name":"http-half-closed"}"#);
    p.file(
        "jest.config.js",
        "module.exports={testEnvironment:'node'};\n",
    );
    p.file(
        "ends.test.cjs",
        include_str!("data/http-half-closed/ends.test.cjs"),
    );
    let control = Command::new("node")
        // a failed test can leave something open, which would keep Node from ending
        .args(["--test", "--test-force-exit"])
        .arg(p.path("ends.test.cjs"))
        .output()
        .unwrap();
    assert!(
        control.status.success(),
        "Node control: {}",
        String::from_utf8_lossy(&control.stdout)
    );
    let run = turbo_test(&p.dir, &["--jobs", "1", "--reporter", "json"], &[]);
    let report = json_report(&run);
    assert_eq!(report["numPassedTests"], 12, "{}", run.all());
    assert_eq!(report["numFailedTests"], 0, "{}", run.all());
}
