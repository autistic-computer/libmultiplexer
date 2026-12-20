#![expect(
    unsafe_code,
    reason = "turns the pointers a C caller passes into references and slices"
)]

use std::{mem::MaybeUninit, slice};

use multiplexer_engine::{
    ACCOUNT_NAME_BYTES_MAX, COMMAND_ARGUMENTS_MAX, COMMAND_BYTES_MAX, CURSOR_CHARACTER_BYTES_MAX,
    Caller, ClientKind, ClientPeer, EngineStartup, HostInfo, MouseFactScreen, PANE_FACT_CACHE_MAX,
    PANE_FACTS_TOTAL_BYTES_MAX, PANE_SEARCH_PATTERN_BYTES_MAX, PANE_TABS_MAX, PaneFact,
    PaneFactAnswer, PaneFactAnswerValue, PaneFactQueryKindRef, PaneFactQueryRef, PaneSearchCase,
    PaneSearchMatch, PaneShellMark, PopupFact, RawMouseEvent, SERVER_ACL_ENTRIES_MAX,
    TerminalFeatures,
};
use multiplexer_state::{ClientId, NAME_BYTES_MAX, PaneId, SessionId, environment};

use crate::{
    abi::{
        self, ByteOut, CALLER_PATH_BYTES_MAX, CLIENT_PEER_CREDENTIALS, CLIENT_PEER_SERVER_OWNER,
        CLIENT_PEER_UNKNOWN, CLIPBOARD_BYTES_MAX, COMPLETION_BYTES_MAX, DecodedFormatTarget,
        FACT_ANSWER_BYTES, FACT_ANSWER_MISSING, FACT_ANSWER_SEARCH, FACT_QUERY_HISTORY_ALL_BYTES,
        FACT_QUERY_MOUSE_HYPERLINK, FACT_QUERY_MOUSE_LINE, FACT_QUERY_MOUSE_WORD,
        FACT_QUERY_PANE_SEARCH, FORMAT_BYTES_MAX, GLOB_PATHS_MAX, MOUSE_FACT_SCREEN_MAIN,
        MOUSE_FACT_SCREEN_MODE, MuxAccountNameAnswer, MuxBytes, MuxCaller, MuxClientConnect,
        MuxCopyDone, MuxEnvPair, MuxFormatTarget, MuxHostInfo, MuxMouseEvent, MuxPaneFact,
        MuxPaneFactAnswer, MuxPaneFactQuery, MuxPaneShellMark, MuxPopupFact, MuxStartup,
        OPTION_VALUE_MAX, OUTPUT_BYTES_MAX, PANE_FACT_ALTERNATE_SCREEN, PANE_FACT_BYTES_MAX,
        PANE_FACT_COLOURS, PANE_FACT_CURRENT_COMMAND, PANE_FACT_CURRENT_PID, PANE_FACT_CURSOR,
        PANE_FACT_CURSOR_CHARACTER, PANE_FACT_HISTORY, PANE_FACT_KEY_MODES, PANE_FACT_MOUSE_MODES,
        PANE_FACT_OUTPUT, PANE_FACT_PATH, PANE_FACT_PROGRESS_BAR, PANE_FACT_SCROLL_REGION,
        PANE_FACT_SEARCH_STRING, PANE_FACT_TABS, PANE_FACT_TERMINAL_MODES, PANE_FACT_TITLE,
        PANE_FACT_TTY, PANE_FACT_WORKING_DIRECTORY, POPUP_FACT_KEY_MODES, POPUP_FACT_MOUSE_MODES,
        REASON_SIZE_BYTES_MAX, SEARCH_CASE_INSENSITIVE, SEARCH_CASE_SENSITIVE, SEARCH_MATCH_GLOB,
        SEARCH_MATCH_REGEX, SliceOut,
    },
    handle::MuxEngine,
    status::Failure,
};

const SLICE_SIZE_BYTES_MAX: usize = isize::MAX.unsigned_abs();

const _: () = assert!(COMMAND_BYTES_MAX <= SLICE_SIZE_BYTES_MAX);
const _: () = assert!(OPTION_VALUE_MAX <= SLICE_SIZE_BYTES_MAX);
const _: () = assert!(REASON_SIZE_BYTES_MAX <= SLICE_SIZE_BYTES_MAX);
const _: () = assert!(COMPLETION_BYTES_MAX <= SLICE_SIZE_BYTES_MAX);
const _: () = assert!(CLIPBOARD_BYTES_MAX <= SLICE_SIZE_BYTES_MAX);
const _: () = assert!(FORMAT_BYTES_MAX <= SLICE_SIZE_BYTES_MAX);
const _: () = assert!(OUTPUT_BYTES_MAX <= SLICE_SIZE_BYTES_MAX);
const _: () = assert!(COMMAND_ARGUMENTS_MAX * size_of::<MuxBytes>() <= SLICE_SIZE_BYTES_MAX);
const _: () = assert!(GLOB_PATHS_MAX * size_of::<MuxBytes>() <= SLICE_SIZE_BYTES_MAX);
const _: () = assert!(
    (environment::VARIABLES_MAX as usize) * size_of::<MuxEnvPair>() <= SLICE_SIZE_BYTES_MAX
);
const _: () = assert!(PANE_TABS_MAX * size_of::<u32>() <= SLICE_SIZE_BYTES_MAX);

#[derive(Clone, Copy, Debug)]
pub(crate) struct ByteRange {
    start: usize,
    end: usize,
}

impl ByteRange {
    pub(crate) const EMPTY: Self = Self { start: 0, end: 0 };

    pub(crate) fn from_raw(
        address: usize,
        len: usize,
        name: &'static str,
    ) -> Result<Self, Failure> {
        let Some(end) = address.checked_add(len) else {
            return Err(Failure::argument(format!(
                "{name} of {len} bytes wraps the address space"
            )));
        };
        Ok(Self {
            start: address,
            end,
        })
    }

    pub(crate) fn of_typed<T>(pointer: *const T, name: &'static str) -> Result<Self, Failure> {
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
) -> Result<(), Failure> {
    if first.overlaps(second) {
        return Err(Failure::argument(format!(
            "{first_name} and {second_name} overlap"
        )));
    }
    Ok(())
}

pub(crate) fn reject_engine_overlap(
    first: ByteRange,
    first_name: &'static str,
    engine_range: ByteRange,
) -> Result<(), Failure> {
    if first.overlaps(engine_range) {
        return Err(Failure::silent_argument(format!(
            "{first_name} and engine overlap"
        )));
    }
    Ok(())
}

pub(crate) fn output_overlaps_engine_typed<T>(pointer: *const T, engine_range: ByteRange) -> bool {
    let size = size_of::<T>();
    if pointer.is_null() || size == 0 {
        return false;
    }
    let start = pointer.addr();
    let range = ByteRange {
        start,
        end: start.saturating_add(size),
    };
    range.overlaps(engine_range)
}

pub(crate) fn output_overlaps_engine_slice<T>(
    data: *const T,
    cap: usize,
    engine_range: ByteRange,
) -> bool {
    let size = size_of::<T>();
    if data.is_null() || cap == 0 || size == 0 {
        return false;
    }
    let start = data.addr();
    let byte_len = cap.saturating_mul(size);
    let range = ByteRange {
        start,
        end: start.saturating_add(byte_len),
    };
    range.overlaps(engine_range)
}

pub(crate) fn engine_range(engine: *const MuxEngine) -> Option<ByteRange> {
    if engine.is_null() || !engine.is_aligned() {
        return None;
    }
    ByteRange::of_typed(engine, "engine").ok()
}

/// Borrow a shared reference to a raw [`MuxEngine`] pointer after checking
/// alignment and address wrap.
///
/// # Safety
///
/// `engine` must be null or point to a live handle returned by
/// `mux_engine_create` or `mux_engine_create_with_startup` that was not freed,
/// and no other call may use that handle during `'call`.
pub(crate) unsafe fn engine<'call>(engine: *const MuxEngine) -> Option<&'call MuxEngine> {
    let _ = engine_range(engine)?;
    // SAFETY: checked non-null, aligned for `MuxEngine`, and `addr + size_of::<MuxEngine>()` does
    // not wrap; the caller guarantees by `multiplexer.h` that `engine` points to a live unfreed
    // handle with no concurrent call during `'call`.
    unsafe { engine.as_ref() }
}

/// Borrow a mutable reference to a raw [`MuxEngine`] pointer after checking
/// alignment and address wrap.
///
/// # Safety
///
/// `engine` must be null or point to a live handle returned by
/// `mux_engine_create` or `mux_engine_create_with_startup` that was not freed,
/// and no other call may use that handle during `'call`.
pub(crate) unsafe fn engine_mut<'call>(engine: *mut MuxEngine) -> Option<&'call mut MuxEngine> {
    let _ = engine_range(engine.cast_const())?;
    // SAFETY: checked non-null, aligned for `MuxEngine`, and `addr + size_of::<MuxEngine>()` does
    // not wrap; the caller guarantees by `multiplexer.h` that `engine` points to a live unfreed
    // handle with exclusive access during `'call`.
    unsafe { engine.as_mut() }
}

/// Reclaim ownership of a raw [`MuxEngine`] pointer after checking alignment
/// and address wrap.
///
/// # Safety
///
/// `engine` must be null or point to a live handle returned by
/// `mux_engine_create` or `mux_engine_create_with_startup` that was not freed.
/// No call may use the pointer afterwards.
pub(crate) unsafe fn engine_owned(engine: *mut MuxEngine) -> Option<Box<MuxEngine>> {
    let _ = engine_range(engine.cast_const())?;
    // SAFETY: checked non-null, aligned for `MuxEngine`, and non-wrapping; the caller guarantees by
    // `multiplexer.h` that `engine` came from `Box::into_raw` at creation and is surrendered
    // exclusively here.
    Some(unsafe { Box::from_raw(engine) })
}

pub(crate) fn validate_typed<T>(
    pointer: *const T,
    name: &'static str,
) -> Result<ByteRange, Failure> {
    if pointer.is_null() {
        return Err(Failure::null(name));
    }
    if !pointer.is_aligned() {
        return Err(Failure::argument(format!("{name} is not aligned")));
    }
    ByteRange::of_typed(pointer, name)
}

fn validate_bytes_in(
    data: *const u8,
    len: usize,
    max: usize,
    name: &'static str,
) -> Result<ByteRange, Failure> {
    if len > max {
        return Err(Failure::too_large(format!(
            "{name} of {len} bytes is over the {max} byte limit"
        )));
    }
    if len == 0 {
        return Ok(ByteRange::EMPTY);
    }
    if data.is_null() {
        return Err(Failure::null(name));
    }
    ByteRange::from_raw(data.addr(), len, name)
}

fn validate_slice_out<T>(
    data: *mut T,
    cap: usize,
    max_bytes: usize,
    name: &'static str,
) -> Result<ByteRange, Failure> {
    let Some(byte_len) = cap.checked_mul(size_of::<T>()) else {
        return Err(Failure::too_large(format!(
            "{name} capacity {cap} overflows byte size"
        )));
    };
    if byte_len > max_bytes {
        return Err(Failure::too_large(format!(
            "{name} of {byte_len} bytes exceeds {max_bytes} byte limit"
        )));
    }
    if cap == 0 {
        if !data.is_null() && !data.is_aligned() {
            return Err(Failure::argument(format!("{name} is not aligned")));
        }
        return Ok(ByteRange::EMPTY);
    }
    if data.is_null() {
        return Err(Failure::null(name));
    }
    if !data.is_aligned() {
        return Err(Failure::argument(format!("{name} is not aligned")));
    }
    ByteRange::from_raw(data.addr(), byte_len, name)
}

fn assert_zero_bytes(bytes: MuxBytes, name: &'static str) -> Result<(), Failure> {
    if !bytes.data.is_null() || bytes.len != 0 {
        return Err(Failure::argument(format!(
            "{name} must be zero (data == NULL and len == 0) when unused"
        )));
    }
    Ok(())
}

/// Validate and borrow a shared input `T`.
///
/// # Safety
///
/// `pointer` must be null or point to one live, initialized `T` that nothing
/// writes to during `'call`.
pub(crate) unsafe fn input<'call, T>(
    pointer: *const T,
    name: &'static str,
) -> Result<&'call T, Failure> {
    let _ = validate_typed(pointer, name)?;
    // SAFETY: checked non-null, aligned for `T`, and `addr + size_of::<T>()` does not wrap; the
    // caller guarantees by `multiplexer.h` that `pointer` points to one live, initialized `T`
    // unmodified during `'call`.
    Ok(unsafe { &*pointer })
}

