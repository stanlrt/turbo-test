//! node:zlib's tuning options, with Node as the control on the same file, and bytes exchanged with
//! Node's own zlib in both directions.
#![cfg(unix)]
mod common;
use common::{json_report, turbo_test, Project};
use std::path::Path;
use std::process::Command;

fn node(cwd: &Path, args: &[&str]) {
    let out = Command::new("node")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// Node reads what turbo-test wrote, with the same window and an output buffer smaller than it.
const READ_WITH_NODE: &str = "
const zlib = require('node:zlib');
const { data, written } = JSON.parse(require('node:fs').readFileSync('written.json', 'utf8'));
if (written.length !== 69) throw new Error('streams: ' + written.length);
for (const { unpack, reader, packed } of written) {
  const read = zlib[unpack + 'Sync'](Buffer.from(packed, 'hex'), reader).toString('hex');
  if (read !== data) throw new Error(unpack + JSON.stringify(reader));
}";

#[test]
fn zlib_options_match_node_and_exchange_bytes_with_it() {
    let p = Project::new("zlib-options");
    p.with_esbuild();
    p.file("package.json", r#"{"name":"zlib-options"}"#);
    p.file(
        "jest.config.js",
        "module.exports = { testEnvironment: 'node' };\n",
    );
    p.file(
        "node-bytes.json",
        include_str!("data/zlib-options/node-bytes.json"),
    );
    p.file(
        "options.test.cjs",
        include_str!("data/zlib-options/options.test.cjs"),
    );
    node(&p.dir, &["--test", "options.test.cjs"]);
    let written = p.dir.join("written.json");
    let written = written.to_str().unwrap();
    let run = turbo_test(
        &p.dir,
        &[
            "--jobs",
            "1",
            "--reporter",
            "json",
            "--testTimeout",
            "30000",
            "--node-features",
            "24",
        ],
        &[("ZLIB_OPTIONS_OUT", written)],
    );
    let report = json_report(&run);
    assert_eq!(report["numPassedTests"], 18, "{}", run.all());
    assert_eq!(report["numFailedTests"], 0, "{}", run.all());
    node(&p.dir, &["-e", READ_WITH_NODE]);
}
