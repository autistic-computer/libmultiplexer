#![expect(
    unsafe_code,
    reason = "C entry points take raw pointers and are exported unmangled"
)]

use multiplexer_layout::LAYOUT_INPUT_BYTES_MAX;

pub use crate::layout_abi::{
    MuxLayoutFloatOptions, MuxLayoutFloatingMove, MuxLayoutFloatingOptions, MuxLayoutPaneState,
    MuxLayoutPosition, MuxLayoutSplitWithOptions,
};
use crate::{
    layout_abi::{
        LayoutOutcome, MuxLayoutPane, MuxLayoutPresetOptions, MuxLayoutSize, MuxLayoutSplitOptions,
        decode_axis, decode_border, decode_float_options, decode_floating_move,
        decode_floating_options, decode_focus, decode_placement, decode_preset,
        decode_preset_options, decode_required_size, decode_resize_anchor, decode_rotate,
        decode_split_options, decode_split_with_options, decode_z_move, decode_zoom,
        validate_window_size,
    },
    layout_handle::{self, MuxLayout},
    layout_raw,
};

/// Create a layout of `width` by `height` cells with one active pane.
///
/// # Safety
///
/// `out` must be null or point to aligned, writable storage for `mux_layout *`
/// that is exclusive for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_create(
    width: u32,
    height: u32,
    first_pane_id: u32,
    out: *mut *mut MuxLayout,
) -> i32 {
    layout_handle::unattached(|| {
        let _ = layout_raw::validate_typed(out.cast_const(), "out")?;
        let layout = MuxLayout::create(width, height, first_pane_id)?;
        // SAFETY: `out` passed `validate_typed` and is exclusively writable for this call.
        let out_slot = unsafe { layout_raw::out(out, "out") }?;
        out_slot.write(Box::into_raw(Box::new(layout)));
        Ok(LayoutOutcome::Done)
    })
}

/// Free a [`MuxLayout`] handle (no-op when null).
///
/// # Safety
///
/// `layout` must be null or a live handle returned by `mux_layout_create` that
/// has not been freed, is not in use by another call, and is synchronized with
/// any prior call on another thread. The caller must not use `layout`
/// afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_free(layout: *mut MuxLayout) {
    // SAFETY: the caller passes null or a live handle, synchronized across threads, and transfers
    // ownership here; `layout_owned` checks alignment and wrap before calling `Box::from_raw`.
    let owned = unsafe { layout_raw::layout_owned(layout) };
    layout_handle::shield((), || drop(owned));
}

/// Split `target_pane` using `options` and write the new pane ID to
/// `out_pane_id`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `options` must point to
/// aligned, initialized `mux_layout_split_options` storage that is not changed
/// during the call. `out_pane_id` must point to aligned, writable `uint32_t`
/// storage that is exclusive for the call. Neither may overlap the other or
/// `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_split(
    layout: *mut MuxLayout,
    target_pane: u32,
    options: *const MuxLayoutSplitOptions,
    out_pane_id: *mut u32,
) -> i32 {
    let (decoded, out_pane_id) = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        // SAFETY: validates alignment, extents, and disjointness before borrowing.
        let (options, out_pane_id) = unsafe {
            layout_raw::input_and_out_disjoint(
                options,
                "options",
                out_pane_id,
                "out_pane_id",
                layout_range,
            )
        }?;
        let decoded = decode_split_options(options)?;
        Ok((decoded, out_pane_id))
    }) {
        Ok(prepared) => prepared,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `options` and `out_pane_id`;
    // the caller guarantees a live handle with no concurrent calls and cross-thread
    // synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.split(target_pane, decoded, out_pane_id)
    })
}

