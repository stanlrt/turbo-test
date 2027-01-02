import { expect, it, vi } from 'vitest';

it('the window of `jsdom` is not the global', () => {
  const { window: page } = jsdom;
  expect(jsdom.window).toBe(page);
  expect(page === globalThis || page === window).toBe(false);
  expect([page.window, page.self, page.top, page.parent, page.frames].every((other) => other === page)).toBe(true);
  expect([window, self, top, parent].every((other) => other === globalThis)).toBe(true);
  expect(Object.prototype.toString.call(page)).toBe('[object Window]');
  expect(page.constructor.name).toBe('Window');
});

it('both have one page', () => {
  const { window: page } = jsdom;
  for (const name of ['document', 'location', 'history', 'navigator', 'customElements', 'localStorage', 'sessionStorage']) expect(page[name]).toBe(globalThis[name]);
  for (const name of ['Element', 'HTMLElement', 'Event', 'MouseEvent', 'Node', 'Storage', 'DOMParser']) expect(page[name]).toBe(globalThis[name]);
  expect(document.createElement('a')).toBeInstanceOf(page.HTMLAnchorElement);
  document.body.innerHTML = '<p style="color: red">text</p>';
  expect(page.getComputedStyle(document.querySelector('p')).color).toBe(getComputedStyle(document.querySelector('p')).color);
  document.body.innerHTML = '';
  const { origin: first } = window;
  const url = 'https://moved.example/there?now';
  jsdom.reconfigure({ url });
  expect([location.href, page.location.href, page.document.URL, location.origin]).toEqual([url, url, url, 'https://moved.example']);
  // (jsdom keeps the one that the window had at first)
  expect([origin, page.origin]).toEqual([first, first]);
});

it('the window does not have what is Node\'s or the test framework\'s', () => {
  for (const name of ['process', 'Buffer', 'global', 'setImmediate', 'fetch', 'structuredClone', 'BroadcastChannel', 'expect', 'vi', 'jsdom']) expect([name, typeof jsdom.window[name]]).toEqual([name, 'undefined']);
  globalThis.mine = 1;
  jsdom.window.its = 2;
  expect([typeof jsdom.window.mine, typeof globalThis.its]).toEqual(['undefined', 'undefined']);
  delete globalThis.mine;
  delete jsdom.window.its;
});

it('the listeners of both hear the events of both', () => {
  const { window: page } = jsdom;
  const heard = [];
  const [one, two] = ['page', 'global'].map((name) => (event) => heard.push([name, event.type]));
  page.addEventListener('x', one);
  window.addEventListener('x', two);
  window.dispatchEvent(new Event('x'));
  page.dispatchEvent(new page.Event('x'));
  page.removeEventListener('x', one);
  window.removeEventListener('x', two);
  page.dispatchEvent(new Event('x'));
  expect(heard).toEqual([['page', 'x'], ['global', 'x'], ['page', 'x'], ['global', 'x']]);
});

it('what is assigned to a name of the global goes to the window', () => {
  const { window: page } = jsdom;
  globalThis.innerWidth = 500;
  window.name = 'named';
  class Other {}
  const { FileReader: was } = globalThis;
  globalThis.FileReader = Other;
  expect([innerWidth, page.innerWidth, name, page.name, page.FileReader]).toEqual([500, 500, 'named', 'named', Other]);
  globalThis.FileReader = was;
  expect(page.FileReader).toBe(was);
  const scroll = vi.fn();
  window.scrollTo = scroll;
  expect([window.scrollTo, page.scrollTo]).toEqual([scroll, scroll]);
});

it('what is assigned to the window shows on the global, unless that has its own or a function', () => {
  const { window: page } = jsdom;
  page.innerHeight = 300;
  page.screenX = 7;
  expect([page.innerHeight, innerHeight, page.screenX, screenX]).toEqual([300, 300, 7, 7]);
  const style = () => 'mine';
  page.getComputedStyle = style;
  expect([page.getComputedStyle, getComputedStyle === style]).toEqual([style, false]);
  globalThis.outerWidth = 1;
  page.outerWidth = 2;
  expect([outerWidth, page.outerWidth]).toEqual([1, 2]);
});

it('a stub and a spy of the global are not the window\'s, nor the other way round', () => {
  const { window: page } = jsdom;
  const { outerHeight: before, alert: pageAlert } = page;
  vi.stubGlobal('outerHeight', 12);
  expect([outerHeight, page.outerHeight]).toEqual([12, before]);
  vi.unstubAllGlobals();
  expect(outerHeight).toBe(before);
  outerHeight = 13;
  expect(page.outerHeight).toBe(13);
  const spy = vi.spyOn(window, 'alert').mockImplementation(() => {});
  window.alert('a');
  expect([spy.mock.calls, page.alert === pageAlert]).toEqual([[['a']], true]);
  spy.mockRestore();
  const other = vi.spyOn(page, 'confirm').mockReturnValue('page');
  expect([page.confirm(), window.confirm === other]).toEqual(['page', false]);
  other.mockRestore();
});

it('the timers of the window have numbers', async () => {
  const { window: page } = jsdom;
  const ran = [];
  const handle = page.setTimeout(() => ran.push('cleared'), 1);
  expect(typeof handle).toBe('number');
  page.clearTimeout(handle);
  await new Promise((resolve) => page.setTimeout((value) => { ran.push(value); resolve(); }, 5, 'ran'));
  expect(ran).toEqual(['ran']);
});
