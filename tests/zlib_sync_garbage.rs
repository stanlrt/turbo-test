//! Bytes after the end of a zlib stream, as Node 22 and Node 24 treat them, with Node as the control
//! on the same file.
#![cfg(unix)]
mod common;
use common::{json_report, turbo_test, Project};

fn project() -> Project {
    let p = Project::new("zlib-garbage");
    p.file("package.json", r#"{"name":"zlib-garbage"}"#);
    p.file(
        "garbage.test.cjs",
        include_str!("data/zlib-options/garbage.test.cjs"),
    );
    p
}

#[test]
fn node_passes_the_fixture() {
    let p = project();
    let node = std::process::Command::new("node")
        .args(["--test", "garbage.test.cjs"])
        .current_dir(&p.dir)
        .output()
        .unwrap();
    let output = String::from_utf8_lossy(&node.stdout);
    assert!(node.status.success(), "{output}");
}

#[test]
fn trailing_bytes_follow_the_node_level() {
    for level in ["22", "24"] {
        let p = project();
        let args = [
            "--jobs",
            "1",
            "--reporter",
            "json",
            "--node-features",
            level,
        ];
        let run = turbo_test(&p.dir, &args, &[]);
        let report = json_report(&run);
        assert_eq!(report["numPassedTests"], 5, "{level}: {}", run.all());
        assert_eq!(report["numFailedTests"], 0, "{level}: {}", run.all());
    }
}