/// Split the full window using `options` and write the new pane ID to
/// `out_pane_id`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `options` must point to
/// aligned, initialized `mux_layout_split_options` storage that is not changed
/// during the call. `out_pane_id` must point to aligned, writable `uint32_t`
/// storage that is exclusive for the call. Neither may overlap the other or
/// `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_split_full(
    layout: *mut MuxLayout,
    options: *const MuxLayoutSplitOptions,
    out_pane_id: *mut u32,
) -> i32 {
    let (decoded, out_pane_id) = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        // SAFETY: validates alignment, extents, and disjointness before borrowing.
        let (options, out_pane_id) = unsafe {
            layout_raw::input_and_out_disjoint(
                options,
                "options",
                out_pane_id,
                "out_pane_id",
                layout_range,
            )
        }?;
        let decoded = decode_split_options(options)?;
        Ok((decoded, out_pane_id))
    }) {
        Ok(prepared) => prepared,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `options` and `out_pane_id`;
    // the caller guarantees a live handle with no concurrent calls and cross-thread
    // synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.split_full(decoded, out_pane_id))
}

/// Resize `target_pane` along `axis` by `delta` cells.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_resize_pane(
    layout: *mut MuxLayout,
    target_pane: u32,
    axis: u32,
    delta: i64,
) -> i32 {
    let axis = match layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        decode_axis(axis)
    }) {
        Ok(axis) => axis,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.resize_pane(target_pane, axis, delta)
    })
}

/// Resize `target_pane` along `axis` to an absolute cell or percentage size.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `size` must point to
/// aligned, initialized `mux_layout_size` storage that is not changed during
/// the call and does not overlap `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_resize_pane_to(
    layout: *mut MuxLayout,
    target_pane: u32,
    axis: u32,
    size: *const MuxLayoutSize,
) -> i32 {
    let (axis, size) = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        let raw_size = unsafe { layout_raw::input_disjoint(size, "size", layout_range) }?;
        let axis = decode_axis(axis)?;
        let size = decode_required_size(*raw_size, "resize")?;
        Ok((axis, size))
    }) {
        Ok(prepared) => prepared,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `size`; the caller guarantees
    // a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.resize_pane_to(target_pane, axis, size)
    })
}

/// Resize the window to `width` by `height` cells and refit the tree.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_resize_window(
    layout: *mut MuxLayout,
    width: u32,
    height: u32,
) -> i32 {
    if let Err(status) = layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        validate_window_size(width, height)
    }) {
        return status;
    }
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.resize_window(width, height))
}

/// Remove `pane_id` from the layout.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_remove(layout: *mut MuxLayout, pane_id: u32) -> i32 {
    // SAFETY: the caller passes null or a live handle with no concurrent calls and cross-thread
    // synchronization; `layout_mut` checks null, alignment, and wrap before borrowing.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.remove(pane_id))
}

/// Swap `source_pane` and `target_pane` using the given `focus` policy.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_swap_panes(
    layout: *mut MuxLayout,
    source_pane: u32,
    target_pane: u32,
    focus: u32,
) -> i32 {
    let focus = match layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        decode_focus(focus)
    }) {
        Ok(focus) => focus,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.swap_panes(source_pane, target_pane, focus)
    })
}

/// Rotate panes in `direction`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_rotate(layout: *mut MuxLayout, direction: u32) -> i32 {
    let direction = match layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        decode_rotate(direction)
    }) {
        Ok(direction) => direction,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.rotate(direction))
}

/// Evenly spread the pane children of the closest ancestor split of
/// `target_pane` that can change.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_spread(layout: *mut MuxLayout, target_pane: u32) -> i32 {
    // SAFETY: the caller passes null or a live handle with no concurrent calls and cross-thread
    // synchronization; `layout_mut` checks null, alignment, and wrap before borrowing.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.spread(target_pane))
}

/// Select `pane_id` as the active pane.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_select_pane(layout: *mut MuxLayout, pane_id: u32) -> i32 {
    // SAFETY: the caller passes null or a live handle with no concurrent calls and cross-thread
    // synchronization; `layout_mut` checks null, alignment, and wrap before borrowing.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.select_pane(pane_id))
}

/// Apply a named preset layout (`MUX_LAYOUT_PRESET_*`).
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_select_preset(layout: *mut MuxLayout, preset: u32) -> i32 {
    let preset = match layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        decode_preset(preset)
    }) {
        Ok(preset) => preset,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.select_preset(preset))
}

