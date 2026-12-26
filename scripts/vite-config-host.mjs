// Resolve a Vitest project's executable configuration through the project's own Vite/Vitest
// host and print it as JSON for the native runner. Nothing here runs tests: it loads the
// config file (plugins' config hooks included), resolves every project, globs its test files
// and serialises the fields the runner executes. Unknown inputs fail; nothing is guessed.
//
// Usage: node vite-config-host.mjs <folder> [--root <folder>] [--config <file>] [--mode <name>] [vitest CLI filters...]
import { createRequire } from "node:module";
import { createReadStream, readFileSync, writeSync } from "node:fs";
import { Socket } from "node:net";
import { pathToFileURL } from "node:url";
import { dirname, resolve } from "node:path";
import { cacheKeyListener, clearModuleCache, hasOwnPlugins } from "./vite-module-cache.mjs";
import { endGlobalSetup, globalHandlers, hasGlobalSetup, isTakenByConfig, provided, watchErrors } from "./vite-global-setup.mjs";
import { missingApi, moduleFetcher, transformMap, withoutStub } from "./vite-module-fetch.mjs";

const [folder, ...rest] = process.argv.slice(2);
if (!folder) throw new Error("vite-config-host: missing <folder>");
const cwd = resolve(folder);
const require = createRequire(resolve(cwd, "package.json"));
const serve = rest.includes("--serve");
const workerOnly = rest.includes("--worker");
// Resolve the configuration, then stay until the requests end: Vitest's own process loads the config and
// lives as long as the run, so what a config undoes in process.on('exit') is still there for tests.
const hold = rest.includes("--hold");
// Every line for the runner carries this prefix. The requests and the replies have pipes of their own
// where the runner made them (`--pipes`): what the config, a setup or a process of theirs reads or
// prints has nothing to do with them.
const PROTOCOL = "\u0001jos ";
const argvAt = rest.indexOf("--argv");
const runArgs = (argvAt < 0 ? null : JSON.parse(rest.splice(argvAt, 2)[1])) ?? [];
const pipesAt = rest.indexOf("--pipes");
const [requestPipe, replyPipe] = pipesAt < 0 ? [] : rest.splice(pipesAt, 2)[1].split(",").map(Number);
// (Bun stands in for Node under `bunx --bun`, and a Socket of its own never reads from a given descriptor)
const openRequests = (fd) => (process.versions.bun ? createReadStream(null, { fd }) : new Socket({ fd, readable: true, writable: false }));
const requests = requestPipe === undefined ? process.stdin : openRequests(requestPipe);
function tell(reply) {
  const line = Buffer.from(PROTOCOL + JSON.stringify(reply) + "\n");
  if (replyPipe === undefined) return process.stdout.write(line);
  try {
    for (let at = 0; at < line.length;) at += writeSync(replyPipe, line, at);
  } catch (error) {
    if (error.code !== "EPIPE") throw error; // (the runner is gone, and the requests end)
  }
}
// The runner decides what a failure means, and shows it.
const tellsFailure = rest.includes("--tell-failure");
const fail = (error) => {
  if (tellsFailure) tell({ failed: String(error?.message ?? error) });
  else console.error(error);
  process.exit(1);
};
const tellFailure = (error) => {
  if (!isTakenByConfig()) fail(error);
};
if (tellsFailure) process.on("uncaughtException", tellFailure);
// The runner can be killed while the config does not come to an end. Afterwards the requests end, and one
// that does not end then has the time of a teardown.
let isResolved = false;
const runner = process.ppid;
let withoutRunner = 0;
const guard = setInterval(() => {
  if (process.ppid !== runner && (!isResolved || ++withoutRunner > 12)) process.exit(1);
}, 1000);
guard.unref?.();
const rootAt = rest.indexOf("--root");
// (the `--root` of a run may have a Vitest that the folder of the run has not)
const find = (name) => require.resolve(name, { paths: [cwd, ...(rootAt < 0 ? [] : [rest[rootAt + 1]])] });
const vitestFolder = dirname(find("vitest/node")).replaceAll("\\", "/");
const vitestNode = await import(pathToFileURL(find("vitest/node")).href);
// A config can read the command line, which is that of Vitest for it.
process.argv = [process.argv[0], resolve(dirname(find("vitest/package.json")), "vitest.mjs"), "run", ...(runArgs[0] === "run" ? runArgs.slice(1) : runArgs)];

