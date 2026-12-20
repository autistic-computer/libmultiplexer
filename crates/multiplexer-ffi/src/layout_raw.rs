#![expect(
    unsafe_code,
    reason = "validates and converts raw C pointers for the layout bindings"
)]

use std::{mem::MaybeUninit, slice};

use multiplexer_layout::{LAYOUT_INPUT_BYTES_MAX, LayoutError};

use crate::{
    layout_abi::{ByteOut, LAYOUT_OUTPUT_BYTES_MAX, LayoutFailure, SliceOut},
    layout_handle::MuxLayout,
};

const SLICE_SIZE_BYTES_MAX: usize = isize::MAX.unsigned_abs();

const _: () = assert!(LAYOUT_INPUT_BYTES_MAX <= SLICE_SIZE_BYTES_MAX);
const _: () = assert!(LAYOUT_OUTPUT_BYTES_MAX <= SLICE_SIZE_BYTES_MAX);

#[derive(Clone, Copy, Debug)]
pub(crate) struct ByteRange {
    start: usize,
    end: usize,
}

impl ByteRange {
    const EMPTY: Self = Self { start: 0, end: 0 };

    fn from_raw(address: usize, len: usize, name: &'static str) -> Result<Self, LayoutFailure> {
        let Some(end) = address.checked_add(len) else {
            return Err(LayoutFailure::argument(format!(
                "{name} of {len} bytes wraps the address space"
            )));
        };
        Ok(Self {
            start: address,
            end,
        })
    }

    fn of_typed<T>(pointer: *const T, name: &'static str) -> Result<Self, LayoutFailure> {
        Self::from_raw(pointer.addr(), size_of::<T>(), name)
    }

    const fn is_empty(self) -> bool {
        self.start == self.end
    }

    const fn overlaps(self, other: Self) -> bool {
        !self.is_empty() && !other.is_empty() && self.start < other.end && other.start < self.end
    }
}

pub(crate) fn reject_overlap(
    first: ByteRange,
    first_name: &'static str,
    second: ByteRange,
    second_name: &'static str,
) -> Result<(), LayoutFailure> {
    if first.overlaps(second) {
        return Err(LayoutFailure::argument(format!(
            "{first_name} and {second_name} overlap"
        )));
    }
    Ok(())
}

fn layout_range(layout: *const MuxLayout) -> Option<ByteRange> {
    if layout.is_null() || !layout.is_aligned() {
        return None;
    }
    ByteRange::of_typed(layout, "layout").ok()
}

/// Borrow a shared reference to a raw [`MuxLayout`] pointer after checking
/// alignment and address wrap.
///
/// # Safety
///
/// `layout` must be null or point to a live `MuxLayout` created by
/// `mux_layout_create` that has not been freed, and no other call may access
/// it during `'call`.
pub(crate) unsafe fn layout_ref<'call>(layout: *const MuxLayout) -> Option<&'call MuxLayout> {
    let _ = layout_range(layout)?;
    // SAFETY: `layout` is non-null, aligned, and non-wrapping; the caller guarantees a live handle
    // with no concurrent access during `'call`.
    unsafe { layout.as_ref() }
}

/// Borrow a mutable reference to a raw [`MuxLayout`] pointer after checking
/// alignment and address wrap.
///
/// # Safety
///
/// `layout` must be null or point to a live `MuxLayout` created by
/// `mux_layout_create` that has not been freed, and no other call may access
/// it during `'call`.
pub(crate) unsafe fn layout_mut<'call>(layout: *mut MuxLayout) -> Option<&'call mut MuxLayout> {
    let _ = layout_range(layout.cast_const())?;
    // SAFETY: `layout` is non-null, aligned, and non-wrapping; the caller guarantees a live handle
    // with no concurrent access during `'call`.
    unsafe { layout.as_mut() }
}

/// Reclaim ownership of a raw [`MuxLayout`] pointer after checking alignment
/// and address wrap.
///
/// # Safety
///
/// `layout` must be null or a live `MuxLayout` created by `mux_layout_create`
/// that has not been freed and is not used by any other call. The caller must
/// not use the pointer afterwards.
pub(crate) unsafe fn layout_owned(layout: *mut MuxLayout) -> Option<Box<MuxLayout>> {
    let _ = layout_range(layout.cast_const())?;
    // SAFETY: `layout` is non-null, aligned, and non-wrapping, and the caller guarantees it came
    // from `Box::into_raw` in `mux_layout_create` and is surrendered exclusively here.
    Some(unsafe { Box::from_raw(layout) })
}