/// Apply the next preset in cycle order and write its ID to `out_preset`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out_preset` must point to
/// aligned, writable `uint32_t` storage that is exclusive for the call and
/// does not overlap `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_select_next_preset(
    layout: *mut MuxLayout,
    out_preset: *mut u32,
) -> i32 {
    let out_preset = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        unsafe { layout_raw::out_disjoint(out_preset, "out_preset", layout_range) }
    }) {
        Ok(out_preset) => out_preset,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out_preset`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.select_next_preset(out_preset))
}

/// Apply the previous preset in cycle order and write its ID to `out_preset`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out_preset` must point to
/// aligned, writable `uint32_t` storage that is exclusive for the call and
/// does not overlap `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_select_previous_preset(
    layout: *mut MuxLayout,
    out_preset: *mut u32,
) -> i32 {
    let out_preset = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        unsafe { layout_raw::out_disjoint(out_preset, "out_preset", layout_range) }
    }) {
        Ok(out_preset) => out_preset,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out_preset`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.select_previous_preset(out_preset))
}

/// Re-apply the most recently selected preset layout.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_repeat_last_preset(layout: *mut MuxLayout) -> i32 {
    // SAFETY: the caller passes null or a live handle with no concurrent calls and cross-thread
    // synchronization; `layout_mut` checks null, alignment, and wrap before borrowing.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, MuxLayout::repeat_last_preset)
}

/// Replace the preset options used by `main-*` and `tiled` presets.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `options` must point to
/// aligned, initialized `mux_layout_preset_options` storage that is not
/// changed during the call and does not overlap `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_set_preset_options(
    layout: *mut MuxLayout,
    options: *const MuxLayoutPresetOptions,
) -> i32 {
    let options = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        let raw_options = unsafe { layout_raw::input_disjoint(options, "options", layout_range) }?;
        decode_preset_options(raw_options)
    }) {
        Ok(options) => options,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `options`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.set_preset_options(options);
        Ok(LayoutOutcome::Done)
    })
}

/// Parse and apply a classic v1 or JSON v2 layout string from `data[0..len]`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `data` must be null (when
/// `len == 0`) or point to `len` initialized bytes that are not changed during
/// the call and are disjoint from `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_select_layout(
    layout: *mut MuxLayout,
    data: *const u8,
    len: usize,
) -> i32 {
    let bytes = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        // SAFETY: checks `LAYOUT_INPUT_BYTES_MAX`, null, extent, and disjointness before
        // borrowing.
        unsafe {
            layout_raw::bytes_in_disjoint(data, len, LAYOUT_INPUT_BYTES_MAX, "layout", layout_range)
        }
    }) {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `bytes`; the caller guarantees
    // a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.select_layout(bytes))
}

/// Zoom `target_pane` to fill the window.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_zoom(layout: *mut MuxLayout, target_pane: u32) -> i32 {
    // SAFETY: the caller passes null or a live handle with no concurrent calls and cross-thread
    // synchronization; `layout_mut` checks null, alignment, and wrap before borrowing.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.zoom(target_pane))
}

/// Unzoom the window back to its saved tiled layout.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_unzoom(layout: *mut MuxLayout) -> i32 {
    // SAFETY: the caller passes null or a live handle with no concurrent calls and cross-thread
    // synchronization; `layout_mut` checks null, alignment, and wrap before borrowing.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, MuxLayout::unzoom)
}

/// Toggle zoom on `target_pane` (unzoom if zoomed, zoom otherwise).
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_toggle_zoom(layout: *mut MuxLayout, target_pane: u32) -> i32 {
    // SAFETY: the caller passes null or a live handle with no concurrent calls and cross-thread
    // synchronization; `layout_mut` checks null, alignment, and wrap before borrowing.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.toggle_zoom(target_pane))
}

