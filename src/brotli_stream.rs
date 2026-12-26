//! Brotli codecs behind zlib's BrotliCompress / BrotliDecompress streams, on Dropbox's
//! pure-Rust port of Google's brotli (BSD-3-Clause AND MIT).
//!
//! `src/zlib_stream.rs` holds them as handles like its zlib codecs (modes BROTLI_DECODE = 8 and
//! BROTLI_ENCODE = 9, as Node's `zlib.constants`). Node's init params arrive as (key, value)
//! pairs: the encoder takes BROTLI_PARAM_MODE..LARGE_WINDOW (0-6), the decoder
//! DISABLE_RING_BUFFER_REALLOCATION and LARGE_WINDOW (0-1); a key the codec does not take or a
//! value it rejects fails like Node's init (ERR_ZLIB_INITIALIZATION_FAILED). Quality and
//! window are clamped as libbrotli sanitizes them. A decoder error carries Node's code, `ERR_`
//! plus libbrotli's error name (`ERR__ERROR_FORMAT_PADDING_2`), and its negative errno; input
//! that ends inside a stream is Z_BUF_ERROR "unexpected end of file"; bytes after a finished
//! stream stay unread, which its handle reports or ignores.

use crate::zlib_stream::{check_room, space, LibraryCodec, ZlibError, FINISH, NO_FLUSH};
use brotli::enc::backward_references::BrotliEncoderParams;
use brotli::enc::encode::{set_parameter, BrotliEncoderParameter};
use brotli::enc::StandardAlloc;
use brotli::{BrotliDecompressStream, BrotliResult, BrotliState, CompressorWriter};
use brotli_decompressor::BrotliDecoderParameter;
use std::io::Write;

pub const BROTLI_DECODE: u32 = 8;
pub const BROTLI_ENCODE: u32 = 9;

const ENCODER_PARAMS: [BrotliEncoderParameter; 7] = [
    BrotliEncoderParameter::BROTLI_PARAM_MODE,
    BrotliEncoderParameter::BROTLI_PARAM_QUALITY,
    BrotliEncoderParameter::BROTLI_PARAM_LGWIN,
    BrotliEncoderParameter::BROTLI_PARAM_LGBLOCK,
    BrotliEncoderParameter::BROTLI_PARAM_DISABLE_LITERAL_CONTEXT_MODELING,
    BrotliEncoderParameter::BROTLI_PARAM_SIZE_HINT,
    BrotliEncoderParameter::BROTLI_PARAM_LARGE_WINDOW,
];
const DECODER_PARAMS: [BrotliDecoderParameter; 2] = [
    BrotliDecoderParameter::BROTLI_DECODER_PARAM_DISABLE_RING_BUFFER_REALLOCATION,
    BrotliDecoderParameter::BROTLI_DECODER_PARAM_LARGE_WINDOW,
];

type State = BrotliState<StandardAlloc, StandardAlloc, StandardAlloc>;

pub struct Decoder {
    state: State,
    done: bool,
}

/// The writer (`None` once finished), and its output that did not fit in the last piece.
pub struct Encoder {
    writer: Option<Box<CompressorWriter<Vec<u8>>>>,
    ready: Vec<u8>,
    given: usize,
}

pub enum BrotliCodec {
    Encode(Encoder),
    Decode(Box<Decoder>),
}

/// The encoder for Node's params, with quality and window clamped as libbrotli does.
fn encoder(params: &[(u32, u32)]) -> Result<BrotliCodec, ZlibError> {
    let mut p = BrotliEncoderParams::default();
    for &(key, value) in params {
        let param = ENCODER_PARAMS.get(key as usize).ok_or(ZlibError::Init)?;
        if !set_parameter(&mut p, *param, value) {
            return Err(ZlibError::Init);
        }
    }
    p.quality = p.quality.clamp(0, 11);
    p.lgwin = p.lgwin.clamp(10, if p.large_window { 30 } else { 24 });
    let writer = CompressorWriter::with_params(Vec::new(), 4096, &p);
    Ok(BrotliCodec::Encode(Encoder {
        writer: Some(Box::new(writer)),
        ready: Vec::new(),
        given: 0,
    }))
}

fn decoder(params: &[(u32, u32)]) -> Result<BrotliCodec, ZlibError> {
    let alloc = StandardAlloc::default;
    let mut state = State::new(alloc(), alloc(), alloc());
    for &(key, value) in params {
        let param = DECODER_PARAMS.get(key as usize).ok_or(ZlibError::Init)?;
        state.set_parameter(*param, value);
    }
    Ok(BrotliCodec::Decode(Box::new(Decoder {
        state,
        done: false,
    })))
}

