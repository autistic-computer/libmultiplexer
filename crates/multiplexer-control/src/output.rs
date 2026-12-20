use std::{error::Error, fmt};

use crate::{
    decimal::{U32_DECIMAL_LEN_MAX, U64_DECIMAL_LEN_MAX, format_u32, format_u64},
    ids::PaneId,
};

/// The most bytes one byte of pane output can become: `\ooo`.
pub const OUTPUT_ESCAPE_LEN_MAX: usize = 4;
/// The longest header [`write_output_header`] can write, in bytes.
pub const OUTPUT_HEADER_LEN_MAX: usize = b"%output %".len() + U32_DECIMAL_LEN_MAX + 1;
/// The longest header [`write_extended_output_header`] can write, in bytes.
pub const EXTENDED_OUTPUT_HEADER_LEN_MAX: usize =
    b"%extended-output %".len() + U32_DECIMAL_LEN_MAX + 1 + U64_DECIMAL_LEN_MAX + b" : ".len();

const _: () = assert!(OUTPUT_HEADER_LEN_MAX == 20);
const _: () = assert!(EXTENDED_OUTPUT_HEADER_LEN_MAX == 52);

pub(crate) const ESCAPE_TABLE: [[u8; OUTPUT_ESCAPE_LEN_MAX]; 256] = {
    let mut table = [[0u8; OUTPUT_ESCAPE_LEN_MAX]; 256];
    let mut index = 0usize;
    while index < 256 {
        let byte = index.to_le_bytes()[0];
        table[index] = [
            b'\\',
            b'0' + (byte >> 6),
            b'0' + ((byte >> 3) & 7),
            b'0' + (byte & 7),
        ];
        index += 1;
    }
    table
};

/// How far a call to [`encode_output`] got.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EncodeCounts {
    /// Bytes of the input that were encoded.
    pub consumed: usize,
    /// Bytes written to the output.
    pub written: usize,
}

/// The error of every writer: the line does not fit the buffer.
///
/// The buffer is left untouched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BufferTooSmall {
    /// The length of the whole line.
    pub required: usize,
    pub available: usize,
}

impl fmt::Display for BufferTooSmall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "output buffer too small: need {} bytes, have {}",
            self.required, self.available
        )
    }
}

impl Error for BufferTooSmall {}

/// Why [`decode_output`] rejected its input.
///
/// `offset` is the index of the backslash that starts the bad escape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DecodeError {
    /// Fewer than three bytes follow the backslash.
    TruncatedEscape { offset: usize },
    /// The three bytes after the backslash are not all octal digits.
    InvalidOctalEscape { offset: usize, digits: [u8; 3] },
    /// The escape is above `\377`, the largest byte.
    OctalOutOfRange { offset: usize, digits: [u8; 3] },
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TruncatedEscape { offset } => {
                write!(f, "truncated escape at byte offset {offset}")
            }
            Self::InvalidOctalEscape { offset, digits } => write!(
                f,
                "invalid octal escape at byte offset {offset}: {:02x} {:02x} {:02x}",
                digits[0], digits[1], digits[2]
            ),
            Self::OctalOutOfRange { offset, digits } => write!(
                f,
                "octal escape out of byte range at byte offset {offset}: \\{}{}{}",
                char::from(digits[0]),
                char::from(digits[1]),
                char::from(digits[2])
            ),
        }
    }
}

impl Error for DecodeError {}

#[inline]
const fn needs_escape(byte: u8) -> bool {
    byte < b' ' || byte == b'\\'
}

#[inline]
fn plain_run_len(bytes: &[u8]) -> usize {
    let (chunks, tail) = bytes.as_chunks::<32>();
    for (chunk_idx, chunk) in chunks.iter().enumerate() {
        let mut has_escape = false;
        for &byte in chunk {
            has_escape |= needs_escape(byte);
        }
        if has_escape {
            for (lane, &byte) in chunk.iter().enumerate() {
                if needs_escape(byte) {
                    return chunk_idx * 32 + lane;
                }
            }
        }
    }
    let base = chunks.len() * 32;
    for (lane, &byte) in tail.iter().enumerate() {
        if needs_escape(byte) {
            return base + lane;
        }
    }
    bytes.len()
}

