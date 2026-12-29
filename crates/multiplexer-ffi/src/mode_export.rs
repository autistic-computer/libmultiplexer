#![expect(
    unsafe_code,
    reason = "the C entry points take raw pointers and are exported unmangled"
)]

use std::mem::MaybeUninit;

use crate::{
    abi::{ByteOut, MuxPaneFactAnswer, SliceOut},
    handle::MuxEngine,
    mode_abi::{
        MuxClientDetails, MuxControlPaneOutput, MuxPaneClockSettings, MuxPaneCopySettings,
        MuxPaneFacts, MuxPaneMode, MuxPromptView, MuxSessionInfo, MuxSwitchView, MuxSwitchViewRow,
        MuxTreePreviewSlot, MuxTreeView, MuxTreeViewRow,
    },
    raw,
    status::{Code, Failure, Outcome},
    view_abi::{MuxViewRange, MuxViewSpan, MuxViewStatusLine},
};

unsafe fn read_out<T>(
    engine: *const MuxEngine,
    out: *mut T,
    f: impl FnOnce(&MuxEngine, &mut MaybeUninit<T>) -> Result<Outcome, Failure>,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(out.cast_const(), engine_range) {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `out`; caller
    // guarantees a live unfreed handle with no concurrent call.
    let engine = unsafe { raw::engine(engine) };
    MuxEngine::enter(engine, |engine| {
        // SAFETY: `out_disjoint` checks null, alignment, non-wrapping arithmetic, and
        // address-disjointness from `engine_range`; caller guarantees live exclusive writable
        // storage for one `T` during the call.
        let out = unsafe { raw::out_disjoint(out, "out", engine_range) }?;
        f(engine, out)
    })
}

unsafe fn build_out<T>(
    engine: *mut MuxEngine,
    out: *mut T,
    invalidate: fn(&mut MuxEngine),
    f: impl FnOnce(&mut MuxEngine, &mut MaybeUninit<T>) -> Result<Outcome, Failure>,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(out.cast_const(), engine_range) {
        // SAFETY: `engine_range` verified non-null, aligned, and non-wrapping; caller guarantees a
        // live unfreed handle with exclusive access. `out` is never read or written.
        if let Some(handle) = unsafe { raw::engine_mut(engine) }
            && handle.is_alive()
        {
            invalidate(handle);
        }
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `out`; caller
    // guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        invalidate(engine);
        // SAFETY: `out_disjoint` checks null, alignment, non-wrapping arithmetic, and
        // address-disjointness from `engine_range`; caller guarantees live exclusive writable
        // storage for one `T` during the call.
        let out = unsafe { raw::out_disjoint(out, "out", engine_range) }?;
        f(engine, out)
    })
}

unsafe fn read_bytes(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
    f: impl FnOnce(&MuxEngine, ByteOut<'_>) -> Result<Outcome, Failure>,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(len.cast_const(), engine_range)
        || raw::output_overlaps_engine_slice(out.cast_const(), cap, engine_range)
    {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `out` and `len`;
    // caller guarantees a live unfreed handle with no concurrent call.
    let engine = unsafe { raw::engine(engine) };
    MuxEngine::enter(engine, |engine| {
        // SAFETY: `byte_out_disjoint` checks null, alignment, capacity limit, non-wrapping
        // arithmetic, and pairwise address-disjointness; caller guarantees live exclusive writable
        // output allocations during the call.
        let into = unsafe { raw::byte_out_disjoint(out, cap, len, "out", engine_range) }?;
        f(engine, into)
    })
}

unsafe fn read_slice<T: Copy>(
    engine: *const MuxEngine,
    out: *mut T,
    cap: usize,
    len: *mut usize,
    f: impl FnOnce(&MuxEngine, SliceOut<'_, T>) -> Result<Outcome, Failure>,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(len.cast_const(), engine_range)
        || raw::output_overlaps_engine_slice(out.cast_const(), cap, engine_range)
    {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `out` and `len`;
    // caller guarantees a live unfreed handle with no concurrent call.
    let engine = unsafe { raw::engine(engine) };
    MuxEngine::enter(engine, |engine| {
        // SAFETY: `slice_out_disjoint` checks null, alignment, capacity limit, non-wrapping
        // arithmetic, and pairwise address-disjointness; caller guarantees live exclusive writable
        // output allocations during the call.
        let into = unsafe { raw::slice_out_disjoint(out, cap, len, "out", engine_range) }?;
        f(engine, into)
    })
}

/// Read metadata and byte lengths for `session_id` into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_session_info` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_session_info(
    engine: *const MuxEngine,
    session_id: u32,
    out: *mut MuxSessionInfo,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_out(engine, out, |e, o| e.read_session_info(session_id, o)) }
}

/// Copy the raw name bytes of `session_id` into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_session_name(
    engine: *const MuxEngine,
    session_id: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.read_session_name(session_id, i)
        })
    }
}

