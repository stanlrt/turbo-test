//! Stateful zlib handles behind the runtime's streaming zlib classes (turbo-test#404).
//!
//! `src/node_zlib.js` opens one handle per stream with `__ttZlibOpen(mode, level, params)` (Node's
//! `zlib.constants` modes DEFLATE..UNZIP), feeds every chunk through
//! `__ttZlibWrite(id, bytes, flush)` (Node's Z_NO_FLUSH, Z_SYNC_FLUSH, Z_FINISH ...) and
//! gets back the bytes that chunk produced, so compression state carries across chunks as
//! in Node. A write with an output size gives that much and keeps the rest of its input, which
//! `__ttZlibRead(id, size)` goes on with: a reader that stops early has not paid for the whole.
//! An error and `__ttZlibClose(id)` drop the handle; one that is finished stays, since another
//! end or, for Gunzip, another member can follow.
//!
//! Deflate and raw deflate run on zlib-rs, a port of zlib with its window sizes, memory levels,
//! strategies and preset dictionaries. Its match finder is zlib-ng's, so compressed bytes differ
//! from Node's zlib while decoding either way round works. Gzip frames
//! a raw deflate body itself with Node's header (XFL by level, the platform OS byte) and its
//! CRC-32 / ISIZE trailer; Gunzip parses members incrementally, as zlib does, and stops at
//! a zero byte after a member. Unzip picks gzip or zlib from the
//! first two bytes. Errors carry Node's codes: malformed input is Z_DATA_ERROR (-3), input
//! that ends early is Z_BUF_ERROR (-5) "unexpected end of file".
//!
//! The Brotli modes (BROTLI_DECODE = 8, BROTLI_ENCODE = 9) are handles of the same table,
//! opened with Node's init params; their codecs live in `src/brotli_stream.rs`.
//! The Zstd modes (ZSTD_COMPRESS = 10, ZSTD_DECOMPRESS = 11) are opened by
//! `src/zstd_stream.rs`.
//!
//! `__ttZlibLimit(id, bytes)` sets Node's `maxOutputLength` on a handle (the one-shot helpers
//! do): a write that would produce more fails while decoding, before the output is allocated.

use crate::brotli_stream::{BROTLI_DECODE, BROTLI_ENCODE};
use flate2::Crc;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use zlib_rs::{
    Deflate, DeflateConfig, DeflateFlush, Inflate, InflateError, InflateFlush, Method, Status,
    Strategy,
};

pub const DEFLATE: u32 = 1;
pub const INFLATE: u32 = 2;
pub const GZIP: u32 = 3;
pub const GUNZIP: u32 = 4;
pub const DEFLATERAW: u32 = 5;
pub const INFLATERAW: u32 = 6;
pub const UNZIP: u32 = 7;
pub const NO_FLUSH: u32 = 0;
pub const PARTIAL_FLUSH: u32 = 1;
pub const SYNC_FLUSH: u32 = 2;
pub const FULL_FLUSH: u32 = 3;
pub const FINISH: u32 = 4;
pub const BLOCK: u32 = 5;

