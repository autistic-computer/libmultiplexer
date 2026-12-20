#![expect(
    unsafe_code,
    reason = "the C entry points take raw pointers and are exported unmangled"
)]

use multiplexer_engine::{
    ACCOUNT_NAME_BYTES_MAX, CAPTURE_BYTES_MAX, CLIPBOARD_SELECTION_BYTES_MAX, COMMAND_BYTES_MAX,
    CompletionOutcome, FORMAT_JOB_OUTPUT_BYTES_MAX, HOST_REPORT_BYTES_MAX, Input, KeyCode,
    KeyParse, PaneCaptureResult, ResolvedAccount, TEMP_FILE_PATH_BYTES_MAX,
};
use multiplexer_state::{ClientId, Limits, NAME_BYTES_MAX, PaneId, SessionId};

use crate::{
    abi::{
        self, CAPTURE_RESULT_BYTES, CAPTURE_RESULT_NO_ALTERNATE_SCREEN, CLIPBOARD_BYTES_MAX,
        COMPLETION_BYTES_MAX, MuxAccountNameAnswer, MuxBytes, MuxCaller, MuxClientConnect,
        MuxClientInfo, MuxCopyDone, MuxFixes, MuxFormatTarget, MuxHostInfo, MuxLimits,
        MuxMouseEvent, MuxOutputCounters, MuxPaneFact, MuxPaneFactAnswer, MuxPaneRect,
        MuxPaneShellMark, MuxPopupFact, MuxReply, MuxRequest, MuxRequestHeadroom, MuxSessionLink,
        MuxStartup, MuxWindowInfo, REASON_SIZE_BYTES_MAX,
    },
    handle::{self, ExpectedCompletionKind, MuxEngine},
    raw,
    status::{Code, Failure, Outcome},
};

/// Create a [`MuxEngine`] with the capacities in `limits` and write it to
/// `out`.
///
/// # Safety
///
/// `limits` must point to one live, aligned, initialized `mux_limits`
/// unmodified during the call. `out` must point to one live, aligned,
/// exclusively writable `mux_engine *` disjoint from `limits`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_engine_create(
    limits: *const MuxLimits,
    out: *mut *mut MuxEngine,
) -> i32 {
    // SAFETY: forwards null startup and host_info with the same caller guarantees on `limits`/`out`.
    unsafe { mux_engine_create_with_startup(limits, std::ptr::null(), std::ptr::null(), out) }
}

/// Create a [`MuxEngine`] with optional `startup` settings and `host_info`
/// facts, writing the handle to `out`.
///
/// # Safety
///
/// `limits` must point to one live, aligned, initialized `mux_limits`.
/// `startup` must be null or point to one live, aligned, initialized
/// `mux_startup` whose nested slices live for the call. `host_info` must be
/// null or point to one live, aligned, initialized `mux_host_info` whose
/// nested slices live for the call. `out` must point to one live, aligned,
/// exclusively writable `mux_engine *` disjoint from all inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_engine_create_with_startup(
    limits: *const MuxLimits,
    startup: *const MuxStartup,
    host_info: *const MuxHostInfo,
    out: *mut *mut MuxEngine,
) -> i32 {
    handle::unattached(|| {
        let limits_range = raw::validate_typed(limits, "limits")?;
        let out_range = raw::validate_typed(out.cast_const(), "out")?;
        raw::reject_overlap(limits_range, "limits", out_range, "out")?;
        // SAFETY: checked non-null, aligned for `MuxLimits`, non-wrapping, and address-disjoint
        // from `out`; caller guarantees one live initialized `MuxLimits` unmodified during call.
        let limits = Limits::from(unsafe { raw::input(limits, "limits") }?);
        // SAFETY: `decode_startup` checks null, alignment, bounds, wrap, and address-disjointness
        // from `out`; caller guarantees live initialized `MuxStartup` and nested slices for call.
        let startup_cfg = unsafe { raw::decode_startup(startup, out_range) }?;
        let host_cfg = if host_info.is_null() {
            None
        } else {
            // SAFETY: `decode_host_info` checks null, alignment, bounds, wrap, and
            // address-disjointness from `out`; caller guarantees live initialized `MuxHostInfo`
            // and nested slices for the call.
            Some(unsafe { raw::decode_host_info(host_info, out_range, false) }?)
        };
        let engine = MuxEngine::create_with_startup(limits, &startup_cfg, host_cfg)?;
        // SAFETY: checked non-null, aligned for `*mut MuxEngine`, non-wrapping, and address-disjoint
        // from all inputs whose borrows have ended; caller guarantees live exclusive writable slot.
        let out_slot = unsafe { raw::out(out, "out") }?;
        out_slot.write(Box::into_raw(Box::new(engine)));
        Ok(Outcome::Done)
    })
}

/// Free a [`MuxEngine`] handle (no-op when null; safe after `MUX_PANIC`).
///
/// # Safety
///
/// `engine` must be null or a live engine returned by `mux_engine_create` or
/// `mux_engine_create_with_startup` that was not freed and that no other call
/// is using. The caller must not use it again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_engine_free(engine: *mut MuxEngine) {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_owned`; caller guarantees
    // by `multiplexer.h` that `engine` is null or a live unfreed handle surrendered here.
    let engine = unsafe { raw::engine_owned(engine) };
    handle::shield((), || drop(engine));
}

/// Replace the static host identity facts stored on `engine` (null resets to
/// empty).
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `host_info`
/// must be null or point to one live, aligned, initialized `mux_host_info`
/// whose nested slices live for the call and do not overlap `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_set_host_info(
    engine: *mut MuxEngine,
    host_info: *const MuxHostInfo,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(host_info, engine_range) {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `host_info`;
    // caller guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `decode_host_info` checks null, alignment, bounds, wrap, and address-disjointness
        // from `engine_range`; caller guarantees live initialized `MuxHostInfo` and slices.
        let info = unsafe { raw::decode_host_info(host_info, engine_range, true) }?;
        Ok(engine.set_host_info(info))
    })
}

/// Mark the start of startup config loading so config errors are buffered until
/// [`mux_finish_startup_config`].
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_begin_startup_config(engine: *mut MuxEngine) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| Ok(engine.begin_startup_config()))
}

