//! The human reporters print while the run goes on, as Vitest's do: `verbose` and `dot` each test
//! when it has finished, `default` and `agent` each file when it has, console output once the task
//! that wrote it is over. A run that is killed has written all that was finished.
//!
//! The thread that ran the test renders its text, and writes it if the output takes it at once. Else
//! a thread of its own does: a reader that pauses holds up no test. What a test writes to stdout and
//! stderr itself takes the same way.
//!
//! A file can run more than once ([`crate::cli::execute_file`]). Under isolate reuse the first run may
//! not count: its texts wait for its end. Else what an attempt printed is not printed again by the
//! next one.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::cli::FileResult;
use crate::colors::Colors;
use crate::heap_guard;
use crate::human::{self, Kind};
use crate::runner::{self, TestCase};

/// Console output: `stdout` or `stderr`, the task's name path, the content.
pub(crate) type Log = (String, String, String);

/// A text for stderr (true) or stdout.
type Text = (bool, Vec<u8>);

type Write = Box<dyn Fn(bool, &[u8]) + Send + Sync>;

/// Where the texts go: stderr (true) or stdout.
pub(crate) struct Output {
    pub(crate) write: Write,
    /// Whether a text of this many bytes can be written now without a wait.
    pub(crate) ready: fn(bool, usize) -> bool,
}

/// How long the start of a child that shares the output waits for the texts before it.
const SETTLE: Duration = Duration::from_millis(100);

/// The texts to write. It has no limit: a full one would have to hold up a test or lose text, and
/// a run that prints at its end keeps all of them too.
struct Queue {
    state: Mutex<State>,
    /// There is a text for the writer, or the end.
    work: Condvar,
    /// A text, or some, are written.
    done: Condvar,
    output: Output,
}

#[derive(Default)]
struct State {
    waiting: Vec<Text>,
    /// One thread writes: the writer, or the one of a test.
    writing: bool,
    /// The reader has not taken a text within [`SETTLE`]: nobody waits for it until it does.
    stalled: bool,
    ended: bool,
}

impl State {
    fn busy(&self) -> bool {
        self.writing || !self.waiting.is_empty()
    }
}

impl Queue {
    /// Calls `write` if nothing is before it and the output takes `bytes` at once.
    fn direct<T>(&self, stderr: bool, bytes: usize, write: impl FnOnce() -> T) -> Option<T> {
        let mut state = self.state.lock().unwrap();
        if state.busy() || !(self.output.ready)(stderr, bytes) {
            return None;
        }
        state.writing = true;
        drop(state);
        let result = write();
        self.written();
        Some(result)
    }

    fn add(&self, text: Text) {
        self.state.lock().unwrap().waiting.push(text);
        self.work.notify_one();
    }

    /// The writer sleeps while the output is ready: waking it costs more than most tests do.
    fn push(&self, (stderr, text): Text) {
        let write = || (self.output.write)(stderr, &text);
        if self.direct(stderr, text.len(), write).is_none() {
            self.add((stderr, text));
        }
    }

    fn written(&self) {
        let mut state = self.state.lock().unwrap();
        state.writing = false;
        if !state.waiting.is_empty() {
            self.work.notify_one();
        }
        self.done.notify_all();
    }

    /// The next texts for the writer; `None` once the run has ended and all is written.
    fn next(&self) -> Option<Vec<Text>> {
        let state = self.state.lock().unwrap();
        let idle = |s: &mut State| s.writing || (s.waiting.is_empty() && !s.ended);
        let mut state = self.work.wait_while(state, idle).unwrap();
        let texts = std::mem::take(&mut state.waiting);
        state.writing = !texts.is_empty();
        state.writing.then_some(texts)
    }

    fn write_all(&self) {
        while let Some(texts) = self.next() {
            for (stderr, text) in texts {
                (self.output.write)(stderr, &text);
                self.state.lock().unwrap().stalled = false;
            }
            self.written();
        }
    }

    fn settle(&self) {
        let state = self.state.lock().unwrap();
        if state.stalled {
            return;
        }
        let wait = self.done.wait_timeout_while(state, SETTLE, |s| s.busy());
        let (mut state, waited) = wait.unwrap();
        state.stalled = waited.timed_out();
    }

