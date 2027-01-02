// Vitest's DOM environments have no layout engine. Under `jsdom` and `happy-dom` the runner keeps
// turbo-dom for the DOM itself but reports what those environments report wherever turbo-dom
// would answer from layout, so code takes the branches it takes under Vitest:
//   - element metrics (client*/offset*/scroll* sizes) are 0 and getBoundingClientRect is an
//     empty rect (jsdom 29 Element/HTMLElement; happy-dom 21 Element/HTMLElement);
//   - happy-dom's ResizeObserver and IntersectionObserver never call back (observe/unobserve/
//     disconnect do nothing; takeRecords returns []).
// `turbo-dom` (the runner's own environment name) keeps Chrome's behaviour.
//
// A worker that keeps its isolate keeps one window for its files, and what a setup file has defined
// on it: the profile is applied once, and where another environment follows, only what the runtime
// itself installed gives way.
let __ttAppliedProfile;
const __ttInstalledGlobals = new Map(); // name -> the runtime's own value
function __ttIsInstalled(g, name) {
  if (!__ttInstalledGlobals.has(name)) __ttInstalledGlobals.set(name, g[name]);
  return g[name] === __ttInstalledGlobals.get(name);
}
// globals that code looks for before it uses them, and neither environment has them
const __ttAbsentGlobals = ['Worker', 'SharedWorker'];
const __ttLayoutObservers = ['ResizeObserver', 'ResizeObserverEntry', 'ResizeObserverSize', 'IntersectionObserver', 'IntersectionObserverEntry'];
function __ttRemoveInstalled(g, names) {
  for (const name of names) if (__ttIsInstalled(g, name)) delete g[name];
}
function __ttReplaceInstalled(g, name, value) {
  if (!__ttIsInstalled(g, name)) return;
  __ttInstalledGlobals.set(name, value);
  Object.defineProperty(g, name, { value, writable: true, configurable: true });
  if (g.window && g.window !== g) g.window[name] = value;
}
globalThis.__ttApplyEnvProfile = (env) => {
  if (env !== 'jsdom' && env !== 'happy-dom') return;
  if (__ttAppliedProfile !== env) __ttInstallEnvProfile(globalThis, env);
  else __ttFollowPageUrl(globalThis);
  __ttAppliedProfile = env;
};
function __ttInstallEnvProfile(g, env) {
  if (g.__nodeBuiltins?.util?.TextDecoder) {
    Object.defineProperty(g, 'TextDecoder', { value: g.__nodeBuiltins.util.TextDecoder, writable: true, configurable: true });
  }
  __ttInstallDOMRect(g);
  __ttInstallCssEscape(g);
  __ttFollowPageUrl(g);
  __ttDomNavigator(g, env);
  // jsdom has no layout and no observers of it: a library that looks for them takes its other way.
  __ttRemoveInstalled(g, env === 'jsdom' ? __ttAbsentGlobals.concat(__ttLayoutObservers) : __ttAbsentGlobals);
  __ttWindowScrollProps(g);
  __ttPreserveRawViewTransitionName(g);
  // Document.currentScript is null (not undefined) in browsers, jsdom, and happy-dom.
  if (g.Document?.prototype && !Object.getOwnPropertyDescriptor(g.Document.prototype, 'currentScript')) {
    Object.defineProperty(g.Document.prototype, 'currentScript', { get() { return null; }, configurable: true, enumerable: true });
  }
  // Neither jsdom 29 nor happy-dom 21 implements View Transitions or Pointer Lock;
  // removing them from the prototypes matches Vitest's feature detection.
  if (g.Document?.prototype) {
    try { delete g.Document.prototype.startViewTransition; } catch {}
  }
  if (g.document && Object.prototype.hasOwnProperty.call(g.document, 'startViewTransition')) {
    try { delete g.document.startViewTransition; } catch {}
  }
  if (g.Element?.prototype) {
    try { delete g.Element.prototype.requestPointerLock; } catch {}
  }
  const zero = (proto, names) => {
    if (!proto) return;
    for (const name of names) {
      Object.defineProperty(proto, name, { get() { return 0; }, configurable: true, enumerable: true });
    }
  };
  zero(g.Element?.prototype, ['clientWidth', 'clientHeight', 'clientTop', 'clientLeft', 'scrollWidth', 'scrollHeight']);
  zero(g.HTMLElement?.prototype, ['offsetWidth', 'offsetHeight', 'offsetTop', 'offsetLeft']);
  // Mutable unclamped scrollTop/scrollLeft on Element.prototype (jsdom / happy-dom behaviour).
  if (g.Element?.prototype) {
    const scrollPositions = new WeakMap();
    const posOf = (el) => {
      let p = scrollPositions.get(el);
      if (!p) { p = { top: 0, left: 0 }; scrollPositions.set(el, p); }
      return p;
    };
    Object.defineProperty(g.Element.prototype, 'scrollTop', {
      get() { return posOf(this).top; },
      set(v) { const n = Number(v); posOf(this).top = Number.isFinite(n) ? n : 0; },
      configurable: true,
      enumerable: true,
    });
    Object.defineProperty(g.Element.prototype, 'scrollLeft', {
      get() { return posOf(this).left; },
      set(v) { const n = Number(v); posOf(this).left = Number.isFinite(n) ? n : 0; },
      configurable: true,
      enumerable: true,
    });
  }
  if (g.HTMLElement?.prototype) {
    Object.defineProperty(g.HTMLElement.prototype, 'offsetParent', { get() { return null; }, configurable: true, enumerable: true });
  }
  if (g.Element?.prototype && typeof g.DOMRect === 'function') {
    const rect = function getBoundingClientRect() { return new g.DOMRect(0, 0, 0, 0); };
    Object.defineProperty(g.Element.prototype, 'getBoundingClientRect', { value: rect, writable: true, configurable: true });
    // jsdom 29 returns an empty list (length 0); happy-dom 21 pushes this.getBoundingClientRect() (length 1).
    const rects = env === 'happy-dom'
      ? function getClientRects() {
          const r = this.getBoundingClientRect();
          return { 0: r, length: 1, item(i) { return i === 0 ? r : null; }, [Symbol.iterator]: function* () { yield r; } };
        }
      : function getClientRects() {
          return { length: 0, item() { return null; }, [Symbol.iterator]: function* () {} };
        };
    Object.defineProperty(g.Element.prototype, 'getClientRects', { value: rects, writable: true, configurable: true });
  }
  if (env === 'happy-dom') {
    class ResizeObserver {
      observe() {}
      unobserve() {}
      disconnect() {}
    }
    class IntersectionObserver {
      #callback;
      #options;
      constructor(callback, options) { this.#callback = callback; this.#options = options || {}; }
      observe(_target) {}
      disconnect() {}
      unobserve(_target) {}
      takeRecords() { return []; }
    }
    for (const [name, value] of [['ResizeObserver', ResizeObserver], ['IntersectionObserver', IntersectionObserver]]) {
      __ttReplaceInstalled(g, name, value);
    }
    // happy-dom's requestAnimationFrame is an immediate (its TIMER.setImmediate), its id a number.
    const perf = g.performance;
    Object.defineProperty(g, 'requestAnimationFrame', { value: (cb) => __realTimers.setImmediate(() => cb(perf.now())), writable: true, configurable: true, enumerable: true });
    Object.defineProperty(g, 'cancelAnimationFrame', { value: (id) => __realTimers.clearImmediate(id), writable: true, configurable: true, enumerable: true });
    __ttHappyDomResourceEvents(g);
    __ttHappyDomStorageBinding(g);
    __ttHappyDomInlineDisplay(g);
  }
}

// happy-dom 21's resource events (its HTMLImageElement / HTMLIFrameElement, default settings):
//   <img>: setting `src` dispatches `error` synchronously when the URL does not parse and `load`
//   synchronously for a data: URL; any other URL loads nothing (image file loading is off).
//   <iframe>: when connected, or when its srcdoc/src changes while connected, a srcdoc page
//   dispatches `load` in a real-clock immediate (happy-dom's requestAnimationFrame); a src page
//   dispatches `error` synchronously (iframe page loading is off). Nothing else fires.
function __ttHappyDomResourceEvents(g) {
  const img = g.HTMLImageElement?.prototype, frame = g.HTMLIFrameElement?.prototype, el = g.Element?.prototype, node = g.Node?.prototype;
  if (!img || !frame || !el || !node || el.__ttHappyResources) return;
  Object.defineProperty(el, '__ttHappyResources', { value: true });
  const fire = (target, type) => target.dispatchEvent(new g.Event(type));
  const base = () => String(g.document.URL);
  const parses = (value) => { try { new URL(value, base()); return true; } catch { return false; } };
  const loadedSrcdoc = new WeakMap();
  const loadPage = (iframe) => {
    if (!iframe.isConnected) { loadedSrcdoc.delete(iframe); return; }
    const srcdoc = iframe.getAttribute('srcdoc');
    if (srcdoc !== null) {
      if (loadedSrcdoc.get(iframe) === srcdoc) return;
      loadedSrcdoc.set(iframe, srcdoc);
      // through window.requestAnimationFrame: an immediate (happy-dom's), or the fake clock's
      // next frame while fake timers fake it, as under Vitest
      g.requestAnimationFrame(() => fire(iframe, 'load'));
      return;
    }
    loadedSrcdoc.delete(iframe);
    fire(iframe, 'error');
  };
  let sawIframe = false;
  let sawResourceEl = false;
  let hooksInstalled = false;
  let attrHooksInstalled = false;
  const checkInsertedNode = (n) => {
    if (!n || typeof n !== 'object') return;
    const nt = n.nodeType;
    if (nt === 1) {
      if (!n.isConnected) return;
      if (n.localName === 'iframe') loadPage(n);
      else if (n.firstElementChild !== null && n.querySelectorAll) {
        const frames = n.querySelectorAll('iframe');
        for (let i = 0; i < frames.length; i++) if (frames[i].isConnected) loadPage(frames[i]);
      }
    } else if (nt === 11 && n.querySelectorAll) {
      const frames = n.querySelectorAll('iframe');
      for (let i = 0; i < frames.length; i++) if (frames[i].isConnected) loadPage(frames[i]);
    }
  };
  const wrapSingle = (proto, name) => {
    const original = proto[name];
    if (typeof original !== 'function') return;
    proto[name] = function (child, ref) {
      if (!child || typeof child !== 'object') {
        return arguments.length === 1 ? original.call(this, child) : original.apply(this, arguments);
      }
      if (child.nodeType === 11) {
        const fragChildren = child.firstChild ? Array.from(child.childNodes) : null;
        const result = arguments.length === 1 ? original.call(this, child) : original.apply(this, arguments);
        if (fragChildren) for (let i = 0; i < fragChildren.length; i++) checkInsertedNode(fragChildren[i]);
        return result;
      }
      const result = arguments.length === 1 ? original.call(this, child) : original.apply(this, arguments);
      checkInsertedNode(child);
      return result;
    };
  };
  const wrapMulti = (proto, name) => {
    const original = proto[name];
    if (typeof original !== 'function') return;
    proto[name] = function () {
      const pending = [];
      for (let i = 0; i < arguments.length; i++) {
        const n = arguments[i];
        if (!n || typeof n !== 'object') continue;
        if (n.nodeType === 11) {
          for (let c = n.firstChild; c; c = c.nextSibling) pending.push(c);
        } else {
          pending.push(n);
        }
      }
      const result = original.apply(this, arguments);
      for (let i = 0; i < pending.length; i++) checkInsertedNode(pending[i]);
      return result;
    };
  };
  const installIframeHooks = () => {
    if (hooksInstalled) return;
    hooksInstalled = true;
    wrapSingle(node, 'appendChild');
    wrapSingle(node, 'insertBefore');
    wrapSingle(node, 'replaceChild');
    for (const name of ['append', 'prepend', 'before', 'after', 'replaceWith', 'replaceChildren']) {
      wrapMulti(el, name);
      if (g.DocumentFragment) wrapMulti(g.DocumentFragment.prototype, name);
    }
  };
  const onAttribute = (element, name, value, previous) => {
    if (element instanceof g.HTMLImageElement && name === 'src') {
      if (!parses(value)) fire(element, 'error');
      else if (/^\s*data:([^,]+)?,(.*)/.test(new URL(value, base()).href)) fire(element, 'load');
    } else if (element instanceof g.HTMLIFrameElement) {
      if (!sawIframe) { sawIframe = true; installIframeHooks(); }
      if (name === 'srcdoc' || (name === 'src' && value && element.getAttribute('srcdoc') === null && value !== previous)) loadPage(element);
    }
  };
  const setAttribute = el.setAttribute;
  const installAttrHooks = () => {
    if (attrHooksInstalled) return;
    attrHooksInstalled = true;
    el.setAttribute = function (name, value) {
      if (typeof name === 'string') {
        const len = name.length;
        if (len !== 3 && len !== 6) return setAttribute.call(this, name, value);
        const lower = (name === 'src' || name === 'srcdoc') ? name : name.toLowerCase();
        if (lower !== 'src' && lower !== 'srcdoc') return setAttribute.call(this, name, value);
        const previous = this.getAttribute(lower);
        const result = setAttribute.call(this, name, value);
        onAttribute(this, lower, String(value), previous);
        return result;
      }
      const key = String(name).toLowerCase();
      if (key !== 'src' && key !== 'srcdoc') return setAttribute.call(this, name, value);
      const previous = this.getAttribute(key);
      const result = setAttribute.call(this, name, value);
      onAttribute(this, key, String(value), previous);
      return result;
    };
    for (const [proto, prop] of [[img, 'src'], [frame, 'src'], [frame, 'srcdoc']]) {
      const desc = Object.getOwnPropertyDescriptor(proto, prop);
      if (!desc || !desc.set) continue;
      Object.defineProperty(proto, prop, {
        ...desc,
        set(value) { this.setAttribute(prop, value); },
      });
    }
  };
  const markHtml = (html) => {
    if (sawIframe && sawResourceEl) return;
    if (html != null) {
      const s = typeof html === 'string' ? html : String(html);
      if (!sawResourceEl && s.length >= 4 && (s.includes('<img') || s.includes('<IMG') || /<img/i.test(s))) {
        sawResourceEl = true;
        installAttrHooks();
      }
      if (!sawIframe && s.length >= 7 && (s.includes('iframe') || s.includes('IFRAME') || /<iframe/i.test(s))) {
        sawIframe = true;
        sawResourceEl = true;
        installAttrHooks();
        installIframeHooks();
      }
    }
  };
  const markTag = (tag) => {
    if (sawIframe && sawResourceEl) return;
    if (tag != null) {
      const s = typeof tag === 'string' ? tag : String(tag);
      if (!sawResourceEl && s.length === 3 && (s === 'img' || s.toLowerCase() === 'img')) {
        sawResourceEl = true;
        installAttrHooks();
      } else if (!sawIframe && s.length === 6 && (s === 'iframe' || s.toLowerCase() === 'iframe')) {
        sawIframe = true;
        sawResourceEl = true;
        installAttrHooks();
        installIframeHooks();
      }
    }
  };
  const docProto = g.Document?.prototype;
  if (docProto) {
    const ce = docProto.createElement;
    if (typeof ce === 'function') {
      docProto.createElement = function (tag, opts) {
        if (!sawIframe || !sawResourceEl) markTag(tag);
        return arguments.length === 1 ? ce.call(this, tag) : ce.apply(this, arguments);
      };
    }
    const cens = docProto.createElementNS;
    if (typeof cens === 'function') {
      docProto.createElementNS = function (ns, tag, opts) {
        if (!sawIframe || !sawResourceEl) markTag(tag);
        return arguments.length === 2 ? cens.call(this, ns, tag) : cens.apply(this, arguments);
      };
    }
    for (const m of ['write', 'writeln']) {
      const orig = docProto[m];
      if (typeof orig === 'function') {
        docProto[m] = function () {
          if (!sawIframe || !sawResourceEl) for (let i = 0; i < arguments.length; i++) markHtml(arguments[i]);
          return orig.apply(this, arguments);
        };
      }
    }
  }
  if (typeof g.Image === 'function') {
    const OrigImage = g.Image;
    const WrappedImage = function Image(w, h) {
      if (!sawResourceEl) { sawResourceEl = true; installAttrHooks(); }
      return arguments.length === 0 ? new OrigImage() : arguments.length === 1 ? new OrigImage(w) : new OrigImage(w, h);
    };
    WrappedImage.prototype = OrigImage.prototype;
    Object.setPrototypeOf(WrappedImage, OrigImage);
    Object.defineProperty(g, 'Image', { value: WrappedImage, writable: true, configurable: true, enumerable: false });
    if (g.window && g.window !== g) g.window.Image = WrappedImage;
  }
  for (const proto of [el, g.ShadowRoot?.prototype]) {
    if (!proto) continue;
    for (const prop of ['innerHTML', 'outerHTML']) {
      const d = Object.getOwnPropertyDescriptor(proto, prop);
      if (d && typeof d.set === 'function') {
        const origSet = d.set;
        Object.defineProperty(proto, prop, {
          ...d,
          set(v) {
            if (!sawIframe || !sawResourceEl) markHtml(v);
            return origSet.call(this, v);
          },
        });
      }
    }
  }
  if (typeof el.insertAdjacentHTML === 'function') {
    const origIah = el.insertAdjacentHTML;
    el.insertAdjacentHTML = function (pos, html) {
      if (!sawIframe || !sawResourceEl) markHtml(html);
      return origIah.call(this, pos, html);
    };
  }
  if (g.Range?.prototype?.createContextualFragment) {
    const origCcf = g.Range.prototype.createContextualFragment;
    g.Range.prototype.createContextualFragment = function (html) {
      if (!sawIframe || !sawResourceEl) markHtml(html);
      return origCcf.call(this, html);
    };
  }
  if (g.DOMParser?.prototype?.parseFromString) {
    const origPfs = g.DOMParser.prototype.parseFromString;
    g.DOMParser.prototype.parseFromString = function (html, type) {
      if (!sawIframe || !sawResourceEl) markHtml(html);
      return origPfs.call(this, html, type);
    };
  }
}

// `navigator` as each environment answers it (jsdom 29, happy-dom 21): getters of the prototype, which
// a test can replace with `vi.spyOn(navigator, 'onLine', 'get')`.
const __ttNavigatorAgent = (system, name) => `Mozilla/5.0 (${system}) AppleWebKit/537.36 (KHTML, like Gecko) ${name}`;
const __ttNavigatorPlatform = () => process.platform[0].toUpperCase() + process.platform.slice(1) + ' ' + process.arch;
const __ttNavigators = {
  jsdom: {
    userAgent: () => __ttNavigatorAgent(process.platform, 'jsdom/29.1.1'), platform: () => '', appVersion: () => '4.0',
    productSub: () => '20030107', vendor: () => 'Apple Computer, Inc.', hardwareConcurrency: () => __os.cpus().length,
  },
  'happy-dom': {
    userAgent: () => __ttNavigatorAgent('X11; ' + __ttNavigatorPlatform(), 'HappyDOM/21.0.4'), platform: () => 'X11; ' + __ttNavigatorPlatform(),
    appVersion: () => __ttNavigators['happy-dom'].userAgent().slice('Mozilla/'.length),
    productSub: () => '20100101', vendor: () => '', hardwareConcurrency: () => 8,
    maxTouchPoints: () => 0, webdriver: () => true, doNotTrack: () => 'unspecified',
  },
};
const __ttNavigatorShared = {
  appCodeName: () => 'Mozilla', appName: () => 'Netscape', product: () => 'Gecko', vendorSub: () => '',
  onLine: () => true, cookieEnabled: () => true, language: () => 'en-US',
};
let __ttInstalledNavigator;
// the DOM's own answers go, once: the prototype has them, and later own ones are a setup file's
function __ttTakeNavigator(navigator, answers) {
  if (!__ttInstalledNavigator) for (const name of [...Object.keys(answers), 'maxTouchPoints']) delete navigator[name];
  __ttInstalledNavigator = navigator;
}
function __ttDomNavigator(g, env) {
  const navigator = g.navigator;
  if (!navigator || navigator !== (__ttInstalledNavigator ?? navigator)) return;
  class Navigator { constructor() { throw new TypeError('Illegal constructor'); } }
  const languages = Object.freeze(['en-US', 'en']);
  const answers = { ...__ttNavigatorShared, languages: () => languages, ...__ttNavigators[env] };
  for (const [name, get] of Object.entries(answers)) {
    Object.defineProperty(Navigator.prototype, name, { get: { get() { return get(); } }.get, enumerable: true, configurable: true });
  }
  Object.defineProperty(Navigator.prototype, Symbol.toStringTag, { value: 'Navigator', configurable: true });
  if (env === 'jsdom') Navigator.prototype.javaEnabled = function javaEnabled() { return false; };
  __ttTakeNavigator(navigator, answers);
  Object.setPrototypeOf(navigator, Navigator.prototype);
  Object.defineProperty(g, 'Navigator', { value: Navigator, writable: true, configurable: true });
}

// ---- the global `jsdom` of Vitest's jsdom environment ----
// Vitest puts the JSDOM object there that holds the page. This one is for turbo-dom's page, with the
// members that do not need jsdom itself.
let __ttPageHistory; // the page's own history, whatever a test puts in its place
globalThis.__ttKeepHistory = (w) => {
  const { history } = w;
  if (!history) return;
  const { replaceState } = history;
  const { get } = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(history), 'state');
  __ttPageHistory = { state: () => get.call(history), replace: (state, url) => replaceState.call(history, state, '', url) };
};
// `jsdom.window` is an object of its own, as jsdom's window beside Node's global. Vitest's
// populateGlobal puts the names of the window on the global, and so does this, when somebody asks for the
// window first:
//   - what is assigned to such a name of the global goes to the window too, and what is assigned to
//     the window shows on the global, unless the global has a value of its own or it is a function;
//   - a name of the global that is defined anew, stubbed, spied on or deleted leaves the window as it was;
//   - names that are Node's stay apart.
const __ttNames = (text) => new Set(text.split(' '));
// The window only gives these: nothing can be assigned to them.
const __ttWindowFixed = __ttNames('document location history navigator customElements localStorage sessionStorage');
// What is assigned to these takes the place of the getter ([Replaceable]).
const __ttWindowReplaceable = __ttNames('innerWidth innerHeight outerWidth outerHeight devicePixelRatio scrollX scrollY pageXOffset pageYOffset screenX screenY screenLeft screenTop screen origin length event external locationbar menubar personalbar scrollbars statusbar toolbar');
const __ttWindowSelves = ['window', 'self', 'frames', 'parent', 'top', 'globalThis'];
// Vitest leaves these of the global to Node. (It takes the typed arrays from the window; there is one of each here.)
const __ttWindowApart = __ttNames('Object Function Array Number parseFloat parseInt Infinity NaN undefined Boolean String Symbol Date Promise RegExp Error AggregateError EvalError RangeError ReferenceError SyntaxError TypeError URIError JSON Math Intl Atomics ArrayBuffer Int8Array Uint8Array Uint8ClampedArray Int16Array Uint16Array Int32Array Uint32Array Float32Array Float64Array BigUint64Array BigInt64Array DataView Map BigInt Set Iterator WeakMap WeakSet Proxy Reflect FinalizationRegistry WeakRef decodeURI decodeURIComponent encodeURI encodeURIComponent escape unescape eval isFinite isNaN console SuppressedError DisposableStack AsyncDisposableStack Float16Array SharedArrayBuffer WebAssembly Temporal setTimeout clearTimeout setInterval clearInterval queueMicrotask atob btoa crypto performance URL URLSearchParams AbortController AbortSignal Headers TextEncoder TextDecoder');
// Node's and the runner's names, which the window does not have.
const __ttWindowLacks = __ttNames('constructor process global Buffer setImmediate clearImmediate structuredClone fetch Request Response ReadableStream ReadableStreamDefaultReader ReadableStreamBYOBReader ReadableStreamBYOBRequest ReadableByteStreamController ReadableStreamDefaultController WritableStream WritableStreamDefaultWriter WritableStreamDefaultController TransformStream TransformStreamDefaultController CountQueuingStrategy ByteLengthQueuingStrategy TextEncoderStream TextDecoderStream CompressionStream DecompressionStream MessageChannel MessagePort BroadcastChannel URLPattern CryptoKey SubtleCrypto PerformanceEntry PerformanceMark PerformanceMeasure PerformanceResourceTiming PerformanceObserver PerformanceObserverEntryList jsdom Url deepEqual makeExpect makeSpy runSuite babelHelpers log require module exports expect expectTypeOf assertType assert chai vi vitest jest suite describe it test bench beforeEach afterEach beforeAll afterAll aroundEach aroundAll onTestFinished onTestFailed');
// What tests replace: how the page had it is noted before the first code of the project runs.
const __ttWindowNoted = [...__ttWindowFixed, ...__ttWindowReplaceable, ...'name status addEventListener removeEventListener dispatchEvent getComputedStyle getSelection matchMedia requestAnimationFrame cancelAnimationFrame alert blur close confirm focus moveBy moveTo open postMessage print prompt resizeBy resizeTo scroll scrollBy scrollTo stop reportError onerror onunhandledrejection Image Audio Option XMLHttpRequest WebSocket FileReader File Blob FormData DOMParser MutationObserver Storage Event CustomEvent MessageEvent CSS'.split(' ')];
const __ttOwn = Object.getOwnPropertyDescriptor;
let __ttNoted, __ttNotedNames, __ttJsdomWindow;
globalThis.__ttNoteWindow = () => {
  if (__ttNoted || globalThis.jsdom !== __ttJsdom) return;
  __ttNoted = new Map(__ttWindowNoted.map((name) => [name, __ttOwn(globalThis, name)]));
  __ttNotedNames = Object.getOwnPropertyNames(globalThis);
};
// The names that few replace, as they are now, and what the global inherits.
function __ttNoteRest() {
  for (const name of __ttNotedNames) if (!__ttNoted.has(name)) __ttNoted.set(name, __ttOwn(globalThis, name));
  for (let object = Object.getPrototypeOf(globalThis); object && object !== Object.prototype; object = Object.getPrototypeOf(object)) {
    for (const name of Object.getOwnPropertyNames(object)) if (!__ttNoted.get(name)) __ttNoted.set(name, __ttOwn(object, name));
  }
}
const __ttIsMethod = (name, value) => typeof value === 'function' && name[0] !== name[0].toUpperCase();
const __ttDefineValue = (target, name, value) => Object.defineProperty(target, name, { value, writable: true, enumerable: true, configurable: true });
const __ttReadOf = (noted) => (noted.get ? () => noted.get.call(globalThis) : () => noted.value);
// The page knows one window, the global: methods and accessors work on that.
function __ttWindowMember(target, name, noted) {
  const common = { enumerable: noted.enumerable, configurable: true };
  if (__ttWindowFixed.has(name)) return { ...common, get: __ttReadOf(noted), set: name === 'location' ? (href) => { target.location.href = href; } : undefined };
  if (__ttWindowReplaceable.has(name)) return { ...common, get: __ttReadOf(noted), set: (value) => { __ttDefineValue(target, name, value); } };
  if (!('value' in noted)) return { ...common, get: __ttReadOf(noted), set: noted.set && ((value) => { noted.set.call(globalThis, value); }) };
  if (!__ttIsMethod(name, noted.value)) return { ...common, value: noted.value, writable: true };
  return { ...common, value: { [name](...args) { return Reflect.apply(noted.value, globalThis, args); } }[name], writable: true };
}
const __ttSameProperty = (one, other) => one?.get === other?.get && one?.value === other?.value && !one === !other;
// A plain assignment, and not a new definition, as far as the property tells.
const __ttIsAssigned = (now, noted) => Boolean(now?.writable && now.configurable) && now.enumerable === (noted && 'value' in noted ? noted.enumerable : true);
// The property of the global for a name of the window.
function __ttFollowing(target, name, noted, own) {
  const method = noted && __ttIsMethod(name, noted.value) ? noted.value : undefined;
  return {
    get: () => (own.length ? own[0] : method ?? target[name]),
    set: (value) => { own[0] = value; Reflect.set(target, name, value); },
    enumerable: Boolean(noted?.enumerable), configurable: true,
  };
}
const __ttIsShared = (name) => !__ttWindowApart.has(name) && !__ttWindowFixed.has(name);
const __ttCanFollow = (name, noted) => noted.configurable && ('value' in noted || __ttWindowReplaceable.has(name));
// (`matchMedia` has its name on the global, and jsdom has none)
const __ttFollows = (name, noted) => __ttIsShared(name) && (noted ? __ttCanFollow(name, noted) : name === 'matchMedia');
function __ttFollowWindow(target, name, noted) {
  const now = __ttOwn(globalThis, name), stubs = globalThis.__stubbedGlobals, own = [];
  const following = __ttFollowing(target, name, noted, own);
  if (stubs?.has(name)) {
    // (the stub goes later)
    if (__ttSameProperty(stubs.get(name), noted)) stubs.set(name, following);
    return;
  }
  if (!__ttSameProperty(now, noted)) {
    if (!__ttIsAssigned(now, noted)) return;
    following.set(now.value);
  }
  Object.defineProperty(globalThis, name, following);
}
const __ttIsOfWindow = (name) => !name.startsWith('__') && !__ttWindowLacks.has(name) && !__ttWindowSelves.includes(name);
// Timers of the window have numbers, and run on the clock that the global has.
function __ttWindowTimers(target) {
  for (const name of ['setTimeout', 'setInterval']) {
    __ttDefineValue(target, name, { [name](run, delay, ...args) { return Number(globalThis[name](() => Reflect.apply(run, target, args), delay)); } }[name]);
  }
  for (const name of ['clearTimeout', 'clearInterval']) __ttDefineValue(target, name, { [name](id) { globalThis[name](id); } }[name]);
}
function __ttMakeWindow() {
  __ttNoteRest();
  const target = Object.create(globalThis.Window?.prototype ?? Object.prototype);
  const names = [...__ttNoted].filter(([name]) => __ttIsOfWindow(name));
  for (const [name, noted] of names.filter(([, noted]) => noted)) Object.defineProperty(target, name, __ttWindowMember(target, name, noted));
  for (const name of __ttWindowSelves) Object.defineProperty(target, name, { get: () => target, enumerable: true, configurable: true });
  __ttWindowTimers(target);
  for (const [name, noted] of names.filter((entry) => __ttFollows(...entry))) __ttFollowWindow(target, name, noted);
  return target;
}
const __ttJsdomLacks = (member) => new Error(`turbo-test: jsdom.${member} is not supported`);
function __ttParseUrl(url) {
  const parsed = typeof url === 'string' ? __nodeURL.parse(url) : null;
  if (!parsed) throw new TypeError(`Could not parse "${url}" as a URL`);
  return parsed;
}
// As jsdom: only the address of the current entry of the history changes, and no event tells it. A move
// to another origin starts a new history here, with the state of the old one. `window.origin` stays.
let __ttFirstOrigin;
function __ttMovePage({ href, origin }) {
  const { state, replace } = __ttPageHistory, kept = state(), from = new __nodeURL(document.URL).origin;
  if (origin !== from) {
    if (!globalThis.__ttMoveDocument(href)) throw new Error(`turbo-test: jsdom.reconfigure supports only http and https URLs, not "${href}"`);
  }
  __ttFirstOrigin ??= from;
  replace(kept, href);
}
const __ttSerializeNode = (node) => (node.nodeType === 10 ? `<!DOCTYPE ${node.name}>` : node.nodeType === 8 ? `<!--${node.data}-->` : node.outerHTML);
class __ttJSDOM {
  get window() { return __ttJsdomWindow ??= __ttMakeWindow(); }
  get virtualConsole() { throw __ttJsdomLacks('virtualConsole'); }
  get cookieJar() { throw __ttJsdomLacks('cookieJar'); }
  serialize() { return Array.from(document.childNodes, __ttSerializeNode).join(''); }
  nodeLocation() { throw new Error('Location information was not saved for this jsdom. Use includeNodeLocations during creation.'); }
  getInternalVMContext() { throw __ttJsdomLacks('getInternalVMContext()'); }
  reconfigure(settings) {
    // (`windowTop` is for the `top` of jsdom's own window: that of the global stays the global in Vitest)
    if ('url' in settings) __ttMovePage(__ttParseUrl(settings.url));
  }
}
Object.defineProperty(__ttJSDOM, 'name', { value: 'JSDOM' });
const __ttJsdom = new __ttJSDOM();
// For each file: those of another environment do not have it.
globalThis.__ttGiveJsdom = (given) => {
  __ttFirstOrigin = undefined;
  if (given) globalThis.jsdom = __ttJsdom;
  else if (globalThis.jsdom === __ttJsdom) delete globalThis.jsdom;
};