/// Write `1` to `out_zoomed` if the window is zoomed, or `0` otherwise.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out_zoomed` must point to
/// aligned, writable `uint32_t` storage that is exclusive for the call and
/// disjoint from `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_is_zoomed(
    layout: *const MuxLayout,
    out_zoomed: *mut u32,
) -> i32 {
    let out_zoomed = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        unsafe { layout_raw::out_disjoint(out_zoomed, "out_zoomed", layout_range) }
    }) {
        Ok(out_zoomed) => out_zoomed,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out_zoomed`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| Ok(layout.is_zoomed(out_zoomed)))
}

/// Write the zoomed pane ID to `out_pane_id`, or return `1` (`MUX_ABSENT`) if
/// not zoomed.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out_pane_id` must point
/// to aligned, writable `uint32_t` storage that is exclusive for the call and
/// disjoint from `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_zoomed_pane(
    layout: *const MuxLayout,
    out_pane_id: *mut u32,
) -> i32 {
    let out_pane_id = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        unsafe { layout_raw::out_disjoint(out_pane_id, "out_pane_id", layout_range) }
    }) {
        Ok(out_pane_id) => out_pane_id,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out_pane_id`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| Ok(layout.zoomed_pane(out_pane_id)))
}

/// Split `target_pane` with explicit scope, zoom and floating border options.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `options` must point to
/// aligned, initialized `mux_layout_split_with_options` storage that is not
/// changed during the call. `out_pane_id` must point to aligned, writable
/// `uint32_t` storage that is exclusive for the call. Neither may overlap the
/// other or `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_split_with(
    layout: *mut MuxLayout,
    target_pane: u32,
    options: *const MuxLayoutSplitWithOptions,
    out_pane_id: *mut u32,
) -> i32 {
    let (decoded, out_pane_id) = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        // SAFETY: validates alignment, extents, and disjointness before borrowing.
        let (options, out_pane_id) = unsafe {
            layout_raw::input_and_out_disjoint(
                options,
                "options",
                out_pane_id,
                "out_pane_id",
                layout_range,
            )
        }?;
        let decoded = decode_split_with_options(options)?;
        Ok((decoded, out_pane_id))
    }) {
        Ok(prepared) => prepared,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `options` and `out_pane_id`;
    // the caller guarantees a live handle with no concurrent calls and cross-thread
    // synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.split_with(target_pane, decoded, out_pane_id)
    })
}

/// Select `pane_id` using the given `zoom` policy.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_select_pane_with_zoom(
    layout: *mut MuxLayout,
    pane_id: u32,
    zoom: u32,
) -> i32 {
    let zoom = match layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        decode_zoom(zoom)
    }) {
        Ok(zoom) => zoom,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.select_pane_with_zoom(pane_id, zoom))
}

/// Swap `source_pane` and `target_pane` with explicit `focus` and `zoom`
/// policies.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_swap_panes_with_zoom(
    layout: *mut MuxLayout,
    source_pane: u32,
    target_pane: u32,
    focus: u32,
    zoom: u32,
) -> i32 {
    let (focus, zoom) = match layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        Ok((decode_focus(focus)?, decode_zoom(zoom)?))
    }) {
        Ok(policies) => policies,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.swap_panes_with_zoom(source_pane, target_pane, focus, zoom)
    })
}

/// Rotate panes in `direction` with the given `zoom` policy.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_rotate_with_zoom(
    layout: *mut MuxLayout,
    direction: u32,
    zoom: u32,
) -> i32 {
    let (direction, zoom) = match layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        Ok((decode_rotate(direction)?, decode_zoom(zoom)?))
    }) {
        Ok(args) => args,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.rotate_with_zoom(direction, zoom))
}

/// Add a floating pane anchored at `target_pane` and write its ID to
/// `out_pane_id`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `options` must point to
/// aligned, initialized `mux_layout_floating_options` storage that is not
/// changed during the call. `out_pane_id` must point to aligned, writable
/// `uint32_t` storage that is exclusive for the call. Neither may overlap the
/// other or `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_add_floating_pane(
    layout: *mut MuxLayout,
    target_pane: u32,
    options: *const MuxLayoutFloatingOptions,
    out_pane_id: *mut u32,
) -> i32 {
    let (decoded, out_pane_id) = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        // SAFETY: validates alignment, extents, and disjointness before borrowing.
        let (options, out_pane_id) = unsafe {
            layout_raw::input_and_out_disjoint(
                options,
                "options",
                out_pane_id,
                "out_pane_id",
                layout_range,
            )
        }?;
        let decoded = decode_floating_options(options)?;
        Ok((decoded, out_pane_id))
    }) {
        Ok(prepared) => prepared,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `options` and `out_pane_id`;
    // the caller guarantees a live handle with no concurrent calls and cross-thread
    // synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.add_floating_pane(target_pane, decoded, out_pane_id)
    })
}

