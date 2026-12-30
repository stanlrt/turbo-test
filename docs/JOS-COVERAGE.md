# Per-file coverage for J-OS

Set `TURBO_JOS_RUN` to the output directory for a single run. The runner writes a
`jos-test-run/2` unit. Its consumer checks the unit and generates coverage reports.
Each worker flushes coverage after each test file, even when the worker keeps its
isolate. A retry on a fresh isolate has its own flush.

## Collection

With `TURBO_VITE_MODULES=1`, the runner parses each eligible Vite transform with
Oxc and inserts increments into a private copy of its JavaScript. The bytecode
cache can store these instructions. The plan contains the original transform,
the probes and the positions where text was inserted. Workers share that plan.

Each isolate binds its own counter array through a lexical parameter of an outer
factory. Re-evaluating the same module reuses the array, including when V8 assigns
a new script ID. Both retained and newly created functions contribute to the same
module count. Flushing copies the counts into the file's ranges and resets them.
The wire format uses unsigned 32-bit counts. The runner saturates larger values.

The unit identifies this collection mode as `v8-counters`. A native app import or
a transform the parser cannot handle starts V8 precise coverage before compilation.
This fallback profiles the whole isolate for the rest of its lifetime. Only scripts
without source counters contribute inspector data. A missing or unreadable inspector
response fails the run and prevents publication of `DONE`.

Runs without the Vite loader and runs with the ordinary V8 coverage collector active
keep `v8-raw`. The built-in coverage reporter and its threshold rules are separate
from the run unit.

## How to read a range

`sources/<sha>.js` holds the original transformed JavaScript. The map, digest and
wrapper lengths describe those exact bytes. Offsets in each flush count UTF-16 code
units from the start of the original wrapper. The narrowest containing range wins.
Equal counts can share a parent range. A skipped child of a hit parent needs its
own zero range.

Statements count entry. Functions count entry into the body. A generator that was
created but never advanced, or a function that threw while binding a parameter,
can therefore have zero body entries. An initializer, a computed method key and
a call to the method have independent execution counts.

For an `if` without an explicit `else`, the reader subtracts the then count
from the count at the `if` keyword. A condition that throws or never resumes
completes neither branch. The runner counts false outcomes directly.

The reader samples a then arm one code unit inside it. For `if (a) if (b()) ...`
this lands on the second letter of the inner `if`. For `if (a) {if (b()) ...}`
it lands on the first letter. In the latter case, the two samples share one
offset. A function declaration immediately after a brace can cause the same
overlap. For a bare `;` the sample can fall on the following statement.

At flush time the runner works from the inside out. It adds the smaller of
the actual then count and the count at the shared offset to the false count.
That sum is the value at the first code unit of `if`. If `b()` throws, the
outer `if` and its taken arm can both read zero. Repeated calls to a retained
function at the sampled offset can also reduce the inferred false count.
The subtraction cannot invent a false outcome.

An optional chain has a range for each suffix that can be skipped. The runner
evaluates the base once and keeps the member reference intact for method calls
and `delete`. In `obj.method?.(x)` and `obj?.method(x)`, the probe runs with
the first argument. An empty argument list uses a private empty iterable.
Skipped keys and arguments thus stay at zero even when the enclosing
statement runs. If a getter throws before argument evaluation, the call
suffix reads zero.

The result can differ from a V8 block count. For example, an exception in a
called function can skip a return statement inside a block that V8 marked as
executed. The statement counter then records zero. Source locations shared by
several generated nodes still follow the consumer's mapping and merge rules.

## Source positions

Probe text has no line breaks. The runner subtracts inserted UTF-16 lengths
before resolving native call sites and before exposing V8 stack frames to
`Error.prepareStackTrace`. The stack formatter, test locations and inline snapshot
writer then use the original Vite coordinates. The test isolate also restores the
original text of instrumented functions for `Function.prototype.toString`.

Native stack frames identify scripts by ID. If a JavaScript call site supplies
only a filename, the runner uses the most recent transform for that name. Two
different transforms with the same name in one isolate can be ambiguous.

V8 can include the text of an expression in an exception message. A probe in
that expression can change the wording even when the reported line and column
are the same. For example, an error while destructuring `props?.foo` or calling
`api?.client.load()` can quote the inserted helper. Computed or private method
access, `api?.load?.()` with a non-callable method and a spread of a non-iterable
value can also expose probe text. The runner passes through the message V8
generates. Check snapshots that match the exact text of such exceptions.

The [measurement notes](evidence/perf-coverage-counters/README.md) describe the
workloads, checks and limitations of the recorded comparison.