/// Copy the raw session-group name bytes of `session_id` into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_session_group(
    engine: *const MuxEngine,
    session_id: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.read_session_group(session_id, i)
        })
    }
}

/// Copy the raw name bytes of `window_id` into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_window_name(
    engine: *const MuxEngine,
    window_id: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.read_window_name(window_id, i)
        })
    }
}

/// Read full state, flags, features, pan state and byte lengths of `client_id`
/// into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_client_details` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_client_details(
    engine: *const MuxEngine,
    client_id: u32,
    out: *mut MuxClientDetails,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_out(engine, out, |e, o| e.read_client_details(client_id, o)) }
}

/// Copy the raw name bytes of `client_id` into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_client_name(
    engine: *const MuxEngine,
    client_id: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.read_client_name(client_id, i)
        })
    }
}

/// Copy the raw TTY path bytes of `client_id` into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_client_tty(
    engine: *const MuxEngine,
    client_id: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.read_client_tty(client_id, i)
        })
    }
}

/// Copy the active key-table name bytes of `client_id` into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_client_key_table(
    engine: *const MuxEngine,
    client_id: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.read_client_key_table(client_id, i)
        })
    }
}

/// Copy the active status-message bytes of `client_id` into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_client_message(
    engine: *const MuxEngine,
    client_id: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.read_client_message(client_id, i)
        })
    }
}

/// Read control-mode `%output` state for `client_id` and `pane_id` into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_control_pane_output` disjoint
/// from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_control_pane_output(
    engine: *const MuxEngine,
    client_id: u32,
    pane_id: u32,
    out: *mut MuxControlPaneOutput,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_out(engine, out, |e, o| {
            Ok(e.read_control_pane_output(client_id, pane_id, o))
        })
    }
}

/// Read stored scalar facts, scrollbar state and byte lengths of `pane_id`
/// into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_pane_facts` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_pane_facts(
    engine: *const MuxEngine,
    pane_id: u32,
    out: *mut MuxPaneFacts,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_out(engine, out, |e, o| e.read_pane_facts(pane_id, o)) }
}

/// Copy raw bytes of the `MUX_PANE_BYTES_*` field for `pane_id` into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_pane_fact_bytes(
    engine: *const MuxEngine,
    pane_id: u32,
    field: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.read_pane_fact_bytes(pane_id, field, i)
        })
    }
}

/// Copy custom tab-stop column indices for `pane_id` into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable `uint32_t`
/// elements in one live allocation, `len` must point to one live, aligned,
/// writable `size_t`, and outputs must be disjoint from each other and
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_pane_tabs(
    engine: *const MuxEngine,
    pane_id: u32,
    out: *mut u32,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_slice(engine, out, cap, len, |e, i| e.read_pane_tabs(pane_id, i)) }
}

/// Read the top mode, stack depth and prompt presence of `pane_id` into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_pane_mode` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_pane_mode(
    engine: *const MuxEngine,
    pane_id: u32,
    out: *mut MuxPaneMode,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_out(engine, out, |e, o| Ok(e.read_pane_mode(pane_id, o))) }
}

/// Read resolved clock-mode colour and format style for `pane_id` into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_pane_clock_settings` disjoint
/// from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_pane_clock_settings(
    engine: *const MuxEngine,
    now_ms: u64,
    pane_id: u32,
    out: *mut MuxPaneClockSettings,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_out(engine, out, |e, o| {
            Ok(e.read_pane_clock_settings(now_ms, pane_id, o))
        })
    }
}

/// Read active copy-mode or view-mode settings and styles for `pane_id` into
/// `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_pane_copy_settings` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_pane_copy_settings(
    engine: *const MuxEngine,
    now_ms: u64,
    pane_id: u32,
    out: *mut MuxPaneCopySettings,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_out(engine, out, |e, o| {
            e.read_pane_copy_settings(now_ms, pane_id, o)
        })
    }
}