    fn finish(&self) {
        let state = self.state.lock().unwrap();
        drop(self.done.wait_while(state, |s| s.busy()).unwrap());
    }

    fn end(&self) {
        self.state.lock().unwrap().ended = true;
        self.work.notify_one();
    }
}

/// The reporter of a run, shared by its test threads. Its end waits for what is still to be
/// written.
pub(crate) struct Live {
    kind: Kind,
    colors: Colors,
    queue: Arc<Queue>,
    writer: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.queue.end();
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

impl Live {
    pub(crate) fn new(kind: Kind, colors: Colors, output: Output) -> Arc<Self> {
        let queue = Arc::new(Queue {
            state: Mutex::default(),
            work: Condvar::new(),
            done: Condvar::new(),
            output,
        });
        let texts = queue.clone();
        let writer = std::thread::spawn(move || texts.write_all());
        Arc::new(Live {
            kind,
            colors,
            queue,
            writer: Some(writer),
        })
    }

    pub(crate) fn banner(&self, root: &Path, seed: Option<&str>) {
        self.send(false, human::banner(&self.colors, root, seed));
        self.settle();
    }

    fn send(&self, stderr: bool, text: String) {
        if !text.is_empty() {
            self.queue.push((stderr, text.into_bytes()));
        }
    }

    /// Somebody else writes to the same streams next: gives the texts before that a moment to go out.
    pub(crate) fn settle(&self) {
        self.queue.settle();
    }

    /// Waits until all is written, however long the reader takes.
    pub(crate) fn finish(&self) {
        self.queue.finish();
    }
}

/// The file that this thread runs.
struct File {
    live: Arc<Live>,
    name: String,
    project: String,
    /// The first attempt: under isolate reuse a second one can replace it.
    first: bool,
    /// The texts of an attempt that can be replaced, for its end.
    held: Vec<(bool, String)>,
    /// How often each text was printed, and how often this attempt has come to it. A text is known
    /// by its test and status, or by its stream and task: what a console says can vary.
    printed: HashMap<u64, u32>,
    seen: HashMap<u64, u32>,
    /// The console entries that can still grow, with the tick of the loop they belong to.
    open: Vec<(Log, f64)>,
    /// The agent reporter's console output, until its task fails.
    unshown: Vec<Log>,
}

thread_local! {
    static FILE: RefCell<Option<File>> = const { RefCell::new(None) };
}

fn with_file<T>(run: impl FnOnce(&mut File) -> T) -> Option<T> {
    FILE.with(|file| file.borrow_mut().as_mut().map(run))
}

/// This thread starts the file that the reports call `name`, of `project`.
pub(crate) fn begin_file(live: Option<&Arc<Live>>, name: &Path, project: &str) {
    let file = live.map(|live| File {
        live: live.clone(),
        name: name.to_string_lossy().into_owned(),
        project: project.to_string(),
        first: false,
        held: Vec::new(),
        printed: HashMap::new(),
        seen: HashMap::new(),
        open: Vec::new(),
        unshown: Vec::new(),
    });
    FILE.with(|slot| *slot.borrow_mut() = file);
}

/// An attempt at the file starts; `first`: the one that isolate reuse can replace.
pub(crate) fn begin_attempt(first: bool) {
    with_file(|file| file.restart(first));
}

/// The file has ended with `result`: prints its lines, and what no attempt has printed yet.
pub(crate) fn end_file(result: &FileResult) {
    with_file(|file| file.end(result));
    FILE.with(|slot| slot.borrow_mut().take());
}

/// A test writes `bytes` to descriptor `fd` (1 or 2) with `write`, or leaves them to the writer: they
/// stay behind the lines before them, and the test does not wait.
pub(crate) fn write_raw(
    fd: i64,
    bytes: &[u8],
    write: impl FnOnce() -> std::io::Result<usize>,
) -> std::io::Result<usize> {
    let live = with_file(|file| file.live.clone()).filter(|_| matches!(fd, 1 | 2));
    let Some(live) = live else {
        return write();
    };
    let written = live.queue.direct(fd == 2, bytes.len(), write);
    written.unwrap_or_else(|| {
        live.queue.add((fd == 2, bytes.to_vec()));
        Ok(bytes.len())
    })
}

/// The child that `request` describes starts next: if it has the output of this process, the texts
/// before go first.
pub(crate) fn before_child(request: &serde_json::Value) {
    let shares =
        |mode: &serde_json::Value| mode == "inherit" || matches!(mode.as_i64(), Some(1 | 2));
    let modes = &request["stdio"];
    let one = |modes: &Vec<serde_json::Value>| modes.iter().skip(1).any(shares);
    if shares(modes) || modes.as_array().is_some_and(one) {
        settle();
    }
}

/// Gives the texts of this run a moment to go out.
pub(crate) fn settle() {
    with_file(|file| file.live.settle());
}

/// The macrotask is over: its console entries are complete.
pub(crate) fn flush_logs() {
    with_file(|file| file.close_logs(|_, _| true));
}

fn key(parts: impl Hash) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    parts.hash(&mut hasher);
    hasher.finish()
}