/// Move floating `target_pane` by absolute or relative offsets in `spec`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `spec` must point to
/// aligned, initialized `mux_layout_floating_move` storage that is not changed
/// during the call and does not overlap `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_move_floating_pane(
    layout: *mut MuxLayout,
    target_pane: u32,
    spec: *const MuxLayoutFloatingMove,
) -> i32 {
    let decoded = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        let raw_spec = unsafe { layout_raw::input_disjoint(spec, "spec", layout_range) }?;
        decode_floating_move(raw_spec)
    }) {
        Ok(decoded) => decoded,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `spec`; the caller guarantees
    // a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.move_floating_pane(target_pane, decoded)
    })
}

/// Place floating `target_pane` at a named `MUX_LAYOUT_PLACEMENT_*` anchor.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_place_floating_pane(
    layout: *mut MuxLayout,
    target_pane: u32,
    placement: u32,
) -> i32 {
    let placement = match layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        decode_placement(placement)
    }) {
        Ok(placement) => placement,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.place_floating_pane(target_pane, placement)
    })
}

/// Resize floating `target_pane` along `axis` by `delta` cells at `anchor`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_resize_floating_pane(
    layout: *mut MuxLayout,
    target_pane: u32,
    axis: u32,
    delta: i64,
    anchor: u32,
) -> i32 {
    let (axis, anchor) = match layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        Ok((decode_axis(axis)?, decode_resize_anchor(anchor)?))
    }) {
        Ok(args) => args,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.resize_floating_pane(target_pane, axis, delta, anchor)
    })
}

/// Resize floating `target_pane` along `axis` to an absolute cell or
/// percentage size.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `size` must point to
/// aligned, initialized `mux_layout_size` storage that is not changed during
/// the call and does not overlap `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_resize_floating_pane_to(
    layout: *mut MuxLayout,
    target_pane: u32,
    axis: u32,
    size: *const MuxLayoutSize,
) -> i32 {
    let (axis, size) = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        let raw_size = unsafe { layout_raw::input_disjoint(size, "size", layout_range) }?;
        let axis = decode_axis(axis)?;
        let size = decode_required_size(*raw_size, "resize")?;
        Ok((axis, size))
    }) {
        Ok(prepared) => prepared,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `size`; the caller guarantees
    // a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.resize_floating_pane_to(target_pane, axis, size)
    })
}

/// Reorder floating `target_pane` in z-order using a `MUX_LAYOUT_Z_*` move.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_reorder_floating_pane(
    layout: *mut MuxLayout,
    target_pane: u32,
    movement: u32,
) -> i32 {
    let movement = match layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        decode_z_move(movement)
    }) {
        Ok(movement) => movement,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.reorder_floating_pane(target_pane, movement)
    })
}

/// Set the stacking rank `z_index` (`0` is frontmost) of floating
/// `target_pane`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_set_floating_z_index(
    layout: *mut MuxLayout,
    target_pane: u32,
    z_index: u32,
) -> i32 {
    // SAFETY: the caller passes null or a live handle with no concurrent calls and cross-thread
    // synchronization; `layout_mut` checks null, alignment, and wrap before borrowing.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| {
        layout.set_floating_z_index(target_pane, z_index)
    })
}

/// Convert tiled `target_pane` into a floating pane using `options`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `options` must point to
/// aligned, initialized `mux_layout_float_options` storage that is not changed
/// during the call and does not overlap `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_float_pane(
    layout: *mut MuxLayout,
    target_pane: u32,
    options: *const MuxLayoutFloatOptions,
) -> i32 {
    let decoded = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        let raw_options = unsafe { layout_raw::input_disjoint(options, "options", layout_range) }?;
        decode_float_options(raw_options)
    }) {
        Ok(decoded) => decoded,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `options`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.float_pane(target_pane, decoded))
}

/// Convert floating `target_pane` back into the tiled tree with `focus` policy.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_retile_pane(
    layout: *mut MuxLayout,
    target_pane: u32,
    focus: u32,
) -> i32 {
    let focus = match layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        decode_focus(focus)
    }) {
        Ok(focus) => focus,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.retile_pane(target_pane, focus))
}

