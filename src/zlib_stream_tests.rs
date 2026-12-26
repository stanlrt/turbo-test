use super::*;
use std::io::{Read, Write};

const TEXT: &[u8] = b"zip-404 stream zip-404 stream zip-404 stream zip-404 stream zip-404 stream \
zip-404 stream zip-404 stream zip-404 stream zip-404 stream zip-404 stream zip-404 stream";

/// Feeds `input` through a fresh handle of `mode` in `size`-byte writes, then finishes.
fn run(mode: u32, input: &[u8], size: usize) -> Result<Vec<u8>> {
    let id = open(mode, 6, &[]).unwrap();
    let mut out = Vec::new();
    for chunk in input.chunks(size.max(1)) {
        out.extend(write(id, chunk, NO_FLUSH)?);
    }
    out.extend(write(id, &[], FINISH)?);
    Ok(out)
}

fn gzip_member(text: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(text).unwrap();
    e.finish().unwrap()
}

/// A gzip member with FEXTRA, FNAME, FCOMMENT and FHCRC fields before the body.
fn gzip_with_fields(text: &[u8]) -> Vec<u8> {
    let plain = gzip_member(text);
    let mut out = vec![0x1f, 0x8b, 8, 2 | 4 | 8 | 16, 0, 0, 0, 0, 0, 255];
    out.extend_from_slice(&[3, 0, b'a', b'b', b'c']);
    out.extend_from_slice(b"name.txt\0comment\0");
    out.extend_from_slice(&[0xaa, 0xbb]);
    out.extend_from_slice(&plain[10..]);
    out
}

#[test]
fn every_mode_round_trips_chunk_by_chunk() {
    for (encode, decode) in [
        (DEFLATE, INFLATE),
        (DEFLATERAW, INFLATERAW),
        (GZIP, GUNZIP),
        (DEFLATE, UNZIP),
        (GZIP, UNZIP),
    ] {
        let packed = run(encode, TEXT, 7).unwrap();
        assert!(packed.len() < TEXT.len());
        for size in [1, 2, 5, packed.len()] {
            assert_eq!(
                run(decode, &packed, size).unwrap(),
                TEXT,
                "{encode}>{decode}/{size}"
            );
        }
    }
}

#[test]
fn output_is_readable_by_independent_decoders() {
    let mut text = Vec::new();
    flate2::read::ZlibDecoder::new(&run(DEFLATE, TEXT, 3).unwrap()[..])
        .read_to_end(&mut text)
        .unwrap();
    assert_eq!(text, TEXT);
    text.clear();
    flate2::read::DeflateDecoder::new(&run(DEFLATERAW, TEXT, 3).unwrap()[..])
        .read_to_end(&mut text)
        .unwrap();
    assert_eq!(text, TEXT);
    text.clear();
    flate2::read::GzDecoder::new(&run(GZIP, TEXT, 3).unwrap()[..])
        .read_to_end(&mut text)
        .unwrap();
    assert_eq!(text, TEXT);
}

#[test]
fn gzip_header_matches_nodes_level_and_os_bytes() {
    for (level, xfl) in [(6, 0), (9, 2), (1, 4), (0, 4)] {
        let id = open(GZIP, level, &[]).unwrap();
        let out = write(id, b"a", FINISH).unwrap();
        assert_eq!(out[..10], [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, xfl, GZIP_OS]);
        assert_eq!(out[out.len() - 4..], 1u32.to_le_bytes());
    }
}

#[test]
fn sync_and_full_flush_emit_a_decodable_prefix() {
    for flush in [SYNC_FLUSH, FULL_FLUSH] {
        let enc = open(DEFLATERAW, 6, &[]).unwrap();
        let dec = open(INFLATERAW, 6, &[]).unwrap();
        let prefix = write(enc, b"first;", flush).unwrap();
        assert_eq!(write(dec, &prefix, NO_FLUSH).unwrap(), b"first;");
        let tail = write(enc, b"second", FINISH).unwrap();
        assert_eq!(write(dec, &tail, FINISH).unwrap(), b"second");
    }
}

#[test]
fn empty_input_finishes_complete_streams_and_truncated_decoders_fail() {
    for (encode, decode) in [(DEFLATE, INFLATE), (DEFLATERAW, INFLATERAW), (GZIP, GUNZIP)] {
        let packed = run(encode, b"", 1).unwrap();
        assert_eq!(run(decode, &packed, 1).unwrap(), b"");
        assert_eq!(run(decode, &[], 1), Err(ZlibError::Truncated), "{decode}");
    }
    assert_eq!(run(UNZIP, &[], 1), Err(ZlibError::Truncated));
    assert_eq!(run(UNZIP, &[0x1f], 1), Err(ZlibError::Truncated));
}

