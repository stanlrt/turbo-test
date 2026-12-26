//! The end of a stream goes out before the immediates of the turn, wherever a program ends it.
#![cfg(unix)]
mod common;
use common::{json_report, turbo_test, Project};
use std::process::Command;

#[test]
fn an_end_goes_out_before_the_next_immediate() {
    let p = Project::new("send-off");
    p.with_esbuild();
    p.file("package.json", r#"{"name":"send-off"}"#);
    p.file(
        "jest.config.js",
        "module.exports={testEnvironment:'node'};\n",
    );
    p.file(
        "order.test.cjs",
        include_str!("data/send-off/order.test.cjs"),
    );
    let control = Command::new("node")
        // a failed test can leave something open, which would keep Node from ending
        .args(["--test", "--test-force-exit"])
        .arg(p.path("order.test.cjs"))
        .output()
        .unwrap();
    assert!(
        control.status.success(),
        "Node control: {}",
        String::from_utf8_lossy(&control.stdout)
    );
    let run = turbo_test(&p.dir, &["--jobs", "1", "--reporter", "json"], &[]);
    let report = json_report(&run);
    assert_eq!(report["numPassedTests"], 10, "{}", run.all());
    assert_eq!(report["numFailedTests"], 0, "{}", run.all());
}