/// Copy raw bytes of the `MUX_PANE_COPY_BYTES_*` field for `pane_id` into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_pane_copy_bytes(
    engine: *const MuxEngine,
    pane_id: u32,
    field: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.read_pane_copy_bytes(pane_id, field, i)
        })
    }
}

/// Build the draw view for `client_id`'s active prompt and write its header to
/// `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_prompt_view` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_build_client_prompt_view(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
    width: u32,
    out: *mut MuxPromptView,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        build_out(engine, out, MuxEngine::invalidate_prompt_view, |e, o| {
            e.build_client_prompt_view(now_ms, client_id, width, o)
        })
    }
}

/// Build the draw view for `pane_id`'s active prompt and write its header to
/// `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_prompt_view` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_build_pane_prompt_view(
    engine: *mut MuxEngine,
    now_ms: u64,
    pane_id: u32,
    width: u32,
    height: u32,
    out: *mut MuxPromptView,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        build_out(engine, out, MuxEngine::invalidate_prompt_view, |e, o| {
            e.build_pane_prompt_view(now_ms, pane_id, width, height, o)
        })
    }
}

/// Copy the raw label bytes of the built prompt view into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_prompt_view_label(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_bytes(engine, out, cap, len, MuxEngine::prompt_view_label) }
}

/// Copy the raw input text bytes of the built prompt view into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_prompt_view_text(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_bytes(engine, out, cap, len, MuxEngine::prompt_view_text) }
}

/// Copy the rendered unstyled prompt bytes of the built prompt view into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_prompt_view_rendered(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_bytes(engine, out, cap, len, MuxEngine::prompt_view_rendered) }
}

/// Copy the styled spans of the built prompt view into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_prompt_view_spans(
    engine: *const MuxEngine,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_slice(engine, out, cap, len, MuxEngine::prompt_view_spans) }
}

/// Copy the concatenated span text bytes of the built prompt view into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_prompt_view_span_text(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_bytes(engine, out, cap, len, MuxEngine::prompt_view_span_text) }
}

/// Copy the concatenated span hyperlink bytes of the built prompt view into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_prompt_view_span_links(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_bytes(engine, out, cap, len, MuxEngine::prompt_view_span_links) }
}

/// Build the draw view for `pane_id`'s active tree chooser and write its header
/// to `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_tree_view` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_build_pane_tree_view(
    engine: *mut MuxEngine,
    now_ms: u64,
    pane_id: u32,
    width: u32,
    height: u32,
    out: *mut MuxTreeView,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(out.cast_const(), engine_range) {
        // SAFETY: `engine_range` verified non-null, aligned, and non-wrapping; caller guarantees a
        // live unfreed handle with exclusive access. `out` is never read or written.
        if let Some(handle) = unsafe { raw::engine_mut(engine) }
            && handle.is_alive()
        {
            handle.invalidate_tree_view();
        }
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `out`; caller
    // guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.invalidate_tree_view();
        // SAFETY: `out_disjoint` checks null, alignment, non-wrapping arithmetic, and
        // address-disjointness from `engine_range`; caller guarantees live exclusive writable
        // `mux_tree_view` during the call.
        let out = unsafe { raw::out_disjoint(out, "out", engine_range) }?;
        engine.build_pane_tree_view(now_ms, pane_id, width, height, out)
    })
}

