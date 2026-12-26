//! The rest of `node:sqlite`: aggregates, sessions, changesets, serialize, authorizers, tag
//! stores, limits, extensions and backups, and that no name of Node 24 is missing.
#![cfg(unix)]
mod common;
mod modes;

#[test]
fn the_api_matches_node() {
    let source = include_str!("data/node-sqlite/api.test.cjs");
    modes::matches_node("sqlite-api", &[("api.test.cjs", source)], 25);
}

#[test]
fn the_names_are_those_of_node_24() {
    let source = include_str!("data/node-sqlite/names.test.cjs");
    modes::matches_node("sqlite-names", &[("names.test.cjs", source)], 1);
}
