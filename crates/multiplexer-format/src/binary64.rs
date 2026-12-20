use std::cmp::Ordering;

use crate::scalar::{ascii_lower, is_ascii_space};
use crate::syntax::c_string;

const LIMBS_MAX: usize = 72;
const DECIMAL_SIG_MAX: usize = 770;
const HEX_SIG_MAX: usize = 20;

const _: () = assert!(LIMBS_MAX * 64 >= 4096);

#[derive(Clone, Copy)]
struct BigNat {
    limbs: [u64; LIMBS_MAX],
    len: usize,
}

impl BigNat {
    const fn zero() -> Self {
        Self {
            limbs: [0; LIMBS_MAX],
            len: 0,
        }
    }

    fn from_u64(value: u64) -> Self {
        let mut out = Self::zero();
        if value != 0 {
            out.limbs[0] = value;
            out.len = 1;
        }
        out
    }

    fn is_zero(&self) -> bool {
        self.len == 0
    }

    fn normalize(&mut self) {
        while self.len > 0 && self.limbs[self.len - 1] == 0 {
            self.len -= 1;
        }
    }

    fn bit_len(&self) -> usize {
        if self.len == 0 {
            return 0;
        }
        let top = self.limbs[self.len - 1];
        (self.len - 1) * 64 + (64 - (top.leading_zeros() as usize))
    }

    fn cmp_val(&self, other: &Self) -> Ordering {
        let ord = self.len.cmp(&other.len);
        if ord != Ordering::Equal {
            return ord;
        }
        for i in (0..self.len).rev() {
            let ord = self.limbs[i].cmp(&other.limbs[i]);
            if ord != Ordering::Equal {
                return ord;
            }
        }
        Ordering::Equal
    }

    fn mul_add_u64(&mut self, mul: u64, add: u64) {
        let mut carry = u128::from(add);
        for i in 0..self.len {
            let prod = u128::from(self.limbs[i]) * u128::from(mul) + carry;
            self.limbs[i] = u64::try_from(prod & u128::from(u64::MAX)).unwrap_or(0);
            carry = prod >> 64;
        }
        if carry > 0 && self.len < LIMBS_MAX {
            self.limbs[self.len] = u64::try_from(carry).unwrap_or(0);
            self.len += 1;
        }
        self.normalize();
    }

    fn mul_pow10(&mut self, mut exp: usize) {
        while exp >= 19 {
            self.mul_add_u64(10_000_000_000_000_000_000, 0);
            exp -= 19;
        }
        if exp > 0 {
            let mut factor = 1u64;
            for _ in 0..exp {
                factor *= 10;
            }
            self.mul_add_u64(factor, 0);
        }
    }

    fn shl_bits(&mut self, shift: usize) {
        if self.len == 0 || shift == 0 {
            return;
        }
        let word_shift = shift / 64;
        let bit_shift = shift % 64;
        let new_len = (self.len + word_shift + usize::from(bit_shift > 0)).min(LIMBS_MAX);
        if bit_shift == 0 {
            for i in (word_shift..new_len).rev() {
                self.limbs[i] = self.limbs[i - word_shift];
            }
        } else {
            for i in (word_shift..new_len).rev() {
                let src = i - word_shift;
                let high = if src < self.len {
                    self.limbs[src] << bit_shift
                } else {
                    0
                };
                let low = if src > 0 && src - 1 < self.len {
                    self.limbs[src - 1] >> (64 - bit_shift)
                } else {
                    0
                };
                self.limbs[i] = high | low;
            }
        }
        for i in 0..word_shift.min(LIMBS_MAX) {
            self.limbs[i] = 0;
        }
        self.len = new_len;
        self.normalize();
    }

