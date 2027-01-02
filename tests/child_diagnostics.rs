//! The channels of node:child_process in node:diagnostics_channel, with Node as the control.
#![cfg(unix)]
mod common;
mod modes;

#[test]
fn spawn_tells_its_channels() {
    let files = [
        (
            "spawn.test.cjs",
            include_str!("data/spawn-diagnostics/spawn.test.cjs"),
        ),
        (
            "nothing.cjs",
            include_str!("data/spawn-diagnostics/nothing.cjs"),
        ),
    ];
    modes::matches_node("spawn-diagnostics", &files, 5);
}
