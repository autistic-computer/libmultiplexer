#![expect(
    unsafe_code,
    reason = "the C entry points take raw pointers and are exported unmangled"
)]

use crate::{
    abi::MuxPaneFactAnswer,
    handle::MuxEngine,
    raw,
    status::Code,
    view_abi::{
        MuxClientView, MuxViewDisplayPaneEntry, MuxViewDisplayPanes, MuxViewMenu, MuxViewMenuRow,
        MuxViewPane, MuxViewPaneStatus, MuxViewPopup, MuxViewRange, MuxViewRun, MuxViewSpan,
        MuxViewStatusLine,
    },
};

/// Build a client's rendered view into the handle's view buffer and write its
/// summary to `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_client_view` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_build_client_view(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
    out: *mut MuxClientView,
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
            handle.invalidate_client_view();
        }
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `out`; caller
    // guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.invalidate_client_view();
        // SAFETY: `out_disjoint` checks null, alignment, non-wrapping arithmetic, and
        // address-disjointness from `engine_range`; caller guarantees live exclusive writable
        // `mux_client_view` during the call.
        let out = unsafe { raw::out_disjoint(out, "out", engine_range) }?;
        engine.build_client_view(now_ms, client_id, out)
    })
}

/// Build a client's rendered view supplying on-demand pane facts, writing any
/// still-missing queries to `missing_out` on `MUX_NEED_FACTS`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `facts`
/// must be null (when `fact_count == 0`) or point to `fact_count` aligned,
/// initialized `mux_pane_fact_answer` entries whose nested slices live for the
/// call. `out` must point to one live, aligned, writable `mux_client_view`.
/// `missing_out` must be null (when `missing_cap == 0`) or point to
/// `missing_cap` writable bytes in one live allocation. `missing_len` must
/// point to one live, aligned, writable `size_t`. Outputs must be pairwise
/// disjoint and disjoint from all inputs and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_build_client_view_with_facts(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
    facts: *const MuxPaneFactAnswer,
    fact_count: usize,
    out: *mut MuxClientView,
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
            handle.invalidate_client_view();
        }
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `out`,
    // `missing_out`, and `missing_len`; caller guarantees a live unfreed handle with exclusive
    // access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.invalidate_client_view();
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
            engine.build_client_view_with_facts(
                now_ms,
                client_id,
                decoded_facts,
                out_ref,
                Some(missing_into),
            )
        })
    })
}

/// Copy the encoded missing pane-fact queries from the last client-view build
/// into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_missing_facts(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_missing_facts(into)
    })
}

/// Copy the panes of the built client view into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_pane` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_panes(
    engine: *const MuxEngine,
    out: *mut MuxViewPane,
    cap: usize,
    len: *mut usize,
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
        engine.view_panes(into)
    })
}

/// Copy the cell runs of the built client view into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable `mux_view_run`
/// elements in one live allocation, `len` must point to one live, aligned,
/// writable `size_t`, and outputs must be disjoint from each other and
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_runs(
    engine: *const MuxEngine,
    out: *mut MuxViewRun,
    cap: usize,
    len: *mut usize,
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
        engine.view_runs(into)
    })
}

/// Read the header of one status line from the built client view into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_view_status_line` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_status_line_info(
    engine: *const MuxEngine,
    line_index: u32,
    out: *mut MuxViewStatusLine,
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
        // `mux_view_status_line` during the call.
        let out = unsafe { raw::out_disjoint(out, "out", engine_range) }?;
        engine.view_status_line_info(line_index, out)
    })
}

/// Copy the styled spans of one status line into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_status_line_spans(
    engine: *const MuxEngine,
    line_index: u32,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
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
        engine.view_status_line_spans(line_index, into)
    })
}

/// Copy the clickable ranges of one status line into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_range` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_status_line_ranges(
    engine: *const MuxEngine,
    line_index: u32,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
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
        engine.view_status_line_ranges(line_index, into)
    })
}

/// Copy the concatenated text bytes of one status line into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_status_line_text(
    engine: *const MuxEngine,
    line_index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_status_line_text(line_index, into)
    })
}

/// Copy the concatenated hyperlink bytes of one status line into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_status_line_links(
    engine: *const MuxEngine,
    line_index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_status_line_links(line_index, into)
    })
}

/// Copy the pane border status line headers of the built client view into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_pane_status` elements in one live allocation, `len` must point to
/// one live, aligned, writable `size_t`, and outputs must be disjoint from
/// each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_pane_status_lines(
    engine: *const MuxEngine,
    out: *mut MuxViewPaneStatus,
    cap: usize,
    len: *mut usize,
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
        engine.view_pane_status_lines(into)
    })
}

/// Copy the styled spans of one pane border status line into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_pane_status_spans(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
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
        engine.view_pane_status_spans(index, into)
    })
}

/// Copy the clickable ranges of one pane border status line into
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
pub unsafe extern "C" fn mux_view_pane_status_ranges(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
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
        engine.view_pane_status_ranges(index, into)
    })
}

/// Copy the concatenated text bytes of one pane border status line into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_pane_status_text(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_pane_status_text(index, into)
    })
}

/// Copy the concatenated hyperlink bytes of one pane border status line into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_pane_status_links(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_pane_status_links(index, into)
    })
}

/// Copy the styled spans of the active status-bar override into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_override_spans(
    engine: *const MuxEngine,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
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
        engine.view_override_spans(into)
    })
}

/// Copy the concatenated text bytes of the status-bar override into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_override_text(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_override_text(into)
    })
}

