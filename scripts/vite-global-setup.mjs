// `globalSetup` in the process that holds Vitest, where Vitest runs it: once for each project that
// has files to run, and for the root project. The runner asks for it when it knows the files, and for
// the teardowns when the tests are over.
import { serialize } from "node:v8";

// The files of each project: { file, setup, teardown }.
const loaded = [];
let uncaught = false;

const filesOf = (project) => [project.config.globalSetup ?? []].flat();
export const hasGlobalSetup = (vitest) => [...vitest.projects, vitest.getRootProject()].some((project) => filesOf(project).length > 0);

export const globalHandlers = (vitest, requests) => ({
  async globalSetup({ projects }) {
    const before = { ...process.env };
    const chosen = new Set([...vitest.projects.filter(({ name }) => projects.includes(name)), vitest.getRootProject()]);
    try {
      await whileAlive(requests, runGlobalSetups(chosen), () => { throw new Error("globalSetup waits for something that never comes"); });
    } catch (error) {
      console.error(error);
      return { failed: true };
    }
    return { env: changesSince(before), provided: Object.fromEntries(vitest.projects.map((project) => [project.name, provided(project)])) };
  },
  async globalTeardown() {
    const passed = await whileAlive(requests, runGlobalTeardowns(), () => {
      console.error("a teardown of globalSetup waits for something that never comes");
      return true;
    });
    return { failed: !passed || uncaught || Number(process.exitCode ?? 0) !== 0, uncaught };
  },
});

// Vitest's process ends when nothing is left that could settle a promise. Here the requests of the
// runner keep the process, so they do not count while `work` runs.
async function whileAlive(requests, work, otherwise) {
  let idle;
  const stuck = new Promise((done) => { idle = done; }).then(otherwise);
  process.once("beforeExit", idle);
  requests.unref?.(); // (stdin can be a file)
  try {
    return await Promise.race([work, stuck]);
  } finally {
    process.off("beforeExit", idle);
    requests.ref?.();
  }
}

// The process ends: the teardowns of a run that was cut off, and from here an error ends it.
export async function endGlobalSetup(requests) {
  await whileAlive(requests, runGlobalTeardowns(), () => true);
  process.off("uncaughtException", reportException).off("uncaughtException", exceptionOfALaterProcess);
  process.off("unhandledRejection", report).off("unhandledRejection", rejectionOfALaterProcess);
  for (const listener of rejectionListeners.splice(0).slice(0, -1)) process.on("unhandledRejection", listener);
}

// What the config or a setup left running can fail while the tests run: they go on, and the run fails.
// Every process that transforms modules runs the config too, so there a port or a lock file of the
// first process is taken: that is shown, and does not count. A process takes each of them once: what
// fails a second time would fail in a single process too.
const takenBefore = new Set();
const rejectionListeners = [];
export function watchErrors(isFirst) {
  // (first, to see also a handler that removes itself)
  process.prependListener("uncaughtException", isFirst ? reportException : exceptionOfALaterProcess);
  if (isFirst) return process.on("unhandledRejection", report);
  // (the handler of Vitest ends the process)
  rejectionListeners.push(...process.rawListeners("unhandledRejection"), report);
  process.removeAllListeners("unhandledRejection").on("unhandledRejection", rejectionOfALaterProcess);
}
const TAKEN = ["EADDRINUSE", "EEXIST"];
function isOfTheFirst(error) {
  const cause = [error, error?.cause].find((one) => TAKEN.includes(one?.code));
  if (!cause) return false;
  const name = [cause.code, cause.path, cause.dest, cause.address, cause.port].join();
  return !takenBefore.has(name) && Boolean(takenBefore.add(name));
}
const show = (error) => console.error("Unhandled Error", error);
function report(error) {
  uncaught = true;
  show(error);
}
// An exception that a handler of the config takes is none, as in Vitest. A rejection is one all the same.
export const isTakenByConfig = () => process.listenerCount("uncaughtException") > 1;
function reportException(error) {
  if (!isTakenByConfig()) report(error);
}
function exceptionOfALaterProcess(error) {
  if (isOfTheFirst(error)) show(error);
  else reportException(error);
}
function rejectionOfALaterProcess(error, promise) {
  if (isOfTheFirst(error)) return show(error);
  for (const listener of rejectionListeners) listener.call(process, error, promise);
}

function changesSince(before) {
  const names = new Set([...Object.keys(before), ...Object.keys(process.env)]);
  return Object.fromEntries([...names].filter((name) => before[name] !== process.env[name]).map((name) => [name, process.env[name] ?? null]));
}

async function runGlobalSetups(projects) {
  for (const project of projects) {
    const setups = await Promise.all(filesOf(project).map((file) => load(project, file)));
    // (a teardown that a file exports runs also when a setup fails)
    loaded.push(setups);
    for (const one of setups) one.teardown = teardownOf(one, await one.setup?.(project));
  }
}

function teardownOf({ file, teardown }, returned) {
  if (teardown || returned == null) return teardown;
  if (typeof returned === "function") return returned;
  throw new TypeError(`invalid return value in globalSetup file ${file}. Must return a function`);
}

async function load(project, file) {
  const module = await project.import(file);
  for (const name of ["default", "setup", "teardown"]) {
    if (module[name] != null && typeof module[name] !== "function") throw new Error(`invalid export in globalSetup file ${file}: ${name} must be a function`);
  }
  if (module.default) return { file, setup: module.default };
  if (module.setup || module.teardown) return { file, setup: module.setup, teardown: module.teardown };
  throw new Error(`invalid globalSetup file ${file}. Must export setup, teardown or have a default export`);
}

// The last one first; one that throws is the last of its project. Whether all of them passed.
export async function runGlobalTeardowns() {
  let passed = true;
  for (const setups of loaded.splice(0).reverse()) {
    try {
      for (const { teardown } of setups.reverse()) await teardown?.();
    } catch (error) {
      passed = false;
      console.error("error during close", error);
    }
  }
  return passed;
}

// What `inject` gives in the tests of a project, which can be more than JSON knows. Bun's `serialize`
// writes a format that only Bun reads: there it is JSON, and what JSON would lose is an error.
export function provided(project) {
  const values = { ...project.getProvidedContext() };
  return process.versions.bun ? "json:" + JSON.stringify(values, onlyJson) : serialize(values).toString("base64");
}
function onlyJson(key) {
  const value = this[key];
  if (typeof value === "bigint" || !isPlain(value)) throw new TypeError(`provide: with Bun, "${key}" can hold only what JSON holds`);
  return value;
}
function isPlain(value) {
  if (value === null || typeof value !== "object") return true;
  return [Object.prototype, Array.prototype, null].includes(Object.getPrototypeOf(value));
}