#[test]
fn truncation_anywhere_in_a_member_is_an_unexpected_end() {
    let packed = run(GZIP, TEXT, 64).unwrap();
    for cut in [5, 12, packed.len() - 6, packed.len() - 1] {
        assert_eq!(
            run(GUNZIP, &packed[..cut], 3),
            Err(ZlibError::Truncated),
            "{cut}"
        );
    }
    let zlib = run(DEFLATE, TEXT, 64).unwrap();
    assert_eq!(
        run(INFLATE, &zlib[..zlib.len() / 2], 3),
        Err(ZlibError::Truncated)
    );
}

#[test]
fn gunzip_parses_optional_header_fields_split_anywhere() {
    let member = gzip_with_fields(TEXT);
    for size in [1, 3, 11, member.len()] {
        assert_eq!(run(GUNZIP, &member, size).unwrap(), TEXT, "{size}");
    }
}

#[test]
fn gunzip_joins_members_and_ignores_padding() {
    let mut two = gzip_member(b"one ");
    two.extend(gzip_member(b"two"));
    assert_eq!(run(GUNZIP, &two, 4).unwrap(), b"one two");
    let mut padded = gzip_member(b"padded");
    padded.extend([0, 0, 0, b'x']);
    assert_eq!(run(GUNZIP, &padded, 1).unwrap(), b"padded");
    assert_eq!(run(UNZIP, &padded, 2).unwrap(), b"padded");
    let mut junk = gzip_member(b"padded");
    junk.push(1);
    // one byte can still become a header
    assert_eq!(run(GUNZIP, &junk, 64), Err(ZlibError::Truncated));
    junk.push(1);
    let header = Err(ZlibError::Data("incorrect header check"));
    assert_eq!(run(GUNZIP, &junk, 64), header);
}

#[test]
fn malformed_input_is_a_data_error_with_zlibs_message() {
    let header = Err(ZlibError::Data("incorrect header check"));
    assert_eq!(run(GUNZIP, b"nope", 1), header);
    assert_eq!(run(GUNZIP, &[0x1f, 0x00], 1), header);
    let mut method = gzip_member(TEXT);
    method[2] = 7;
    assert_eq!(
        run(GUNZIP, &method, 64),
        Err(ZlibError::Data("unknown compression method"))
    );
    let mut crc = gzip_member(TEXT);
    let at = crc.len() - 8;
    crc[at] ^= 1;
    assert_eq!(
        run(GUNZIP, &crc, 64),
        Err(ZlibError::Data("incorrect data check"))
    );
    let mut size = gzip_member(TEXT);
    let at = size.len() - 1;
    size[at] ^= 1;
    assert_eq!(
        run(GUNZIP, &size, 64),
        Err(ZlibError::Data("incorrect length check"))
    );
    let garbage = [0xff; 12];
    assert_eq!(
        run(INFLATERAW, &garbage, 4),
        Err(ZlibError::Data("invalid block type"))
    );
    for mode in [INFLATE, UNZIP] {
        assert_eq!(run(mode, &garbage, 4), header, "{mode}");
    }
}

/// Feeds `chunks` through a handle of `mode` opened with `rejectGarbageAfterEnd`, then finishes.
fn run_rejecting(mode: u32, chunks: &[Vec<u8>]) -> Result<Vec<u8>> {
    let id = open(mode, 6, &[(REJECT_GARBAGE_AFTER_END, ONE_MEMBER)]).unwrap();
    let mut out = Vec::new();
    for chunk in chunks {
        out.extend(write(id, chunk, NO_FLUSH)?);
    }
    out.extend(write(id, &[], FINISH)?);
    Ok(out)
}