/// Build the draw view for `pane_id`'s active tree chooser supplying on-demand
/// pane facts, writing any still-missing queries to `missing_out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `facts`
/// must be null (when `fact_count == 0`) or point to `fact_count` aligned,
/// initialized `mux_pane_fact_answer` entries whose nested slices live for the
/// call. `out` must point to one live, aligned, writable `mux_tree_view`.
/// `missing_out` must be null (when `missing_cap == 0`) or point to
/// `missing_cap` writable bytes in one live allocation. `missing_len` must
/// point to one live, aligned, writable `size_t`. Outputs must be pairwise
/// disjoint and disjoint from all inputs and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_build_pane_tree_view_with_facts(
    engine: *mut MuxEngine,
    now_ms: u64,
    pane_id: u32,
    width: u32,
    height: u32,
    facts: *const MuxPaneFactAnswer,
    fact_count: usize,
    out: *mut MuxTreeView,
    missing_out: *mut u8,
    missing_cap: usize,
    missing_len: *mut usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(out.cast_const(), engine_range)
        || raw::output_overlaps_engine_typed(missing_len.cast_const(), engine_range)
        || raw::output_overlaps_engine_slice(missing_out.cast_const(), missing_cap, engine_range)
    {
        // SAFETY: `engine_range` verified non-null, aligned, and non-wrapping; caller guarantees a
        // live unfreed handle with exclusive access. Overlapping outputs are never read or written.
        if let Some(handle) = unsafe { raw::engine_mut(engine) }
            && handle.is_alive()
        {
            handle.invalidate_tree_view();
        }
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `out`,
    // `missing_out`, and `missing_len`; caller guarantees a live unfreed handle with exclusive
    // access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.invalidate_tree_view();
        engine.with_fact_answers(|engine, fact_storage| {
            // SAFETY: `build_view_with_facts_args` checks null, alignment, limits, non-wrapping
            // arithmetic, and pairwise address-disjointness across inputs, outputs, and
            // `engine_range`; caller guarantees live initialized inputs and live exclusive
            // writable outputs.
            let (decoded_facts, out_ref, missing_into) = unsafe {
                raw::build_view_with_facts_args(
                    facts,
                    fact_count,
                    out,
                    missing_out,
                    missing_cap,
                    missing_len,
                    engine_range,
                    fact_storage,
                )
            }?;
            engine.build_pane_tree_view_with_facts(
                now_ms,
                pane_id,
                width,
                height,
                decoded_facts,
                out_ref,
                Some(missing_into),
            )
        })
    })
}

/// Copy the encoded missing pane-fact queries from the last tree-view build
/// into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_missing_facts(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_bytes(engine, out, cap, len, MuxEngine::tree_view_missing_facts) }
}

/// Copy the visible row headers of the built tree view into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_tree_view_row` elements in one live allocation, `len` must point to
/// one live, aligned, writable `size_t`, and outputs must be disjoint from
/// each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_rows(
    engine: *const MuxEngine,
    out: *mut MuxTreeViewRow,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_slice(engine, out, cap, len, MuxEngine::tree_view_rows) }
}

/// Copy the styled spans of one visible tree row into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_row_spans(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_slice(engine, out, cap, len, |e, i| {
            e.tree_view_row_spans(index, i)
        })
    }
}

/// Copy the concatenated text bytes of one visible tree row into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_row_text(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_bytes(engine, out, cap, len, |e, i| e.tree_view_row_text(index, i)) }
}

/// Copy the concatenated hyperlink bytes of one visible tree row into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_row_links(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.tree_view_row_links(index, i)
        })
    }
}

/// Copy the raw active filter bytes of the built tree view into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_filter(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_bytes(engine, out, cap, len, MuxEngine::tree_view_filter) }
}

/// Copy the raw active search pattern bytes of the built tree view into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_search(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_bytes(engine, out, cap, len, MuxEngine::tree_view_search) }
}

/// Copy the raw preview border title bytes of the built tree view into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_preview_title(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_bytes(engine, out, cap, len, MuxEngine::tree_view_preview_title) }
}

/// Copy the preview pane-slot headers of the built tree view into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_tree_preview_slot` elements in one live allocation, `len` must point
/// to one live, aligned, writable `size_t`, and outputs must be disjoint from
/// each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_preview_slots(
    engine: *const MuxEngine,
    out: *mut MuxTreePreviewSlot,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_slice(engine, out, cap, len, MuxEngine::tree_view_preview_slots) }
}

/// Copy the styled label spans of one tree preview slot into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_preview_slot_label_spans(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_slice(engine, out, cap, len, |e, i| {
            e.tree_view_preview_slot_label_spans(index, i)
        })
    }
}

/// Copy the label text bytes of one tree preview slot into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_preview_slot_label_text(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.tree_view_preview_slot_label_text(index, i)
        })
    }
}

/// Copy the label hyperlink bytes of one tree preview slot into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_preview_slot_label_links(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.tree_view_preview_slot_label_links(index, i)
        })
    }
}

/// Copy the preview line headers of the built tree view into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_status_line` elements in one live allocation, `len` must point to
/// one live, aligned, writable `size_t`, and outputs must be disjoint from
/// each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_preview_lines(
    engine: *const MuxEngine,
    out: *mut MuxViewStatusLine,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_slice(engine, out, cap, len, MuxEngine::tree_view_preview_lines) }
}

/// Copy the styled spans of one tree preview line into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_preview_line_spans(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_slice(engine, out, cap, len, |e, i| {
            e.tree_view_preview_line_spans(index, i)
        })
    }
}

/// Copy the concatenated text bytes of one tree preview line into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_preview_line_text(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.tree_view_preview_line_text(index, i)
        })
    }
}

