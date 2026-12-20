pub(crate) const U32_DECIMAL_LEN_MAX: usize = 10;
pub(crate) const U64_DECIMAL_LEN_MAX: usize = 20;
pub(crate) const I64_DECIMAL_LEN_MAX: usize = 20;

pub(crate) const fn u32_decimal_len(value: u32) -> usize {
    if value < 10 {
        1
    } else if value < 100 {
        2
    } else if value < 1_000 {
        3
    } else if value < 10_000 {
        4
    } else if value < 100_000 {
        5
    } else if value < 1_000_000 {
        6
    } else if value < 10_000_000 {
        7
    } else if value < 100_000_000 {
        8
    } else if value < 1_000_000_000 {
        9
    } else {
        10
    }
}

pub(crate) fn format_u32(value: u32, buffer: &mut [u8; U32_DECIMAL_LEN_MAX]) -> &[u8] {
    let mut remaining = value;
    let mut pos = buffer.len();
    loop {
        pos -= 1;
        let digit = u8::try_from(remaining.rem_euclid(10)).expect("decimal remainder fits in u8");
        buffer[pos] = b'0' + digit;
        remaining = remaining.div_euclid(10);
        if remaining == 0 {
            break;
        }
    }
    &buffer[pos..]
}

pub(crate) fn format_u64(value: u64, buffer: &mut [u8; U64_DECIMAL_LEN_MAX]) -> &[u8] {
    let mut remaining = value;
    let mut pos = buffer.len();
    loop {
        pos -= 1;
        let digit = u8::try_from(remaining.rem_euclid(10)).expect("decimal remainder fits in u8");
        buffer[pos] = b'0' + digit;
        remaining = remaining.div_euclid(10);
        if remaining == 0 {
            break;
        }
    }
    &buffer[pos..]
}

pub(crate) fn format_i64(value: i64, buffer: &mut [u8; I64_DECIMAL_LEN_MAX]) -> &[u8] {
    let mut remaining = value.unsigned_abs();
    let mut pos = buffer.len();
    loop {
        pos -= 1;
        let digit = u8::try_from(remaining.rem_euclid(10)).expect("decimal remainder fits in u8");
        buffer[pos] = b'0' + digit;
        remaining = remaining.div_euclid(10);
        if remaining == 0 {
            break;
        }
    }
    if value < 0 {
        pos -= 1;
        buffer[pos] = b'-';
    }
    &buffer[pos..]
}
