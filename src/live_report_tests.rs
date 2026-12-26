use super::*;
use std::sync::mpsc;

type Written = Arc<Mutex<Vec<(bool, String)>>>;

const PLAIN: Colors = Colors { on: false };

/// An output whose reader is slow, so that the writer has to write.
fn slow(write: impl Fn(bool, &str) + Send + Sync + 'static) -> Output {
    Output {
        write: Box::new(move |stderr, text| write(stderr, std::str::from_utf8(text).unwrap())),
        ready: |_, _| false,
    }
}

fn live(kind: Kind) -> (Arc<Live>, Written) {
    let written = Written::default();
    let sink = written.clone();
    let write = move |stderr: bool, text: &str| sink.lock().unwrap().push((stderr, text.into()));
    (Live::new(kind, PLAIN, slow(write)), written)
}

fn text(live: &Live, written: &Written) -> String {
    live.finish();
    written.lock().unwrap().iter().map(|w| &*w.1).collect()
}

fn test(title: &str, status: &str) -> TestCase {
    TestCase {
        name: title.into(),
        title: title.into(),
        status: status.into(),
        ..Default::default()
    }
}

fn finish(title: &str, status: &str) {
    with_file(|file| file.finished(&test(title, status), 1.0));
}

fn log(task: &str, content: &str, tick: f64) -> bool {
    let log = ("stdout".into(), task.into(), content.into());
    with_file(|file| file.log(log, tick)).unwrap()
}

fn result(tests: Vec<TestCase>, logs: Vec<Log>) -> FileResult {
    let report = runner::TestReport {
        tests,
        logs,
        ..Default::default()
    };
    crate::cli::file_result(0, Path::new("pear.test.ts"), Ok(report), 1.0)
}

#[test]
fn a_reader_that_pauses_holds_up_no_test() {
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let written = Written::default();
    let sink = written.clone();
    let write = move |stderr: bool, text: &str| {
        if text == "first\n" {
            released.lock().unwrap().recv().unwrap();
        }
        sink.lock().unwrap().push((stderr, text.into()));
    };
    let live = Live::new(Kind::Verbose, PLAIN, slow(write));
    live.send(false, "first\n".into());
    live.settle();
    assert!(live.queue.state.lock().unwrap().stalled);
    // nobody waits a second time
    let start = std::time::Instant::now();
    for _ in 0..1000 {
        live.send(true, "more\n".into());
        live.settle();
    }
    assert!(start.elapsed() < SETTLE * 20);
    assert!(written.lock().unwrap().is_empty());
    release.send(()).unwrap();
    // the end of the reporter waits for all of it
    drop(live);
    let written = written.lock().unwrap();
    assert_eq!(written.len(), 1001);
    assert_eq!(written[0], (false, "first\n".into()));
}

#[test]
fn an_output_that_is_ready_has_a_text_before_the_next_test() {
    let written = Written::default();
    let sink = written.clone();
    let write = move |stderr: bool, text: &str| sink.lock().unwrap().push((stderr, text.into()));
    let mut output = slow(write);
    // long texts are for the writer
    output.ready = |_, bytes| bytes < 10;
    let live = Live::new(Kind::Verbose, PLAIN, output);
    for n in 0..100 {
        live.finish();
        live.send(false, format!("{n}\n"));
        assert_eq!(written.lock().unwrap().last().unwrap().1, format!("{n}\n"));
        live.send(false, "a longer text\n".into());
        live.send(true, "last\n".into());
    }
    drop(live);
    let written = written.lock().unwrap();
    assert_eq!(written.len(), 300);
    assert!(written.chunks(3).all(|texts| texts[2].1 == "last\n"));
}

#[test]
fn a_second_attempt_prints_only_what_is_new() {
    let (live, written) = live(Kind::Dot);
    begin_file(Some(&live), Path::new("pear.test.ts"), "");
    begin_attempt(false);
    log("ripe", "sweet\n", 1.0);
    finish("ripe", "passed");
    finish("green", "failed");
    begin_attempt(false);
    log("ripe", "sweeter\n", 1.0); // the same entry: its text can vary
    finish("ripe", "passed");
    finish("green", "passed");
    finish("green", "passed"); // another test of the same name
    let tests = ["ripe", "green", "green", "brown"].map(|title| test(title, "passed"));
    let logs = vec![("stdout".into(), "ripe".into(), "sweet\n".into())];
    end_file(&result(tests.into(), logs));
    let block = "stdout | pear.test.ts > ripe\nsweet\n\n";
    assert_eq!(text(&live, &written), format!("{block}·x···"));
}