/// Validate and borrow an uninitialized writable slot for `T`.
///
/// # Safety
///
/// `pointer` must be null or point to one live, exclusively writable `T` slot
/// during `'call`.
pub(crate) unsafe fn out<'call, T>(
    pointer: *mut T,
    name: &'static str,
) -> Result<&'call mut MaybeUninit<T>, Failure> {
    let _ = validate_typed(pointer.cast_const(), name)?;
    // SAFETY: checked non-null, aligned for `T`, and `addr + size_of::<T>()` does not wrap; the
    // caller guarantees by `multiplexer.h` that `pointer` points to one live, exclusively writable
    // `T` slot during `'call`, and `MaybeUninit<T>` accepts any bit pattern.
    Ok(unsafe { &mut *pointer.cast::<MaybeUninit<T>>() })
}

/// Validate and borrow a writable output slot disjoint from `engine_range`.
///
/// # Safety
///
/// `pointer` must satisfy [`out`] and must not overlap `engine_range`.
pub(crate) unsafe fn out_disjoint<'call, T>(
    pointer: *mut T,
    name: &'static str,
    engine_range: ByteRange,
) -> Result<&'call mut MaybeUninit<T>, Failure> {
    let out_range = validate_typed(pointer.cast_const(), name)?;
    reject_engine_overlap(out_range, name, engine_range)?;
    // SAFETY: checked non-null, aligned for `T`, non-wrapping, and address-disjoint from
    // `engine_range`; caller guarantees live exclusive writable storage for `T` during `'call`.
    unsafe { out(pointer, name) }
}

/// Validate and borrow a bounded input byte slice disjoint from `engine_range`.
///
/// # Safety
///
/// `data` must be null (when `len == 0`) or point to `len` initialized bytes
/// within one live allocation, unmodified during `'call` and disjoint from
/// `engine_range`. When `len > max`, `data` is not dereferenced.
pub(crate) unsafe fn optional_bytes<'call>(
    data: *const u8,
    len: usize,
    name: &'static str,
    max: usize,
    engine_range: ByteRange,
) -> Result<&'call [u8], Failure> {
    let range = validate_bytes_in(data, len, max, name)?;
    reject_engine_overlap(range, name, engine_range)?;
    if len == 0 {
        return Ok(&[]);
    }
    // SAFETY: checked non-null, `len` in `1..=max` (where `max <= isize::MAX`), non-wrapping
    // address arithmetic, and address-disjoint from `engine_range`; the caller guarantees by
    // `multiplexer.h` that `data[0..len]` lies in one live allocation of initialized bytes
    // unmodified during `'call`.
    Ok(unsafe { slice::from_raw_parts(data, len) })
}

/// Validate and borrow the arguments to `mux_parse_key`.
///
/// # Safety
///
/// `name` must be null (when `name_len == 0`) or point to `name_len`
/// initialized bytes in one live allocation, `out_key` must satisfy [`out`],
/// and the two must not overlap.
pub(crate) unsafe fn parse_key_args<'call>(
    name: *const u8,
    name_len: usize,
    out_key: *mut u64,
) -> Result<(&'call [u8], &'call mut MaybeUninit<u64>), Failure> {
    let out_range = validate_typed(out_key.cast_const(), "out_key")?;
    let name_range = validate_bytes_in(name, name_len, NAME_BYTES_MAX, "name")?;
    reject_overlap(name_range, "name", out_range, "out_key")?;
    let bytes = if name_len == 0 {
        &[]
    } else {
        // SAFETY: checked non-null, `name_len <= NAME_BYTES_MAX <= isize::MAX`, non-wrapping, and
        // address-disjoint from `out_key`; caller guarantees by `multiplexer.h` that
        // `name[0..name_len]` lies in one live allocation of initialized bytes during `'call`.
        unsafe { slice::from_raw_parts(name, name_len) }
    };
    // SAFETY: checked non-null, aligned for `u64`, non-wrapping, and address-disjoint from `name`;
    // caller guarantees live exclusive writable `uint64_t` storage during `'call`.
    let out_ref = unsafe { out(out_key, "out_key") }?;
    Ok((bytes, out_ref))
}

/// Validate and borrow a list of `MuxBytes` entries disjoint from
/// `engine_range`.
///
/// # Safety
///
/// `items` must be null (when `count == 0`) or point to `count` aligned,
/// initialized `MuxBytes` entries in one live allocation whose nested byte
/// slices remain readable in live allocations during `'call`, none overlapping
/// `engine_range`.
pub(crate) unsafe fn bytes_slice_list<'call>(
    items: *const MuxBytes,
    count: usize,
    max_count: usize,
    max_total_bytes: usize,
    list_name: &'static str,
    item_name: &'static str,
    engine_range: ByteRange,
) -> Result<Vec<&'call [u8]>, Failure> {
    if count > max_count {
        return Err(Failure::too_large(format!(
            "{list_name} has {count} entries, over the {max_count} limit"
        )));
    }
    if count == 0 {
        if !items.is_null() && !items.is_aligned() {
            return Err(Failure::argument(format!("{list_name} is not aligned")));
        }
        return Ok(Vec::new());
    }
    if items.is_null() {
        return Err(Failure::null(list_name));
    }
    if !items.is_aligned() {
        return Err(Failure::argument(format!("{list_name} is not aligned")));
    }
    let table_bytes = count
        .checked_mul(size_of::<MuxBytes>())
        .expect("slice list count bounded by max_count");
    let table_range = ByteRange::from_raw(items.addr(), table_bytes, list_name)?;
    reject_engine_overlap(table_range, list_name, engine_range)?;
    // SAFETY: checked non-null, aligned for `MuxBytes`, `table_bytes <= isize::MAX`, non-wrapping
    // arithmetic, and address-disjoint from `engine_range`; the caller guarantees by
    // `multiplexer.h` that `items[0..count]` lies in one live allocation of initialized entries
    // unmodified during `'call`.
    let raw_items = unsafe { slice::from_raw_parts(items, count) };
    check_total_bytes(raw_items, max_total_bytes, list_name)?;
    validate_bytes_entries(raw_items, item_name, engine_range)?;
    let mut slices: Vec<&'call [u8]> = Vec::with_capacity(count);
    for item in raw_items {
        if item.len == 0 {
            slices.push(&[]);
        } else {
            // SAFETY: checked non-null, `item.len <= max_total_bytes <= isize::MAX`, non-wrapping
            // arithmetic, and address-disjoint from `engine_range`; the caller guarantees by
            // `multiplexer.h` that each entry points into one live allocation of initialized bytes
            // unmodified during `'call`.
            slices.push(unsafe { slice::from_raw_parts(item.data, item.len) });
        }
    }
    Ok(slices)
}

fn check_total_bytes(items: &[MuxBytes], max_bytes: usize, name: &str) -> Result<(), Failure> {
    let mut total = 0_usize;
    for item in items {
        let Some(next) = total.checked_add(item.len) else {
            return Err(Failure::too_large(format!(
                "{name} size exceeds the {max_bytes} byte limit"
            )));
        };
        if next > max_bytes {
            return Err(Failure::too_large(format!(
                "{name} of {next} bytes is over the {max_bytes} byte limit"
            )));
        }
        total = next;
    }
    Ok(())
}

fn validate_bytes_entries(
    items: &[MuxBytes],
    item_name: &'static str,
    engine_range: ByteRange,
) -> Result<(), Failure> {
    for item in items {
        if item.len == 0 {
            continue;
        }
        if item.data.is_null() {
            return Err(Failure::null(item_name));
        }
        let range = ByteRange::from_raw(item.data.addr(), item.len, item_name)?;
        reject_engine_overlap(range, item_name, engine_range)?;
    }
    Ok(())
}

/// Validate and borrow a command argument vector.
///
/// # Safety
///
/// `arguments` must satisfy [`bytes_slice_list`] for command arguments.
pub(crate) unsafe fn command_arguments<'call>(
    arguments: *const MuxBytes,
    count: usize,
    engine_range: ByteRange,
) -> Result<Vec<&'call [u8]>, Failure> {
    // SAFETY: caller contract matches `bytes_slice_list` with command limits.
    unsafe {
        bytes_slice_list(
            arguments,
            count,
            COMMAND_ARGUMENTS_MAX,
            COMMAND_BYTES_MAX,
            "arguments",
            "argument",
            engine_range,
        )
    }
}

/// Validate and borrow a glob completion path list.
///
/// # Safety
///
/// `paths` must satisfy [`bytes_slice_list`] for glob path results.
pub(crate) unsafe fn glob_paths<'call>(
    paths: *const MuxBytes,
    count: usize,
    engine_range: ByteRange,
) -> Result<Vec<&'call [u8]>, Failure> {
    // SAFETY: caller contract matches `bytes_slice_list` with glob limits.
    unsafe {
        bytes_slice_list(
            paths,
            count,
            GLOB_PATHS_MAX,
            COMPLETION_BYTES_MAX,
            "paths",
            "path",
            engine_range,
        )
    }
}

pub(crate) struct DecodedCaller<'call> {
    pub(crate) client: Option<ClientId>,
    pub(crate) directory: Option<&'call [u8]>,
    pub(crate) home: Option<&'call [u8]>,
    pub(crate) environment: Vec<(&'call [u8], &'call [u8])>,
}

impl DecodedCaller<'_> {
    pub(crate) fn as_caller(&self) -> Caller<'_> {
        Caller {
            directory: self.directory,
            home: self.home,
            environment: &self.environment,
        }
    }
}

