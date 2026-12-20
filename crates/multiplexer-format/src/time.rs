use crate::scalar::{
    ascii_lower, ascii_upper, push_decimal_i128, push_decimal_pad, push_decimal_u32,
};
use crate::syntax::c_string;
use crate::types::{FORMAT_STRFTIME_PREPASS_BYTES_MAX, Flags, Lookup, OutsideReason, TimeZone};

const SHORT_MONTHS: [&[u8]; 12] = [
    b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov", b"Dec",
];

const FULL_MONTHS: [&[u8]; 12] = [
    b"January",
    b"February",
    b"March",
    b"April",
    b"May",
    b"June",
    b"July",
    b"August",
    b"September",
    b"October",
    b"November",
    b"December",
];

const SHORT_WEEKDAYS: [&[u8]; 7] = [b"Sun", b"Mon", b"Tue", b"Wed", b"Thu", b"Fri", b"Sat"];

const FULL_WEEKDAYS: [&[u8]; 7] = [
    b"Sunday",
    b"Monday",
    b"Tuesday",
    b"Wednesday",
    b"Thursday",
    b"Friday",
    b"Saturday",
];

const PRIOR_DAYS: [i128; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];

#[derive(Clone, Copy, Debug)]
pub(crate) struct Calendar {
    pub(crate) year: i128,
    pub(crate) month: usize,
    pub(crate) day: usize,
    pub(crate) weekday: usize,
    pub(crate) hour: i128,
    pub(crate) minute: i128,
    pub(crate) second: i128,
}

impl Calendar {
    pub(crate) fn from_seconds(time: i128) -> Self {
        let days = time.div_euclid(86_400);
        let epoch = days + 719_468;
        let era = epoch.div_euclid(146_097);
        let day_of_era = epoch.rem_euclid(146_097);
        let year_of_era =
            (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let march_month = (5 * day_of_year + 2) / 153;
        let month_i = if march_month < 10 {
            march_month + 3
        } else {
            march_month - 9
        };
        let year = year_of_era + era * 400 + i128::from(month_i <= 2);
        let day_i = day_of_year - (153 * march_month + 2) / 5 + 1;
        let weekday_i = (days + 4).rem_euclid(7);
        let rem_day = time.rem_euclid(86_400);
        Self {
            year,
            month: usize::try_from(month_i).unwrap_or(1),
            day: usize::try_from(day_i).unwrap_or(1),
            weekday: usize::try_from(weekday_i).unwrap_or(0),
            hour: rem_day / 3_600,
            minute: (rem_day % 3_600) / 60,
            second: rem_day % 60,
        }
    }

    pub(crate) fn is_valid(&self) -> bool {
        let shifted = self.year - 1900;
        (-2_147_483_648..=2_147_483_647).contains(&shifted)
    }

    fn month_name(&self) -> &'static [u8] {
        SHORT_MONTHS
            .get(self.month.saturating_sub(1))
            .copied()
            .unwrap_or(b"")
    }

    fn full_month_name(&self) -> &'static [u8] {
        FULL_MONTHS
            .get(self.month.saturating_sub(1))
            .copied()
            .unwrap_or(b"")
    }

    fn weekday_name(&self) -> &'static [u8] {
        SHORT_WEEKDAYS.get(self.weekday).copied().unwrap_or(b"")
    }

    fn full_weekday_name(&self) -> &'static [u8] {
        FULL_WEEKDAYS.get(self.weekday).copied().unwrap_or(b"")
    }
}

pub(crate) fn signed_time_difference(now: i64, seconds: i64) -> i64 {
    now.wrapping_sub(seconds)
}

pub(crate) fn relative_time_into(age: i64, out: &mut Vec<u8>) {
    let days = (age / 86_400).rem_euclid(4_294_967_296);
    let hours = ((age % 86_400) / 3_600).rem_euclid(4_294_967_296);
    let minutes = ((age % 3_600) / 60).rem_euclid(4_294_967_296);
    let seconds = (age % 60).rem_euclid(4_294_967_296);
    let push_unit = |value: i64, suffix: u8, out: &mut Vec<u8>| {
        if value != 0 {
            push_decimal_i128(i128::from(value), out);
            out.push(suffix);
        }
    };
    if days != 0 {
        push_unit(days, b'd', out);
        push_unit(hours, b'h', out);
    } else if hours != 0 {
        push_unit(hours, b'h', out);
        push_unit(minutes, b'm', out);
    } else if minutes != 0 {
        push_unit(minutes, b'm', out);
        push_unit(seconds, b's', out);
    } else {
        push_decimal_i128(i128::from(seconds), out);
        out.push(b's');
    }
}