pub(crate) fn validate_typed<T>(
    pointer: *const T,
    name: &'static str,
) -> Result<ByteRange, LayoutFailure> {
    if pointer.is_null() {
        return Err(LayoutFailure::null(name));
    }
    if !pointer.is_aligned() {
        return Err(LayoutFailure::argument(format!("{name} is not aligned")));
    }
    ByteRange::of_typed(pointer, name)
}

fn validate_bytes_in(
    data: *const u8,
    len: usize,
    max: usize,
    name: &'static str,
) -> Result<ByteRange, LayoutFailure> {
    if len > max {
        return Err(LayoutFailure::from_layout_error(LayoutError::InputTooLarge));
    }
    if len == 0 {
        return Ok(ByteRange::EMPTY);
    }
    if data.is_null() {
        return Err(LayoutFailure::null(name));
    }
    ByteRange::from_raw(data.addr(), len, name)
}

fn validate_slice_out<T>(
    data: *mut T,
    cap: usize,
    max_bytes: usize,
    name: &'static str,
) -> Result<ByteRange, LayoutFailure> {
    let Some(byte_len) = cap.checked_mul(size_of::<T>()) else {
        return Err(LayoutFailure::too_large(format!(
            "{name} capacity {cap} overflows byte size"
        )));
    };
    if byte_len > max_bytes {
        return Err(LayoutFailure::too_large(format!(
            "{name} of {byte_len} bytes exceeds {max_bytes} byte limit"
        )));
    }
    if cap == 0 {
        if !data.is_null() && !data.is_aligned() {
            return Err(LayoutFailure::argument(format!("{name} is not aligned")));
        }
        return Ok(ByteRange::EMPTY);
    }
    if data.is_null() {
        return Err(LayoutFailure::null(name));
    }
    if !data.is_aligned() {
        return Err(LayoutFailure::argument(format!("{name} is not aligned")));
    }
    ByteRange::from_raw(data.addr(), byte_len, name)
}

/// Validate and borrow an uninitialized output slot for `T`.
///
/// # Safety
///
/// `pointer` must be null or point to aligned, writable storage for `T` that
/// nothing else accesses during `'call`.
pub(crate) unsafe fn out<'call, T>(
    pointer: *mut T,
    name: &'static str,
) -> Result<&'call mut MaybeUninit<T>, LayoutFailure> {
    let _ = validate_typed(pointer.cast_const(), name)?;
    // SAFETY: `pointer` is non-null, aligned, and non-wrapping; the caller guarantees exclusive
    // writable storage for `T` during `'call`, and `MaybeUninit<T>` accepts any bit pattern.
    Ok(unsafe { &mut *pointer.cast::<MaybeUninit<T>>() })
}

/// Validate and borrow a shared input `T` disjoint from `layout_range`.
///
/// # Safety
///
/// `pointer` must be null or point to aligned, initialized storage for `T`
/// that is not written during `'call` and does not overlap `layout_range`.
pub(crate) unsafe fn input_disjoint<'call, T>(
    pointer: *const T,
    name: &'static str,
    layout_range: ByteRange,
) -> Result<&'call T, LayoutFailure> {
    let range = validate_typed(pointer, name)?;
    reject_overlap(range, name, layout_range, "layout")?;
    // SAFETY: `pointer` passed `validate_typed` and does not overlap `layout_range`; the caller
    // guarantees initialized readable storage for `'call`.
    Ok(unsafe { &*pointer })
}

/// Validate and borrow a writable output slot disjoint from `layout_range`.
///
/// # Safety
///
/// `pointer` must satisfy [`out`] and must not overlap `layout_range`.
pub(crate) unsafe fn out_disjoint<'call, T>(
    pointer: *mut T,
    name: &'static str,
    layout_range: ByteRange,
) -> Result<&'call mut MaybeUninit<T>, LayoutFailure> {
    let range = validate_typed(pointer.cast_const(), name)?;
    reject_overlap(range, name, layout_range, "layout")?;
    // SAFETY: `pointer` passed `validate_typed` and does not overlap `layout_range`.
    unsafe { out(pointer, name) }
}

