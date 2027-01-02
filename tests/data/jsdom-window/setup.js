// A setup file that gives the global storages of its own getters, and one that it keeps for later.
const { window: page } = globalThis.jsdom;
globalThis.setups = (globalThis.setups ?? 0) + 1;
globalThis.earlier = Object.getOwnPropertyDescriptor(globalThis, 'sessionStorage')?.get?.ofSetup;
for (const name of ['localStorage', 'sessionStorage']) {
  const get = () => page[name];
  get.ofSetup = globalThis.setups;
  Object.defineProperty(globalThis, name, { get, configurable: true });
}