pub(crate) fn pretty_time_into(now_local: i128, sec_local: i128, out: &mut Vec<u8>) {
    let max_local = now_local.max(sec_local);
    let current = Calendar::from_seconds(max_local);
    let time = Calendar::from_seconds(sec_local);
    if !current.is_valid() || !time.is_valid() {
        return;
    }
    let age = (max_local - sec_local + 9_223_372_036_854_775_808)
        .rem_euclid(18_446_744_073_709_551_616)
        - 9_223_372_036_854_775_808;
    if age < 86_400 {
        push_decimal_pad(2, b'0', time.hour, out);
        out.push(b':');
        push_decimal_pad(2, b'0', time.minute, out);
    } else if (time.year == current.year && time.month == current.month) || age < 28 * 86_400 {
        out.extend_from_slice(time.weekday_name());
        push_decimal_pad(2, b'0', i128::try_from(time.day).unwrap_or(0), out);
    } else if (time.year == current.year && time.month < current.month)
        || (time.year == current.year - 1 && time.month > current.month)
    {
        push_decimal_pad(2, b'0', i128::try_from(time.day).unwrap_or(0), out);
        out.extend_from_slice(time.month_name());
    } else {
        out.extend_from_slice(time.month_name());
        push_decimal_pad(2, b'0', time.year.rem_euclid(100), out);
    }
}

pub(crate) fn ctime_into(sec_local: i128, out: &mut Vec<u8>) -> bool {
    let time = Calendar::from_seconds(sec_local);
    if !time.is_valid() || time.year < -999 || time.year > 9999 {
        return false;
    }
    out.extend_from_slice(time.weekday_name());
    out.push(b' ');
    out.extend_from_slice(time.month_name());
    out.push(b' ');
    push_decimal_pad(2, b' ', i128::try_from(time.day).unwrap_or(0), out);
    out.push(b' ');
    push_decimal_pad(2, b'0', time.hour, out);
    out.push(b':');
    push_decimal_pad(2, b'0', time.minute, out);
    out.push(b':');
    push_decimal_pad(2, b'0', time.second, out);
    out.push(b' ');
    push_decimal_i128(time.year, out);
    true
}

fn leap_year(year: i128) -> bool {
    year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0)
}

fn year_length(year: i128) -> i128 {
    if leap_year(year) { 366 } else { 365 }
}

fn year_day(date: &Calendar) -> i128 {
    let prior = PRIOR_DAYS
        .get(date.month.saturating_sub(1))
        .copied()
        .unwrap_or(0);
    let day_offset = i128::try_from(date.day.saturating_sub(1)).unwrap_or(0);
    prior + day_offset + i128::from(date.month > 2 && leap_year(date.year))
}

fn calendar_year(year: i128) -> i128 {
    (year + 2_147_483_648).rem_euclid(4_294_967_296) - 2_147_483_648
}

fn iso_days(ordinal: i128, weekday: i128) -> i128 {
    ordinal - (ordinal - weekday + 4).rem_euclid(7) + 3
}

fn iso_week(date: &Calendar) -> (i128, i128) {
    let year = calendar_year(date.year);
    let ordinal = year_day(date);
    let weekday = i128::try_from(date.weekday).unwrap_or(0);
    let days = iso_days(ordinal, weekday);
    if days < 0 {
        let prev_year = calendar_year(year - 1);
        (
            prev_year,
            iso_days(ordinal + year_length(prev_year), weekday).div_euclid(7) + 1,
        )
    } else {
        let next = iso_days(ordinal - year_length(year), weekday);
        if next >= 0 {
            (calendar_year(year + 1), next.div_euclid(7) + 1)
        } else {
            (year, days.div_euclid(7) + 1)
        }
    }
}

#[derive(Clone, Copy, Default)]
struct TimeSpec {
    padding: u8,
    upper: bool,
    swap_case: bool,
    width: usize,
    modifier: u8,
}