#[test]
fn reject_garbage_after_end_applies_to_every_decoder() {
    let junk = Err(ZlibError::TrailingJunk);
    let deflated = run(DEFLATE, b"hi", 8).unwrap();
    assert_eq!(
        run_rejecting(INFLATE, std::slice::from_ref(&deflated)).unwrap(),
        b"hi"
    );
    let with_junk = [deflated.clone(), b"x".to_vec()].concat();
    assert_eq!(run_rejecting(INFLATE, &[with_junk]), junk);
    let later = [deflated.clone(), b"x".to_vec()];
    assert_eq!(run_rejecting(INFLATE, &later), junk);
    let empty_then_junk = [deflated, Vec::new(), vec![0]];
    assert_eq!(run_rejecting(INFLATE, &empty_then_junk), junk);
    let member = gzip_member(b"hi");
    assert_eq!(
        run_rejecting(GUNZIP, std::slice::from_ref(&member)).unwrap(),
        b"hi"
    );
    let two = [member.clone(), member.clone()];
    assert_eq!(run_rejecting(GUNZIP, &two), junk);
    assert_eq!(run_rejecting(GUNZIP, &[two.concat()]), junk);
    assert_eq!(run_rejecting(UNZIP, &[two.concat()]), junk);
    assert_eq!(run_rejecting(GUNZIP, &[member.clone(), vec![0, 0]]), junk);
    assert_eq!(run_rejecting(GUNZIP, &[member, b"junk".to_vec()]), junk);
    let raw = run(DEFLATERAW, b"hi", 8).unwrap();
    let id = open(INFLATERAW, 6, &[(REJECT_GARBAGE_AFTER_END, ONE_MEMBER)]).unwrap();
    let with_junk = [raw, b"junk".to_vec()].concat();
    assert_eq!(write(id, &with_junk, FINISH), junk);
}

#[test]
fn many_members_are_read_up_to_a_zero_byte() {
    let member = gzip_member(b"hi");
    let run = |input: &[u8]| {
        let id = open(GUNZIP, 6, &[(REJECT_GARBAGE_AFTER_END, MANY_MEMBERS)]).unwrap();
        write(id, input, FINISH)
    };
    let two = [&member[..], &member[..]].concat();
    assert_eq!(run(&two).unwrap(), b"hihi");
    assert_eq!(
        run(&[&two[..], &[0]].concat()),
        Err(ZlibError::TrailingJunk)
    );
    assert_eq!(run(&[&two[..], b"x"].concat()), Err(ZlibError::Truncated));
    let header = Err(ZlibError::Data("incorrect header check"));
    assert_eq!(run(&[&two[..], b"xx"].concat()), header);
}

#[test]
fn a_stream_gives_its_data_before_the_junk() {
    let brotli = {
        let id = open(crate::brotli_stream::BROTLI_ENCODE, 6, &[]).unwrap();
        write(id, b"hi", FINISH).unwrap()
    };
    let deflated = run(DEFLATE, b"hi", 8).unwrap();
    for (mode, packed) in [
        (INFLATE, deflated),
        (GUNZIP, gzip_member(b"hi")),
        (crate::brotli_stream::BROTLI_DECODE, brotli),
    ] {
        let id = open(mode, 6, &[(REJECT_GARBAGE_AFTER_END, ONE_MEMBER)]).unwrap();
        let input = [packed, vec![0]].concat();
        assert_eq!(write_part(id, input, NO_FLUSH, 64).unwrap(), b"hi");
        assert_eq!(read_part(id, 64), Err(ZlibError::TrailingJunk), "{mode}");
    }
}

#[test]
fn bytes_after_a_finished_deflate_stream_are_ignored() {
    let mut packed = run(DEFLATE, b"hi", 8).unwrap();
    packed.extend_from_slice(b"xyz");
    assert_eq!(run(INFLATE, &packed, 8).unwrap(), b"hi");
}

