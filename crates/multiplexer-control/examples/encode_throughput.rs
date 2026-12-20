use std::{hint::black_box, time::Instant};

use multiplexer_control::encode_output;

const TOTAL_INPUT_BYTES: usize = 256 * 1024 * 1024;
const SCRATCH_BYTES: usize = 64 * 1024;

fn measure(input: &[u8], scratch: &mut [u8]) -> (f64, usize) {
    let start = Instant::now();
    let mut remaining = input;
    let mut total_written = 0usize;
    let mut checksum = 0u8;
    while !remaining.is_empty() {
        let counts = encode_output(black_box(remaining), scratch);
        assert!(counts.consumed > 0);
        total_written += counts.written;
        checksum ^= scratch[counts.written - 1];
        remaining = &remaining[counts.consumed..];
    }
    let elapsed_secs = start.elapsed().as_secs_f64();
    black_box(checksum);
    let mb_per_sec = (input.len() as f64) / 1_000_000.0 / elapsed_secs;
    (mb_per_sec, total_written)
}

fn main() {
    let mut ascii = vec![0u8; TOTAL_INPUT_BYTES];
    for (index, slot) in ascii.iter_mut().enumerate() {
        let offset = u8::try_from(index.rem_euclid(95)).expect("remainder fits in u8");
        let byte = b' ' + offset;
        *slot = if byte == b'\\' { b'/' } else { byte };
    }

    let mut escaped = vec![0u8; TOTAL_INPUT_BYTES];
    for (index, slot) in escaped.iter_mut().enumerate() {
        let pick = u8::try_from(index.rem_euclid(33)).expect("remainder fits in u8");
        *slot = if pick == 32 { b'\\' } else { pick };
    }

    let mut scratch = vec![0u8; SCRATCH_BYTES].into_boxed_slice();

    let (ascii_mb_s, ascii_written) = measure(&ascii, &mut scratch);
    let (escaped_mb_s, escaped_written) = measure(&escaped, &mut scratch);

    assert_eq!(ascii_written, TOTAL_INPUT_BYTES);
    assert_eq!(escaped_written, TOTAL_INPUT_BYTES * 4);

    println!("ascii:       {ascii_mb_s:.1} MB/s");
    println!("all-escaped: {escaped_mb_s:.1} MB/s");
}