#[derive(Debug, PartialEq)]
pub enum ZlibError {
    /// Malformed input (Node's Z_DATA_ERROR), with zlib's message.
    Data(&'static str),
    /// The input ended inside a stream (Node's Z_BUF_ERROR).
    Truncated,
    /// The stream was made with a preset dictionary, and none or another one was given.
    Dictionary(&'static str),
    /// A write to a handle that failed or was closed.
    Closed,
    /// An error with its own message: a Brotli decoder's (with libbrotli's errno), or an
    /// output that does not fit.
    Library {
        message: &'static str,
        code: String,
        errno: Option<i32>,
    },
    /// Params the codec does not take (Node's failed handle init).
    Init,
    /// A mode that is not one of Node's zlib / Brotli modes.
    Mode,
    /// Bytes after the end of the stream, which `rejectGarbageAfterEnd` does not allow.
    TrailingJunk,
}

impl ZlibError {
    /// Node's message, `code` and `errno` for this error.
    pub fn node(&self) -> (&'static str, String, Option<i32>) {
        let (message, code, errno) = match self {
            ZlibError::Data(message) => (*message, "Z_DATA_ERROR", Some(-3)),
            ZlibError::Truncated => ("unexpected end of file", "Z_BUF_ERROR", Some(-5)),
            ZlibError::Dictionary(message) => (*message, "Z_NEED_DICT", Some(2)),
            ZlibError::Closed => ("zlib binding closed", "ERR_ZLIB_BINDING_CLOSED", None),
            ZlibError::Library {
                message,
                code,
                errno,
            } => return (message, code.clone(), *errno),
            ZlibError::Init => (
                "Initialization failed",
                "ERR_ZLIB_INITIALIZATION_FAILED",
                None,
            ),
            ZlibError::Mode => ("invalid zlib mode", "ERR_INVALID_ARG_VALUE", None),
            ZlibError::TrailingJunk => (
                "Trailing junk found after the end of the compressed stream",
                "ERR_TRAILING_JUNK_AFTER_STREAM_END",
                None,
            ),
        };
        (message, code.to_string(), errno)
    }
}

pub(crate) type Result<T> = std::result::Result<T, ZlibError>;

const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

/// The init param key of Node's `rejectGarbageAfterEnd`: with a value other than 0 a byte after the
/// end of the stream is an error. With `ONE_MEMBER`, as in Node 24, another gzip member is one too;
/// with `MANY_MEMBERS`, as in Node 22, it is read.
pub const REJECT_GARBAGE_AFTER_END: u32 = 1 << 16;
pub const ONE_MEMBER: u32 = 1;
pub const MANY_MEMBERS: u32 = 2;
/// The init param keys of zlib's own settings. A window of 0 bits is the default one: 15, or for
/// Inflate the size the stream's header names.
pub const WINDOW_BITS: u32 = REJECT_GARBAGE_AFTER_END + 1;
pub const MEM_LEVEL: u32 = REJECT_GARBAGE_AFTER_END + 2;
pub const STRATEGY: u32 = REJECT_GARBAGE_AFTER_END + 3;
const MAX_WINDOW_BITS: u8 = 15;
#[cfg(target_os = "macos")]
const GZIP_OS: u8 = 19;
#[cfg(not(target_os = "macos"))]
const GZIP_OS: u8 = 3;

/// What a zlib handle is opened with.
#[derive(Default)]
struct Settings {
    level: i32,
    window_bits: u8,
    mem_level: i32,
    strategy: Strategy,
    dictionary: Vec<u8>,
    single: bool,
}

/// The value of init param `key`, or `default`.
fn param(params: &[(u32, u32)], key: u32, default: u32) -> u32 {
    let found = params.iter().find(|(name, _)| *name == key);
    found.map_or(default, |(_, value)| *value)
}

/// Init param `key` as a number of `range`.
fn param_in(
    params: &[(u32, u32)],
    key: u32,
    default: u32,
    range: std::ops::RangeInclusive<u32>,
) -> Result<i32> {
    let value = param(params, key, default);
    if value != default && !range.contains(&value) {
        return Err(ZlibError::Init);
    }
    Ok(value as i32)
}

impl Settings {
    fn new(level: u32, params: &[(u32, u32)], dictionary: Vec<u8>) -> Result<Self> {
        let strategy = param_in(params, STRATEGY, 0, 0..=4)?;
        Ok(Settings {
            level: level.min(9) as i32,
            window_bits: param_in(params, WINDOW_BITS, 0, 8..=u32::from(MAX_WINDOW_BITS))? as u8,
            mem_level: param_in(params, MEM_LEVEL, 8, 1..=9)?,
            strategy: Strategy::try_from(strategy).map_err(|_| ZlibError::Init)?,
            dictionary,
            single: param(params, REJECT_GARBAGE_AFTER_END, 0) == ONE_MEMBER,
        })
    }

    fn window(&self) -> u8 {
        match self.window_bits {
            0 => MAX_WINDOW_BITS,
            bits => bits,
        }
    }

    /// A compressor of zlib-wrapped data.
    fn deflate(&self) -> Result<Deflate> {
        self.primed(i32::from(self.window()))
    }

    /// A compressor of raw data. As in Node, it has no window of 8 bits and takes 9.
    fn deflate_raw(&self) -> Result<Deflate> {
        self.primed(-i32::from(self.window().max(9)))
    }

    fn primed(&self, window_bits: i32) -> Result<Deflate> {
        let mut body = self.compressor(window_bits);
        if !self.dictionary.is_empty() {
            let set = body.set_dictionary(&self.dictionary);
            set.map_err(|_| ZlibError::Data("Failed to set dictionary"))?;
        }
        Ok(body)
    }

    /// A compressor of raw data that knows of nothing before it.
    fn fresh(&self) -> Deflate {
        self.compressor(-i32::from(self.window().max(9)))
    }

    /// `window_bits` are negative for raw data, as zlib takes them.
    fn compressor(&self, window_bits: i32) -> Deflate {
        Deflate::new_with_config(DeflateConfig {
            level: self.level,
            method: Method::Deflated,
            window_bits,
            mem_level: self.mem_level,
            strategy: self.strategy,
        })
    }
}

/// A decompressor over zlib-wrapped or raw deflate data.
struct Inflater {
    body: Inflate,
    dictionary: Vec<u8>,
    ended: bool,
}

/// What a compressor has to know of its input for the bytes after the body.
enum Sum {
    /// Raw data: nothing.
    None,
    Gzip(Crc),
    /// The body writes zlib's checksum itself, until `set_level` puts a raw body in its place.
    Zlib {
        adler: u32,
        ours: bool,
    },
}

impl Sum {
    fn update(&mut self, input: &[u8]) {
        match self {
            Sum::None => {}
            Sum::Gzip(crc) => crc.update(input),
            Sum::Zlib { adler, .. } => *adler = zlib_rs::adler32::adler32(*adler, input),
        }
    }

    fn trailer(&self) -> Vec<u8> {
        match self {
            Sum::Gzip(crc) => [crc.sum().to_le_bytes(), crc.amount().to_le_bytes()].concat(),
            Sum::Zlib { adler, ours: true } => adler.to_be_bytes().to_vec(),
            _ => Vec::new(),
        }
    }
}

/// A compressor: gzip's header (until written), the body, and what is left of the trailer once the
/// body has ended.
struct Packer {
    header: Option<[u8; 10]>,
    body: Deflate,
    sum: Sum,
    trailer: Option<Vec<u8>>,
    settings: Settings,
}

enum Member {
    Header(Vec<u8>),
    Body,
    Trailer(Vec<u8>),
    Done,
    /// Past a zero byte after a member, where Node reads no more.
    Padding,
}

/// A gzip decompressor walking member header, body and trailer as bytes arrive.
struct GzipIn {
    member: Member,
    body: Inflate,
    crc: Crc,
    window: u8,
    /// Whether the first member is the whole stream.
    single: bool,
    /// The body stopped at a full output, so there can be more without input.
    paused: bool,
}

/// A codec of a compression library behind a handle of the same table.
pub(crate) trait LibraryCodec {
    /// Takes `input` up to what it has read of it; false when `out` was full before the write
    /// was over.
    fn write(&mut self, input: &mut &[u8], flush: u32, out: &mut Vec<u8>) -> Result<bool>;
}

enum Codec {
    Pack(Packer),
    Inflate(Inflater),
    Gunzip(GzipIn),
    Unzip(Vec<u8>, Settings),
    Library(Box<dyn LibraryCodec>),
}

thread_local! {
    /// The output bytes the running write may still produce.
    static ROOM: Cell<usize> = const { Cell::new(usize::MAX) };
    /// The output size at which the running write pauses.
    static SIZE: Cell<usize> = const { Cell::new(usize::MAX) };
}

/// The bytes that `out` can take before the running write pauses.
pub(crate) fn space(out: &[u8]) -> usize {
    SIZE.get().saturating_sub(out.len())
}

fn output_error(message: &'static str, code: &str) -> ZlibError {
    ZlibError::Library {
        message,
        code: code.into(),
        errno: None,
    }
}

/// Fails once `out` holds more than the running write may produce.
pub(crate) fn check_room(out: &[u8]) -> Result<()> {
    if out.len() > ROOM.get() {
        let message = "Output exceeds maxOutputLength";
        return Err(output_error(message, "ERR_BUFFER_TOO_LARGE"));
    }
    Ok(())
}

/// Makes room in a full `out`, never for more than one byte past the limit or for more than its
/// size.
pub(crate) fn grow(out: &mut Vec<u8>) -> Result<()> {
    check_room(out)?;
    if out.len() == out.capacity() {
        let past = (ROOM.get() - out.len()).saturating_add(1);
        let more = out.capacity().max(256).min(past).min(space(out));
        let failed = output_error("Memory allocation failed", "ERR_MEMORY_ALLOCATION_FAILED");
        out.try_reserve_exact(more).map_err(|_| failed)?;
    }
    Ok(())
}

fn compress_flush(flush: u32) -> DeflateFlush {
    match flush {
        PARTIAL_FLUSH => DeflateFlush::PartialFlush,
        SYNC_FLUSH => DeflateFlush::SyncFlush,
        FULL_FLUSH => DeflateFlush::FullFlush,
        FINISH => DeflateFlush::Finish,
        BLOCK => DeflateFlush::Block,
        _ => DeflateFlush::NoFlush,
    }
}

/// Whether a (de)compression round leaves nothing to do: all input taken with output room
/// to spare (so any flush is complete), or no progress at all.
fn settled(input: &[u8], out: &[u8], room: usize, progressed: bool) -> bool {
    (input.is_empty() && out.len() < room) || !progressed
}

/// Compresses all of `input`, then the flush, appending to `out`; false when `out` is full first.
fn compress(
    c: &mut Deflate,
    input: &mut &[u8],
    flush: DeflateFlush,
    out: &mut Vec<u8>,
) -> Result<bool> {
    while space(out) > 0 {
        grow(out)?;
        let (taken, made) = (c.total_in(), c.total_out());
        let status = c.compress_uninit(input, out.spare_capacity_mut(), flush);
        let written = (c.total_out() - made) as usize;
        // SAFETY: the compressor initialised the `written` bytes after the old length.
        unsafe { out.set_len(out.len() + written) };
        let status = status.map_err(|error| ZlibError::Data(error.as_str()))?;
        *input = &input[(c.total_in() - taken) as usize..];
        let progressed = c.total_in() > taken || written > 0;
        if status == Status::StreamEnd || settled(input, out, out.capacity(), progressed) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Gives a stream that asks for its preset dictionary `dictionary`.
fn supply_dictionary(d: &mut Inflate, dictionary: &[u8]) -> Result<Status> {
    if dictionary.is_empty() {
        return Err(ZlibError::Dictionary("Missing dictionary"));
    }
    match d.set_dictionary(dictionary) {
        Ok(_) => Ok(Status::Ok),
        Err(_) => Err(ZlibError::Dictionary("Bad dictionary")),
    }
}

fn inflate_status(
    d: &mut Inflate,
    status: std::result::Result<Status, InflateError>,
    dictionary: &[u8],
) -> Result<Status> {
    match status {
        Ok(status) => Ok(status),
        Err(InflateError::NeedDict { .. }) => supply_dictionary(d, dictionary),
        Err(error) => Err(ZlibError::Data(
            d.error_message().unwrap_or_else(|| error.as_str()),
        )),
    }
}

/// Where a decompression stopped.
enum Stop {
    /// `out` is full.
    Full,
    /// The input is used up.
    Input,
    /// The deflate stream has ended, and `input` is what follows it.
    End,
}

fn inflate(
    d: &mut Inflate,
    dictionary: &[u8],
    input: &mut &[u8],
    out: &mut Vec<u8>,
) -> Result<Stop> {
    while space(out) > 0 {
        grow(out)?;
        let (taken, made) = (d.total_in(), d.total_out());
        let status = d.decompress_uninit(input, out.spare_capacity_mut(), InflateFlush::NoFlush);
        let written = (d.total_out() - made) as usize;
        // SAFETY: the decompressor initialised the `written` bytes after the old length.
        unsafe { out.set_len(out.len() + written) };
        *input = &input[(d.total_in() - taken) as usize..];
        if inflate_status(d, status, dictionary)? == Status::StreamEnd {
            return Ok(Stop::End);
        }
        let progressed = d.total_in() > taken || written > 0;
        if settled(input, out, out.capacity(), progressed) {
            return Ok(Stop::Input);
        }
    }
    Ok(Stop::Full)
}

impl Inflater {
    /// A decompressor of zlib-wrapped data, which learns of its dictionary from the header.
    fn new(settings: Settings) -> Self {
        Inflater {
            body: Inflate::new(true, settings.window_bits),
            dictionary: settings.dictionary,
            ended: false,
        }
    }

    /// A decompressor of raw data, which starts with its dictionary. zlib-rs always keeps 32 KiB of
    /// history, so it also reads data of a larger window than asked, where Node reports an error.
    fn raw(settings: &Settings) -> Result<Self> {
        let mut body = Inflate::new(false, settings.window());
        if !settings.dictionary.is_empty() {
            let set = body.set_dictionary(&settings.dictionary);
            set.map_err(|_| ZlibError::Data("Failed to set dictionary"))?;
        }
        Ok(Inflater {
            body,
            dictionary: Vec::new(),
            ended: false,
        })
    }

    /// Bytes after the end of the stream stay in `input`.
    fn write(&mut self, input: &mut &[u8], finish: bool, out: &mut Vec<u8>) -> Result<bool> {
        if !self.ended {
            match inflate(&mut self.body, &self.dictionary, input, out)? {
                Stop::Full => return Ok(false),
                Stop::Input => {}
                Stop::End => self.ended = true,
            }
        }
        if finish && !self.ended {
            return Err(ZlibError::Truncated);
        }
        Ok(true)
    }
}

/// Input for a compressor that is finished: zlib reports it, and Node passes that on at an end only.
fn finished(input: &mut &[u8], flush: u32) -> Result<bool> {
    *input = &[];
    match flush {
        FINISH => Err(ZlibError::Library {
            message: "buffer error",
            code: "Z_BUF_ERROR".into(),
            errno: Some(-5),
        }),
        _ => Ok(true),
    }
}

impl Packer {
    fn new(settings: Settings, body: Deflate, sum: Sum) -> Self {
        Packer {
            header: None,
            body,
            sum,
            trailer: None,
            settings,
        }
    }

    fn zlib(settings: Settings) -> Result<Self> {
        let body = settings.deflate()?;
        let sum = Sum::Zlib {
            adler: 1,
            ours: false,
        };
        Ok(Packer::new(settings, body, sum))
    }

    fn raw(settings: Settings) -> Result<Self> {
        let body = settings.deflate_raw()?;
        Ok(Packer::new(settings, body, Sum::None))
    }

    /// Node takes a dictionary here and does not use it: the gzip format has none.
    fn gzip(settings: Settings) -> Self {
        let xfl = match settings.level {
            9 => 2,
            0 | 1 => 4,
            _ => 0,
        };
        let body = settings.fresh();
        let mut gzip = Packer::new(settings, body, Sum::Gzip(Crc::new()));
        gzip.header = Some([0x1f, 0x8b, 8, 0, 0, 0, 0, 0, xfl, GZIP_OS]);
        gzip
    }

    /// The level and strategy of what is still to be compressed; as in Node, gzip keeps its own.
    /// zlib-rs cannot change them in every case, so a new raw body goes on after the flush that
    /// comes before this, which ends at a whole byte.
    fn set_level(&mut self, level: u32, strategy: u32) {
        match &mut self.sum {
            Sum::Gzip(_) => return,
            Sum::Zlib { ours, .. } => *ours = true,
            Sum::None => {}
        }
        self.settings.level = level.min(9) as i32;
        self.settings.strategy = Strategy::try_from(strategy as i32).unwrap_or_default();
        self.body = self.settings.fresh();
    }

    fn write(&mut self, input: &mut &[u8], flush: u32, out: &mut Vec<u8>) -> Result<bool> {
        if let Some(header) = self.header.take() {
            out.extend_from_slice(&header);
        }
        if self.trailer.is_none() {
            let before = *input;
            let done = compress(&mut self.body, input, compress_flush(flush), out)?;
            self.sum.update(&before[..before.len() - input.len()]);
            if !done || flush != FINISH {
                return Ok(done);
            }
            self.trailer = Some(self.sum.trailer());
        } else if !input.is_empty() {
            return finished(input, flush);
        }
        let trailer = self.trailer.get_or_insert_default();
        let now = trailer.len().min(space(out));
        out.extend(trailer.drain(..now));
        Ok(trailer.is_empty())
    }
}

/// The offset after a NUL-terminated header field starting at `at`.
fn after_nul(buf: &[u8], at: usize) -> Option<usize> {
    let field = buf.get(at..)?;
    Some(at + field.iter().position(|&b| b == 0)? + 1)
}

/// The offset after the fixed header and FEXTRA, if FLG announces one.
fn after_extra(buf: &[u8], flags: u8) -> Option<usize> {
    if flags & 4 == 0 {
        return Some(10);
    }
    Some(12 + u16::from_le_bytes([*buf.get(10)?, *buf.get(11)?]) as usize)
}

/// The length of the optional header fields FLG announces, once all of them have arrived.
fn header_fields(buf: &[u8], flags: u8) -> Option<usize> {
    let mut at = after_extra(buf, flags)?;
    for field in [8, 16] {
        if flags & field != 0 {
            at = after_nul(buf, at)?;
        }
    }
    at += usize::from(flags & 2);
    (at <= buf.len()).then_some(at)
}

/// The gzip header length once `buf` holds all of it, `None` while more is needed.
fn header_len(buf: &[u8]) -> Result<Option<usize>> {
    if buf.len() >= 2 && !buf.starts_with(&GZIP_MAGIC) {
        return Err(ZlibError::Data("incorrect header check"));
    }
    if buf.len() < 10 {
        return Ok(None);
    }
    if buf[2] != 8 {
        return Err(ZlibError::Data("unknown compression method"));
    }
    Ok(header_fields(buf, buf[3]))
}

/// The unread tail of `input`, which ends the `buffered` bytes of which `used` were read.
fn rest(input: &[u8], buffered: usize, used: usize) -> &[u8] {
    &input[input.len() - (buffered - used)..]
}

impl GzipIn {
    fn new(window: u8, single: bool) -> Self {
        GzipIn {
            member: Member::Header(Vec::new()),
            body: Inflate::new(false, window),
            crc: Crc::new(),
            window,
            single,
            paused: false,
        }
    }

    fn header<'a>(&mut self, mut buf: Vec<u8>, input: &'a [u8]) -> Result<&'a [u8]> {
        buf.extend_from_slice(input);
        let Some(len) = header_len(&buf)? else {
            self.member = Member::Header(buf);
            return Ok(&[]);
        };
        self.member = Member::Body;
        Ok(rest(input, buf.len(), len))
    }

    fn body(&mut self, input: &mut &[u8], out: &mut Vec<u8>) -> Result<()> {
        let start = out.len();
        let stop = inflate(&mut self.body, &[], input, out)?;
        self.crc.update(&out[start..]);
        self.paused = matches!(stop, Stop::Full);
        self.member = match stop {
            Stop::End => Member::Trailer(Vec::new()),
            _ => Member::Body,
        };
        Ok(())
    }

    fn trailer<'a>(&mut self, mut buf: Vec<u8>, input: &'a [u8]) -> Result<&'a [u8]> {
        let take = input.len().min(8 - buf.len());
        buf.extend_from_slice(&input[..take]);
        if buf.len() < 8 {
            self.member = Member::Trailer(buf);
            return Ok(&[]);
        }
        if buf[..4] != self.crc.sum().to_le_bytes() {
            return Err(ZlibError::Data("incorrect data check"));
        }
        if buf[4..] != self.crc.amount().to_le_bytes() {
            return Err(ZlibError::Data("incorrect length check"));
        }
        self.member = Member::Done;
        Ok(&input[take..])
    }