/// Mark the end of startup config loading and flush buffered config errors.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_finish_startup_config(engine: *mut MuxEngine) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, MuxEngine::finish_startup_config)
}

/// Copy the raw bytes of the last error recorded on `engine` into
/// `data[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `data` must
/// be null (when `cap == 0`) or point to `cap` writable bytes in one live
/// allocation, `len` must point to one live, aligned, writable `size_t`, and
/// none of those outputs may overlap each other or `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_last_error(
    engine: *const MuxEngine,
    data: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    handle::unattached(|| {
        let engine_range = raw::validate_typed(engine, "engine")?;
        // SAFETY: `byte_out_disjoint` checks null, alignment, capacity limit, non-wrapping
        // arithmetic, and address-disjointness from `len` and `engine_range`; caller guarantees
        // live exclusive writable output allocations during the call.
        let into = unsafe { raw::byte_out_disjoint(data, cap, len, "data", engine_range) }?;
        // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `data` and
        // `len`; caller guarantees a live unfreed handle with no concurrent call.
        let engine = unsafe { raw::engine(engine) }.ok_or_else(|| Failure::null("engine"))?;
        engine.last_error(into)
    })
}

/// Drain recorded tmux quirk-fix IDs into `data[0..*len]` and write their
/// summary to `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_fixes`, `data` must be null (when
/// `cap == 0`) or point to `cap` writable bytes in one live allocation, `len`
/// must point to one live, aligned, writable `size_t`, and all three must be
/// pairwise disjoint and disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_take_fixes(
    engine: *mut MuxEngine,
    out: *mut MuxFixes,
    data: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(out.cast_const(), engine_range)
        || raw::output_overlaps_engine_typed(len.cast_const(), engine_range)
        || raw::output_overlaps_engine_slice(data.cast_const(), cap, engine_range)
    {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `out`, `data`,
    // and `len`; caller guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `output_and_buffer` checks null, alignment, capacity limit, non-wrapping
        // arithmetic, and pairwise address-disjointness; caller guarantees live exclusive writable
        // output allocations during the call.
        let (out, into) =
            unsafe { raw::output_and_buffer(out, data, cap, len, "data", engine_range) }?;
        engine.take_fixes(out, into)
    })
}

/// Parse a tmux key name in `name[0..name_len]` into a raw 64-bit key code in
/// `out_key`.
///
/// # Safety
///
/// `name` must be null (when `name_len == 0`) or point to `name_len`
/// initialized bytes in one live allocation. `out_key` must point to one live,
/// aligned, writable `uint64_t` disjoint from `name`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_parse_key(name: *const u8, name_len: usize, out_key: *mut u64) -> i32 {
    handle::unattached(|| {
        // SAFETY: `parse_key_args` checks null, alignment, length limit, non-wrapping arithmetic,
        // and address-disjointness; caller guarantees live input/output allocations for the call.
        let (bytes, out_ref) = unsafe { raw::parse_key_args(name, name_len, out_key) }?;
        match KeyCode::parse(bytes) {
            KeyParse::Key(code) => {
                out_ref.write(code.raw());
                Ok(Outcome::Done)
            }
            KeyParse::Unknown => Ok(Outcome::Absent),
        }
    })
}

/// Submit a command argument vector from `caller` (or the server when null) at
/// `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `caller`
/// must be null or point to one live, aligned, initialized `mux_caller` whose
/// nested slices live for the call. `arguments` must be null (when
/// `argument_count == 0`) or point to `argument_count` aligned initialized
/// `mux_bytes` entries in one live allocation. No input may overlap `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_command(
    engine: *mut MuxEngine,
    now_ms: u64,
    caller: *const MuxCaller,
    arguments: *const MuxBytes,
    argument_count: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(caller, engine_range)
        || raw::output_overlaps_engine_slice(arguments, argument_count, engine_range)
    {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from top-level inputs;
    // caller guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `decode_caller` checks null, alignment, bounds, wrap, and address-disjointness
        // from `engine_range`; caller guarantees live initialized `MuxCaller` and nested slices.
        let decoded_caller = unsafe { raw::decode_caller(caller, engine_range) }?;
        // SAFETY: `command_arguments` checks null, alignment, bounds, wrap, and disjointness from
        // `engine_range`; caller guarantees live initialized argument table and byte slices.
        let slices = unsafe { raw::command_arguments(arguments, argument_count, engine_range) }?;
        engine.submit_input(
            now_ms,
            Input::Command {
                client: decoded_caller.client,
                caller: decoded_caller.as_caller(),
                arguments: &slices,
            },
        )
    })
}

/// Submit command-list or config text from `caller` (or the server when null)
/// at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `caller`
/// must be null or point to one live, aligned, initialized `mux_caller`.
/// `text` must be null (when `text_len == 0`) or point to `text_len`
/// initialized bytes in one live allocation. No input may overlap `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_command_text(
    engine: *mut MuxEngine,
    now_ms: u64,
    caller: *const MuxCaller,
    text: *const u8,
    text_len: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(caller, engine_range)
        || raw::output_overlaps_engine_slice(text, text_len, engine_range)
    {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from top-level inputs;
    // caller guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `decode_caller` checks null, alignment, bounds, wrap, and address-disjointness
        // from `engine_range`; caller guarantees live initialized `MuxCaller` and nested slices.
        let decoded_caller = unsafe { raw::decode_caller(caller, engine_range) }?;
        // SAFETY: `optional_bytes` checks null, limit, wrap, and address-disjointness from
        // `engine_range`; caller guarantees live initialized bytes for the call.
        let bytes = unsafe {
            raw::optional_bytes(text, text_len, "text", COMMAND_BYTES_MAX, engine_range)
        }?;
        engine.submit_input(
            now_ms,
            Input::CommandText {
                client: decoded_caller.client,
                caller: decoded_caller.as_caller(),
                text: bytes,
            },
        )
    })
}