/// Validate and decode a nullable [`MuxCaller`] disjoint from `engine_range`.
///
/// # Safety
///
/// `caller` must be null or point to one live, aligned, initialized
/// `MuxCaller` whose nested slices lie in live allocations readable during
/// `'call` and do not overlap `engine_range`.
pub(crate) unsafe fn decode_caller<'call>(
    caller: *const MuxCaller,
    engine_range: ByteRange,
) -> Result<DecodedCaller<'call>, Failure> {
    if caller.is_null() {
        return Ok(DecodedCaller {
            client: None,
            directory: None,
            home: None,
            environment: Vec::new(),
        });
    }
    let range = validate_typed(caller, "caller")?;
    reject_engine_overlap(range, "caller", engine_range)?;
    // SAFETY: checked non-null, aligned for `MuxCaller`, non-wrapping, and address-disjoint from
    // `engine_range`; caller guarantees one live initialized `MuxCaller` unmodified during `'call`.
    let raw = unsafe { &*caller };
    let client =
        abi::decode_optional_u32(raw.has_client, raw.client_id, "has_client", "client_id")?
            .map(ClientId::new);
    // SAFETY: checks null, length bound, non-wrapping arithmetic, and address-disjointness from
    // `engine_range`; caller guarantees live initialized bytes when `has_directory == 1`.
    let directory = unsafe {
        decode_optional_bytes(
            raw.has_directory,
            raw.directory,
            "has_directory",
            "directory",
            CALLER_PATH_BYTES_MAX,
            engine_range,
        )
    }?;
    // SAFETY: checks null, length bound, non-wrapping arithmetic, and address-disjointness from
    // `engine_range`; caller guarantees live initialized bytes when `has_home == 1`.
    let home = unsafe {
        decode_optional_bytes(
            raw.has_home,
            raw.home,
            "has_home",
            "home",
            CALLER_PATH_BYTES_MAX,
            engine_range,
        )
    }?;
    // SAFETY: checks count/byte bounds, alignment, non-wrapping arithmetic, and disjointness from
    // `engine_range`; caller guarantees live initialized environment table and slices during `'call`.
    let environment =
        unsafe { decode_env_pairs(raw.environment, raw.environment_count, engine_range) }?;
    Ok(DecodedCaller {
        client,
        directory,
        home,
        environment,
    })
}

/// Validate and borrow an optional [`MuxBytes`] slice gated by `present`.
///
/// # Safety
///
/// If `present == 1`, `bytes` must point into one live allocation of readable
/// bytes during `'call` disjoint from `engine_range`.
unsafe fn decode_optional_bytes<'call>(
    present: u32,
    bytes: MuxBytes,
    flag_name: &'static str,
    bytes_name: &'static str,
    max: usize,
    engine_range: ByteRange,
) -> Result<Option<&'call [u8]>, Failure> {
    if abi::decode_bool_u32(present, flag_name)? {
        // SAFETY: forwards caller contract to `optional_bytes`.
        let slice =
            unsafe { optional_bytes(bytes.data, bytes.len, bytes_name, max, engine_range) }?;
        Ok(Some(slice))
    } else {
        assert_zero_bytes(bytes, bytes_name)?;
        Ok(None)
    }
}

/// Validate and decode a caller environment pair array.
///
/// # Safety
///
/// `pairs` must be null (when `count == 0`) or point to `count` aligned,
/// initialized `MuxEnvPair` entries in one live allocation whose nested slices
/// lie in live allocations readable during `'call`, none overlapping
/// `engine_range`.
unsafe fn decode_env_pairs<'call>(
    pairs: *const MuxEnvPair,
    count: usize,
    engine_range: ByteRange,
) -> Result<Vec<(&'call [u8], &'call [u8])>, Failure> {
    let max_vars = environment::VARIABLES_MAX as usize;
    if count > max_vars {
        return Err(Failure::too_large(format!(
            "caller environment has {count} variables, over the {max_vars} limit"
        )));
    }
    if count == 0 {
        if !pairs.is_null() && !pairs.is_aligned() {
            return Err(Failure::argument("environment is not aligned".to_owned()));
        }
        return Ok(Vec::new());
    }
    if pairs.is_null() {
        return Err(Failure::null("environment"));
    }
    if !pairs.is_aligned() {
        return Err(Failure::argument("environment is not aligned".to_owned()));
    }
    let table_bytes = count
        .checked_mul(size_of::<MuxEnvPair>())
        .expect("environment count bounded by VARIABLES_MAX");
    let table_range = ByteRange::from_raw(pairs.addr(), table_bytes, "environment")?;
    reject_engine_overlap(table_range, "environment", engine_range)?;
    // SAFETY: checked non-null, aligned for `MuxEnvPair`, `table_bytes <= isize::MAX`,
    // non-wrapping arithmetic, and address-disjoint from `engine_range`; the caller guarantees by
    // `multiplexer.h` that `pairs[0..count]` lies in one live allocation unmodified during `'call`.
    let raw_pairs = unsafe { slice::from_raw_parts(pairs, count) };
    let mut total_bytes = 0_usize;
    let max_total = environment::TOTAL_BYTES_MAX as usize;
    let mut out = Vec::with_capacity(count);
    for pair in raw_pairs {
        // SAFETY: checks null, limit, wrap, and disjointness from `engine_range`; caller
        // guarantees live initialized bytes during `'call`.
        let name = unsafe {
            optional_bytes(
                pair.name.data,
                pair.name.len,
                "environment name",
                environment::NAME_BYTES_MAX as usize,
                engine_range,
            )
        }?;
        // SAFETY: checks null, limit, wrap, and disjointness from `engine_range`; caller
        // guarantees live initialized bytes during `'call`.
        let value = unsafe {
            optional_bytes(
                pair.value.data,
                pair.value.len,
                "environment value",
                environment::VALUE_BYTES_MAX as usize,
                engine_range,
            )
        }?;
        total_bytes = total_bytes
            .checked_add(name.len())
            .and_then(|sum| sum.checked_add(value.len()))
            .ok_or_else(|| {
                Failure::too_large(format!(
                    "caller environment exceeds the {max_total} byte limit"
                ))
            })?;
        if total_bytes > max_total {
            return Err(Failure::too_large(format!(
                "caller environment of {total_bytes} bytes is over the {max_total} byte limit"
            )));
        }
        out.push((name, value));
    }
    Ok(out)
}

/// Validate and decode an optional [`MuxStartup`] configuration.
///
/// # Safety
///
/// `startup` must be null or point to one live, aligned, initialized
/// `MuxStartup` whose nested slices lie in live allocations readable during
/// the call and do not overlap `disjoint_range`.
pub(crate) unsafe fn decode_startup(
    startup: *const MuxStartup,
    disjoint_range: ByteRange,
) -> Result<EngineStartup, Failure> {
    if startup.is_null() {
        return Ok(EngineStartup::default());
    }
    let range = validate_typed(startup, "startup")?;
    reject_overlap(range, "startup", disjoint_range, "out")?;
    // SAFETY: checked non-null, aligned for `MuxStartup`, non-wrapping, and address-disjoint from
    // `disjoint_range`; caller guarantees one live initialized `MuxStartup` unmodified during the
    // call.
    let raw = unsafe { &*startup };
    if raw.pad != 0 {
        return Err(Failure::argument("startup pad must be 0".to_owned()));
    }
    // SAFETY: checks null, limit, wrap, and disjointness from `disjoint_range`; caller guarantees
    // live initialized bytes when `has_shell == 1`.
    let shell = unsafe {
        decode_optional_bytes(
            raw.has_shell,
            raw.shell,
            "has_shell",
            "shell",
            OPTION_VALUE_MAX,
            disjoint_range,
        )
    }?;
    // SAFETY: checks null, limit, wrap, and disjointness from `disjoint_range`; caller guarantees
    // live initialized bytes when `has_editor == 1`.
    let editor = unsafe {
        decode_optional_bytes(
            raw.has_editor,
            raw.editor,
            "has_editor",
            "editor",
            OPTION_VALUE_MAX,
            disjoint_range,
        )
    }?;
    // SAFETY: checks null, limit, wrap, and disjointness from `disjoint_range`; caller guarantees
    // live initialized bytes when `has_time_zone == 1`.
    let time_zone = unsafe {
        decode_optional_bytes(
            raw.has_time_zone,
            raw.time_zone,
            "has_time_zone",
            "time_zone",
            OPTION_VALUE_MAX,
            disjoint_range,
        )
    }?;
    // SAFETY: checks count/byte bounds, alignment, wrap, and disjointness from `disjoint_range`;
    // caller guarantees live initialized environment table and slices during the call.
    let pairs = unsafe {
        decode_env_pairs(
            raw.global_environment,
            raw.global_environment_count,
            disjoint_range,
        )
    }?;
    let mut global_environment = Vec::with_capacity(pairs.len());
    for (name, value) in pairs {
        if name.contains(&b'=') {
            return Err(Failure::argument(
                "startup environment name must not contain '='".to_owned(),
            ));
        }
        let mut entry = Vec::with_capacity(name.len() + 1 + value.len());
        entry.extend_from_slice(name);
        entry.push(b'=');
        entry.extend_from_slice(value);
        global_environment.push(entry);
    }
    let mut out = EngineStartup::default();
    if let Some(shell_bytes) = shell {
        out.shell = shell_bytes.to_vec();
    }
    out.editor = editor.map(<[u8]>::to_vec);
    out.time_zone = time_zone.map(<[u8]>::to_vec);
    out.global_environment = global_environment;
    Ok(out)
}

/// Validate and decode a [`MuxHostInfo`] structure.
///
/// # Safety
///
/// `info` must be null or point to one live, aligned, initialized
/// `MuxHostInfo` whose nested slices lie in live allocations readable during
/// the call and do not overlap `disjoint_range`.
pub(crate) unsafe fn decode_host_info(
    info: *const MuxHostInfo,
    disjoint_range: ByteRange,
    disjoint_is_engine: bool,
) -> Result<HostInfo, Failure> {
    if info.is_null() {
        return Ok(HostInfo::default());
    }
    let range = validate_typed(info, "host_info")?;
    if disjoint_is_engine {
        reject_engine_overlap(range, "host_info", disjoint_range)?;
    } else {
        reject_overlap(range, "host_info", disjoint_range, "out")?;
    }
    // SAFETY: checked non-null, aligned for `MuxHostInfo`, non-wrapping, and address-disjoint from
    // `disjoint_range`; caller guarantees one live initialized `MuxHostInfo` unmodified during the
    // call.
    let raw = unsafe { &*info };
    if raw.pad != 0 {
        return Err(Failure::argument("host_info pad must be 0".to_owned()));
    }
    let pid = abi::decode_optional_u32(raw.has_pid, raw.pid, "has_pid", "pid")?;
    let uid = abi::decode_optional_u32(raw.has_uid, raw.uid, "has_uid", "uid")?;
    let start_time_sec = abi::decode_optional_i64(
        raw.has_start_time,
        raw.start_time_sec,
        "has_start_time",
        "start_time_sec",
    )?;
    // SAFETY: checks null, limit, wrap, and disjointness from `disjoint_range`; caller guarantees
    // live initialized bytes during the call.
    let host = unsafe {
        optional_bytes(
            raw.host.data,
            raw.host.len,
            "host_info.host",
            NAME_BYTES_MAX,
            disjoint_range,
        )
    }?;
    // SAFETY: checks null, limit, wrap, and disjointness from `disjoint_range`; caller guarantees
    // live initialized bytes during the call.
    let socket_path = unsafe {
        optional_bytes(
            raw.socket_path.data,
            raw.socket_path.len,
            "host_info.socket_path",
            CALLER_PATH_BYTES_MAX,
            disjoint_range,
        )
    }?;
    // SAFETY: checks null, limit, wrap, and disjointness from `disjoint_range`; caller guarantees
    // live initialized bytes during the call.
    let user = unsafe {
        optional_bytes(
            raw.user.data,
            raw.user.len,
            "host_info.user",
            NAME_BYTES_MAX,
            disjoint_range,
        )
    }?;
    Ok(HostInfo {
        host: host.to_vec(),
        socket_path: socket_path.to_vec(),
        pid,
        start_time_sec,
        uid,
        user: user.to_vec(),
    })
}

pub(crate) struct DecodedClientConnect<'call> {
    pub(crate) name: &'call [u8],
    pub(crate) tty: &'call [u8],
    pub(crate) kind: ClientKind,
    pub(crate) session: Option<SessionId>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) features: TerminalFeatures,
    pub(crate) peer: ClientPeer<'call>,
}

