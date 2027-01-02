// The two functions that both sides of a `worker_threads.Worker` use: the test process
// (src/node_worker.js) and the worker's Node process, which gets their source
// (src/node_worker_child.js). They must not use anything from outside themselves but globals.

// The channel over Node's IPC: a stream of records (type, length, bytes), cut into parts. One part
// is in flight, and what is sent meanwhile goes together in the next one. So neither a large
// value nor a burst of small ones fills the pipe's queue.
function __workerChannel(write) {
  const PART = 393216;
  const HEADER = 5;
  const types = ['start', 'message', 'stdin', 'stdinEnd', 'load', 'ask', 'online', 'messageerror', 'error', 'unsendable', 'stdout', 'stderr', 'answer', 'exit', 'broadcast', 'channel'];
  let queue = [];
  let first = 0;
  let offset = 0;
  let sending = false;
  let whenEmpty = null;
  let pieces = [];
  let held = 0;
  let wanted = HEADER;

  function nextBytes(room) {
    const bytes = queue[first].subarray(offset, offset + room);
    offset += bytes.length;
    if (offset === queue[first].length) { queue[first++] = null; offset = 0; }
    return bytes;
  }
  function compact() {
    if (first * 2 < queue.length) return;
    queue = queue.slice(first);
    first = 0;
  }
  function nextPart() {
    const parts = [];
    for (let room = PART; room > 0 && first < queue.length; room -= parts.at(-1).length) parts.push(nextBytes(room));
    compact();
    return Buffer.concat(parts).toString('base64');
  }
  function flush() {
    if (sending) return;
    if (first === queue.length) { whenEmpty?.(); return; }
    sending = true;
    write({ part: nextPart() }, () => { sending = false; flush(); });
  }
  return {
    send(type, bytes) {
      const header = Buffer.alloc(HEADER);
      header[0] = types.indexOf(type);
      header.writeUInt32LE(bytes.length, 1);
      queue.push(header, bytes);
      flush();
    },
    clear() { queue = []; first = offset = 0; },
    finish(callback) { whenEmpty = callback; flush(); },
    // the records that are complete with this part, as [type, bytes]
    receive(part) {
      pieces.push(Buffer.from(part, 'base64'));
      held += pieces.at(-1).length;
      if (held < wanted) return [];
      const bytes = pieces.length === 1 ? pieces[0] : Buffer.concat(pieces);
      const records = [];
      let at = 0;
      wanted = HEADER;
      while (bytes.length - at >= wanted) {
        const end = at + HEADER + bytes.readUInt32LE(at + 1);
        if (end > bytes.length) { wanted = end - at; break; }
        records.push([types[bytes[at]], bytes.subarray(at + HEADER, end)]);
        at = end;
      }
      pieces = [bytes.subarray(at)];
      held = bytes.length - at;
      return records;
    },
  };
}