/// Connect a new terminal or control client described by `spec` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `spec` must
/// point to one live, aligned, initialized `mux_client_connect` whose `name`
/// and `tty` slices live for the call and do not overlap `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_client_connect(
    engine: *mut MuxEngine,
    now_ms: u64,
    spec: *const MuxClientConnect,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(spec, engine_range) {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `spec`; caller
    // guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `decode_client_connect` checks null, alignment, bounds, wrap, and disjointness
        // from `engine_range`; caller guarantees live initialized `MuxClientConnect` and slices.
        let decoded = unsafe { raw::decode_client_connect(spec, engine_range) }?;
        engine.submit_input(
            now_ms,
            Input::ClientConnected {
                name: decoded.name,
                tty: decoded.tty,
                kind: decoded.kind,
                session: decoded.session,
                width: decoded.width,
                height: decoded.height,
                features: decoded.features,
                peer: decoded.peer,
            },
        )
    })
}

/// Attach `client_id` to `session_id` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_client_attach(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
    session_id: u32,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.submit_input(
            now_ms,
            Input::ClientAttached {
                client: ClientId::new(client_id),
                session: SessionId::new(session_id),
            },
        )
    })
}

/// Report a terminal size change for `client_id` to `width` by `height` cells
/// at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_client_resize(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
    width: u32,
    height: u32,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.submit_input(
            now_ms,
            Input::ClientResized {
                client: ClientId::new(client_id),
                width,
                height,
            },
        )
    })
}

/// Report a host-initiated disconnect of `client_id` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_client_disconnect(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.submit_input(
            now_ms,
            Input::ClientDisconnected {
                client: ClientId::new(client_id),
            },
        )
    })
}

/// Resume `client_id` after its terminal returns from a suspension or lock.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_client_resume(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
) -> i32 {
    // SAFETY: The caller provides a live, exclusively borrowed handle or null.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.submit_input(
            now_ms,
            Input::ClientResumed {
                client: ClientId::new(client_id),
            },
        )
    })
}

/// Submit a raw 64-bit tmux key code from `client_id` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_key(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
    key: u64,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.submit_input(
            now_ms,
            Input::KeyInput {
                client: ClientId::new(client_id),
                key: KeyCode::from_raw(key),
            },
        )
    })
}

/// Submit a mouse event from `client_id` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `event` must
/// point to one live, aligned, initialized `mux_mouse_event` unmodified during
/// the call and disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_mouse(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
    event: *const MuxMouseEvent,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(event, engine_range) {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `event`; caller
    // guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `decode_mouse_event` checks null, alignment, wrap, and address-disjointness from
        // `engine_range`; caller guarantees one live initialized `MuxMouseEvent` during the call.
        let decoded = unsafe { raw::decode_mouse_event(event, engine_range) }?;
        engine.submit_input(
            now_ms,
            Input::Mouse {
                client: ClientId::new(client_id),
                event: decoded,
            },
        )
    })
}

/// Report a focus change (`focused` is `0` or `1`) for `client_id` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_client_focus(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
    focused: u32,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let focused = abi::decode_bool_u32(focused, "focused")?;
        engine.submit_input(
            now_ms,
            Input::ClientFocus {
                client: ClientId::new(client_id),
                focused,
            },
        )
    })
}

/// Report a light or dark colour theme change for `client_id` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_client_theme(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
    theme: u32,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let theme = abi::decode_client_theme(theme)?;
        engine.submit_input(
            now_ms,
            Input::ClientThemeChanged {
                client: ClientId::new(client_id),
                theme,
            },
        )
    })
}

/// Report that `pane_id` exited with `exit_kind` and `code` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_pane_exited(
    engine: *mut MuxEngine,
    now_ms: u64,
    pane_id: u32,
    exit_kind: u32,
    code: i32,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let status = abi::decode_pane_exit_status(exit_kind, code)?;
        engine.submit_input(
            now_ms,
            Input::PaneExited {
                pane: PaneId::new(pane_id),
                status,
            },
        )
    })
}

/// Report coalesced output activity on `pane_id` with `last_output_ms` at
/// `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_pane_activity(
    engine: *mut MuxEngine,
    now_ms: u64,
    pane_id: u32,
    last_output_ms: u64,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.submit_input(
            now_ms,
            Input::PaneActivity {
                pane: PaneId::new(pane_id),
                last_output_ms,
            },
        )
    })
}

/// Report a bell event on `pane_id` with `last_output_ms` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_pane_bell(
    engine: *mut MuxEngine,
    now_ms: u64,
    pane_id: u32,
    last_output_ms: u64,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.submit_input(
            now_ms,
            Input::PaneBell {
                pane: PaneId::new(pane_id),
                last_output_ms,
            },
        )
    })
}

/// Push a host-observed terminal fact for `pane_id` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `fact` must
/// point to one live, aligned, initialized `mux_pane_fact` whose nested bytes
/// live for the call and do not overlap `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_pane_fact(
    engine: *mut MuxEngine,
    now_ms: u64,
    pane_id: u32,
    fact: *const MuxPaneFact,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(fact, engine_range) {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `fact`; caller
    // guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `decode_pane_fact` checks null, alignment, bounds, wrap, and address-disjointness
        // from `engine_range`; caller guarantees live initialized `MuxPaneFact` and nested slice.
        let decoded = unsafe { raw::decode_pane_fact(fact, engine_range) }?;
        engine.submit_input(
            now_ms,
            Input::PaneFact {
                pane: PaneId::new(pane_id),
                fact: decoded,
            },
        )
    })
}

/// Report that `pane_id` set the clipboard payload `data[0..data_len]` at
/// `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `data` must
/// be null (when `data_len == 0`) or point to `data_len` initialized bytes in
/// one live allocation disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_pane_set_clipboard(
    engine: *mut MuxEngine,
    now_ms: u64,
    pane_id: u32,
    data: *const u8,
    data_len: usize,
) -> i32 {
    // SAFETY: forwards null/empty selection with identical caller guarantees for `engine`/`data`.
    unsafe {
        mux_submit_pane_set_clipboard_selection(
            engine,
            now_ms,
            pane_id,
            std::ptr::null(),
            0,
            data,
            data_len,
        )
    }
}