/// Validate and decode peer identity fields of a [`MuxClientConnect`].
///
/// # Safety
///
/// When `raw.peer_kind == MUX_CLIENT_PEER_CREDENTIALS` and
/// `raw.has_peer_user == 1`, `raw.peer_user` must point to live initialized
/// bytes during `'call`, disjoint from `engine_range`.
unsafe fn decode_client_peer<'call>(
    raw: &MuxClientConnect,
    engine_range: ByteRange,
) -> Result<ClientPeer<'call>, Failure> {
    match raw.peer_kind {
        CLIENT_PEER_SERVER_OWNER | CLIENT_PEER_UNKNOWN => {
            if raw.peer_uid != 0
                || raw.has_peer_gid != 0
                || raw.peer_gid != 0
                || raw.has_peer_user != 0
                || !raw.peer_user.data.is_null()
                || raw.peer_user.len != 0
            {
                return Err(Failure::argument(
                    "peer credential fields must be 0/NULL unless peer_kind is credentials"
                        .to_owned(),
                ));
            }
            if raw.peer_kind == CLIENT_PEER_SERVER_OWNER {
                Ok(ClientPeer::ServerOwner)
            } else {
                Ok(ClientPeer::Unknown)
            }
        }
        CLIENT_PEER_CREDENTIALS => {
            let gid = abi::decode_optional_u32(
                raw.has_peer_gid,
                raw.peer_gid,
                "has_peer_gid",
                "peer_gid",
            )?;
            let user = if abi::decode_bool_u32(raw.has_peer_user, "has_peer_user")? {
                // SAFETY: checks null, limit, wrap, and disjointness from `engine_range`; caller
                // guarantees live initialized bytes during `'call`.
                let bytes = unsafe {
                    optional_bytes(
                        raw.peer_user.data,
                        raw.peer_user.len,
                        "peer_user",
                        ACCOUNT_NAME_BYTES_MAX,
                        engine_range,
                    )
                }?;
                Some(bytes)
            } else {
                if !raw.peer_user.data.is_null() || raw.peer_user.len != 0 {
                    return Err(Failure::argument(
                        "peer_user must be NULL/0 when has_peer_user is 0".to_owned(),
                    ));
                }
                None
            };
            Ok(ClientPeer::Credentials {
                uid: raw.peer_uid,
                gid,
                user,
            })
        }
        other => Err(Failure::argument(format!(
            "invalid client peer kind {other}"
        ))),
    }
}

/// Validate and decode a [`MuxClientConnect`] input.
///
/// # Safety
///
/// `spec` must point to one live, aligned, initialized `MuxClientConnect`
/// whose `name`, `tty`, and (when
/// `peer_kind == MUX_CLIENT_PEER_CREDENTIALS && has_peer_user == 1`)
/// `peer_user` slices lie in live allocations readable during `'call`, none
/// overlapping `engine_range`.
pub(crate) unsafe fn decode_client_connect<'call>(
    spec: *const MuxClientConnect,
    engine_range: ByteRange,
) -> Result<DecodedClientConnect<'call>, Failure> {
    let range = validate_typed(spec, "spec")?;
    reject_engine_overlap(range, "spec", engine_range)?;
    // SAFETY: checked non-null, aligned for `MuxClientConnect`, non-wrapping, and address-disjoint
    // from `engine_range`; caller guarantees one live initialized `MuxClientConnect` during `'call`.
    let raw = unsafe { &*spec };
    if raw.pad != 0 {
        return Err(Failure::argument("client connect pad must be 0".to_owned()));
    }
    let kind = abi::decode_client_kind(raw.kind)?;
    let session =
        abi::decode_optional_u32(raw.has_session, raw.session_id, "has_session", "session_id")?
            .map(SessionId::new);
    let features = abi::decode_terminal_features(raw.features)?;
    // SAFETY: caller guarantees `raw.peer_user` slice (when present) is live and disjoint.
    let peer = unsafe { decode_client_peer(raw, engine_range) }?;
    // SAFETY: checks null, limit, wrap, and disjointness from `engine_range`; caller guarantees
    // live initialized bytes during `'call`.
    let name = unsafe {
        optional_bytes(
            raw.name.data,
            raw.name.len,
            "client name",
            NAME_BYTES_MAX,
            engine_range,
        )
    }?;
    // SAFETY: checks null, limit, wrap, and disjointness from `engine_range`; caller guarantees
    // live initialized bytes during `'call`.
    let tty = unsafe {
        optional_bytes(
            raw.tty.data,
            raw.tty.len,
            "client tty",
            NAME_BYTES_MAX,
            engine_range,
        )
    }?;
    Ok(DecodedClientConnect {
        name,
        tty,
        kind,
        session,
        width: raw.width,
        height: raw.height,
        features,
        peer,
    })
}

/// Validate and decode a [`MuxPopupFact`] input.
///
/// # Safety
///
/// `fact` must point to one live, aligned, initialized `MuxPopupFact`
/// unmodified during the call and disjoint from `engine_range`.
pub(crate) unsafe fn decode_popup_fact(
    fact: *const MuxPopupFact,
    engine_range: ByteRange,
) -> Result<PopupFact, Failure> {
    let range = validate_typed(fact, "fact")?;
    reject_engine_overlap(range, "fact", engine_range)?;
    // SAFETY: checked non-null, aligned for `MuxPopupFact`, non-wrapping, and address-disjoint
    // from `engine_range`; caller guarantees one live initialized `MuxPopupFact` during the call.
    let raw = unsafe { &*fact };
    match raw.kind {
        POPUP_FACT_KEY_MODES => {
            if raw.mouse_modes != 0 {
                return Err(Failure::argument(
                    "popup fact mouse_modes must be 0 for key_modes fact".to_owned(),
                ));
            }
            Ok(PopupFact::KeyModes(abi::decode_pane_key_modes(
                &raw.key_modes,
            )?))
        }
        POPUP_FACT_MOUSE_MODES => {
            abi::assert_zero_key_modes(&raw.key_modes)?;
            Ok(PopupFact::MouseModes(abi::decode_pane_mouse_modes(
                raw.mouse_modes,
            )?))
        }
        other => Err(Failure::argument(format!(
            "invalid popup fact kind {other}"
        ))),
    }
}

/// Validate and decode a [`MuxMouseEvent`] input.
///
/// # Safety
///
/// `event` must point to one live, aligned, initialized `MuxMouseEvent`
/// unmodified during the call and disjoint from `engine_range`.
pub(crate) unsafe fn decode_mouse_event(
    event: *const MuxMouseEvent,
    engine_range: ByteRange,
) -> Result<RawMouseEvent, Failure> {
    let range = validate_typed(event, "event")?;
    reject_engine_overlap(range, "event", engine_range)?;
    // SAFETY: checked non-null, aligned for `MuxMouseEvent`, non-wrapping, and address-disjoint
    // from `engine_range`; caller guarantees one live initialized `MuxMouseEvent` during the call.
    let raw = unsafe { &*event };
    abi::decode_mouse_event(raw)
}

/// Validate and decode a [`MuxPaneShellMark`] input.
///
/// # Safety
///
/// `mark` must point to one live, aligned, initialized `MuxPaneShellMark`
/// unmodified during the call and disjoint from `engine_range`.
pub(crate) unsafe fn decode_pane_shell_mark(
    mark: *const MuxPaneShellMark,
    engine_range: ByteRange,
) -> Result<PaneShellMark, Failure> {
    let range = validate_typed(mark, "mark")?;
    reject_engine_overlap(range, "mark", engine_range)?;
    // SAFETY: checked non-null, aligned for `MuxPaneShellMark`, non-wrapping, and address-disjoint
    // from `engine_range`; caller guarantees one live initialized `MuxPaneShellMark` during the
    // call.
    let raw = unsafe { &*mark };
    abi::decode_pane_shell_mark(raw)
}

fn assert_zero_tabs(tabs: *const u32, tabs_count: usize) -> Result<(), Failure> {
    if !tabs.is_null() || tabs_count != 0 {
        return Err(Failure::argument(
            "pane fact tabs must be zero (tabs == NULL and tabs_count == 0) when unused".to_owned(),
        ));
    }
    Ok(())
}

/// Validate and decode a [`MuxPaneFact`] input.
///
/// # Safety
///
/// `fact` must point to one live, aligned, initialized `MuxPaneFact` whose
/// nested `bytes` or `tabs` (when active) lie in one live allocation readable
/// during `'call`, none overlapping `engine_range`.
pub(crate) unsafe fn decode_pane_fact<'call>(
    fact: *const MuxPaneFact,
    engine_range: ByteRange,
) -> Result<PaneFact<'call>, Failure> {
    let range = validate_typed(fact, "fact")?;
    reject_engine_overlap(range, "fact", engine_range)?;
    // SAFETY: checked non-null, aligned for `MuxPaneFact`, non-wrapping, and address-disjoint from
    // `engine_range`; caller guarantees one live initialized `MuxPaneFact` during `'call`.
    let raw = unsafe { &*fact };
    match raw.kind {
        PANE_FACT_TITLE
        | PANE_FACT_WORKING_DIRECTORY
        | PANE_FACT_CURRENT_COMMAND
        | PANE_FACT_PATH
        | PANE_FACT_TTY
        | PANE_FACT_SEARCH_STRING => {
            if raw.value != 0 {
                return Err(Failure::argument(
                    "pane fact value must be 0 for byte facts".to_owned(),
                ));
            }
            assert_zero_tabs(raw.tabs, raw.tabs_count)?;
            assert_zero_value_fact_structs(raw)?;
            // SAFETY: checks null, limit, wrap, and disjointness from `engine_range`; caller
            // guarantees live initialized bytes during `'call`.
            let bytes = unsafe {
                optional_bytes(
                    raw.bytes.data,
                    raw.bytes.len,
                    "pane fact",
                    PANE_FACT_BYTES_MAX,
                    engine_range,
                )
            }?;
            match raw.kind {
                PANE_FACT_TITLE => Ok(PaneFact::Title(bytes)),
                PANE_FACT_WORKING_DIRECTORY => Ok(PaneFact::WorkingDirectory(bytes)),
                PANE_FACT_CURRENT_COMMAND => Ok(PaneFact::CurrentCommand(bytes)),
                PANE_FACT_PATH => Ok(PaneFact::Path(bytes)),
                PANE_FACT_TTY => Ok(PaneFact::Tty(bytes)),
                PANE_FACT_SEARCH_STRING => Ok(PaneFact::SearchString(bytes)),
                _ => unreachable!("matched byte pane fact kind"),
            }
        }
        PANE_FACT_CURSOR_CHARACTER => {
            assert_zero_tabs(raw.tabs, raw.tabs_count)?;
            assert_zero_value_fact_structs(raw)?;
            // SAFETY: checks bool flag, null, limit, wrap, and disjointness from `engine_range`;
            // caller guarantees live initialized bytes when `raw.value == 1`.
            let ch = unsafe {
                decode_optional_bytes(
                    raw.value,
                    raw.bytes,
                    "cursor_character present",
                    "pane fact bytes",
                    CURSOR_CHARACTER_BYTES_MAX,
                    engine_range,
                )
            }?;
            Ok(PaneFact::CursorCharacter(ch))
        }
        PANE_FACT_TABS => {
            assert_zero_fact_value(raw.value, "tabs")?;
            assert_zero_bytes(raw.bytes, "pane fact bytes")?;
            assert_zero_value_fact_structs(raw)?;
            // SAFETY: checks count limit, alignment, non-wrapping arithmetic, and disjointness
            // from `engine_range`; caller guarantees live initialized `u32` stops during `'call`.
            let stops = unsafe { decode_u32_slice(raw.tabs, raw.tabs_count, engine_range) }?;
            Ok(PaneFact::Tabs(stops))
        }
        _ => decode_non_byte_pane_fact(raw),
    }
}

