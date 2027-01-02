//! `BroadcastChannel` between threads, with Node as the control: a worker in a process of its own, and
//! one on a thread of the test process.
#![cfg(unix)]
mod common;
mod modes;

#[test]
fn a_broadcast_reaches_the_channels_of_every_thread() {
    let source = include_str!("data/worker-broadcast/broadcast.test.mjs");
    modes::matches_node("worker-broadcast", &[("broadcast.test.mjs", source)], 14);
}