/// The codec for Node's Brotli `mode`, configured by `params`.
pub fn open(mode: u32, params: &[(u32, u32)]) -> Result<BrotliCodec, ZlibError> {
    if mode == BROTLI_ENCODE {
        encoder(params)
    } else {
        decoder(params)
    }
}

/// Node's code for a libbrotli decoder error: `ERR_` + its name without `BROTLI_DECODER`.
fn decode_error(state: &State) -> ZlibError {
    let name = format!("{:?}", state.error_code);
    ZlibError::Library {
        message: "Decompression failed",
        code: format!("ERR_{}", name.trim_start_matches("BROTLI_DECODER")),
        errno: Some(state.error_code as i32),
    }
}

impl Decoder {
    /// Decodes `input` into `out`; false when `out` is full first.
    fn run(&mut self, input: &mut &[u8], out: &mut Vec<u8>) -> Result<bool, ZlibError> {
        let mut buffer = vec![0; 16384];
        let mut total = 0;
        while space(out) > 0 {
            let (mut available_in, mut input_offset) = (input.len(), 0);
            let (mut available_out, mut output_offset) = (buffer.len().min(space(out)), 0);
            let result = BrotliDecompressStream(
                &mut available_in,
                &mut input_offset,
                input,
                &mut available_out,
                &mut output_offset,
                &mut buffer,
                &mut total,
                &mut self.state,
            );
            *input = &input[input_offset..];
            out.extend_from_slice(&buffer[..output_offset]);
            check_room(out)?;
            match result {
                BrotliResult::NeedsMoreOutput => continue,
                BrotliResult::ResultSuccess => {
                    self.done = true;
                    return Ok(true);
                }
                BrotliResult::NeedsMoreInput => return Ok(true),
                BrotliResult::ResultFailure => return Err(decode_error(&self.state)),
            }
        }
        Ok(false)
    }

    fn write(
        &mut self,
        input: &mut &[u8],
        finish: bool,
        out: &mut Vec<u8>,
    ) -> Result<bool, ZlibError> {
        if !self.done && !self.run(input, out)? {
            return Ok(false);
        }
        if finish && !self.done {
            return Err(ZlibError::Truncated);
        }
        Ok(true)
    }
}

/// Compresses `input` and, for a flush, everything pending; Z_FINISH ends the stream, after which
/// there is no more.
fn encode(slot: &mut Option<Box<CompressorWriter<Vec<u8>>>>, input: &[u8], flush: u32) -> Vec<u8> {
    let Some(writer) = slot.as_mut() else {
        return Vec::new();
    };
    // A Vec sink takes every byte and the params were checked when the encoder was made.
    writer.write_all(input).expect("Brotli encoding into a Vec");
    if flush == FINISH {
        return slot.take().expect("open encoder").into_inner();
    }
    if flush != NO_FLUSH {
        writer.flush().expect("Brotli flush into a Vec");
    }
    std::mem::take(writer.get_mut())
}

impl Encoder {
    /// The encoder takes a write whole: its output is not much larger than its input. Only the
    /// output is given in pieces.
    fn write(
        &mut self,
        input: &mut &[u8],
        flush: u32,
        out: &mut Vec<u8>,
    ) -> Result<bool, ZlibError> {
        if self.writer.is_none() && !input.is_empty() {
            return Err(ZlibError::Library {
                message: "Compression failed",
                code: "ERR_BROTLI_COMPRESSION_FAILED".into(),
                errno: None,
            });
        }
        if self.given == self.ready.len() {
            self.ready = encode(&mut self.writer, input, flush);
            self.given = 0;
            *input = &[];
        }
        let end = self.ready.len().min(self.given + space(out));
        out.extend_from_slice(&self.ready[self.given..end]);
        self.given = end;
        Ok(end == self.ready.len())
    }
}

impl LibraryCodec for BrotliCodec {
    fn write(
        &mut self,
        input: &mut &[u8],
        flush: u32,
        out: &mut Vec<u8>,
    ) -> Result<bool, ZlibError> {
        match self {
            BrotliCodec::Encode(encoder) => encoder.write(input, flush, out),
            BrotliCodec::Decode(decoder) => decoder.write(input, flush == FINISH, out),
        }
    }
}

#[cfg(test)]
#[path = "brotli_stream_tests.rs"]
mod tests;