fn parse_time_spec(input: &[u8]) -> (TimeSpec, usize) {
    let mut spec = TimeSpec::default();
    let mut index = 0usize;
    while let Some(&byte) = input.get(index) {
        if !matches!(byte, b'_' | b'-' | b'0' | b'^' | b'#') {
            break;
        }
        if byte == b'^' {
            spec.upper = true;
        } else if byte == b'#' {
            spec.swap_case = true;
        } else {
            spec.padding = byte;
        }
        index += 1;
    }
    let mut width = 0u64;
    while let Some(&byte) = input.get(index) {
        if !byte.is_ascii_digit() {
            break;
        }
        width = width
            .saturating_mul(10)
            .saturating_add(u64::from(byte - b'0'))
            .min(2_147_483_647);
        index += 1;
    }
    spec.width = usize::try_from(width).unwrap_or(2_147_483_647);
    if let Some(&code) = input.get(index)
        && (code == b'E' || code == b'O')
    {
        spec.modifier = code;
        index += 1;
    }
    (spec, index)
}

struct TimeEmitter<'a> {
    out: &'a mut Vec<u8>,
    budget: usize,
    complete: bool,
}

impl TimeEmitter<'_> {
    fn emit_chunk(&mut self, leading: &[u8], text: &[u8], width: usize, fill: u8) -> bool {
        if !self.complete {
            return false;
        }
        let needed = leading.len().saturating_add(width.max(text.len()));
        if needed > self.budget {
            self.complete = false;
            return false;
        }
        self.budget -= needed;
        self.out.extend_from_slice(leading);
        let pad = width.saturating_sub(text.len());
        self.out.resize(self.out.len() + pad, fill);
        self.out.extend_from_slice(text);
        true
    }

    fn emit_text(&mut self, spec: TimeSpec, text: &[u8], lower: bool, upper: bool) -> bool {
        if !self.complete {
            return false;
        }
        let needed = spec.width.max(text.len());
        if needed > self.budget {
            self.complete = false;
            return false;
        }
        self.budget -= needed;
        let fill = if spec.padding == b'0' { b'0' } else { b' ' };
        let pad = spec.width.saturating_sub(text.len());
        self.out.resize(self.out.len() + pad, fill);
        if lower {
            for &byte in text {
                self.out.push(ascii_lower(byte));
            }
        } else if spec.upper || upper {
            for &byte in text {
                self.out.push(ascii_upper(byte));
            }
        } else {
            self.out.extend_from_slice(text);
        }
        true
    }

    fn emit_number(&mut self, spec: TimeSpec, digits: usize, value: i128, space: bool) -> bool {
        let mut num_buf = [0u8; 40];
        let text = format_i128_stack(value, &mut num_buf);
        let width = digits.max(spec.width);
        if spec.padding == b'-' {
            return self.emit_text(spec, text, false, false);
        }
        if spec.padding == b'_' || (space && spec.padding != b'0') {
            let padding = width.saturating_sub(text.len());
            if !self.emit_chunk(&[], &[], padding, b' ') {
                return false;
            }
            let next_spec = TimeSpec {
                width: spec.width.saturating_sub(padding),
                ..spec
            };
            return self.emit_text(next_spec, text, false, false);
        }
        let (leading, body) = if value < 0 && text.len() < width {
            (&text[..1], &text[1..])
        } else {
            (&[][..], text)
        };
        self.emit_chunk(leading, body, width.saturating_sub(leading.len()), b'0')
    }
}

fn format_i128_stack(value: i128, buf: &mut [u8; 40]) -> &[u8] {
    if value == 0 {
        buf[39] = b'0';
        return &buf[39..];
    }
    let negative = value < 0;
    let mut mag = value.unsigned_abs();
    let mut pos = 40usize;
    while mag > 0 {
        pos -= 1;
        buf[pos] = b'0' + u8::try_from(mag % 10).unwrap_or(0);
        mag /= 10;
    }
    if negative {
        pos -= 1;
        buf[pos] = b'-';
    }
    &buf[pos..]
}

fn format_two_digits(value: i128) -> [u8; 2] {
    let v = value.rem_euclid(100);
    [
        b'0' + u8::try_from(v / 10).unwrap_or(0),
        b'0' + u8::try_from(v % 10).unwrap_or(0),
    ]
}