// Remove the caches of transformed modules, Vitest's and turbo-test's, and run nothing.
const clear = rest.includes("--clear");
const args = rest.filter((arg) => !["--serve", "--worker", "--hold", "--clear", "--tell-failure"].includes(arg));
const takeOption = (name) => {
  const at = args.indexOf(name);
  return at < 0 ? undefined : args.splice(at, 2)[1];
};
const configFile = takeOption("--config");
const mode = takeOption("--mode");
const dir = takeOption("--dir");
// (without it the `root` of the config applies, else the folder of the run)
const root = takeOption("--root");
const environment = takeOption("--environment");
const filters = args;

const toPattern = (value) =>
  value instanceof RegExp ? { regex: value.source, flags: value.flags } : String(value);

const serialiseAlias = (alias) =>
  (Array.isArray(alias) ? alias : Object.entries(alias ?? {}).map(([find, replacement]) => ({ find, replacement })))
    .map(({ find, replacement }) => ({ find: toPattern(find), replacement }));

// A tag definition as the runner takes it: every option of Vitest's TestTagDefinition the runner
// applies to the tagged tests. JSON has no infinity: a numeric option `Infinity` is written as
// that string.
const TAG_OPTIONS = ["name", "description", "priority", "timeout", "retry", "repeats", "concurrent", "skip", "only", "todo", "fails", "meta"];
const serialiseTag = (tag) =>
  tag && typeof tag === "object"
    ? Object.fromEntries(TAG_OPTIONS.filter((key) => tag[key] !== undefined).map((key) => [key, tag[key] === Infinity ? "Infinity" : tag[key]]))
    : tag;
const serialiseTags = (tags) => (Array.isArray(tags) ? tags.map(serialiseTag) : tags);

// (the runner tests one name after another with it: `g` would go on from the last match)
const serialiseNamePattern = (pattern) => pattern && { source: pattern.source, flags: pattern.flags.replace("g", "") };

// (JSON has no functions and no regular expressions: whether there is a condition)
const serialiseRetry = (retry) => (retry && typeof retry === "object" ? { ...retry, condition: retry.condition !== undefined } : retry);

// (JSON has no infinity)
const serialiseLimit = (limit) => (limit === Infinity ? "Infinity" : limit);

// The variables of `.env` files and of the option `env`, as process.env holds them in a worker
const FLAGS = ["DEV", "PROD", "SSR"];
const serialiseEnv = (env) =>
  Object.fromEntries(Object.entries(env ?? {}).map(([key, value]) => [key, FLAGS.includes(key) ? (value ? "1" : "") : value]));

// The constants of `define` as one script: JSON has no `undefined`, and no number that is not finite.
function literal(value) {
  if (Array.isArray(value)) return `[${value.map(literal).join()}]`;
  if (value instanceof RegExp) return String(value);
  if (value && typeof value === "object") return `{${Object.entries(value).map(([key, one]) => `[${JSON.stringify(key)}]:${literal(one)}`)}}`;
  if (typeof value === "bigint") return `${value}n`;
  if (typeof value === "number") return Object.is(value, -0) ? "-0" : String(value);
  return JSON.stringify(value) ?? "undefined";
}
const serialiseDefines = ({ defines, serializedDefines }) =>
  [serializedDefines, ...Object.entries(defines ?? {}).map(([key, value]) => `globalThis[${JSON.stringify(key)}] = ${literal(value)};`)].filter(Boolean).join("\n");