/// Escape pane output the way tmux does on an `%output` line.
///
/// Bytes below space and the backslash become `\ooo`, three octal digits.
/// Every other byte is copied as it is, bytes that are not ASCII included.
///
/// It encodes as much of `input` as fits in `output` and never writes half an
/// escape, so [`EncodeCounts::consumed`] can be less than `input.len()`. Call
/// it again with the rest. An output of [`OUTPUT_ESCAPE_LEN_MAX`] bytes for
/// each byte of input takes any input whole. With less room than one escape
/// it may consume nothing, so a loop needs an output at least that large.
///
/// ```
/// use multiplexer_control::{EncodeCounts, encode_output};
///
/// let mut out = [0u8; 16];
/// let counts = encode_output(b"a\\b\r\n", &mut out);
/// assert_eq!(counts, EncodeCounts { consumed: 5, written: 14 });
/// assert_eq!(&out[..counts.written], b"a\\134b\\015\\012");
///
/// let mut small = [0u8; 4];
/// let counts = encode_output(b"ab\n", &mut small);
/// assert_eq!(counts, EncodeCounts { consumed: 2, written: 2 });
/// ```
pub fn encode_output(input: &[u8], output: &mut [u8]) -> EncodeCounts {
    let mut in_pos = 0usize;
    let mut out_pos = 0usize;

    while in_pos < input.len() && out_pos < output.len() {
        let in_rest = &input[in_pos..];
        let out_rest = &mut output[out_pos..];

        if needs_escape(in_rest[0]) {
            let (out_quads, _) = out_rest.as_chunks_mut::<OUTPUT_ESCAPE_LEN_MAX>();
            if out_quads.is_empty() {
                break;
            }
            let mut esc_count = 0usize;
            for (&byte, dst) in in_rest.iter().zip(out_quads.iter_mut()) {
                if !needs_escape(byte) {
                    break;
                }
                *dst = ESCAPE_TABLE[usize::from(byte)];
                esc_count += 1;
            }
            in_pos += esc_count;
            out_pos += esc_count * OUTPUT_ESCAPE_LEN_MAX;
        } else {
            let limit = in_rest.len().min(out_rest.len());
            let run = plain_run_len(&in_rest[..limit]);
            out_rest[..run].copy_from_slice(&in_rest[..run]);
            in_pos += run;
            out_pos += run;
        }
    }

    assert!(
        in_pos <= input.len(),
        "consumed {in_pos} past input len {}",
        input.len()
    );
    assert!(
        out_pos <= output.len(),
        "written {out_pos} past output len {}",
        output.len()
    );
    if in_pos < input.len() {
        let remaining_out = output.len() - out_pos;
        let next_needed = if needs_escape(input[in_pos]) {
            OUTPUT_ESCAPE_LEN_MAX
        } else {
            1
        };
        assert!(
            remaining_out < next_needed,
            "stopped with {remaining_out} output bytes available for {next_needed}-byte next item"
        );
    }

    EncodeCounts {
        consumed: in_pos,
        written: out_pos,
    }
}

/// Write the start of an `%output` line and return its length.
///
/// For pane 7 that is `%output %7 `. The line still needs its data from
/// [`encode_output`] and a newline. [`write_output_line`] writes all three.
///
/// # Errors
///
/// Returns [`BufferTooSmall`] and leaves `output` untouched when the header
/// does not fit. A buffer of [`OUTPUT_HEADER_LEN_MAX`] bytes always fits.
pub fn write_output_header(pane: PaneId, output: &mut [u8]) -> Result<usize, BufferTooSmall> {
    let mut pane_buf = [0u8; U32_DECIMAL_LEN_MAX];
    let pane_digits = format_u32(pane.raw(), &mut pane_buf);
    let prefix = b"%output %";
    let required = prefix.len() + pane_digits.len() + 1;
    let available = output.len();
    if available < required {
        return Err(BufferTooSmall {
            required,
            available,
        });
    }
    let prefix_end = prefix.len();
    let digits_end = prefix_end + pane_digits.len();
    output[..prefix_end].copy_from_slice(prefix);
    output[prefix_end..digits_end].copy_from_slice(pane_digits);
    output[digits_end] = b' ';
    Ok(required)
}