fn write_slice(buf: &mut [u8; 64], len: &mut usize, src: &[u8]) {
    let end = (*len + src.len()).min(buf.len());
    let copy_len = end - *len;
    buf[*len..end].copy_from_slice(&src[..copy_len]);
    *len = end;
}

fn emit_c_date(emit: &mut TimeEmitter<'_>, d: &Calendar, spec: TimeSpec, raw: &[u8]) {
    if spec.modifier == b'O' {
        emit.emit_text(spec, raw, false, false);
        return;
    }
    let mut buf = [0u8; 64];
    let mut len = 0usize;
    let mut num_buf = [0u8; 40];
    write_slice(&mut buf, &mut len, d.weekday_name());
    write_slice(&mut buf, &mut len, b" ");
    write_slice(&mut buf, &mut len, d.month_name());
    write_slice(&mut buf, &mut len, b" ");
    let day_val = i128::try_from(d.day).unwrap_or(0);
    let day_bytes = [
        if day_val < 10 {
            b' '
        } else {
            b'0' + u8::try_from(day_val / 10).unwrap_or(0)
        },
        b'0' + u8::try_from(day_val % 10).unwrap_or(0),
    ];
    write_slice(&mut buf, &mut len, &day_bytes);
    write_slice(&mut buf, &mut len, b" ");
    write_slice(&mut buf, &mut len, &format_two_digits(d.hour));
    write_slice(&mut buf, &mut len, b":");
    write_slice(&mut buf, &mut len, &format_two_digits(d.minute));
    write_slice(&mut buf, &mut len, b":");
    write_slice(&mut buf, &mut len, &format_two_digits(d.second));
    write_slice(&mut buf, &mut len, b" ");
    write_slice(
        &mut buf,
        &mut len,
        format_i128_stack(calendar_year(d.year), &mut num_buf),
    );
    emit.emit_text(spec, &buf[..len], false, false);
}

fn emit_iso_date(emit: &mut TimeEmitter<'_>, d: &Calendar, spec: TimeSpec, raw: &[u8]) {
    if spec.modifier != 0 {
        emit.emit_text(spec, raw, false, false);
        return;
    }
    let mut buf = [0u8; 64];
    let mut len = 0usize;
    let mut num_buf = [0u8; 40];
    write_slice(
        &mut buf,
        &mut len,
        format_i128_stack(calendar_year(d.year), &mut num_buf),
    );
    write_slice(&mut buf, &mut len, b"-");
    write_slice(
        &mut buf,
        &mut len,
        &format_two_digits(i128::try_from(d.month).unwrap_or(0)),
    );
    write_slice(&mut buf, &mut len, b"-");
    write_slice(
        &mut buf,
        &mut len,
        &format_two_digits(i128::try_from(d.day).unwrap_or(0)),
    );
    emit.emit_text(spec, &buf[..len], false, false);
}

fn emit_composite_conversion(
    emit: &mut TimeEmitter<'_>,
    d: &Calendar,
    spec: TimeSpec,
    raw: &[u8],
    code: u8,
) {
    let hour12 = (d.hour + 11).rem_euclid(12) + 1;
    let ampm = if d.hour < 12 { b"AM" } else { b"PM" };
    match code {
        b'c' => emit_c_date(emit, d, spec, raw),
        b'x' | b'D' => {
            if (code == b'x' && spec.modifier == b'O') || (code == b'D' && spec.modifier != 0) {
                emit.emit_text(spec, raw, false, false);
                return;
            }
            let m = format_two_digits(i128::try_from(d.month).unwrap_or(0));
            let day = format_two_digits(i128::try_from(d.day).unwrap_or(0));
            let y = format_two_digits(d.year.rem_euclid(100));
            emit.emit_text(
                spec,
                &[m[0], m[1], b'/', day[0], day[1], b'/', y[0], y[1]],
                false,
                false,
            );
        }
        b'F' => emit_iso_date(emit, d, spec, raw),
        b'R' => {
            let h = format_two_digits(d.hour);
            let m = format_two_digits(d.minute);
            emit.emit_text(spec, &[h[0], h[1], b':', m[0], m[1]], false, false);
        }
        b'r' => {
            let h = format_two_digits(hour12);
            let m = format_two_digits(d.minute);
            let s = format_two_digits(d.second);
            let clock = [
                h[0], h[1], b':', m[0], m[1], b':', s[0], s[1], b' ', ampm[0], ampm[1],
            ];
            emit.emit_text(spec, &clock, false, false);
        }
        b'X' | b'T' => {
            if code == b'X' && spec.modifier == b'O' {
                emit.emit_text(spec, raw, false, false);
                return;
            }
            let h = format_two_digits(d.hour);
            let m = format_two_digits(d.minute);
            let s = format_two_digits(d.second);
            emit.emit_text(
                spec,
                &[h[0], h[1], b':', m[0], m[1], b':', s[0], s[1]],
                false,
                false,
            );
        }
        _ => {
            emit.emit_text(spec, raw, false, false);
        }
    }
}

