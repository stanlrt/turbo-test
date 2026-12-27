const test = globalThis.it ?? require('node:test').test;
const assert = require('node:assert');
const { registerHooks } = require('node:module');
const { pathToFileURL } = require('node:url');
const kit = require('kit');
const url = (path) => pathToFileURL(require('node:path').join(__dirname, 'node_modules', path)).href;
const esm = () => kit.load('kit-esm');
const using = async (hooks, run) => { const h = registerHooks(hooks); try { return await run(); } finally { h.deregister(); } };
const code = async (run) => { try { await run(); } catch (error) { return error.code ?? `${error.name}: ${error.message}`; } return 'none'; };
const plain = (value) => JSON.parse(JSON.stringify(value));

test('hooks run last registered first', async () => {
  const { load } = await esm();
  const seen = [];
  const one = registerHooks({ resolve(s, c, next) { seen.push('1 ' + s); const r = next(s, c); seen.push('1 end'); return r; } });
  const two = registerHooks({ resolve(s, c, next) { seen.push('2 ' + s); const r = next(s); seen.push('2 end'); return r; } });
  assert.strictEqual((await load('./n1.js')).n, 1);
  one.deregister(); one.deregister(); two.deregister();
  assert.deepStrictEqual(seen, ['2 ./n1.js', '1 ./n1.js', '1 end', '2 end']);
  seen.length = 0;
  await load('./n1.js?again');
  assert.deepStrictEqual(seen, []);
});
test('resolve of import()', async () => {
  const { load } = await esm();
  const calls = [];
  await using({ resolve(s, context, next) { const r = next(s, context); calls.push([s, context, r]); return r; } }, () => load('./entry.js?q'));
  assert.deepStrictEqual(calls.map(([s, c, r]) => [s, c.parentURL, r.url, r.format]), [
    ['./entry.js?q', url('kit-esm/index.js'), url('kit-esm/entry.js') + '?q', 'module'],
    ['./dep.js', url('kit-esm/entry.js') + '?q', url('kit-esm/dep.js'), 'module'],
    ['./deep.js', url('kit-esm/dep.js'), url('kit-esm/deep.js'), 'module'],
    ['node:path', url('kit-esm/entry.js') + '?q', 'node:path', undefined],
  ]);
  const [, context] = calls[0];
  assert.deepStrictEqual(context.conditions.filter((name) => ['node', 'import', 'module-sync', 'node-addons'].includes(name)).length >= 4, true);
  assert.deepStrictEqual(plain(context.importAttributes), {});
});
test('resolve of require()', async () => {
  const calls = [];
  const hook = { resolve(s, context, next) { const r = next(s, context); calls.push([s, context.parentURL, r.url, context.conditions.includes('require'), context.importAttributes]); return r; } };
  const parts = await using(hook, () => kit.req('./parts.js'));
  assert.strictEqual(parts.part, 5);
  assert.deepStrictEqual(calls, [
    ['./parts.js', url('kit/index.js'), url('kit/parts.js'), true, undefined],
    ['./c5.js', url('kit/parts.js'), url('kit/c5.js'), true, undefined],
    ['os', url('kit/parts.js'), 'node:os', true, undefined],
  ]);
  calls.length = 0;
  await using(hook, () => kit.resolve('./c6'));
  assert.deepStrictEqual(calls.map(([s, , u]) => [s, u]), [['./c6', url('kit/c6.js')]]);
});
test('a hook sends an import to another file', async () => {
  const { load } = await esm();
  const hook = { resolve(s, c, next) { return s === 'virtual-name' ? { url: url('kit-esm/n2.js') + '?v', shortCircuit: true } : next(s, c); } };
  const found = await using(hook, () => load('virtual-name'));
  assert.deepStrictEqual([found.n, found.url], [2, url('kit-esm/n2.js') + '?v']);
  const other = await using({ resolve: (s, c, next) => (s === 'virtual-file' ? next('./c2.js', c) : next(s, c)) }, () => kit.req('virtual-file'));
  assert.strictEqual(other.n, 2);
});
test('a module that is no file', async () => {
  const { load } = await esm();
  const hook = {
    resolve: (s, c, next) => (s.startsWith('virtual:') ? { url: s, format: 'module', shortCircuit: true } : next(s, c)),
    load: (u, c, next) => (u.startsWith('virtual:') ? { format: c.format, source: u === 'virtual:a' ? `import { b } from 'virtual:b'; export const a = b + 1; export const url = import.meta.url; export const file = import.meta.filename;` : 'export const b = 1;', shortCircuit: true } : next(u, c)),
  };
  const a = await using(hook, () => load('virtual:a'));
  assert.deepStrictEqual([a.a, a.url, a.file], [2, 'virtual:a', undefined]);
});
test('load gets and changes the source', async () => {
  const { load } = await esm();
  const seen = [];
  const change = { load(u, c, next) { const r = next(u, c); seen.push([u, c.format, r.format, String(r.source).includes('export const n')]); return { ...r, source: String(r.source).replace(/n = \d/, 'n = 30') }; } };
  assert.strictEqual((await using(change, () => load('./n3.js'))).n, 30);
  assert.deepStrictEqual(seen, [[url('kit-esm/n3.js'), 'module', 'module', true]]);
  const bytes = { load(u, c, next) { return { ...next(u, c), source: new TextEncoder().encode('export const n = "é";') }; } };
  assert.strictEqual((await using(bytes, () => load('./n3.js?bytes'))).n, 'é');
  const buffer = { load() { return { format: 'module', source: new TextEncoder().encode('export const n = 7;').buffer, shortCircuit: true }; } };
  assert.strictEqual((await using(buffer, () => load('./n3.js?buffer'))).n, 7);
});
test('load of require()', async () => {
  const seen = [];
  const change = { load(u, c, next) { const r = next(u, c); seen.push([u, typeof r.source]); return { ...r, source: r.source.replace('n = 3', 'n = 33') }; } };
  const found = await using(change, () => kit.req('./c3.js'));
  assert.deepStrictEqual([found.n, found.file.endsWith('c3.js')], [33, true]);
  assert.deepStrictEqual(seen, [[url('kit/c3.js'), 'string']]);
  assert.strictEqual(kit.req('./c3.js').n, 33);
});
test('formats', async () => {
  const { load } = await esm();
  const as = (format, source) => ({ load: () => ({ format, source, shortCircuit: true }) });
  const common = await using(as('commonjs', 'exports.x = 1; exports.f = typeof __filename;'), () => load('../kit/n4.js?common'));
  assert.deepStrictEqual([common.default.x, common.x, common.default.f], [1, 1, 'string']);
  assert.deepStrictEqual((await using(as('json', '{"x":2}'), () => load('./n4.js?json', { with: { type: 'json' } }))).default, { x: 2 });
  assert.strictEqual((await using(as('module-typescript', 'export const x: number = 3;'), () => load('../../typed.js?ts'))).x, 3);
  assert.strictEqual((await using(as('commonjs', 'exports.x = 4;'), () => kit.req('./c4.js'))).x, 4);
  assert.strictEqual((await using(as('module', 'export const x = 5;'), () => kit.req('./c6.js'))).x, 5);
  assert.deepStrictEqual(await using(as('json', '{"x":6}'), () => kit.req('./data.json')), { x: 6 });
});
test('a built-in module', async () => {
  const { load } = await esm();
  const seen = [];
  await using({ load(u, c, next) { const r = next(u, c); seen.push([u, r.format, r.source]); return r; } }, () => kit.req('node:os'));
  assert.deepStrictEqual(seen, [['node:os', 'builtin', null]]);
  const swap = { resolve: (s, c, next) => (s === 'node:zlib' ? { url: url('kit-esm/n5.js'), shortCircuit: true } : next(s, c)) };
  assert.strictEqual((await using(swap, () => load('node:zlib'))).n, 5);
});
test('conditions', async () => {
  const special = { resolve: (s, c, next) => next(s, { ...c, conditions: [...c.conditions, 'special'] }) };
  const { load } = await esm();
  assert.strictEqual((await using(special, () => load('dual'))).kind, 'special');
  assert.strictEqual(kit.req('dual').kind, 'require');
});
test('resolution functions', async () => {
  const { resolve } = await esm();
  const hook = { resolve: (s, c, next) => (s === 'nowhere' ? { url: url('kit/c1.js'), shortCircuit: true } : next(s, c)) };
  await using(hook, () => {
    assert.strictEqual(resolve('nowhere'), url('kit/c1.js'));
    assert.strictEqual(pathToFileURL(kit.resolve('nowhere')).href, url('kit/c1.js'));
  });
});
test('what is not found', async () => {
  const { load } = await esm();
  const seen = [];
  const hook = { resolve(s, c, next) { try { return next(s, c); } catch (error) { seen.push(error.code); return { url: url('kit-esm/n6.js') + '?' + seen.length, shortCircuit: true }; } } };
  await using(hook, async () => { await load('./missing.js'); await load('missing-package'); await kit.req('./missing.js'); });
  assert.deepStrictEqual(seen, ['ERR_MODULE_NOT_FOUND', 'ERR_MODULE_NOT_FOUND', 'MODULE_NOT_FOUND']);
});
test('the queries of a tracked graph', async () => {
  const { load } = await esm();
  const seen = [];
  const hook = { resolve(s, c, next) {
    const r = next(s, c);
    const tag = /[?&]track=([^&]+)/.exec(c.parentURL ?? '');
    if (tag && s.startsWith('.') && !r.url.includes('track=')) { seen.push(r.url); r.url += `?track=${tag[1]}`; }
    return r;
  } };
  const base = url('kit-esm/');
  const entry = await using(hook, () => load(`${url('kit-esm/entry.js')}?track=0,file:///x/y.js`));
  assert.deepStrictEqual(seen, [url('kit-esm/dep.js'), url('kit-esm/deep.js')]);
  assert.strictEqual(entry.url, url('kit-esm/entry.js') + '?track=0,file:///x/y.js');
  assert.deepStrictEqual(entry.entry[0], 'deep');
});
test('the loads that Node has of its own', async () => {
  const { load } = await esm();
  const pass = { resolve: (s, c, next) => next(s, c), load: (u, c, next) => next(u, c) };
  await using(pass, async () => {
    assert.strictEqual((await load('data:text/javascript,export default 5')).default, 5);
    assert.strictEqual((await load('data:application/javascript,export%20default%206')).default, 6);
    assert.strictEqual((await load('data:application/javascript;charset=utf-8;base64,ZXhwb3J0IGRlZmF1bHQgNw==')).default, 7);
    assert.strictEqual(await code(() => load('../kit-esm')), 'ERR_UNSUPPORTED_DIR_IMPORT');
    assert.strictEqual(await code(() => load('../../notes.odd')), 'ERR_UNKNOWN_FILE_EXTENSION');
    assert.deepStrictEqual((await load('../kit/package.json', { with: { type: 'json' } })).default, { name: 'kit' });
  });
  const broken = { load: () => ({ format: 'module-typescript', source: 'const x: = 1', shortCircuit: true }) };
  assert.notStrictEqual(await using(broken, () => code(() => load('../../typed.js?broken'))), 'none');
});
test('wrong hooks', async () => {
  const { load } = await esm();
  for (const hooks of [{ resolve: 1 }, { load: 'x' }]) assert.throws(() => registerHooks(hooks), { code: 'ERR_INVALID_ARG_TYPE' });
  assert.throws(() => registerHooks(), TypeError);
  assert.throws(() => registerHooks({ resolve: 1 }), { message: 'The "hooks.resolve" property must be of type function. Received type number (1)' });
  registerHooks({}).deregister();
  let n = 0;
  const file = url('kit-esm/n1.js');
  const importing = (hooks) => using(hooks, () => code(() => load(`./n1.js?wrong${n++}`)));
  assert.strictEqual(await importing({ resolve: () => ({ url: file }) }), 'ERR_INVALID_RETURN_PROPERTY_VALUE');
  assert.strictEqual(await importing({ resolve: () => ({ url: 1, shortCircuit: true }) }), 'ERR_INVALID_RETURN_PROPERTY_VALUE');
  assert.strictEqual(await importing({ resolve: () => ({ url: 'file:///x.js', format: 1, shortCircuit: true }) }), 'ERR_INVALID_RETURN_PROPERTY_VALUE');
  assert.strictEqual(await importing({ resolve: () => ({ url: 'file:///x.js', importAttributes: 1, shortCircuit: true }) }), 'ERR_INVALID_RETURN_PROPERTY_VALUE');
  assert.strictEqual(await importing({ load: () => ({ format: 'module', source: 'export {}' }) }), 'ERR_INVALID_RETURN_PROPERTY_VALUE');
  assert.strictEqual(await importing({ load: () => ({ format: 'module', source: 1, shortCircuit: true }) }), 'ERR_INVALID_RETURN_PROPERTY_VALUE');
  assert.strictEqual(await importing({ load: () => ({ format: 2, source: '', shortCircuit: true }) }), 'ERR_INVALID_RETURN_PROPERTY_VALUE');
  assert.strictEqual(await importing({ load: () => ({ source: '', shortCircuit: true }) }), 'ERR_UNKNOWN_MODULE_FORMAT');
  assert.strictEqual(await importing({ load: () => ({ format: 'other', source: '', shortCircuit: true }) }), 'ERR_UNKNOWN_MODULE_FORMAT');
  assert.strictEqual(await importing({ resolve: () => ({ url: 'other:x', shortCircuit: true }) }), 'ERR_UNSUPPORTED_ESM_URL_SCHEME');
  assert.strictEqual(await importing({ resolve() { throw new Error('mine'); } }), 'Error: mine');
  assert.strictEqual(await importing({ load() { throw new RangeError('mine'); } }), 'RangeError: mine');
  await using({ resolve: () => ({ url: 1, shortCircuit: true }) }, () => assert.throws(() => kit.req('./other.js'), { message: 'Expected a URL string to be returned for the "url" from the "resolve" hook but got type number (1).' }));
  assert.strictEqual((await load('./n1.js?right')).n, 1);
});
test('require.resolve of a built-in module', async () => {
  const pass = { resolve: (s, c, next) => next(s, c) };
  await using(pass, () => assert.deepStrictEqual(['fs', 'node:fs', 'path'].map(kit.resolve), ['fs', 'node:fs', 'path']));
});
test('the names of a CommonJS module without a file', async () => {
  const hook = {
    resolve: (s, c, next) => (s.startsWith('virtual:') ? { url: s, shortCircuit: true } : next(s, c)),
    load: (u, c, next) => (u.startsWith('virtual:') ? { format: 'commonjs', source: 'module.exports = [__filename, __dirname];', shortCircuit: true } : next(u, c)),
  };
  await using(hook, () => {
    assert.deepStrictEqual(kit.req('virtual:a/b'), ['virtual:a/b', 'virtual:a']);
    assert.deepStrictEqual(kit.req('virtual:c'), ['virtual:c', '.']);
  });
});
test('no conditions', async () => {
  const none = { resolve: (s, c, next) => next(s, s === '#kind' ? { ...c, conditions: [] } : c) };
  await using(none, async () => {
    assert.strictEqual(require('named').kind().name, 'default');
    assert.strictEqual((await require('named').load()).name, 'default');
  });
});
test('a condition that the request does not have', async () => {
  const named = require('named');
  const only = (conditions) => ({ resolve: (s, c, next) => next(s, s === '#only' ? { ...c, conditions } : c) });
  await using(only(['require']), async () => assert.strictEqual((await named.only()).name, 'node'));
  await using(only(['import']), () => assert.strictEqual(named.requireOnly().name, 'default'));
  await using(only([]), () => assert.throws(() => named.requireOnly()));
});