/// Report an OSC 52 clipboard update with `selection` and `data` from `pane_id`
/// at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `selection`
/// must be null (when `selection_len == 0`) or point to `selection_len`
/// initialized bytes in one live allocation disjoint from `engine`. `data`
/// must be null (when `data_len == 0`) or point to `data_len` initialized
/// bytes in one live allocation disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_pane_set_clipboard_selection(
    engine: *mut MuxEngine,
    now_ms: u64,
    pane_id: u32,
    selection: *const u8,
    selection_len: usize,
    data: *const u8,
    data_len: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_slice(selection, selection_len, engine_range)
        || raw::output_overlaps_engine_slice(data, data_len, engine_range)
    {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `selection` and
    // `data`; caller guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `optional_bytes` checks null, limit, wrap, and address-disjointness from
        // `engine_range`; caller guarantees live initialized bytes for the call.
        let sel_bytes = unsafe {
            raw::optional_bytes(
                selection,
                selection_len,
                "selection",
                CLIPBOARD_SELECTION_BYTES_MAX,
                engine_range,
            )
        }?;
        // SAFETY: `optional_bytes` checks null, limit, wrap, and address-disjointness from
        // `engine_range`; caller guarantees live initialized bytes for the call.
        let bytes = unsafe {
            raw::optional_bytes(data, data_len, "data", CLIPBOARD_BYTES_MAX, engine_range)
        }?;
        engine.submit_input(
            now_ms,
            Input::PaneSetClipboard {
                pane: PaneId::new(pane_id),
                selection: sel_bytes,
                data: bytes,
            },
        )
    })
}

/// Report a shell integration mark on `pane_id` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `mark` must
/// point to one live, aligned, initialized `mux_pane_shell_mark` unmodified
/// during the call and disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_pane_shell_mark(
    engine: *mut MuxEngine,
    now_ms: u64,
    pane_id: u32,
    mark: *const MuxPaneShellMark,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(mark, engine_range) {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `mark`; caller
    // guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `decode_pane_shell_mark` checks null, alignment, wrap, and address-disjointness
        // from `engine_range`; caller guarantees one live initialized `MuxPaneShellMark`.
        let decoded = unsafe { raw::decode_pane_shell_mark(mark, engine_range) }?;
        engine.submit_input(
            now_ms,
            Input::PaneShellMark {
                pane: PaneId::new(pane_id),
                mark: decoded,
            },
        )
    })
}

/// Report that the host-side output pipe on `pane_id` closed at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_pane_pipe_closed(
    engine: *mut MuxEngine,
    now_ms: u64,
    pane_id: u32,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.submit_input(
            now_ms,
            Input::PanePipeClosed {
                pane: PaneId::new(pane_id),
            },
        )
    })
}

/// Report that the popup process on `client_id` exited with `exit_kind` and
/// `code` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_popup_exited(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
    exit_kind: u32,
    code: i32,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let status = abi::decode_pane_exit_status(exit_kind, code)?;
        engine.submit_input(
            now_ms,
            Input::PopupExited {
                client: ClientId::new(client_id),
                status,
            },
        )
    })
}

/// Push a host-observed terminal fact for the popup on `client_id` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `fact` must
/// point to one live, aligned, initialized `mux_popup_fact` unmodified during
/// the call and disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_popup_fact(
    engine: *mut MuxEngine,
    now_ms: u64,
    client_id: u32,
    fact: *const MuxPopupFact,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(fact, engine_range) {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `fact`; caller
    // guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `decode_popup_fact` checks null, alignment, wrap, and address-disjointness from
        // `engine_range`; caller guarantees one live initialized `MuxPopupFact` during the call.
        let decoded = unsafe { raw::decode_popup_fact(fact, engine_range) }?;
        engine.submit_input(
            now_ms,
            Input::PopupFact {
                client: ClientId::new(client_id),
                fact: decoded,
            },
        )
    })
}

/// Fire a named external event `name[0..name_len]` at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `name` must
/// be null (when `name_len == 0`) or point to `name_len` initialized bytes in
/// one live allocation disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_event(
    engine: *mut MuxEngine,
    now_ms: u64,
    name: *const u8,
    name_len: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_slice(name, name_len, engine_range) {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `name`; caller
    // guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `optional_bytes` checks null, limit, wrap, and address-disjointness from
        // `engine_range`; caller guarantees live initialized bytes for the call.
        let bytes =
            unsafe { raw::optional_bytes(name, name_len, "name", NAME_BYTES_MAX, engine_range) }?;
        engine.submit_input(now_ms, Input::Event { name: bytes })
    })
}

/// Push incremental stdout bytes from an in-flight streaming job at `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight `MUX_REQUEST_RUN_JOB`, `data` must be
/// null (when `data_len == 0`) or point to `data_len` initialized bytes in one
/// live allocation disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_job_output(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    data: *const u8,
    data_len: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `data` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        match engine.in_flight_kind(request_id) {
            Some(ExpectedCompletionKind::RunJobStream) => {}
            Some(ExpectedCompletionKind::RunJobOnExit) => {
                return Err(Failure::argument(
                    "mux_submit_job_output requires a streaming job".to_owned(),
                ));
            }
            _ => return Ok(Outcome::Absent),
        }
        // SAFETY: `request_id` is an in-flight streaming `RunJob`; `optional_bytes` checks null,
        // limit, wrap, and address-disjointness from `engine_range`; caller guarantees live bytes.
        let bytes = unsafe {
            raw::optional_bytes(
                data,
                data_len,
                "data",
                FORMAT_JOB_OUTPUT_BYTES_MAX,
                engine_range,
            )
        }?;
        engine.submit_job_output(now_ms, request_id, bytes)
    })
}

/// Notify the engine that the deadline from [`mux_deadline`] has arrived at
/// `now_ms`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_submit_deadline(engine: *mut MuxEngine, now_ms: u64) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        engine.submit_input(now_ms, Input::Deadline)
    })
}

/// Complete a waiting `MUX_REQUEST_START_PANE` request with process ID `pid`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_started(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    pid: u32,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::StartPane);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::Started { pid },
        )
    })
}

