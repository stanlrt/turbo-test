import { expect, it, vi } from 'vitest';

it('`jsdom` is the page that the environment made', () => {
  expect(typeof jsdom).toBe('object');
  expect(jsdom.constructor.name).toBe('JSDOM');
  expect(jsdom.window.document).toBe(document);
  document.body.innerHTML = '<p id="a">text</p>';
  expect(jsdom.serialize()).toBe(`<!DOCTYPE html>${document.documentElement.outerHTML}`);
  document.body.innerHTML = '';
  expect(() => jsdom.nodeLocation(document.body)).toThrow('Location information was not saved for this jsdom.');
});

it('reconfigure moves the page to any address, without an event or a new document', () => {
  const told = vi.fn();
  for (const type of ['popstate', 'hashchange', 'beforeunload', 'pagehide']) window.addEventListener(type, told);
  const { body } = document;
  const link = document.createElement('a');
  link.setAttribute('href', 'next?x');
  for (const url of ['https://other.example:8443/dir/page?q=1#part', 'http://localhost:3000/back', 'http://localhost:3000/same/origin#hash']) {
    const page = new URL(url);
    expect(jsdom.reconfigure({ url })).toBeUndefined();
    for (const key of ['href', 'origin', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash']) expect(location[key]).toBe(page[key]);
    expect([document.URL, document.documentURI, document.baseURI]).toEqual([url, url, url]);
    expect(window.location.href).toBe(url);
    expect(jsdom.window.location.href).toBe(url);
    expect(document.location.href).toBe(url);
    expect(link.href).toBe(new URL('next?x', url).href);
  }
  expect(document.body).toBe(body);
  expect(told).not.toHaveBeenCalled();
});

it('reconfigure normalizes the address, and keeps the state and the entries of the history', () => {
  jsdom.reconfigure({ url: 'https://one.example' });
  expect(location.href).toBe('https://one.example/');
  history.pushState({ step: 1 }, '', '/first');
  const { length } = history;
  const replaceState = vi.spyOn(history, 'replaceState');
  jsdom.reconfigure({ url: 'https://one.example/moved' });
  expect([location.pathname, history.state, history.length]).toEqual(['/moved', { step: 1 }, length]);
  jsdom.reconfigure({ url: 'https://two.example/moved' });
  expect([location.origin, history.state]).toEqual(['https://two.example', { step: 1 }]);
  expect(replaceState).not.toHaveBeenCalled();
  replaceState.mockRestore();
  history.pushState(null, '', '/on');
  expect(location.href).toBe('https://two.example/on');
});

it('an address that is none is refused, and nothing changes', () => {
  const { href } = location;
  for (const url of ['not a url', '/path', '']) {
    expect(() => jsdom.reconfigure({ url })).toThrow(new TypeError(`Could not parse "${url}" as a URL`));
  }
  jsdom.reconfigure({});
  expect(location.href).toBe(href);
});

it('the callbacks that wait share one animation frame', async () => {
  const times = [];
  const first = new Promise((resolve) => requestAnimationFrame((time) => { times.push(time); resolve(); }));
  // (later, but before the frame can come)
  for (const until = performance.now() + 8; performance.now() < until;);
  requestAnimationFrame((time) => times.push(time));
  requestAnimationFrame((time) => { requestAnimationFrame((next) => times.push(next)); times.push(time); });
  await first;
  expect(times).toEqual([times[0], times[0], times[0]]);
  await vi.waitFor(() => expect(times).toHaveLength(4));
  expect(times[3]).toBeGreaterThan(times[0]);
});

it('a callback that throws or is cancelled does not hold up the others of its frame', async () => {
  const errors = [];
  const listen = (event) => { event.preventDefault(); errors.push(event.error.message); };
  window.addEventListener('error', listen);
  const ran = [];
  requestAnimationFrame(() => { ran.push('throws'); cancelAnimationFrame(dropped); throw new Error('in a frame'); });
  const dropped = requestAnimationFrame(() => ran.push('dropped'));
  cancelAnimationFrame(requestAnimationFrame(() => ran.push('cancelled')));
  await new Promise((resolve) => requestAnimationFrame(() => { ran.push('last'); resolve(); }));
  window.removeEventListener('error', listen);
  expect(ran).toEqual(['throws', 'last']);
  expect(errors).toEqual(['in a frame']);
});