    /// After a member, as in Node: a zero byte is padding, and any other byte starts a member (so
    /// a bad header is a data error).
    fn next<'a>(&mut self, input: &'a [u8]) -> &'a [u8] {
        if self.single || input[0] == 0 {
            self.member = Member::Padding;
            return input;
        }
        *self = GzipIn::new(self.window, false);
        input
    }

    fn step(&mut self, input: &mut &[u8], out: &mut Vec<u8>) -> Result<()> {
        *input = match std::mem::replace(&mut self.member, Member::Done) {
            Member::Header(buf) => self.header(buf, input)?,
            Member::Trailer(buf) => self.trailer(buf, input)?,
            Member::Done => self.next(input),
            Member::Body | Member::Padding => return self.body(input, out),
        };
        Ok(())
    }

    /// Whether there is something to read for the member at hand. Padding is not read.
    fn goes_on(&self, input: &[u8]) -> bool {
        self.paused || !(input.is_empty() || matches!(self.member, Member::Padding))
    }

    fn write(&mut self, input: &mut &[u8], finish: bool, out: &mut Vec<u8>) -> Result<bool> {
        while self.goes_on(input) {
            self.step(input, out)?;
            if self.paused {
                return Ok(false);
            }
        }
        if finish && !matches!(self.member, Member::Done | Member::Padding) {
            return Err(ZlibError::Truncated);
        }
        Ok(true)
    }
}

