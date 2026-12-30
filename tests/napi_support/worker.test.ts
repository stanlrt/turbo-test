import { test, expect } from 'vitest';
import { MessageChannel, Worker, receiveMessageOnPort } from 'node:worker_threads';

// full.node is compiled by tests/napi_host.rs next to this file. The JS that the addon calls waits for
// a worker that calls the addon too.
const a = require('./full.node');

const WORKER = `
  const { parentPort, workerData: { cells, port, folder } } = require('node:worker_threads');
  const load = () => require(folder + '/full.node');
  if (cells[1]) load();
  parentPort.on('message', (id) => {
    port.postMessage(load().call((value) => load().typeOf(value), null, 'text'));
    Atomics.store(cells, 0, id); Atomics.notify(cells, 0);
  });`;
// calls the addon in a worker, and waits for the answer without the event loop
function caller(loadFirst: boolean) {
  const { port1, port2 } = new MessageChannel();
  const cells = new Int32Array(new SharedArrayBuffer(8));
  cells[1] = Number(loadFirst);
  const worker = new Worker(WORKER, { eval: true, workerData: { cells, port: port2, folder: __dirname }, transferList: [port2] });
  let id = 0;
  const ask = () => {
    worker.postMessage(++id);
    // The previous store can be visible before its notify wakes this wait.
    const deadline = performance.now() + 3000;
    do {
      if (Atomics.wait(cells, 0, id - 1, deadline - performance.now()) === 'timed-out') return 'timed out';
    } while (Atomics.load(cells, 0) === id - 1);
    expect(Atomics.load(cells, 0)).toBe(id);
    return receiveMessageOnPort(port1)?.message;
  };
  return { ask, worker };
}
const STRING = 4;

test.for([true, false])('a callback of the addon waits for a worker that calls it (loaded before: %s)', async (loadFirst) => {
  const { ask, worker } = caller(loadFirst);
  expect(a.call(() => [ask(), a.typeOf('here'), ask()], null)).toEqual([STRING, STRING, STRING]);
  await worker.terminate();
});
test('a callback starts the worker that it waits for', async () => {
  let started: any;
  expect(a.call(() => { started = caller(false); return started.ask(); }, null)).toBe(STRING);
  await started.worker.terminate();
});
test('a callback in a callback starts it, and the outer one waits too', async () => {
  let started: any;
  const answers = a.call(() => [a.call(() => { started = caller(false); return started.ask(); }, null), started.ask()], null);
  expect(answers).toEqual([STRING, STRING]);
  await started.worker.terminate();
});
test('getters, setters, conversions, constructors and traps wait too', async () => {
  const { ask, worker } = caller(true);
  const got: unknown[] = [];
  const hear = () => { got.push(ask()); return 'x'; };
  a.getNamed({ get name() { return hear(); } }, 'name');
  a.setNamed({ set name(value: unknown) { hear(); } }, 'name', 1);
  a.coerce({ toString: hear, valueOf: () => { hear(); return 1; } });
  a.newInstance(class { constructor() { hear(); } });
  a.keys(new Proxy({}, { ownKeys() { hear(); return []; } }));
  expect(got.length).toBeGreaterThanOrEqual(5);
  expect(new Set(got)).toEqual(new Set([STRING]));
  await worker.terminate();
});
test('what a callback throws leaves the addon usable for both', async () => {
  const { ask, worker } = caller(true);
  expect(() => a.call(() => { ask(); throw new Error('from the callback'); }, null)).toThrow('from the callback');
  expect([ask(), a.typeOf('here'), a.call(ask, null)]).toEqual([STRING, STRING, STRING]);
  await worker.terminate();
});