/// Same as [`write_output_header`], but for an `%extended-output` line.
///
/// tmux sends this form to a client that set the `pause-after` flag. It
/// carries `age_ms`, how long the data waited before it was sent. For pane 7
/// and 250 ms that is `%extended-output %7 250 : `.
///
/// # Errors
///
/// Returns [`BufferTooSmall`] and leaves `output` untouched when the header
/// does not fit. A buffer of [`EXTENDED_OUTPUT_HEADER_LEN_MAX`] bytes always
/// fits.
pub fn write_extended_output_header(
    pane: PaneId,
    age_ms: u64,
    output: &mut [u8],
) -> Result<usize, BufferTooSmall> {
    let mut pane_buf = [0u8; U32_DECIMAL_LEN_MAX];
    let mut age_buf = [0u8; U64_DECIMAL_LEN_MAX];
    let pane_digits = format_u32(pane.raw(), &mut pane_buf);
    let age_digits = format_u64(age_ms, &mut age_buf);
    let prefix = b"%extended-output %";
    let suffix = b" : ";
    let required = prefix.len() + pane_digits.len() + 1 + age_digits.len() + suffix.len();
    let available = output.len();
    if available < required {
        return Err(BufferTooSmall {
            required,
            available,
        });
    }
    let mut pos = 0usize;
    output[pos..pos + prefix.len()].copy_from_slice(prefix);
    pos += prefix.len();
    output[pos..pos + pane_digits.len()].copy_from_slice(pane_digits);
    pos += pane_digits.len();
    output[pos] = b' ';
    pos += 1;
    output[pos..pos + age_digits.len()].copy_from_slice(age_digits);
    pos += age_digits.len();
    output[pos..pos + suffix.len()].copy_from_slice(suffix);
    pos += suffix.len();
    assert_eq!(pos, required);
    Ok(required)
}

/// Write a whole `%output` line for `data` and return its length.
///
/// ```
/// use multiplexer_control::{PaneId, write_output_line};
///
/// let mut line = [0u8; 64];
/// let len = write_output_line(PaneId::new(7), b"ok\r\n", &mut line)?;
/// assert_eq!(&line[..len], b"%output %7 ok\\015\\012\n");
///
/// let mut short = [0u8; 16];
/// let error = write_output_line(PaneId::new(7), b"ok\r\n", &mut short);
/// assert_eq!(error.unwrap_err().required, 22);
/// # Ok::<(), multiplexer_control::BufferTooSmall>(())
/// ```
///
/// # Errors
///
/// Returns [`BufferTooSmall`] and leaves `output` untouched when the line
/// does not fit. A buffer of
/// `OUTPUT_HEADER_LEN_MAX + data.len() * OUTPUT_ESCAPE_LEN_MAX + 1` bytes
/// always fits.
pub fn write_output_line(
    pane: PaneId,
    data: &[u8],
    output: &mut [u8],
) -> Result<usize, BufferTooSmall> {
    let mut header = [0u8; OUTPUT_HEADER_LEN_MAX];
    let header_len = write_output_header(pane, &mut header)
        .expect("OUTPUT_HEADER_LEN_MAX holds any %output header");
    write_output_line_with_header(&header[..header_len], data, output)
}

/// Same as [`write_output_line`], but for an `%extended-output` line.
///
/// [`write_extended_output_header`] says what `age_ms` is.
///
/// # Errors
///
/// Returns [`BufferTooSmall`] and leaves `output` untouched when the line
/// does not fit. A buffer of
/// `EXTENDED_OUTPUT_HEADER_LEN_MAX + data.len() * OUTPUT_ESCAPE_LEN_MAX + 1`
/// bytes always fits.
pub fn write_extended_output_line(
    pane: PaneId,
    age_ms: u64,
    data: &[u8],
    output: &mut [u8],
) -> Result<usize, BufferTooSmall> {
    let mut header = [0u8; EXTENDED_OUTPUT_HEADER_LEN_MAX];
    let header_len = write_extended_output_header(pane, age_ms, &mut header)
        .expect("EXTENDED_OUTPUT_HEADER_LEN_MAX holds any %extended-output header");
    write_output_line_with_header(&header[..header_len], data, output)
}