/// The codec Unzip settles on, by the first bytes, which tell gzip from zlib.
fn unzip_choice(first: &[u8], settings: Settings) -> Codec {
    if first.starts_with(&GZIP_MAGIC) {
        return Codec::Gunzip(GzipIn::new(settings.window(), settings.single));
    }
    Codec::Inflate(Inflater::new(settings))
}

impl Codec {
    fn zlib(mode: u32, settings: Settings) -> Result<Codec> {
        Ok(match mode {
            DEFLATE => Codec::Pack(Packer::zlib(settings)?),
            DEFLATERAW => Codec::Pack(Packer::raw(settings)?),
            INFLATE => Codec::Inflate(Inflater::new(settings)),
            INFLATERAW => Codec::Inflate(Inflater::raw(&settings)?),
            GZIP => Codec::Pack(Packer::gzip(settings)),
            GUNZIP => Codec::Gunzip(GzipIn::new(settings.window(), settings.single)),
            UNZIP => Codec::Unzip(Vec::new(), settings),
            _ => return Err(ZlibError::Mode),
        })
    }

    /// The input of the next write. An Unzip that can tell its format by now becomes that codec,
    /// which reads from the first byte.
    fn receive(&mut self, input: Vec<u8>) -> Vec<u8> {
        let Codec::Unzip(first, settings) = self else {
            return input;
        };
        first.extend_from_slice(&input);
        if matches!(first[..], [] | [0x1f]) {
            return Vec::new();
        }
        let first = std::mem::take(first);
        *self = unzip_choice(&first, std::mem::take(settings));
        first
    }

