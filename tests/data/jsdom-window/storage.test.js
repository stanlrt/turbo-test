import { afterAll, expect, it, vi } from 'vitest';

it('the getters of the setup file lead to the storages of the page', () => {
  localStorage.setItem('key', 'value');
  expect([localStorage.getItem('key'), localStorage.length]).toEqual(['value', 1]);
  expect(localStorage).toBe(jsdom.window.localStorage);
  expect(sessionStorage).toBe(jsdom.window.sessionStorage);
  expect(sessionStorage.getItem('key')).toBe(null);
});

it('a storage that is stubbed, defined anew or deleted on the global stays on the window', () => {
  const { localStorage: own } = jsdom.window;
  vi.stubGlobal('localStorage', { getItem: () => 'stub' });
  expect([localStorage.getItem('key'), jsdom.window.localStorage === own]).toEqual(['stub', true]);
  vi.unstubAllGlobals();
  expect(localStorage).toBe(own);
  const setup = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
  Object.defineProperty(globalThis, 'localStorage', { value: 'other', configurable: true });
  expect([localStorage, jsdom.window.localStorage === own]).toEqual(['other', true]);
  delete globalThis.localStorage;
  expect([typeof globalThis.localStorage === typeof own && globalThis.localStorage === own, jsdom.window.localStorage === own]).toEqual([false, true]);
  Object.defineProperty(globalThis, 'localStorage', setup);
  const read = vi.spyOn(globalThis, 'localStorage', 'get').mockReturnValue('spied');
  expect([localStorage, jsdom.window.localStorage === own]).toEqual(['spied', true]);
  read.mockRestore();
  expect(localStorage.getItem('key')).toBe('value');
  expect(() => { jsdom.window.localStorage = {}; }).toThrow(TypeError);
});

afterAll(() => { localStorage.clear(); });
