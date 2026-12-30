//! A Vite transform is shared across workers. Its counter layout and inverse column map
//! are immutable too. Only the backing store holding the counts belongs to an isolate.
use super::probes::{self, Decision, Probe, Probes};
use crate::vite_host::{CODE_DEFINITION, CODE_SUFFIX};
use std::cmp::Reverse;
use std::io::Write;

pub(crate) struct Plan {
    pub source: String,
    pub prefix: usize,
    pub slots: usize,
    lines: Vec<u32>,
    decisions: Vec<Decision>,
    shifts: Vec<Shift>,
    functions: Vec<Function>,
}

struct Shift {
    end_byte: u32,
    line: u32,
    column: u32,
    added_on_line: u32,
    added: u32,
}

struct Function {
    name: String,
    ranges: Vec<Range>,
}

#[derive(Clone, Copy)]
struct Range {
    start: u32,
    end: u32,
    slot: usize,
    parent: usize,
}

/// Both readers use the smallest containing UTF-16 range. Translate every boundary
/// once, before the module goes into the shared cache.
struct Coordinates {
    extra: Vec<(u32, u32)>,
    lines: Vec<u32>,
}

impl Coordinates {
    fn new(code: &str) -> Self {
        let mut extra = vec![(0, 0)];
        let mut lines = vec![0];
        let mut offset = 0;
        let mut cr = false;
        for (at, ch) in code.char_indices() {
            offset += ch.len_utf16() as u32;
            if !ch.is_ascii() {
                let end = (at + ch.len_utf8()) as u32;
                extra.push((end, end - offset));
            }
            if ch == '\n' && cr {
                *lines.last_mut().unwrap() = offset;
            } else if matches!(ch, '\r' | '\n' | '\u{2028}' | '\u{2029}') {
                lines.push(offset);
            }
            cr = ch == '\r';
        }
        Self { extra, lines }
    }

    fn utf16(&self, byte: u32) -> u32 {
        let i = self.extra.partition_point(|&(end, _)| end <= byte);
        byte - self.extra[i - 1].1
    }

    fn line_column(&self, byte: u32) -> (u32, u32) {
        let offset = self.utf16(byte);
        let line = self.lines.partition_point(|&start| start <= offset);
        (line as u32, offset - self.lines[line - 1] + 1)
    }

    fn ranges(&self, probes: &mut Probes) -> Vec<Function> {
        let mut ordered: Vec<_> = probes
            .slots
            .iter()
            .enumerate()
            .map(|(slot, probe)| self.range(slot, probe))
            .collect();
        ordered.sort_unstable_by_key(|r| (r.start, Reverse(r.end), r.slot));
        self.link_decisions(probes, &ordered);
        let mut functions: Vec<Function> = Vec::new();
        let mut stack: Vec<(Range, usize)> = Vec::new();
        for mut range in ordered {
            while stack
                .last()
                .is_some_and(|(parent, _)| parent.end <= range.start)
            {
                stack.pop();
            }
            let (parent, outer) = stack.last().copied().unwrap_or((range, 0));
            range.parent = parent.slot;
            let index = match probes.slots[range.slot].function.take() {
                Some(name) => {
                    functions.push(Function {
                        name,
                        ranges: Vec::new(),
                    });
                    functions.len() - 1
                }
                None => outer,
            };
            functions[index].ranges.push(range);
            stack.push((range, index));
        }
        functions
    }

    /// Both kinds of then arm are sampled one UTF-16 unit inside. That
    /// can land on a nested decision, a function or even the statement
    /// after an empty arm. Look up the innermost range at that position.
    fn link_decisions(&self, probes: &mut Probes, ordered: &[Range]) {
        // A sample can depend only on a later decision in traversal order.
        probes.decisions.reverse();
        for decision in &mut probes.decisions {
            let arm = probes.slots[decision.then].span;
            let at = CODE_DEFINITION.len() as u32 + self.utf16(arm.start) + 1;
            let end = ordered.partition_point(|r| r.start <= at);
            if let Some(r) = ordered[..end].iter().rev().find(|r| at < r.end) {
                decision.sample = r.slot;
            }
        }
    }

    fn range(&self, slot: usize, probe: &Probe) -> Range {
        let prefix = CODE_DEFINITION.len() as u32;
        let mut start = prefix + self.utf16(probe.span.start);
        let mut end = prefix + self.utf16(probe.span.end);
        if slot == 0 {
            start = 0;
            end += CODE_SUFFIX.len() as u32;
        }
        Range {
            start,
            end,
            slot,
            parent: 0,
        }
    }
}

