//! The end of a stream goes out before the immediates of the turn, wherever a program ends it.
#![cfg(unix)]
mod common;
mod modes;

#[test]
fn an_end_goes_out_before_the_next_immediate() {
    let file = include_str!("data/send-off/order.test.cjs");
    modes::matches_node("send-off", &[("order.test.cjs", file)], 9);
}