/// Complete a waiting `MUX_REQUEST_RUN_JOB` request with `exit_status` and
/// `output[0..output_len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight `MUX_REQUEST_RUN_JOB`, `output` must be
/// null (when `output_len == 0`) or point to `output_len` initialized bytes in
/// one live allocation disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_job(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    exit_status: i32,
    output: *const u8,
    output_len: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `output` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let (expected, max_bytes) = match engine.in_flight_kind(request_id) {
            Some(ExpectedCompletionKind::RunJobStream) => (
                Some(ExpectedCompletionKind::RunJobStream),
                FORMAT_JOB_OUTPUT_BYTES_MAX,
            ),
            Some(ExpectedCompletionKind::RunJobOnExit) => (
                Some(ExpectedCompletionKind::RunJobOnExit),
                COMPLETION_BYTES_MAX,
            ),
            _ => return Ok(Outcome::Absent),
        };
        // SAFETY: `request_id` is an in-flight `RunJob`; `optional_bytes` checks null, limit, wrap,
        // and address-disjointness from `engine_range`; caller guarantees live initialized bytes.
        let output_bytes =
            unsafe { raw::optional_bytes(output, output_len, "output", max_bytes, engine_range) }?;
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::JobFinished {
                status: exit_status,
                output: output_bytes,
            },
        )
    })
}

/// Complete a waiting `MUX_REQUEST_READ_FILE` request with
/// `contents[0..contents_len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight `MUX_REQUEST_READ_FILE`, `contents` must
/// be null (when `contents_len == 0`) or point to `contents_len` initialized
/// bytes in one live allocation disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_file_read(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    contents: *const u8,
    contents_len: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `contents` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::ReadFile);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        // SAFETY: `request_id` is an in-flight `ReadFile`; `optional_bytes` checks null, limit,
        // wrap, and address-disjointness from `engine_range`; caller guarantees live bytes.
        let bytes = unsafe {
            raw::optional_bytes(
                contents,
                contents_len,
                "contents",
                COMPLETION_BYTES_MAX,
                engine_range,
            )
        }?;
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::FileRead { contents: bytes },
        )
    })
}

/// Complete a waiting `MUX_REQUEST_WRITE_FILE` request.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_file_written(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::WriteFile);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        engine.complete(now_ms, request_id, expected, CompletionOutcome::FileWritten)
    })
}

/// Complete a waiting `MUX_REQUEST_GLOB_PATHS` request with `path_count`
/// matched paths.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight `MUX_REQUEST_GLOB_PATHS`, `paths` must
/// be null (when `path_count == 0`) or point to `path_count` aligned
/// initialized `mux_bytes` entries in one live allocation disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_glob(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    paths: *const MuxBytes,
    path_count: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `paths` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::GlobPaths);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        // SAFETY: `request_id` is an in-flight `GlobPaths`; `glob_paths` checks null, alignment,
        // bounds, wrap, and address-disjointness from `engine_range`; caller guarantees live table.
        let slices = unsafe { raw::glob_paths(paths, path_count, engine_range) }?;
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::GlobMatched { paths: &slices },
        )
    })
}

/// Complete a waiting `MUX_REQUEST_COPY_MODE_ACTION` request with `done`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight `MUX_REQUEST_COPY_MODE_ACTION`, `done`
/// must point to one live, aligned, initialized `mux_copy_done` whose nested
/// slices live for the call and do not overlap `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_copy_mode(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    done: *const MuxCopyDone,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `done` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::CopyModeAction);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        // SAFETY: `request_id` is an in-flight `CopyModeAction`; `decode_copy_done` checks null,
        // alignment, bounds, wrap, and disjointness from `engine_range`; caller guarantees live
        // initialized `MuxCopyDone` and nested slices.
        let decoded = unsafe { raw::decode_copy_done(done, engine_range) }?;
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::CopyModeDone {
                exited: decoded.exited,
                copied: decoded.copied,
                pipe_command: decoded.pipe_command,
            },
        )
    })
}

/// Complete a waiting `MUX_REQUEST_CAPTURE_PANE` request with `result_kind`
/// and captured bytes.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight `MUX_REQUEST_CAPTURE_PANE` and
/// `result_kind == MUX_CAPTURE_RESULT_BYTES`, `bytes` must be null (when
/// `bytes_len == 0`) or point to `bytes_len` initialized bytes in one live
/// allocation disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_pane_captured(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    result_kind: u32,
    bytes: *const u8,
    bytes_len: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `bytes` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::CapturePane);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        let result = match result_kind {
            CAPTURE_RESULT_BYTES => {
                // SAFETY: `request_id` is an in-flight `CapturePane`; `optional_bytes` checks
                // null, limit, wrap, and disjointness from `engine_range`; caller guarantees live
                // bytes.
                let data = unsafe {
                    raw::optional_bytes(bytes, bytes_len, "bytes", CAPTURE_BYTES_MAX, engine_range)
                }?;
                PaneCaptureResult::Bytes(data)
            }
            CAPTURE_RESULT_NO_ALTERNATE_SCREEN => {
                if !bytes.is_null() || bytes_len != 0 {
                    return Err(Failure::argument(
                        "bytes must be NULL and bytes_len 0 for no alternate screen".to_owned(),
                    ));
                }
                PaneCaptureResult::NoAlternateScreen
            }
            other => {
                return Err(Failure::argument(format!(
                    "invalid capture result kind {other}"
                )));
            }
        };
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::PaneCaptured { result },
        )
    })
}

/// Complete a waiting `MUX_REQUEST_CLEAR_PANE_HISTORY` request.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_clear_pane_history(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::ClearPaneHistory);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::PaneHistoryCleared,
        )
    })
}

/// Complete a waiting `MUX_REQUEST_TRIM_PANE_HISTORY` request.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_trim_pane_history(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::TrimPaneHistory);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::PaneHistoryTrimmed,
        )
    })
}

/// Complete a waiting `MUX_REQUEST_OPEN_PANE_PIPE` request with process ID
/// `pid`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_pipe_opened(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    pid: u32,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::OpenPanePipe);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::PipeOpened { pid },
        )
    })
}