/// Validate and borrow two writable output slots disjoint from each other
/// and `layout_range`.
///
/// # Safety
///
/// `first` and `second` must each satisfy [`out`] and must not overlap each
/// other or `layout_range`.
pub(crate) unsafe fn two_outs_disjoint<'call, A, B>(
    first: *mut A,
    first_name: &'static str,
    second: *mut B,
    second_name: &'static str,
    layout_range: ByteRange,
) -> Result<(&'call mut MaybeUninit<A>, &'call mut MaybeUninit<B>), LayoutFailure> {
    let first_range = validate_typed(first.cast_const(), first_name)?;
    let second_range = validate_typed(second.cast_const(), second_name)?;
    reject_overlap(first_range, first_name, layout_range, "layout")?;
    reject_overlap(second_range, second_name, layout_range, "layout")?;
    reject_overlap(first_range, first_name, second_range, second_name)?;
    // SAFETY: both pointers passed validation and are pairwise disjoint and disjoint from
    // `layout_range`.
    let first_ref = unsafe { out(first, first_name) }?;
    // SAFETY: `second` passed validation and is disjoint from `first` and `layout_range`.
    let second_ref = unsafe { out(second, second_name) }?;
    Ok((first_ref, second_ref))
}

/// Validate and borrow an input `I` and writable output `O` disjoint from
/// each other and `layout_range`.
///
/// # Safety
///
/// `input` must point to aligned initialized `I` unmodified during `'call`,
/// `output` must point to aligned writable `O`, and neither may overlap the
/// other or `layout_range`.
pub(crate) unsafe fn input_and_out_disjoint<'call, I, O>(
    input: *const I,
    input_name: &'static str,
    output: *mut O,
    output_name: &'static str,
    layout_range: ByteRange,
) -> Result<(&'call I, &'call mut MaybeUninit<O>), LayoutFailure> {
    let input_range = validate_typed(input, input_name)?;
    let output_range = validate_typed(output.cast_const(), output_name)?;
    reject_overlap(input_range, input_name, layout_range, "layout")?;
    reject_overlap(output_range, output_name, layout_range, "layout")?;
    reject_overlap(input_range, input_name, output_range, output_name)?;
    // SAFETY: `input` passed `validate_typed` and is disjoint from `output` and `layout_range`.
    let input_ref = unsafe { &*input };
    // SAFETY: `output` passed `validate_typed` and is disjoint from `input` and `layout_range`.
    let output_ref = unsafe { out(output, output_name) }?;
    Ok((input_ref, output_ref))
}

/// Validate and borrow a bounded input byte slice disjoint from
/// `layout_range`.
///
/// # Safety
///
/// `data` must be null (when `len == 0`) or point to `len` initialized bytes
/// unmodified during `'call` and disjoint from `layout_range`. When
/// `len > max`, `data` is not dereferenced.
pub(crate) unsafe fn bytes_in_disjoint<'call>(
    data: *const u8,
    len: usize,
    max: usize,
    name: &'static str,
    layout_range: ByteRange,
) -> Result<&'call [u8], LayoutFailure> {
    let range = validate_bytes_in(data, len, max, name)?;
    reject_overlap(range, name, layout_range, "layout")?;
    if len == 0 {
        return Ok(&[]);
    }
    // SAFETY: `data` is non-null, `len` is in `1..=max` (<= `isize::MAX`), disjoint from
    // `layout_range`, and the caller guarantees `len` initialized readable bytes.
    Ok(unsafe { slice::from_raw_parts(data, len) })
}

