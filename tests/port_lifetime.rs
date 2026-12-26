//! A `MessagePort` lives until it closes: a garbage collection does not take one that waits.
#![cfg(unix)]
mod common;
use common::{json_report, turbo_test, Project};
use std::process::Command;

#[test]
fn an_open_port_is_not_collected() {
    let p = Project::new("port-lifetime");
    p.with_esbuild();
    p.file("package.json", r#"{"name":"port-lifetime"}"#);
    p.file(
        "jest.config.js",
        "module.exports={testEnvironment:'node'};\n",
    );
    p.file(
        "ports.test.cjs",
        include_str!("data/port-lifetime/ports.test.cjs"),
    );
    let control = Command::new("node")
        .args(["--expose-gc", "--test"])
        .arg(p.path("ports.test.cjs"))
        .output()
        .unwrap();
    assert!(
        control.status.success(),
        "Node control: {}",
        String::from_utf8_lossy(&control.stdout)
    );
    let run = turbo_test(
        &p.dir,
        &["--jobs", "1", "--reporter", "json"],
        &[("TURBO_V8_FLAGS", "--expose-gc")],
    );
    let report = json_report(&run);
    assert_eq!(report["numPassedTests"], 6, "{}", run.all());
    assert_eq!(report["numFailedTests"], 0, "{}", run.all());
}
