// TextEncoderStream and TextDecoderStream (Encoding standard; globals since Node 18), on
// TransformStream. A host that already provides one keeps its own.
const __tcKinds = {
  // The encoder holds back a trailing high surrogate until the next chunk completes the pair.
  TextEncoderStream() {
    const encoder = new TextEncoder();
    let held = '';
    const transform = (chunk, controller) => {
      const text = held + String(chunk);
      const cut = /[\ud800-\udbff]$/.test(text) ? text.length - 1 : text.length;
      held = text.slice(cut);
      if (cut > 0) controller.enqueue(encoder.encode(text.slice(0, cut)));
    };
    const flush = (controller) => { if (held) controller.enqueue(encoder.encode(held)); };
    return { codec: { encoding: 'utf-8' }, stream: new TransformStream({ transform, flush }) };
  },
  // As Node: a missing chunk is refused here, and the other wrong chunks by TextDecoder#decode.
  TextDecoderStream(label = 'utf-8', options = {}) {
    const codec = new TextDecoder(label, options);
    const give = (text, controller) => { if (text) controller.enqueue(text); };
    const transform = (chunk, controller) => {
      if (chunk === undefined) throw Object.assign(new TypeError('The "chunk" argument must be of type string. Received undefined'), { code: 'ERR_INVALID_ARG_TYPE' });
      give(codec.decode(chunk, { stream: true }), controller);
    };
    return { codec, stream: new TransformStream({ transform, flush: (controller) => give(codec.decode(), controller) }) };
  },
};
function __tcClass(name, codecKeys) {
  if (typeof globalThis[name] !== 'undefined') return;
  const keys = [...codecKeys, 'readable', 'writable'];
  const Codec = { [name]: class {
    #parts;
    constructor(...args) { this.#parts = __tcKinds[name](...args); }
    static {
      for (const key of keys) {
        const part = codecKeys.includes(key) ? 'codec' : 'stream';
        Object.defineProperty(this.prototype, key, { get() { return this.#parts[part][key]; }, enumerable: true, configurable: true });
      }
    }
  } }[name];
  Object.defineProperty(Codec.prototype, Symbol.for('nodejs.util.inspect.custom'), { value: __webStreamInspect(name, keys), writable: true, configurable: true });
  Object.defineProperty(globalThis, name, { value: Codec, writable: true, configurable: true });
}
__tcClass('TextEncoderStream', ['encoding']);
__tcClass('TextDecoderStream', ['encoding', 'fatal', 'ignoreBOM']);