/// Validate and borrow a bounded `u32` slice disjoint from `engine_range`.
///
/// # Safety
///
/// `data` must be null (when `count == 0`) or point to `count` aligned,
/// initialized `u32` values in one live allocation readable during `'call` and
/// disjoint from `engine_range`.
unsafe fn decode_u32_slice<'call>(
    data: *const u32,
    count: usize,
    engine_range: ByteRange,
) -> Result<&'call [u32], Failure> {
    if count > PANE_TABS_MAX {
        return Err(Failure::too_large(format!(
            "pane tabs has {count} entries, over the {PANE_TABS_MAX} limit"
        )));
    }
    if count == 0 {
        if !data.is_null() && !data.is_aligned() {
            return Err(Failure::argument("pane tabs is not aligned".to_owned()));
        }
        return Ok(&[]);
    }
    if data.is_null() {
        return Err(Failure::null("pane tabs"));
    }
    if !data.is_aligned() {
        return Err(Failure::argument("pane tabs is not aligned".to_owned()));
    }
    let byte_len = count
        .checked_mul(size_of::<u32>())
        .expect("tab count bounded by PANE_TABS_MAX");
    let range = ByteRange::from_raw(data.addr(), byte_len, "pane tabs")?;
    reject_engine_overlap(range, "pane tabs", engine_range)?;
    // SAFETY: checked non-null, aligned for `u32`, `byte_len <= isize::MAX`, non-wrapping, and
    // address-disjoint from `engine_range`; caller guarantees live initialized `u32` entries.
    Ok(unsafe { slice::from_raw_parts(data, count) })
}

fn assert_zero_value_fact_structs(raw: &MuxPaneFact) -> Result<(), Failure> {
    abi::assert_zero_key_modes(&raw.key_modes)?;
    abi::assert_zero_cursor(&raw.cursor)?;
    abi::assert_zero_history(&raw.history)?;
    abi::assert_zero_progress_bar(raw.progress_bar)?;
    abi::assert_zero_colours(raw.colours)?;
    abi::assert_zero_scroll_region(raw.scroll_region)?;
    abi::assert_zero_output(raw.output)
}

fn assert_zero_fact_value(value: u32, label: &str) -> Result<(), Failure> {
    if value != 0 {
        return Err(Failure::argument(format!(
            "pane fact value must be 0 for {label} fact"
        )));
    }
    Ok(())
}

fn assert_zero_struct_fact_fields_except(raw: &MuxPaneFact, active: u32) -> Result<(), Failure> {
    if active != PANE_FACT_KEY_MODES {
        abi::assert_zero_key_modes(&raw.key_modes)?;
    }
    if active != PANE_FACT_CURSOR {
        abi::assert_zero_cursor(&raw.cursor)?;
    }
    if active != PANE_FACT_HISTORY {
        abi::assert_zero_history(&raw.history)?;
    }
    if active != PANE_FACT_PROGRESS_BAR {
        abi::assert_zero_progress_bar(raw.progress_bar)?;
    }
    if active != PANE_FACT_COLOURS {
        abi::assert_zero_colours(raw.colours)?;
    }
    if active != PANE_FACT_SCROLL_REGION {
        abi::assert_zero_scroll_region(raw.scroll_region)?;
    }
    if active != PANE_FACT_OUTPUT {
        abi::assert_zero_output(raw.output)?;
    }
    Ok(())
}

fn decode_non_byte_pane_fact<'call>(raw: &MuxPaneFact) -> Result<PaneFact<'call>, Failure> {
    assert_zero_bytes(raw.bytes, "pane fact bytes")?;
    assert_zero_tabs(raw.tabs, raw.tabs_count)?;
    match raw.kind {
        PANE_FACT_CURRENT_PID => {
            assert_zero_value_fact_structs(raw)?;
            Ok(PaneFact::CurrentPid(raw.value))
        }
        PANE_FACT_ALTERNATE_SCREEN => {
            assert_zero_value_fact_structs(raw)?;
            Ok(PaneFact::AlternateScreen(abi::decode_alternate_screen(
                raw.value,
            )?))
        }
        PANE_FACT_KEY_MODES => {
            assert_zero_fact_value(raw.value, "key modes")?;
            assert_zero_struct_fact_fields_except(raw, PANE_FACT_KEY_MODES)?;
            Ok(PaneFact::KeyModes(abi::decode_pane_key_modes(
                &raw.key_modes,
            )?))
        }
        PANE_FACT_MOUSE_MODES => {
            assert_zero_value_fact_structs(raw)?;
            Ok(PaneFact::MouseModes(abi::decode_pane_mouse_modes(
                raw.value,
            )?))
        }
        PANE_FACT_CURSOR => {
            assert_zero_fact_value(raw.value, "cursor")?;
            assert_zero_struct_fact_fields_except(raw, PANE_FACT_CURSOR)?;
            Ok(PaneFact::Cursor(abi::decode_pane_cursor(&raw.cursor)?))
        }
        PANE_FACT_HISTORY => {
            assert_zero_fact_value(raw.value, "history")?;
            assert_zero_struct_fact_fields_except(raw, PANE_FACT_HISTORY)?;
            Ok(PaneFact::History(abi::decode_pane_history(&raw.history)?))
        }
        PANE_FACT_TERMINAL_MODES => {
            assert_zero_value_fact_structs(raw)?;
            Ok(PaneFact::TerminalModes(abi::decode_pane_terminal_modes(
                raw.value,
            )?))
        }
        PANE_FACT_PROGRESS_BAR => {
            assert_zero_fact_value(raw.value, "progress bar")?;
            assert_zero_struct_fact_fields_except(raw, PANE_FACT_PROGRESS_BAR)?;
            Ok(PaneFact::ProgressBar(abi::decode_pane_progress_bar(
                raw.progress_bar,
            )?))
        }
        PANE_FACT_COLOURS => {
            assert_zero_fact_value(raw.value, "colours")?;
            assert_zero_struct_fact_fields_except(raw, PANE_FACT_COLOURS)?;
            Ok(PaneFact::Colours(abi::decode_pane_colours(raw.colours)))
        }
        PANE_FACT_SCROLL_REGION => {
            assert_zero_fact_value(raw.value, "scroll region")?;
            assert_zero_struct_fact_fields_except(raw, PANE_FACT_SCROLL_REGION)?;
            Ok(PaneFact::ScrollRegion(abi::decode_pane_scroll_region(
                raw.scroll_region,
            )))
        }
        PANE_FACT_OUTPUT => {
            assert_zero_fact_value(raw.value, "output")?;
            assert_zero_struct_fact_fields_except(raw, PANE_FACT_OUTPUT)?;
            Ok(PaneFact::Output(abi::decode_pane_output(raw.output)?))
        }
        other => Err(Failure::argument(format!("invalid pane fact kind {other}"))),
    }
}

/// Validate and decode a search query from [`MuxPaneFactQuery`].
///
/// # Safety
///
/// `raw` must point to an initialized `MuxPaneFactQuery` whose `pattern` slice
/// lies in one live allocation readable during `'call`, disjoint from
/// `engine_range` and `extra_disjoint`.
unsafe fn decode_pane_search_query<'call>(
    pane: PaneId,
    raw: &MuxPaneFactQuery,
    engine_range: ByteRange,
    extra_disjoint: &[(ByteRange, &'static str)],
) -> Result<PaneFactQueryRef<'call>, Failure> {
    if raw.param2 != 0 {
        return Err(Failure::argument(
            "pane search query param2 must be 0".to_owned(),
        ));
    }
    let matching = match raw.param0 {
        SEARCH_MATCH_GLOB => PaneSearchMatch::Glob,
        SEARCH_MATCH_REGEX => PaneSearchMatch::Regex,
        other => {
            return Err(Failure::argument(format!(
                "invalid pane search match kind {other}"
            )));
        }
    };
    let case = match raw.param1 {
        SEARCH_CASE_SENSITIVE => PaneSearchCase::Sensitive,
        SEARCH_CASE_INSENSITIVE => PaneSearchCase::Insensitive,
        other => {
            return Err(Failure::argument(format!(
                "invalid pane search case mode {other}"
            )));
        }
    };
    let pat_range = validate_bytes_in(
        raw.pattern.data,
        raw.pattern.len,
        PANE_SEARCH_PATTERN_BYTES_MAX,
        "query.pattern",
    )?;
    reject_engine_overlap(pat_range, "query.pattern", engine_range)?;
    for &(other_range, other_name) in extra_disjoint {
        reject_overlap(pat_range, "query.pattern", other_range, other_name)?;
    }
    // SAFETY: checked non-null (when len > 0), length limit, non-wrapping arithmetic, and
    // disjointness from `engine_range` and all outputs; caller guarantees live bytes.
    let pattern = unsafe {
        optional_bytes(
            raw.pattern.data,
            raw.pattern.len,
            "query.pattern",
            PANE_SEARCH_PATTERN_BYTES_MAX,
            engine_range,
        )
    }?;
    Ok(PaneFactQueryRef {
        pane,
        kind: PaneFactQueryKindRef::PaneSearch {
            pattern,
            matching,
            case,
        },
    })
}

fn decode_mouse_fact_query<'call>(
    pane: PaneId,
    raw: &MuxPaneFactQuery,
) -> Result<PaneFactQueryRef<'call>, Failure> {
    let screen = match raw.param0 {
        MOUSE_FACT_SCREEN_MAIN => MouseFactScreen::Main,
        MOUSE_FACT_SCREEN_MODE => MouseFactScreen::Mode,
        other => {
            return Err(Failure::argument(format!(
                "invalid mouse fact screen {other}"
            )));
        }
    };
    let kind = match raw.kind {
        FACT_QUERY_MOUSE_WORD => PaneFactQueryKindRef::MouseWord {
            x: raw.param1,
            y: raw.param2,
            screen,
        },
        FACT_QUERY_MOUSE_LINE => {
            if raw.param1 != 0 {
                return Err(Failure::argument(
                    "mouse_line query param1 must be 0".to_owned(),
                ));
            }
            PaneFactQueryKindRef::MouseLine {
                y: raw.param2,
                screen,
            }
        }
        FACT_QUERY_MOUSE_HYPERLINK => PaneFactQueryKindRef::MouseHyperlink {
            x: raw.param1,
            y: raw.param2,
            screen,
        },
        _ => unreachable!("matched mouse fact query kind"),
    };
    Ok(PaneFactQueryRef { pane, kind })
}

/// Validate and decode a [`MuxPaneFactQuery`].
///
/// # Safety
///
/// `raw` must point to an initialized `MuxPaneFactQuery` whose `pattern` slice
/// (when active) lies in one live allocation readable during `'call`, disjoint
/// from `engine_range` and `extra_disjoint`.
unsafe fn decode_pane_fact_query<'call>(
    raw: &MuxPaneFactQuery,
    engine_range: ByteRange,
    extra_disjoint: &[(ByteRange, &'static str)],
) -> Result<PaneFactQueryRef<'call>, Failure> {
    if raw.pad != 0 {
        return Err(Failure::argument(
            "pane fact query pad must be 0".to_owned(),
        ));
    }
    let pane = PaneId::new(raw.pane_id);
    if raw.kind == FACT_QUERY_PANE_SEARCH {
        // SAFETY: forwarded from `decode_pane_fact_query` preconditions.
        return unsafe { decode_pane_search_query(pane, raw, engine_range, extra_disjoint) };
    }
    assert_zero_bytes(raw.pattern, "query.pattern")?;
    match raw.kind {
        FACT_QUERY_HISTORY_ALL_BYTES => {
            if raw.param0 != 0 || raw.param1 != 0 || raw.param2 != 0 {
                return Err(Failure::argument(
                    "history_all_bytes query params must be 0".to_owned(),
                ));
            }
            Ok(PaneFactQueryRef {
                pane,
                kind: PaneFactQueryKindRef::HistoryAllBytes,
            })
        }
        FACT_QUERY_MOUSE_WORD | FACT_QUERY_MOUSE_LINE | FACT_QUERY_MOUSE_HYPERLINK => {
            decode_mouse_fact_query(pane, raw)
        }
        other => Err(Failure::argument(format!(
            "invalid pane fact query kind {other}"
        ))),
    }
}