    /// False when `out` was full before the write was over.
    fn write(&mut self, input: &mut &[u8], flush: u32, out: &mut Vec<u8>) -> Result<bool> {
        let finish = flush == FINISH;
        match self {
            Codec::Pack(p) => p.write(input, flush, out),
            Codec::Inflate(i) => i.write(input, finish, out),
            Codec::Gunzip(g) => g.write(input, finish, out),
            Codec::Library(c) => c.write(input, flush, out),
            Codec::Unzip(..) if finish => Err(ZlibError::Truncated),
            Codec::Unzip(..) => Ok(true),
        }
    }
}

/// A write whose output is not all read.
struct Write {
    input: Vec<u8>,
    taken: usize,
    flush: u32,
}

/// An open codec with its output limit.
struct Handle {
    codec: Codec,
    max: usize,
    produced: usize,
    reject_garbage: bool,
    write: Option<Write>,
}

/// Junk follows `out`, which comes first when there is a next read.
fn junk_after(out: Vec<u8>, size: usize) -> Result<(Vec<u8>, bool)> {
    if out.is_empty() || size == usize::MAX {
        return Err(ZlibError::TrailingJunk);
    }
    Ok((out, false))
}

impl Handle {
    /// The next output of the write at hand, `size` bytes at most; the write is over when it is
    /// less.
    fn read(&mut self, write: &mut Write, size: usize) -> Result<(Vec<u8>, bool)> {
        ROOM.set(self.max.saturating_sub(self.produced));
        SIZE.set(size);
        let mut input = &write.input[write.taken..];
        let mut out = Vec::with_capacity((input.len() / 2 + 64).min(size));
        let done = self.codec.write(&mut input, write.flush, &mut out)?;
        write.taken = write.input.len() - input.len();
        check_room(&out)?;
        self.produced = self.produced.saturating_add(out.len());
        if done && self.reject_garbage && !input.is_empty() {
            return junk_after(out, size);
        }
        Ok((out, done))
    }
}

