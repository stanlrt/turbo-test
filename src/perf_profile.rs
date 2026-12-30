//! Lightweight opt-in performance profiler (`TURBO_PROFILE=1`).
//! Zero overhead when disabled (`enabled()` caches an env var check in a `OnceLock`).
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("TURBO_PROFILE").as_deref() == Ok("1"))
}

pub struct Counter {
    pub calls: AtomicU64,
    pub ns: AtomicU64,
    pub bytes: AtomicU64,
}

impl Counter {
    const fn new() -> Self {
        Self {
            calls: AtomicU64::new(0),
            ns: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
        }
    }

    #[inline]
    pub fn add(&self, dt_ns: u64, bytes: u64) {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.ns.fetch_add(dt_ns, Ordering::Relaxed);
        if bytes > 0 {
            self.bytes.fetch_add(bytes, Ordering::Relaxed);
        }
    }

    #[inline]
    pub fn inc(&self) {
        self.calls.fetch_add(1, Ordering::Relaxed);
    }

    fn snapshot(&self) -> (u64, f64, u64) {
        (
            self.calls.load(Ordering::Relaxed),
            self.ns.load(Ordering::Relaxed) as f64 / 1e6,
            self.bytes.load(Ordering::Relaxed),
        )
    }
}

#[inline]
pub fn start() -> Option<Instant> {
    enabled().then(Instant::now)
}

#[inline]
pub fn stop(t: Option<Instant>, c: &Counter, bytes: u64) {
    if let Some(t) = t {
        c.add(t.elapsed().as_nanos() as u64, bytes);
    }
}

pub static HOST_START: Counter = Counter::new();
pub static LAUNCHER_PLAN: Counter = Counter::new();
pub static INIT_V8: Counter = Counter::new();
pub static POOL_WALL: Counter = Counter::new();
pub static WORKER_FILE: Counter = Counter::new();

pub static VITE_FETCH_LOCK: Counter = Counter::new();
pub static VITE_FETCH_RPC: Counter = Counter::new();
pub static VITE_FETCH_HIT: Counter = Counter::new();
pub static VITE_RESOLVE_LOCK: Counter = Counter::new();
pub static VITE_RESOLVE_RPC: Counter = Counter::new();
pub static VITE_RESOLVE_HIT: Counter = Counter::new();
pub static VITE_UNCOVERED: Counter = Counter::new();

pub static VITE_COMPILE: Counter = Counter::new();
pub static VITE_CODE_CACHE_HIT: Counter = Counter::new();
pub static VITE_CODE_CACHE_MISS: Counter = Counter::new();
pub static VITE_CODE_CACHE_REJECT: Counter = Counter::new();
pub static VITE_RUN_SETUP: Counter = Counter::new();
pub static VITE_RUN_ENTRY: Counter = Counter::new();
pub static DRIVE_TESTS: Counter = Counter::new();
pub static LOAD_DEP: Counter = Counter::new();

pub static ISO_NEW: Counter = Counter::new();
pub static DOM_SETUP: Counter = Counter::new();
pub static REUSE_TEARDOWN: Counter = Counter::new();
pub static COLLECTOR_TAKE: Counter = Counter::new();

pub static JOS_RECORD_SCRIPT: Counter = Counter::new();
pub static JOS_RECORD_SCRIPT_HIT: Counter = Counter::new();
pub static JOS_RECORD_COV: Counter = Counter::new();
pub static JOS_FINISH: Counter = Counter::new();
pub static CONVEX_CALL: Counter = Counter::new();

fn report_row(name: &str, c: &Counter) {
    let (calls, ms, bytes) = c.snapshot();
    if calls > 0 || ms > 0.0 || bytes > 0 {
        if bytes > 0 {
            eprintln!(
                "  {name:<26} calls={calls:<8} time={ms:10.1} ms  bytes={:.2} MB",
                bytes as f64 / (1024.0 * 1024.0)
            );
        } else {
            eprintln!("  {name:<26} calls={calls:<8} time={ms:10.1} ms");
        }
    }
}

pub fn report(node_profile: Option<&str>) {
    if !enabled() {
        return;
    }
    let rows: &[(&str, &Counter)] = &[
        ("launcher.vite_host_start", &HOST_START),
        ("launcher.plan", &LAUNCHER_PLAN),
        ("runner.init_v8", &INIT_V8),
        ("cli.pool_wall", &POOL_WALL),
        ("cli.worker_file_sum", &WORKER_FILE),
        ("vite.fetch_lock_wait", &VITE_FETCH_LOCK),
        ("vite.fetch_rpc", &VITE_FETCH_RPC),
        ("vite.fetch_cache_hit", &VITE_FETCH_HIT),
        ("vite.resolve_lock_wait", &VITE_RESOLVE_LOCK),
        ("vite.resolve_rpc", &VITE_RESOLVE_RPC),
        ("vite.resolve_cache_hit", &VITE_RESOLVE_HIT),
        ("vite.uncovered_rpc", &VITE_UNCOVERED),
        ("vite.compile", &VITE_COMPILE),
        ("vite.code_cache_hit", &VITE_CODE_CACHE_HIT),
        ("vite.code_cache_miss", &VITE_CODE_CACHE_MISS),
        ("vite.code_cache_reject", &VITE_CODE_CACHE_REJECT),
        ("vite.run_setup", &VITE_RUN_SETUP),
        ("vite.run_entry", &VITE_RUN_ENTRY),
        ("runner.drive_tests", &DRIVE_TESTS),
        ("runner.load_dep", &LOAD_DEP),
        ("runner.isolate_new", &ISO_NEW),
        ("runner.dom_setup", &DOM_SETUP),
        ("runner.reuse_teardown", &REUSE_TEARDOWN),
        ("runner.collector_take", &COLLECTOR_TAKE),
        ("jos.record_script", &JOS_RECORD_SCRIPT),
        ("jos.record_script_dedup", &JOS_RECORD_SCRIPT_HIT),
        ("jos.record_coverage", &JOS_RECORD_COV),
        ("jos.finish", &JOS_FINISH),
        ("convex.call", &CONVEX_CALL),
    ];
    eprintln!("\n=== TURBO_PROFILE ===");
    for (name, c) in rows {
        report_row(name, c);
    }
    if let Some(np) = node_profile {
        eprintln!("  --- vite-config-host.mjs ---\n  {np}");
    }
    eprintln!("=====================\n");
}