fn write_output_line_with_header(
    header: &[u8],
    data: &[u8],
    output: &mut [u8],
) -> Result<usize, BufferTooSmall> {
    let available = output.len();
    let worst_case = data
        .len()
        .checked_mul(OUTPUT_ESCAPE_LEN_MAX)
        .and_then(|bytes| bytes.checked_add(header.len()))
        .and_then(|bytes| bytes.checked_add(1));

    if worst_case.is_some_and(|max| available >= max) {
        output[..header.len()].copy_from_slice(header);
        let counts = encode_output(data, &mut output[header.len()..available - 1]);
        assert_eq!(counts.consumed, data.len());
        let end = header.len() + counts.written;
        output[end] = b'\n';
        return Ok(end + 1);
    }

    let required = encoded_output_len(data)
        .and_then(|len| len.checked_add(header.len()))
        .and_then(|len| len.checked_add(1))
        .unwrap_or(usize::MAX);
    if available < required {
        return Err(BufferTooSmall {
            required,
            available,
        });
    }

    output[..header.len()].copy_from_slice(header);
    let counts = encode_output(data, &mut output[header.len()..required - 1]);
    assert_eq!(counts.consumed, data.len());
    assert_eq!(header.len() + counts.written + 1, required);
    output[required - 1] = b'\n';
    Ok(required)
}

fn encoded_output_len(data: &[u8]) -> Option<usize> {
    let mut escaped = 0usize;
    for &byte in data {
        escaped += usize::from(needs_escape(byte));
    }
    escaped
        .checked_mul(OUTPUT_ESCAPE_LEN_MAX - 1)
        .and_then(|extra| extra.checked_add(data.len()))
}

/// Undo [`encode_output`]: turn every `\ooo` back into its byte.
///
/// This is the client's side of the format, and it allocates the result.
///
/// ```
/// use multiplexer_control::decode_output;
///
/// assert_eq!(decode_output(b"ok\\015\\012")?, b"ok\r\n");
/// # Ok::<(), multiplexer_control::DecodeError>(())
/// ```
///
/// # Errors
///
/// Returns a [`DecodeError`] for a backslash that is not followed by three
/// octal digits of `377` or less.
pub fn decode_output(encoded: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let mut out = Vec::with_capacity(encoded.len());
    decode_output_into(encoded, &mut out)?;
    Ok(out)
}

/// Same as [`decode_output`], but appends to a `Vec` you reuse.
///
/// # Errors
///
/// Returns a [`DecodeError`] as [`decode_output`] does, and leaves `out` as it
/// was.
pub fn decode_output_into(encoded: &[u8], out: &mut Vec<u8>) -> Result<(), DecodeError> {
    let start_len = out.len();
    let mut pos = 0usize;
    while pos < encoded.len() {
        let rest = &encoded[pos..];
        let plain = rest.iter().position(|&b| b == b'\\').unwrap_or(rest.len());
        out.extend_from_slice(&rest[..plain]);
        pos += plain;
        if pos == encoded.len() {
            break;
        }
        let Some((&digits, _)) = encoded[pos + 1..].split_first_chunk::<3>() else {
            out.truncate(start_len);
            return Err(DecodeError::TruncatedEscape { offset: pos });
        };
        let byte = match decode_octal_triplet(pos, digits) {
            Ok(byte) => byte,
            Err(error) => {
                out.truncate(start_len);
                return Err(error);
            }
        };
        out.push(byte);
        pos += OUTPUT_ESCAPE_LEN_MAX;
    }
    Ok(())
}

fn decode_octal_triplet(offset: usize, digits: [u8; 3]) -> Result<u8, DecodeError> {
    let [d0, d1, d2] = digits;
    if !(b'0'..=b'7').contains(&d0) || !(b'0'..=b'7').contains(&d1) || !(b'0'..=b'7').contains(&d2)
    {
        return Err(DecodeError::InvalidOctalEscape { offset, digits });
    }
    let value = u16::from(d0 - b'0') * 64 + u16::from(d1 - b'0') * 8 + u16::from(d2 - b'0');
    u8::try_from(value).map_err(|_| DecodeError::OctalOutOfRange { offset, digits })
}