fn emit_no_era(emit: &mut TimeEmitter<'_>, spec: TimeSpec, raw: &[u8], digits: usize, value: i128) {
    if spec.modifier == b'E' {
        emit.emit_text(spec, raw, false, false);
    } else {
        emit.emit_number(spec, digits, value, false);
    }
}

fn emit_no_era_space(
    emit: &mut TimeEmitter<'_>,
    spec: TimeSpec,
    raw: &[u8],
    digits: usize,
    value: i128,
) {
    if spec.modifier == b'E' {
        emit.emit_text(spec, raw, false, false);
    } else {
        emit.emit_number(spec, digits, value, true);
    }
}

fn emit_numeric_conversion(
    emit: &mut TimeEmitter<'_>,
    zone: TimeZone<'_>,
    epoch: i64,
    d: &Calendar,
    spec: TimeSpec,
    raw: &[u8],
    code: u8,
) {
    let hour12 = (d.hour + 11).rem_euclid(12) + 1;
    let year = calendar_year(d.year);
    let weekday = i128::try_from(d.weekday).unwrap_or(0);
    let day = i128::try_from(d.day).unwrap_or(0);
    let month = i128::try_from(d.month).unwrap_or(0);
    match code {
        b'C' => {
            emit.emit_number(spec, 1, year.div_euclid(100), false);
        }
        b'd' => emit_no_era(emit, spec, raw, 2, day),
        b'e' => emit_no_era_space(emit, spec, raw, 2, day),
        b'H' => emit_no_era(emit, spec, raw, 2, d.hour),
        b'I' => emit_no_era(emit, spec, raw, 2, hour12),
        b'k' => emit_no_era_space(emit, spec, raw, 2, d.hour),
        b'l' => emit_no_era_space(emit, spec, raw, 2, hour12),
        b'j' => emit_no_era(emit, spec, raw, 3, year_day(d) + 1),
        b'M' => emit_no_era(emit, spec, raw, 2, d.minute),
        b'm' => emit_no_era(emit, spec, raw, 2, month),
        b'S' => emit_no_era(emit, spec, raw, 2, d.second),
        b's' => {
            let mut buf = [0u8; 40];
            emit.emit_text(
                spec,
                format_i128_stack(i128::from(epoch), &mut buf),
                false,
                false,
            );
        }
        b'u' => {
            emit.emit_number(spec, 1, (weekday + 6).rem_euclid(7) + 1, false);
        }
        b'U' => emit_no_era(
            emit,
            spec,
            raw,
            2,
            (year_day(d) - weekday + 7).div_euclid(7),
        ),
        b'V' => emit_no_era(emit, spec, raw, 2, iso_week(d).1),
        b'g' => emit_no_era(emit, spec, raw, 2, iso_week(d).0.rem_euclid(100)),
        b'G' => emit_no_era(emit, spec, raw, 1, iso_week(d).0),
        b'W' => emit_no_era(
            emit,
            spec,
            raw,
            2,
            (year_day(d) - (weekday + 6).rem_euclid(7) + 7).div_euclid(7),
        ),
        b'w' => emit_no_era(emit, spec, raw, 1, weekday),
        b'Y' if spec.modifier == b'O' => {
            emit.emit_text(spec, raw, false, false);
        }
        b'Y' => {
            emit.emit_number(spec, 1, year, false);
        }
        b'y' => {
            emit.emit_number(spec, 2, d.year.rem_euclid(100), false);
        }
        b'z' => {
            let minutes = i128::from(zone.offset_seconds.unsigned_abs() / 60);
            let sign = if zone.offset_seconds < 0 { b"-" } else { b"+" };
            if emit.emit_text(spec, sign, false, false) {
                emit.emit_number(spec, 4, (minutes / 60) * 100 + (minutes % 60), false);
            }
        }
        _ => {
            emit.emit_text(spec, raw, false, false);
        }
    }
}