/// Validate and decode the answer payload of a [`MuxPaneFactAnswer`].
///
/// # Safety
///
/// `raw` must point to an initialized `MuxPaneFactAnswer` whose `bytes` slice
/// (when active) lies in one live allocation readable during `'call`, disjoint
/// from `engine_range` and `extra_disjoint`.
unsafe fn decode_pane_fact_answer_value<'call>(
    raw: &MuxPaneFactAnswer,
    total_bytes: &mut usize,
    engine_range: ByteRange,
    extra_disjoint: &[(ByteRange, &'static str)],
) -> Result<PaneFactAnswerValue<'call>, Failure> {
    match raw.value_kind {
        FACT_ANSWER_MISSING => {
            if raw.has_matched_row != 0 || raw.matched_row != 0 {
                return Err(Failure::argument(
                    "missing fact answer matched_row fields must be 0".to_owned(),
                ));
            }
            assert_zero_bytes(raw.bytes, "answer.bytes")?;
            Ok(PaneFactAnswerValue::Missing)
        }
        FACT_ANSWER_BYTES => {
            if raw.has_matched_row != 0 || raw.matched_row != 0 {
                return Err(Failure::argument(
                    "bytes fact answer matched_row fields must be 0".to_owned(),
                ));
            }
            let bytes_range = validate_bytes_in(
                raw.bytes.data,
                raw.bytes.len,
                PANE_FACTS_TOTAL_BYTES_MAX,
                "answer.bytes",
            )?;
            reject_engine_overlap(bytes_range, "answer.bytes", engine_range)?;
            for &(other_range, other_name) in extra_disjoint {
                reject_overlap(bytes_range, "answer.bytes", other_range, other_name)?;
            }
            // SAFETY: checked non-null (when len > 0), length limit, non-wrapping, and
            // disjointness from `engine_range` and all outputs; caller guarantees live bytes.
            let slice = unsafe {
                optional_bytes(
                    raw.bytes.data,
                    raw.bytes.len,
                    "answer.bytes",
                    PANE_FACTS_TOTAL_BYTES_MAX,
                    engine_range,
                )
            }?;
            *total_bytes = total_bytes.saturating_add(slice.len());
            Ok(PaneFactAnswerValue::Bytes(slice))
        }
        FACT_ANSWER_SEARCH => {
            assert_zero_bytes(raw.bytes, "answer.bytes")?;
            let matched_row = abi::decode_optional_u32(
                raw.has_matched_row,
                raw.matched_row,
                "has_matched_row",
                "matched_row",
            )?;
            Ok(PaneFactAnswerValue::Search { matched_row })
        }
        other => Err(Failure::argument(format!(
            "invalid pane fact answer value_kind {other}"
        ))),
    }
}

const FACT_ANSWER_WORDS: usize =
    (size_of::<PaneFactAnswer<'static>>() / size_of::<usize>()) * PANE_FACT_CACHE_MAX;

const _: () = assert!(align_of::<PaneFactAnswer<'static>>() <= align_of::<usize>());
const _: () = assert!(size_of::<PaneFactAnswer<'static>>().is_multiple_of(size_of::<usize>()));
const _: () = assert!(!std::mem::needs_drop::<PaneFactAnswer<'static>>());

pub(crate) struct FactAnswerScratch {
    words: Option<Box<[MaybeUninit<usize>]>>,
}

impl FactAnswerScratch {
    pub(crate) const fn new() -> Self {
        Self { words: None }
    }

    fn as_uninit_slice_mut<'call, 'buf>(
        &'buf mut self,
    ) -> &'buf mut [MaybeUninit<PaneFactAnswer<'call>>] {
        let words = self.words.get_or_insert_with(|| {
            vec![MaybeUninit::uninit(); FACT_ANSWER_WORDS].into_boxed_slice()
        });
        // SAFETY: `words` holds `FACT_ANSWER_WORDS` `MaybeUninit<usize>` elements, which has the
        // exact size and sufficient alignment for `PANE_FACT_CACHE_MAX` elements of
        // `MaybeUninit<PaneFactAnswer<'call>>` (checked by compile-time assertions above).
        // `PaneFactAnswer` needs no drop, so treating the storage as uninitialized on each call
        // retains no `'call` reference past `'buf`.
        unsafe {
            slice::from_raw_parts_mut(
                words
                    .as_mut_ptr()
                    .cast::<MaybeUninit<PaneFactAnswer<'call>>>(),
                PANE_FACT_CACHE_MAX,
            )
        }
    }
}

/// Validate and decode an array of [`MuxPaneFactAnswer`] entries into a `Vec`.
///
/// # Safety
///
/// `answers` must be null (when `count == 0`) or point to `count` aligned,
/// initialized `MuxPaneFactAnswer` entries in one live allocation whose nested
/// slices lie in live allocations readable during `'call`, none overlapping
/// `engine_range` or `extra_disjoint`.
pub(crate) unsafe fn decode_pane_fact_answers<'call>(
    answers: *const MuxPaneFactAnswer,
    count: usize,
    engine_range: ByteRange,
    extra_disjoint: &[(ByteRange, &'static str)],
) -> Result<Vec<PaneFactAnswer<'call>>, Failure> {
    if count > PANE_FACT_CACHE_MAX {
        return Err(Failure::too_large(format!(
            "pane fact answers has {count} entries, over the {PANE_FACT_CACHE_MAX} limit"
        )));
    }
    let mut decoded = Vec::with_capacity(count);
    // SAFETY: caller upholds the same pointer, alignment, and lifetime contract for `answers`, and
    // `decoded.spare_capacity_mut()` has length at least `count`.
    let written = unsafe {
        decode_pane_fact_answers_into(
            answers,
            count,
            engine_range,
            extra_disjoint,
            decoded.spare_capacity_mut(),
        )
    }?
    .len();
    // SAFETY: `decode_pane_fact_answers_into` initialized the first `written` slots of `decoded`.
    unsafe { decoded.set_len(written) };
    Ok(decoded)
}

/// Validate and decode [`MuxPaneFactAnswer`] entries into `scratch`.
///
/// # Safety
///
/// `answers` must be null (when `count == 0`) or point to `count` aligned,
/// initialized `MuxPaneFactAnswer` entries in one live allocation whose nested
/// slices lie in live allocations readable during `'call`, none overlapping
/// `engine_range` or `extra_disjoint`.
pub(crate) unsafe fn decode_pane_fact_answers_into<'call, 'buf>(
    answers: *const MuxPaneFactAnswer,
    count: usize,
    engine_range: ByteRange,
    extra_disjoint: &[(ByteRange, &'static str)],
    storage: &'buf mut [MaybeUninit<PaneFactAnswer<'call>>],
) -> Result<&'buf [PaneFactAnswer<'call>], Failure> {
    if count > PANE_FACT_CACHE_MAX {
        return Err(Failure::too_large(format!(
            "pane fact answers has {count} entries, over the {PANE_FACT_CACHE_MAX} limit"
        )));
    }
    if count == 0 {
        if !answers.is_null() && !answers.is_aligned() {
            return Err(Failure::argument("answers is not aligned".to_owned()));
        }
        return Ok(&[]);
    }
    assert!(
        storage.len() >= count,
        "fact answer storage {} smaller than count {count}",
        storage.len()
    );
    if answers.is_null() {
        return Err(Failure::null("answers"));
    }
    if !answers.is_aligned() {
        return Err(Failure::argument("answers is not aligned".to_owned()));
    }
    let table_bytes = count
        .checked_mul(size_of::<MuxPaneFactAnswer>())
        .expect("answer count bounded by PANE_FACT_CACHE_MAX");
    let table_range = ByteRange::from_raw(answers.addr(), table_bytes, "answers")?;
    reject_engine_overlap(table_range, "answers", engine_range)?;
    for &(other_range, other_name) in extra_disjoint {
        reject_overlap(table_range, "answers", other_range, other_name)?;
    }
    // SAFETY: checked non-null, aligned for `MuxPaneFactAnswer`, bounded, non-wrapping, and
    // address-disjoint from `engine_range` and all outputs; caller guarantees live entries.
    let raw_answers = unsafe { slice::from_raw_parts(answers, count) };
    let mut total_bytes = 0_usize;
    for (idx, raw) in raw_answers.iter().enumerate() {
        if raw.pad != 0 {
            return Err(Failure::argument(
                "pane fact answer pad must be 0".to_owned(),
            ));
        }
        // SAFETY: `raw` is a live initialized entry; `decode_pane_fact_query` validates nested
        // pattern pointer/bounds/disjointness.
        let query = unsafe { decode_pane_fact_query(&raw.query, engine_range, extra_disjoint) }?;
        let query_bytes = match query.kind {
            PaneFactQueryKindRef::PaneSearch { pattern, .. } => pattern.len(),
            PaneFactQueryKindRef::HistoryAllBytes
            | PaneFactQueryKindRef::MouseWord { .. }
            | PaneFactQueryKindRef::MouseLine { .. }
            | PaneFactQueryKindRef::MouseHyperlink { .. } => 0,
        };
        total_bytes = total_bytes.saturating_add(query_bytes);
        // SAFETY: `raw` is a live initialized entry; `decode_pane_fact_answer_value` validates
        // nested bytes pointer/bounds/disjointness.
        let value = unsafe {
            decode_pane_fact_answer_value(raw, &mut total_bytes, engine_range, extra_disjoint)
        }?;
        storage[idx].write(PaneFactAnswer { query, value });
    }
    if total_bytes > PANE_FACTS_TOTAL_BYTES_MAX {
        return Err(Failure::too_large(format!(
            "pane fact answers total {total_bytes} bytes, over the {PANE_FACTS_TOTAL_BYTES_MAX} limit"
        )));
    }
    // SAFETY: `storage[0..count]` were all initialized in the loop above and `count <= storage.len()`.
    Ok(unsafe { slice::from_raw_parts(storage.as_ptr().cast::<PaneFactAnswer<'call>>(), count) })
}

/// Validate and decode an array of [`MuxAccountNameAnswer`] entries.
///
/// # Safety
///
/// `names` must be null (when `count == 0`) or point to `count` aligned,
/// initialized `MuxAccountNameAnswer` entries in one live allocation whose
/// nested `name` slices (when `found == 1`) lie in live allocations readable
/// during `'call`, none overlapping `engine_range`.
pub(crate) unsafe fn decode_account_name_answers<'call>(
    names: *const MuxAccountNameAnswer,
    count: usize,
    engine_range: ByteRange,
) -> Result<Vec<Option<&'call [u8]>>, Failure> {
    if count > SERVER_ACL_ENTRIES_MAX {
        return Err(Failure::too_large(format!(
            "account name answers has {count} entries, over the {SERVER_ACL_ENTRIES_MAX} limit"
        )));
    }
    if count == 0 {
        if !names.is_null() && !names.is_aligned() {
            return Err(Failure::argument("names is not aligned".to_owned()));
        }
        return Ok(Vec::new());
    }
    if names.is_null() {
        return Err(Failure::null("names"));
    }
    if !names.is_aligned() {
        return Err(Failure::argument("names is not aligned".to_owned()));
    }
    let table_bytes = count
        .checked_mul(size_of::<MuxAccountNameAnswer>())
        .expect("answer count bounded by SERVER_ACL_ENTRIES_MAX");
    let table_range = ByteRange::from_raw(names.addr(), table_bytes, "names")?;
    reject_engine_overlap(table_range, "names", engine_range)?;
    // SAFETY: checked non-null, aligned for `MuxAccountNameAnswer`, bounded, non-wrapping, and
    // address-disjoint from `engine_range`; caller guarantees live initialized entries.
    let raw_entries = unsafe { slice::from_raw_parts(names, count) };
    let mut decoded = Vec::with_capacity(count);
    for raw in raw_entries {
        if raw.pad != 0 {
            return Err(Failure::argument(
                "account name answer pad must be 0".to_owned(),
            ));
        }
        if abi::decode_bool_u32(raw.found, "found")? {
            // SAFETY: checks null, limit, wrap, and disjointness from `engine_range`; caller
            // guarantees live initialized bytes during `'call`.
            let slice = unsafe {
                optional_bytes(
                    raw.name.data,
                    raw.name.len,
                    "name",
                    ACCOUNT_NAME_BYTES_MAX,
                    engine_range,
                )
            }?;
            decoded.push(Some(slice));
        } else {
            if !raw.name.data.is_null() || raw.name.len != 0 {
                return Err(Failure::argument(
                    "name must be NULL/0 when found is 0".to_owned(),
                ));
            }
            decoded.push(None);
        }
    }
    Ok(decoded)
}

pub(crate) struct DecodedCopyDone<'call> {
    pub(crate) exited: bool,
    pub(crate) copied: Option<&'call [u8]>,
    pub(crate) pipe_command: Option<&'call [u8]>,
}

/// Validate and decode a [`MuxCopyDone`] completion payload.
///
/// # Safety
///
/// `done` must point to one live, aligned, initialized `MuxCopyDone` whose
/// nested slices lie in live allocations readable during `'call`, none
/// overlapping `engine_range`.
pub(crate) unsafe fn decode_copy_done<'call>(
    done: *const MuxCopyDone,
    engine_range: ByteRange,
) -> Result<DecodedCopyDone<'call>, Failure> {
    let range = validate_typed(done, "done")?;
    reject_engine_overlap(range, "done", engine_range)?;
    // SAFETY: checked non-null, aligned for `MuxCopyDone`, non-wrapping, and address-disjoint from
    // `engine_range`; caller guarantees one live initialized `MuxCopyDone` during `'call`.
    let raw = unsafe { &*done };
    if raw.pad != 0 {
        return Err(Failure::argument("copy done pad must be 0".to_owned()));
    }
    let exited = abi::decode_bool_u32(raw.exited, "exited")?;
    // SAFETY: checks null, limit, wrap, and disjointness from `engine_range`; caller guarantees
    // live initialized bytes when `has_copied == 1`.
    let copied = unsafe {
        decode_optional_bytes(
            raw.has_copied,
            raw.copied,
            "has_copied",
            "copied",
            COMPLETION_BYTES_MAX,
            engine_range,
        )
    }?;
    // SAFETY: checks null, limit, wrap, and disjointness from `engine_range`; caller guarantees
    // live initialized bytes when `has_pipe_command == 1`.
    let pipe_command = unsafe {
        decode_optional_bytes(
            raw.has_pipe_command,
            raw.pipe_command,
            "has_pipe_command",
            "pipe_command",
            COMPLETION_BYTES_MAX,
            engine_range,
        )
    }?;
    Ok(DecodedCopyDone {
        exited,
        copied,
        pipe_command,
    })
}

/// Validate and borrow a typed output slice and length slot disjoint from
/// `engine_range`.
///
/// # Safety
///
/// `data` must be null (when `cap == 0`) or point to `cap` aligned writable
/// `T` elements in one live allocation, `len` must satisfy [`out`], and
/// neither may overlap each other or `engine_range`.
pub(crate) unsafe fn slice_out_disjoint<'call, T: Copy>(
    data: *mut T,
    cap: usize,
    len: *mut usize,
    data_name: &'static str,
    engine_range: ByteRange,
) -> Result<SliceOut<'call, T>, Failure> {
    if output_overlaps_engine_typed(len.cast_const(), engine_range)
        || output_overlaps_engine_slice(data.cast_const(), cap, engine_range)
    {
        return Err(Failure::silent_argument(
            "output buffer overlaps engine".to_owned(),
        ));
    }
    let len_range = validate_typed(len.cast_const(), "len")?;
    let data_range = validate_slice_out(data, cap, OUTPUT_BYTES_MAX, data_name)?;
    reject_engine_overlap(len_range, "len", engine_range)?;
    reject_engine_overlap(data_range, data_name, engine_range)?;
    reject_overlap(len_range, "len", data_range, data_name)?;
    let room = if cap == 0 {
        &mut []
    } else {
        // SAFETY: checked non-null, aligned for `T`, `cap * size_of::<T>() <= OUTPUT_BYTES_MAX <=
        // isize::MAX`, non-wrapping arithmetic, and address-disjoint from `len` and
        // `engine_range`; the caller guarantees by `multiplexer.h` that `data[0..cap]` lies in one
        // live exclusively writable allocation during `'call`, and `MaybeUninit<T>` accepts any
        // bit pattern.
        unsafe { slice::from_raw_parts_mut(data.cast::<MaybeUninit<T>>(), cap) }
    };
    // SAFETY: checked non-null, aligned for `usize`, non-wrapping, and address-disjoint from
    // `data` and `engine_range`; caller guarantees live exclusive writable `size_t` during `'call`.
    let len_ref = unsafe { out(len, "len") }?;
    Ok(SliceOut { room, len: len_ref })
}

