// BroadcastChannel, adapted from Node's lib/internal/worker/io.js: each channel has a pair of
// message ports, and a message goes to the ports of the others of its name. Here are the channels of one
// thread; src/node_message_ports.js passes the messages on.
(() => {
const open = new Set();
const invalidThis = () => __codecError(TypeError, 'ERR_INVALID_THIS', 'Value of "this" must be of type BroadcastChannel');
const missing = (name) => __codecError(TypeError, 'ERR_MISSING_ARGS', `The "${name}" argument must be specified`);
class BroadcastChannel extends __NodeEventTarget {
  #name;
  #ports;
  constructor(name) {
    if (arguments.length === 0) throw missing('name');
    super();
    this.#name = `${name}`;
    this.#ports = new __NodeMessageChannel();
    for (const type of ['message', 'messageerror']) this.#ports.port2.on(type, (data) => { if (this.#ports) this.dispatchEvent(new __NodeMessageEvent(type, { data })); });
    open.add(this);
    __broadcastName(this.#name);
  }
  static #of(channel) {
    if (channel === null || typeof channel !== 'object' || !(#name in channel)) throw invalidThis();
    return channel;
  }
  // What another thread said is heard at once: before what that thread does next, such as its end.
  static hear(name, value) {
    for (const channel of [...open]) if (channel.#name === name) channel.#take(value);
  }
  #take(value) {
    if (!this.#ports) return;
    const record = __portEndpoint(this.#ports.port2);
    record.queue.push({ data: __threadCopy(value), ports: [] });
    __portDeliver(record.id);
  }
  static receiver(value) { return value !== null && typeof value === 'object' && #name in value ? value.#ports?.port2 : value; }
  [__kInspect](depth, options) {
    const channel = BroadcastChannel.#of(this);
    if (depth < 0) return 'BroadcastChannel';
    return `BroadcastChannel ${__util.inspect({ name: channel.#name, active: channel.#ports !== undefined }, { ...options, depth: options.depth == null ? null : options.depth - 1 })}`;
  }
  get name() { return BroadcastChannel.#of(this).#name; }
  close() {
    const channel = BroadcastChannel.#of(this), ports = channel.#ports;
    channel.#ports = undefined;
    open.delete(channel);
    ports?.port1.close();
  }
  postMessage(message) {
    const channel = BroadcastChannel.#of(this);
    if (arguments.length === 0) throw missing('message');
    if (!channel.#ports) throw new DOMException('BroadcastChannel is closed.', 'InvalidStateError');
    const sent = globalThis.__ttStructuredClone(message, [], []);
    // (the value itself: a Blob is known by its class, which the clone here does not keep)
    __broadcastPass('broadcast', [channel.#name, message]);
    for (const other of [...open]) if (other !== channel && other.#name === channel.#name) other.#ports.port1.postMessage(sent);
  }
  ref() { BroadcastChannel.#of(this).#ports?.port2.ref(); return this; }
  unref() { BroadcastChannel.#of(this).#ports?.port2.unref(); return this; }
}
const { hear, receiver } = BroadcastChannel;
delete BroadcastChannel.hear;
delete BroadcastChannel.receiver;
__broadcast.deliver = hear;
for (const name of ['name', 'close', 'postMessage']) Object.defineProperty(BroadcastChannel.prototype, name, { enumerable: true });
__defineEventHandler(BroadcastChannel.prototype, 'message');
__defineEventHandler(BroadcastChannel.prototype, 'messageerror');
// takes what waits, before any listener hears it
function receiveMessageOnPort(port) { return __receiveMessageOnPort(receiver(port)); }
// the channels of a test file end with it
__runtimeBackendResets.push(() => open.clear());
return { BroadcastChannel, receiveMessageOnPort };
})()
