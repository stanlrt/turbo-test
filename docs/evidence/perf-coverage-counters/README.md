# Coverage cost in J-OS run units

This study compares a single ordinary Linux x64 release with coverage off and
on. The limit is 15% additional wall time. The separate compatibility study
compares that release with `fork-v0.8.11-14` using the same report generator.

## Four warmed pairs

Each workload ran in one GitHub Actions job on a fresh two-core runner.
Both arms used two workers, the same executable, the same test inputs and the
Vite loader. Only the covered arm wrote run units. Each arm had its own cache,
warmed by one complete invocation. Duration history was reset before every
invocation. Profiles were off. The order was off/on, on/off, on/off, off/on.

| Suite | Files | Tests | Mean off (s) | Mean on (s) | Mean paired cost | Cost from summed times |
|---|---:|---:|---:|---:|---:|---:|
| web shard 1/3 | 205 | 2,675 | 42.042 | 45.490 | 8.20% | 8.20% |
| design system | 134 | 1,790 | 34.578 | 36.760 | 6.33% | 6.31% |

The paired cost is the arithmetic mean of `100 × (on / off − 1)` for each
round. The last column uses the ratio of sums. The table below includes all
four measured pairs. The [raw sample summary](profile.json) also includes
both warmups, pre-run load, process CPU time, maximum RSS and exit status.

| Suite | Pair | Off (s) | On (s) | Cost | Off CPU (s) | On CPU (s) | Off peak (MiB) | On peak (MiB) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| web shard 1/3 | 1 | 42.15 | 44.96 | 6.67% | 81.04 | 86.05 | 1285.8 | 1313.4 |
| web shard 1/3 | 2 | 41.58 | 45.30 | 8.95% | 80.38 | 86.79 | 1273.8 | 1317.2 |
| web shard 1/3 | 3 | 42.60 | 46.67 | 9.55% | 82.27 | 86.03 | 1253.0 | 1238.7 |
| web shard 1/3 | 4 | 41.84 | 45.03 | 7.62% | 80.91 | 86.21 | 1278.6 | 1258.0 |
| design system | 1 | 35.02 | 36.02 | 2.86% | 66.15 | 68.94 | 1341.1 | 1440.6 |
| design system | 2 | 34.37 | 36.63 | 6.58% | 65.99 | 68.74 | 1356.6 | 1404.2 |
| design system | 3 | 34.95 | 37.64 | 7.70% | 65.66 | 70.01 | 1382.2 | 1442.5 |
| design system | 4 | 33.97 | 36.75 | 8.18% | 65.42 | 69.00 | 1410.3 | 1406.5 |

GNU `time` measured the runner and its child processes. CPU is user plus
system time. Peak RSS is the largest resident set that GNU `time` reported.
Installing dependencies, setting up the checkout and generating coverage
reports were outside the timed commands. Writing the run units was inside.

## Why it costs less

V8 precise coverage collects data from all scripts in the isolate. Filtering
the result does not avoid that work. Counters in application transforms execute
only in those transforms. Bytecode contains the increments and can be reused.
A separate cold diagnostic run used `TURBO_PROFILE=1` with the release binaries.
These are counts of operations in the diagnostic run.

| Suite | Collector | Inspector reads | File flushes | Vite compiles | Bytecode hits |
|---|---|---:|---:|---:|---:|
| web shard 1/3 | V8 precise | 208 | 208 | 59,089 | 23,979 |
| web shard 1/3 | source counters | 0 | 208 | 58,630 | 55,717 |
| design system | V8 precise | 134 | 134 | 2,001 | 690 |
| design system | source counters | 2 | 134 | 1,932 | 1,148 |

The remaining inspector reads come from the fallback for scripts with no
counter plan. One test file can have multiple flushes after a retry. The
Linux jobs used internal counters and GNU `time`. They did not gather macOS
native stack samples. No profiled timings enter the four pairs.

## Reader compatibility

A separate job per suite ran the pinned release, the candidate twice and the
pinned release again, serially with one worker. The consumer checked all four
units and generated the reports. Each arm had the same ordered test names
within each file, outcomes, test-file bytes, task positions and normalized
Vite manifests. For an uncovered transform, normalization accepts a root path
and the equivalent file URL for the output filename. Source content and
mappings must agree. All statement, function and branch map entries matched.

| Suite | Source files | Statements | Functions | Branch arms | Different counts, first pair | Different counts, second pair |
|---|---:|---:|---:|---:|---:|---:|
| web shard 1/3 | 962 | 31,393 | 13,792 | 13,723 | 620 | 603 |
| design system | 241 | 8,833 | 4,607 | 3,596 | 475 | 579 |

The counts are not identical. A precise statement probe can show a skipped
statement where a wider V8 range has hits. Conversely a V8 zero range can
extend beyond a skipped conditional `await` into executed statements. The
two repetitions also expose varying invocation counts in tests using timers
and randomness. The private comparison retains every count change and the
raw flushes. Only the web shard was selected here, so the web report is
intentionally partial. The design system report covers the complete package.

Across the two pairs, 1,247 distinct counters changed at least once. The
private audit traced all 1,247 back to per-test ranges. In both pairs, 13
design system and 23 web entries went from positive to zero. Examples include
defaults with supplied values and statements after an early return or throw.
On web, 38 counters went from zero to positive in the first pair and eight
in the second. Three were common to both pairs. All three are statements
after a skipped conditional `await`. Between repetitions, 35 candidate
counters and five control counters went from positive to zero. No counters
went from zero to positive within either collector.

The test selector also queried every distinct mapped start of a statement,
function, declaration, branch or arm. Its 72,666 lookups per run included
locations with unchanged aggregate counts. All 28 file and offset pairs
that an earlier implementation had overcredited inside skipped optional
chains were absent in both candidate runs and both controls.

## Source and raw evidence

- Runner source `98a846e7b98bf1e25bd429bec8f38bc324ec0ff2`, build ID `3644df30d92dda49`.
- Linux x64 candidate SHA-256 `51f24ae470324994001e0f1c15bb221add8db5b8bf071d9197fdbb5986d76032`.
- Linux x64 control SHA-256 `f9e992fc8421d2487176dddb9e9c7e9a02ac1dd4be911e5ecdf88ec89f9194c9`.
- Rust 1.100.1, V8 158.0.0 and DOM `e19212b38d581744b1e2a7038494bcf3a8544b12`.
  The release used [the pinned Linux SDK](../../../scripts/v8-linux-sdk.json).
- [Native build 52842881815](https://github.com/stanlrt/turbo-test/actions/runs/52842881815)
  compiled the branch tip in a clean target directory. A second checkout of
  the same commit computed the build ID during Clippy in run `52842887447`.
  Every candidate unit had that ID and the native artifact digest.
- Workload and benchmark revisions, inventory hashes and resources are in
  [profile.json](profile.json). Private J-OS Actions run `52845075303`
  holds `measure-web` and `measure-design`. Run `52845069288` holds
  `probe-web` and `probe-design`. Run `52845063345` holds
  `compare-web` and `compare-design`. Run `52846559200` holds
  `locations` with per-file lookups. Retention is 30 days. These archives
  contain application data and remain private.

These results cover this source, graph, cache policy and test inventory only.
A native dependency that starts the fallback early can add more cost. See
[collection and source-position limits](../../JOS-COVERAGE.md).