/// Whether `task` is the task `path`, or a suite around it.
fn around(task: &str, path: &str) -> bool {
    let rest = path.strip_prefix(task);
    task.is_empty() || rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(" > "))
}

impl File {
    fn restart(&mut self, first: bool) {
        self.close_logs(|_, _| true);
        self.first = first;
        self.held.clear();
        self.seen.clear();
        self.unshown.clear();
    }

    /// Prints a text that no attempt has printed yet.
    fn once(&mut self, key: u64, stderr: bool, text: impl FnOnce(&File) -> String) {
        let seen = self.seen.entry(key).or_default();
        *seen += 1;
        if *seen <= self.printed.get(&key).copied().unwrap_or(0) {
            return;
        }
        let text = text(self);
        if self.first && runner::is_reuse_enabled() {
            self.held.push((stderr, text));
        } else {
            *self.printed.entry(key).or_default() += 1;
            self.live.send(stderr, text);
        }
    }

    /// The attempt counts.
    fn release(&mut self) {
        for (stderr, text) in std::mem::take(&mut self.held) {
            self.live.send(stderr, text);
        }
        if self.first && runner::is_reuse_enabled() {
            self.printed = std::mem::take(&mut self.seen);
        }
    }

    /// Whether the write started a new entry (false: it belongs to an open one). Writes of one
    /// macrotask to the same stream and task are one entry.
    fn log(&mut self, log: Log, tick: f64) -> bool {
        if heap_guard::tripped() {
            return true;
        }
        self.close_logs(|_, of| of != tick);
        let same = |(open, _): &&mut (Log, f64)| open.0 == log.0 && open.1 == log.1;
        if let Some((open, _)) = self.open.iter_mut().find(same) {
            open.2.push_str(&log.2);
            return false;
        }
        self.open.push((log, tick));
        true
    }

    fn close_logs(&mut self, over: impl Fn(&Log, f64) -> bool) {
        if heap_guard::tripped() {
            self.open.clear();
        }
        if self.open.is_empty() {
            return;
        }
        let open = std::mem::take(&mut self.open);
        let (over, open) = open.into_iter().partition(|(log, tick)| over(log, *tick));
        self.open = open;
        for (log, _) in over {
            self.closed_log(log);
        }
    }

    fn closed_log(&mut self, log: Log) {
        if self.live.kind == Kind::Agent {
            self.unshown.push(log);
        } else {
            self.show_log(&log);
        }
    }

    fn show_log(&mut self, log: &Log) {
        self.once(key((&log.0, &log.1)), log.0 == "stderr", |file| {
            human::log_block(&file.live.colors, &file.name, log)
        });
    }

    /// The agent reporter prints the output of a task that has failed.
    fn show_logs_of(&mut self, task: &str) {
        let (failed, rest) = std::mem::take(&mut self.unshown)
            .into_iter()
            .partition::<Vec<_>, _>(|log| log.1 == task);
        self.unshown = rest;
        for log in &failed {
            self.show_log(log);
        }
    }

    fn finished(&mut self, test: &TestCase, tick: f64) {
        // what an isolate without memory still says about its tests is wrong
        if heap_guard::tripped() {
            return;
        }
        let path = human::test_path(test);
        self.close_logs(|log, of| of != tick || around(&log.1, &path));
        if test.status == "failed" {
            self.show_logs_of(&path);
        }
        self.show_test(test);
    }

