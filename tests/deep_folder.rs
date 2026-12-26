//! `process.chdir` into a folder whose path is longer than the system takes, and work there.
#![cfg(target_os = "linux")]
mod common;
mod modes;

#[test]
fn a_test_works_in_a_folder_that_is_too_deep_for_an_absolute_path() {
    let file = include_str!("data/deep-folder/deep.test.cjs");
    modes::matches_node("deep-folder", &[("deep.test.cjs", file)], 42);
}
