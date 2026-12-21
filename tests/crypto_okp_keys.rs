#![cfg(unix)]
mod common;
use common::{json_report, turbo_test, Project};

fn project(file: &str, source: &str) -> Project {
    let p = Project::new(&format!("crypto-{file}"));
    p.with_esbuild();
    p.file("package.json", r#"{"name":"crypto-okp-keys"}"#);
    p.file("jest.config.js", "module.exports={testEnvironment:'node'};");
    p.file(&format!("{file}.test.cjs"), source);
    p
}

/// Every test of the file passes, with what the Node version `level` does.
fn passes(p: &Project, level: &str, count: u64) {
    let args = [
        "--jobs",
        "1",
        "--reporter",
        "json",
        "--node-features",
        level,
    ];
    let run = turbo_test(&p.dir, &args, &[]);
    let r = json_report(&run);
    assert_eq!(r["numPassedTests"], count, "{}", run.all());
    assert_eq!(r["numFailedTests"], 0, "{}", run.all());
}

#[test]
fn ed25519_x25519_diffie_hellman_and_ieee_p1363_follow_node() {
    let p = project("okp", include_str!("data/crypto-okp/okp.cjs"));
    passes(&p, "22", 10);
}

#[test]
fn key_functions_check_their_arguments_like_node() {
    let p = project("keys", include_str!("data/crypto-okp/keys.cjs"));
    passes(&p, "22", 11);
    passes(&p, "24", 11);
}

#[test]
fn what_node_24_does_with_keys_needs_its_level() {
    let p = project("node24", include_str!("data/crypto-okp/node24.cjs"));
    passes(&p, "24", 5);
    let p = project("node22", include_str!("data/crypto-okp/node22.cjs"));
    passes(&p, "22", 4);
}