    fn suite_ended(&mut self, task: &str, failed: bool) {
        self.close_logs(|log, _| around(task, &log.1));
        // the file's own output comes with the file's lines
        if failed && !task.is_empty() && !heap_guard::tripped() {
            self.show_logs_of(task);
        }
    }

    fn shows_tests(&self) -> bool {
        matches!(self.live.kind, Kind::Verbose | Kind::Dot)
    }

    fn show_test(&mut self, test: &TestCase) {
        if !self.shows_tests() {
            return;
        }
        self.once(key((&test.name, &test.status)), false, |file| {
            let colors = &file.live.colors;
            match file.live.kind {
                Kind::Dot => human::dot(colors, test),
                _ => human::verbose_test(colors, test, &file.name, &file.project),
            }
        });
    }

    fn end(&mut self, result: &FileResult) {
        self.close_logs(|_, _| true);
        self.release();
        // the report of a file that did not load has no console output: here is the file's own
        let unshown = std::mem::take(&mut self.unshown);
        self.restart(false);
        let own = |log: &&Log| result.load_error && log.1.is_empty();
        for log in unshown.iter().filter(own) {
            self.show_log(log);
        }
        for log in human::shown_logs(self.live.kind, result) {
            self.show_log(log);
        }
        for test in &result.tests {
            self.show_test(test);
        }
        let lines = human::file_lines(&self.live.colors, self.live.kind, result, &self.name);
        self.live.send(false, lines);
    }
}

pub(crate) fn bind(scope: &mut v8::PinScope, global: v8::Local<v8::Object>) {
    runner::bind_fn(scope, global, "__ttLiveLog", native_log);
    runner::bind_fn(scope, global, "__ttLivePassed", native_passed);
    runner::bind_fn(scope, global, "__ttLiveTest", native_test);
    runner::bind_fn(scope, global, "__ttLiveSuite", native_suite);
}

/// `__ttLiveLog(type, task, content, tick)`: whether the write starts a new entry; `undefined`
/// when nothing is printed live.
fn native_log(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let log = (
        args.get(0).to_rust_string_lossy(scope),
        args.get(1).to_rust_string_lossy(scope),
        args.get(2).to_rust_string_lossy(scope),
    );
    let tick = args.get(3).number_value(scope).unwrap_or(0.0);
    if let Some(starts) = with_file(|file| file.log(log, tick)) {
        rv.set_bool(starts);
    }
}

/// `__ttLivePassed(name, duration, tick)`: a test has passed, with nothing else to say. Most tests
/// end here, so it reads no more than it prints.
fn native_passed(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let silent = |file: &mut File| !file.shows_tests() && file.open.is_empty();
    if with_file(silent) != Some(false) {
        return;
    }
    let name = args.get(0).to_rust_string_lossy(scope);
    let test = TestCase {
        title: name.clone(), // the whole path: it prints the same
        name,
        status: "passed".into(),
        duration_ms: args.get(1).number_value(scope).unwrap_or(0.0),
        ..Default::default()
    };
    let tick = args.get(2).number_value(scope).unwrap_or(0.0);
    with_file(|file| file.finished(&test, tick));
}

/// `__ttLiveTest(record, tick)`: a test has finished in any other way.
fn native_test<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    args: v8::FunctionCallbackArguments<'s>,
    _rv: v8::ReturnValue,
) {
    if with_file(|_| ()).is_none() {
        return;
    }
    let Ok(record) = v8::Local::<v8::Object>::try_from(args.get(0)) else {
        return;
    };
    let test = runner::test_case_of(scope, record);
    let tick = args.get(1).number_value(scope).unwrap_or(0.0);
    with_file(|file| file.finished(&test, tick));
}

/// `__ttLiveSuite(task, failed)`: a describe block (or the file, `''`) has ended.
fn native_suite(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let task = args.get(0).to_rust_string_lossy(scope);
    let failed = args.get(1).is_true();
    with_file(|file| file.suite_ended(&task, failed));
}

#[cfg(test)]
#[path = "live_report_tests.rs"]
mod tests;