// `globals: false` is Vitest's default, and the runner has the globals all the same, unless a config
// asks for `false`. The resolved options do not tell: this keeps what the root config says.
let rootTest = {};
const globalsListener = {
  name: "vitest:turbo-test-globals",
  api: { vitest: { ignoreFsModuleCache: true } },
  config: { order: "pre", handler: (config) => void (rootTest = { ...config.test }) },
};
// The projects as the config has them, a function by what it returns, and the config files of the others.
let written = [];
const ownFiles = new Map();
async function readProjects() {
  const from = { command: "serve", mode: vitest.vite?.config.mode ?? "test", isSsrBuild: false, isPreview: false };
  const declared = vitest.config.projects ?? [];
  written = await Promise.all(declared.map((entry) => (typeof entry === "function" ? entry(from) : entry)));
  // (it is evaluated a second time, so only one that has the word)
  const isOpen = ({ config, vite: { config: { configFile } } }) => !config.globals && configFile && readFileSync(configFile, "utf8").includes("globals");
  if (!declared.some((entry) => typeof entry === "string")) return;
  const { loadConfigFromFile } = await import(pathToFileURL(createRequire(find("vitest/package.json")).resolve("vite")).href);
  for (const project of vitest.projects.filter(isOpen)) {
    const loaded = await loadConfigFromFile(from, project.vite.config.configFile, undefined, "silent").catch(() => undefined);
    ownFiles.set(project.name, loaded?.config);
  }
}
function isGlobalsOff({ name, config }) {
  if (config.globals) return false;
  const declared = vitest.config.projects;
  if (!declared) return rootTest.globals === false;
  const labelOf = ({ test }, index) => (typeof test?.name === "string" ? test.name : test?.name?.label) || String(index);
  const own = written.find((entry, index) => typeof entry === "object" && labelOf(entry, index) === name);
  if (!own) return ownFiles.get(name)?.test?.globals === false;
  return (own.test?.globals ?? (own.extends === undefined || own.extends === true ? rootTest.globals : undefined)) === false;
}

// `resolveSnapshotPath` is a function of the root config: the runner gets the path of each file
function snapshotPaths(files, worker) {
  if (!vitest.config.snapshotOptions?.resolveSnapshotPath) return undefined;
  return Object.fromEntries(files.map((file) => [file, resolve(vitest.snapshot.resolvePath(file, { config: worker }))]));
}

// `test.coverage` of the root config.
function serialiseCoverage({ thresholds, ...coverage }) {
  const { provider, reporter, reportsDirectory, include, exclude, allowExternal, ignoreClassMethods, changed } = coverage;
  const checked = thresholds && { ...thresholds, autoUpdate: Boolean(thresholds.autoUpdate) };
  return { enabled: coverageEnabled, provider, thresholds: checked, reporter, reportsDirectory, include, exclude, allowExternal, ignoreClassMethods, changed };
}

function serialiseProject(project, specs) {
  const test = project.config;
  const worker = project.serializedConfig ?? test;
  const vite = project.vite.config;
  const paths = (list) => list.map((spec) => spec.moduleId ?? spec.filepath ?? spec[1] ?? spec);
  const isTypeTest = (spec) => spec.pool === "typescript";
  const files = paths(specs.filter((spec) => !isTypeTest(spec)));
  // Plugins add conditions per environment (`configEnvironment`), which the top-level options lack.
  const client = vite.environments?.client?.resolve ?? vite.resolve;
  const ssr = vite.environments?.ssr?.resolve ?? vite.ssr?.resolve;
  return {
    name: project.name,
    root: test.root,
    include: test.include,
    exclude: test.exclude,
    environment: test.environment,
    environmentOptions: test.environmentOptions ?? {},
    isolate: test.isolate,
    globals: test.globals,
    globalsOff: isGlobalsOff(project),
    setupFiles: test.setupFiles,
    globalSetup: test.globalSetup,
    testTimeout: serialiseLimit(test.testTimeout),
    hookTimeout: serialiseLimit(test.hookTimeout),
    teardownTimeout: test.teardownTimeout,
    // (those of the root reach every project, also one that does not extend it)
    env: serialiseEnv({ ...vitest.config.env, ...worker.env }),
    defines: serialiseDefines(worker),
    unstubEnvs: test.unstubEnvs,
    unstubGlobals: test.unstubGlobals,
    restoreMocks: test.restoreMocks,
    clearMocks: test.clearMocks,
    mockReset: test.mockReset,
    fakeTimers: test.fakeTimers,
    expect: { poll: test.expect?.poll, requireAssertions: test.expect?.requireAssertions },
    provided: provided(project),
    sequence: { shuffle: test.sequence?.shuffle, concurrent: test.sequence?.concurrent, seed: worker.sequence?.seed, hooks: test.sequence?.hooks, setupFiles: test.sequence?.setupFiles },
    maxConcurrency: test.maxConcurrency,
    retry: serialiseRetry(test.retry),
    repeats: test.repeats,
    snapshotSerializers: test.snapshotSerializers,
    allowOnly: Boolean(test.allowOnly),
    testNamePattern: serialiseNamePattern(worker.testNamePattern),
    tags: serialiseTags(test.tags),
    tagsFilter: test.tagsFilter,
    strictTags: test.strictTags,
    bail: test.bail,
    passWithNoTests: test.passWithNoTests,
    includeTaskLocation: test.includeTaskLocation,
    // (options of turbo-test, which Vitest leaves as they are)
    nodeFeatures: test.nodeFeatures,
    zeroDelayTimers: test.zeroDelayTimers,
    dangerouslyIgnoreUnhandledErrors: test.dangerouslyIgnoreUnhandledErrors,
    deps: {
      inline: (test.server?.deps?.inline === true ? true : (test.server?.deps?.inline ?? []).map(toPattern)),
      external: (test.server?.deps?.external ?? []).map(toPattern),
    },
    coverage: { include: test.coverage?.include, exclude: test.coverage?.exclude, enabled: test.coverage?.enabled, provider: test.coverage?.provider },
    resolve: {
      alias: serialiseAlias(vite.resolve?.alias),
      conditions: vite.resolve?.conditions,
      ssrConditions: vite.ssr?.resolve?.conditions,
      clientConditions: client?.conditions,
      clientMainFields: client?.mainFields,
      ssrEnvironmentConditions: ssr?.conditions,
      isProduction: vite.isProduction,
      mainFields: vite.resolve?.mainFields,
      extensions: vite.resolve?.extensions,
    },
    define: vite.define ?? {},
    mode: vite.mode,
    envPrefix: vite.envPrefix,
    plugins: vite.plugins.map((plugin) => plugin.name),
    configFile: vite.configFile,
    ownPlugins: hasOwnPlugins(project),
    files,
    typeTests: paths(specs.filter(isTypeTest)),
    snapshotPaths: snapshotPaths(files, worker),
  };
}