    fn shr_bits_round_even(&mut self, shift: usize) {
        if self.len == 0 || shift == 0 {
            return;
        }
        let word_shift = shift / 64;
        let bit_shift = shift % 64;
        let half_word = (shift - 1) / 64;
        let half_bit = (shift - 1) % 64;
        let half = half_word < self.len && ((self.limbs[half_word] >> half_bit) & 1) != 0;
        let mut sticky = false;
        for i in 0..half_word.min(self.len) {
            if self.limbs[i] != 0 {
                sticky = true;
                break;
            }
        }
        if !sticky && half_word < self.len && half_bit > 0 {
            let mask = (1u64 << half_bit) - 1;
            if (self.limbs[half_word] & mask) != 0 {
                sticky = true;
            }
        }
        if word_shift >= self.len {
            self.len = 0;
            if half && sticky {
                self.limbs[0] = 1;
                self.len = 1;
            }
            return;
        }
        let new_len = self.len - word_shift;
        if bit_shift == 0 {
            for i in 0..new_len {
                self.limbs[i] = self.limbs[i + word_shift];
            }
        } else {
            for i in 0..new_len {
                let low = self.limbs[i + word_shift] >> bit_shift;
                let high = if i + word_shift + 1 < self.len {
                    self.limbs[i + word_shift + 1] << (64 - bit_shift)
                } else {
                    0
                };
                self.limbs[i] = low | high;
            }
        }
        for i in new_len..self.len {
            self.limbs[i] = 0;
        }
        self.len = new_len;
        self.normalize();
        let odd = self.len > 0 && (self.limbs[0] & 1) != 0;
        if half && (sticky || odd) {
            self.mul_add_u64(1, 1);
        }
    }

    fn sub_assign(&mut self, other: &Self) {
        let mut borrow = 0u128;
        for i in 0..self.len {
            let rhs = if i < other.len { other.limbs[i] } else { 0 };
            let lhs = u128::from(self.limbs[i]);
            let sub = u128::from(rhs) + borrow;
            if lhs >= sub {
                self.limbs[i] = u64::try_from(lhs - sub).unwrap_or(0);
                borrow = 0;
            } else {
                self.limbs[i] = u64::try_from((1u128 << 64) + lhs - sub).unwrap_or(0);
                borrow = 1;
            }
        }
        self.normalize();
    }

    fn div_rem_u64(&mut self, divisor: u64) -> u64 {
        let mut rem = 0u128;
        let div = u128::from(divisor);
        for i in (0..self.len).rev() {
            let cur = (rem << 64) | u128::from(self.limbs[i]);
            self.limbs[i] = u64::try_from(cur / div).unwrap_or(0);
            rem = cur % div;
        }
        self.normalize();
        u64::try_from(rem).unwrap_or(0)
    }

    fn div_rem_small_quotient(num: &Self, den: &Self) -> (u64, Self) {
        if num.cmp_val(den) == Ordering::Less {
            return (0, *num);
        }
        let max_bit = num.bit_len().saturating_sub(den.bit_len());
        let mut rem = *num;
        let mut shifted_den = *den;
        shifted_den.shl_bits(max_bit);
        let mut quotient = 0u64;
        for bit in (0..=max_bit).rev() {
            if rem.cmp_val(&shifted_den) != Ordering::Less {
                rem.sub_assign(&shifted_den);
                if bit < 64 {
                    quotient |= 1u64 << bit;
                }
            }
            if bit > 0 {
                shifted_den.shr_one();
            }
        }
        (quotient, rem)
    }

