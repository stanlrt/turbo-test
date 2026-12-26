//! A `MessagePort` lives until it closes: a garbage collection does not take one that waits.
mod common;
mod modes;

#[test]
fn an_open_port_is_not_collected() {
    let file = include_str!("data/port-lifetime/ports.test.cjs");
    modes::matches_node("port-lifetime", &[("ports.test.cjs", file)], 6);
}