/// Copy the concatenated hyperlink bytes of one tree preview line into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_preview_line_links(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.tree_view_preview_line_links(index, i)
        })
    }
}

/// Copy the help-overlay line headers of the built tree view into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_status_line` elements in one live allocation, `len` must point to
/// one live, aligned, writable `size_t`, and outputs must be disjoint from
/// each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_help_lines(
    engine: *const MuxEngine,
    out: *mut MuxViewStatusLine,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_slice(engine, out, cap, len, MuxEngine::tree_view_help_lines) }
}

/// Copy the styled spans of one tree help line into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_help_line_spans(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_slice(engine, out, cap, len, |e, i| {
            e.tree_view_help_line_spans(index, i)
        })
    }
}

/// Copy the concatenated text bytes of one tree help line into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_help_line_text(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.tree_view_help_line_text(index, i)
        })
    }
}

/// Copy the concatenated hyperlink bytes of one tree help line into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_help_line_links(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.tree_view_help_line_links(index, i)
        })
    }
}

/// Copy the plain ASCII editor waiting-box text of the built tree view into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_waiting_text(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_bytes(engine, out, cap, len, MuxEngine::tree_view_waiting_text) }
}

/// Build the draw view for `pane_id`'s active switch-mode chooser and write
/// its header to `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_switch_view` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_build_pane_switch_view(
    engine: *mut MuxEngine,
    now_ms: u64,
    pane_id: u32,
    width: u32,
    height: u32,
    out: *mut MuxSwitchView,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        build_out(engine, out, MuxEngine::invalidate_switch_view, |e, o| {
            e.build_pane_switch_view(now_ms, pane_id, width, height, o)
        })
    }
}

/// Copy the raw filter bytes of the built switch view into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_switch_view_filter(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_bytes(engine, out, cap, len, MuxEngine::switch_view_filter) }
}

/// Copy the visible row headers of the built switch view into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_switch_view_row` elements in one live allocation, `len` must point to
/// one live, aligned, writable `size_t`, and outputs must be disjoint from
/// each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_switch_view_rows(
    engine: *const MuxEngine,
    out: *mut MuxSwitchViewRow,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_slice(engine, out, cap, len, MuxEngine::switch_view_rows) }
}

/// Copy the styled spans of one visible switch row into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_switch_view_row_spans(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_slice(engine, out, cap, len, |e, i| {
            e.switch_view_row_spans(index, i)
        })
    }
}

/// Copy the concatenated text bytes of one visible switch row into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_switch_view_row_text(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.switch_view_row_text(index, i)
        })
    }
}

/// Copy the concatenated hyperlink bytes of one visible switch row into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_switch_view_row_links(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.switch_view_row_links(index, i)
        })
    }
}

/// Copy the length-prefixed start-command arguments of `pane_id` into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_pane_start_command(
    engine: *const MuxEngine,
    pane_id: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_bytes(engine, out, cap, len, |e, i| {
            e.read_pane_start_command(pane_id, i)
        })
    }
}

/// Copy the clickable ranges of the built prompt view into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_range` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_prompt_view_ranges(
    engine: *const MuxEngine,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe { read_slice(engine, out, cap, len, MuxEngine::prompt_view_ranges) }
}

/// Copy the clickable ranges of one visible tree row into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_range` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_row_ranges(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_slice(engine, out, cap, len, |e, i| {
            e.tree_view_row_ranges(index, i)
        })
    }
}

/// Copy the clickable label ranges of one tree preview slot into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_range` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_preview_slot_label_ranges(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_slice(engine, out, cap, len, |e, i| {
            e.tree_view_preview_slot_label_ranges(index, i)
        })
    }
}

/// Copy the clickable ranges of one tree preview line into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_range` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_preview_line_ranges(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_slice(engine, out, cap, len, |e, i| {
            e.tree_view_preview_line_ranges(index, i)
        })
    }
}

/// Copy the clickable ranges of one tree help line into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_range` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_tree_view_help_line_ranges(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_slice(engine, out, cap, len, |e, i| {
            e.tree_view_help_line_ranges(index, i)
        })
    }
}

/// Copy the clickable ranges of one visible switch row into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_range` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_switch_view_row_ranges(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
) -> i32 {
    // SAFETY: caller meets the pointer and borrowing rules documented above.
    unsafe {
        read_slice(engine, out, cap, len, |e, i| {
            e.switch_view_row_ranges(index, i)
        })
    }
}
