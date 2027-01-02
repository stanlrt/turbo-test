import { expect, it } from 'vitest';

it('the global of this file does not have the getters of another one', () => {
  expect([setups, earlier, Object.getOwnPropertyDescriptor(globalThis, 'localStorage').get.ofSetup]).toEqual([1, undefined, 1]);
});
