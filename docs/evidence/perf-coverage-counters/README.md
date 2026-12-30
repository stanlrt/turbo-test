# Coverage cost in J-OS run units

This study compares a single ordinary Linux x64 release with coverage off and
on. The limit is 15% additional wall time. The separate compatibility study
compares that release with `fork-v0.8.11-14` using the same report generator.

This capture includes the fix for an unbraced arm such as `if (ok) e?.close()`.
The [earlier capture](https://github.com/stanlrt/turbo-test/tree/f12c6a1a845e6d989036b7f378f074519606bd9e/docs/evidence/perf-coverage-counters)
measured `98a846e7` before that change. It used a separate runner per
workload and one worker for the report comparison.

## Four warmed pairs

Both workloads ran in GitHub Actions job `163605373315` on one two-core
Intel Xeon 6975P-C runner. Both arms used two workers, the same executable,
the same test inputs and the Vite loader. Only the covered arm wrote run
units. Each arm had its own cache, warmed by one complete invocation.
Duration history was reset before every invocation. Profiles were off.
The order was off/on, on/off, on/off, off/on.

| Suite | Files | Tests | Mean off (s) | Mean on (s) | Mean paired cost | Cost from summed times |
|---|---:|---:|---:|---:|---:|---:|
| web shard 1/3 | 205 | 2,675 | 49.5125 | 51.4825 | 4.02% | 3.98% |
| design system | 134 | 1,790 | 22.8225 | 24.1125 | 5.65% | 5.65% |

The paired cost is the arithmetic mean of `100 × (on / off − 1)` for each
round. The last column uses the ratio of sums. The table below includes all
four measured pairs. The [raw sample summary](profile.json) also includes
both warmups, pre-run load, process CPU time, maximum RSS and exit status.

| Suite | Pair | Off (s) | On (s) | Cost | Off CPU (s) | On CPU (s) | Off peak (MiB) | On peak (MiB) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| web shard 1/3 | 1 | 48.41 | 51.08 | 5.52% | 94.35 | 98.82 | 1229.1 | 1267.7 |
| web shard 1/3 | 2 | 48.64 | 50.81 | 4.46% | 94.89 | 98.41 | 1242.9 | 1302.4 |
| web shard 1/3 | 3 | 49.25 | 51.40 | 4.37% | 96.05 | 99.62 | 1269.2 | 1287.4 |
| web shard 1/3 | 4 | 51.75 | 52.64 | 1.72% | 96.60 | 101.92 | 1288.2 | 1268.5 |
| design system | 1 | 22.78 | 24.01 | 5.40% | 44.15 | 46.24 | 1424.4 | 1423.7 |
| design system | 2 | 22.80 | 23.95 | 5.04% | 44.13 | 46.18 | 1409.5 | 1471.0 |
| design system | 3 | 23.00 | 24.39 | 6.04% | 44.52 | 46.88 | 1467.1 | 1432.9 |
| design system | 4 | 22.71 | 24.10 | 6.12% | 43.95 | 46.32 | 1505.7 | 1556.4 |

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
| web shard 1/3 | V8 precise | 208 | 208 | 59,129 | 23,993 |
| web shard 1/3 | source counters | 0 | 208 | 58,661 | 55,756 |
| design system | V8 precise | 134 | 134 | 1,869 | 656 |
| design system | source counters | 2 | 134 | 1,998 | 1,288 |

The remaining inspector reads come from the fallback for scripts with no
counter plan. One test file can have multiple flushes after a retry. The
Linux jobs used internal counters and GNU `time`. They did not gather macOS
native stack samples. No profiled timings enter the four pairs.

## Reader compatibility

A separate job per suite ran the pinned release, the candidate twice and the
pinned release again, each with two workers. The consumer checked all four
units and generated the reports. Each arm had the same ordered test names
within each file, outcomes, test-file bytes, task positions and normalized
Vite manifests. For an uncovered transform, normalization accepts a root path
and the equivalent file URL for the output filename. Source content and
mappings must agree. All statement, function and branch map entries matched.

| Suite | Source files | Statements | Functions | Branch arms | Different counts, first pair | Different counts, second pair |
|---|---:|---:|---:|---:|---:|---:|
| web shard 1/3 | 962 | 31,393 | 13,792 | 13,723 | 782 | 753 |
| design system | 241 | 8,833 | 4,607 | 3,596 | 674 | 654 |

Counts differ at some sites. A statement probe can show a skipped
statement where a wider V8 range has hits. Conversely a V8 zero range can
extend beyond a skipped conditional `await` into executed statements. The
two repetitions also expose varying invocation counts in tests using timers
and randomness. The private comparison retains every count change and the
raw flushes. Only the web shard was selected here, so the web report is
intentionally partial. The design system report covers the complete package.

## Changes to hit status

Each cell below counts a change between zero and positive. Each pair uses
the pinned V8 control first in the comparison, regardless of execution
order. The last two columns compare repetitions of the same collector.
Numbers in each cell are losses followed by gains.

| Suite | Pair 1 | Pair 2 | V8 repeats | Counter repeats |
|---|---:|---:|---:|---:|
| web shard 1/3 | 23 / 3 | 25 / 8 | 5 / 0 | 2 / 0 |
| design system | 13 / 0 | 13 / 0 | 0 / 0 | 0 / 0 |

Across the two pairs, 875 distinct web counters and 806 design counters
changed. The private audit reconciled each count to its contributing test
files and UTF-16 ranges. The same 23 web and 13 design locations lost hits
in both pairs. The controls included default expressions when the caller
supplied a value, or code past an early return, throw or loop continuation.
Three web statements gained hits in both pairs. They followed skipped
conditional awaits. One statement ran 24 times and the other two each ran
once. The remaining two losses and five gains occurred in one pair and
varied between runs of the same collector.

## Per-file selection across both builds

The test selector queried 72,666 distinct mapped starts per invocation,
including locations where the report count did not change. A membership
means that the selector returned a test file for a source location. The
table combines two pairs on `f12c6a1a` with two workers and two earlier
pairs on `98a846e7` with one worker. It counts each location and file
once. A change is consistent if all four pairs changed in that direction.

| Suite | Consistently gained | Consistently lost | Changed in some pairs or changed direction | Total changed |
|---|---:|---:|---:|---:|
| web shard 1/3 | 169 | 144 | 3,770 | 4,083 |
| design system | 183 | 146 | 2,879 | 3,208 |

Of the 352 consistent gains, 338 had positive function entries missing from
the V8 flush and 14 followed skipped awaits. The 290 consistent losses were
217 guarded paths, 71 defaults and two optional suffixes. None of the 28
overcredited file and offset pairs found in an earlier optional-chain
experiment remained positive.

The other 6,649 changes varied across pairs. In 3,760 of them, a two-worker
comparison recorded a module initialization during that file only on the
side with a hit. The first import on a reused worker can move between test
files. Other examples include calls missing from individual V8 flushes,
callbacks invoked by retained listeners and branches driven by real timers.
The `crosscheck` section of [profile.json](profile.json) gives the full
breakdown. It assigns each changed membership to one category, giving
module initialization priority over a missing V8 range. The private
records retain both explanations where applicable.

The audit includes test-selector results, both raw report formats and each
change joined to the contributing test files. They stay with the private
workload. Source locations shared by multiple nodes still use the reader's
own merge rules. This comparison covers the recorded inventory only.

## Source and raw evidence

- Runner source `f12c6a1a845e6d989036b7f378f074519606bd9e`, build ID `155230013ce214b5`.
- Linux x64 candidate SHA-256 `d2a62f25922d4af10dce88ab9e554cadcfab29f6c1fae0d4e7b983558ff4b328`.
- Linux x64 control SHA-256 `f9e992fc8421d2487176dddb9e9c7e9a02ac1dd4be911e5ecdf88ec89f9194c9`.
- Rust 1.100.1, V8 158.0.0 and DOM `e19212b38d581744b1e2a7038494bcf3a8544b12`.
  The release used [the pinned Linux SDK](../../../scripts/v8-linux-sdk.json).
- [Native build 52848038207](https://github.com/stanlrt/turbo-test/actions/runs/52848038207)
  compiled that commit in a clean target directory. A second checkout of
  the same commit computed the build ID during Clippy in run `52848044104`.
  Every candidate unit had that ID and the native artifact digest.
- Workload and benchmark revisions, inventory hashes and resources are in
  [profile.json](profile.json). Private J-OS Actions run `52850115710`
  holds `measure-web` and `measure-design`. Run `52850126369` holds
  `probe-web` and `probe-design`. Run `52850121387` holds
  `compare-web` and `compare-design`. Run `52851482201` holds
  `locations` with per-file lookups. Retention is 30 days. These archives
  contain application data and remain private.

These results cover this source, graph, cache policy and test inventory only.
A native dependency that starts the fallback early can add more cost. See
[collection and source-position limits](../../JOS-COVERAGE.md).
