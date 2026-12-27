//! `fs.readdir`: `encoding: 'buffer'`, and links to folders.
#![cfg(unix)]
mod common;
mod modes;

#[test]
fn readdir_gives_names_as_bytes() {
    let source = include_str!("data/readdir-buffer/readdir.test.cjs");
    modes::matches_node("readdir-buffer", &[("readdir.test.cjs", source)], 1);
}

#[test]
fn readdir_goes_into_links_to_folders_where_node_does() {
    let source = include_str!("data/readdir-links/links.test.cjs");
    modes::matches_node("readdir-links", &[("links.test.cjs", source)], 1);
}