thread_local! {
    static OPEN: RefCell<HashMap<u64, Handle>> = RefCell::new(HashMap::new());
    static NEXT_ID: Cell<u64> = const { Cell::new(0) };
}

/// Opens a handle for Node zlib `mode` at compression `level` (0-9); Brotli modes take
/// Node's (key, value) init `params` instead.
pub fn open(mode: u32, level: u32, params: &[(u32, u32)]) -> Result<u64> {
    open_with_dictionary(mode, level, params, Vec::new())
}

/// `open` with a preset dictionary, which the zlib modes take (empty for none).
pub fn open_with_dictionary(
    mode: u32,
    level: u32,
    params: &[(u32, u32)],
    dictionary: Vec<u8>,
) -> Result<u64> {
    let reject_garbage = param(params, REJECT_GARBAGE_AFTER_END, 0) != 0;
    if matches!(mode, BROTLI_DECODE | BROTLI_ENCODE) {
        let own = |(key, _): &(u32, u32)| *key != REJECT_GARBAGE_AFTER_END;
        let params: Vec<_> = params.iter().copied().filter(own).collect();
        let codec = Box::new(crate::brotli_stream::open(mode, &params)?);
        return Ok(insert(Codec::Library(codec), reject_garbage));
    }
    let settings = Settings::new(level, params, dictionary)?;
    Ok(insert(Codec::zlib(mode, settings)?, reject_garbage))
}

