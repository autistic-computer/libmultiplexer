use multiplexer_text::colour::{Colour, FLAG_256, FLAG_RGB, FLAG_THEME};

use crate::scalar::push_decimal_i64;

const THEME_DEFAULTS: &[i32; 10] = &[0, 7, 7, 0, 2, 3, 1, 4, 6, 5];

const PALETTE_16: &[u32; 16] = &[
    0x00_0000, 0x80_0000, 0x00_8000, 0x80_8000, 0x00_0080, 0x80_0080, 0x00_8080, 0xc0_c0c0,
    0x80_8080, 0xff_0000, 0x00_ff00, 0xff_ff00, 0x00_00ff, 0xff_00ff, 0x00_ffff, 0xff_ffff,
];

fn palette_rgb(index: u32) -> u32 {
    if let Some(&rgb) = PALETTE_16.get(index as usize) {
        return rgb;
    }
    if index < 232 {
        let level = |x: u32| if x == 0 { 0 } else { 55 + 40 * x };
        let cube = index - 16;
        let r = level(cube / 36);
        let g = level((cube / 6) % 6);
        let b = level(cube % 6);
        return (r << 16) | (g << 8) | b;
    }
    (8 + 10 * (index - 232)) * 0x01_0101
}

fn has_flag(colour: i32, flag: u32) -> bool {
    (colour.cast_unsigned() & flag) != 0
}

fn push_hex_rgb(rgb: u32, out: &mut Vec<u8>) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for shift in [20u32, 16, 12, 8, 4, 0] {
        let digit = ((rgb >> shift) & 0xf) as usize;
        out.push(HEX[digit]);
    }
}

pub(crate) fn force_rgb_into(colour: Colour, out: &mut Vec<u8>) {
    let value = colour.raw();
    let rgb = if has_flag(value, FLAG_RGB) {
        Some(value.cast_unsigned() & 0xff_ffff)
    } else if has_flag(value, FLAG_256) {
        Some(palette_rgb(value.cast_unsigned() & 0xff))
    } else if (0..=7).contains(&value) {
        Some(palette_rgb(value.cast_unsigned()))
    } else if (90..=97).contains(&value) {
        Some(palette_rgb((value - 82).cast_unsigned()))
    } else {
        None
    };
    if let Some(rgb) = rgb {
        push_hex_rgb(rgb, out);
    }
}

pub(crate) fn to_sgr_into(
    theme: impl Fn(u32) -> Option<i32>,
    background: bool,
    input: &[u8],
    out: &mut Vec<u8>,
) {
    if input.eq_ignore_ascii_case(b"none") {
        out.extend_from_slice(b"\x1b[0m");
        return;
    }
    let Some(parsed) = Colour::parse(input) else {
        return;
    };
    let mut value = parsed.raw();
    if has_flag(value, FLAG_THEME) {
        let index = value.cast_unsigned() & 0xff;
        value = theme(index)
            .or_else(|| THEME_DEFAULTS.get(index as usize).copied())
            .unwrap_or(Colour::DEFAULT.raw());
    }
    let offset: i64 = if background { 40 } else { 30 };
    let mut params = [0i64; 5];
    let count: usize = if value == Colour::DEFAULT.raw() || value == Colour::TERMINAL.raw() {
        params[0] = offset + 9;
        1
    } else if has_flag(value, FLAG_RGB) {
        let bits = value.cast_unsigned();
        params[0] = offset + 8;
        params[1] = 2;
        params[2] = i64::from((bits >> 16) & 0xff);
        params[3] = i64::from((bits >> 8) & 0xff);
        params[4] = i64::from(bits & 0xff);
        5
    } else if has_flag(value, FLAG_256) {
        params[0] = offset + 8;
        params[1] = 5;
        params[2] = i64::from(value.cast_unsigned() & 0xff);
        3
    } else if (0..=7).contains(&value) {
        params[0] = offset + i64::from(value);
        1
    } else if (90..=97).contains(&value) {
        params[0] = offset + i64::from(value) - 30;
        1
    } else {
        0
    };
    if count == 0 {
        return;
    }
    out.extend_from_slice(b"\x1b[");
    for (idx, &param) in params[..count].iter().enumerate() {
        if idx > 0 {
            out.push(b';');
        }
        push_decimal_i64(param, out);
    }
    out.push(b'm');
}