// The seed that Vitest prints when something runs in a random order. (Vitest 3 has no getSeed.)
function shownSeed() {
  if (vitest.getSeed) return vitest.getSeed();
  const random = [vitest.config, ...vitest.projects.map((project) => project.config)].find(({ sequence }) => sequence?.shuffle);
  return random?.sequence.seed;
}

// A config may set process.env while it loads (apps/tv pins TZ); Vitest's workers inherit it.
const envBefore = { ...process.env };
// What `vitest run` sets before it loads the config (prepareVitest).
process.env.TEST = "true";
process.env.VITEST = "true";
process.env.NODE_ENV ??= "test";
const given = {
  ...(root && { root }),
  ...(environment && { environment }),
  config: configFile,
  mode,
  ...(dir && { dir }),
  watch: false,
  run: true,
  reporters: [],
};
const vitest = await vitestNode.createVitest("test", given, { plugins: serve ? [cacheKeyListener, globalsListener] : [globalsListener], server: { watch: null } }).catch(fail); // (no handler of the config takes this)
// The runner measures coverage, not Vitest.
const coverageEnabled = Boolean(vitest.config?.coverage?.enabled);
if (coverageEnabled) vitest.config.coverage.enabled = false;
// Vite is Vitest's: the project itself may not depend on it.
const versions = () => {
  const manifest = find("vitest/package.json");
  return { vitest: require(manifest).version, vite: createRequire(manifest)("vite/package.json").version };
};
// Vitest 1 and 2 have other names for these. (They cannot serve modules.)
function adaptOldVitest() {
  if (serve || vitest.globTestSpecifications) return;
  const globSpecs = vitest.globTestSpecs ?? vitest.globTestFiles;
  vitest.globTestSpecifications = async (filters) => (await globSpecs.call(vitest, filters)).map(([project, moduleId, options]) => ({ project, moduleId, pool: options?.pool }));
  vitest.getRootProject = () => vitest.getCoreWorkspaceProject();
  for (const project of new Set([vitest.getRootProject(), ...vitest.projects])) {
    Object.assign(project, {
      vite: project.server,
      name: project.getName(),
      serializedConfig: project.getSerializableConfig(),
      import: (file) => project.runner.executeFile(file),
      provide: project.provide.bind(project),
    });
  }
}
let failure;
try {
  adaptOldVitest();
  const unsupported = serve ? missingApi(vitest.projects, versions) : undefined;
  if (unsupported) {
    tell({ unsupported });
  } else if (clear) {
    await clearCaches();
  } else if (workerOnly) {
    watchErrors(false);
    tell({ ready: true });
    isResolved = true;
    await serveTransforms(vitest);
  } else {
    if (vitest.projects.some((project) => !project.config.globals)) await readProjects();
    const specs = await vitest.globTestSpecifications(filters.length ? filters : undefined);
    const byProject = new Map();
    for (const spec of specs) {
      const name = spec.project.name;
      if (!byProject.has(name)) byProject.set(name, []);
      byProject.get(name).push(spec);
    }
    const projects = vitest.projects.map((project) => serialiseProject(project, byProject.get(project.name) ?? []));
    const processEnv = {};
    for (const key of new Set([...Object.keys(envBefore), ...Object.keys(process.env)])) {
      if (envBefore[key] !== process.env[key]) processEnv[key] = process.env[key] ?? null;
    }
    const config = { schema: "jos-vitest-config/2", vitest: vitestNode.version ?? null, vite: vitestNode.viteVersion, root: vitest.config.root, hasTest: Object.keys(rootTest).some((key) => !(key in given)), processEnv, globalSetup: hasGlobalSetup(vitest), seed: shownSeed(), coverage: serialiseCoverage(vitest.config.coverage), projects };
    if (!serve && !hold) process.stdout.write(JSON.stringify(config, null, 1));
    else tell(config);
    process.off("uncaughtException", tellFailure);
    if (serve || hold) watchErrors(true);
    isResolved = true;
    // (the system sends it when the runner has ended; the requests end too, and the hooks and teardowns run)
    process.on("SIGTERM", () => {});
    if (serve) await serveTransforms(vitest);
    if (hold) await answer(globalHandlers(vitest, requests));
  }
} catch (error) {
  failure = { error };
}
try {
  // as Vitest: after the tests, and what closes itself not for longer than teardownTimeout
  const limit = vitest.config?.teardownTimeout ?? 10000;
  await endGlobalSetup(requests);
  await Promise.race([vitest.close(), new Promise((done) => setTimeout(done, limit).unref())]);
} catch (error) {
  failure ??= { error };
}
if (failure) fail(failure.error);
// A folder that cannot be written is no fault of this program: its caller says so in one line.
async function clearCaches() {
  try {
    await (vitest.clearCache ?? vitest.experimental_clearCache)?.call(vitest);
    clearModuleCache(vitest.projects);
  } catch (error) {
    tell({ failed: error.message });
    process.exitCode = 1;
  }
}

