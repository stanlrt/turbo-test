//! `node:stream/web` (Node 16.5, stable 21): the web stream classes as a built-in module.
#![cfg(unix)]
mod common;
use common::{json_report, turbo_test, Project};

const TEST: &str = r#"
import * as web from 'node:stream/web';
import bare from 'stream/web';
import { ReadableStream as RS } from 'node:stream/web';
import { test, expect } from 'vitest';
test('exports are the globals', () => {
  for (const n of ['ReadableStream', 'ReadableStreamDefaultReader', 'ReadableStreamDefaultController', 'WritableStream', 'WritableStreamDefaultWriter', 'WritableStreamDefaultController', 'TransformStream', 'TransformStreamDefaultController']) {
    expect(web[n]).toBe(globalThis[n]);
  }
  expect(RS).toBe(globalThis.ReadableStream);
  expect(bare.ReadableStream).toBe(web.ReadableStream);
});
test('dynamic import gives the same classes', async () => {
  const dyn = await import('node:stream/web');
  expect(dyn.WritableStream).toBe(globalThis.WritableStream);
  expect((await import('stream/web')).TransformStream).toBe(web.TransformStream);
});
test('enqueue and read round-trip', async () => {
  const rs = new web.ReadableStream({ start(c) { c.enqueue('a'); c.enqueue('b'); c.close(); } });
  const reader = rs.getReader();
  expect(await reader.read()).toEqual({ done: false, value: 'a' });
  expect(await reader.read()).toEqual({ done: false, value: 'b' });
  expect(await reader.read()).toEqual({ done: true, value: undefined });
});
test('pipeThrough a TransformStream', async () => {
  const up = new web.TransformStream({ transform(chunk, c) { c.enqueue(chunk.toUpperCase()); } });
  const rs = new web.ReadableStream({ start(c) { c.enqueue('x'); c.enqueue('y'); c.close(); } });
  const out = [];
  await rs.pipeThrough(up).pipeTo(new web.WritableStream({ write(chunk) { out.push(chunk); } }));
  expect(out).toEqual(['X', 'Y']);
});
"#;

const REQUIRE: &str = r#"
test('require gives the globals, with and without the node: prefix', () => {
  const req = require('node:stream/web');
  expect(req).toBe(require('stream/web'));
  expect(req.ReadableStream).toBe(globalThis.ReadableStream);
  expect(req.TransformStream).toBe(globalThis.TransformStream);
});
"#;

fn run_in(name: &str, env: &str, file: (&str, &str), passed: u64) {
    let p = Project::new(name);
    p.file(file.0, file.1);
    if file.0.ends_with(".cjs") {
        let config = format!("module.exports = {{ testEnvironment: '{env}' }};");
        p.file("jest.config.cjs", &config);
    }
    let env_arg = format!("--environment={env}");
    let args = ["--jobs", "1", "--reporter", "json", &env_arg];
    let run = turbo_test(&p.dir, &args, &[]);
    assert_eq!(run.code, Some(0), "{env}: {}", run.all());
    let report = json_report(&run);
    assert_eq!(report["numPassedTests"], passed, "{env}: {}", run.all());
}

#[test]
fn stream_web_module_in_node_and_jsdom() {
    for env in ["node", "jsdom"] {
        run_in("stream-web-module", env, ("module.test.ts", TEST), 4);
        run_in("stream-web-require", env, ("require.test.cjs", REQUIRE), 1);
    }
}
