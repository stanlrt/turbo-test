// @vitest-environment jsdom
const { createRequire } = require('node:module');
const nodeUrl = require('node:url');
const seen = require('url-probe');

test('a URL of Node is one to the test and to its packages', () => {
  const made = nodeUrl.pathToFileURL('/a b');
  expect(made instanceof URL).toBe(true);
  expect(seen.isURL(made)).toBe(true);
  expect(new URL('http://a/') instanceof URL).toBe(true);
  expect(nodeUrl.pathToFileURL(createRequire(__filename).resolve('url-probe')) instanceof URL).toBe(true);
});

test('nothing else is', () => {
  class Own extends URL {}
  expect(new Own('http://a/') instanceof Own).toBe(true);
  expect(nodeUrl.pathToFileURL('/a') instanceof Own).toBe(false);
  for (const other of [{ href: 'http://a/' }, 'http://a/', null, undefined, new URLSearchParams()]) expect(other instanceof URL).toBe(false);
});