/// Set the `MUX_LAYOUT_BORDER_*` style recorded for `pane_id`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_set_pane_border(
    layout: *mut MuxLayout,
    pane_id: u32,
    border: u32,
) -> i32 {
    let border = match layout_handle::prevalidate(|| {
        let _ = layout_raw::validate_typed(layout.cast_const(), "layout")?;
        decode_border(border)
    }) {
        Ok(border) => border,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed`; the caller guarantees a live handle with no
    // concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_mut(layout) };
    MuxLayout::enter_mut(layout, |layout| layout.set_pane_border(pane_id, border))
}

/// Write the modal pane ID to `out_pane_id`, or return `1` (`MUX_ABSENT`) if
/// none exists.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out_pane_id` must point
/// to aligned, writable `uint32_t` storage that is exclusive for the call and
/// disjoint from `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_modal_pane(
    layout: *const MuxLayout,
    out_pane_id: *mut u32,
) -> i32 {
    let out_pane_id = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        unsafe { layout_raw::out_disjoint(out_pane_id, "out_pane_id", layout_range) }
    }) {
        Ok(out_pane_id) => out_pane_id,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out_pane_id`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| Ok(layout.modal_pane(out_pane_id)))
}

/// Write the window dimensions in cells to `width` and `height`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `width` and `height` must
/// each point to aligned, writable `uint32_t` storage that is exclusive for
/// the call, pairwise disjoint, and disjoint from `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_window_size(
    layout: *const MuxLayout,
    width: *mut u32,
    height: *mut u32,
) -> i32 {
    let (width, height) = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, extents, and pairwise disjointness before borrowing.
        unsafe { layout_raw::two_outs_disjoint(width, "width", height, "height", layout_range) }
    }) {
        Ok(outputs) => outputs,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `width` and `height`; the
    // caller guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| Ok(layout.window_size(width, height)))
}

/// Write the total pane count in `layout` to `count`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `count` must point to
/// aligned, writable `uint32_t` storage that is exclusive for the call and
/// disjoint from `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_pane_count(layout: *const MuxLayout, count: *mut u32) -> i32 {
    let count = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        unsafe { layout_raw::out_disjoint(count, "count", layout_range) }
    }) {
        Ok(count) => count,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `count`; the caller guarantees
    // a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| Ok(layout.pane_count(count)))
}