/// Opens a handle over a library codec.
pub(crate) fn open_library(codec: Box<dyn LibraryCodec>) -> u64 {
    insert(Codec::Library(codec), false)
}

fn insert(codec: Codec, reject_garbage: bool) -> u64 {
    let handle = Handle {
        codec,
        max: usize::MAX,
        produced: 0,
        reject_garbage,
        write: None,
    };
    let id = NEXT_ID.with(|n| {
        n.set(n.get() + 1);
        n.get()
    });
    OPEN.with(|open| open.borrow_mut().insert(id, handle));
    id
}

/// Limits all the output of handle `id` to `max` bytes (a no-op for a closed one).
pub fn limit(id: u64, max: usize) {
    OPEN.with(|open| {
        if let Some(handle) = open.borrow_mut().get_mut(&id) {
            handle.max = max;
        }
    });
}

/// The level and strategy for what handle `id` compresses from here on (a no-op for a closed one
/// and for a decompressor). Its last write was a flush, whose output is all read.
pub fn set_level(id: u64, level: u32, strategy: u32) {
    OPEN.with(|open| {
        let mut open = open.borrow_mut();
        if let Some(Codec::Pack(packer)) = open.get_mut(&id).map(|handle| &mut handle.codec) {
            packer.set_level(level, strategy);
        }
    });
}

/// Feeds `input` with `flush` through handle `id`, returning the bytes it produced. An error
/// closes the handle.
pub fn write(id: u64, input: &[u8], flush: u32) -> Result<Vec<u8>> {
    write_part(id, input.to_vec(), flush, usize::MAX)
}

/// `write` for at most `size` bytes of output; `read_part` has the rest.
pub fn write_part(id: u64, input: Vec<u8>, flush: u32, size: usize) -> Result<Vec<u8>> {
    let mut handle = OPEN
        .with(|open| open.borrow_mut().remove(&id))
        .ok_or(ZlibError::Closed)?;
    let write = Write {
        input: handle.codec.receive(input),
        taken: 0,
        flush,
    };
    go_on(id, handle, write, size)
}

/// The next `size` bytes of the last write; `None` once it is over.
pub fn read_part(id: u64, size: usize) -> Result<Option<Vec<u8>>> {
    let next = OPEN.with(|open| {
        let mut open = open.borrow_mut();
        let write = open.get_mut(&id)?.write.take()?;
        Some((open.remove(&id)?, write))
    });
    next.map(|(handle, write)| go_on(id, handle, write, size))
        .transpose()
}

fn go_on(id: u64, mut handle: Handle, mut write: Write, size: usize) -> Result<Vec<u8>> {
    let (out, done) = handle.read(&mut write, size)?;
    handle.write = (!done).then_some(write);
    OPEN.with(|open| open.borrow_mut().insert(id, handle));
    Ok(out)
}

