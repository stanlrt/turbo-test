//! URLs of Node beside the `URL` of a jsdom window, and the report of an error with a large graph.
#![cfg(unix)]
mod common;
mod modes;
use common::json_report;

#[test]
fn a_url_of_node_is_one_in_a_jsdom_window() {
    let files = [
        ("url.test.cjs", include_str!("data/window-url/url.test.cjs")),
        (
            "node_modules/url-probe/package.json",
            r#"{"name":"url-probe","main":"index.js"}"#,
        ),
        (
            "node_modules/url-probe/index.js",
            "exports.isURL = (value) => value instanceof URL;",
        ),
    ];
    for env in modes::MODES {
        modes::passes_in(&modes::project("window-url", &files), env, 2);
    }
}

#[test]
fn an_error_with_a_large_graph_is_reported() {
    let graph =
        "let graph = { leaf: 1 }; for (let i = 0; i < 60; i++) graph = { a: graph, b: graph };
        const error = Object.assign(new Error('boom'), { graph });";
    let p = modes::project(
        "error-graph",
        &[
            (
                "thrown.test.cjs",
                &format!("{graph} test('a', () => {{ throw error; }});"),
            ),
            ("loaded.test.cjs", &format!("{graph} throw error;")),
        ],
    );
    let run = common::turbo_test(&p.dir, &["--globals", "--reporter", "json"], &[]);
    let report = json_report(&run);
    assert_eq!(report["numFailedTestSuites"], 2, "{}", run.all());
    assert!(!run.all().contains("out of memory"), "{}", run.all());
    assert!(run.all().contains("boom"), "{}", run.all());
}
