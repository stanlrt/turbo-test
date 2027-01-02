// What happened to the global before the test first asks for the window.
import { expect, it, vi } from 'vitest';

const { localStorage: storage } = globalThis;
Object.defineProperty(globalThis, 'localStorage', { value: 'mine', configurable: true });
vi.stubGlobal('innerHeight', 5);
globalThis.innerWidth = 400;
globalThis.mine = 1;
window.matchMedia = () => 'matched';
delete globalThis.outerWidth;
const page = jsdom.window;

it('the window has what was assigned, and not what was defined anew, stubbed or deleted', () => {
  expect([localStorage, page.localStorage === storage]).toEqual(['mine', true]);
  expect([innerHeight, page.innerHeight, innerWidth, page.innerWidth]).toEqual([5, 768, 400, 400]);
  expect([typeof page.mine, page.matchMedia(), typeof globalThis.outerWidth, page.outerWidth]).toEqual(['undefined', 'matched', 'undefined', 1024]);
  vi.unstubAllGlobals();
  innerHeight = 6;
  expect(page.innerHeight).toBe(6);
});