/// Complete a waiting `MUX_REQUEST_FEED_PANE_INPUT` request.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_pane_input_finished(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::FeedPaneInput);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::PaneInputFinished,
        )
    })
}

/// Complete a waiting `MUX_REQUEST_QUERY_PANE_FACTS` request with
/// `answer_count` answers.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight `MUX_REQUEST_QUERY_PANE_FACTS`,
/// `answers` must be null (when `answer_count == 0`) or point to
/// `answer_count` aligned initialized `mux_pane_fact_answer` entries whose
/// nested slices live for the call and do not overlap `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_pane_facts(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    answers: *const MuxPaneFactAnswer,
    answer_count: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `answers` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::QueryPaneFacts);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        // SAFETY: `request_id` is an in-flight `QueryPaneFacts`; `decode_pane_fact_answers` checks
        // null, alignment, bounds, wrap, and disjointness from `engine_range`; caller guarantees
        // live initialized entries and nested slices.
        let decoded =
            unsafe { raw::decode_pane_fact_answers(answers, answer_count, engine_range, &[]) }?;
        engine.complete_pane_facts(now_ms, request_id, &decoded)
    })
}

/// Complete a waiting `MUX_REQUEST_OPEN_POPUP` request.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_popup_opened(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::OpenPopup);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        engine.complete(now_ms, request_id, expected, CompletionOutcome::PopupOpened)
    })
}

/// Complete a waiting `MUX_REQUEST_CREATE_TEMP_FILE` request with
/// `path[0..path_len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight `MUX_REQUEST_CREATE_TEMP_FILE`, `path`
/// must be null (when `path_len == 0`) or point to `path_len` initialized
/// bytes in one live allocation disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_temp_file_created(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    path: *const u8,
    path_len: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `path` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::CreateTempFile);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        // SAFETY: `request_id` is an in-flight `CreateTempFile`; `optional_bytes` checks null,
        // limit, wrap, and address-disjointness from `engine_range`; caller guarantees live bytes.
        let bytes = unsafe {
            raw::optional_bytes(
                path,
                path_len,
                "path",
                TEMP_FILE_PATH_BYTES_MAX,
                engine_range,
            )
        }?;
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::TempFileCreated { path: bytes },
        )
    })
}

/// Complete a waiting `MUX_REQUEST_LOOKUP_ACCOUNT` request with resolution
/// status, ID and name.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight `MUX_REQUEST_LOOKUP_ACCOUNT` and
/// `found == 1`, `name` must be null (when `name_len == 0`) or point to
/// `name_len` initialized bytes in one live allocation disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_account_resolved(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    found: u32,
    id: u32,
    name: *const u8,
    name_len: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `name` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::LookupAccount);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        let account = if abi::decode_bool_u32(found, "found")? {
            // SAFETY: `request_id` is an in-flight `LookupAccount`; `optional_bytes` checks null,
            // limit, wrap, and disjointness from `engine_range`; caller guarantees live bytes.
            let name_bytes = unsafe {
                raw::optional_bytes(name, name_len, "name", ACCOUNT_NAME_BYTES_MAX, engine_range)
            }?;
            Some(ResolvedAccount {
                id,
                name: name_bytes,
            })
        } else {
            if id != 0 || !name.is_null() || name_len != 0 {
                return Err(Failure::argument(
                    "id, name, and name_len must be 0/NULL when found is 0".to_owned(),
                ));
            }
            None
        };
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::AccountResolved { account },
        )
    })
}

/// Complete a waiting `MUX_REQUEST_LOOKUP_ACCOUNT_NAMES` request with `count`
/// resolved entries.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight `MUX_REQUEST_LOOKUP_ACCOUNT_NAMES`,
/// `names` must be null (when `count == 0`) or point to `count` aligned
/// initialized `mux_account_name_answer` entries whose nested `name` slices
/// live for the call and do not overlap `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_account_names_resolved(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    names: *const MuxAccountNameAnswer,
    count: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `names` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::LookupAccountNames);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        // SAFETY: `request_id` is an in-flight `LookupAccountNames`; `decode_account_name_answers`
        // checks null, alignment, bounds, wrap, and disjointness from `engine_range`; caller
        // guarantees live initialized entries and nested slices.
        let decoded = unsafe { raw::decode_account_name_answers(names, count, engine_range) }?;
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::AccountNamesResolved { names: &decoded },
        )
    })
}

/// Complete a waiting `MUX_REQUEST_QUERY_TERMINALS` request with report
/// `text[0..text_len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight `MUX_REQUEST_QUERY_TERMINALS`, `text`
/// must be null (when `text_len == 0`) or point to `text_len` initialized
/// bytes in one live allocation disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_terminals_report(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    text: *const u8,
    text_len: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `text` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::QueryTerminals);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        // SAFETY: `request_id` is an in-flight `QueryTerminals`; `optional_bytes` checks null,
        // limit, wrap, and address-disjointness from `engine_range`; caller guarantees live bytes.
        let bytes = unsafe {
            raw::optional_bytes(text, text_len, "text", HOST_REPORT_BYTES_MAX, engine_range)
        }?;
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::TerminalsReport { text: bytes },
        )
    })
}

/// Complete a waiting `MUX_REQUEST_QUERY_JOBS` request with report
/// `text[0..text_len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight `MUX_REQUEST_QUERY_JOBS`, `text` must be
/// null (when `text_len == 0`) or point to `text_len` initialized bytes in one
/// live allocation disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_jobs_report(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    text: *const u8,
    text_len: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `text` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::QueryJobs);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        // SAFETY: `request_id` is an in-flight `QueryJobs`; `optional_bytes` checks null, limit,
        // wrap, and address-disjointness from `engine_range`; caller guarantees live bytes.
        let bytes = unsafe {
            raw::optional_bytes(text, text_len, "text", HOST_REPORT_BYTES_MAX, engine_range)
        }?;
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::JobsReport { text: bytes },
        )
    })
}