/// Drops handle `id` (a no-op for one already closed).
pub fn close(id: u64) {
    OPEN.with(|open| open.borrow_mut().remove(&id));
}

/// Drops every handle this thread holds (between test files).
pub fn reset() {
    OPEN.with(|open| open.borrow_mut().clear());
}

/// The number of open handles on this thread.
pub fn open_count() -> usize {
    OPEN.with(|open| open.borrow().len())
}

pub(crate) fn throw_zlib_error(scope: &mut v8::PinScope, error: ZlibError) {
    let (message, code, errno) = error.node();
    let junk = matches!(error, ZlibError::TrailingJunk);
    let text = v8::String::new(scope, message).unwrap();
    let exception = match junk {
        true => v8::Exception::type_error(scope, text),
        false => v8::Exception::error(scope, text),
    };
    let object = exception.to_object(scope).unwrap();
    let key = v8::String::new(scope, "code").unwrap();
    let value = v8::String::new(scope, &code).unwrap();
    object.set(scope, key.into(), value.into());
    if let Some(errno) = errno {
        let key = v8::String::new(scope, "errno").unwrap();
        let value = v8::Integer::new(scope, errno);
        object.set(scope, key.into(), value.into());
    }
    scope.throw_exception(exception);
}

fn handle_id(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> u64 {
    value.integer_value(scope).unwrap_or(0).max(0) as u64
}

/// Brotli init params from a Uint32Array of (key, value) pairs (none for anything else).
pub(crate) fn param_pairs(value: v8::Local<v8::Value>) -> Vec<(u32, u32)> {
    let bytes = crate::node_compat::bytes(value).unwrap_or_default();
    let words: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|w| u32::from_le_bytes(*w))
        .collect();
    words
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| (p[0], p[1]))
        .collect()
}

/// `__ttZlibOpen(mode, level, params, dictionary)`: a handle id, or a thrown Error with Node's
/// code for an unknown mode or rejected params.
pub fn native_zlib_open(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let mode = args.get(0).uint32_value(scope).unwrap_or(0);
    let level = args.get(1).uint32_value(scope).unwrap_or(6);
    let dictionary = crate::node_compat::bytes(args.get(3)).unwrap_or_default();
    match open_with_dictionary(mode, level, &param_pairs(args.get(2)), dictionary) {
        Ok(id) => rv.set_double(id as f64),
        Err(error) => throw_zlib_error(scope, error),
    }
}

/// `__ttZlibLimit(id, bytes)`: the handle's `maxOutputLength`.
pub fn native_zlib_limit(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let id = handle_id(scope, args.get(0));
    let max = args.get(1).integer_value(scope).unwrap_or(0).max(0);
    limit(id, usize::try_from(max).unwrap_or(usize::MAX));
}

/// The output size a caller asks for; all of it without one.
fn part_size(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> usize {
    match value.uint32_value(scope) {
        Some(size) if size > 0 => size as usize,
        _ => usize::MAX,
    }
}

/// `__ttZlibWrite(id, bytes, flush, size)`: the produced bytes as a Uint8Array, or a thrown Error
/// carrying Node's `code` / `errno`.
pub fn native_zlib_write(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let id = handle_id(scope, args.get(0));
    let Some(input) = crate::node_compat::bytes(args.get(1)) else {
        return crate::node_compat::throw_error(scope, "Expected a byte view");
    };
    let flush = args.get(2).uint32_value(scope).unwrap_or(NO_FLUSH);
    let size = part_size(scope, args.get(3));
    match write_part(id, input, flush, size) {
        Ok(out) => crate::node_compat::return_bytes(scope, &mut rv, out),
        Err(error) => throw_zlib_error(scope, error),
    }
}

/// `__ttZlibRead(id, size)`: the next bytes of the last write, or undefined once it is over.
pub fn native_zlib_read(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let id = handle_id(scope, args.get(0));
    let size = part_size(scope, args.get(1));
    match read_part(id, size) {
        Ok(Some(out)) => crate::node_compat::return_bytes(scope, &mut rv, out),
        Ok(None) => {}
        Err(error) => throw_zlib_error(scope, error),
    }
}

/// `__ttZlibLevel(id, level, strategy)`: what Node's `params()` sets.
pub fn native_zlib_level(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let id = handle_id(scope, args.get(0));
    let level = args.get(1).uint32_value(scope).unwrap_or(6);
    set_level(id, level, args.get(2).uint32_value(scope).unwrap_or(0));
}

/// `__ttZlibClose(id)`: drops the handle; `__ttZlibClose()` drops them all.
pub fn native_zlib_close(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    if args.get(0).is_undefined() {
        return reset();
    }
    close(handle_id(scope, args.get(0)));
}

#[cfg(test)]
#[path = "zlib_stream_tests.rs"]
mod tests;
