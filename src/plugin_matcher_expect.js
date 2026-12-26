function __ttMatcherExpect() {
  // (an explicit `globals: false` hides the global one)
  const expect = globalThis.expect || globalThis.__ttExpect?.();
  if (expect) return expect;
  return globalThis.__TT_MATCHER_PLUGIN_CAPTURES ? globalThis.__ttPluginExpect : undefined;
}