/// Complete a waiting `MUX_REQUEST_CHECK_EXECUTABLE` request with
/// `MUX_EXECUTABLE_YES` or `MUX_EXECUTABLE_NO`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_executable_checked(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    executable: u32,
) -> i32 {
    // SAFETY: checked non-null, aligned, and non-wrapping inside `engine_mut`; caller guarantees a
    // live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        let expected = Some(ExpectedCompletionKind::CheckExecutable);
        if !engine.has_in_flight_for(request_id, expected) {
            return Ok(Outcome::Absent);
        }
        let check = abi::decode_executable_check(executable)?;
        engine.complete(
            now_ms,
            request_id,
            expected,
            CompletionOutcome::ExecutableChecked { executable: check },
        )
    })
}

/// Complete any waiting request as failed with `reason[0..reason_len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. When
/// `request_id` is a popped in-flight request, `reason` must be null (when
/// `reason_len == 0`) or point to `reason_len` initialized bytes in one live
/// allocation disjoint from `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_complete_failed(
    engine: *mut MuxEngine,
    now_ms: u64,
    request_id: u64,
    reason: *const u8,
    reason_len: usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    // SAFETY: checked non-null, aligned, and non-wrapping; caller guarantees a live unfreed handle
    // with exclusive access during this call. `reason` is not dereferenced if it overlaps `engine`.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        if !engine.has_in_flight_for(request_id, None) {
            return Ok(Outcome::Absent);
        }
        // SAFETY: `request_id` is in flight; `optional_bytes` checks null, limit, wrap, and
        // address-disjointness from `engine_range`; caller guarantees live initialized bytes.
        let reason_bytes = unsafe {
            raw::optional_bytes(
                reason,
                reason_len,
                "reason",
                REASON_SIZE_BYTES_MAX,
                engine_range,
            )
        }?;
        engine.complete(
            now_ms,
            request_id,
            None,
            CompletionOutcome::Failed {
                reason: reason_bytes,
            },
        )
    })
}

/// Pop the next queued host request into `out` and `payload[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_request`. `payload` must be null
/// (when `cap == 0`) or point to `cap` writable bytes in one live allocation.
/// `len` must point to one live, aligned, writable `size_t`. None of those
/// outputs may overlap each other or `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_next_request(
    engine: *mut MuxEngine,
    out: *mut MuxRequest,
    payload: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(out.cast_const(), engine_range)
        || raw::output_overlaps_engine_typed(len.cast_const(), engine_range)
        || raw::output_overlaps_engine_slice(payload.cast_const(), cap, engine_range)
    {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `out`, `payload`,
    // and `len`; caller guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `output_and_buffer` checks null, alignment, capacity limit, non-wrapping
        // arithmetic, and pairwise address-disjointness; caller guarantees live exclusive writable
        // output allocations during the call.
        let (out, into) =
            unsafe { raw::output_and_buffer(out, payload, cap, len, "payload", engine_range) }?;
        engine.next_request(out, into)
    })
}

/// Pop the next queued command reply into `out` and `data[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_reply`. `data` must be null (when
/// `cap == 0`) or point to `cap` writable bytes in one live allocation. `len`
/// must point to one live, aligned, writable `size_t`. None of those outputs
/// may overlap each other or `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_next_reply(
    engine: *mut MuxEngine,
    out: *mut MuxReply,
    data: *mut u8,
    cap: usize,
    len: *mut usize,
) -> i32 {
    let Some(engine_range) = raw::engine_range(engine.cast_const()) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(out.cast_const(), engine_range)
        || raw::output_overlaps_engine_typed(len.cast_const(), engine_range)
        || raw::output_overlaps_engine_slice(data.cast_const(), cap, engine_range)
    {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `out`, `data`,
    // and `len`; caller guarantees a live unfreed handle with exclusive access during this call.
    let engine = unsafe { raw::engine_mut(engine) };
    MuxEngine::enter_mut(engine, |engine| {
        // SAFETY: `output_and_buffer` checks null, alignment, capacity limit, non-wrapping
        // arithmetic, and pairwise address-disjointness; caller guarantees live exclusive writable
        // output allocations during the call.
        let (out, into) =
            unsafe { raw::output_and_buffer(out, data, cap, len, "data", engine_range) }?;
        engine.next_reply(out, into)
    })
}

/// Write the earliest armed deadline in milliseconds to `at_ms`, or return `1`
/// (`MUX_ABSENT`) if none is armed.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `at_ms`
/// must point to one live, aligned, writable `uint64_t` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_deadline(engine: *const MuxEngine, at_ms: *mut u64) -> i32 {
    let Some(engine_range) = raw::engine_range(engine) else {
        return Code::BadArgument.status();
    };
    if raw::output_overlaps_engine_typed(at_ms.cast_const(), engine_range) {
        return Code::BadArgument.status();
    }
    // SAFETY: checked non-null, aligned, non-wrapping, and address-disjoint from `at_ms`; caller
    // guarantees a live unfreed handle with no concurrent call.
    let engine = unsafe { raw::engine(engine) };
    MuxEngine::enter(engine, |engine| {
        // SAFETY: `out_disjoint` checks null, alignment, non-wrapping arithmetic, and
        // address-disjointness from `engine_range`; caller guarantees live exclusive writable
        // `uint64_t` during the call.
        let at_ms = unsafe { raw::out_disjoint(at_ms, "at_ms", engine_range) }?;
        let Some(deadline_ms) = engine.deadline() else {
            return Ok(Outcome::Absent);
        };
        at_ms.write(deadline_ms);
        Ok(Outcome::Done)
    })
}

/// Copy all live session IDs into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable `uint32_t`
/// elements in one live allocation, `len` must point to one live, aligned,
/// writable `size_t`, and outputs must be disjoint from each other and
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_sessions(
    engine: *const MuxEngine,
    out: *mut u32,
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
        engine.read_sessions(into)
    })
}

/// Copy all live window IDs in ascending ID order into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable `uint32_t`
/// elements in one live allocation, `len` must point to one live, aligned,
/// writable `size_t`, and outputs must be disjoint from each other and
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_windows(
    engine: *const MuxEngine,
    out: *mut u32,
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
        engine.read_windows(into)
    })
}