#[test]
fn a_raw_write_stays_behind_the_lines_before_it() {
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let written = Written::default();
    let sink = written.clone();
    let write = move |stderr: bool, text: &str| {
        if text == "long line\n" {
            released.lock().unwrap().recv().unwrap();
        }
        sink.lock().unwrap().push((stderr, text.into()));
    };
    let mut output = slow(write);
    output.ready = |_, bytes| bytes < 5;
    let live = Live::new(Kind::Verbose, PLAIN, output);
    begin_file(Some(&live), Path::new("pear.test.ts"), "");
    let direct = std::cell::Cell::new(0);
    let raw = |fd, text: &str| {
        let write = || {
            direct.set(direct.get() + 1);
            Ok(1)
        };
        write_raw(fd, text.as_bytes(), write).unwrap()
    };
    // the output is ready: the test writes by itself, and gets what its write gave
    assert_eq!((raw(1, "one"), direct.get()), (1, 1));
    live.send(false, "long line\n".into());
    assert_eq!((raw(1, "two"), direct.get()), (3, 1));
    assert_eq!((raw(2, "four"), direct.get()), (4, 1));
    // another descriptor has nothing to do with it
    assert_eq!((raw(3, "file"), direct.get()), (1, 2));
    release.send(()).unwrap();
    live.finish();
    let want = [(false, "long line\n"), (false, "two"), (true, "four")];
    assert_eq!(
        *written.lock().unwrap(),
        want.map(|(fd, text)| (fd, text.into()))
    );
    begin_file(None, Path::new(""), "");
}

#[test]
fn writes_of_one_macrotask_are_one_entry() {
    let (live, written) = live(Kind::Verbose);
    begin_file(Some(&live), Path::new("pear.test.ts"), "");
    assert!(log("a", "1\n", 1.0));
    assert!(!log("a", "2\n", 1.0));
    assert!(log("b", "3\n", 1.0));
    assert_eq!(text(&live, &written), "");
    // the test `a` ends: the output of `b`, beside it, can still grow
    finish("a", "passed");
    assert!(!log("b", "4\n", 1.0));
    assert!(log("b", "5\n", 2.0));
    flush_logs();
    assert!(log("b", "6\n", 2.0));
    begin_attempt(false);
    let head = "stdout | pear.test.ts > ";
    let line = " ✓ pear.test.ts > a 0ms\n";
    assert_eq!(
        text(&live, &written),
        format!("{head}a\n1\n2\n\n{line}{head}b\n3\n4\n\n{head}b\n5\n\n{head}b\n6\n\n")
    );
    begin_file(None, Path::new(""), "");
}

#[test]
fn the_agent_prints_the_output_of_a_task_when_it_fails() {
    let (live, written) = live(Kind::Agent);
    begin_file(Some(&live), Path::new("pear.test.ts"), "");
    log("", "file\n", 1.0);
    log("good", "quiet\n", 1.0);
    finish("good", "passed");
    log("bad", "loud\n", 2.0);
    assert_eq!(text(&live, &written), "");
    finish("bad", "failed");
    let bad = "stdout | pear.test.ts > bad\nloud\n\n";
    assert_eq!(text(&live, &written), bad);
    let log = |task: &str, text: &str| ("stdout".into(), task.into(), text.into());
    let logs = vec![
        log("", "file\n"),
        log("good", "quiet\n"),
        log("bad", "loud\n"),
    ];
    let mut ended = result(vec![test("good", "passed"), test("bad", "failed")], logs);
    ended.failed_file = true;
    end_file(&ended);
    let file =
        "stdout | pear.test.ts\nfile\n\n ❯ pear.test.ts (2 tests | 1 failed) 1ms\n   × bad 0ms\n";
    assert_eq!(text(&live, &written), format!("{bad}{file}"));
}

#[test]
fn without_a_live_reporter_no_file_is_followed() {
    begin_file(None, Path::new("pear.test.ts"), "");
    begin_attempt(false);
    flush_logs();
    assert!(with_file(|_| ()).is_none());
}