impl Plan {
    /// The script evaluates to a factory. Its parameter is the private counter array.
    /// Calling the factory returns the original async wrapper with its usual parameters.
    pub fn build(code: &str) -> Option<(String, Self)> {
        let mut probes = probes::collect(code)?;
        let coords = Coordinates::new(code);
        let mut wrapped =
            CODE_DEFINITION.replacen("async ", &format!("{}=>async ", probes.name), 1);
        let prefix = wrapped.len();
        let shifts = apply(&mut wrapped, code, &coords, &probes);
        let plan = Self {
            source: code.to_owned(),
            prefix,
            slots: probes.slots.len(),
            shifts,
            functions: coords.ranges(&mut probes),
            decisions: probes.decisions,
            lines: coords.lines,
        };
        Some((wrapped, plan))
    }

    /// V8's ScriptOrigin already subtracts the wrapper from first-line columns.
    /// getPosition(), in contrast, is absolute and includes the outer factory.
    pub fn corrections(&self, line: u32, column: u32) -> (u32, u32) {
        let i = self
            .shifts
            .partition_point(|s| (s.line, s.column) <= (line, column));
        let prefix = (self.prefix - CODE_DEFINITION.len()) as u32;
        let Some(shift) = i.checked_sub(1).map(|i| &self.shifts[i]) else {
            return (0, prefix);
        };
        let delta = if shift.line == line {
            shift.added_on_line
        } else {
            0
        };
        (delta, prefix + shift.added)
    }

    /// A native import and a Vite transform can have the same filename.
    /// Check that the corrected absolute position also belongs to this line.
    pub fn matches_position(&self, line: u32, column: u32, position: u32) -> bool {
        let Some(start) = line.checked_sub(1).and_then(|i| self.lines.get(i as usize)) else {
            return false;
        };
        u64::from(*start) + CODE_DEFINITION.len() as u64 + u64::from(column)
            == u64::from(position) + 1
    }

    /// V8 returns precisely the text between the function's original delimiters.
    /// Recover those delimiters in the unmodified transform, without interpreting
    /// user strings or comments that might look like a counter.
    pub fn original_function(&self, script: &str, text: &str) -> Option<&str> {
        let start = script.get(self.prefix..)?.find(text)?;
        let original = |at: usize| {
            let count = self.shifts.partition_point(|s| s.end_byte as usize <= at);
            let added = count.checked_sub(1).map_or(0, |i| self.shifts[i].added);
            at.checked_sub(added as usize)
        };
        self.source
            .get(original(start)?..original(start + text.len())?)
    }

    pub fn write_functions(&self, out: &mut Vec<u8>, counts: &mut [u32]) {
        // The consumer derives implicit else = whole - then. Each total
        // starts as the directly measured false count for this flush.
        // A shared offset can undercount a taken arm. Conversely, calls
        // to a retained function must never invent entries into its arm.
        for d in &self.decisions {
            let taken = counts[d.then].min(counts[d.sample]);
            counts[d.total] = counts[d.total].saturating_add(taken);
        }
        out.push(b'[');
        for function in &self.functions {
            let root = function.ranges[0];
            if root.slot != 0 && function.inactive(counts) {
                continue;
            }
            if root.slot != 0 {
                out.push(b',');
            }
            function.write(out, counts);
        }
        out.push(b']');
    }
}

fn apply(wrapped: &mut String, code: &str, coords: &Coordinates, probes: &Probes) -> Vec<Shift> {
    let mut shifts = Vec::with_capacity(probes.edits.len());
    let (mut before, mut previous, mut added, mut added_on_line) = (0, 0, 0, 0);
    for edit in probes.ordered_edits() {
        let (line, column) = coords.line_column(edit.at);
        if line != previous {
            added_on_line = 0;
        }
        // Probe text is ASCII, with no line terminators.
        added_on_line += edit.text.len() as u32;
        added += edit.text.len() as u32;
        shifts.push(Shift {
            end_byte: edit.at + added,
            line,
            column: column + added_on_line,
            added_on_line,
            added,
        });
        wrapped.push_str(&code[before..edit.at as usize]);
        wrapped.push_str(&edit.text);
        before = edit.at as usize;
        previous = line;
    }
    wrapped.push_str(&code[before..]);
    wrapped.push_str(CODE_SUFFIX);
    shifts
}

impl Function {
    fn inactive(&self, counts: &[u32]) -> bool {
        counts[self.ranges[0].parent] == 0 && self.ranges.iter().all(|r| counts[r.slot] == 0)
    }

    fn write(&self, out: &mut Vec<u8>, counts: &[u32]) {
        out.extend_from_slice(br#"{"functionName":"#);
        super::push_json_str(out, &self.name);
        out.extend_from_slice(br#","isBlockCoverage":true,"ranges":["#);
        self.ranges[0].write(out, counts);
        for range in &self.ranges[1..] {
            if counts[range.slot] != counts[range.parent] {
                out.push(b',');
                range.write(out, counts);
            }
        }
        out.extend_from_slice(b"]}");
    }
}

impl Range {
    fn write(&self, out: &mut Vec<u8>, counts: &[u32]) {
        write!(
            out,
            r#"{{"startOffset":{},"endOffset":{},"count":{}}}"#,
            self.start, self.end, counts[self.slot]
        )
        .unwrap();
    }
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
