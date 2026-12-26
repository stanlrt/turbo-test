//! TextEncoderStream and TextDecoderStream, with Node as the control on the same file.
#![cfg(unix)]
mod common;
use common::{json_report, turbo_test, Project};

fn project() -> Project {
    let p = Project::new("web-stream-codecs");
    p.file(
        "codecs.test.cjs",
        include_str!("data/web-streams/codecs.test.cjs"),
    );
    p
}

#[test]
fn node_passes_the_fixture() {
    let p = project();
    let node = std::process::Command::new("node")
        .args(["--test", "codecs.test.cjs"])
        .current_dir(&p.dir)
        .output()
        .unwrap();
    let output = String::from_utf8_lossy(&node.stdout);
    assert!(node.status.success(), "{output}");
}

#[test]
fn codecs_match_node_in_node_and_jsdom() {
    for env in ["--environment=node", "--environment=jsdom"] {
        let p = project();
        let args = ["--jobs", "1", "--globals", "--reporter", "json", env];
        let run = turbo_test(&p.dir, &args, &[]);
        let report = json_report(&run);
        assert_eq!(report["numPassedTests"], 7, "{env}: {}", run.all());
        assert_eq!(report["numFailedTests"], 0, "{env}: {}", run.all());
    }
}