/// Validate and borrow a typed output buffer and length pointer disjoint
/// from each other and `layout_range`.
///
/// # Safety
///
/// `data` must be null (when `cap == 0`) or point to `cap` aligned writable
/// `T` elements, `len` must satisfy [`out`], and neither may overlap each
/// other or `layout_range`.
pub(crate) unsafe fn slice_out_disjoint<'call, T: Copy>(
    data: *mut T,
    cap: usize,
    len: *mut usize,
    data_name: &'static str,
    layout_range: ByteRange,
) -> Result<SliceOut<'call, T>, LayoutFailure> {
    let len_range = validate_typed(len.cast_const(), "len")?;
    let data_range = validate_slice_out(data, cap, LAYOUT_OUTPUT_BYTES_MAX, data_name)?;
    reject_overlap(len_range, "len", layout_range, "layout")?;
    reject_overlap(data_range, data_name, layout_range, "layout")?;
    reject_overlap(len_range, "len", data_range, data_name)?;
    let room = if cap == 0 {
        &mut []
    } else {
        // SAFETY: `validate_slice_out` verified `data` is non-null, aligned, and bounded by
        // `LAYOUT_OUTPUT_BYTES_MAX` (<= `isize::MAX`), and disjoint from `len` and `layout_range`.
        unsafe { slice::from_raw_parts_mut(data.cast::<MaybeUninit<T>>(), cap) }
    };
    // SAFETY: `len` passed `validate_typed` and is disjoint from `data` and `layout_range`.
    let len_ref = unsafe { out(len, "len") }?;
    Ok(SliceOut { room, len: len_ref })
}

/// Validate and borrow a byte output buffer and length pointer disjoint from
/// each other and `layout_range`.
///
/// # Safety
///
/// `data` must be null (when `cap == 0`) or point to `cap` writable bytes,
/// `len` must satisfy [`out`], and neither may overlap each other or
/// `layout_range`.
pub(crate) unsafe fn byte_out_disjoint<'call>(
    data: *mut u8,
    cap: usize,
    len: *mut usize,
    data_name: &'static str,
    layout_range: ByteRange,
) -> Result<ByteOut<'call>, LayoutFailure> {
    // SAFETY: byte slices are a special case of `slice_out_disjoint::<u8>` with the same contract.
    let slice_out = unsafe { slice_out_disjoint::<u8>(data, cap, len, data_name, layout_range) }?;
    Ok(ByteOut {
        room: slice_out.room,
        len: slice_out.len,
    })
}

/// Validate and borrow a count slot, byte output buffer and length pointer
/// disjoint from each other and `layout_range`.
///
/// # Safety
///
/// `count` and `len` must satisfy [`out`], `data` must be null (when
/// `cap == 0`) or point to `cap` writable bytes, and all three must be
/// pairwise disjoint and disjoint from `layout_range`.
pub(crate) unsafe fn count_and_byte_out_disjoint<'call>(
    count: *mut u32,
    data: *mut u8,
    cap: usize,
    len: *mut usize,
    data_name: &'static str,
    layout_range: ByteRange,
) -> Result<(&'call mut MaybeUninit<u32>, ByteOut<'call>), LayoutFailure> {
    let count_range = validate_typed(count.cast_const(), "count")?;
    let len_range = validate_typed(len.cast_const(), "len")?;
    let data_range = validate_slice_out(data, cap, LAYOUT_OUTPUT_BYTES_MAX, data_name)?;
    reject_overlap(count_range, "count", layout_range, "layout")?;
    reject_overlap(len_range, "len", layout_range, "layout")?;
    reject_overlap(data_range, data_name, layout_range, "layout")?;
    reject_overlap(count_range, "count", len_range, "len")?;
    reject_overlap(count_range, "count", data_range, data_name)?;
    reject_overlap(len_range, "len", data_range, data_name)?;
    // SAFETY: `count` passed validation and is disjoint from `data`, `len`, and `layout_range`.
    let count_ref = unsafe { out(count, "count") }?;
    let room = if cap == 0 {
        &mut []
    } else {
        // SAFETY: `data` passed `validate_slice_out` and is disjoint from `count`, `len`, and
        // `layout_range`.
        unsafe { slice::from_raw_parts_mut(data.cast::<MaybeUninit<u8>>(), cap) }
    };
    // SAFETY: `len` passed validation and is disjoint from `count`, `data`, and `layout_range`.
    let len_ref = unsafe { out(len, "len") }?;
    Ok((count_ref, ByteOut { room, len: len_ref }))
}

#[cfg(test)]
mod tests {
    use std::ptr;

    use super::*;

    #[test]
    fn too_long_layout_input_uses_layout_crate_error() {
        let err = validate_bytes_in(
            ptr::null(),
            LAYOUT_INPUT_BYTES_MAX + 1,
            LAYOUT_INPUT_BYTES_MAX,
            "layout",
        )
        .unwrap_err();
        assert_eq!(
            err,
            LayoutFailure::from_layout_error(LayoutError::InputTooLarge)
        );
    }
}