// A handle the config left open does not keep the process, and exit handlers run.
if (serve || hold || clear) {
  const printed = [process.stdout, process.stderr].map((stream) => new Promise((done) => stream.write("", done)));
  await Promise.race([Promise.all(printed), new Promise((done) => setTimeout(done, 5000))]);
  process.exit();
}

// Transform service for the native module runner: one JSON request per line, one JSON reply
// per stdout line, in order. `fetch` gives what a Vitest worker gets for a module, with the source
// map of Vite's transform where coverage reads one; `resolve` is the mocker's id resolution (the
// environment's plugin container).
async function serveTransforms(vitest) {
  const byName = new Map(vitest.projects.map((project) => [project.name, project]));
  const fetchers = new Map(vitest.projects.map((project) => [project, moduleFetcher(project, vitestFolder)]));
  const environmentOf = (message) => {
    const project = byName.get(message.project);
    if (!project) throw new Error(`unknown project ${JSON.stringify(message.project)}`);
    const environment = project.vite.environments[message.env];
    if (!environment) throw new Error(`unknown environment ${JSON.stringify(message.env)}`);
    return { project, environment };
  };
  // what coverage reports on: the project's own files
  const isCovered = ({ id, file }) => !(file || id).includes("/node_modules/") && !id.includes("?") && !id.startsWith("\0");
  const prof = { fetch: 0, fetchMs: 0, transform: 0, transformMs: 0, resolve: 0, resolveMs: 0, stringifyMs: 0, uncoveredMs: 0, dedupHit: 0 };
  const sentModules = new Set();
  const nowMs = () => performance.now();
  const handlers = {
    ...globalHandlers(vitest, requests),
    async profile() {
      return prof;
    },
    async fetch(message) {
      const { project, environment } = environmentOf(message);
      const t0 = nowMs();
      const result = await fetchers.get(project)(environment, message.url, message.importer);
      prof.fetch++; prof.fetchMs += nowMs() - t0;
      if ("externalize" in result) return { externalize: result.externalize, type: result.type };
      const modKey = `${message.project}\0${message.env}\0${result.id}`;
      if (sentModules.has(modKey)) {
        prof.dedupHit++;
        return { cachedId: result.id };
      }
      let coverageMap = null;
      if (message.needCovMap !== false && isCovered(result)) {
        const t1 = nowMs();
        coverageMap = await transformMap(environment, result);
        prof.transform++; prof.transformMs += nowMs() - t1;
      }
      sentModules.add(modKey);
      return { id: result.id, file: result.file, url: result.url, code: result.code, coverageMap };
    },
    // the map of a module that a failure's stack goes through
    async map(message) {
      const { project, environment } = environmentOf(message);
      const result = await fetchers.get(project)(environment, message.url);
      return { map: "code" in result ? await transformMap(environment, result) : null };
    },
    // Every coverage.include file under the coverage roots, transformed as Vitest's
    // createUncoveredFileTransformer does (first project whose root holds it, `client` for
    // jsdom/happy-dom, else `ssr`, `transformRequest` of its file:// URL). The consumer drops the
    // files a test loaded and the ones its isIncluded rejects.
    async uncovered(message) {
      const tu0 = nowMs();
      const vitestRequire = createRequire(require.resolve("vitest/package.json"));
      const { glob } = await import(pathToFileURL(vitestRequire.resolve("tinyglobby")).href);
      const coverage = vitest.config.coverage;
      if (!coverage.include) return { files: [] };
      const loaded = new Set(Array.isArray(message?.loaded) ? message.loaded : []);
      const roots = vitest.config.project?.length ? [...new Set(vitest.projects.map((p) => p.config.root))] : [vitest.config.root];
      const rootProject = vitest.getRootProject();
      const projects = [...new Set([...vitest.projects, rootProject])];
      const files = [];
      for (const root of roots) {
        const found = await glob(coverage.include, { cwd: root, ignore: coverage.exclude, absolute: true, dot: true, onlyFiles: true });
        for (const filename of found.sort()) {
          if (loaded.has(filename)) continue;
          let lastError;
          let done = false;
          for (const project of projects) {
            const projectRoot = project.config.root.endsWith("/") ? project.config.root : `${project.config.root}/`;
            if (!filename.startsWith(projectRoot) && !filename.startsWith(`/${projectRoot}`) && project !== rootProject) continue;
            const env = project.config.environment;
            const viteEnvironment = env === "jsdom" || env === "happy-dom" || project.isBrowserEnabled() ? "client" : "ssr";
            try {
              const result = await project.vite.environments[viteEnvironment].transformRequest(`file://${filename[0] === "/" ? "" : "/"}${filename}`);
              files.push({ file: filename, project: project.name, environment: viteEnvironment, code: result?.code ?? null, map: result?.map ?? null });
              done = true;
              break;
            } catch (error) {
              lastError = error;
            }
          }
          if (!done) files.push({ file: filename, error: String(lastError?.message ?? "no project") });
        }
      }
      prof.uncoveredMs += nowMs() - tu0;
      return { files };
    },
    async resolve(message) {
      const tr0 = nowMs();
      const { environment } = environmentOf(message);
      const resolved = await environment.pluginContainer.resolveId(message.id, message.importer);
      prof.resolve++; prof.resolveMs += nowMs() - tr0;
      return { id: withoutStub(resolved?.id) ?? null, external: resolved?.external ?? null };
    },
  };
  await answer(handlers, (ms) => { prof.stringifyMs += ms; });
}

// One request per line, one reply for each, in order, until the requests end.
async function answer(handlers, took = () => {}) {
  const { createInterface } = await import("node:readline");
  const lines = createInterface({ input: requests, crlfDelay: Infinity });
  for await (const line of lines) {
    if (!line) continue;
    let reply;
    try {
      const message = JSON.parse(line);
      const handler = handlers[message.op];
      if (!handler) throw new Error(`unknown op ${message.op}`);
      reply = await handler(message);
    } catch (error) {
      reply = { error: { name: error?.name, message: String(error?.message ?? error), stack: error?.stack, code: error?.code, frame: error?.frame } };
    }
    const start = performance.now();
    tell(reply);
    took(performance.now() - start);
  }
}
