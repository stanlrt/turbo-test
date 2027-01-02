//! `fs.writeFileSync` and `fs.appendFileSync` through the functions of `fs` that a test can replace,
//! with Node as the control.
#![cfg(unix)]
mod common;
mod modes;

#[test]
fn write_file_sync_calls_the_public_functions() {
    let source = include_str!("data/fs-public/write.test.cjs");
    modes::matches_node("fs-public", &[("write.test.cjs", source)], 8);
}
