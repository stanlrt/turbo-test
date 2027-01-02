// The program of the Node process behind one `worker_threads.Worker` (src/node_worker.js sends
// its source to `node -`). It creates the real Worker and relays its events. It must not use
// anything from outside this function but its arguments (src/node_worker_shared.js).
function __workerChildMain(openChannel, openValues) {
  const { BroadcastChannel, Worker, setEnvironmentData } = require('node:worker_threads');
  const crypto = require('node:crypto');
  const v8 = require('node:v8');
  const { finished } = require('node:stream');
  const STOPPED = 1;
  let worker = null;
  let loadTimer = null;
  let last = null;
  const channel = openChannel((message, done) => process.send(message, done));

  function serialize(value) {
    const serializer = new v8.Serializer();
    serializer.writeHeader();
    serializer.writeValue(value);
    return serializer.releaseBuffer();
  }
  const wireVersion = serialize(null)[1];
  // Version 16 of V8's format differs from 15 only in lengths of 4 GB and more, so an older
  // Node may read it as its own version.
  function deserialize(bytes) {
    if (bytes[1] === 16 && wireVersion === 15) bytes[1] = 15;
    const deserializer = new v8.Deserializer(bytes);
    deserializer.readHeader();
    return deserializer.readValue();
  }
  // KeyObject.from() warns of a key that is not extractable; no code of the user's asked for it.
  function keyOf(key) {
    const { noDeprecation } = process;
    process.noDeprecation = true;
    try { return crypto.KeyObject.from(key); } finally { process.noDeprecation = noDeprecation; }
  }
  // What a worker sent is a clone already: only V8's own classes, and those that Node adds.
  const plain = new Set([Object, Array, Map, Set, Date, RegExp, ArrayBuffer, Boolean, Number, String, BigInt,
    Error, TypeError, RangeError, SyntaxError, ReferenceError, EvalError, URIError].map((type) => type.prototype));
  function refuse(value) {
    if (ArrayBuffer.isView(value) || plain.has(Object.getPrototypeOf(value))) return;
    const tag = Object.prototype.toString.call(value).slice(8, -1);
    throw Object.assign(new Error(tag), { unsendable: tag === 'Object' ? value.constructor.name : tag });
  }
  const values = openValues({
    crypto, keyOf, refuse, serialize, deserialize,
    blobBytes: (blob) => blob.arrayBuffer().then((buffer) => new Uint8Array(buffer)),
    // this side owns the value, so it needs no other clone; V8 cannot write a native object
    copy([value, objects]) {
      if (!objects) return [value];
      const places = objects.map(() => ({}));
      return [values.replace(value, new Map(objects.map((object, index) => [object, places[index]]))), places];
    },
  });

  // In the order of the calls, also while the bytes of a Blob are read.
  function post(type, bytes = Buffer.alloc(0)) {
    if (!last && !(bytes instanceof Promise)) { channel.send(type, bytes); return; }
    const mine = Promise.resolve(last).then(() => bytes).then((ready) => channel.send(type, ready), (error) => channel.send('unsendable', describeUnsendable(error))).then(() => { if (last === mine) last = null; });
    last = mine;
  }
  function describeUnsendable(error) { return serialize({ name: error.unsendable, message: error.message }); }
  // The error event's value is an object that Node built on the error's prototype, which V8's
  // format takes for a plain object: send its parts, and build it again on the other side.
  function ownProperties(error) {
    const kept = {};
    for (const name of Object.getOwnPropertyNames(error)) {
      if (name === 'message' || name === 'stack' || name === 'cause') continue;
      try { serialize(error[name]); } catch { continue; }
      kept[name] = error[name];
    }
    return kept;
  }
  function describe(error, depth = 0) {
    if (!(error instanceof Error)) return { value: error };
    const type = ['TypeError', 'RangeError', 'SyntaxError', 'ReferenceError', 'EvalError', 'URIError'].find((name) => error instanceof globalThis[name]);
    const parts = { type: type || 'Error', message: String(error.message), stack: String(error.stack), own: ownProperties(error) };
    if (Object.hasOwn(error, 'cause') && depth < 8) parts.cause = describe(error.cause, depth + 1);
    return parts;
  }
  function encodeError(error) {
    const parts = describe(error);
    try { return serialize(parts); } catch { return serialize({ ...parts, value: String(error), cause: undefined }); }
  }
  function postValue(type, value) {
    let bytes;
    try { bytes = values.encode(value); } catch (error) { bytes = Promise.reject(error); }
    post(type, bytes);
  }
  // The channel of this thread that stands for all of a name outside of this process.
  const relays = new Map();
  function relayOf(name) {
    if (!relays.has(name)) {
      const relay = new BroadcastChannel(name);
      relay.onmessage = ({ data }) => postValue('broadcast', [name, data]);
      relay.unref();
      relays.set(name, relay);
    }
    return relays.get(name);
  }
  function relayOutput(type, stream) {
    stream.on('data', (chunk) => post(type, Buffer.from(chunk)));
    return new Promise((resolve) => finished(stream, resolve));
  }
  async function leave(code) {
    clearInterval(loadTimer);
    post('exit', serialize(code));
    await last;
    channel.finish(() => process.exit(0));
  }
  // The thread ids of a process count its Workers, also one whose constructor throws. Use up the
  // ids of the Workers that the test created before this one, so that both sides see one id.
  function skipThreadIds(count) {
    for (let index = 0; index < count; index++) {
      try { new Worker('', { eval: true, workerData: () => {} }); } catch { /* a function cannot be cloned */ }
    }
  }
  function start({ threadId, environmentData, channels, file, url, options }) {
    for (const [key, value] of environmentData) setEnvironmentData(key, value);
    channels.forEach(relayOf);
    skipThreadIds(threadId - 1);
    try { worker = new Worker(url ? new URL(url) : file, { ...options, stdout: true, stderr: true }); }
    catch (error) { post('error', encodeError(error)); leave(STOPPED); return; }
    const output = [relayOutput('stdout', worker.stdout), relayOutput('stderr', worker.stderr)];
    worker.on('online', () => post('online', serialize(worker.resourceLimits)));
    worker.on('message', (value) => postValue('message', value));
    worker.on('messageerror', (error) => post('messageerror', encodeError(error)));
    worker.on('error', (error) => post('error', encodeError(error)));
    worker.on('exit', (code) => Promise.all(output).then(() => leave(code)));
  }
  function stop() { if (worker) worker.terminate(); else leave(STOPPED); }
  function postLoad() { post('load', serialize(worker.performance.eventLoopUtilization())); }
  function answer(id, promise) {
    promise.then((value) => post('answer', serialize({ id, value })), (error) => post('answer', serialize({ id, error: describe(error) })));
  }
  const requests = {
    start: (bytes) => start(values.decode(bytes)),
    message: (bytes) => worker.postMessage(values.decode(bytes)),
    broadcast: (bytes) => { const [name, value] = values.decode(bytes); relayOf(name).postMessage(value); },
    channel: (bytes) => relayOf(values.decode(bytes)),
    stdin: (bytes) => worker.stdin.write(bytes),
    stdinEnd: () => worker.stdin.end(),
    load: () => { postLoad(); loadTimer = setInterval(postLoad, 100); },
    ask: (bytes) => { const { id, method, args } = values.decode(bytes); answer(id, worker[method](...args)); },
  };
  function serve([type, bytes]) {
    // after a Worker that could not be created, what was sent to it goes nowhere
    if (!worker && type !== 'start') return;
    try { requests[type](bytes); }
    catch (error) { post('unsendable', describeUnsendable(error)); if (!worker) leave(STOPPED); }
  }
  process.on('message', ({ part, stop: stopping }) => {
    if (stopping) stop(); else channel.receive(part).forEach(serve);
  });
  // The test process has gone.
  process.on('disconnect', () => process.exit(0));
}