/// Read one pane's unsigned rectangle and state into `out` by `pane_id`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out` must point to
/// aligned, writable `mux_layout_pane` storage that is exclusive for the call
/// and disjoint from `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_find_pane(
    layout: *const MuxLayout,
    pane_id: u32,
    out: *mut MuxLayoutPane,
) -> i32 {
    let out = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        unsafe { layout_raw::out_disjoint(out, "out", layout_range) }
    }) {
        Ok(out) => out,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out`; the caller guarantees a
    // live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| layout.pane(pane_id, out))
}

/// Copy all panes with unsigned coordinates in pane order into `out[0..*len]`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out` must be null (when
/// `cap == 0`) or point to `cap` aligned, writable `mux_layout_pane` elements
/// exclusive for the call. `len` must point to aligned, writable `size_t`
/// storage exclusive for the call. Neither may overlap the other or `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_panes(
    layout: *const MuxLayout,
    out: *mut MuxLayoutPane,
    cap: usize,
    len: *mut usize,
) -> i32 {
    let into = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, capacity limit, extents, and pairwise disjointness.
        unsafe { layout_raw::slice_out_disjoint(out, cap, len, "out", layout_range) }
    }) {
        Ok(into) => into,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out` and `len`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| layout.panes(into))
}

/// Read one pane's signed rectangle and state into `out` by `pane_id`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out` must point to
/// aligned, writable `mux_layout_pane_state` storage that is exclusive for the
/// call and disjoint from `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_find_pane_state(
    layout: *const MuxLayout,
    pane_id: u32,
    out: *mut MuxLayoutPaneState,
) -> i32 {
    let out = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        unsafe { layout_raw::out_disjoint(out, "out", layout_range) }
    }) {
        Ok(out) => out,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out`; the caller guarantees a
    // live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| Ok(layout.pane_state(pane_id, out)))
}

/// Copy all panes with signed coordinates in pane order into `out[0..*len]`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out` must be null (when
/// `cap == 0`) or point to `cap` aligned, writable `mux_layout_pane_state`
/// elements exclusive for the call. `len` must point to aligned, writable
/// `size_t` storage exclusive for the call. Neither may overlap the other or
/// `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_pane_states(
    layout: *const MuxLayout,
    out: *mut MuxLayoutPaneState,
    cap: usize,
    len: *mut usize,
) -> i32 {
    let into = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, capacity limit, extents, and pairwise disjointness.
        unsafe { layout_raw::slice_out_disjoint(out, cap, len, "out", layout_range) }
    }) {
        Ok(into) => into,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out` and `len`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| layout.pane_states(into))
}

/// Copy pane IDs in pane order into `out[0..*len]`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out` must be null (when
/// `cap == 0`) or point to `cap` aligned, writable `uint32_t` elements
/// exclusive for the call. `len` must point to aligned, writable `size_t`
/// storage exclusive for the call. Neither may overlap the other or `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_pane_order(
    layout: *const MuxLayout,
    out: *mut u32,
    cap: usize,
    len: *mut usize,
) -> i32 {
    let into = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, capacity limit, extents, and pairwise disjointness.
        unsafe { layout_raw::slice_out_disjoint(out, cap, len, "out", layout_range) }
    }) {
        Ok(into) => into,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out` and `len`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| layout.pane_order(into))
}

/// Copy pane IDs in front-to-back stacking order into `out[0..*len]`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out` must be null (when
/// `cap == 0`) or point to `cap` aligned, writable `uint32_t` elements
/// exclusive for the call. `len` must point to aligned, writable `size_t`
/// storage exclusive for the call. Neither may overlap the other or `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_z_order(
    layout: *const MuxLayout,
    out: *mut u32,
    cap: usize,
    len: *mut usize,
) -> i32 {
    let into = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, capacity limit, extents, and pairwise disjointness.
        unsafe { layout_raw::slice_out_disjoint(out, cap, len, "out", layout_range) }
    }) {
        Ok(into) => into,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out` and `len`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| layout.z_order(into))
}

/// Read the current preset options into `out`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out` must point to
/// aligned, writable `mux_layout_preset_options` storage that is exclusive for
/// the call and disjoint from `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_read_preset_options(
    layout: *const MuxLayout,
    out: *mut MuxLayoutPresetOptions,
) -> i32 {
    let out = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        unsafe { layout_raw::out_disjoint(out, "out", layout_range) }
    }) {
        Ok(out) => out,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out`; the caller guarantees a
    // live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| Ok(layout.preset_options(out)))
}

/// Write the last selected preset ID to `out_preset`, or return `1`
/// (`MUX_ABSENT`) if none was selected.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `out_preset` must point to
/// aligned, writable `uint32_t` storage that is exclusive for the call and
/// disjoint from `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_last_preset(
    layout: *const MuxLayout,
    out_preset: *mut u32,
) -> i32 {
    let out_preset = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates alignment, extent, and disjointness from `layout_range`.
        unsafe { layout_raw::out_disjoint(out_preset, "out_preset", layout_range) }
    }) {
        Ok(out_preset) => out_preset,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `out_preset`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| Ok(layout.last_preset(out_preset)))
}

/// Write the saved classic v1 layout string bytes into `data[0..*len]`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `data` must be null (when
/// `cap == 0`) or point to `cap` writable bytes exclusive for the call. `len`
/// must point to aligned, writable `size_t` storage exclusive for the call.
/// Neither may overlap the other or `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_dump_v1(
    layout: *const MuxLayout,
    data: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    let into = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates capacity limit, alignment, extents, and pairwise disjointness.
        unsafe { layout_raw::byte_out_disjoint(data, cap, len, "data", layout_range) }
    }) {
        Ok(into) => into,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `data` and `len`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| layout.dump_v1(into))
}

