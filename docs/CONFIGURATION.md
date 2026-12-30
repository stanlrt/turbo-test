# Configuration and runtime switches

[Back to README](../README.md). Scope: the registry-only 0.8.10 release. See the
[changelog](../CHANGELOG.md#0810--2026-12-10) and
[Jest/Node audit receipt](evidence/jest-node-parity-v0.8.10.json) for changes and validation scope.

## v0.8.11 candidate work

The local release branch adds explicit compatibility modes. Defaults remain as
before. See the [complete flag and limit table](RELEASE-NOTES-v0.8.11.md) before
enabling one. This branch is not a published 0.8.11 package; final source, coverage
and release gates remain pending.

Plugin discovery does not activate a mode. Missing-package mock adapters preserve
installed-package resolution. Selected Jest config evaluation requires
`TURBO_TS_JEST_COMPAT=1`; normal discovery stays static. See
[transform compatibility](compat/TRANSFORM-PLUGINS.md) before running project
config code in the host Node process.

## Runtime switches

Behavior switches are environment variables. Raster support is compiled into standard
builds but stays inactive without explicit runtime opt-in. Custom minimal builds can omit
it with Cargo `--no-default-features`:

| variable | effect |
|---|---|
| `TURBO_REUSE_ISOLATE=1` / `TURBO_NO_REUSE=1` | force isolate reuse on / off (see below) |
| `TURBO_LEGACY_REPORTER=1` | compact `PASS` / `FAIL` reporter instead of vitest's |
| `TURBO_ZERO_DELAY_TIMERS=1` / `=0` | zero-delay timers on (default) / off (see below) |
| `TURBO_CHROME_MEDIA=1` / `=0` | Chrome's media / jsdom's (default) (see below) |
| `TURBO_CSS_TRANSITIONS=1` / `=0` | Chrome's CSS transitions and animations / jsdom's none (default) (see below) |
| `TURBO_DOM_RASTER=1` | enable capture callbacks (included in standard builds; off by default at runtime) |
| `TURBO_LEGACY_ADDON_BRIDGE=1` | enable the experimental Node-process bridge for `TURBO_LEGACY_ADDON_PACKAGES` |
| `TURBO_BACKGROUND_JIT=1` / `=0` | force background JIT compilation on / off (automatic with spare cores; see below) |
| `TURBO_SNAPSHOT=0` | each DOM file runs turbo-dom's engine install instead of opening the window snapshot (see below) |

**Window snapshot** (on by default for runs with at least 8 DOM-environment files). The worker
isolates' startup blob holds the framework layer twice: alone, for `node`-environment files, and
with turbo-dom's window bootstrapped over it (turbo-dom#249). A DOM file opens the second context,
so its install rehydrates the window instead of running the engine scripts (about 20-30 ms per
file). Building the blob costs about 170 ms once per process, so smaller runs skip it.
`TURBO_SNAPSHOT=0` turns it off, and so does any `TURBO_V8_FLAGS` (code deserialized from the blob
can conflict with custom V8 flags).

**V8 compilation, GC and a larger young generation**. V8 may collect garbage on its helper threads. On
the worker's thread alone, the collections of a test file with much live data held its event loop for
40 to over 100 ms at a time.
On hosts exposing at least 8 logical CPUs, runs using at most half that many test workers
allow background JIT compilation. Other runs compile on the worker's thread
(`--no-concurrent-recompilation`), avoiding competition with full-core worker pools.
Background runs also cap the regular cumulative TurboFan inline budget at 460 bytecodes;
small-function inlining keeps its V8 default. See the [qualified follow-up measurements](evidence/jit-followups/README.md).
A four-worker full UI comparison measured about 12% less elapsed time with background JIT,
using about 16% more CPU time; this is a spare-core tradeoff, not a reduction in CPU work.
Background compiler concurrency and pending work are bounded: a second UI comparison used
about 3.6% less CPU time while preserving the speed gain; payroll was effectively flat.
`TURBO_BACKGROUND_JIT=0` disables it, useful on shared hosts; `=1` forces it on.

Young-generation semispace limits remain 32–128 MB (`--min-semi-space-size=32`,
`--max-semi-space-size=128`), reducing collection of short-lived test objects. Explicit heap
limits retain V8's own young-generation sizing. `TURBO_V8_FLAGS` replaces all these defaults
(set it empty to run V8 with none). The background-JIT switch preserves the window snapshot;
the effective flags remain part of its cache key.

The startup blob (window or framework-only) is saved in the build's cache directory and reused by
later runs: a rebuilt blob is not byte-identical, and V8 rejects module bytecode caches made
against another blob, so without it every run recompiled its modules.

**Package bundles.** The files of a package are loaded as one bundle, which is cached. The bundle
records its files and the paths that were tried to find them, and is made again when one of them
changes, so a package edited in place runs as edited. A package that was only installed again
keeps its bundle. An edit that keeps a file's size and its modification time is seen on Linux and
macOS, which also record when a file changed; Windows does not, so there clear the cache folder
(`TURBO_CACHE_DIR`) after such an edit.

**Zero-delay timers** (on by default). A real `setTimeout(fn, 0)` (or any delay below 1 ms) takes
0 ms of the clock, as in turbo-test 0.4.2, which is faster for timer-heavy suites. It keeps the
order of Node's 1 ms timer (#237): a setImmediate or MessageChannel message queued alongside it
runs first, as on vitest, so a React render posted through the scheduler is committed when RTL's
`setTimeout(0)` drain resumes the test. Off, the delay is clamped to 1 ms as on Node and vitest
(#212), so `Date.now()` and `performance.now()` also move 1 ms per such timer. Promise jobs run
first in both modes, and fake timers are not affected.

Prefer the flag or the env var. `test.zeroDelayTimers` is not in vitest's `InlineConfig` type, so a
typed config needs `// @ts-expect-error` above it.

| source | on | off |
|---|---|---|
| CLI flag (wins) | `--zero-delay-timers` | `--no-zero-delay-timers` |
| env var | `TURBO_ZERO_DELAY_TIMERS=1` | `TURBO_ZERO_DELAY_TIMERS=0` |
| vitest config | `test: { zeroDelayTimers: true }` | `test: { zeroDelayTimers: false }` |

**Media: jsdom's by default, Chrome's on opt-in.** By default the DOM's media behaviour is
jsdom's, as on vitest with `environment: 'jsdom'`: `window.matchMedia`, `MediaQueryList` and
`MediaQueryListEvent` are undefined, and `getComputedStyle` applies an `@media` rule only when one
of its media list items is exactly `screen` (an `@import` also with no media list). So
breakpoint rules such as MUI's `sx={{ display: { xs: 'flex', md: 'none' } }}` never apply and
both a mobile and a desktop layout stay in the accessibility tree, which is what tests written
against vitest expect. Tests that need `matchMedia` mock it, as on jsdom.

Chrome's media (turbo-dom's `MediaMode::Chrome`, the behaviour turbo-dom 0.8.0 has for every
other embedder): `matchMedia` returns a live `MediaQueryList`, and `@media` / `@import` media
lists are evaluated against the 1024x768 viewport, using browser-style media evaluation. MUI's `md` rules apply at
that width, so mobile-only elements are `display: none`. In both modes a test's replacement
`window.matchMedia` changes what `useMediaQuery` sees, never which CSS rules apply.

| source | Chrome | jsdom (default) |
|---|---|---|
| CLI flag (wins) | `--chrome-media` | `--no-chrome-media` |
| env var | `TURBO_CHROME_MEDIA=1` | `TURBO_CHROME_MEDIA=0` |
| vitest config | `test: { chromeMedia: true }` | `test: { chromeMedia: false }` |

`test.chromeMedia` is not in vitest's `InlineConfig` type either (`// @ts-expect-error`).

**CSS transitions: none by default (jsdom's), Chrome's on opt-in.** jsdom runs no CSS
transitions or `@keyframes` animations, so by default turbo-test runs none either: after a class
or style change `getComputedStyle` reports the end value at once, and no `transitionrun` /
`transitionstart` / `transitionend` or `animation*` event fires. jsdom has no Web Animations, so
`element.animate`, `getAnimations()`, `document.timeline`, `Animation`, `CSSTransition`,
`CSSAnimation` and `AnimationEvent` are undefined too (`TransitionEvent` exists, as in jsdom).
Libraries that feature-detect `animate` take their jsdom path, and suites skip the per-element
transition work. On, turbo-dom runs them with browser-style timing (a transition starts at its start
value and `getAnimations()` lists the CSSTransition / CSSAnimation objects). This switch and the
media switch are independent: either can be on without the other.

| source | Chrome | jsdom (default) |
|---|---|---|
| CLI flag (wins) | `--css-transitions` | `--no-css-transitions` |
| env var | `TURBO_CSS_TRANSITIONS=1` | `TURBO_CSS_TRANSITIONS=0` |
| vitest config | `test: { cssTransitions: true }` | `test: { cssTransitions: false }` |

`test.cssTransitions` is not in vitest's `InlineConfig` type either (`// @ts-expect-error`).

**Touch events and computed `text-decoration`: as jsdom / happy-dom report them.** Under
`environment: 'jsdom'` or `'happy-dom'` (and with no environment set, turbo-test's DOM default), a
`TouchEvent`'s `touches` / `targetTouches` / `changedTouches` keep plain objects, so
`fireEvent.touchStart(el, { touches: [{ clientX: 10, clientY: 20 }] })` works (jsdom has no `Touch`
class), and `getComputedStyle(el).textDecoration` is the declared shorthand (`line-through`, not
Chrome's `line-through rgb(0, 0, 0)`), which is what jest-dom's `toHaveStyle` compares against
under vitest. A file declaring `// @vitest-environment turbo-dom` gets Chrome's behaviour instead
(`Touch` objects only, Chrome's serialization). Both are set per file, also on a reused isolate.

## Isolate-reuse (extra speed, zero config)

By default turbo-test isolates every file (like vitest's `isolate: true`). If your vitest config
sets `test.isolate: false`, turbo-test honors it and **reuses one V8 isolate per worker** — node_modules
barrels evaluate once instead of per file. (An `isolate` inside `test.poolOptions` is ignored, as
vitest 4 removed `poolOptions`.) As in vitest, files share the worker's state, each file's own
top-level hooks run only for that file, and each file runs once: an assertion failure is reported as it happened. A file whose run may be an
artifact of the reused isolate (a test throwing something other than an assertion error, a load
error, a crash, running out of heap) is re-run once on a clean isolate, whose result is reported. How much it buys
depends on how barrel-heavy your imports are and how loaded the machine is — on a quiet box it can
beat fresh isolation handily; under heavy contention it converges with it.

Force it on/off regardless of config:

```bash
TURBO_REUSE_ISOLATE=1 npx turbo-test   # force reuse on
TURBO_NO_REUSE=1       npx turbo-test   # force fresh isolation
```

Set `TURBO_MAX_HEAP_MB` for a per-isolate V8 heap limit. When a limit is set,
V8 sizes the young generation within that limit. Otherwise the default maximum
semi-space size is 128 MiB.

## Config

turbo-test uses your project's `vitest.config.ts` or `vite.config.ts`. No separate config is needed.

A config whose `test` is a literal is parsed, not run, which takes almost no time. Literal means: strings, numbers,
booleans, regular expressions, lists and objects of them, a `const` with such a value that the file uses only once,
`defineConfig` around the object, the spreads `...configDefaults.include` and `...configDefaults.exclude`, and
`resolve(__dirname, 'folder')` or `join(__dirname, 'folder')`. `module.exports =` counts like `export default`.

For every other config (a function, a condition, `mergeConfig`, a call, another module, `projects`, `root`, a plugin with
a hook for the config in the file, a `vitest.workspace` file beside it) turbo-test
asks the project's own Vitest once at the start, which costs about a quarter of a second. The run then has the files and the
options that Vitest resolved, `process.env` as the config left it, and each of `test.projects` has its own options.
The modules are still loaded by turbo-test. A setting that a flag replaces needs no answer.

When Vitest cannot be asked (it is not installed, there is no Node, or the config throws), the run stops if the setting that is
no literal could hide tests or failures: `include`, `exclude`, `includeSource`, `dir`, `root`, `projects`, `allowOnly`,
`testNamePattern`, `tags`, `tagsFilter`, `strictTags`, the coverage thresholds, or a `test` that is unknown as a whole. The
message has the error of Vitest and the flag that replaces the setting, where there is one. For another setting the
tests run without it, and the run names it at its end.

A file that several of `test.projects` select runs once in each, with the options, aliases and setup files of that
project. The `globalSetup` of the config runs once, and so does that of a project, if a file of it runs. The reports for people name
the project. `--project` is refused, and the packages of `server.deps.inline` are one list for all projects.

In a project with a Jest config, a `vite.config.ts` without `test` changes nothing. Vitest is asked about one that has the
word `test`, and its answer counts only when the config has options of `test`. Such a config wins over
the one of Jest. A literal one selects the files, and the settings of Jest (setup files, environment) still hold; when Vitest was
asked, all settings come from its answer and none from Jest.

What a plugin of another module changes in `test` with its hooks is not seen in a literal config. Set `TURBO_VITE_HOST=1`, and Vitest
is always asked, or `TURBO_VITE_MODULES=1`, and Vite also loads the modules.

`include` and `exclude` take the patterns of Vitest: `*`, `**`, `?`, `{a,b}`, `[a-c]`, `(a|b)`, `?(a)`, `*(a)`,
`+(a)`, `@(a|b)` and `!(a)`; a pattern `!a` in `include` excludes `a`. In a literal config, a pattern that is not
supported (`!(a/b)`, `{1..10}`, `[[:alpha:]]`, or an `include` that leads out of the folder of the config) stops the run.

`test.tags` (an array of objects with a `name` and Vitest's test options: `timeout`, `retry`,
`repeats`, `concurrent`, `skip`, `only`, `todo`, `fails`, `meta`, `description`, `priority`),
`test.tagsFilter` (an array of strings, as in Vitest) and `test.strictTags: false` are read from the
config too; see [test tags](CLI.md#test-tags). The options of a tag apply to the tests that carry it,
below the test's own options; the lowest `priority` number wins when tags disagree.

Tag settings hold for the whole run, not for one of `test.projects` as in Vitest. The projects share their
tags; a test with a tag that they define differently is an error, and so is a `tagsFilter` or `strictTags` of
one project.

These options of `test` decide which tests run and how. Where a flag has the same name, the command line wins:
`--allowOnly`, `--testNamePattern`, `--retry`, `--globals`, `--dir`, `--coverage` with its options and
`--sequence.concurrent`. There is no flag for the others: `--repeats`, `--sequence.seed`, `--sequence.shuffle`,
`--sequence.hooks`, `--sequence.setupFiles` and `--typecheck` are refused.

A `testNamePattern` that is not a regular expression stops the run, in the config and on the command line.

A run with `sequence.shuffle` prints its seed. The seed also holds for a `describe` with `shuffle` of its own. The order of the tests is that of Vitest for the same seed. The
order of the files is not changed (`shuffle: { files: true }`): they run on several threads.

`typecheck.enabled` checks nothing here. The files that Vitest would check are not run as tests, and the run names
them at its end; `vitest run --typecheck.only` checks them.

`coverage.enabled: true` turns on the [coverage of this runner](CLI.md#coverage), with the thresholds, `include`,
`exclude`, reporters and folder of the config; `--no-coverage` turns it off. `--coverage` turns it on for a
config that does not, with the thresholds, `include` and `exclude` of the config. With `include`, files that no test
loads count too, as in Vitest. A threshold that the runner cannot check (for a file pattern, a negative number, or
an object as `perFile`) stops the run, and so does `provider: 'custom'`. The run says at its end which reporters it
does not write. With `TURBO_VITE_MODULES=1` the built-in coverage reporter is unavailable. Thresholds stop the run,
also with `--coverage`, and without them the run says so at its end. A `coverage` block without `enabled: true`
turns nothing on.

Independently, `TURBO_JOS_RUN=<directory>` writes [per-file coverage for J-OS](JOS-COVERAGE.md).
The consumer checks the run unit and generates its own reports.

This runner has no `delay` and no `condition` of a `retry`, so they stop the run. Only a `delay` that Vitest was asked for is
left out, and the run says so at its end.

An explicit `--config path` selects the supported static settings from that Jest/Vitest
config for the entire run, including environments, setup files, aliases, runtime flags
and dependency export conditions. Jest global setup/teardown paths have their own tested
contracts. This is not a claim that every Vitest config field works. The selector
overrides nearest-config discovery; it does not execute arbitrary config expressions. Jest discovery reads literal `testRegex`
(string or array), `testMatch`, `rootDir`, `roots` and `testPathIgnorePatterns` from
that selected config. Regexes match full paths; roots default to `rootDir`, which
is relative to the config file. Escaped JS strings are decoded before matching.
Invalid patterns and nonliteral pattern values fail before setup. `testRegex` and
nonempty `testMatch` cannot be combined. Without an explicit Jest config, a discovered
Vitest config keeps priority. See [Jest/Node scope](JEST-AND-NODE.md).

Vitest setup/provide and Jest hooks have separate contracts and tests. See the
[current Vitest guide](../vitest.compat.md) and [Jest/Node guide](JEST-AND-NODE.md)
for supported lifecycle behavior. Static parsing does not imply arbitrary config
execution; the explicit transform modes have their own bounded scope.

## Plugins & aliases

turbo-test is a native runner — it does not use arbitrary Vite plugins to execute tests. For affected-test selection,
the optional Vite graph helper does execute plugin hooks to collect watch files. During
test execution it
implements the selected transforms below natively. This does not execute those plugins
or establish compatibility with their full option surfaces:

| Plugin | Status | Notes |
| --- | --- | --- |
| **`vite-tsconfig-paths`** | ✅ built in | `tsconfig.json` `compilerOptions.paths` aliases (e.g. `@/*` → `src/*`) resolve natively from the nearest tsconfig. No plugin needed. |
| **`@vitejs/plugin-react` / `-react-swc`** | ✅ built in | JSX/TSX (automatic runtime), TS, and modern JS are transformed natively (oxc). |
| **`vite-plugin-svgr`** | ✅ built in | `import Icon from './x.svg?react'` resolves to a render-safe `<svg>` React component (default **and** legacy `ReactComponent` export). Plain `import url from './x.svg'` still yields the file contents. |
| **`@vitest/coverage-v8`** | ✅ built in | V8 coverage with lcov / json-summary / text / html reporters and gateable thresholds — see [Coverage](CLI.md#coverage). |
| **`@testing-library/jest-dom`** | ✅ built in | jest-dom matchers (`toBeInTheDocument`, …) are available on the vitest `expect` surface. |
| **`vitest-canvas-mock`** | ✅ built in | `<canvas>.getContext('2d')` returns a no-op 2D context stub. |

**`resolve.alias` / `test.alias`** — user-defined aliases from your `vitest.config.ts` are honored
natively, in both the object form and the array (`find`/`replacement`) form:

```ts
export default defineConfig({
  resolve: { alias: { '@': path.resolve(__dirname, './src') } },
  test:    { alias: [{ find: '@math', replacement: path.resolve(__dirname, './lib/math.ts') }] },
});
```

`@/foo` resolves to `src/foo` (and never captures `@scope/pkg` node_modules imports). A regex-literal
`find` is skipped; a quoted `find` is a prefix match whatever its first character (`'/@z'` included).
The alias target is derived from the value's string literals, which covers
`path.resolve(__dirname, '…')` / `path.join(…)` (all segments joined), `fileURLToPath(new URL('…',
import.meta.url))`, string concatenation (`__dirname + '/z'`, `path.resolve(__dirname, 'src') +
'/sub'`) and bare literals.