/// Copy the concatenated hyperlink bytes of the status-bar override into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_override_links(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_override_links(into)
    })
}

/// Copy the unstyled raw message or prompt bytes of the status-bar override
/// into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_override_raw_text(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_override_raw_text(into)
    })
}

/// Read the active menu overlay header of the built client view into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_view_menu` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_menu_info(
    engine: *const MuxEngine,
    out: *mut MuxViewMenu,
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
        // `mux_view_menu` during the call.
        let out = unsafe { raw::out_disjoint(out, "out", engine_range) }?;
        engine.view_menu_info(out)
    })
}

/// Copy the styled spans of the menu overlay title into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_menu_title_spans(
    engine: *const MuxEngine,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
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
        engine.view_menu_title_spans(into)
    })
}

/// Copy the concatenated text bytes of the menu overlay title into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_menu_title_text(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_menu_title_text(into)
    })
}

/// Copy the concatenated hyperlink bytes of the menu overlay title into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_menu_title_links(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_menu_title_links(into)
    })
}

/// Copy the menu overlay row headers into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_menu_row` elements in one live allocation, `len` must point to
/// one live, aligned, writable `size_t`, and outputs must be disjoint from
/// each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_menu_rows(
    engine: *const MuxEngine,
    out: *mut MuxViewMenuRow,
    cap: usize,
    len: *mut usize,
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
        engine.view_menu_rows(into)
    })
}

/// Copy the styled spans of one menu overlay row into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_menu_row_spans(
    engine: *const MuxEngine,
    row_index: u32,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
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
        engine.view_menu_row_spans(row_index, into)
    })
}

/// Copy the concatenated text bytes of one menu overlay row into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_menu_row_text(
    engine: *const MuxEngine,
    row_index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_menu_row_text(row_index, into)
    })
}

/// Copy the concatenated hyperlink bytes of one menu overlay row into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_menu_row_links(
    engine: *const MuxEngine,
    row_index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_menu_row_links(row_index, into)
    })
}

/// Read the active popup overlay header of the built client view into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_view_popup` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_popup_info(
    engine: *const MuxEngine,
    out: *mut MuxViewPopup,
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
        // `mux_view_popup` during the call.
        let out = unsafe { raw::out_disjoint(out, "out", engine_range) }?;
        engine.view_popup_info(out)
    })
}

/// Copy the styled spans of the popup overlay title into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_popup_title_spans(
    engine: *const MuxEngine,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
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
        engine.view_popup_title_spans(into)
    })
}

/// Copy the concatenated text bytes of the popup overlay title into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_popup_title_text(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_popup_title_text(into)
    })
}

/// Copy the concatenated hyperlink bytes of the popup overlay title into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_popup_title_links(
    engine: *const MuxEngine,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_popup_title_links(into)
    })
}

/// Read the active display-panes overlay header of the built client view into
/// `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_view_display_panes` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_display_panes_info(
    engine: *const MuxEngine,
    out: *mut MuxViewDisplayPanes,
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
        // `mux_view_display_panes` during the call.
        let out = unsafe { raw::out_disjoint(out, "out", engine_range) }?;
        engine.view_display_panes_info(out)
    })
}

/// Copy the display-panes overlay entries into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_display_pane_entry` elements in one live allocation, `len` must
/// point to one live, aligned, writable `size_t`, and outputs must be disjoint
/// from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_display_panes_entries(
    engine: *const MuxEngine,
    out: *mut MuxViewDisplayPaneEntry,
    cap: usize,
    len: *mut usize,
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
        engine.view_display_panes_entries(into)
    })
}

/// Copy the styled format spans of one display-panes entry into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_span` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_display_panes_entry_format_spans(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewSpan,
    cap: usize,
    len: *mut usize,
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
        engine.view_display_panes_entry_format_spans(index, into)
    })
}

/// Copy the concatenated format text bytes of one display-panes entry into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_display_panes_entry_format_text(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_display_panes_entry_format_text(index, into)
    })
}

/// Copy the concatenated format hyperlink bytes of one display-panes entry into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// outputs must be disjoint from each other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_display_panes_entry_format_links(
    engine: *const MuxEngine,
    index: u32,
    out: *mut u8,
    cap: usize,
    len: *mut usize,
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
        engine.view_display_panes_entry_format_links(index, into)
    })
}

/// Copy the clickable ranges of the status-bar override into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_range` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_override_ranges(
    engine: *const MuxEngine,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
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
        engine.view_override_ranges(into)
    })
}

/// Copy the clickable ranges of the menu overlay title into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_range` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_menu_title_ranges(
    engine: *const MuxEngine,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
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
        engine.view_menu_title_ranges(into)
    })
}

/// Copy the clickable ranges of one menu overlay row into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_range` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_menu_row_ranges(
    engine: *const MuxEngine,
    row_index: u32,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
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
        engine.view_menu_row_ranges(row_index, into)
    })
}

/// Copy the clickable ranges of the popup overlay title into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_view_range` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_view_popup_title_ranges(
    engine: *const MuxEngine,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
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
        engine.view_popup_title_ranges(into)
    })
}

/// Copy the clickable format ranges of one display-panes entry into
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
pub unsafe extern "C" fn mux_view_display_panes_entry_format_ranges(
    engine: *const MuxEngine,
    index: u32,
    out: *mut MuxViewRange,
    cap: usize,
    len: *mut usize,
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
        engine.view_display_panes_entry_format_ranges(index, into)
    })
}