/// Write the visible classic v1 layout string bytes into `data[0..*len]`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `data` must be null (when
/// `cap == 0`) or point to `cap` writable bytes exclusive for the call. `len`
/// must point to aligned, writable `size_t` storage exclusive for the call.
/// Neither may overlap the other or `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_dump_visible_v1(
    layout: *const MuxLayout,
    data: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    let into = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates capacity limit, alignment, extents, and pairwise disjointness.
        unsafe { layout_raw::byte_out_disjoint(data, cap, len, "data", layout_range) }
    }) {
        Ok(into) => into,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `data` and `len`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| layout.dump_visible_v1(into))
}

/// Write the saved JSON v2 layout string bytes into `data[0..*len]`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `data` must be null (when
/// `cap == 0`) or point to `cap` writable bytes exclusive for the call. `len`
/// must point to aligned, writable `size_t` storage exclusive for the call.
/// Neither may overlap the other or `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_dump_v2(
    layout: *const MuxLayout,
    pane_base_index: u32,
    data: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    let into = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates capacity limit, alignment, extents, and pairwise disjointness.
        unsafe { layout_raw::byte_out_disjoint(data, cap, len, "data", layout_range) }
    }) {
        Ok(into) => into,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `data` and `len`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| layout.dump_v2(pane_base_index, into))
}

/// Write the visible JSON v2 layout string bytes into `data[0..*len]`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `data` must be null (when
/// `cap == 0`) or point to `cap` writable bytes exclusive for the call. `len`
/// must point to aligned, writable `size_t` storage exclusive for the call.
/// Neither may overlap the other or `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_dump_visible_v2(
    layout: *const MuxLayout,
    pane_base_index: u32,
    data: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    let into = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates capacity limit, alignment, extents, and pairwise disjointness.
        unsafe { layout_raw::byte_out_disjoint(data, cap, len, "data", layout_range) }
    }) {
        Ok(into) => into,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `data` and `len`; the caller
    // guarantees a live handle with no concurrent calls and cross-thread synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| {
        layout.dump_visible_v2(pane_base_index, into)
    })
}

/// Copy the raw bytes of the last error recorded on `layout` into
/// `data[0..*len]`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `data` must be null (when
/// `cap == 0`) or point to `cap` writable bytes exclusive for the call. `len`
/// must point to aligned, writable `size_t` storage exclusive for the call.
/// Neither may overlap the other or `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_last_error(
    layout: *const MuxLayout,
    data: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    layout_handle::unattached(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates capacity limit, alignment, extents, and pairwise disjointness.
        let into = unsafe { layout_raw::byte_out_disjoint(data, cap, len, "data", layout_range) }?;
        // SAFETY: `layout` passed `validate_typed` and is disjoint from `data` and `len`; the
        // caller guarantees a live handle with no concurrent calls and cross-thread
        // synchronization.
        let layout = unsafe { layout_raw::layout_ref(layout) }
            .ok_or_else(|| crate::layout_abi::LayoutFailure::null("layout"))?;
        layout.last_error(into)
    })
}

/// Copy length-prefixed fix IDs from the last mutating call into
/// `data[0..*len]` and write their count to `count`.
///
/// # Safety
///
/// `layout` must be null or a live handle with no concurrent calls and
/// synchronized between calls on different threads. `count` must point to
/// aligned, writable `uint32_t` storage exclusive for the call. `data` must be
/// null (when `cap == 0`) or point to `cap` writable bytes exclusive for the
/// call. `len` must point to aligned, writable `size_t` storage exclusive for
/// the call. All three must be pairwise disjoint and disjoint from `layout`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_layout_last_fixes(
    layout: *const MuxLayout,
    count: *mut u32,
    data: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    let (count, into) = match layout_handle::prevalidate(|| {
        let layout_range = layout_raw::validate_typed(layout, "layout")?;
        // SAFETY: validates capacity limit, alignment, extents, and pairwise disjointness.
        unsafe {
            layout_raw::count_and_byte_out_disjoint(count, data, cap, len, "data", layout_range)
        }
    }) {
        Ok(outputs) => outputs,
        Err(status) => return status,
    };
    // SAFETY: `layout` passed `validate_typed` and is disjoint from `count`, `data`, and `len`;
    // the caller guarantees a live handle with no concurrent calls and cross-thread
    // synchronization.
    let layout = unsafe { layout_raw::layout_ref(layout) };
    MuxLayout::enter(layout, |layout| layout.last_fixes(count, into))
}
