use multiplexer_text::vis;

pub(crate) fn ascii_lower(byte: u8) -> u8 {
    if byte.is_ascii_uppercase() {
        byte + 32
    } else {
        byte
    }
}

pub(crate) fn ascii_upper(byte: u8) -> u8 {
    if byte.is_ascii_lowercase() {
        byte - 32
    } else {
        byte
    }
}

pub(crate) const fn is_ascii_space(byte: u8) -> bool {
    matches!(byte, b' ' | 9..=13)
}

pub(crate) fn strtonum(input: &[u8], low: i64, high: i64) -> Option<i64> {
    strtonum_checked(input, low, high).ok()
}

pub(crate) fn strtonum_checked(input: &[u8], low: i64, high: i64) -> Result<i64, &'static [u8]> {
    if low > high {
        return Err(b"invalid");
    }
    let mut index = 0usize;
    while index < input.len() && is_ascii_space(input[index]) {
        index += 1;
    }
    let rest = &input[index..];
    let (negative, digits) = match rest.first().copied() {
        Some(b'-') => (true, &rest[1..]),
        Some(b'+') => (false, &rest[1..]),
        _ => (false, rest),
    };
    if digits.is_empty() {
        return Err(b"invalid");
    }
    let mut magnitude: u64 = 0;
    let limit: u64 = if negative {
        9_223_372_036_854_775_808
    } else {
        9_223_372_036_854_775_807
    };
    let mut overflow = false;
    for &byte in digits {
        if !byte.is_ascii_digit() {
            return Err(b"invalid");
        }
        let digit = u64::from(byte - b'0');
        match magnitude
            .checked_mul(10)
            .and_then(|value| value.checked_add(digit))
        {
            Some(next) if next <= limit => magnitude = next,
            _ => overflow = true,
        }
    }
    if overflow {
        return Err(if negative { b"too small" } else { b"too large" });
    }
    let value = if negative {
        if magnitude == 9_223_372_036_854_775_808 {
            i64::MIN
        } else {
            -i64::try_from(magnitude).map_err(|_| b"too small".as_slice())?
        }
    } else {
        i64::try_from(magnitude).map_err(|_| b"too large".as_slice())?
    };
    if value < low {
        return Err(b"too small");
    }
    if value > high {
        return Err(b"too large");
    }
    Ok(value)
}

pub(crate) fn truth(value: &[u8]) -> bool {
    !value.is_empty() && value != b"0"
}

pub(crate) fn push_decimal_i128(value: i128, out: &mut Vec<u8>) {
    let mut buf = [0u8; 40];
    let mut len = 0usize;
    let negative = value < 0;
    let mut mag = value.unsigned_abs();
    if mag == 0 {
        out.push(b'0');
        return;
    }
    while mag > 0 {
        buf[len] = b'0' + u8::try_from(mag % 10).unwrap_or(0);
        mag /= 10;
        len += 1;
    }
    if negative {
        out.push(b'-');
    }
    for &digit in buf[..len].iter().rev() {
        out.push(digit);
    }
}

pub(crate) fn push_decimal_u64(mut value: u64, out: &mut Vec<u8>) {
    if value == 0 {
        out.push(b'0');
        return;
    }
    let mut buf = [0u8; 20];
    let mut pos = 20usize;
    while value > 0 {
        pos -= 1;
        buf[pos] = b'0' + u8::try_from(value % 10).unwrap_or(0);
        value /= 10;
    }
    out.extend_from_slice(&buf[pos..]);
}

pub(crate) fn push_decimal_i64(value: i64, out: &mut Vec<u8>) {
    if value < 0 {
        out.push(b'-');
    }
    push_decimal_u64(value.unsigned_abs(), out);
}

pub(crate) fn push_decimal_u32(value: u32, out: &mut Vec<u8>) {
    push_decimal_u64(u64::from(value), out);
}

pub(crate) fn push_decimal_pad(width: usize, fill: u8, value: i128, out: &mut Vec<u8>) {
    let start = out.len();
    push_decimal_i128(value, out);
    let written = out.len() - start;
    if written < width {
        let pad = width - written;
        out.splice(start..start, std::iter::repeat_n(fill, pad));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PathSlice {
    Dot,
    Slash,
    DoubleSlash,
    Sub { start: usize, end: usize },
}

pub(crate) fn basename_slice(input: &[u8]) -> PathSlice {
    if input.is_empty() {
        return PathSlice::Dot;
    }
    let mut end = input.len();
    while end > 0 && input[end - 1] == b'/' {
        end -= 1;
    }
    if end == 0 {
        return PathSlice::Slash;
    }
    let trimmed = &input[..end];
    let start = trimmed
        .iter()
        .rposition(|&byte| byte == b'/')
        .map_or(0, |pos| pos + 1);
    PathSlice::Sub { start, end }
}

pub(crate) fn dirname_slice(input: &[u8]) -> PathSlice {
    let mut end = input.len();
    while end > 0 && input[end - 1] == b'/' {
        end -= 1;
    }
    let trimmed = &input[..end];
    let Some(slash) = trimmed.iter().rposition(|&byte| byte == b'/') else {
        if input == b"//" {
            return PathSlice::DoubleSlash;
        }
        if input.is_empty() || !trimmed.is_empty() {
            return PathSlice::Dot;
        }
        return PathSlice::Slash;
    };
    let containing = &trimmed[..=slash];
    if containing == b"//" {
        return PathSlice::DoubleSlash;
    }
    let mut dir_end = containing.len();
    while dir_end > 0 && containing[dir_end - 1] == b'/' {
        dir_end -= 1;
    }
    if dir_end == 0 {
        PathSlice::Slash
    } else {
        PathSlice::Sub {
            start: 0,
            end: dir_end,
        }
    }
}

pub(crate) fn quote_shell_into(input: &[u8], out: &mut Vec<u8>) {
    for &byte in input {
        if b"|&;<>(){}`$\\\"'*?[# =%\n\t".contains(&byte) {
            out.push(b'\\');
        }
        out.push(byte);
    }
}

pub(crate) fn quote_single_into(input: &[u8], out: &mut Vec<u8>) {
    out.push(b'\'');
    for &byte in input {
        if byte == b'\'' {
            out.extend_from_slice(b"'\\''");
        } else {
            out.push(byte);
        }
    }
    out.push(b'\'');
}

pub(crate) fn quote_style_into(input: &[u8], out: &mut Vec<u8>) {
    for &byte in input {
        if byte == b'#' {
            out.push(b'#');
        }
        out.push(byte);
    }
}

pub(crate) fn quote_argument_into(input: &[u8], out: &mut Vec<u8>) {
    vis::escape_into(input, out);
}