/// Validate and borrow a byte output buffer and length slot disjoint from
/// `engine_range`.
///
/// # Safety
///
/// `data` must be null (when `cap == 0`) or point to `cap` writable bytes in
/// one live allocation, `len` must satisfy [`out`], and neither may overlap
/// each other or `engine_range`.
pub(crate) unsafe fn byte_out_disjoint<'call>(
    data: *mut u8,
    cap: usize,
    len: *mut usize,
    data_name: &'static str,
    engine_range: ByteRange,
) -> Result<ByteOut<'call>, Failure> {
    // SAFETY: forwards byte-slice caller contract to `slice_out_disjoint::<u8>`.
    let slice_out = unsafe { slice_out_disjoint::<u8>(data, cap, len, data_name, engine_range) }?;
    Ok(ByteOut {
        room: slice_out.room,
        len: slice_out.len,
    })
}

/// Validate and borrow a typed output slot, byte buffer and length slot
/// pairwise disjoint from each other and `engine_range`.
///
/// # Safety
///
/// `out_ptr` and `len_ptr` must satisfy [`out`], `data` must be null (when
/// `cap == 0`) or point to `cap` writable bytes in one live allocation, and
/// all three must be pairwise disjoint and disjoint from `engine_range`.
pub(crate) unsafe fn output_and_buffer<'call, T>(
    out_ptr: *mut T,
    data: *mut u8,
    cap: usize,
    len_ptr: *mut usize,
    data_name: &'static str,
    engine_range: ByteRange,
) -> Result<(&'call mut MaybeUninit<T>, ByteOut<'call>), Failure> {
    if output_overlaps_engine_typed(out_ptr.cast_const(), engine_range)
        || output_overlaps_engine_typed(len_ptr.cast_const(), engine_range)
        || output_overlaps_engine_slice(data.cast_const(), cap, engine_range)
    {
        return Err(Failure::silent_argument(
            "output buffer overlaps engine".to_owned(),
        ));
    }
    let out_range = validate_typed(out_ptr.cast_const(), "out")?;
    let len_range = validate_typed(len_ptr.cast_const(), "len")?;
    let data_range = validate_slice_out(data, cap, OUTPUT_BYTES_MAX, data_name)?;
    reject_engine_overlap(out_range, "out", engine_range)?;
    reject_engine_overlap(len_range, "len", engine_range)?;
    reject_engine_overlap(data_range, data_name, engine_range)?;
    reject_overlap(out_range, "out", len_range, "len")?;
    reject_overlap(out_range, "out", data_range, data_name)?;
    reject_overlap(len_range, "len", data_range, data_name)?;
    // SAFETY: checked non-null, aligned for `T`, non-wrapping, and address-disjoint from `data`,
    // `len_ptr`, and `engine_range`; caller guarantees live exclusive writable `T` during `'call`.
    let out_ref = unsafe { out(out_ptr, "out") }?;
    let room = if cap == 0 {
        &mut []
    } else {
        // SAFETY: checked non-null, `cap <= OUTPUT_BYTES_MAX <= isize::MAX`, non-wrapping
        // arithmetic, and address-disjoint from `out_ptr`, `len_ptr`, and `engine_range`; caller
        // guarantees by `multiplexer.h` that `data[0..cap]` lies in one live exclusively writable
        // allocation during `'call`.
        unsafe { slice::from_raw_parts_mut(data.cast::<MaybeUninit<u8>>(), cap) }
    };
    // SAFETY: checked non-null, aligned for `usize`, non-wrapping, and address-disjoint from
    // `out_ptr`, `data`, and `engine_range`; caller guarantees live exclusive writable `size_t`
    // during `'call`.
    let len_ref = unsafe { out(len_ptr, "len") }?;
    Ok((out_ref, ByteOut { room, len: len_ref }))
}

/// Validate and borrow an optional byte slice for [`MuxFormatTarget`].
///
/// # Safety
///
/// When `flag == 1`, `raw` must point to live initialized bytes during `'call`
/// disjoint from `engine_range` and `extra_disjoint`.
unsafe fn decode_optional_target_bytes<'call>(
    flag: u32,
    raw: MuxBytes,
    flag_name: &'static str,
    field_name: &'static str,
    max: usize,
    engine_range: ByteRange,
    extra_disjoint: &[(ByteRange, &'static str)],
) -> Result<Option<&'call [u8]>, Failure> {
    match flag {
        0 => {
            assert_zero_bytes(raw, field_name)?;
            Ok(None)
        }
        1 => {
            let range = validate_bytes_in(raw.data, raw.len, max, field_name)?;
            reject_engine_overlap(range, field_name, engine_range)?;
            for &(other_range, other_name) in extra_disjoint {
                reject_overlap(range, field_name, other_range, other_name)?;
            }
            // SAFETY: checked non-null (when len > 0), length limit, non-wrapping, and
            // disjointness from `engine_range` and all outputs; caller guarantees live bytes.
            Ok(Some(unsafe {
                optional_bytes(raw.data, raw.len, field_name, max, engine_range)
            }?))
        }
        other => Err(Failure::argument(format!(
            "invalid {flag_name} {other}, expected 0 or 1"
        ))),
    }
}

fn decode_optional_key(
    has_key: u32,
    key: u64,
) -> Result<Option<multiplexer_engine::KeyCode>, Failure> {
    match has_key {
        0 => {
            if key != 0 {
                return Err(Failure::argument(
                    "key must be 0 when has_key is 0".to_owned(),
                ));
            }
            Ok(None)
        }
        1 => Ok(Some(multiplexer_engine::KeyCode::from_raw(key))),
        other => Err(Failure::argument(format!(
            "invalid has_key {other}, expected 0 or 1"
        ))),
    }
}