#[test]
fn large_input_grows_the_output_through_many_rounds() {
    let big: Vec<u8> = (0..200_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    for (encode, decode) in [(DEFLATERAW, INFLATERAW), (GZIP, GUNZIP)] {
        let packed = run(encode, &big, 70_000).unwrap();
        assert_eq!(run(decode, &packed, 90_000).unwrap(), big);
    }
}

#[test]
fn handles_close_on_error_close_and_reset() {
    assert_eq!(open(99, 6, &[]), Err(ZlibError::Mode));
    let before = open_count();
    let id = open(DEFLATE, 6, &[]).unwrap();
    assert_eq!(open_count(), before + 1);
    write(id, b"x", FINISH).unwrap();
    assert_eq!(write(id, b"", FINISH), Ok(vec![]));
    assert_eq!(write(id, b"x", NO_FLUSH), Ok(vec![]));
    assert_eq!(
        write(id, b"x", FINISH).unwrap_err().node().0,
        "buffer error"
    );
    let brotli = open(BROTLI_ENCODE, 6, &[]).unwrap();
    write(brotli, b"x", FINISH).unwrap();
    assert_eq!(write(brotli, b"", FINISH), Ok(vec![]));
    assert!(write(brotli, b"x", NO_FLUSH).is_err());
    let failed = open(INFLATE, 6, &[]).unwrap();
    assert!(write(failed, b"garbage!", NO_FLUSH).is_err());
    assert_eq!(write(failed, b"", FINISH), Err(ZlibError::Closed));
    let closed = open(GZIP, 6, &[]).unwrap();
    close(closed);
    close(closed);
    assert_eq!(write(closed, b"", NO_FLUSH), Err(ZlibError::Closed));
    assert_eq!(open_count(), before);
    open(UNZIP, 20, &[]).unwrap();
    reset();
    assert_eq!(open_count(), 0);
}

#[test]
fn errors_map_to_nodes_message_code_and_errno() {
    let node = |error: ZlibError| {
        let (message, code, errno) = error.node();
        (message, code, errno)
    };
    let cases = [
        (
            ZlibError::Data("incorrect header check"),
            ("incorrect header check", "Z_DATA_ERROR", Some(-3)),
        ),
        (
            ZlibError::Truncated,
            ("unexpected end of file", "Z_BUF_ERROR", Some(-5)),
        ),
        (
            ZlibError::Closed,
            ("zlib binding closed", "ERR_ZLIB_BINDING_CLOSED", None),
        ),
        (
            ZlibError::Library {
                message: "Decompression failed",
                code: "ERR__ERROR_FORMAT_PADDING_2".into(),
                errno: Some(-15),
            },
            (
                "Decompression failed",
                "ERR__ERROR_FORMAT_PADDING_2",
                Some(-15),
            ),
        ),
        (
            ZlibError::Init,
            (
                "Initialization failed",
                "ERR_ZLIB_INITIALIZATION_FAILED",
                None,
            ),
        ),
        (
            ZlibError::Mode,
            ("invalid zlib mode", "ERR_INVALID_ARG_VALUE", None),
        ),
        (
            ZlibError::TrailingJunk,
            (
                "Trailing junk found after the end of the compressed stream",
                "ERR_TRAILING_JUNK_AFTER_STREAM_END",
                None,
            ),
        ),
    ];
    for (error, (message, code, errno)) in cases {
        assert_eq!(node(error), (message, code.to_string(), errno));
    }
}

#[test]
fn a_limited_handle_stops_before_its_output_passes_the_limit() {
    let big = vec![b'a'; 1_000_000];
    for (pack, unpack) in [
        (DEFLATE, INFLATE),
        (GZIP, GUNZIP),
        (GZIP, UNZIP),
        (DEFLATERAW, INFLATERAW),
        (BROTLI_ENCODE, BROTLI_DECODE),
    ] {
        let packed = write(open(pack, 6, &[]).unwrap(), &big, FINISH).unwrap();
        let exact = open(unpack, 6, &[]).unwrap();
        limit(exact, big.len());
        assert_eq!(write(exact, &packed, FINISH).unwrap(), big, "{unpack}");
        let short = open(unpack, 6, &[]).unwrap();
        limit(short, 1000);
        let error = write(short, &packed, FINISH).unwrap_err();
        assert_eq!(error.node().1, "ERR_BUFFER_TOO_LARGE", "{unpack}");
    }
}

/// The output of a write in pieces of `size` bytes, each checked against it.
fn in_pieces(id: u64, input: &[u8], flush: u32, size: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut piece = Some(write_part(id, input.to_vec(), flush, size).unwrap());
    while let Some(bytes) = piece {
        assert!(bytes.len() <= size, "{} > {size}", bytes.len());
        out.extend(bytes);
        piece = read_part(id, size).unwrap();
    }
    out
}

#[test]
fn a_write_gives_its_output_in_pieces() {
    let text: Vec<u8> = (0..60_000u32).map(|i| (i % 251 * (i >> 9)) as u8).collect();
    for (pack, unpack) in [
        (DEFLATE, INFLATE),
        (DEFLATERAW, INFLATERAW),
        (GZIP, GUNZIP),
        (GZIP, UNZIP),
        (BROTLI_ENCODE, BROTLI_DECODE),
    ] {
        for size in [64, 100, 4096] {
            let packer = open(pack, 6, &[]).unwrap();
            let mut packed = in_pieces(packer, &text[..30_000], SYNC_FLUSH, size);
            packed.extend(in_pieces(packer, &text[30_000..], FINISH, size));
            let reader = open(unpack, 6, &[]).unwrap();
            let read = in_pieces(reader, &packed, FINISH, size);
            assert!(read == text, "{pack} {size}");
        }
    }
    let mut members = gzip_member(b"one");
    members.extend(gzip_member(&text));
    let reader = open(GUNZIP, 6, &[]).unwrap();
    let read = in_pieces(reader, &members, FINISH, 64);
    assert!(read == [b"one", &text[..]].concat());
}

#[test]
fn a_new_level_holds_for_the_rest() {
    for mode in [DEFLATE, GZIP, INFLATE] {
        let id = open(mode, 0, &[]).unwrap();
        set_level(id, 9, 0);
        close(id);
        set_level(id, 9, 0);
    }
    let id = open(DEFLATE, 0, &[]).unwrap();
    let mut packed = write(id, TEXT, SYNC_FLUSH).unwrap();
    let stored = packed.len();
    assert!(stored > TEXT.len());
    set_level(id, 9, 0);
    packed.extend(write(id, TEXT, FINISH).unwrap());
    assert!(packed.len() - stored < TEXT.len() / 2);
    assert_eq!(run(INFLATE, &packed, 64).unwrap(), [TEXT, TEXT].concat());
}

#[test]
fn settings_outside_zlibs_ranges_fail_to_open() {
    for (key, value) in [
        (WINDOW_BITS, 7),
        (WINDOW_BITS, 16),
        (MEM_LEVEL, 0),
        (MEM_LEVEL, 10),
        (STRATEGY, 5),
    ] {
        for mode in [DEFLATE, INFLATERAW, GZIP, UNZIP] {
            assert_eq!(open(mode, 6, &[(key, value)]), Err(ZlibError::Init));
        }
    }
}

#[test]
fn every_window_level_and_strategy_round_trips_in_its_own_window() {
    let text: Vec<u8> = (0..40_000u32).map(|i| (i % 700 * 7 / 3) as u8).collect();
    for bits in 8..=15 {
        for level in 0..=9 {
            for strategy in 0..=4 {
                let params = [
                    (WINDOW_BITS, bits),
                    (STRATEGY, strategy),
                    (MEM_LEVEL, 1 + level % 9),
                ];
                let packed = write(open(DEFLATERAW, level, &params).unwrap(), &text, FINISH);
                // A window of 8 bits is one of 9 to the raw compressor.
                let reader = open(INFLATERAW, 6, &[(WINDOW_BITS, bits.max(9))]).unwrap();
                let mut out = Vec::new();
                for chunk in packed.unwrap().chunks(16) {
                    out.extend(write(reader, chunk, NO_FLUSH).unwrap());
                }
                assert!(out == text, "{bits} {level} {strategy}");
                close(reader);
            }
        }
    }
}

#[test]
fn a_dictionary_is_asked_for_by_name() {
    let open_with =
        |mode, dictionary: &[u8]| open_with_dictionary(mode, 6, &[], dictionary.to_vec()).unwrap();
    for (pack, unpack) in [
        (DEFLATE, INFLATE),
        (DEFLATE, UNZIP),
        (DEFLATERAW, INFLATERAW),
    ] {
        let packed = write(open_with(pack, TEXT), TEXT, FINISH).unwrap();
        assert!(packed.len() < 20);
        let read = write(open_with(unpack, TEXT), &packed, FINISH);
        assert_eq!(read.unwrap(), TEXT);
    }
    let packed = write(open_with(DEFLATE, TEXT), TEXT, FINISH).unwrap();
    let missing = write(open_with(INFLATE, b""), &packed, FINISH).unwrap_err();
    let (message, code, errno) = missing.node();
    assert_eq!(
        (message, &code[..], errno),
        ("Missing dictionary", "Z_NEED_DICT", Some(2))
    );
    let bad = write(open_with(INFLATE, b"other"), &packed, FINISH);
    assert_eq!(bad, Err(ZlibError::Dictionary("Bad dictionary")));
}

#[test]
fn a_limit_counts_every_write_and_bounds_compression_too() {
    let packer = open(DEFLATE, 0, &[]).unwrap();
    limit(packer, 40);
    assert!(write(packer, &[1; 10], SYNC_FLUSH).is_ok());
    let error = write(packer, &[1; 30], FINISH).unwrap_err();
    assert_eq!(error.node().1, "ERR_BUFFER_TOO_LARGE");
    limit(packer, 1);
}
