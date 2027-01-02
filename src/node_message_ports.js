// Owned Node MessagePorts: native handles carry identity; endpoints keep queues per context.
const __portMapGet = Function.prototype.call.bind(Map.prototype.get);
const __portMapSet = Function.prototype.call.bind(Map.prototype.set);
const __portMapDelete = Function.prototype.call.bind(Map.prototype.delete);
const __portWeakGet = Function.prototype.call.bind(WeakMap.prototype.get);
const __portWeakSet = Function.prototype.call.bind(WeakMap.prototype.set);
// A port stays until it closes, as in Node: one that only waits for messages may have no other owner.
const __portEndpoints = new Map();
const __portHandles = new WeakMap();
let __portSequence = 1;
// The messages of a port. Taking the first one costs the same however many wait.
class __PortQueue {
  constructor() { this.clear(); }
  get length() { return this._items.length - this._head; }
  clear() { this._items = []; this._head = 0; }
  push(message) { this._items[this._items.length] = message; }
  shift() {
    if (this._head === this._items.length) return undefined;
    const message = this._items[this._head];
    this._items[this._head++] = undefined;
    // the part that is gone goes when it is the larger one
    if (this._head > 1024 && this._head * 2 > this._items.length) { this._items = this._items.slice(this._head); this._head = 0; }
    return message;
  }
  takeAll() {
    const all = this._items.slice(this._head);
    this.clear();
    return all;
  }
}
// The next file starts without the ports of this one, and hears nothing of them.
function __portReset() {
  if (!__portEndpoints.size) return;
  for (const record of __portEndpoints.values()) {
    globalThis.__ttPortDetach(record.owner);
    record.queue.clear();
    __portDestroyResource(record.resource);
  }
  __portEndpoints.clear();
}
function __portHandle(port) {
  const handle = __portWeakGet(__portHandles, port);
  if (!handle) throw new TypeError('Invalid MessagePort receiver');
  return handle;
}
function __portNewHandle(port) {
  __portWeakSet(__portHandles, port, { refed: false, ports: undefined });
  __initEventTarget(port);
  // As Node's ports, which list both names in eventNames().
  port.on('newListener', __noop).on('removeListener', __noop);
}
function __portEndpoint(port) { return __portMapGet(__portEndpoints, globalThis.__ttPortId(port)); }
function __portResource() { return __runtimeTaskResource(); }
function __portDestroyResource(resource) { if (typeof resource.emitDestroy === 'function') resource.emitDestroy(); }
function __portCloseEvent(port, resource, cleanup = false) {
  __realTimers.setImmediate(() => {
    try { resource.runInAsyncScope(__portClosed, port, port); }
    finally { if (cleanup) __portDestroyResource(resource); }
  });
}
function __portForget(record) {
  __portMapDelete(__portEndpoints, record.id);
  if (!record.delivering) record.queue.clear();
  if (record.wire) record.wire.close();
  else __portForgetPeer(record.peer);
}
// The peer of a port that closed closes too, once it has nothing left to hear.
function __portForgetPeer(id) {
  const peer = __portMapGet(__portEndpoints, id);
  if (!peer) return;
  Object.assign(peer, { peer: null, ended: true });
  __realTimers.setImmediate(() => __portSettled(peer));
}
// The peer is on another thread, and `wire` leads there: `post`, `hear` (takes what has come in) and
// `close`.
function __portAttachWire(record, wire) {
  Object.assign(record, { peer: null, wire });
}
// The other side has closed: the port closes after the last message.
function __portSettled(record) {
  if (record.ended && !record.queue.length) __portClose(record.owner);
}
function __portCreate(id, peer) {
  const port = globalThis.__ttPortCreate(id, __NodeMessagePort.prototype, __portCommit);
  __portNewHandle(port);
  const record = { id, peer, queue: new __PortQueue(), started: false, delivering: false, scheduled: false, generation: 0, owner: port, wire: null, ended: false, resource: __portResource() };
  __portMapSet(__portEndpoints, id, record);
  return port;
}
function __portCommit(before, after) {
  for (let index = 0; index < before.length; index++) {
    const old = before[index], port = after[index];
    const record = __portEndpoint(old);
    __portNewHandle(port);
    const previousResource = record.resource;
    record.resource = __portResource();
    record.generation++;
    record.started = false;
    record.owner = port;
    __portCloseEvent(old, previousResource, true);
  }
}
function __portSchedule(record) {
  if (!record.started || !record.queue.length) return;
  if (record.scheduled) return;
  record.scheduled = true;
  __realTimers.setImmediate(() => __portDeliver(record.id));
}
const __portReady = (record) => record.started && record.queue.length > 0;
// All that waits goes in one turn, or up to 1000 messages when more come meanwhile, as in Node. A
// listener that closes the port does not stop the turn. One that transfers it does: the rest is for
// the new port.
function __portDeliver(id) {
  const record = __portMapGet(__portEndpoints, id);
  if (!record) return;
  record.scheduled = false;
  if (!__portReady(record)) return;
  __portTurn(record, record.owner);
  __portDelivered(record);
}
function __portTurn(record, owner) {
  const { generation } = record;
  record.delivering = true;
  for (let left = Math.max(record.queue.length, 1000); left > 0 && __portReady(record) && record.generation === generation; left--) __portHandOver(record, owner);
  record.delivering = false;
}
function __portHandOver(record, owner) {
  // each is an event of its own: jobs run between two, and what a listener throws stops none
  try { record.resource.runInAsyncScope(__portReceive, owner, owner, record.queue.shift()); } catch (error) { __reportUncaught(error); }
  __processTicksAndRejections();
}
function __portDelivered(record) {
  if (__portMapGet(__portEndpoints, record.id) !== record) { record.queue.clear(); return; }
  __portSchedule(record);
  __portSettled(record);
}
// A port whose prototype was replaced hears nothing.
function __portClosed(port) {
  const event = new __NodeEvent('close');
  port[__kHybridDispatch]?.(event, 'close', event);
}
function __portReceive(port, message) {
  const handle = __portHandle(port);
  handle.ports = message.ports;
  try { port[__kHybridDispatch]?.(message.data, 'message'); } finally { handle.ports = undefined; }
}
function __portStart(port) {
  __portHandle(port);
  if (globalThis.__ttPortDetached(port)) return;
  const record = __portEndpoint(port);
  record.started = true;
  __portSchedule(record);
}
// without a 'message' listener the messages wait again
function __portStop(port) {
  __portHandle(port).refed = false;
  const record = __portEndpoint(port);
  if (record) record.started = false;
}
function __portTransferOptions(options) {
  if (options === undefined) return [];
  if (Array.isArray(options)) return options;
  if (options && typeof options === 'object') return options.transfer || [];
  throw new TypeError('Transfer options must be an array or object');
}
function __portPost(port, value, options) {
  __portHandle(port);
  const transfer = Array.from(__portTransferOptions(options));
  if (transfer.includes(port)) throw new DOMException('Transfer list contains source port', 'DataCloneError');
  const record = __portEndpoint(port);
  if (record?.wire) record.wire.post(value, transfer);
  else __portPostHere(port, value, transfer);
}
function __portPostHere(port, value, transfer) {
  const ports = [];
  const data = globalThis.__ttStructuredClone(value, transfer, ports);
  if (globalThis.__ttPortDetached(port)) return;
  const record = __portEndpoint(port);
  const peer = __portMapGet(__portEndpoints, record.peer);
  if (!peer) return;
  peer.queue.push({ data, ports });
  __portSchedule(peer);
}
function __portClose(port) {
  __portHandle(port);
  if (globalThis.__ttPortDetached(port)) return;
  const record = __portEndpoint(port);
  globalThis.__ttPortDetach(port);
  __portCloseEvent(port, record.resource, true);
  __portForget(record);
}
// The oldest message that waits, at once: for a program that does not let the event loop turn.
function __receiveMessageOnPort(port) {
  if (!__portWeakGet(__portHandles, port)) throw Object.assign(new TypeError('The "port" argument must be a MessagePort instance'), { code: 'ERR_INVALID_ARG_TYPE' });
  const record = globalThis.__ttPortDetached(port) ? undefined : __portEndpoint(port);
  if (!record) return undefined;
  if (record.wire) record.wire.hear();
  const next = record.queue.shift();
  __portSettled(record);
  return next && { message: next.data };
}
Object.defineProperty(__receiveMessageOnPort, 'name', { value: 'receiveMessageOnPort' });
class __NodeMessagePort extends __NodeEventTargetWithEmitter {
  constructor() { throw new TypeError('Illegal constructor'); }
  postMessage(value, options) { __portPost(this, value, options); }
  start() { __portStart(this); }
  close(callback) { if (typeof callback === 'function') this.once('close', callback); __portClose(this); }
  ref() { __portHandle(this).refed = true; return this; }
  unref() { __portHandle(this).refed = false; return this; }
  hasRef() { return !globalThis.__ttPortDetached(this) && __portHandle(this).refed; }
  // the first 'message' listener of any kind starts the port, and the last one to go stops it
  [__kNewListener](size, type, ...rest) {
    if (type === 'message' && size === 1) { __portHandle(this).refed = true; __portStart(this); }
    super[__kNewListener](size, type, ...rest);
  }
  [__kRemoveListener](size, type) { if (type === 'message' && size === 0) __portStop(this); }
  [__kCreateEvent](data, type) {
    if (type !== 'message' && type !== 'messageerror') return super[__kCreateEvent](data, type);
    return new __NodeMessageEvent(type, { data, ports: __portHandle(this).ports });
  }
  [__kInspect]() {
    const handle = __portWeakGet(__portHandles, this);
    if (!handle) return this;
    const state = globalThis.__ttPortDetached(this) ? { active: false } : { active: true, refed: handle.refed };
    return Object.assign(Object.create(__NodeMessagePort.prototype), state, this);
  }
}
Object.defineProperty(__NodeMessagePort, 'name', { value: 'MessagePort' });
__targetEnumerable(__NodeMessagePort.prototype, 'MessagePort', ['postMessage', 'start', 'ref', 'unref', 'hasRef', 'close']);
__defineEventHandler(__NodeMessagePort.prototype, 'message');
__defineEventHandler(__NodeMessagePort.prototype, 'messageerror');
class __NodeMessageChannel {
  constructor() {
    const one = __portSequence++, two = __portSequence++;
    this.port1 = __portCreate(one, two);
    this.port2 = __portCreate(two, one);
  }
}
if (typeof globalThis.MessageChannel === 'undefined') {
  globalThis.MessageChannel = __NodeMessageChannel;
  globalThis.MessagePort = __NodeMessagePort;
}
// ---- BroadcastChannel between threads ----
// A message goes to the channels of its name in every thread. Each thread of the test process, and each
// process of a worker, gives it to its own channels (src/node_broadcast_channel.js) and passes it to the
// ones next to it: its workers and its creator, but not the one that it came from. A process hears its
// worker through channels of its own, so it is told the names that there are outside of it. A name that
// only workers in different processes have is known to nobody, and nothing goes between those.
const __broadcast = { names: new Set(), workers: new Set(), creator: __noop, deliver: __noop };
__runtimeBackendResets.push(() => { __broadcast.names.clear(); __broadcast.workers.clear(); });
function __broadcastPass(type, value, from) {
  for (const state of __broadcast.workers) if (state !== from) __workerGive(state, type, value);
  if (__broadcast.creator !== from) __broadcast.creator(type, value);
}
function __broadcastName(name, from) {
  if (__broadcast.names.has(name)) return;
  __broadcast.names.add(name);
  __broadcastPass('channel', name, from);
}
function __broadcastHear([name, value], from) {
  __broadcast.deliver(name, value);
  __broadcastPass('broadcast', [name, value], from);
}