fn emit_conversion(
    emit: &mut TimeEmitter<'_>,
    zone: TimeZone<'_>,
    epoch: i64,
    d: &Calendar,
    spec: TimeSpec,
    raw: &[u8],
    code: u8,
) {
    let ampm = if d.hour < 12 { b"AM" } else { b"PM" };
    match code {
        b'%' => {
            emit.emit_text(spec, b"%", false, false);
        }
        b'a' => {
            if spec.modifier == 0 {
                emit.emit_text(spec, d.weekday_name(), false, spec.swap_case);
            } else {
                emit.emit_text(spec, raw, false, false);
            }
        }
        b'A' => {
            if spec.modifier == 0 {
                emit.emit_text(spec, d.full_weekday_name(), false, spec.swap_case);
            } else {
                emit.emit_text(spec, raw, false, false);
            }
        }
        b'b' | b'h' => {
            if spec.modifier == b'E' {
                emit.emit_text(spec, raw, false, false);
            } else {
                emit.emit_text(spec, d.month_name(), false, spec.swap_case);
            }
        }
        b'B' => {
            if spec.modifier == b'E' {
                emit.emit_text(spec, raw, false, false);
            } else {
                emit.emit_text(spec, d.full_month_name(), false, spec.swap_case);
            }
        }
        b'c' | b'x' | b'D' | b'F' | b'R' | b'r' | b'X' | b'T' => {
            emit_composite_conversion(emit, d, spec, raw, code);
        }
        b'n' => {
            emit.emit_text(spec, b"\n", false, false);
        }
        b'P' | b'p' => {
            emit.emit_text(spec, ampm, code == b'P' || spec.swap_case, false);
        }
        b't' => {
            emit.emit_text(spec, b"\t", false, false);
        }
        b'Z' => {
            emit.emit_text(spec, c_string(zone.abbreviation), spec.swap_case, false);
        }
        _ => emit_numeric_conversion(emit, zone, epoch, d, spec, raw, code),
    }
}

pub(crate) fn strftime_into(
    zone: TimeZone<'_>,
    epoch: i64,
    budget: usize,
    input: &[u8],
    out: &mut Vec<u8>,
) -> bool {
    let format = c_string(input);
    let local_time = Calendar::from_seconds(i128::from(epoch) + i128::from(zone.offset_seconds));
    let mut emit = TimeEmitter {
        out,
        budget,
        complete: true,
    };
    let mut index = 0usize;
    while index < format.len() && emit.complete {
        if format[index] != b'%' {
            emit.emit_chunk(&[], &format[index..=index], 0, b' ');
            index += 1;
            continue;
        }
        let rest = &format[index + 1..];
        let (spec, consumed) = parse_time_spec(rest);
        let end = (index + 1 + consumed + 1).min(format.len());
        let raw = &format[index..end];
        let code = rest.get(consumed).copied().unwrap_or(0);
        emit_conversion(&mut emit, zone, epoch, &local_time, spec, raw, code);
        index = end;
    }
    let _ = push_decimal_u32;
    emit.complete
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TimePass {
    Skipped,
    Expanded,
    TooLong,
}

pub(crate) fn time_pass_into<L: Lookup>(
    lookup: &L,
    flags: Flags,
    input: &[u8],
    out: &mut Vec<u8>,
) -> Result<TimePass, OutsideReason> {
    let input = c_string(input);
    if !flags.time || !input.contains(&b'%') {
        return Ok(TimePass::Skipped);
    }
    let Some(zone) = lookup.time_zone() else {
        return Err(OutsideReason::Strftime);
    };
    let now = lookup.now_seconds();
    let local = Calendar::from_seconds(i128::from(now) + i128::from(zone.offset_seconds));
    let start = out.len();
    if !local.is_valid() {
        return Ok(TimePass::TooLong);
    }
    let complete = strftime_into(
        zone,
        now,
        FORMAT_STRFTIME_PREPASS_BYTES_MAX as usize,
        input,
        out,
    );
    if !complete {
        out.truncate(start);
        return Ok(TimePass::TooLong);
    }
    Ok(TimePass::Expanded)
}