// The runner moved the page to this file's address (src/page_url.rs). An object an earlier file put
// at `location` has to follow: the page's own `location` already did.
function __ttFollowPageUrl(g) {
  const loc = g.location;
  const href = g.document?.URL;
  if (!loc || !href || String(loc.href) === href) return;
  const url = new URL(href);
  for (const key of ['href', 'origin', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash']) {
    try { loc[key] = url[key]; } catch {}
  }
}

// CSSOM CSS.escape (https://drafts.csswg.org/cssom/#serialize-an-identifier).
function __ttInstallCssEscape(g) {
  if (g.CSS && typeof g.CSS.escape === 'function') return;
  const cssEscape = function escape(value) {
    if (arguments.length === 0) throw new TypeError("Failed to execute 'escape' on 'CSS': 1 argument required, but only 0 present.");
    const string = String(value);
    const length = string.length;
    let index = -1;
    let result = '';
    const firstCodeUnit = string.charCodeAt(0);
    if (length === 1 && firstCodeUnit === 0x002d) return '\\' + string;
    while (++index < length) {
      const codeUnit = string.charCodeAt(index);
      if (codeUnit === 0x0000) { result += '\uFFFD'; continue; }
      if (
        (codeUnit >= 0x0001 && codeUnit <= 0x001f) ||
        codeUnit === 0x007f ||
        (index === 0 && codeUnit >= 0x0030 && codeUnit <= 0x0039) ||
        (index === 1 && codeUnit >= 0x0030 && codeUnit <= 0x0039 && firstCodeUnit === 0x002d)
      ) {
        result += '\\' + codeUnit.toString(16) + ' ';
        continue;
      }
      if (
        codeUnit >= 0x0080 ||
        codeUnit === 0x002d ||
        codeUnit === 0x005f ||
        (codeUnit >= 0x0030 && codeUnit <= 0x0039) ||
        (codeUnit >= 0x0041 && codeUnit <= 0x005a) ||
        (codeUnit >= 0x0061 && codeUnit <= 0x007a)
      ) {
        result += string.charAt(index);
        continue;
      }
      result += '\\' + string.charAt(index);
    }
    return result;
  };
  if (!g.CSS || typeof g.CSS !== 'object') {
    Object.defineProperty(g, 'CSS', { value: { escape: cssEscape }, writable: true, configurable: true });
  } else {
    Object.defineProperty(g.CSS, 'escape', { value: cssEscape, writable: true, configurable: true });
  }
}

// WebIDL DOMRectReadOnly & DOMRect (turbo-dom-browser-env ships generic stub constructors).
function __ttInstallDOMRect(g) {
  if (g.DOMRect && g.DOMRect.__ttReal) return;
  class DOMRectReadOnly {
    constructor(x = 0, y = 0, width = 0, height = 0) {
      this._x = Number(x);
      this._y = Number(y);
      this._width = Number(width);
      this._height = Number(height);
    }
    get x() { return this._x; }
    get y() { return this._y; }
    get width() { return this._width; }
    get height() { return this._height; }
    get top() { return Math.min(this._y, this._y + this._height); }
    get right() { return Math.max(this._x, this._x + this._width); }
    get bottom() { return Math.max(this._y, this._y + this._height); }
    get left() { return Math.min(this._x, this._x + this._width); }
    toJSON() {
      return { x: this.x, y: this.y, width: this.width, height: this.height, top: this.top, right: this.right, bottom: this.bottom, left: this.left };
    }
    static fromRect(other) {
      const r = other || {};
      return new this(r.x ?? 0, r.y ?? 0, r.width ?? 0, r.height ?? 0);
    }
  }
  class DOMRect extends DOMRectReadOnly {
    get x() { return this._x; }
    set x(v) { this._x = Number(v); }
    get y() { return this._y; }
    set y(v) { this._y = Number(v); }
    get width() { return this._width; }
    set width(v) { this._width = Number(v); }
    get height() { return this._height; }
    set height(v) { this._height = Number(v); }
  }
  DOMRect.__ttReal = true;
  Object.defineProperty(g, 'DOMRectReadOnly', { value: DOMRectReadOnly, writable: true, configurable: true });
  Object.defineProperty(g, 'DOMRect', { value: DOMRect, writable: true, configurable: true });
}

// Vitest's jsdom/happy-dom windows expose configurable scrollX/scrollY/pageXOffset/pageYOffset
// getters (default 0) so tests can read `window.scrollY` and `vi.spyOn(window, 'scrollY', 'get')`.
function __ttWindowScrollProps(g) {
  let sx = 0, sy = 0;
  for (const [name, get] of [
    ['scrollX', () => sx],
    ['scrollY', () => sy],
    ['pageXOffset', () => sx],
    ['pageYOffset', () => sy],
  ]) {
    if (!Object.getOwnPropertyDescriptor(g, name)) {
      Object.defineProperty(g, name, { get, configurable: true, enumerable: true });
    }
  }
  const scrollTo = (xOrOpts, y) => {
    if (xOrOpts && typeof xOrOpts === 'object') {
      if (typeof xOrOpts.left === 'number') sx = xOrOpts.left;
      if (typeof xOrOpts.top === 'number') sy = xOrOpts.top;
    } else {
      if (typeof xOrOpts === 'number') sx = xOrOpts;
      if (typeof y === 'number') sy = y;
    }
  };
  if (typeof g.scrollTo !== 'function') g.scrollTo = scrollTo;
  if (typeof g.scroll !== 'function') g.scroll = scrollTo;
  if (typeof g.scrollBy !== 'function') {
    g.scrollBy = (xOrOpts, y) => {
      if (xOrOpts && typeof xOrOpts === 'object') {
        if (typeof xOrOpts.left === 'number') sx += xOrOpts.left;
        if (typeof xOrOpts.top === 'number') sy += xOrOpts.top;
      } else {
        if (typeof xOrOpts === 'number') sx += xOrOpts;
        if (typeof y === 'number') sy += y;
      }
    };
  }
}

// jsdom 29 stores `view-transition-name` verbatim on inline CSSStyleDeclaration without
// unescaping CSS identifier escapes (e.g. `CSS.escape("2026-0-12")` -> `\\32 026-0-12`).
function __ttPreserveRawViewTransitionName(g) {
  const proto = g.CSSStyleDeclaration?.prototype;
  if (!proto || proto.__ttRawVtn) return;
  Object.defineProperty(proto, '__ttRawVtn', { value: true });
  const rawNames = new WeakMap();
  const origSet = proto.setProperty;
  const origGet = proto.getPropertyValue;
  const origRemove = proto.removeProperty;
  if (typeof origSet !== 'function' || typeof origGet !== 'function') return;
  proto.setProperty = function setProperty(prop, value, priority) {
    const res = origSet.call(this, prop, value, priority);
    if (String(prop).toLowerCase() === 'view-transition-name') {
      const trimmed = value == null ? '' : String(value).trim();
      if (trimmed && origGet.call(this, prop)) rawNames.set(this, trimmed);
      else rawNames.delete(this);
    }
    return res;
  };
  proto.getPropertyValue = function getPropertyValue(prop) {
    const val = origGet.call(this, prop);
    if (String(prop).toLowerCase() === 'view-transition-name') {
      if (!val) { rawNames.delete(this); return val; }
      const raw = rawNames.get(this);
      if (raw !== undefined) return raw;
    }
    return val;
  };
  if (typeof origRemove === 'function') {
    proto.removeProperty = function removeProperty(prop) {
      const lower = String(prop).toLowerCase();
      const prev = lower === 'view-transition-name' ? rawNames.get(this) : undefined;
      const res = origRemove.call(this, prop);
      if (lower === 'view-transition-name') {
        rawNames.delete(this);
        if (prev !== undefined && res) return prev;
      }
      return res;
    };
  }
}

// happy-dom 21 has no UA `display: inline` rule for inline tags (<span>, <a>, etc.), so
// getComputedStyle(span).display returns '' unless explicitly set (affecting dom-accessibility-api
// accessible name spacing between adjacent spans).
function __ttHappyDomInlineDisplay(g) {
  const orig = g.getComputedStyle;
  if (typeof orig !== 'function' || orig.__ttHappyInline) return;
  const styleElements = new WeakMap();
  const inlineDisplayHandler = {
    get(target, prop) {
      if (prop === 'display') {
        const el = styleElements.get(target);
        const v = target.getPropertyValue('display');
        return v === 'inline' && !(el && el.style && el.style.display === 'inline') ? '' : v;
      }
      if (prop === 'getPropertyValue') {
        const el = styleElements.get(target);
        return (name) => {
          const v = target.getPropertyValue(name);
          if (String(name).toLowerCase() === 'display' && v === 'inline' && !(el && el.style && el.style.display === 'inline')) {
            return '';
          }
          return v;
        };
      }
      const v = Reflect.get(target, prop, target);
      return typeof v === 'function' ? v.bind(target) : v;
    },
  };
  const wrapped = function getComputedStyle(el, pseudo) {
    const cs = orig.call(this, el, pseudo);
    if (!cs || pseudo || !el || el.nodeType !== 1) return cs;
    styleElements.set(cs, el);
    return new Proxy(cs, inlineDisplayHandler);
  };
  wrapped.__ttHappyInline = true;
  Object.defineProperty(g, 'getComputedStyle', { value: wrapped, writable: true, configurable: true });
  if (g.window && g.window !== g) g.window.getComputedStyle = wrapped;
}

// happy-dom 21's Storage binds each Storage.prototype method to the instance the first time it is
// read (ClassMethodBinder): a later spy on Storage.prototype no longer reaches localStorage.
function __ttHappyDomStorageBinding(g) {
  const proto = g.Storage?.prototype;
  if (!proto) return;
  for (const name of ['localStorage', 'sessionStorage']) {
    let storage;
    try { storage = g[name]; } catch { continue; }
    if (!storage || storage.__ttBound) continue;
    const bound = new Map();
    const view = new Proxy(storage, {
      get(target, prop) {
        if (prop === '__ttBound') return true;
        if (bound.has(prop)) return bound.get(prop);
        if (typeof prop === 'string' && prop !== 'constructor') {
          const descriptor = Object.getOwnPropertyDescriptor(proto, prop);
          if (descriptor && typeof descriptor.value === 'function') {
            const fn = descriptor.value.bind(target);
            bound.set(prop, fn);
            return fn;
          }
        }
        const value = Reflect.get(target, prop, target);
        return typeof value === 'function' ? value.bind(target) : value;
      },
      set(target, prop, value) { return Reflect.set(target, prop, value, target); },
    });
    Object.defineProperty(g, name, { get() { return view; }, configurable: true, enumerable: true });
  }
}
