//! A client can end its side of an HTTP connection with its request, and still gets the answer.
#![cfg(unix)]
mod common;
mod modes;

#[test]
fn a_client_that_ends_its_side_gets_its_answer() {
    let source = include_str!("data/http-half-closed/ends.test.cjs");
    modes::matches_node("http-half-closed", &[("ends.test.cjs", source)], 12);
}