    fn shr_one(&mut self) {
        if self.len == 0 {
            return;
        }
        let mut carry = 0u64;
        for i in (0..self.len).rev() {
            let next_carry = self.limbs[i] & 1;
            self.limbs[i] = (self.limbs[i] >> 1) | (carry << 63);
            carry = next_carry;
        }
        self.normalize();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Binary64 {
    Finite {
        negative: bool,
        shift: u16,
        significand: u64,
    },
    Infinity {
        negative: bool,
    },
    Nan {
        negative: bool,
        payload: u64,
    },
}

impl Binary64 {
    pub(crate) const fn zero(negative: bool) -> Self {
        Self::Finite {
            negative,
            shift: 0,
            significand: 0,
        }
    }

    pub(crate) const fn negative(self) -> bool {
        match self {
            Self::Finite { negative, .. }
            | Self::Infinity { negative }
            | Self::Nan { negative, .. } => negative,
        }
    }

    const fn is_zero(self) -> bool {
        matches!(self, Self::Finite { significand: 0, .. })
    }

    fn to_f64(self) -> f64 {
        let sign_bit = u64::from(self.negative()) << 63;
        match self {
            Self::Finite { significand: 0, .. } => f64::from_bits(sign_bit),
            Self::Finite {
                shift, significand, ..
            } => {
                if shift == 0 && significand < (1u64 << 52) {
                    f64::from_bits(sign_bit | significand)
                } else {
                    let exp = u64::from(shift) + 1;
                    let frac = significand & ((1u64 << 52) - 1);
                    f64::from_bits(sign_bit | (exp << 52) | frac)
                }
            }
            Self::Infinity { .. } => f64::from_bits(sign_bit | (0x7ffu64 << 52)),
            Self::Nan { payload, .. } => f64::from_bits(
                sign_bit | (0x7ffu64 << 52) | (1u64 << 51) | (payload & ((1u64 << 51) - 1)),
            ),
        }
    }

    fn from_f64_non_nan(value: f64) -> Self {
        let bits = value.to_bits();
        let negative = (bits >> 63) != 0;
        let exp = (bits >> 52) & 0x7ff;
        let frac = bits & ((1u64 << 52) - 1);
        if exp == 0x7ff {
            if frac == 0 {
                Self::Infinity { negative }
            } else {
                Self::Nan {
                    negative,
                    payload: frac & ((1u64 << 51) - 1),
                }
            }
        } else if exp == 0 {
            Self::Finite {
                negative,
                shift: 0,
                significand: frac,
            }
        } else {
            Self::Finite {
                negative,
                shift: u16::try_from(exp - 1).unwrap_or(0),
                significand: (1u64 << 52) | frac,
            }
        }
    }

    pub(crate) fn from_i64(value: i64) -> Self {
        Self::from_f64_non_nan(value as f64)
    }

    pub(crate) const fn neg(self) -> Self {
        match self {
            Self::Finite {
                negative,
                shift,
                significand,
            } => Self::Finite {
                negative: !negative,
                shift,
                significand,
            },
            Self::Infinity { negative } => Self::Infinity {
                negative: !negative,
            },
            Self::Nan { negative, payload } => Self::Nan {
                negative: !negative,
                payload,
            },
        }
    }

    pub(crate) const fn abs(self) -> Self {
        if self.negative() { self.neg() } else { self }
    }

    pub(crate) fn add(self, right: Self) -> Self {
        match (self, right) {
            (Self::Nan { negative, payload }, _) | (_, Self::Nan { negative, payload }) => {
                Self::Nan { negative, payload }
            }
            (Self::Infinity { negative: a }, Self::Infinity { negative: b }) => {
                if a == b {
                    Self::Infinity { negative: a }
                } else {
                    Self::Nan {
                        negative: true,
                        payload: 0,
                    }
                }
            }
            (Self::Infinity { negative }, _) | (_, Self::Infinity { negative }) => {
                Self::Infinity { negative }
            }
            (Self::Finite { .. }, Self::Finite { .. }) => {
                Self::from_f64_non_nan(self.to_f64() + right.to_f64())
            }
        }
    }

    pub(crate) fn sub(self, right: Self) -> Self {
        match (self, right) {
            (Self::Nan { negative, payload }, _) | (_, Self::Nan { negative, payload }) => {
                Self::Nan { negative, payload }
            }
            _ => self.add(right.neg()),
        }
    }

    pub(crate) fn mul(self, right: Self) -> Self {
        let negative = self.negative() != right.negative();
        match (self, right) {
            (Self::Nan { negative, payload }, _) | (_, Self::Nan { negative, payload }) => {
                Self::Nan { negative, payload }
            }
            (Self::Infinity { .. }, _) | (_, Self::Infinity { .. }) => {
                if self.is_zero() || right.is_zero() {
                    Self::Nan {
                        negative: true,
                        payload: 0,
                    }
                } else {
                    Self::Infinity { negative }
                }
            }
            (Self::Finite { .. }, Self::Finite { .. }) => {
                Self::from_f64_non_nan(self.to_f64() * right.to_f64())
            }
        }
    }

    pub(crate) fn div(self, right: Self) -> Self {
        let negative = self.negative() != right.negative();
        match (self, right) {
            (Self::Nan { negative, payload }, _) | (_, Self::Nan { negative, payload }) => {
                Self::Nan { negative, payload }
            }
            (Self::Infinity { .. }, Self::Infinity { .. }) => Self::Nan {
                negative: true,
                payload: 0,
            },
            (Self::Infinity { .. }, _) => Self::Infinity { negative },
            (_, Self::Infinity { .. }) => Self::zero(negative),
            (Self::Finite { .. }, Self::Finite { .. }) => {
                if right.is_zero() {
                    if self.is_zero() {
                        Self::Nan {
                            negative: true,
                            payload: 0,
                        }
                    } else {
                        Self::Infinity { negative }
                    }
                } else {
                    Self::from_f64_non_nan(self.to_f64() / right.to_f64())
                }
            }
        }
    }

    pub(crate) fn fmod(self, right: Self) -> Self {
        match (self, right) {
            (
                Self::Nan {
                    negative: sa,
                    payload: a,
                },
                Self::Nan {
                    negative: sb,
                    payload: b,
                },
            ) => match a.cmp(&b) {
                Ordering::Greater => Self::Nan {
                    negative: sa,
                    payload: a,
                },
                Ordering::Less => Self::Nan {
                    negative: sb,
                    payload: b,
                },
                Ordering::Equal => Self::Nan {
                    negative: sa && sb,
                    payload: a,
                },
            },
            (Self::Nan { negative, payload }, _) | (_, Self::Nan { negative, payload }) => {
                Self::Nan { negative, payload }
            }
            (Self::Infinity { .. }, _) => Self::Nan {
                negative: true,
                payload: 0,
            },
            (Self::Finite { .. }, Self::Infinity { .. }) => self,
            (Self::Finite { .. }, Self::Finite { .. }) => {
                if right.is_zero() {
                    Self::Nan {
                        negative: true,
                        payload: 0,
                    }
                } else {
                    Self::from_f64_non_nan(self.to_f64() % right.to_f64())
                }
            }
        }
    }

    pub(crate) fn compare(self, right: Self) -> Option<Ordering> {
        match (self, right) {
            (Self::Nan { .. }, _) | (_, Self::Nan { .. }) => None,
            _ => self.to_f64().partial_cmp(&right.to_f64()),
        }
    }

    pub(crate) fn to_long_long(self) -> i64 {
        let Self::Finite {
            negative,
            shift,
            significand,
        } = self
        else {
            return i64::MIN;
        };
        if significand == 0 {
            return 0;
        }
        let exp = i32::from(shift) - 1074;
        let magnitude: u64 = if exp >= 0 {
            if exp >= 64 {
                return i64::MIN;
            }
            let Some(shifted) = significand.checked_shl(u32::try_from(exp).unwrap_or(64)) else {
                return i64::MIN;
            };
            if (shifted >> u32::try_from(exp).unwrap_or(0)) != significand {
                return i64::MIN;
            }
            shifted
        } else {
            let right_shift = exp.unsigned_abs();
            if right_shift >= 64 {
                0
            } else {
                significand >> right_shift
            }
        };
        if negative {
            match magnitude.cmp(&9_223_372_036_854_775_808) {
                Ordering::Less => -i64::try_from(magnitude).unwrap_or(0),
                Ordering::Equal | Ordering::Greater => i64::MIN,
            }
        } else if magnitude < 9_223_372_036_854_775_808 {
            i64::try_from(magnitude).unwrap_or(0)
        } else {
            i64::MIN
        }
    }

    pub(crate) fn integral(self) -> Self {
        Self::from_i64(self.to_long_long())
    }

    fn round_ratio(negative: bool, num: &BigNat, den: &BigNat) -> Self {
        if num.is_zero() {
            return Self::zero(negative);
        }
        let mut num_shifted = *num;
        num_shifted.shl_bits(1074);
        let shift: usize = if num_shifted.cmp_val(den) == Ordering::Less {
            0
        } else {
            let diff = num_shifted.bit_len() - den.bit_len();
            let mut probe = *den;
            probe.shl_bits(diff);
            let log2_q = if num_shifted.cmp_val(&probe) == Ordering::Less {
                diff - 1
            } else {
                diff
            };
            log2_q.saturating_sub(52)
        };
        if shift > 2045 {
            return Self::Infinity { negative };
        }
        let mut den_shifted = *den;
        den_shifted.shl_bits(shift);
        let (quotient, mut rem) = BigNat::div_rem_small_quotient(&num_shifted, &den_shifted);
        rem.shl_bits(1);
        let mantissa = match rem.cmp_val(&den_shifted) {
            Ordering::Greater => quotient + 1,
            Ordering::Equal if (quotient & 1) == 1 => quotient + 1,
            Ordering::Equal | Ordering::Less => quotient,
        };
        if mantissa == (1u64 << 53) {
            if shift == 2045 {
                Self::Infinity { negative }
            } else {
                Self::Finite {
                    negative,
                    shift: u16::try_from(shift + 1).unwrap_or(2045),
                    significand: 1u64 << 52,
                }
            }
        } else {
            Self::Finite {
                negative,
                shift: u16::try_from(shift).unwrap_or(0),
                significand: mantissa,
            }
        }
    }

    pub(crate) fn parse(input: &[u8]) -> Option<Self> {
        let (value, rest) = strtod(input);
        rest.is_empty().then_some(value)
    }

    pub(crate) fn print_into(self, precision: usize, out: &mut Vec<u8>) {
        if self.negative() {
            out.push(b'-');
        }
        match self {
            Self::Infinity { .. } => out.extend_from_slice(b"inf"),
            Self::Nan { .. } => out.extend_from_slice(b"nan"),
            Self::Finite {
                shift, significand, ..
            } => {
                let mut scaled = BigNat::from_u64(significand);
                scaled.shl_bits(usize::from(shift));
                scaled.mul_pow10(precision);
                scaled.shr_bits_round_even(1074);
                print_scaled_decimal(&mut scaled, precision, out);
            }
        }
    }
}

fn print_scaled_decimal(value: &mut BigNat, precision: usize, out: &mut Vec<u8>) {
    let mut digits = [0u8; 512];
    let mut count = 0usize;
    if value.is_zero() {
        digits[0] = b'0';
        count = 1;
    } else {
        while !value.is_zero() {
            let mut chunk = value.div_rem_u64(1_000_000_000);
            let limit = if value.is_zero() { 0 } else { 9 };
            let mut emitted = 0usize;
            while chunk > 0 || emitted < limit {
                if count < digits.len() {
                    digits[count] = b'0' + u8::try_from(chunk % 10).unwrap_or(0);
                    count += 1;
                }
                chunk /= 10;
                emitted += 1;
            }
        }
    }
    if precision == 0 {
        for &digit in digits[..count].iter().rev() {
            out.push(digit);
        }
        return;
    }
    if count <= precision {
        out.extend_from_slice(b"0.");
        out.resize(out.len() + (precision - count), b'0');
        for &digit in digits[..count].iter().rev() {
            out.push(digit);
        }
        return;
    }
    let int_digits = count - precision;
    for &digit in digits[precision..precision + int_digits].iter().rev() {
        out.push(digit);
    }
    out.push(b'.');
    for &digit in digits[..precision].iter().rev() {
        out.push(digit);
    }
}

fn read_sign(input: &[u8]) -> (bool, &[u8]) {
    match input.first().copied() {
        Some(b'-') => (true, &input[1..]),
        Some(b'+') => (false, &input[1..]),
        _ => (false, input),
    }
}

fn is_hex_lower(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

fn hex_val(byte: u8) -> u64 {
    if byte.is_ascii_digit() {
        u64::from(byte - b'0')
    } else {
        u64::from(byte - b'a' + 10)
    }
}

fn read_exponent(marker: u8, input: &[u8]) -> (i64, usize) {
    if input.first().copied().map(ascii_lower) != Some(marker) {
        return (0, 0);
    }
    let (negative, rest) = read_sign(&input[1..]);
    let mut digits = 0usize;
    let mut value = 0i64;
    for &byte in rest {
        if !byte.is_ascii_digit() {
            break;
        }
        digits += 1;
        value = value
            .saturating_mul(10)
            .saturating_add(i64::from(byte - b'0'))
            .min(1_000_000_000);
    }
    if digits == 0 {
        return (0, 0);
    }
    let consumed = 1 + (input.len() - 1 - rest.len()) + digits;
    (if negative { -value } else { value }, consumed)
}

struct DigitAccum {
    base: u64,
    max_sig: usize,
    sig_count: usize,
    dropped_digits: i64,
    sticky: bool,
    mag: BigNat,
}

impl DigitAccum {
    fn feed_digits(&mut self, input: &[u8]) -> usize {
        let mut count = 0usize;
        for &byte in input {
            let lower = ascii_lower(byte);
            let ok = if self.base == 16 {
                is_hex_lower(lower)
            } else {
                lower.is_ascii_digit()
            };
            if !ok {
                break;
            }
            count += 1;
            let d = hex_val(lower);
            if self.sig_count == 0 && d == 0 {
                continue;
            }
            if self.sig_count < self.max_sig {
                self.mag.mul_add_u64(self.base, d);
                self.sig_count += 1;
            } else {
                self.dropped_digits = self.dropped_digits.saturating_add(1);
                if d != 0 {
                    self.sticky = true;
                }
            }
        }
        count
    }
}

fn parse_radix_literal(
    negative: bool,
    base: u64,
    max_sig: usize,
    exp_marker: u8,
    input: &[u8],
) -> Option<(Binary64, usize)> {
    let mut acc = DigitAccum {
        base,
        max_sig,
        sig_count: 0,
        dropped_digits: 0,
        sticky: false,
        mag: BigNat::zero(),
    };
    let whole_count = acc.feed_digits(input);
    let mut idx = whole_count;
    let mut frac_count = 0usize;
    if input.get(idx) == Some(&b'.') {
        idx += 1;
        frac_count = acc.feed_digits(&input[idx..]);
        idx += frac_count;
    }
    if whole_count + frac_count == 0 {
        return None;
    }
    let (exp_raw, exp_consumed) = read_exponent(exp_marker, &input[idx..]);
    let consumed = idx + exp_consumed;
    if acc.mag.is_zero() {
        return Some((Binary64::zero(negative), consumed));
    }
    if acc.sticky {
        acc.mag.mul_add_u64(base, 1);
        acc.sig_count += 1;
        acc.dropped_digits -= 1;
    }
    let frac_i64 = i64::try_from(frac_count).unwrap_or(i64::MAX);
    let sig_i64 = i64::try_from(acc.sig_count).unwrap_or(i64::MAX);
    let value = if base == 16 {
        let exp2 = exp_raw
            .saturating_sub(frac_i64.saturating_mul(4))
            .saturating_add(acc.dropped_digits.saturating_mul(4));
        round_hex_literal(negative, &acc.mag, exp2)
    } else {
        let exp10 = exp_raw
            .saturating_sub(frac_i64)
            .saturating_add(acc.dropped_digits);
        round_dec_literal(negative, &acc.mag, sig_i64, exp10)
    };
    Some((value, consumed))
}

fn round_hex_literal(negative: bool, mag: &BigNat, exp2: i64) -> Binary64 {
    if exp2 > 1024 {
        return Binary64::Infinity { negative };
    }
    let bit_limit = -i64::try_from(mag.bit_len() + 1076).unwrap_or(2000);
    if exp2 < bit_limit {
        return Binary64::zero(negative);
    }
    if exp2 >= 0 {
        let mut num = *mag;
        num.shl_bits(usize::try_from(exp2).unwrap_or(0));
        let den = BigNat::from_u64(1);
        Binary64::round_ratio(negative, &num, &den)
    } else {
        let mut den = BigNat::from_u64(1);
        den.shl_bits(usize::try_from(exp2.unsigned_abs()).unwrap_or(0));
        Binary64::round_ratio(negative, mag, &den)
    }
}

fn round_dec_literal(negative: bool, mag: &BigNat, sig_digits: i64, exp10: i64) -> Binary64 {
    if sig_digits.saturating_sub(1).saturating_add(exp10) > 309 {
        return Binary64::Infinity { negative };
    }
    if sig_digits.saturating_add(exp10) < -325 {
        return Binary64::zero(negative);
    }
    if exp10 >= 0 {
        let mut num = *mag;
        num.mul_pow10(usize::try_from(exp10).unwrap_or(0));
        let den = BigNat::from_u64(1);
        Binary64::round_ratio(negative, &num, &den)
    } else {
        let mut den = BigNat::from_u64(1);
        den.mul_pow10(usize::try_from(exp10.unsigned_abs()).unwrap_or(0));
        Binary64::round_ratio(negative, mag, &den)
    }
}

fn parse_nan_payload(payload: &[u8]) -> u64 {
    let (base, digits) =
        if payload.len() >= 2 && payload[0] == b'0' && ascii_lower(payload[1]) == b'x' {
            (16u64, &payload[2..])
        } else if payload.first() == Some(&b'0') {
            (8u64, payload)
        } else {
            (10u64, payload)
        };
    let mut acc: u64 = 0;
    for &byte in digits {
        let lower = ascii_lower(byte);
        let valid = match base {
            16 => is_hex_lower(lower),
            8 => (b'0'..=b'7').contains(&lower),
            _ => lower.is_ascii_digit(),
        };
        if !valid {
            return 0;
        }
        acc = acc.saturating_mul(base).saturating_add(hex_val(lower));
    }
    acc & ((1u64 << 51) - 1)
}

fn parse_nan_suffix(input: &[u8]) -> (u64, usize) {
    if input.first() != Some(&b'(') {
        return (0, 0);
    }
    let mut idx = 1usize;
    while let Some(&byte) = input.get(idx) {
        let lower = ascii_lower(byte);
        if lower.is_ascii_digit() || lower.is_ascii_lowercase() || lower == b'_' {
            idx += 1;
        } else {
            break;
        }
    }
    if input.get(idx) == Some(&b')') {
        (parse_nan_payload(&input[1..idx]), idx + 1)
    } else {
        (0, 0)
    }
}

fn starts_with_ci(input: &[u8], lower_prefix: &[u8]) -> bool {
    input.len() >= lower_prefix.len()
        && input
            .iter()
            .zip(lower_prefix.iter())
            .all(|(&a, &b)| ascii_lower(a) == b)
}

fn strtod(input: &[u8]) -> (Binary64, &[u8]) {
    let raw_full = c_string(input);
    let mut start = 0usize;
    while start < raw_full.len() && is_ascii_space(raw_full[start]) {
        start += 1;
    }
    let (negative, raw) = read_sign(&raw_full[start..]);
    if starts_with_ci(raw, b"inf") {
        let consumed = if starts_with_ci(raw, b"infinity") {
            8
        } else {
            3
        };
        return (Binary64::Infinity { negative }, &raw[consumed..]);
    }
    if starts_with_ci(raw, b"nan") {
        let (payload, suffix_len) = parse_nan_suffix(&raw[3..]);
        return (Binary64::Nan { negative, payload }, &raw[3 + suffix_len..]);
    }
    if starts_with_ci(raw, b"0x")
        && let Some((value, consumed)) =
            parse_radix_literal(negative, 16, HEX_SIG_MAX, b'p', &raw[2..])
    {
        return (value, &raw[2 + consumed..]);
    }
    if let Some((value, consumed)) = parse_radix_literal(negative, 10, DECIMAL_SIG_MAX, b'e', raw) {
        return (value, &raw[consumed..]);
    }
    (Binary64::zero(false), raw_full)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArithmeticOp {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl ArithmeticOp {
    pub(crate) fn parse(input: &[u8]) -> Option<Self> {
        match input {
            b"+" => Some(Self::Add),
            b"-" => Some(Self::Subtract),
            b"*" => Some(Self::Multiply),
            b"/" => Some(Self::Divide),
            b"%" | b"m" => Some(Self::Remainder),
            b"==" => Some(Self::Eq),
            b"!=" => Some(Self::Ne),
            b"<" => Some(Self::Lt),
            b"<=" => Some(Self::Le),
            b">" => Some(Self::Gt),
            b">=" => Some(Self::Ge),
            _ => None,
        }
    }
}

pub(crate) fn binary_arithmetic(op: ArithmeticOp, a: Binary64, b: Binary64) -> Binary64 {
    let truth = |bit: bool| Binary64::from_i64(i64::from(bit));
    let ordering = a.compare(b);
    let epsilon = Binary64::from_f64_non_nan(1e-9);
    match op {
        ArithmeticOp::Add => a.add(b),
        ArithmeticOp::Subtract => a.sub(b),
        ArithmeticOp::Multiply => a.mul(b),
        ArithmeticOp::Divide => a.div(b),
        ArithmeticOp::Remainder => a.fmod(b),
        ArithmeticOp::Eq => truth(a.sub(b).abs().compare(epsilon) == Some(Ordering::Less)),
        ArithmeticOp::Ne => truth(a.sub(b).abs().compare(epsilon) == Some(Ordering::Greater)),
        ArithmeticOp::Lt => truth(ordering == Some(Ordering::Less)),
        ArithmeticOp::Le => truth(matches!(ordering, Some(Ordering::Less | Ordering::Equal))),
        ArithmeticOp::Gt => truth(ordering == Some(Ordering::Greater)),
        ArithmeticOp::Ge => truth(matches!(
            ordering,
            Some(Ordering::Greater | Ordering::Equal)
        )),
    }
}

pub(crate) fn expression_value_into(
    floating: bool,
    precision: usize,
    op: ArithmeticOp,
    a: Binary64,
    b: Binary64,
    out: &mut Vec<u8>,
) {
    let value = if floating {
        binary_arithmetic(op, a, b)
    } else {
        binary_arithmetic(op, a.integral(), b.integral()).integral()
    };
    value.print_into(precision, out);
}