// Values. V8's format has no form for the classes that Node itself makes cloneable: it writes them
// as plain objects. So a value that holds some goes as [value, objects, parts]. V8 keeps
// identity, so `objects` are the places in `value` where the other side puts what it makes
// from `parts`. `copy` clones [value, objects], and `refuse` throws for what cannot cross.
function __workerValues({ crypto, keyOf, blobBytes, copy, refuse, serialize, deserialize }) {
  const isA = (name, value) => typeof globalThis[name] === 'function' && value instanceof globalThis[name];
  const encodings = { private: 'pkcs8', public: 'spki' };
  // (a copy: V8 would write the whole pool behind a small Buffer)
  const keyBytes = (key) => new Uint8Array(key.export(key.type === 'secret' ? undefined : { format: 'der', type: encodings[key.type] }));
  const keyParts = (key) => ({ type: key.type, bytes: keyBytes(key) });
  function makeKey({ type, bytes }) {
    if (type === 'secret') return crypto.createSecretKey(bytes);
    const create = type === 'private' ? crypto.createPrivateKey : crypto.createPublicKey;
    return create({ key: Buffer.from(bytes), format: 'der', type: encodings[type] });
  }
  function makeException({ message, name, stack }) {
    return Object.defineProperty(new DOMException(message, name), 'stack', { value: stack, writable: true, configurable: true });
  }
  const kinds = {
    File: {
      is: (value) => isA('File', value),
      parts: (file) => ({ name: file.name, type: file.type, lastModified: file.lastModified, bytes: blobBytes(file) }),
      make: (parts) => new File([parts.bytes], parts.name, parts),
    },
    Blob: {
      is: (value) => isA('Blob', value),
      parts: (blob) => ({ type: blob.type, bytes: blobBytes(blob) }),
      make: (parts) => new Blob([parts.bytes], parts),
    },
    CryptoKey: {
      is: (value) => isA('CryptoKey', value),
      parts: (key) => ({ key: keyParts(keyOf(key)), algorithm: key.algorithm, extractable: key.extractable, usages: key.usages }),
      make: ({ key, algorithm, extractable, usages }) => makeKey(key).toCryptoKey(algorithm, extractable, usages),
    },
    KeyObject: { is: (value) => value instanceof crypto.KeyObject, parts: keyParts, make: makeKey },
    DOMException: {
      is: (value) => isA('DOMException', value),
      parts: ({ message, name, stack }) => ({ message, name, stack }),
      make: makeException,
    },
  };

  // what V8 writes of an object
  function children(value) {
    if (value instanceof Map) return [...value].flat();
    if (value instanceof Set) return [...value];
    if (value instanceof Error) return [value.cause];
    if (ArrayBuffer.isView(value)) return [value.buffer];
    return value instanceof ArrayBuffer ? [] : Object.values(value);
  }
  // `enter` gets each object once, and says whether to look inside
  function walk(root, enter) {
    const seen = new Set();
    const waiting = [root];
    while (waiting.length) {
      const value = waiting.pop();
      if (typeof value !== 'object' || value === null || seen.has(value)) continue;
      seen.add(value);
      if (enter(value)) for (const child of children(value)) waiting.push(child);
    }
  }
  function putMembers(value, swap) {
    const members = [...value];
    value.clear();
    for (const member of members) if (value instanceof Map) value.set(swap(member[0]), swap(member[1])); else value.add(swap(member));
  }
  function putProperties(value, swap) {
    for (const name of value instanceof Error ? ['cause'] : Object.keys(value)) {
      const item = value[name];
      if (swap(item) !== item) value[name] = swap(item);
    }
  }
  function replace(root, map) {
    const swap = (item) => map.has(item) ? map.get(item) : item;
    walk(root, (value) => {
      if (map.has(value)) return false;
      if (value instanceof Map || value instanceof Set) putMembers(value, swap);
      else if (!ArrayBuffer.isView(value)) putProperties(value, swap);
      return true;
    });
    return swap(root);
  }
  function find(value) {
    const objects = [];
    const parts = [];
    walk(value, (item) => {
      const kind = Object.keys(kinds).find((name) => kinds[name].is(item));
      if (!kind) { refuse(item); return true; }
      objects.push(item);
      parts.push({ kind, ...kinds[kind].parts(item) });
      return false;
    });
    return { objects, parts };
  }
  function make(parts) {
    try { return kinds[parts.kind].make(parts); }
    catch (error) { throw new Error('receiving this ' + parts.kind + ': ' + error.message); }
  }
  return {
    replace,
    // a promise if the bytes of a Blob come later, as in Node
    encode(value, transfer) {
      const { objects, parts } = find(value);
      if (!objects.length) return serialize(copy([value], transfer));
      const copied = copy([value, objects], transfer);
      const finish = () => serialize([...copied, parts]);
      const late = parts.filter((part) => part.bytes instanceof Promise);
      if (!late.length) return finish();
      return Promise.all(late.map(async (part) => { part.bytes = await part.bytes; })).then(finish);
    },
    decode(bytes) {
      const [value, objects, parts] = deserialize(bytes);
      return objects ? replace(value, new Map(objects.map((object, index) => [object, make(parts[index])]))) : value;
    },
  };
}