/// Copy all live pane IDs in ascending ID order into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable `uint32_t`
/// elements in one live allocation, `len` must point to one live, aligned,
/// writable `size_t`, and outputs must be disjoint from each other and
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_panes(
    engine: *const MuxEngine,
    out: *mut u32,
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
        engine.read_panes(into)
    })
}

/// Copy all connected client IDs into `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable `uint32_t`
/// elements in one live allocation, `len` must point to one live, aligned,
/// writable `size_t`, and outputs must be disjoint from each other and
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_clients(
    engine: *const MuxEngine,
    out: *mut u32,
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
        engine.read_clients(into)
    })
}

/// Read window dimensions and active pane ID for `window_id` into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_window_info` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_window_info(
    engine: *const MuxEngine,
    window_id: u32,
    out: *mut MuxWindowInfo,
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
        // `mux_window_info` during the call.
        let out = unsafe { raw::out_disjoint(out, "out", engine_range) }?;
        Ok(engine.read_window_info(window_id, out))
    })
}

/// Copy the pane rectangles of `window_id` in window pane order into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable `mux_pane_rect`
/// elements in one live allocation, `len` must point to one live, aligned,
/// writable `size_t`, and outputs must be disjoint from each other and
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_window_panes(
    engine: *const MuxEngine,
    window_id: u32,
    out: *mut MuxPaneRect,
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
        engine.read_window_panes(window_id, into)
    })
}

/// Read the attached session and current window of `client_id` into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_client_info` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_client_info(
    engine: *const MuxEngine,
    client_id: u32,
    out: *mut MuxClientInfo,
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
        // `mux_client_info` during the call.
        let out = unsafe { raw::out_disjoint(out, "out", engine_range) }?;
        Ok(engine.read_client_info(client_id, out))
    })
}

/// Expand a tmux format template for `target` at `now_ms` into `out[0..*len]`,
/// returning packed missing-fact queries on `MUX_NEED_FACTS`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `target`
/// must be null or point to one live, aligned, initialized
/// `mux_format_target`. `format` must be null (when `format_len == 0`) or
/// point to `format_len` initialized bytes in one live allocation. `facts`
/// must be null (when `fact_count == 0`) or point to `fact_count` aligned,
/// initialized `mux_pane_fact_answer` entries whose nested slices live for the
/// call. `out` must be null (when `cap == 0`) or point to `cap` writable bytes
/// in one live allocation. `len` must point to one live, aligned, writable
/// `size_t`. Outputs must be pairwise disjoint and disjoint from all inputs
/// and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_expand_format(
    engine: *const MuxEngine,
    now_ms: u64,
    target: *const MuxFormatTarget,
    format: *const u8,
    format_len: usize,
    facts: *const MuxPaneFactAnswer,
    fact_count: usize,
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
        // SAFETY: `expand_format_args` checks null, alignment, limits, non-wrapping arithmetic,
        // and pairwise address-disjointness across inputs, outputs, and `engine_range`; caller
        // guarantees live initialized inputs and live exclusive writable outputs for the call.
        let (target_ref, format_slice, decoded_facts, into) = unsafe {
            raw::expand_format_args(
                target,
                format,
                format_len,
                facts,
                fact_count,
                out,
                cap,
                len,
                engine_range,
            )
        }?;
        engine.expand_format(
            now_ms,
            target_ref.as_ref(),
            format_slice,
            &decoded_facts,
            into,
        )
    })
}

/// Copy the window links of `session_id` in ascending index order into
/// `out[0..*len]`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// be null (when `cap == 0`) or point to `cap` aligned writable
/// `mux_session_link` elements in one live allocation, `len` must point to one
/// live, aligned, writable `size_t`, and outputs must be disjoint from each
/// other and `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_session_links(
    engine: *const MuxEngine,
    session_id: u32,
    out: *mut MuxSessionLink,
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
        engine.read_session_links(session_id, into)
    })
}

/// Read cumulative dropped request, reply and difference counters into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_output_counters` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_output_counters(
    engine: *const MuxEngine,
    out: *mut MuxOutputCounters,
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
        // `mux_output_counters` during the call.
        let out = unsafe { raw::out_disjoint(out, "out", engine_range) }?;
        Ok(engine.read_output_counters(out))
    })
}

/// Read current request-queue headroom counters into `out`.
///
/// # Safety
///
/// `engine` must be null or a live handle with no concurrent call. `out` must
/// point to one live, aligned, writable `mux_request_headroom` disjoint from
/// `engine`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mux_read_request_headroom(
    engine: *const MuxEngine,
    out: *mut MuxRequestHeadroom,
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
        // `mux_request_headroom` during the call.
        let out = unsafe { raw::out_disjoint(out, "out", engine_range) }?;
        Ok(engine.read_request_headroom(out))
    })
}

#[cfg(test)]
mod panic_boundary_tests {
    use std::ptr;

    use super::*;

    #[test]
    fn fixlist_finding_10_panic_crossing_exported_fn_returns_mux_panic_and_poisons_handle() {
        let limits = MuxLimits {
            sessions: 4,
            windows: 8,
            links: 16,
            panes: 16,
            panes_per_window: 4,
            queue_depth: 8,
        };
        let mut engine: *mut MuxEngine = ptr::null_mut();
        // SAFETY: valid non-overlapping stack pointers exercising exported C boundary panic path.
        unsafe {
            assert_eq!(mux_engine_create(&raw const limits, &raw mut engine), 0);
            (&*engine).arm_test_panic();
            assert_eq!(mux_submit_deadline(engine, 1), Code::Panic.status());
            assert_eq!(mux_submit_deadline(engine, 2), Code::Panic.status());
            let mut at_ms = 0_u64;
            assert_eq!(mux_deadline(engine, &raw mut at_ms), Code::Panic.status());
            let mut err_buf = [0_u8; 64];
            let mut err_len = 0_usize;
            assert_eq!(
                mux_last_error(
                    engine,
                    err_buf.as_mut_ptr(),
                    err_buf.len(),
                    &raw mut err_len
                ),
                0
            );
            assert_eq!(&err_buf[..err_len], b"panicked: forced boundary panic");
            mux_engine_free(engine);
        }
    }
}