/// Validate and decode a [`MuxFormatTarget`] structure.
///
/// # Safety
///
/// `raw` must point to an initialized `MuxFormatTarget` whose nested `buffer`
/// and `key_table` slices (when present) lie in live allocations readable
/// during `'call`, disjoint from `engine_range` and `extra_disjoint`.
unsafe fn decode_format_target_raw<'call>(
    raw: &MuxFormatTarget,
    engine_range: ByteRange,
    extra_disjoint: &[(ByteRange, &'static str)],
) -> Result<DecodedFormatTarget<'call>, Failure> {
    if raw.pad != 0 {
        return Err(Failure::argument("format target pad must be 0".to_owned()));
    }
    let session =
        abi::decode_optional_u32(raw.has_session, raw.session_id, "has_session", "session_id")?
            .map(SessionId::new);
    let window_index = abi::decode_optional_u32(
        raw.has_window_index,
        raw.window_index,
        "has_window_index",
        "window_index",
    )?;
    let window =
        abi::decode_optional_u32(raw.has_window, raw.window_id, "has_window", "window_id")?
            .map(multiplexer_state::WindowId::new);
    let pane = abi::decode_optional_u32(raw.has_pane, raw.pane_id, "has_pane", "pane_id")?
        .map(PaneId::new);
    let client =
        abi::decode_optional_u32(raw.has_client, raw.client_id, "has_client", "client_id")?
            .map(ClientId::new);
    let line = abi::decode_optional_u32(raw.has_line, raw.line, "has_line", "line")?;
    let key = decode_optional_key(raw.has_key, raw.key)?;
    // SAFETY: `raw.buffer` is validated for bounds and disjointness inside helper.
    let buffer = unsafe {
        decode_optional_target_bytes(
            raw.has_buffer,
            raw.buffer,
            "has_buffer",
            "target.buffer",
            multiplexer_state::buffers::NAME_BYTES_MAX as usize,
            engine_range,
            extra_disjoint,
        )
    }?;
    // SAFETY: `raw.key_table` is validated for bounds and disjointness inside helper.
    let key_table = unsafe {
        decode_optional_target_bytes(
            raw.has_key_table,
            raw.key_table,
            "has_key_table",
            "target.key_table",
            multiplexer_state::keys::TABLE_NAME_BYTES_MAX as usize,
            engine_range,
            extra_disjoint,
        )
    }?;
    Ok(DecodedFormatTarget {
        session,
        window_index,
        window,
        pane,
        client,
        buffer,
        key_table,
        key,
        line,
    })
}

/// Validate and borrow all inputs and outputs of `mux_expand_format`.
///
/// # Safety
///
/// `target` must be null or point to one live, aligned, initialized
/// `MuxFormatTarget`. `format` must be null (when `format_len == 0`) or point
/// to `format_len` initialized bytes in one live allocation. `facts` must be
/// null (when `fact_count == 0`) or point to `fact_count` aligned, initialized
/// `MuxPaneFactAnswer` entries whose nested slices live for `'call`.
/// `out_data` must be null (when `cap == 0`) or point to `cap` writable bytes
/// in one live allocation. `len` must satisfy [`out`]. Outputs must be
/// pairwise disjoint and disjoint from every input and `engine_range`.
#[expect(
    clippy::too_many_arguments,
    reason = "validates all C arguments of mux_expand_format together for overlap checks"
)]
pub(crate) unsafe fn expand_format_args<'call>(
    target: *const MuxFormatTarget,
    format: *const u8,
    format_len: usize,
    facts: *const MuxPaneFactAnswer,
    fact_count: usize,
    out_data: *mut u8,
    cap: usize,
    len: *mut usize,
    engine_range: ByteRange,
) -> Result<
    (
        Option<DecodedFormatTarget<'call>>,
        &'call [u8],
        Vec<PaneFactAnswer<'call>>,
        ByteOut<'call>,
    ),
    Failure,
> {
    if output_overlaps_engine_typed(len.cast_const(), engine_range)
        || output_overlaps_engine_slice(out_data.cast_const(), cap, engine_range)
    {
        return Err(Failure::silent_argument(
            "output buffer overlaps engine".to_owned(),
        ));
    }
    let target_range = if target.is_null() {
        ByteRange::EMPTY
    } else {
        validate_typed(target, "target")?
    };
    let format_range = validate_bytes_in(format, format_len, FORMAT_BYTES_MAX, "format")?;
    let len_range = validate_typed(len.cast_const(), "len")?;
    let out_range = validate_slice_out(out_data, cap, OUTPUT_BYTES_MAX, "out")?;

    reject_engine_overlap(target_range, "target", engine_range)?;
    reject_engine_overlap(format_range, "format", engine_range)?;
    reject_engine_overlap(len_range, "len", engine_range)?;
    reject_engine_overlap(out_range, "out", engine_range)?;
    reject_overlap(out_range, "out", len_range, "len")?;
    reject_overlap(out_range, "out", target_range, "target")?;
    reject_overlap(out_range, "out", format_range, "format")?;
    reject_overlap(len_range, "len", target_range, "target")?;
    reject_overlap(len_range, "len", format_range, "format")?;

    let output_ranges = [(out_range, "out"), (len_range, "len")];
    // SAFETY: `decode_pane_fact_answers` checks null, alignment, bounds, non-wrapping arithmetic,
    // and address-disjointness from `engine_range`, `out`, and `len`; caller guarantees live
    // initialized entries and nested byte slices during `'call`.
    let decoded_facts =
        unsafe { decode_pane_fact_answers(facts, fact_count, engine_range, &output_ranges) }?;

    let decoded_target = if target.is_null() {
        None
    } else {
        // SAFETY: checked non-null, aligned for `MuxFormatTarget`, non-wrapping, and
        // address-disjoint from `out_data`, `len`, and `engine_range`; caller guarantees one live
        // initialized `MuxFormatTarget` unmodified during `'call`.
        let raw_target = unsafe { &*target };
        // SAFETY: `raw_target` is live and initialized; `decode_format_target_raw` validates
        // nested slice bounds and disjointness from `engine_range` and `output_ranges`.
        Some(unsafe { decode_format_target_raw(raw_target, engine_range, &output_ranges) }?)
    };
    let format_slice = if format_len == 0 {
        &[]
    } else {
        // SAFETY: checked non-null, `format_len <= FORMAT_BYTES_MAX <= isize::MAX`, non-wrapping,
        // and address-disjoint from `out_data`, `len`, and `engine_range`; caller guarantees by
        // `multiplexer.h` that `format[0..format_len]` lies in one live allocation of initialized
        // bytes unmodified during `'call`.
        unsafe { slice::from_raw_parts(format, format_len) }
    };
    let room = if cap == 0 {
        &mut []
    } else {
        // SAFETY: checked non-null, `cap <= OUTPUT_BYTES_MAX <= isize::MAX`, non-wrapping
        // arithmetic, and address-disjoint from `target`, `format`, `facts`, `len`, and
        // `engine_range`; caller guarantees by `multiplexer.h` that `out_data[0..cap]` lies in one
        // live exclusively writable allocation during `'call`.
        unsafe { slice::from_raw_parts_mut(out_data.cast::<MaybeUninit<u8>>(), cap) }
    };
    // SAFETY: checked non-null, aligned for `usize`, non-wrapping, and address-disjoint from
    // `target`, `format`, `facts`, `out_data`, and `engine_range`; caller guarantees live
    // exclusive writable `size_t` during `'call`.
    let len_ref = unsafe { out(len, "len") }?;
    Ok((
        decoded_target,
        format_slice,
        decoded_facts,
        ByteOut { room, len: len_ref },
    ))
}

/// Validate and borrow all inputs and outputs for a view build with facts.
///
/// # Safety
///
/// `facts` must be null (when `fact_count == 0`) or point to `fact_count`
/// aligned, initialized `MuxPaneFactAnswer` entries whose nested slices live
/// for `'call`. `out_ptr` and `missing_len` must satisfy [`out`].
/// `missing_out` must be null (when `missing_cap == 0`) or point to
/// `missing_cap` writable bytes in one live allocation. Outputs must be
/// pairwise disjoint and disjoint from all inputs and `engine_range`.
pub(crate) unsafe fn build_view_with_facts_args<'call, 'buf, T>(
    facts: *const MuxPaneFactAnswer,
    fact_count: usize,
    out_ptr: *mut T,
    missing_out: *mut u8,
    missing_cap: usize,
    missing_len: *mut usize,
    engine_range: ByteRange,
    fact_storage: &'buf mut FactAnswerScratch,
) -> Result<
    (
        &'buf [PaneFactAnswer<'call>],
        &'call mut MaybeUninit<T>,
        ByteOut<'call>,
    ),
    Failure,
> {
    if output_overlaps_engine_typed(out_ptr.cast_const(), engine_range)
        || output_overlaps_engine_typed(missing_len.cast_const(), engine_range)
        || output_overlaps_engine_slice(missing_out.cast_const(), missing_cap, engine_range)
    {
        return Err(Failure::silent_argument(
            "output buffer overlaps engine".to_owned(),
        ));
    }
    let out_range = validate_typed(out_ptr.cast_const(), "out")?;
    let len_range = validate_typed(missing_len.cast_const(), "missing_len")?;
    let missing_range =
        validate_slice_out(missing_out, missing_cap, OUTPUT_BYTES_MAX, "missing_out")?;
    reject_engine_overlap(out_range, "out", engine_range)?;
    reject_engine_overlap(len_range, "missing_len", engine_range)?;
    reject_engine_overlap(missing_range, "missing_out", engine_range)?;
    reject_overlap(out_range, "out", len_range, "missing_len")?;
    reject_overlap(out_range, "out", missing_range, "missing_out")?;
    reject_overlap(len_range, "missing_len", missing_range, "missing_out")?;

    let output_ranges = [
        (out_range, "out"),
        (missing_range, "missing_out"),
        (len_range, "missing_len"),
    ];
    let slots: &mut [MaybeUninit<PaneFactAnswer<'call>>] =
        if fact_count > 0 && fact_count <= PANE_FACT_CACHE_MAX {
            fact_storage.as_uninit_slice_mut()
        } else {
            &mut []
        };
    // SAFETY: `decode_pane_fact_answers_into` checks null, alignment, bounds, non-wrapping
    // arithmetic, and address-disjointness from `engine_range` and all outputs; caller guarantees
    // live initialized entries and nested byte slices during `'call`.
    let decoded_facts = unsafe {
        decode_pane_fact_answers_into(facts, fact_count, engine_range, &output_ranges, slots)
    }?;
    // SAFETY: checked non-null, aligned for `T`, non-wrapping, and address-disjoint
    // from all other inputs/outputs and `engine_range`; caller guarantees live writable storage.
    let out_ref = unsafe { out(out_ptr, "out") }?;
    let room = if missing_cap == 0 {
        &mut []
    } else {
        // SAFETY: checked non-null, `missing_cap <= OUTPUT_BYTES_MAX <= isize::MAX`, non-wrapping,
        // and address-disjoint from `facts`, `out_ptr`, `missing_len`, and `engine_range`.
        unsafe { slice::from_raw_parts_mut(missing_out.cast::<MaybeUninit<u8>>(), missing_cap) }
    };
    // SAFETY: checked non-null, aligned for `usize`, non-wrapping, and address-disjoint from
    // `facts`, `out_ptr`, `missing_out`, and `engine_range`; caller guarantees writable `size_t`.
    let len_ref = unsafe { out(missing_len, "missing_len") }?;
    Ok((decoded_facts, out_ref, ByteOut { room, len: len_ref }))
}
