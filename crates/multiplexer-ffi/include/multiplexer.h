#ifndef MULTIPLEXER_H
#define MULTIPLEXER_H

#include <stddef.h>
#include <stdint.h>

#if defined(__cplusplus)
#define MUX_STATIC_ASSERT(name, condition) static_assert(condition, #name)
#define MUX_ALIGNOF(type) alignof(type)
#define MUX_ASSERT_ALIGN(name, type, expected) MUX_STATIC_ASSERT(name, alignof(type) == (expected))
#define MUX_ASSERT_ALIGN_EQ(name, type_a, type_b) \
    MUX_STATIC_ASSERT(name, alignof(type_a) == alignof(type_b))
#define MUX_ASSERT_ALIGN_GE(name, type_a, type_b) \
    MUX_STATIC_ASSERT(name, alignof(type_a) >= alignof(type_b))
namespace mux_detail {
template <typename A, typename B>
struct is_same {
    static constexpr bool value = false;
};
template <typename A>
struct is_same<A, A> {
    static constexpr bool value = true;
};
}
#define MUX_ASSERT_FIELD_TYPE(name, type, field, expected_type) \
    static_assert( \
        mux_detail::is_same<decltype(((type *)0)->field), expected_type>::value, \
        #name)
#define MUX_ASSERT_ARRAY_FIELD_TYPE(name, type, field, elem_type, count) \
    static_assert( \
        mux_detail::is_same<decltype(((type *)0)->field), elem_type[count]>::value, \
        #name)
#elif defined(__STDC_VERSION__) && __STDC_VERSION__ >= 202311L
#define MUX_STATIC_ASSERT(name, condition) static_assert(condition, #name)
#define MUX_ALIGNOF(type) alignof(type)
#define MUX_ASSERT_ALIGN(name, type, expected) MUX_STATIC_ASSERT(name, alignof(type) == (expected))
#define MUX_ASSERT_ALIGN_EQ(name, type_a, type_b) \
    MUX_STATIC_ASSERT(name, alignof(type_a) == alignof(type_b))
#define MUX_ASSERT_ALIGN_GE(name, type_a, type_b) \
    MUX_STATIC_ASSERT(name, alignof(type_a) >= alignof(type_b))
#define MUX_ASSERT_FIELD_TYPE(name, type, field, expected_type) \
    static_assert( \
        _Generic(&(((type *)0)->field), expected_type *: 1, default: 0), \
        #name)
#define MUX_ASSERT_ARRAY_FIELD_TYPE(name, type, field, elem_type, count) \
    static_assert( \
        _Generic(&(((type *)0)->field), elem_type (*)[count]: 1, default: 0), \
        #name)
#elif defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L
#define MUX_STATIC_ASSERT(name, condition) _Static_assert(condition, #name)
#define MUX_ALIGNOF(type) _Alignof(type)
#define MUX_ASSERT_ALIGN(name, type, expected) \
    MUX_STATIC_ASSERT(name, _Alignof(type) == (expected))
#define MUX_ASSERT_ALIGN_EQ(name, type_a, type_b) \
    MUX_STATIC_ASSERT(name, _Alignof(type_a) == _Alignof(type_b))
#define MUX_ASSERT_ALIGN_GE(name, type_a, type_b) \
    MUX_STATIC_ASSERT(name, _Alignof(type_a) >= _Alignof(type_b))
#define MUX_ASSERT_FIELD_TYPE(name, type, field, expected_type) \
    _Static_assert( \
        _Generic(&(((type *)0)->field), expected_type *: 1, default: 0), \
        #name)
#define MUX_ASSERT_ARRAY_FIELD_TYPE(name, type, field, elem_type, count) \
    _Static_assert( \
        _Generic(&(((type *)0)->field), elem_type (*)[count]: 1, default: 0), \
        #name)
#else
#define MUX_STATIC_ASSERT(name, condition) typedef char mux_assert_##name[(condition) ? 1 : -1]
#define MUX_ASSERT_ALIGN(name, type, expected) \
    struct mux_align_##name { char mux_align_byte; type mux_align_val; }; \
    MUX_STATIC_ASSERT(name, offsetof(struct mux_align_##name, mux_align_val) == (expected))
#define MUX_ASSERT_ALIGN_EQ(name, type_a, type_b) \
    struct mux_align_a_##name { char mux_align_byte; type_a mux_align_val; }; \
    struct mux_align_b_##name { char mux_align_byte; type_b mux_align_val; }; \
    MUX_STATIC_ASSERT( \
        name, \
        offsetof(struct mux_align_a_##name, mux_align_val) \
            == offsetof(struct mux_align_b_##name, mux_align_val))
#define MUX_ASSERT_ALIGN_GE(name, type_a, type_b) \
    struct mux_align_a_##name { char mux_align_byte; type_a mux_align_val; }; \
    struct mux_align_b_##name { char mux_align_byte; type_b mux_align_val; }; \
    MUX_STATIC_ASSERT( \
        name, \
        offsetof(struct mux_align_a_##name, mux_align_val) \
            >= offsetof(struct mux_align_b_##name, mux_align_val))
#define MUX_ASSERT_FIELD_TYPE(name, type, field, expected_type) \
    static inline void mux_field_type_##name(type *mux_s) \
    { \
        expected_type *mux_p = &mux_s->field; \
        (void)mux_p; \
    } \
    typedef char mux_field_type_ok_##name
#define MUX_ASSERT_ARRAY_FIELD_TYPE(name, type, field, elem_type, count) \
    static inline void mux_field_type_##name(type *mux_s) \
    { \
        elem_type (*mux_p)[count] = &mux_s->field; \
        (void)mux_p; \
    } \
    typedef char mux_field_type_ok_##name
#endif

#ifdef __cplusplus
extern "C" {
#endif

/*
 * C interface for the libmultiplexer engine.
 *
 * Ownership and pointer retention:
 * - The engine never keeps any pointer passed by the caller after the call
 *   returns, and never hands out a pointer into its own storage. Everything
 *   crossing this boundary is copied into engine storage on input or into
 *   caller-owned storage on output.
 * - All strings, names, paths, commands and payloads are raw byte slices
 *   (pointer and length), never NUL-terminated C strings.
 *
 * Borrowing contract:
 * - Live handle: every non-null mux_engine * must be a live handle returned by
 *   mux_engine_create and not yet freed by mux_engine_free.
 * - Threading: calls on the same handle must never overlap. Using one handle
 *   from multiple threads requires external synchronization (a happens-before
 *   edge) between every two calls on it, including calls taking
 *   const mux_engine * (because the handle updates internal error, fix, panic
 *   and format-cache state). Distinct handles are independent.
 * - Read duration: every input pointer parameter, and every nested pointer
 *   inside input structs (such as mux_bytes, mux_env_pair, mux_caller,
 *   mux_client_connect, mux_pane_fact, mux_copy_done and mux_format_target),
 *   is read during the call only and must remain valid, initialized and
 *   unmodified for the full duration of the call.
 * - Alignment and extents: every non-null pointer must be aligned for its
 *   declared type, and every pointer plus length or capacity extent must lie
 *   within a single live allocation (initialized for inputs, writable for
 *   outputs).
 * - Disjointness: output parameters must be exclusively writable for the
 *   entire call, must not overlap each other, must not overlap any input
 *   parameter (including nested input slices), and must not overlap the engine
 *   handle itself. Detectable overlap with the engine handle returns
 *   MUX_BAD_ARGUMENT without writing any output or recording last_error.
 *   Other detectable overlap, null where disallowed, misalignment or invalid
 *   field values return MUX_BAD_ARGUMENT without writing any output.
 * - Null pointers: allowed only where documented (mux_engine_free(NULL),
 *   optional struct pointers such as caller or target, or a data/array pointer
 *   whose paired length or capacity is 0).
 *
 * Status, out-parameter and panic rules:
 * - Every function returns MUX_OK, MUX_ABSENT or a negative status code unless
 *   it returns void.
 * - Out-parameters are written only on MUX_OK, with two exceptions:
 *   - On MUX_TOO_SMALL only *len (or *missing_len in
 *     mux_build_client_view_with_facts and
 *     mux_build_pane_tree_view_with_facts) is written with the required byte
 *     length or element count, all other out-parameters and buffer bytes remain
 *     untouched, and any queued request, reply or pending fix list stays intact
 *     for retry.
 *   - On MUX_NEED_FACTS, mux_expand_format writes the packed query list to
 *     out[0..*len] and writes *len; mux_build_client_view_with_facts and
 *     mux_build_pane_tree_view_with_facts clear their internal view storage,
 *     leave *out untouched, write the packed query list to
 *     missing_out[0..*missing_len] and write *missing_len.
 * - On MUX_OK, bytes or elements in a caller buffer past *len are untouched.
 * - No Rust panic crosses this boundary. If a call panics internally, the
 *   panic is caught and returned as MUX_PANIC. Afterwards every call on that
 *   handle returns MUX_PANIC except mux_engine_free and mux_last_error (which
 *   allows inspecting the recorded panic text before freeing).
 */

#ifndef MUX_STATUS_DEFINED
#define MUX_STATUS_DEFINED
enum {
    MUX_OK = 0,
    MUX_ABSENT = 1,
    MUX_BAD_ARGUMENT = -1,
    MUX_PANIC = -2,
    MUX_INVALID_LIMIT = -3,
    MUX_TOO_SMALL = -4,
    MUX_TOO_LARGE = -5
};
#endif

/* Engine-specific failure status codes. */
enum {
    MUX_NOT_BUILT = -200,
    MUX_NEED_FACTS = -201
};

/* The upstream tmux release this library restates, and its commit. */
#define MUX_TMUX_VERSION "3.8a"
#define MUX_TMUX_COMMIT "f07aba2f99e150d262f28844c2ccd6a8a34fb809"

#define MUX_SESSIONS_MAX 1024u
#define MUX_WINDOWS_MAX 8192u
#define MUX_LINKS_MAX 16384u
#define MUX_PANES_MAX 16384u
#define MUX_WINDOW_PANES_MAX 1024u
#define MUX_CLIENTS_MAX 256u
#define MUX_QUEUE_DEPTH_MAX 65536u
#define MUX_ARGUMENTS_MAX 1024u
#define MUX_COMMAND_SIZE_BYTES_MAX 1048576u
#define MUX_CALLER_PATH_BYTES_MAX 65536u
#define MUX_OPTION_VALUE_BYTES_MAX 65536u
#define MUX_ENV_VARS_MAX 4096u
#define MUX_ENV_NAME_BYTES_MAX 4096u
#define MUX_ENV_VALUE_BYTES_MAX 131072u
#define MUX_ENV_TOTAL_BYTES_MAX 2097152u
#define MUX_NAME_BYTES_MAX 1024u
#define MUX_PANE_FACT_BYTES_MAX 65536u
#define MUX_REASON_SIZE_BYTES_MAX 65536u
#define MUX_COMPLETION_BYTES_MAX 16777216u
#define MUX_CLIPBOARD_BYTES_MAX 16777216u
#define MUX_CLIPBOARD_SELECTION_BYTES_MAX 1024u
#define MUX_GLOB_PATHS_MAX 4096u
#define MUX_FORMAT_BYTES_MAX 1048576u
#define MUX_OUTPUT_BYTES_MAX 67108864u
#define MUX_OUTPUT_REQUESTS_MAX 65536u
#define MUX_OUTPUT_REQUESTS_TOTAL_MAX 66560u
#define MUX_OUTPUT_REPLIES_MAX 65536u
#define MUX_OUTPUT_DIFFERENCES_MAX 4096u
#define MUX_PENDING_REPLIES_MAX 65536u
#define MUX_PENDING_REQUESTS_MAX 34818u
#define MUX_PENDING_REQUESTS_QUEUE_MAX 83969u
#define MUX_PENDING_FIXES_MAX 65536u
#define MUX_IN_FLIGHT_MAX 2817u
#define MUX_BACKGROUND_JOBS_MAX 1024u
#define MUX_DEADLINES_MAX 4096u
#define MUX_PANE_MODES_MAX 16u
#define MUX_PANE_BASE_INDEX_MAX 65535u
#define MUX_WINDOW_INDEX_MAX 2147483647u
#define MUX_WINDOW_SIZE_MAX 10000u
#define MUX_PANE_SIZE_MIN 1u
#define MUX_WINDOW_FLOATING_PANES_MAX 256u
#define MUX_LAYOUT_DEPTH_MAX 256u
#define MUX_SOURCE_DEPTH_MAX 50u
#define MUX_PROMPT_BYTES_MAX 65536u
#define MUX_PROMPT_LABEL_BYTES_MAX 65536u
#define MUX_PROMPT_HISTORY_ENTRIES_MAX 4096u
#define MUX_PROMPT_COMPLETION_CANDIDATES_MAX 4096u
#define MUX_PROMPT_STEPS_MAX 64u
#define MUX_TREE_ITEMS_MAX 65536u
#define MUX_TREE_DEPTH_MAX 64u
#define MUX_TREE_FILTER_BYTES_MAX 16384u
#define MUX_TREE_SEARCH_BYTES_MAX 16384u
#define MUX_TREE_ITEM_NAME_BYTES_MAX 4096u
#define MUX_TREE_ITEM_TEXT_BYTES_MAX 65536u
#define MUX_STATUS_WIDTH_MAX 10000u
#define MUX_STATUS_INPUT_BYTES_MAX 262144u
#define MUX_STATUS_SPANS_MAX 10000u
#define MUX_STATUS_RANGES_MAX 1024u
#define MUX_STATUS_LINKS_MAX 4096u
#define MUX_STATUS_LINKS_BYTES_MAX 65536u
#define MUX_STYLE_TOKEN_BYTES_MAX 255u
#define MUX_STYLE_LINK_BYTES_MAX 250u
#define MUX_FORMAT_LOOP_LIMIT 100u
#define MUX_FORMAT_MAX_WIDTH 10000u
#define MUX_FORMAT_MAX_REPEAT 10000u
#define MUX_FORMAT_STEP_LIMIT 1000000u
#define MUX_FORMAT_OUTPUT_BYTES_MAX 16777216u
#define MUX_BUFFERS_MAX 4096u
#define MUX_BUFFER_BYTES_MAX 16777216u
#define MUX_BUFFERS_TOTAL_BYTES_MAX 67108864u
#define MUX_BUFFER_NAME_BYTES_MAX 4096u
#define MUX_KEY_TABLES_MAX 256u
#define MUX_KEY_BINDINGS_PER_TABLE_MAX 4096u
#define MUX_KEY_TABLE_NAME_BYTES_MAX 1024u
#define MUX_JOB_OUTPUT_LINES_MAX 4096u
#define MUX_JOB_OUTPUT_BYTES_MAX 1048576u
#define MUX_WAIT_CHANNELS_MAX 1024u
#define MUX_HOOK_DEPTH_MAX 64u
#define MUX_CONTROL_SUBSCRIPTIONS_MAX 64u
#define MUX_CAPTURE_BYTES_MAX 16777216u
#define MUX_FORMAT_FACT_ROUNDS_MAX 16u
#define MUX_PANE_FACT_QUERIES_MAX 256u
#define MUX_PANE_FACT_CACHE_MAX 1024u
#define MUX_PANE_FACTS_TOTAL_BYTES_MAX 1048576u
#define MUX_PANE_SEARCH_PATTERN_BYTES_MAX 4096u
#define MUX_ACCOUNT_NAME_BYTES_MAX 1024u
#define MUX_HOST_REPORT_BYTES_MAX 1048576u
#define MUX_TEMP_FILE_PATH_BYTES_MAX 4096u
#define MUX_EDITOR_FILE_BYTES_MAX 16777216u
#define MUX_ACTIVE_EDITORS_MAX 256u
#define MUX_ACTIVE_TREE_REBUILDS_MAX 256u
#define MUX_POPUP_TITLE_BYTES_MAX 65536u
#define MUX_SERVER_ACL_ENTRIES_MAX 1024u
#define MUX_FORMAT_JOBS_MAX 1024u
#define MUX_FORMAT_JOB_COMMAND_BYTES_MAX 65536u
#define MUX_FORMAT_JOB_LINE_BYTES_MAX 65536u
#define MUX_FORMAT_JOB_OUTPUT_BYTES_MAX 65536u
#define MUX_FORMAT_JOBS_TOTAL_BYTES_MAX 4194304u
#define MUX_CURSOR_CHARACTER_BYTES_MAX 64u
#define MUX_PANE_TABS_MAX 10000u
#define MUX_VIEW_STATUS_LINES_MAX 5u
#define MUX_VIEW_PANES_MAX 1024u
#define MUX_VIEW_RUNS_MAX 1048576u
#define MUX_VIEW_MESSAGE_BYTES_MAX 262144u
#define MUX_RANGE_USER_BYTES_MAX 15u
#define MUX_CELL_BYTES_MAX 32u

/* Client kinds for mux_client_connect.kind. */
enum {
    MUX_CLIENT_TERMINAL = 1,
    MUX_CLIENT_CONTROL = 2
};

/* Peer identity kinds for mux_client_connect.peer_kind. */
enum {
    MUX_CLIENT_PEER_SERVER_OWNER = 1,
    MUX_CLIENT_PEER_CREDENTIALS = 2,
    MUX_CLIENT_PEER_UNKNOWN = 3
};

/* Terminal capability flags for mux_client_connect.features. */
enum {
    MUX_TERM_FEATURE_UTF8 = 1 << 0,
    MUX_TERM_FEATURE_CLIPBOARD = 1 << 1,
    MUX_TERM_FEATURE_EXTENDED_KEYS = 1 << 2,
    MUX_TERM_FEATURE_FOCUS_EVENTS = 1 << 3,
    MUX_TERM_FEATURE_RGB = 1 << 4,
    MUX_TERM_FEATURE_HYPERLINKS = 1 << 5,
    MUX_TERM_FEATURE_SYNC_OUTPUT = 1 << 6
};

/* Pane exit kinds for mux_submit_pane_exited. */
enum {
    MUX_PANE_EXIT_EXITED = 1,
    MUX_PANE_EXIT_SIGNALED = 2
};

/* Alternate screen values for mux_pane_fact.value when kind is MUX_PANE_FACT_ALTERNATE_SCREEN. */
enum {
    MUX_ALT_SCREEN_NORMAL = 0,
    MUX_ALT_SCREEN_ALTERNATE = 1
};

/* Pane fact kinds for mux_pane_fact.kind. */
enum {
    MUX_PANE_FACT_TITLE = 1,
    MUX_PANE_FACT_WORKING_DIRECTORY = 2,
    MUX_PANE_FACT_CURRENT_COMMAND = 3,
    MUX_PANE_FACT_CURRENT_PID = 4,
    MUX_PANE_FACT_ALTERNATE_SCREEN = 5,
    MUX_PANE_FACT_KEY_MODES = 6,
    MUX_PANE_FACT_MOUSE_MODES = 7,
    MUX_PANE_FACT_CURSOR = 8,
    MUX_PANE_FACT_HISTORY = 9,
    MUX_PANE_FACT_TERMINAL_MODES = 10,
    MUX_PANE_FACT_PATH = 11,
    MUX_PANE_FACT_PROGRESS_BAR = 12,
    MUX_PANE_FACT_TTY = 13,
    MUX_PANE_FACT_CURSOR_CHARACTER = 14,
    MUX_PANE_FACT_COLOURS = 15,
    MUX_PANE_FACT_SCROLL_REGION = 16,
    MUX_PANE_FACT_OUTPUT = 17,
    MUX_PANE_FACT_SEARCH_STRING = 18,
    MUX_PANE_FACT_TABS = 19
};

/* Cursor shapes in mux_pane_cursor.shape. */
enum {
    MUX_CURSOR_SHAPE_DEFAULT = 0,
    MUX_CURSOR_SHAPE_BLOCK = 1,
    MUX_CURSOR_SHAPE_UNDERLINE = 2,
    MUX_CURSOR_SHAPE_BAR = 3
};

/* Popup fact kinds for mux_popup_fact.kind. */
enum {
    MUX_POPUP_FACT_KEY_MODES = 1,
    MUX_POPUP_FACT_MOUSE_MODES = 2
};

/* Account kinds in mux_request.mode for MUX_REQUEST_LOOKUP_ACCOUNT and in
 * each packed query of MUX_REQUEST_LOOKUP_ACCOUNT_NAMES. */
enum {
    MUX_ACCOUNT_USER = 1,
    MUX_ACCOUNT_GROUP = 2
};

/* Executable check outcomes for mux_complete_executable_checked. */
enum {
    MUX_EXECUTABLE_YES = 1,
    MUX_EXECUTABLE_NO = 2
};

/* Progress bar states in mux_pane_progress_bar.state. */
enum {
    MUX_PROGRESS_BAR_HIDDEN = 0,
    MUX_PROGRESS_BAR_NORMAL = 1,
    MUX_PROGRESS_BAR_ERROR = 2,
    MUX_PROGRESS_BAR_INDETERMINATE = 3,
    MUX_PROGRESS_BAR_PAUSED = 4
};

/* Pane capture sources in mux_capture_pane_request.source_kind. */
enum {
    MUX_CAPTURE_SOURCE_GRID = 1,
    MUX_CAPTURE_SOURCE_PENDING = 2,
    MUX_CAPTURE_SOURCE_HISTORY = 3
};

/* Pane capture screen selectors in mux_capture_pane_request.screen. */
enum {
    MUX_CAPTURE_SCREEN_MAIN = 1,
    MUX_CAPTURE_SCREEN_ALTERNATE = 2,
    MUX_CAPTURE_SCREEN_MODE = 3
};

/* Pane capture content selectors in mux_capture_pane_request.content. */
enum {
    MUX_CAPTURE_CONTENT_TEXT = 1,
    MUX_CAPTURE_CONTENT_HYPERLINKS = 2
};

/* Pane capture start/end bound kinds in mux_capture_pane_request. */
enum {
    MUX_CAPTURE_BOUND_VISIBLE_TOP = 1,
    MUX_CAPTURE_BOUND_VISIBLE_BOTTOM = 2,
    MUX_CAPTURE_BOUND_HISTORY_TOP = 3,
    MUX_CAPTURE_BOUND_LINE = 4
};

/* Pane capture sequence inclusion in mux_capture_pane_request.sequences. */
enum {
    MUX_CAPTURE_SEQUENCES_PLAIN = 1,
    MUX_CAPTURE_SEQUENCES_INCLUDE = 2
};

/* Pane capture escaping in mux_capture_pane_request.escape. */
enum {
    MUX_CAPTURE_ESCAPE_RAW = 1,
    MUX_CAPTURE_ESCAPE_OCTAL = 2
};

/* Pane capture line numbers in mux_capture_pane_request.line_numbers. */
enum {
    MUX_CAPTURE_LINE_NUMBERS_OMIT = 1,
    MUX_CAPTURE_LINE_NUMBERS_INCLUDE = 2
};

/* Pane capture line flags in mux_capture_pane_request.line_flags. */
enum {
    MUX_CAPTURE_LINE_FLAGS_OMIT = 1,
    MUX_CAPTURE_LINE_FLAGS_INCLUDE = 2
};

/* Pane capture line timestamps in mux_capture_pane_request.line_time. */
enum {
    MUX_CAPTURE_LINE_TIME_OMIT = 1,
    MUX_CAPTURE_LINE_TIME_INCLUDE = 2
};

/* Pane capture wrapped line handling in mux_capture_pane_request.wrapped_lines. */
enum {
    MUX_CAPTURE_WRAPPED_BREAK = 1,
    MUX_CAPTURE_WRAPPED_JOIN = 2
};

/* Pane capture empty cell handling in mux_capture_pane_request.empty_cells. */
enum {
    MUX_CAPTURE_EMPTY_CELLS_INCLUDE = 1,
    MUX_CAPTURE_EMPTY_CELLS_OMIT = 2
};

/* Pane capture trailing space handling in mux_capture_pane_request.trailing_spaces. */
enum {
    MUX_CAPTURE_TRAILING_SPACES_TRIM = 1,
    MUX_CAPTURE_TRAILING_SPACES_PRESERVE = 2
};

/* Capture completion result kinds for mux_complete_pane_captured. */
enum {
    MUX_CAPTURE_RESULT_BYTES = 1,
    MUX_CAPTURE_RESULT_NO_ALTERNATE_SCREEN = 2
};

/* Hyperlink handling modes in mux_request.mode for MUX_REQUEST_CLEAR_PANE_HISTORY. */
enum {
    MUX_CLEAR_HYPERLINKS_KEEP = 1,
    MUX_CLEAR_HYPERLINKS_CLEAR = 2
};

/* Pipe directions in mux_request.mode for MUX_REQUEST_OPEN_PANE_PIPE. */
enum {
    MUX_PIPE_DIR_OUTPUT = 1,
    MUX_PIPE_DIR_INPUT = 2,
    MUX_PIPE_DIR_INPUT_OUTPUT = 3
};

/* Pane search match modes in mux_pane_fact_query.param0 for MUX_FACT_QUERY_PANE_SEARCH. */
enum {
    MUX_SEARCH_MATCH_GLOB = 1,
    MUX_SEARCH_MATCH_REGEX = 2
};

/* Pane search case modes in mux_pane_fact_query.param1 for MUX_FACT_QUERY_PANE_SEARCH. */
enum {
    MUX_SEARCH_CASE_SENSITIVE = 1,
    MUX_SEARCH_CASE_INSENSITIVE = 2
};

/* Screen selectors in mux_pane_fact_query.param0 for MUX_FACT_QUERY_MOUSE_*. */
enum {
    MUX_MOUSE_FACT_SCREEN_MAIN = 1,
    MUX_MOUSE_FACT_SCREEN_MODE = 2
};

/* On-demand pane fact query kinds in mux_pane_fact_query.kind. */
enum {
    MUX_FACT_QUERY_HISTORY_ALL_BYTES = 1,
    MUX_FACT_QUERY_MOUSE_WORD = 2,
    MUX_FACT_QUERY_MOUSE_LINE = 3,
    MUX_FACT_QUERY_MOUSE_HYPERLINK = 4,
    MUX_FACT_QUERY_PANE_SEARCH = 5
};

/* On-demand pane fact answer value kinds in mux_pane_fact_answer.value_kind. */
enum {
    MUX_FACT_ANSWER_MISSING = 1,
    MUX_FACT_ANSWER_BYTES = 2,
    MUX_FACT_ANSWER_SEARCH = 3
};

/* Pane terminal mode flags for mux_pane_fact.value when kind is MUX_PANE_FACT_TERMINAL_MODES. */
enum {
    MUX_TERM_MODE_FOCUS_EVENTS = 1 << 0,
    MUX_TERM_MODE_THEME_UPDATES = 1 << 1,
    MUX_TERM_MODE_INSERT = 1 << 2,
    MUX_TERM_MODE_ORIGIN = 1 << 3,
    MUX_TERM_MODE_WRAP = 1 << 4,
    MUX_TERM_MODE_SYNCHRONIZED_OUTPUT = 1 << 5
};

/* Pane mouse mode flags for mux_pane_fact.value when kind is MUX_PANE_FACT_MOUSE_MODES. */
enum {
    MUX_MOUSE_MODE_STANDARD = 0x0020,
    MUX_MOUSE_MODE_BUTTON = 0x0040,
    MUX_MOUSE_MODE_UTF8 = 0x0100,
    MUX_MOUSE_MODE_SGR = 0x0200,
    MUX_MOUSE_MODE_ALL = 0x1000
};

/* Mouse event kinds for mux_mouse_event.kind. */
enum {
    MUX_MOUSE_EVENT_DOWN = 1,
    MUX_MOUSE_EVENT_UP = 2,
    MUX_MOUSE_EVENT_DRAG = 3,
    MUX_MOUSE_EVENT_MOVE = 4,
    MUX_MOUSE_EVENT_WHEEL_UP = 5,
    MUX_MOUSE_EVENT_WHEEL_DOWN = 6
};

/* Mouse buttons for mux_mouse_event.button. */
enum {
    MUX_MOUSE_BUTTON_1 = 1,
    MUX_MOUSE_BUTTON_2 = 2,
    MUX_MOUSE_BUTTON_3 = 3,
    MUX_MOUSE_BUTTON_6 = 6,
    MUX_MOUSE_BUTTON_7 = 7,
    MUX_MOUSE_BUTTON_8 = 8,
    MUX_MOUSE_BUTTON_9 = 9,
    MUX_MOUSE_BUTTON_10 = 10,
    MUX_MOUSE_BUTTON_11 = 11
};

/* Mouse modifier flags for mux_mouse_event.modifiers. */
enum {
    MUX_MOUSE_MOD_SHIFT = 4,
    MUX_MOUSE_MOD_META = 8,
    MUX_MOUSE_MOD_CTRL = 16
};

/* Mouse wire encodings for mux_mouse_event.encoding. */
enum {
    MUX_MOUSE_ENCODING_SGR = 1,
    MUX_MOUSE_ENCODING_LEGACY = 2
};

/* Client themes for mux_submit_client_theme. */
enum {
    MUX_CLIENT_THEME_LIGHT = 1,
    MUX_CLIENT_THEME_DARK = 2
};

/* Shell integration mark kinds for mux_pane_shell_mark.kind. */
enum {
    MUX_SHELL_MARK_PROMPT = 1,
    MUX_SHELL_MARK_COMMAND_STARTED = 2,
    MUX_SHELL_MARK_COMMAND_FINISHED = 3
};

/* Colour encoding sentinels and flags for mux_cell_style fg, bg, us, and fill_colour. */
enum {
    MUX_COLOUR_NONE = -1,
    MUX_COLOUR_DEFAULT = 8,
    MUX_COLOUR_TERMINAL = 9,
    MUX_COLOUR_FLAG_256 = 0x01000000,
    MUX_COLOUR_FLAG_RGB = 0x02000000,
    MUX_COLOUR_FLAG_THEME = 0x04000000
};

/* Attribute bit flags for mux_cell_style.attrs. */
enum {
    MUX_ATTR_BRIGHT = 0x0001,
    MUX_ATTR_DIM = 0x0002,
    MUX_ATTR_UNDERSCORE = 0x0004,
    MUX_ATTR_BLINK = 0x0008,
    MUX_ATTR_REVERSE = 0x0010,
    MUX_ATTR_HIDDEN = 0x0020,
    MUX_ATTR_ITALICS = 0x0040,
    MUX_ATTR_CHARSET = 0x0080,
    MUX_ATTR_STRIKETHROUGH = 0x0100,
    MUX_ATTR_DOUBLE_UNDERSCORE = 0x0200,
    MUX_ATTR_CURLY_UNDERSCORE = 0x0400,
    MUX_ATTR_DOTTED_UNDERSCORE = 0x0800,
    MUX_ATTR_DASHED_UNDERSCORE = 0x1000,
    MUX_ATTR_OVERLINE = 0x2000,
    MUX_ATTR_NOATTR = 0x4000
};

/* Status bar positions in mux_client_view.status_position. */
enum {
    MUX_STATUS_POS_TOP = 1,
    MUX_STATUS_POS_BOTTOM = 2
};

/* Pane border status positions in mux_client_view.border_status. */
enum {
    MUX_BORDER_STATUS_OFF = 0,
    MUX_BORDER_STATUS_TOP = 1,
    MUX_BORDER_STATUS_BOTTOM = 2
};

/* Pane border line styles in mux_client_view, mux_view_pane, and mux_view_run. */
enum {
    MUX_BORDER_LINES_SINGLE = 0,
    MUX_BORDER_LINES_DOUBLE = 1,
    MUX_BORDER_LINES_HEAVY = 2,
    MUX_BORDER_LINES_SIMPLE = 3,
    MUX_BORDER_LINES_NUMBER = 4,
    MUX_BORDER_LINES_SPACES = 5,
    MUX_BORDER_LINES_NONE = 6
};

/* Pane border indicators in mux_client_view.border_indicators. */
enum {
    MUX_BORDER_INDICATORS_OFF = 0,
    MUX_BORDER_INDICATORS_COLOUR = 1,
    MUX_BORDER_INDICATORS_ARROWS = 2,
    MUX_BORDER_INDICATORS_BOTH = 3
};

/* Border cell shapes in mux_view_run.border_type. */
enum {
    MUX_BORDER_CELL_NONE = 0,
    MUX_BORDER_CELL_TOP_BOTTOM = 1,
    MUX_BORDER_CELL_LEFT_RIGHT = 2,
    MUX_BORDER_CELL_TOP_LEFT = 3,
    MUX_BORDER_CELL_TOP_RIGHT = 4,
    MUX_BORDER_CELL_BOTTOM_LEFT = 5,
    MUX_BORDER_CELL_BOTTOM_RIGHT = 6,
    MUX_BORDER_CELL_TOP_JOIN = 7,
    MUX_BORDER_CELL_BOTTOM_JOIN = 8,
    MUX_BORDER_CELL_LEFT_JOIN = 9,
    MUX_BORDER_CELL_RIGHT_JOIN = 10,
    MUX_BORDER_CELL_JOIN = 11
};

/* Border arrow directions in mux_view_run.arrow. */
enum {
    MUX_ARROW_NONE = 0,
    MUX_ARROW_LEFT = 1,
    MUX_ARROW_RIGHT = 2,
    MUX_ARROW_UP = 3,
    MUX_ARROW_DOWN = 4
};

/* Window view run kinds in mux_view_run.kind. */
enum {
    MUX_RUN_PANE = 1,
    MUX_RUN_BORDER = 2,
    MUX_RUN_PANE_STATUS = 3,
    MUX_RUN_EMPTY = 4,
    MUX_RUN_OUTSIDE = 5,
    MUX_RUN_SCROLLBAR = 6
};

/* Scrollbar cell parts in mux_view_run.border_type when kind is MUX_RUN_SCROLLBAR. */
enum {
    MUX_SCROLLBAR_PART_NONE = 0,
    MUX_SCROLLBAR_PART_TRACK = 1,
    MUX_SCROLLBAR_PART_SLIDER = 2,
    MUX_SCROLLBAR_PART_PAD = 3
};

/* Window view run flags in mux_view_run.flags. */
enum {
    MUX_RUN_FLAG_ACTIVE = 1 << 0,
    MUX_RUN_FLAG_MARKED = 1 << 1,
    MUX_RUN_FLAG_SCROLLBAR_LEFT = 1 << 2,
    MUX_RUN_FLAG_SCROLLBAR_OVERLAY = 1 << 3
};

/* Menu border line styles in mux_view_menu.border_lines. */
enum {
    MUX_MENU_BORDER_LINES_SINGLE = 0,
    MUX_MENU_BORDER_LINES_DOUBLE = 1,
    MUX_MENU_BORDER_LINES_HEAVY = 2,
    MUX_MENU_BORDER_LINES_SIMPLE = 3,
    MUX_MENU_BORDER_LINES_ROUNDED = 4,
    MUX_MENU_BORDER_LINES_PADDED = 5,
    MUX_MENU_BORDER_LINES_NONE = 6
};

/* Row flags in mux_view_menu_row.flags. */
enum {
    MUX_MENU_ROW_SEPARATOR = 1 << 0,
    MUX_MENU_ROW_DISABLED = 1 << 1,
    MUX_MENU_ROW_SELECTED = 1 << 2
};

/* View pane flags in mux_view_pane.flags. */
enum {
    MUX_VIEW_PANE_ACTIVE = 1 << 0,
    MUX_VIEW_PANE_MARKED = 1 << 1,
    MUX_VIEW_PANE_FLOATING = 1 << 2,
    MUX_VIEW_PANE_HAS_MODE = 1 << 3
};

/* Pane mode kinds in mux_view_pane.mode_kind. */
enum {
    MUX_PANE_MODE_NONE = 0,
    MUX_PANE_MODE_COPY = 1,
    MUX_PANE_MODE_TREE = 2,
    MUX_PANE_MODE_BUFFER = 3,
    MUX_PANE_MODE_CLIENT = 4,
    MUX_PANE_MODE_CUSTOMIZE = 5,
    MUX_PANE_MODE_SWITCH = 6,
    MUX_PANE_MODE_DISPLAY_PANES = 7,
    MUX_PANE_MODE_CLOCK = 8,
    MUX_PANE_MODE_VIEW = 9
};

/*
 * Status span kinds in mux_view_span.kind.
 * On pane border status lines (mux_view_pane_status_spans), MUX_SPAN_BACKGROUND
 * spans represent blank background cells that leave the underlying border
 * glyphs visible; only MUX_SPAN_DRAWN spans overwrite the border underlay.
 */
enum {
    MUX_SPAN_DRAWN = 1,
    MUX_SPAN_BACKGROUND = 2
};

/* Clickable range target kinds in mux_view_range.target_kind. */
enum {
    MUX_RANGE_TARGET_NONE = 0,
    MUX_RANGE_TARGET_LEFT = 1,
    MUX_RANGE_TARGET_RIGHT = 2,
    MUX_RANGE_TARGET_PANE = 3,
    MUX_RANGE_TARGET_WINDOW = 4,
    MUX_RANGE_TARGET_SESSION = 5,
    MUX_RANGE_TARGET_USER = 6,
    MUX_RANGE_TARGET_CONTROL = 7
};

/* Status bar override kinds in mux_client_view.status_override_kind. */
enum {
    MUX_STATUS_OVERRIDE_NONE = 0,
    MUX_STATUS_OVERRIDE_MESSAGE = 1,
    MUX_STATUS_OVERRIDE_PROMPT = 2
};

/* Pane key mode enumerations for mux_pane_key_modes. */
enum {
    MUX_CURSOR_KEYS_NORMAL = 0,
    MUX_CURSOR_KEYS_APPLICATION = 1
};

enum {
    MUX_KEYPAD_NORMAL = 0,
    MUX_KEYPAD_APPLICATION = 1
};

enum {
    MUX_BRACKETED_PASTE_DISABLED = 0,
    MUX_BRACKETED_PASTE_ENABLED = 1
};

enum {
    MUX_EXTENDED_KEYS_STANDARD = 0,
    MUX_EXTENDED_KEYS_MODE1 = 1,
    MUX_EXTENDED_KEYS_MODE2 = 2
};

enum {
    MUX_EXTENDED_KEYS_FORMAT_CSI_U = 1,
    MUX_EXTENDED_KEYS_FORMAT_XTERM = 2
};

/* Pane start modes in mux_request.mode for MUX_REQUEST_START_PANE. */
enum {
    MUX_PANE_START_LOGIN_SHELL = 1,
    MUX_PANE_START_SHELL_COMMAND = 2,
    MUX_PANE_START_DIRECT = 3
};

/* Job stderr handling modes in mux_request.mode for MUX_REQUEST_RUN_JOB. */
enum {
    MUX_JOB_STDERR_DISCARD = 1,
    MUX_JOB_STDERR_CAPTURE = 2
};

/* Job output delivery modes in mux_request.job_output_mode for MUX_REQUEST_RUN_JOB. */
enum {
    MUX_JOB_OUTPUT_ON_EXIT = 1,
    MUX_JOB_OUTPUT_STREAM = 2
};

/* File write modes in mux_request.mode for MUX_REQUEST_WRITE_FILE. */
enum {
    MUX_FILE_WRITE_TRUNCATE = 1,
    MUX_FILE_WRITE_APPEND = 2
};

/* Client bytes kinds in mux_request.mode for MUX_REQUEST_CLIENT_BYTES. */
enum {
    MUX_CLIENT_BYTES_CONTROL = 1,
    MUX_CLIENT_BYTES_REPLY = 2
};

/* Redraw scopes in mux_request.mode for MUX_REQUEST_REDRAW_CLIENT. */
enum {
    MUX_REDRAW_ALL = 1,
    MUX_REDRAW_STATUS = 2
};

/* Prompt freeze modes in mux_request.mode for MUX_REQUEST_PROMPT_OPENED. */
enum {
    MUX_PROMPT_FREEZE = 1,
    MUX_PROMPT_NO_FREEZE = 2
};

/* Client exit reasons in mux_request.mode for MUX_REQUEST_DETACH_CLIENT and MUX_REQUEST_END_CLIENT. */
enum {
    MUX_CLIENT_EXIT_NONE = 0,
    MUX_CLIENT_EXIT_DETACHED = 1,
    MUX_CLIENT_EXIT_DETACHED_HUP = 2,
    MUX_CLIENT_EXIT_LOST_TTY = 3,
    MUX_CLIENT_EXIT_TERMINATED = 4,
    MUX_CLIENT_EXIT_LOST_SERVER = 5,
    MUX_CLIENT_EXIT_EXITED = 6,
    MUX_CLIENT_EXIT_SERVER_EXITED = 7,
    MUX_CLIENT_EXIT_MESSAGE_PROVIDED = 8
};

/* Presence and behaviour flags in mux_request.flags. */
enum {
    MUX_REQ_FLAG_HAS_DIRECTORY = 1 << 0,
    MUX_REQ_FLAG_HAS_CLIENT = 1 << 1,
    MUX_REQ_FLAG_HAS_SESSION = 1 << 2,
    MUX_REQ_FLAG_HAS_MESSAGE = 1 << 3,
    MUX_REQ_FLAG_HAS_PANE = 1 << 4,
    MUX_REQ_FLAG_IGNORE_KEYS = 1 << 5,
    MUX_REQ_FLAG_IGNORE_STYLES = 1 << 6,
    MUX_REQ_FLAG_HAS_SELECTION = 1 << 7
};

/*
 * Request kinds reported in mux_request.kind:
 * - MUX_REQUEST_START_PANE: spawn pane pane_id at width x height with start
 *   mode (MUX_PANE_START_*). needs_completion == 1. Payload holds
 *   length-prefixed records (each a 4-byte little-endian uint32_t length
 *   followed by that many raw bytes): argument_count argument records, then
 *   1 shell record, then 1 directory record if
 *   (flags & MUX_REQ_FLAG_HAS_DIRECTORY), then 2 * env_count records
 *   (alternating name, value). When a directory record is present, the host
 *   changes into directory and sets PWD in the child environment to it,
 *   overriding any PWD from -e or the inherited environment. Answer with
 *   mux_complete_started or mux_complete_failed, also after the client that
 *   asked has left: a pane that started and is no longer wanted gets
 *   MUX_REQUEST_CLOSE_PANE in the same call.
 * - MUX_REQUEST_RESIZE_PANE: resize pane pane_id to width x height. *len == 0.
 * - MUX_REQUEST_WRITE_PANE: write raw bytes payload[0..*len] to pane pane_id.
 * - MUX_REQUEST_RESET_PANE: reset terminal state of pane pane_id. *len == 0.
 * - MUX_REQUEST_CLOSE_PANE: close pane pane_id. *len == 0.
 * - MUX_REQUEST_RUN_JOB: run shell job with stderr handling mode
 *   (MUX_JOB_STDERR_*) and output delivery mode job_output_mode
 *   (MUX_JOB_OUTPUT_ON_EXIT or MUX_JOB_OUTPUT_STREAM). needs_completion == 1.
 *   When job_output_mode is MUX_JOB_OUTPUT_STREAM, the host pushes incremental
 *   stdout chunks with mux_submit_job_output as they arrive and passes only
 *   the unfinished tail (or empty) to mux_complete_job on exit. Payload holds
 *   length-prefixed records: 1 command record, then 1 directory record if
 *   (flags & MUX_REQ_FLAG_HAS_DIRECTORY), then 2 * env_count records
 *   (alternating name, value). When a directory record is present, the host
 *   changes into directory and sets PWD in the child environment to it,
 *   overriding any PWD from -e or the inherited environment. Answer with
 *   mux_complete_job or mux_complete_failed.
 * - MUX_REQUEST_READ_FILE: read file at raw path payload[0..*len].
 *   needs_completion == 1. Answer with mux_complete_file_read or
 *   mux_complete_failed.
 * - MUX_REQUEST_WRITE_FILE: write file with mode (MUX_FILE_WRITE_*).
 *   needs_completion == 1. Payload holds 2 length-prefixed records: path,
 *   then data. Answer with mux_complete_file_written or mux_complete_failed.
 * - MUX_REQUEST_GLOB_PATHS: expand raw glob pattern payload[0..*len].
 *   needs_completion == 1. Answer with mux_complete_glob or
 *   mux_complete_failed.
 * - MUX_REQUEST_PANE_VIEW_LINE: display view line payload[0..*len] in pane
 *   pane_id.
 * - MUX_REQUEST_CLIENT_BYTES: deliver raw bytes payload[0..*len] to client
 *   client_id with mode MUX_CLIENT_BYTES_CONTROL or MUX_CLIENT_BYTES_REPLY.
 *   With MUX_CLIENT_BYTES_CONTROL the payload is the bytes of one control
 *   message without its final line feed, and the host writes them followed by
 *   a line feed. The bytes can hold a line feed of their own.
 * - MUX_REQUEST_DETACH_CLIENT: detach client client_id with exit reason mode
 *   (MUX_CLIENT_EXIT_*); when (flags & MUX_REQ_FLAG_HAS_SESSION),
 *   payload[0..*len] holds the raw session name bytes, otherwise *len == 0.
 *   The engine has already removed client_id before emitting this request;
 *   close the client transport and do not call mux_submit_client_disconnect.
 * - MUX_REQUEST_SUSPEND_CLIENT: suspend client client_id. *len == 0.
 * - MUX_REQUEST_LOCK_CLIENT: lock client client_id using raw command bytes
 *   payload[0..*len].
 * - MUX_REQUEST_END_CLIENT: terminate client client_id with exit reason mode
 *   (MUX_CLIENT_EXIT_*); when (flags & MUX_REQ_FLAG_HAS_MESSAGE),
 *   payload[0..*len] holds the raw message bytes, otherwise *len == 0.
 *   The engine has already removed client_id before emitting this request;
 *   close the client transport and do not call mux_submit_client_disconnect.
 * - MUX_REQUEST_SET_CLIPBOARD: write clipboard bytes; client_id is valid only
 *   when (flags & MUX_REQ_FLAG_HAS_CLIENT). When (flags & MUX_REQ_FLAG_HAS_SELECTION)
 *   is set, payload holds 2 length-prefixed records: selection parameter bytes,
 *   then raw clipboard data. When unset, selection is empty and payload[0..*len]
 *   holds the raw clipboard bytes directly.
 * - MUX_REQUEST_COPY_MODE_ACTION: execute copy-mode action copy_mode on
 *   pane_id (reading from source_pane_id). needs_completion == 1. Payload
 *   holds length-prefixed records in fixed order for each present string bit:
 *   prefix (MUX_COPY_ACTION_HAS_PREFIX), command (MUX_COPY_ACTION_HAS_COMMAND),
 *   text (MUX_COPY_ACTION_HAS_TEXT), jump_char (MUX_COPY_ACTION_HAS_JUMP_CHAR),
 *   saved search text (MUX_COPY_SETTINGS_HAS_SEARCH), saved jump character
 *   (MUX_COPY_SETTINGS_HAS_JUMP). Answer with mux_complete_copy_mode or
 *   mux_complete_failed.
 * - MUX_REQUEST_STOP_SERVER: shut down the host server. *len == 0.
 * - MUX_REQUEST_EXEC_CLIENT: replace client client_id by executing a shell
 *   command. Payload holds 2 length-prefixed records: command, then shell.
 * - MUX_REQUEST_REDRAW_CLIENT: redraw client client_id with scope mode
 *   (MUX_REDRAW_ALL or MUX_REDRAW_STATUS). *len == 0. Sent for what the
 *   engine changes by itself (a timer, a mode, a job's output); a command
 *   that changes the view sends none, so rebuild views after every call.
 * - MUX_REQUEST_QUERY_CLIPBOARD: request clipboard contents from client
 *   client_id. *len == 0.
 * - MUX_REQUEST_REPORT_PANE_COLOURS: deliver raw colour report bytes
 *   payload[0..*len] for pane pane_id to client client_id.
 * - MUX_REQUEST_CLIENT_MESSAGE: display raw status message payload[0..*len]
 *   on client client_id for delay_ms milliseconds (0 waits for a key);
 *   flags may set MUX_REQ_FLAG_IGNORE_KEYS and MUX_REQ_FLAG_IGNORE_STYLES.
 * - MUX_REQUEST_PROMPT_OPENED: notify that a prompt opened with freeze mode
 *   (MUX_PROMPT_FREEZE or MUX_PROMPT_NO_FREEZE); client_id is valid only when
 *   (flags & MUX_REQ_FLAG_HAS_CLIENT) and pane_id is valid only when
 *   (flags & MUX_REQ_FLAG_HAS_PANE). *len == 0.
 * - MUX_REQUEST_QUERY_TERMINAL_COLOURS: ask client client_id to re-query its
 *   terminal foreground and background colours. *len == 0.
 * - MUX_REQUEST_CAPTURE_PANE: capture pane pane_id with parameters in capture.
 *   needs_completion == 1. *len == 0. Answer with mux_complete_pane_captured
 *   or mux_complete_failed.
 * - MUX_REQUEST_CLEAR_PANE_HISTORY: clear scrollback of pane pane_id with
 *   hyperlink mode (MUX_CLEAR_HYPERLINKS_KEEP or CLEAR). Push updated pane
 *   facts (such as MUX_PANE_FACT_HISTORY) before answering. needs_completion
 *   == 1. *len == 0. Answer with mux_complete_clear_pane_history or
 *   mux_complete_failed.
 * - MUX_REQUEST_OPEN_PANE_PIPE: open a pipe on pane pane_id in direction mode
 *   (MUX_PIPE_DIR_*) running shell command payload[0..*len].
 *   needs_completion == 1. Answer with mux_complete_pipe_opened or
 *   mux_complete_failed.
 * - MUX_REQUEST_CLOSE_PANE_PIPE: close the open pipe on pane pane_id.
 *   *len == 0.
 * - MUX_REQUEST_TRIM_PANE_HISTORY: trim scrollback history of pane pane_id
 *   above the current cursor line. Push updated pane facts before answering.
 *   needs_completion == 1. *len == 0. Answer with
 *   mux_complete_trim_pane_history or mux_complete_failed.
 * - MUX_REQUEST_FEED_PANE_INPUT: read client stdin into empty pane pane_id;
 *   client_id is valid only when (flags & MUX_REQ_FLAG_HAS_CLIENT).
 *   needs_completion == 1. *len == 0. Answer with
 *   mux_complete_pane_input_finished or mux_complete_failed.
 * - MUX_REQUEST_QUERY_PANE_FACTS: query argument_count on-demand pane facts.
 *   needs_completion == 1. Payload holds argument_count packed query records;
 *   each record is six 4-byte little-endian uint32_t fields (kind, pane_id,
 *   param0, param1, param2, pattern_len) followed by pattern_len raw pattern
 *   bytes. Answer with mux_complete_pane_facts or mux_complete_failed.
 * - MUX_REQUEST_OPEN_POPUP: open a popup terminal on client_id at inner size
 *   width x height with start mode (MUX_PANE_START_*). needs_completion == 1.
 *   Payload holds length-prefixed records identical to MUX_REQUEST_START_PANE:
 *   argument_count argument records, then 1 shell record, then 1 directory
 *   record if (flags & MUX_REQ_FLAG_HAS_DIRECTORY), then 2 * env_count records
 *   (alternating name, value). When a directory record is present, the host
 *   changes into directory and sets PWD in the child environment to it,
 *   overriding any PWD from -e or the inherited environment. Answer with
 *   mux_complete_popup_opened or mux_complete_failed. If
 *   MUX_REQUEST_CLOSE_POPUP arrives before the host answers, close or drop the
 *   open and still answer this request with mux_complete_popup_opened or
 *   mux_complete_failed to release it (either answer changes nothing else).
 * - MUX_REQUEST_RESIZE_POPUP: resize the popup terminal of client_id to inner
 *   size width x height. *len == 0.
 * - MUX_REQUEST_WRITE_POPUP: write raw bytes payload[0..*len] to the popup
 *   terminal of client_id.
 * - MUX_REQUEST_CLOSE_POPUP: close the popup terminal of client_id. *len == 0.
 *   If a MUX_REQUEST_OPEN_POPUP for client_id is still unanswered, close or
 *   drop the open and still answer that MUX_REQUEST_OPEN_POPUP request with
 *   mux_complete_popup_opened or mux_complete_failed so the engine releases
 *   its in-flight entry; either answer changes nothing else.
 * - MUX_REQUEST_CREATE_TEMP_FILE: create a temporary file populated with raw
 *   bytes payload[0..*len]. needs_completion == 1. Answer with
 *   mux_complete_temp_file_created or mux_complete_failed.
 * - MUX_REQUEST_REMOVE_FILE: remove the file at raw path payload[0..*len].
 * - MUX_REQUEST_LOOKUP_ACCOUNT: resolve user or group account name
 *   payload[0..*len] with kind mode (MUX_ACCOUNT_USER or MUX_ACCOUNT_GROUP).
 *   needs_completion == 1. Answer with mux_complete_account_resolved or
 *   mux_complete_failed.
 * - MUX_REQUEST_LOOKUP_ACCOUNT_NAMES: resolve argument_count user/group ids to
 *   their current names (argument_count <= MUX_SERVER_ACL_ENTRIES_MAX).
 *   payload[0..*len] holds argument_count packed 8-byte records: little-endian
 *   uint32_t kind (MUX_ACCOUNT_USER or MUX_ACCOUNT_GROUP) followed by
 *   little-endian uint32_t id. needs_completion == 1. Answer with
 *   mux_complete_account_names_resolved or mux_complete_failed.
 * - MUX_REQUEST_QUERY_TERMINALS: query host terminal capability report;
 *   client_id is valid only when (flags & MUX_REQ_FLAG_HAS_CLIENT).
 *   needs_completion == 1. *len == 0. Answer with
 *   mux_complete_terminals_report or mux_complete_failed.
 * - MUX_REQUEST_QUERY_JOBS: query host job summary report.
 *   needs_completion == 1. *len == 0. Answer with mux_complete_jobs_report or
 *   mux_complete_failed.
 * - MUX_REQUEST_CHECK_EXECUTABLE: check whether raw path payload[0..*len] is
 *   executable. needs_completion == 1. Answer with
 *   mux_complete_executable_checked or mux_complete_failed.
 * - MUX_REQUEST_CANCEL_JOB: stop the running job previously requested with id
 *   target_request_id. *len == 0. Late job output and completions are ignored.
 * - MUX_REQUEST_CANCEL_PANE_INPUT: stop feeding stdin for the
 *   MUX_REQUEST_FEED_PANE_INPUT request with id target_request_id. *len == 0.
 *   Late completions are ignored.
 */
enum {
    MUX_REQUEST_START_PANE = 1,
    MUX_REQUEST_RESIZE_PANE = 2,
    MUX_REQUEST_WRITE_PANE = 3,
    MUX_REQUEST_RESET_PANE = 4,
    MUX_REQUEST_CLOSE_PANE = 5,
    MUX_REQUEST_RUN_JOB = 6,
    MUX_REQUEST_READ_FILE = 7,
    MUX_REQUEST_WRITE_FILE = 8,
    MUX_REQUEST_GLOB_PATHS = 9,
    MUX_REQUEST_PANE_VIEW_LINE = 10,
    MUX_REQUEST_CLIENT_BYTES = 11,
    MUX_REQUEST_DETACH_CLIENT = 12,
    MUX_REQUEST_SUSPEND_CLIENT = 13,
    MUX_REQUEST_LOCK_CLIENT = 14,
    MUX_REQUEST_END_CLIENT = 15,
    MUX_REQUEST_SET_CLIPBOARD = 16,
    MUX_REQUEST_COPY_MODE_ACTION = 17,
    MUX_REQUEST_STOP_SERVER = 18,
    MUX_REQUEST_EXEC_CLIENT = 19,
    MUX_REQUEST_REDRAW_CLIENT = 20,
    MUX_REQUEST_QUERY_CLIPBOARD = 21,
    MUX_REQUEST_REPORT_PANE_COLOURS = 22,
    MUX_REQUEST_CLIENT_MESSAGE = 23,
    MUX_REQUEST_PROMPT_OPENED = 24,
    MUX_REQUEST_QUERY_TERMINAL_COLOURS = 25,
    MUX_REQUEST_CAPTURE_PANE = 26,
    MUX_REQUEST_CLEAR_PANE_HISTORY = 27,
    MUX_REQUEST_OPEN_PANE_PIPE = 28,
    MUX_REQUEST_CLOSE_PANE_PIPE = 29,
    MUX_REQUEST_TRIM_PANE_HISTORY = 30,
    MUX_REQUEST_FEED_PANE_INPUT = 31,
    MUX_REQUEST_QUERY_PANE_FACTS = 32,
    MUX_REQUEST_OPEN_POPUP = 33,
    MUX_REQUEST_RESIZE_POPUP = 34,
    MUX_REQUEST_WRITE_POPUP = 35,
    MUX_REQUEST_CLOSE_POPUP = 36,
    MUX_REQUEST_CREATE_TEMP_FILE = 37,
    MUX_REQUEST_REMOVE_FILE = 38,
    MUX_REQUEST_LOOKUP_ACCOUNT = 39,
    MUX_REQUEST_QUERY_TERMINALS = 40,
    MUX_REQUEST_QUERY_JOBS = 41,
    MUX_REQUEST_CHECK_EXECUTABLE = 42,
    MUX_REQUEST_CANCEL_JOB = 43,
    MUX_REQUEST_CANCEL_PANE_INPUT = 44,
    MUX_REQUEST_LOOKUP_ACCOUNT_NAMES = 45
};

/* Copy-mode command ids in mux_copy_mode_request.command. */
enum {
    MUX_COPY_CMD_APPEND_SELECTION = 1,
    MUX_COPY_CMD_APPEND_SELECTION_AND_CANCEL = 2,
    MUX_COPY_CMD_BACK_TO_INDENTATION = 3,
    MUX_COPY_CMD_BEGIN_SELECTION = 4,
    MUX_COPY_CMD_BOTTOM_LINE = 5,
    MUX_COPY_CMD_CANCEL = 6,
    MUX_COPY_CMD_CLEAR_SELECTION = 7,
    MUX_COPY_CMD_COPY_END_OF_LINE = 8,
    MUX_COPY_CMD_COPY_END_OF_LINE_AND_CANCEL = 9,
    MUX_COPY_CMD_COPY_LINE = 10,
    MUX_COPY_CMD_COPY_LINE_AND_CANCEL = 11,
    MUX_COPY_CMD_COPY_PIPE = 12,
    MUX_COPY_CMD_COPY_PIPE_AND_CANCEL = 13,
    MUX_COPY_CMD_COPY_PIPE_END_OF_LINE = 14,
    MUX_COPY_CMD_COPY_PIPE_END_OF_LINE_AND_CANCEL = 15,
    MUX_COPY_CMD_COPY_PIPE_LINE = 16,
    MUX_COPY_CMD_COPY_PIPE_LINE_AND_CANCEL = 17,
    MUX_COPY_CMD_COPY_PIPE_NO_CLEAR = 18,
    MUX_COPY_CMD_COPY_SELECTION = 19,
    MUX_COPY_CMD_COPY_SELECTION_AND_CANCEL = 20,
    MUX_COPY_CMD_COPY_SELECTION_NO_CLEAR = 21,
    MUX_COPY_CMD_CURSOR_CENTRE_HORIZONTAL = 22,
    MUX_COPY_CMD_CURSOR_CENTRE_VERTICAL = 23,
    MUX_COPY_CMD_CURSOR_DOWN = 24,
    MUX_COPY_CMD_CURSOR_DOWN_AND_CANCEL = 25,
    MUX_COPY_CMD_CURSOR_LEFT = 26,
    MUX_COPY_CMD_CURSOR_RIGHT = 27,
    MUX_COPY_CMD_CURSOR_UP = 28,
    MUX_COPY_CMD_END_OF_LINE = 29,
    MUX_COPY_CMD_GOTO_LINE = 30,
    MUX_COPY_CMD_HALFPAGE_DOWN = 31,
    MUX_COPY_CMD_HALFPAGE_DOWN_AND_CANCEL = 32,
    MUX_COPY_CMD_HALFPAGE_UP = 33,
    MUX_COPY_CMD_HISTORY_BOTTOM = 34,
    MUX_COPY_CMD_HISTORY_TOP = 35,
    MUX_COPY_CMD_JUMP_AGAIN = 36,
    MUX_COPY_CMD_JUMP_BACKWARD = 37,
    MUX_COPY_CMD_JUMP_FORWARD = 38,
    MUX_COPY_CMD_JUMP_REVERSE = 39,
    MUX_COPY_CMD_JUMP_TO_BACKWARD = 40,
    MUX_COPY_CMD_JUMP_TO_FORWARD = 41,
    MUX_COPY_CMD_JUMP_TO_MARK = 42,
    MUX_COPY_CMD_LINE_NUMBERS_OFF = 43,
    MUX_COPY_CMD_LINE_NUMBERS_ON = 44,
    MUX_COPY_CMD_LINE_NUMBERS_TOGGLE = 45,
    MUX_COPY_CMD_MIDDLE_LINE = 46,
    MUX_COPY_CMD_NEXT_MATCHING_BRACKET = 47,
    MUX_COPY_CMD_NEXT_PARAGRAPH = 48,
    MUX_COPY_CMD_NEXT_PROMPT = 49,
    MUX_COPY_CMD_NEXT_SPACE = 50,
    MUX_COPY_CMD_NEXT_SPACE_END = 51,
    MUX_COPY_CMD_NEXT_WORD = 52,
    MUX_COPY_CMD_NEXT_WORD_END = 53,
    MUX_COPY_CMD_OTHER_END = 54,
    MUX_COPY_CMD_PAGE_DOWN = 55,
    MUX_COPY_CMD_PAGE_DOWN_AND_CANCEL = 56,
    MUX_COPY_CMD_PAGE_UP = 57,
    MUX_COPY_CMD_PIPE = 58,
    MUX_COPY_CMD_PIPE_AND_CANCEL = 59,
    MUX_COPY_CMD_PIPE_NO_CLEAR = 60,
    MUX_COPY_CMD_PREVIOUS_MATCHING_BRACKET = 61,
    MUX_COPY_CMD_PREVIOUS_PARAGRAPH = 62,
    MUX_COPY_CMD_PREVIOUS_PROMPT = 63,
    MUX_COPY_CMD_PREVIOUS_SPACE = 64,
    MUX_COPY_CMD_PREVIOUS_WORD = 65,
    MUX_COPY_CMD_RECENTRE_TOP_BOTTOM = 66,
    MUX_COPY_CMD_RECTANGLE_OFF = 67,
    MUX_COPY_CMD_RECTANGLE_ON = 68,
    MUX_COPY_CMD_RECTANGLE_TOGGLE = 69,
    MUX_COPY_CMD_REFRESH_NOW = 70,
    MUX_COPY_CMD_REFRESH_OFF = 71,
    MUX_COPY_CMD_REFRESH_ON = 72,
    MUX_COPY_CMD_REFRESH_TOGGLE = 73,
    MUX_COPY_CMD_SCROLL_BOTTOM = 74,
    MUX_COPY_CMD_SCROLL_DOWN = 75,
    MUX_COPY_CMD_SCROLL_DOWN_AND_CANCEL = 76,
    MUX_COPY_CMD_SCROLL_EXIT_OFF = 77,
    MUX_COPY_CMD_SCROLL_EXIT_ON = 78,
    MUX_COPY_CMD_SCROLL_EXIT_TOGGLE = 79,
    MUX_COPY_CMD_SCROLL_MIDDLE = 80,
    MUX_COPY_CMD_SCROLL_TO_MOUSE = 81,
    MUX_COPY_CMD_SCROLL_TOP = 82,
    MUX_COPY_CMD_SCROLL_UP = 83,
    MUX_COPY_CMD_SEARCH_AGAIN = 84,
    MUX_COPY_CMD_SEARCH_BACKWARD = 85,
    MUX_COPY_CMD_SEARCH_BACKWARD_INCREMENTAL = 86,
    MUX_COPY_CMD_SEARCH_BACKWARD_TEXT = 87,
    MUX_COPY_CMD_SEARCH_FORWARD = 88,
    MUX_COPY_CMD_SEARCH_FORWARD_INCREMENTAL = 89,
    MUX_COPY_CMD_SEARCH_FORWARD_TEXT = 90,
    MUX_COPY_CMD_SEARCH_REVERSE = 91,
    MUX_COPY_CMD_SELECT_LINE = 92,
    MUX_COPY_CMD_SELECT_WORD = 93,
    MUX_COPY_CMD_SELECTION_MODE = 94,
    MUX_COPY_CMD_SET_MARK = 95,
    MUX_COPY_CMD_START_OF_LINE = 96,
    MUX_COPY_CMD_STOP_SELECTION = 97,
    MUX_COPY_CMD_TOGGLE_POSITION = 98,
    MUX_COPY_CMD_TOP_LINE = 99,
    MUX_COPY_CMD_MOUSE_DRAG_START = 100,
    MUX_COPY_CMD_MOUSE_DRAG_UPDATE = 101,
    MUX_COPY_CMD_MOUSE_DRAG_RELEASE = 102
};

/* Bit flags in mux_copy_mode_request.action_flags. */
enum {
    MUX_COPY_ACTION_SET_PASTE = 1 << 0,
    MUX_COPY_ACTION_SET_CLIPBOARD = 1 << 1,
    MUX_COPY_ACTION_SCROLL_EXIT = 1 << 2,
    MUX_COPY_ACTION_HAS_PREFIX = 1 << 3,
    MUX_COPY_ACTION_HAS_COMMAND = 1 << 4,
    MUX_COPY_ACTION_HAS_TEXT = 1 << 5,
    MUX_COPY_ACTION_HAS_JUMP_CHAR = 1 << 6,
    MUX_COPY_ACTION_HAS_SELECTION_MODE = 1 << 7
};

/*
 * Values for mux_copy_mode_request.action_param, by command:
 * - MUX_COPY_CMD_NEXT_PROMPT: MUX_COPY_PROMPT_TARGET_PROMPT or MUX_COPY_PROMPT_TARGET_OUTPUT.
 * - MUX_COPY_CMD_PREVIOUS_PROMPT: MUX_COPY_PROMPT_TARGET_PROMPT or MUX_COPY_PROMPT_TARGET_OUTPUT.
 * - MUX_COPY_CMD_SEARCH_BACKWARD: MUX_COPY_FORMAT_LITERAL or MUX_COPY_FORMAT_EXPAND when MUX_COPY_ACTION_HAS_TEXT is set, else 0.
 * - MUX_COPY_CMD_SEARCH_BACKWARD_TEXT: MUX_COPY_FORMAT_LITERAL or MUX_COPY_FORMAT_EXPAND when MUX_COPY_ACTION_HAS_TEXT is set, else 0.
 * - MUX_COPY_CMD_SEARCH_FORWARD: MUX_COPY_FORMAT_LITERAL or MUX_COPY_FORMAT_EXPAND when MUX_COPY_ACTION_HAS_TEXT is set, else 0.
 * - MUX_COPY_CMD_SEARCH_FORWARD_TEXT: MUX_COPY_FORMAT_LITERAL or MUX_COPY_FORMAT_EXPAND when MUX_COPY_ACTION_HAS_TEXT is set, else 0.
 * - MUX_COPY_CMD_SEARCH_BACKWARD_INCREMENTAL: MUX_COPY_INCR_CURRENT, FORWARD, BACKWARD, or OTHER (with action_prefix_byte holding the raw byte when OTHER).
 * - MUX_COPY_CMD_SEARCH_FORWARD_INCREMENTAL: MUX_COPY_INCR_CURRENT, FORWARD, BACKWARD, or OTHER (with action_prefix_byte holding the raw byte when OTHER).
 * - MUX_COPY_CMD_SELECTION_MODE: MUX_SELECTION_MODE_CHAR, WORD, or LINE when MUX_COPY_ACTION_HAS_SELECTION_MODE is set, else 0.
 * - All other MUX_COPY_CMD_* commands: 0.
 */
enum {
    MUX_COPY_PROMPT_TARGET_PROMPT = 1,
    MUX_COPY_PROMPT_TARGET_OUTPUT = 2
};

enum {
    MUX_COPY_FORMAT_LITERAL = 1,
    MUX_COPY_FORMAT_EXPAND = 2
};

enum {
    MUX_COPY_INCR_CURRENT = 1,
    MUX_COPY_INCR_FORWARD = 2,
    MUX_COPY_INCR_BACKWARD = 3,
    MUX_COPY_INCR_OTHER = 4
};

/* Copy-mode settings enumerations and bit flags for mux_copy_mode_request. */
enum {
    MUX_COPY_SOURCE_SAME_PANE = 1,
    MUX_COPY_SOURCE_OTHER_PANE = 2,
    MUX_COPY_SOURCE_VIEW = 3
};

enum {
    MUX_MODE_KEYS_EMACS = 1,
    MUX_MODE_KEYS_VI = 2
};

enum {
    MUX_CURSOR_DRAG_NONE = 0,
    MUX_CURSOR_DRAG_END_SELECTION = 1,
    MUX_CURSOR_DRAG_START_SELECTION = 2
};

enum {
    MUX_LINE_SELECTION_NONE = 0,
    MUX_LINE_SELECTION_LEFT_RIGHT = 1,
    MUX_LINE_SELECTION_RIGHT_LEFT = 2
};

enum {
    MUX_SELECTION_MODE_CHAR = 1,
    MUX_SELECTION_MODE_WORD = 2,
    MUX_SELECTION_MODE_LINE = 3
};

enum {
    MUX_COPY_SETTINGS_RECTANGLE = 1 << 0,
    MUX_COPY_SETTINGS_SCROLL_EXIT = 1 << 1,
    MUX_COPY_SETTINGS_HIDE_POSITION = 1 << 2,
    MUX_COPY_SETTINGS_SHOW_MARK = 1 << 3,
    MUX_COPY_SETTINGS_REFRESH_ACTIVE = 1 << 4,
    MUX_COPY_SETTINGS_HAS_SEARCH = 1 << 5,
    MUX_COPY_SETTINGS_HAS_JUMP = 1 << 6
};

enum {
    MUX_LINE_NUMBERS_OFF = 0,
    MUX_LINE_NUMBERS_FROM_OPTION = 1,
    MUX_LINE_NUMBERS_FORCED_DEFAULT = 2
};

enum {
    MUX_LINE_NUMBER_MODE_OFF = 0,
    MUX_LINE_NUMBER_MODE_DEFAULT = 1,
    MUX_LINE_NUMBER_MODE_ABSOLUTE = 2,
    MUX_LINE_NUMBER_MODE_RELATIVE = 3,
    MUX_LINE_NUMBER_MODE_HYBRID = 4
};

enum {
    MUX_RECENTRE_TOP = 1,
    MUX_RECENTRE_MIDDLE = 2,
    MUX_RECENTRE_BOTTOM = 3
};

enum {
    MUX_SEARCH_DIR_UP = 1,
    MUX_SEARCH_DIR_DOWN = 2
};

enum {
    MUX_SEARCH_KIND_LITERAL = 1,
    MUX_SEARCH_KIND_REGEX = 2
};

enum {
    MUX_JUMP_KIND_FORWARD = 1,
    MUX_JUMP_KIND_BACKWARD = 2,
    MUX_JUMP_KIND_TO_FORWARD = 3,
    MUX_JUMP_KIND_TO_BACKWARD = 4
};

/* Reply kinds in mux_reply.kind. */
enum {
    MUX_REPLY_OK = 1,
    MUX_REPLY_OK_RAW = 2,
    MUX_REPLY_ERROR = 3,
    MUX_REPLY_NOT_BUILT = 4,
    MUX_REPLY_CLIENT_CONNECTED = 5,
    MUX_REPLY_EXIT_STATUS = 6
};

/* Pane flags in mux_pane_rect.flags. */
enum {
    MUX_PANE_FLAG_HAS_PTY = 1 << 0,
    MUX_PANE_FLAG_VISIBLE = 1 << 1,
    MUX_PANE_FLAG_FLOATING = 1 << 2,
    MUX_PANE_FLAG_BORDERLESS = 1 << 3,
    MUX_PANE_FLAG_EMPTY = 1 << 4,
    MUX_PANE_FLAG_ACTIVE = 1 << 5,
    MUX_PANE_FLAG_OVER_ZOOM = 1 << 6,
    MUX_PANE_FLAG_SAVED_FLOATING_GEOM = 1 << 7
};

/* Window link alert flags in mux_session_link.flags. */
enum {
    MUX_LINK_FLAG_ACTIVITY = 1 << 0,
    MUX_LINK_FLAG_BELL = 1 << 1,
    MUX_LINK_FLAG_SILENCE = 1 << 2
};

typedef struct mux_engine mux_engine;

typedef struct mux_limits {
    uint32_t sessions;
    uint32_t windows;
    uint32_t links;
    uint32_t panes;
    uint32_t panes_per_window;
    uint32_t queue_depth;
} mux_limits;

typedef struct mux_bytes {
    const uint8_t *data;
    size_t len;
} mux_bytes;

typedef struct mux_env_pair {
    mux_bytes name;
    mux_bytes value;
} mux_env_pair;

/*
 * Caller context passed with command submissions.
 * has_client, has_directory and has_home must be 0 or 1. When a flag is 0,
 * its paired client_id or slice (both data == NULL and len == 0) must be zero.
 * environment may be NULL when environment_count == 0.
 */
typedef struct mux_caller {
    mux_bytes directory;
    mux_bytes home;
    const mux_env_pair *environment;
    size_t environment_count;
    uint32_t client_id;
    uint32_t has_client;
    uint32_t has_directory;
    uint32_t has_home;
} mux_caller;

/*
 * Client connection parameters for mux_submit_client_connect.
 * kind is MUX_CLIENT_TERMINAL or MUX_CLIENT_CONTROL. has_session must be 0 or
 * 1; when 0, session_id must be 0. features is a bitmask of MUX_TERM_FEATURE_*.
 * peer_kind is MUX_CLIENT_PEER_SERVER_OWNER, MUX_CLIENT_PEER_CREDENTIALS, or
 * MUX_CLIENT_PEER_UNKNOWN. pad must be 0.
 * When peer_kind is MUX_CLIENT_PEER_SERVER_OWNER or MUX_CLIENT_PEER_UNKNOWN,
 * peer_uid, has_peer_gid, peer_gid, has_peer_user must be 0 and peer_user must
 * be {NULL, 0}.
 * When peer_kind is MUX_CLIENT_PEER_CREDENTIALS, has_peer_gid must be 0
 * (peer_gid == 0) or 1, and has_peer_user must be 0 (peer_user == {NULL, 0}) or
 * 1 (peer_user.len <= MUX_ACCOUNT_NAME_BYTES_MAX).
 */
typedef struct mux_client_connect {
    mux_bytes name;
    mux_bytes tty;
    mux_bytes peer_user;
    uint32_t kind;
    uint32_t has_session;
    uint32_t session_id;
    uint32_t width;
    uint32_t height;
    uint32_t features;
    uint32_t peer_kind;
    uint32_t peer_uid;
    uint32_t has_peer_gid;
    uint32_t peer_gid;
    uint32_t has_peer_user;
    uint32_t pad;
} mux_client_connect;

/*
 * One resolved account name entry for mux_complete_account_names_resolved.
 * found must be 0 or 1. pad must be 0.
 * When found == 0, name must be {NULL, 0}. When found == 1, name holds the
 * account name (name.len <= MUX_ACCOUNT_NAME_BYTES_MAX).
 */
typedef struct mux_account_name_answer {
    mux_bytes name;
    uint32_t found;
    uint32_t pad;
} mux_account_name_answer;

/*
 * Terminal key-encoding modes for a pane. pad must be 0.
 * backspace holds a raw KeyCode (for example 0x7f or a key from mux_parse_key).
 */
typedef struct mux_pane_key_modes {
    uint32_t cursor_keys;
    uint32_t keypad;
    uint32_t bracketed_paste;
    uint32_t extended_keys;
    uint32_t extended_keys_format;
    uint32_t pad;
    uint64_t backspace;
} mux_pane_key_modes;

/*
 * Cursor state fact for MUX_PANE_FACT_CURSOR.
 * visible, blinking, blinking_set, very_visible, and has_colour must be 0 or 1.
 * shape is MUX_CURSOR_SHAPE_*. When has_colour == 0, colour must be 0; when 1,
 * colour is a raw tmux colour value (MUX_COLOUR_*). saved_x and saved_y hold
 * UINT32_MAX when unset. pad must be 0.
 */
typedef struct mux_pane_cursor {
    uint32_t x;
    uint32_t y;
    uint32_t visible;
    uint32_t saved_x;
    uint32_t saved_y;
    uint32_t blinking;
    uint32_t blinking_set;
    uint32_t very_visible;
    uint32_t shape;
    uint32_t has_colour;
    int32_t colour;
    uint32_t pad;
} mux_pane_cursor;

/*
 * History and copy-mode scroll state for MUX_PANE_FACT_HISTORY.
 * in_copy must be 0 or 1. pad must be 0.
 */
typedef struct mux_pane_history {
    uint32_t size;
    uint32_t copy_offset;
    uint32_t copy_size;
    uint32_t in_copy;
    uint64_t bytes;
    uint32_t added;
    uint32_t collected;
    uint32_t generation;
    uint32_t pad;
} mux_pane_history;

/* Progress bar state for MUX_PANE_FACT_PROGRESS_BAR. state is MUX_PROGRESS_BAR_*. */
typedef struct mux_pane_progress_bar {
    uint32_t state;
    uint32_t progress;
} mux_pane_progress_bar;

/* Pane foreground and background colours for MUX_PANE_FACT_COLOURS (MUX_COLOUR_*). */
typedef struct mux_pane_colours {
    int32_t fg;
    int32_t bg;
} mux_pane_colours;

/* Scroll region bounds for MUX_PANE_FACT_SCROLL_REGION (0-based upper and lower rows). */
typedef struct mux_pane_scroll_region {
    uint32_t upper;
    uint32_t lower;
} mux_pane_scroll_region;

/*
 * Pane output counters for MUX_PANE_FACT_OUTPUT.
 * unseen_changes must be 0 or 1. pad must be 0.
 */
typedef struct mux_pane_output {
    uint64_t generation;
    uint32_t unseen_changes;
    uint32_t pad;
} mux_pane_output;

/*
 * Tagged pane fact for mux_submit_pane_fact.
 * kind selects which field carries the value; all unused fields (including
 * bytes.data == NULL, bytes.len == 0, tabs == NULL, tabs_count == 0) must be
 * zero.
 * - MUX_PANE_FACT_TITLE / WORKING_DIRECTORY / CURRENT_COMMAND / PATH / TTY /
 *   SEARCH_STRING: bytes.
 * - MUX_PANE_FACT_CURSOR_CHARACTER: value is 0 (unset, bytes == {NULL, 0}) or
 *   1 (present, bytes holds up to MUX_CURSOR_CHARACTER_BYTES_MAX bytes).
 * - MUX_PANE_FACT_TABS: tabs[0..tabs_count] (tabs_count <= MUX_PANE_TABS_MAX).
 * - MUX_PANE_FACT_CURRENT_PID: value holds the process id.
 * - MUX_PANE_FACT_ALTERNATE_SCREEN: value is MUX_ALT_SCREEN_NORMAL or ALTERNATE.
 * - MUX_PANE_FACT_KEY_MODES: key_modes.
 * - MUX_PANE_FACT_MOUSE_MODES: value is a bitmask of MUX_MOUSE_MODE_*.
 * - MUX_PANE_FACT_CURSOR: cursor.
 * - MUX_PANE_FACT_HISTORY: history.
 * - MUX_PANE_FACT_TERMINAL_MODES: value is a bitmask of MUX_TERM_MODE_*.
 * - MUX_PANE_FACT_PROGRESS_BAR: progress_bar.
 * - MUX_PANE_FACT_COLOURS: colours.
 * - MUX_PANE_FACT_SCROLL_REGION: scroll_region.
 * - MUX_PANE_FACT_OUTPUT: output.
 */
typedef struct mux_pane_fact {
    uint32_t kind;
    uint32_t value;
    mux_bytes bytes;
    const uint32_t *tabs;
    size_t tabs_count;
    mux_pane_key_modes key_modes;
    mux_pane_cursor cursor;
    mux_pane_history history;
    mux_pane_progress_bar progress_bar;
    mux_pane_colours colours;
    mux_pane_scroll_region scroll_region;
    mux_pane_output output;
} mux_pane_fact;

/*
 * Tagged popup terminal fact for mux_submit_popup_fact.
 * kind is MUX_POPUP_FACT_KEY_MODES (mouse_modes must be 0, key_modes active)
 * or MUX_POPUP_FACT_MOUSE_MODES (key_modes must be zero, mouse_modes is a
 * bitmask of MUX_MOUSE_MODE_*).
 */
typedef struct mux_popup_fact {
    uint32_t kind;
    uint32_t mouse_modes;
    mux_pane_key_modes key_modes;
} mux_popup_fact;

/*
 * Parameters for MUX_REQUEST_CAPTURE_PANE.
 * source_kind is MUX_CAPTURE_SOURCE_*. For GRID all other fields are 0.
 * For PENDING only escape is set; all other fields are 0.
 * For HISTORY all fields hold their MUX_CAPTURE_* values; start_line and
 * end_line are meaningful only when start_kind / end_kind is
 * MUX_CAPTURE_BOUND_LINE.
 */
typedef struct mux_capture_pane_request {
    uint32_t source_kind;
    uint32_t screen;
    uint32_t content;
    uint32_t start_kind;
    int32_t start_line;
    uint32_t end_kind;
    int32_t end_line;
    uint32_t sequences;
    uint32_t escape;
    uint32_t line_numbers;
    uint32_t line_flags;
    uint32_t line_time;
    uint32_t wrapped_lines;
    uint32_t empty_cells;
    uint32_t trailing_spaces;
} mux_capture_pane_request;

/*
 * On-demand pane fact query passed inside mux_pane_fact_answer.
 * kind is MUX_FACT_QUERY_*. pad must be 0.
 * - MUX_FACT_QUERY_MOUSE_WORD / MOUSE_HYPERLINK: param0 is MUX_MOUSE_FACT_SCREEN_*,
 *   param1 is x, param2 is y; pattern must be {NULL, 0}.
 * - MUX_FACT_QUERY_MOUSE_LINE: param0 is MUX_MOUSE_FACT_SCREEN_*, param1 must
 *   be 0, param2 is y; pattern must be {NULL, 0}.
 * - MUX_FACT_QUERY_PANE_SEARCH: param0 is MUX_SEARCH_MATCH_*, param1 is
 *   MUX_SEARCH_CASE_*, param2 must be 0; pattern holds the search term.
 * - All other kinds: param0, param1, param2 must be 0 and pattern {NULL, 0}.
 */
typedef struct mux_pane_fact_query {
    uint32_t kind;
    uint32_t pane_id;
    uint32_t param0;
    uint32_t param1;
    uint32_t param2;
    uint32_t pad;
    mux_bytes pattern;
} mux_pane_fact_query;

/*
 * Answer to one on-demand pane fact query for mux_complete_pane_facts,
 * mux_expand_format, mux_build_client_view_with_facts and
 * mux_build_pane_tree_view_with_facts.
 * value_kind is MUX_FACT_ANSWER_*. pad must be 0.
 * - MUX_FACT_ANSWER_MISSING: has_matched_row == 0, matched_row == 0,
 *   bytes == {NULL, 0}.
 * - MUX_FACT_ANSWER_BYTES: has_matched_row == 0, matched_row == 0, bytes holds
 *   the value (no 65536-byte per-answer cap; summed with all query pattern and
 *   answer bytes against MUX_PANE_FACTS_TOTAL_BYTES_MAX).
 * - MUX_FACT_ANSWER_SEARCH: has_matched_row is 0 (matched_row == 0) or 1
 *   (matched_row is the 0-based visible row), bytes == {NULL, 0}.
 */
typedef struct mux_pane_fact_answer {
    mux_pane_fact_query query;
    uint32_t value_kind;
    uint32_t has_matched_row;
    uint32_t matched_row;
    uint32_t pad;
    mux_bytes bytes;
} mux_pane_fact_answer;

/*
 * Result of a copy-mode host action for mux_complete_copy_mode.
 * exited, has_copied and has_pipe_command must be 0 or 1. pad must be 0.
 * When has_copied == 0, copied must be {NULL, 0}. When has_pipe_command == 0,
 * pipe_command must be {NULL, 0}.
 */
typedef struct mux_copy_done {
    mux_bytes copied;
    mux_bytes pipe_command;
    uint32_t exited;
    uint32_t has_copied;
    uint32_t has_pipe_command;
    uint32_t pad;
} mux_copy_done;

/*
 * Copy-mode action metadata for MUX_REQUEST_COPY_MODE_ACTION.
 * For MUX_COPY_CMD_MOUSE_DRAG_START, MUX_COPY_CMD_MOUSE_DRAG_UPDATE and
 * MUX_COPY_CMD_MOUSE_DRAG_RELEASE, action_x and action_y are 0-based cell
 * coordinates relative to the pane; for all other commands both are 0.
 */
typedef struct mux_copy_mode_request {
    uint32_t command;
    uint32_t repeat_count;
    uint32_t action_flags;
    uint32_t action_param;
    uint32_t action_prefix_byte;
    uint32_t settings_source;
    uint32_t settings_mode_keys;
    uint32_t settings_cursor_drag;
    uint32_t settings_line_selection;
    uint32_t settings_selection_mode;
    uint32_t settings_flags;
    uint32_t settings_line_numbers;
    uint32_t settings_line_numbers_option;
    uint32_t settings_recentre_state;
    uint32_t search_direction;
    uint32_t search_last_direction;
    uint32_t search_kind;
    uint32_t jump_kind;
    uint32_t action_x;
    uint32_t action_y;
} mux_copy_mode_request;

typedef struct mux_request {
    uint64_t id;
    uint64_t target_request_id;
    uint32_t kind;
    uint32_t needs_completion;
    uint32_t flags;
    uint32_t pane_id;
    uint32_t source_pane_id;
    uint32_t client_id;
    uint32_t width;
    uint32_t height;
    uint32_t mode;
    uint32_t delay_ms;
    uint32_t argument_count;
    uint32_t env_count;
    uint32_t job_output_mode;
    mux_copy_mode_request copy_mode;
    mux_capture_pane_request capture;
} mux_request;

/*
 * Reply metadata popped by mux_next_reply.
 * has_command_id is 1 when command_id holds the submitted command's id, and 0
 * otherwise (in which case command_id is 0). kind is MUX_REPLY_*.
 * line_count is set for MUX_REPLY_OK and MUX_REPLY_EXIT_STATUS. client_id is
 * set only for MUX_REPLY_CLIENT_CONNECTED. exit_status is set only for
 * MUX_REPLY_EXIT_STATUS.
 */
typedef struct mux_reply {
    uint32_t command_id;
    uint32_t has_command_id;
    uint32_t kind;
    uint32_t line_count;
    uint32_t client_id;
    uint32_t exit_status;
} mux_reply;

/*
 * Batch summary written by mux_take_fixes.
 * count is the number of length-prefixed fix id records written to data.
 * dropped is the number of fixes that exceeded MUX_PENDING_FIXES_MAX since the
 * last successful mux_take_fixes call.
 */
typedef struct mux_fixes {
    uint32_t count;
    uint32_t dropped;
} mux_fixes;

/*
 * Cumulative output drop counters read by mux_read_output_counters.
 * Counts requests, replies and deliberate differences dropped when the
 * engine's output buffers exceeded MUX_OUTPUT_*_MAX or pending queues filled.
 */
typedef struct mux_output_counters {
    uint64_t dropped_requests;
    uint64_t dropped_replies;
    uint64_t dropped_differences;
} mux_output_counters;

/*
 * Request-queue headroom read by mux_read_request_headroom.
 * Submitting an input, completion, startup finish or client view requires
 * free_room >= needed_room (where limit <= MUX_PENDING_REQUESTS_MAX is the
 * threshold tested before a call, needed_room is the burst reservation of
 * panes + panes_per_window + 1, pending is the number of queued requests,
 * and free_room saturates at zero once pending passes limit). One call can
 * append up to MUX_OUTPUT_REQUESTS_TOTAL_MAX requests past that check without
 * dropping any, so pending can reach (limit - needed_room) +
 * MUX_OUTPUT_REQUESTS_TOTAL_MAX (at most MUX_PENDING_REQUESTS_QUEUE_MAX
 * across all limits).
 */
typedef struct mux_request_headroom {
    uint32_t free_room;
    uint32_t needed_room;
    uint32_t limit;
    uint32_t pending;
} mux_request_headroom;

/* Session window link entry read by mux_read_session_links. */
typedef struct mux_session_link {
    uint32_t index;
    uint32_t window_id;
    uint32_t flags;
} mux_session_link;

typedef struct mux_window_info {
    uint32_t id;
    uint32_t width;
    uint32_t height;
    uint32_t active_pane_id;
    uint32_t pane_count;
} mux_window_info;

typedef struct mux_pane_rect {
    uint32_t id;
    uint32_t window_id;
    uint32_t index;
    int32_t x;
    int32_t y;
    uint32_t width;
    uint32_t height;
    uint32_t pid;
    uint32_t flags;
    int32_t full_x;
    int32_t full_y;
    uint32_t full_width;
    uint32_t full_height;
    uint32_t active_point;
} mux_pane_rect;

typedef struct mux_client_info {
    uint32_t id;
    uint32_t has_session;
    uint32_t session_id;
    uint32_t has_window;
    uint32_t current_window_id;
    uint32_t current_window_index;
} mux_client_info;

/*
 * Target scope for mux_expand_format.
 * Each has_* field must be 0 or 1; pad must be 0. When a has_* field is 0,
 * its paired id, index or key must be 0 (or {NULL, 0} for buffer/key_table).
 * Defaults filled by C from the ids supplied:
 * - If has_session == 1 and has_window_index == 0, window_index defaults to
 *   the session's current window index when the session exists.
 * - If has_window == 0, window_id defaults to the linked window of
 *   (session_id, window_index), or else the window owning pane_id when
 *   has_pane == 1.
 * - If has_pane == 0 and a window is known, pane_id defaults to that window's
 *   active pane.
 * - If has_key == 1 and has_key_table == 0, key_table defaults to "prefix"
 *   for looking up key binding variables.
 */
typedef struct mux_format_target {
    mux_bytes buffer;
    mux_bytes key_table;
    uint64_t key;
    uint32_t has_session;
    uint32_t session_id;
    uint32_t has_window_index;
    uint32_t window_index;
    uint32_t has_window;
    uint32_t window_id;
    uint32_t has_pane;
    uint32_t pane_id;
    uint32_t has_client;
    uint32_t client_id;
    uint32_t has_buffer;
    uint32_t has_key_table;
    uint32_t has_key;
    uint32_t has_line;
    uint32_t line;
    uint32_t pad;
} mux_format_target;

/*
 * Startup settings for mux_engine_create_with_startup.
 * has_shell, has_editor and has_time_zone must be 0 or 1; pad must be 0.
 * When a has_* field is 0, the paired slice must be {NULL, 0} (default shell
 * is "/bin/sh"). time_zone sets the host fallback timezone used when TZ is not
 * set in the environment: "UTC", "GMT" or a fixed POSIX offset such as
 * "<-03>3" or "EST5". Zone names and daylight rules are not read.
 * global_environment may be NULL when
 * global_environment_count == 0; environment names must not contain '='.
 */
typedef struct mux_startup {
    mux_bytes shell;
    mux_bytes editor;
    mux_bytes time_zone;
    const mux_env_pair *global_environment;
    size_t global_environment_count;
    uint32_t has_shell;
    uint32_t has_editor;
    uint32_t has_time_zone;
    uint32_t pad;
} mux_startup;

/*
 * Static host facts supplied at creation or through mux_set_host_info.
 * has_pid, has_uid and has_start_time must be 0 or 1; when 0, the paired
 * field must be 0. pad must be 0.
 */
typedef struct mux_host_info {
    mux_bytes host;
    mux_bytes socket_path;
    mux_bytes user;
    int64_t start_time_sec;
    uint32_t pid;
    uint32_t has_pid;
    uint32_t uid;
    uint32_t has_uid;
    uint32_t has_start_time;
    uint32_t pad;
} mux_host_info;

/*
 * Mouse event for mux_submit_mouse.
 * kind is MUX_MOUSE_EVENT_*. modifiers is a bitmask of MUX_MOUSE_MOD_*.
 * encoding is MUX_MOUSE_ENCODING_SGR or MUX_MOUSE_ENCODING_LEGACY.
 * - MUX_MOUSE_EVENT_DOWN / DRAG: has_button must be 1 and button MUX_MOUSE_BUTTON_*.
 * - MUX_MOUSE_EVENT_UP: has_button is 0 (button == 0) or 1 (MUX_MOUSE_BUTTON_*).
 * - MUX_MOUSE_EVENT_MOVE / WHEEL_UP / WHEEL_DOWN: has_button and button must be 0.
 */
typedef struct mux_mouse_event {
    uint32_t x;
    uint32_t y;
    uint32_t kind;
    uint32_t has_button;
    uint32_t button;
    uint32_t modifiers;
    uint32_t encoding;
} mux_mouse_event;

/*
 * Shell integration mark for mux_submit_pane_shell_mark.
 * kind is MUX_SHELL_MARK_*.
 * - MUX_SHELL_MARK_PROMPT / COMMAND_STARTED: has_exit_status and exit_status must be 0.
 * - MUX_SHELL_MARK_COMMAND_FINISHED: has_exit_status is 0 (exit_status == 0) or 1.
 */
typedef struct mux_pane_shell_mark {
    uint32_t kind;
    uint32_t has_exit_status;
    int32_t exit_status;
} mux_pane_shell_mark;

/* Cell style data: raw tmux colour values (MUX_COLOUR_*) and MUX_ATTR_* flags. */
typedef struct mux_cell_style {
    int32_t fg;
    int32_t bg;
    int32_t us;
    uint32_t attrs;
} mux_cell_style;

/* Fixed-capacity user range name inside mux_view_range (len <= MUX_RANGE_USER_BYTES_MAX). */
typedef struct mux_range_name {
    uint32_t len;
    uint8_t bytes[16];
} mux_range_name;

/* Fill cell data for areas inside or outside the window bounds (len <= MUX_CELL_BYTES_MAX). */
typedef struct mux_fill_cell {
    uint32_t len;
    uint8_t bytes[32];
    mux_cell_style style;
} mux_fill_cell;

typedef struct mux_view_pane {
    uint32_t pane_id;
    uint32_t index;
    int32_t x;
    int32_t y;
    uint32_t width;
    uint32_t height;
    uint32_t z_order;
    uint32_t flags;
    uint32_t border_lines;
    uint32_t border_status;
    uint32_t mode_kind;
    mux_cell_style border_style;
    mux_cell_style active_border_style;
    mux_cell_style scrollbar_style;
} mux_view_pane;

typedef struct mux_view_run {
    uint32_t row;
    uint32_t col;
    uint32_t len;
    uint32_t kind;
    uint32_t pane_id;
    uint32_t has_pane;
    uint32_t pane_x;
    uint32_t pane_y;
    uint32_t border_type;
    uint32_t border_lines;
    uint32_t arrow;
    uint32_t flags;
} mux_view_run;

typedef struct mux_view_span {
    uint32_t col;
    uint32_t width;
    uint32_t text_offset;
    uint32_t text_len;
    uint32_t has_link;
    uint32_t link_offset;
    uint32_t link_len;
    uint32_t kind;
    mux_cell_style style;
} mux_view_span;

typedef struct mux_view_range {
    uint32_t start;
    uint32_t end;
    uint32_t target_kind;
    uint32_t target_id;
    mux_range_name user_name;
} mux_view_range;

typedef struct mux_view_status_line {
    uint32_t span_count;
    uint32_t range_count;
    uint32_t text_len;
    uint32_t link_len;
    uint32_t has_fill;
    int32_t fill_colour;
} mux_view_status_line;

typedef struct mux_view_pane_status {
    uint32_t pane_id;
    uint32_t row;
    uint32_t col;
    uint32_t width;
    uint32_t offset;
    uint32_t total_width;
    uint32_t is_active;
    uint32_t span_count;
    uint32_t range_count;
    uint32_t text_len;
    uint32_t link_len;
    uint32_t has_fill;
    int32_t fill_colour;
} mux_view_pane_status;

typedef struct mux_view_menu {
    uint32_t x;
    uint32_t y;
    uint32_t width;
    uint32_t height;
    uint32_t border_lines;
    uint32_t has_selected;
    uint32_t selected;
    mux_cell_style style;
    mux_cell_style selected_style;
    mux_cell_style border_style;
    uint32_t title_span_count;
    uint32_t title_text_len;
    uint32_t title_link_len;
    uint32_t row_count;
    uint32_t title_range_count;
    uint32_t title_has_fill;
    int32_t title_fill_colour;
} mux_view_menu;

typedef struct mux_view_menu_row {
    uint32_t flags;
    uint32_t span_count;
    uint32_t text_len;
    uint32_t link_len;
    mux_cell_style style;
    uint32_t range_count;
    uint32_t has_fill;
    int32_t fill_colour;
} mux_view_menu_row;

typedef struct mux_view_popup {
    uint32_t x;
    uint32_t y;
    uint32_t width;
    uint32_t height;
    uint32_t border_lines;
    mux_cell_style style;
    mux_cell_style border_style;
    uint32_t title_span_count;
    uint32_t title_text_len;
    uint32_t title_link_len;
    uint32_t title_range_count;
    uint32_t title_has_fill;
    int32_t title_fill_colour;
} mux_view_popup;

typedef struct mux_client_view {
    uint32_t client_id;
    uint32_t client_width;
    uint32_t client_height;
    uint32_t has_session;
    uint32_t session_id;
    uint32_t has_window_index;
    uint32_t window_index;
    uint32_t has_window;
    uint32_t window_id;
    uint32_t window_width;
    uint32_t window_height;
    uint32_t viewport_x;
    uint32_t viewport_y;
    uint32_t viewport_width;
    uint32_t viewport_height;
    uint32_t has_status_row;
    uint32_t status_row;
    uint32_t status_lines;
    uint32_t window_row;
    uint32_t window_area_height;
    uint32_t status_position;
    mux_cell_style status_style;
    uint32_t border_status;
    uint32_t border_lines;
    uint32_t border_indicators;
    mux_cell_style border_style;
    mux_cell_style active_border_style;
    uint32_t has_active_pane;
    uint32_t active_pane_id;
    uint32_t has_marked_pane;
    uint32_t marked_pane_id;
    uint32_t status_override_kind;
    uint32_t status_override_row;
    uint32_t status_override_x;
    uint32_t status_override_width;
    mux_cell_style status_override_style;
    uint32_t has_menu_overlay;
    uint32_t menu_client_id;
    uint32_t has_display_panes;
    uint32_t display_panes_pane_id;
    uint32_t display_panes_source_window;
    uint32_t display_panes_count;
    uint32_t display_panes_base_index;
    uint32_t pane_count;
    uint32_t run_count;
    uint32_t pane_status_count;
    uint32_t status_line_count;
    uint32_t override_span_count;
    uint32_t override_text_len;
    uint32_t override_link_len;
    uint32_t override_raw_text_len;
    uint32_t has_override_cursor_x;
    uint32_t override_cursor_x;
    mux_fill_cell inside_fill;
    mux_fill_cell outside_fill;
    uint32_t has_popup_overlay;
    uint32_t popup_client_id;
    uint32_t override_range_count;
    uint32_t override_has_fill;
    int32_t override_fill_colour;
} mux_client_view;

/* Display-panes entry flags in mux_view_display_pane_entry.flags. */
enum {
    MUX_DISPLAY_PANE_ACTIVE = 1 << 0,
    MUX_DISPLAY_PANE_FLOATING = 1 << 1,
    MUX_DISPLAY_PANE_HAS_KEY = 1 << 2,
    MUX_DISPLAY_PANE_HAS_FORMAT = 1 << 3
};

/* Client flags in mux_client_details.flags. */
enum {
    MUX_CLIENT_FLAG_ATTACHED = 1 << 0,
    MUX_CLIENT_FLAG_FOCUSED = 1 << 1,
    MUX_CLIENT_FLAG_CONTROL = 1 << 2,
    MUX_CLIENT_FLAG_IGNORESIZE = 1 << 3,
    MUX_CLIENT_FLAG_NO_DETACH_ON_DESTROY = 1 << 4,
    MUX_CLIENT_FLAG_CONTROL_NOOUTPUT = 1 << 5,
    MUX_CLIENT_FLAG_CONTROL_WAITEXIT = 1 << 6,
    MUX_CLIENT_FLAG_CONTROL_NEWLAYOUTS = 1 << 7,
    MUX_CLIENT_FLAG_CONTROL_PAUSEAFTER = 1 << 8,
    MUX_CLIENT_FLAG_READONLY = 1 << 9,
    MUX_CLIENT_FLAG_SUSPENDED = 1 << 10,
    MUX_CLIENT_FLAG_UTF8 = 1 << 11,
    MUX_CLIENT_FLAG_STATUSOFF = 1 << 12,
    MUX_CLIENT_FLAG_STATUSFORCE = 1 << 13,
    MUX_CLIENT_FLAG_SIZECHANGED = 1 << 14,
    MUX_CLIENT_FLAG_WINDOWSIZECHANGED = 1 << 15,
    MUX_CLIENT_FLAG_DETACHING = 1 << 16,
    MUX_CLIENT_FLAG_DEAD = 1 << 17,
    MUX_CLIENT_FLAG_FROZEN = 1 << 18
};

/* Client overlay presence bits in mux_client_details.overlay_flags. */
enum {
    MUX_CLIENT_OVERLAY_MENU = 1 << 0,
    MUX_CLIENT_OVERLAY_POPUP = 1 << 1,
    MUX_CLIENT_OVERLAY_PROMPT = 1 << 2,
    MUX_CLIENT_OVERLAY_MESSAGE = 1 << 3
};

/* Control-mode %output state bits in mux_control_pane_output.flags. */
enum {
    MUX_CONTROL_PANE_SHOULD_WRITE = 1 << 0,
    MUX_CONTROL_PANE_IN_SESSION = 1 << 1,
    MUX_CONTROL_PANE_CLIENT_SUPPRESSED = 1 << 2,
    MUX_CONTROL_PANE_OFF = 1 << 3,
    MUX_CONTROL_PANE_PAUSED = 1 << 4,
    MUX_CONTROL_PANE_HAS_PAUSE_AFTER = 1 << 5
};

/* Pane fact presence and status bits in mux_pane_facts.flags. */
enum {
    MUX_PANE_FACT_FLAG_HAS_CURSOR_CHAR = 1 << 0,
    MUX_PANE_FACT_FLAG_HAS_SCROLL_REGION = 1 << 1,
    MUX_PANE_FACT_FLAG_HAS_TABS = 1 << 2,
    MUX_PANE_FACT_FLAG_PIPE_OPEN = 1 << 3,
    MUX_PANE_FACT_FLAG_HAS_PIPE_PID = 1 << 4,
    MUX_PANE_FACT_FLAG_HAS_DEAD_TIME = 1 << 5,
    MUX_PANE_FACT_FLAG_HAS_LAST_THEME = 1 << 6,
    MUX_PANE_FACT_FLAG_FOCUSED = 1 << 7,
    MUX_PANE_FACT_FLAG_CMD_RUNNING = 1 << 8,
    MUX_PANE_FACT_FLAG_HAS_CMD_STATUS = 1 << 9,
    MUX_PANE_FACT_FLAG_HAS_DEAD_STATUS = 1 << 10,
    MUX_PANE_FACT_FLAG_INPUT_OFF = 1 << 11,
    MUX_PANE_FACT_FLAG_EMPTY = 1 << 12,
    MUX_PANE_FACT_FLAG_HAS_LAST_PROMPT = 1 << 13,
    MUX_PANE_FACT_FLAG_HAS_CMD_START = 1 << 14,
    MUX_PANE_FACT_FLAG_HAS_CMD_END = 1 << 15,
    MUX_PANE_FACT_FLAG_SB_AUTO_VISIBLE = 1 << 16,
    MUX_PANE_FACT_FLAG_SB_AUTO_HOVER = 1 << 17
};

/* Byte-slice field selectors for mux_read_pane_fact_bytes. */
enum {
    MUX_PANE_BYTES_TITLE = 1,
    MUX_PANE_BYTES_WORKING_DIRECTORY = 2,
    MUX_PANE_BYTES_CURRENT_COMMAND = 3,
    MUX_PANE_BYTES_CURSOR_CHARACTER = 4,
    MUX_PANE_BYTES_SEARCH_STRING = 5,
    MUX_PANE_BYTES_PATH = 6,
    MUX_PANE_BYTES_TTY = 7,
    MUX_PANE_BYTES_START_PATH = 8,
    MUX_PANE_BYTES_SHELL = 9
};

/* Clock display styles in mux_pane_clock_settings.style. */
enum {
    MUX_CLOCK_STYLE_12 = 0,
    MUX_CLOCK_STYLE_24 = 1,
    MUX_CLOCK_STYLE_12_SECONDS = 2,
    MUX_CLOCK_STYLE_24_SECONDS = 3
};

/* Byte-slice field selectors for mux_read_pane_copy_bytes. */
enum {
    MUX_PANE_COPY_BYTES_SEARCH_TEXT = 1,
    MUX_PANE_COPY_BYTES_JUMP_CHAR = 2,
    MUX_PANE_COPY_BYTES_WORD_SEPARATORS = 3,
    MUX_PANE_COPY_BYTES_POSITION_FORMAT = 4
};

/* Prompt editing modes in mux_prompt_view.mode. */
enum {
    MUX_PROMPT_MODE_EMACS = 1,
    MUX_PROMPT_MODE_VI_INSERT = 2,
    MUX_PROMPT_MODE_VI_COMMAND = 3
};

/* Prompt history types in mux_prompt_view.prompt_type. */
enum {
    MUX_PROMPT_TYPE_COMMAND = 1,
    MUX_PROMPT_TYPE_SEARCH = 2
};

/* Prompt flags in mux_prompt_view.flags. */
enum {
    MUX_PROMPT_FLAG_SINGLE = 0x0001,
    MUX_PROMPT_FLAG_NUMERIC = 0x0002,
    MUX_PROMPT_FLAG_INCREMENTAL = 0x0004,
    MUX_PROMPT_FLAG_NOFORMAT = 0x0008,
    MUX_PROMPT_FLAG_KEY = 0x0010,
    MUX_PROMPT_FLAG_ACCEPT = 0x0020,
    MUX_PROMPT_FLAG_QUOTENEXT = 0x0040,
    MUX_PROMPT_FLAG_BSPACE_EXIT = 0x0080,
    MUX_PROMPT_FLAG_NOFREEZE = 0x0100,
    MUX_PROMPT_FLAG_COMMAND_MODE = 0x0200,
    MUX_PROMPT_FLAG_IS_PANE = 0x0400,
    MUX_PROMPT_FLAG_IS_MODE = 0x0800,
    MUX_PROMPT_FLAG_EDIT_ARROWS = 0x1000
};

/* Tree sort orders in mux_tree_view.sort_order. */
enum {
    MUX_TREE_SORT_NONE = 0,
    MUX_TREE_SORT_ACTIVITY = 1,
    MUX_TREE_SORT_CREATION = 2,
    MUX_TREE_SORT_INDEX = 3,
    MUX_TREE_SORT_MODIFIER = 4,
    MUX_TREE_SORT_NAME = 5,
    MUX_TREE_SORT_ORDER = 6,
    MUX_TREE_SORT_SIZE = 7,
    MUX_TREE_SORT_Z = 8
};

/* Tree preview size modes in mux_tree_view.preview_mode. */
enum {
    MUX_TREE_PREVIEW_OFF = 0,
    MUX_TREE_PREVIEW_NORMAL = 1,
    MUX_TREE_PREVIEW_BIG = 2
};

/* Tree preview pane sub-views in mux_tree_view.preview_view. */
enum {
    MUX_TREE_PREVIEW_VIEW_PREVIEW = 0,
    MUX_TREE_PREVIEW_VIEW_INFO = 1
};

/* Tree preview payload kinds in mux_tree_view.preview_kind. */
enum {
    MUX_TREE_PREVIEW_KIND_NONE = 0,
    MUX_TREE_PREVIEW_KIND_PANE_SLOTS = 1,
    MUX_TREE_PREVIEW_KIND_LINES = 2
};

/* Tree state flags in mux_tree_view.flags. */
enum {
    MUX_TREE_FLAG_SORT_REVERSED = 1 << 0,
    MUX_TREE_FLAG_PREVIEW_VISIBLE = 1 << 1,
    MUX_TREE_FLAG_PREVIEW_SCROLL_LEFT = 1 << 2,
    MUX_TREE_FLAG_PREVIEW_SCROLL_RIGHT = 1 << 3,
    MUX_TREE_FLAG_FILTER_ACTIVE = 1 << 4,
    MUX_TREE_FLAG_FILTER_NO_MATCHES = 1 << 5,
    MUX_TREE_FLAG_SEARCH_ACTIVE = 1 << 6,
    MUX_TREE_FLAG_SEARCH_BACKWARD = 1 << 7,
    MUX_TREE_FLAG_SEARCH_ICASE = 1 << 8,
    MUX_TREE_FLAG_HAS_PROMPT = 1 << 9,
    MUX_TREE_FLAG_PROMPT_TOP = 1 << 10,
    MUX_TREE_FLAG_HELP_VISIBLE = 1 << 11,
    MUX_TREE_FLAG_HIDE_PREVIEW_THIS_PANE = 1 << 12,
    MUX_TREE_FLAG_PREVIEW_STATUS_TOP = 1 << 13,
    MUX_TREE_FLAG_WAITING_VISIBLE = 1 << 14
};

/* Tree row flags in mux_tree_view_row.flags. */
enum {
    MUX_TREE_ROW_SELECTED = 1 << 0,
    MUX_TREE_ROW_TAGGED = 1 << 1,
    MUX_TREE_ROW_EXPANDED = 1 << 2,
    MUX_TREE_ROW_HAS_CHILDREN = 1 << 3
};

/* Tree preview slot flags in mux_tree_preview_slot.flags. */
enum {
    MUX_TREE_SLOT_ACTIVE = 1 << 0,
    MUX_TREE_SLOT_HIDE_CONTENT = 1 << 1,
    MUX_TREE_SLOT_HAS_LABEL = 1 << 2,
    MUX_TREE_SLOT_HAS_PANE = 1 << 3,
    MUX_TREE_SLOT_HAS_WINDOW = 1 << 4,
    MUX_TREE_SLOT_HAS_WINDOW_INDEX = 1 << 5,
    MUX_TREE_SLOT_HAS_SESSION = 1 << 6,
    MUX_TREE_SLOT_HAS_CLIENT = 1 << 7
};

typedef struct mux_view_display_panes {
    uint32_t pane_id;
    uint32_t source_window;
    uint32_t pane_count;
    uint32_t base_index;
    uint32_t width;
    uint32_t height;
    uint32_t entry_count;
    int32_t colour;
    int32_t active_colour;
    mux_cell_style border_style;
} mux_view_display_panes;

typedef struct mux_view_display_pane_entry {
    uint32_t pane_id;
    uint32_t number;
    uint32_t key_byte;
    uint32_t x;
    uint32_t y;
    uint32_t width;
    uint32_t height;
    uint32_t flags;
    int32_t colour;
    mux_cell_style style;
    uint32_t format_span_count;
    uint32_t format_text_len;
    uint32_t format_link_len;
    uint32_t format_range_count;
    uint32_t format_has_fill;
    int32_t format_fill_colour;
} mux_view_display_pane_entry;

typedef struct mux_session_info {
    uint32_t id;
    uint32_t window_count;
    uint32_t current_window_index;
    uint32_t has_last_window_index;
    uint32_t last_window_index;
    uint32_t attached_count;
    uint32_t default_width;
    uint32_t default_height;
    uint32_t name_len;
    uint32_t has_group;
    uint32_t group_len;
    uint32_t pad;
    int64_t created_sec;
    int64_t activity_sec;
} mux_session_info;

typedef struct mux_client_details {
    uint32_t id;
    uint32_t kind;
    uint32_t has_session;
    uint32_t session_id;
    uint32_t has_last_session;
    uint32_t last_session_id;
    uint32_t width;
    uint32_t height;
    uint32_t cell_width;
    uint32_t cell_height;
    uint32_t flags;
    uint32_t features;
    uint32_t has_theme;
    uint32_t theme;
    uint32_t has_pan_window;
    uint32_t pan_window_id;
    uint32_t pan_ox;
    uint32_t pan_oy;
    uint32_t pan_oox;
    uint32_t pan_ooy;
    uint32_t pan_osx;
    uint32_t pan_osy;
    uint32_t pan_oflag;
    uint32_t overlay_flags;
    uint32_t name_len;
    uint32_t tty_len;
    uint32_t key_table_len;
    uint32_t message_len;
    int64_t created_sec;
    int64_t activity_sec;
    int64_t activity_usec;
} mux_client_details;

typedef struct mux_control_pane_output {
    uint32_t flags;
    uint32_t pause_after_ms;
} mux_control_pane_output;

typedef struct mux_pane_facts {
    uint32_t pane_id;
    uint32_t current_pid;
    uint32_t alternate_screen;
    uint32_t mouse_modes;
    uint32_t terminal_modes;
    uint32_t flags;
    uint32_t pipe_pid;
    uint32_t last_theme;
    int32_t cmd_status;
    uint32_t dead_exit_kind;
    int32_t dead_exit_code;
    uint32_t tabs_count;
    uint32_t title_len;
    uint32_t working_directory_len;
    uint32_t current_command_len;
    uint32_t cursor_character_len;
    uint32_t search_string_len;
    uint32_t path_len;
    uint32_t tty_len;
    uint32_t start_path_len;
    uint32_t shell_len;
    uint32_t sb_slider_y;
    uint32_t sb_slider_h;
    uint32_t start_command_count;
    int64_t dead_time_sec;
    int64_t last_prompt_sec;
    int64_t cmd_start_sec;
    int64_t cmd_end_sec;
    uint64_t last_activity_ms;
    uint64_t last_bell_ms;
    mux_pane_key_modes key_modes;
    mux_pane_history history;
    mux_pane_output output;
    mux_pane_cursor cursor;
    mux_pane_progress_bar progress_bar;
    mux_pane_colours colours;
    mux_pane_scroll_region scroll_region;
} mux_pane_facts;

typedef struct mux_pane_mode {
    uint32_t top_mode;
    uint32_t depth;
    uint32_t has_prompt;
} mux_pane_mode;

typedef struct mux_pane_clock_settings {
    int32_t colour;
    uint32_t style;
} mux_pane_clock_settings;

typedef struct mux_pane_copy_settings {
    uint32_t source_pane_id;
    uint32_t repeat_prefix;
    uint32_t source;
    uint32_t mode_keys;
    uint32_t cursor_drag;
    uint32_t line_selection;
    uint32_t selection_mode;
    uint32_t flags;
    uint32_t wrap_search;
    uint32_t line_numbers;
    uint32_t line_numbers_option;
    uint32_t recentre_state;
    uint32_t search_direction;
    uint32_t search_last_direction;
    uint32_t search_kind;
    uint32_t jump_kind;
    uint32_t search_text_len;
    uint32_t jump_char_len;
    uint32_t word_separators_len;
    uint32_t position_format_len;
    mux_cell_style mode_style;
    mux_cell_style selection_style;
    mux_cell_style match_style;
    mux_cell_style current_match_style;
    mux_cell_style mark_style;
    mux_cell_style position_style;
    mux_cell_style line_number_style;
    mux_cell_style current_line_number_style;
    mux_cell_style current_line_style;
} mux_pane_copy_settings;

typedef struct mux_prompt_view {
    uint32_t owner_is_pane;
    uint32_t owner_id;
    uint32_t row;
    uint32_t area_x;
    uint32_t area_width;
    uint32_t cursor;
    uint32_t cursor_column;
    uint32_t mode;
    uint32_t prompt_type;
    uint32_t flags;
    mux_cell_style style;
    uint32_t label_len;
    uint32_t text_len;
    uint32_t rendered_len;
    uint32_t span_count;
    uint32_t span_text_len;
    uint32_t span_link_len;
    uint32_t range_count;
    uint32_t has_fill;
    int32_t fill_colour;
} mux_prompt_view;

/*
 * Tree chooser view header returned by mux_build_pane_tree_view and
 * mux_build_pane_tree_view_with_facts.
 *
 * Editor waiting box: when MUX_TREE_FLAG_WAITING_VISIBLE is set in flags, the
 * chooser (choose-buffer or customize-mode) is waiting for an external editor
 * and the pane is large enough for the box. Draw on top of the rows, preview
 * and help overlay: a default-line box of size waiting_box_width x
 * waiting_box_height at (waiting_box_x, waiting_box_y) using waiting_style,
 * clear the interior row at (waiting_box_x + 1, waiting_box_y + 1) for
 * waiting_box_width - 2 cells using waiting_style.bg, and draw the
 * waiting_text_len plain ASCII bytes read through mux_tree_view_waiting_text
 * at (waiting_text_x, waiting_text_y) clipped to waiting_box_width - 2 columns
 * using waiting_style. When MUX_TREE_FLAG_WAITING_VISIBLE is clear,
 * waiting_box_*, waiting_text_x, waiting_text_y and waiting_text_len are 0,
 * waiting_style is the default cell style, and mux_tree_view_waiting_text
 * returns MUX_ABSENT.
 */
typedef struct mux_tree_view {
    uint32_t pane_id;
    uint32_t mode_kind;
    uint32_t width;
    uint32_t height;
    uint32_t list_height;
    uint32_t total_lines;
    uint32_t offset;
    uint32_t has_current;
    uint32_t current;
    uint32_t tagged_count;
    uint32_t sort_order;
    uint32_t preview_mode;
    uint32_t preview_view;
    uint32_t preview_kind;
    uint32_t flags;
    uint32_t preview_box_x;
    uint32_t preview_box_y;
    uint32_t preview_box_width;
    uint32_t preview_box_height;
    uint32_t preview_inner_x;
    uint32_t preview_inner_y;
    uint32_t preview_inner_width;
    uint32_t preview_inner_height;
    uint32_t help_box_x;
    uint32_t help_box_y;
    uint32_t help_box_width;
    uint32_t help_box_height;
    uint32_t row_count;
    uint32_t filter_len;
    uint32_t search_len;
    uint32_t preview_title_len;
    uint32_t preview_slot_count;
    uint32_t preview_line_count;
    uint32_t help_line_count;
    mux_cell_style selection_style;
    mux_cell_style border_style;
    uint32_t waiting_box_x;
    uint32_t waiting_box_y;
    uint32_t waiting_box_width;
    uint32_t waiting_box_height;
    uint32_t waiting_text_x;
    uint32_t waiting_text_y;
    uint32_t waiting_text_len;
    mux_cell_style waiting_style;
} mux_tree_view;

typedef struct mux_tree_view_row {
    uint32_t line_index;
    uint32_t depth;
    uint32_t flags;
    uint32_t span_count;
    uint32_t text_len;
    uint32_t link_len;
    uint32_t range_count;
    uint32_t has_fill;
    int32_t fill_colour;
} mux_tree_view_row;

typedef struct mux_tree_preview_slot {
    uint32_t x;
    uint32_t y;
    uint32_t width;
    uint32_t height;
    uint32_t flags;
    uint32_t pane_id;
    uint32_t window_id;
    uint32_t window_index;
    uint32_t session_id;
    uint32_t client_id;
    mux_cell_style border_style;
    mux_cell_style label_style;
    uint32_t label_span_count;
    uint32_t label_text_len;
    uint32_t label_link_len;
    uint32_t label_range_count;
    uint32_t label_has_fill;
    int32_t label_fill_colour;
} mux_tree_preview_slot;

typedef struct mux_switch_view {
    uint32_t pane_id;
    uint32_t width;
    uint32_t height;
    uint32_t total_matches;
    uint32_t offset;
    uint32_t current;
    uint32_t row_count;
    uint32_t filter_len;
    mux_cell_style mode_style;
    mux_cell_style match_style;
} mux_switch_view;

typedef struct mux_switch_view_row {
    uint32_t match_index;
    uint32_t session_id;
    uint32_t has_window_index;
    uint32_t window_index;
    uint32_t is_selected;
    uint32_t span_count;
    uint32_t text_len;
    uint32_t link_len;
    uint32_t range_count;
    uint32_t has_fill;
    int32_t fill_colour;
} mux_switch_view_row;

/* Compile-time layout and field-type assertions. */

MUX_STATIC_ASSERT(pointer_size, sizeof(const uint8_t *) == sizeof(size_t));
MUX_ASSERT_ALIGN_EQ(pointer_align, const uint8_t *, size_t);
MUX_ASSERT_ALIGN_GE(u64_align_ge_size, uint64_t, size_t);

MUX_STATIC_ASSERT(limits_size, sizeof(mux_limits) == 24);
MUX_ASSERT_ALIGN(limits_align, mux_limits, 4);
MUX_STATIC_ASSERT(limits_sessions_offset, offsetof(mux_limits, sessions) == 0);
MUX_STATIC_ASSERT(limits_windows_offset, offsetof(mux_limits, windows) == 4);
MUX_STATIC_ASSERT(limits_links_offset, offsetof(mux_limits, links) == 8);
MUX_STATIC_ASSERT(limits_panes_offset, offsetof(mux_limits, panes) == 12);
MUX_STATIC_ASSERT(limits_panes_per_window_offset, offsetof(mux_limits, panes_per_window) == 16);
MUX_STATIC_ASSERT(limits_queue_depth_offset, offsetof(mux_limits, queue_depth) == 20);
MUX_ASSERT_FIELD_TYPE(limits_sessions_type, mux_limits, sessions, uint32_t);
MUX_ASSERT_FIELD_TYPE(limits_windows_type, mux_limits, windows, uint32_t);
MUX_ASSERT_FIELD_TYPE(limits_links_type, mux_limits, links, uint32_t);
MUX_ASSERT_FIELD_TYPE(limits_panes_type, mux_limits, panes, uint32_t);
MUX_ASSERT_FIELD_TYPE(limits_panes_per_window_type, mux_limits, panes_per_window, uint32_t);
MUX_ASSERT_FIELD_TYPE(limits_queue_depth_type, mux_limits, queue_depth, uint32_t);

MUX_STATIC_ASSERT(bytes_size, sizeof(mux_bytes) == 2 * sizeof(size_t));
MUX_ASSERT_ALIGN_EQ(bytes_align, mux_bytes, size_t);
MUX_STATIC_ASSERT(bytes_data_offset, offsetof(mux_bytes, data) == 0);
MUX_STATIC_ASSERT(bytes_len_offset, offsetof(mux_bytes, len) == sizeof(size_t));
MUX_ASSERT_FIELD_TYPE(bytes_data_type, mux_bytes, data, const uint8_t *);
MUX_ASSERT_FIELD_TYPE(bytes_len_type, mux_bytes, len, size_t);

MUX_STATIC_ASSERT(env_pair_size, sizeof(mux_env_pair) == 4 * sizeof(size_t));
MUX_ASSERT_ALIGN_EQ(env_pair_align, mux_env_pair, size_t);
MUX_STATIC_ASSERT(env_pair_name_offset, offsetof(mux_env_pair, name) == 0);
MUX_STATIC_ASSERT(env_pair_value_offset, offsetof(mux_env_pair, value) == 2 * sizeof(size_t));
MUX_ASSERT_FIELD_TYPE(env_pair_name_type, mux_env_pair, name, mux_bytes);
MUX_ASSERT_FIELD_TYPE(env_pair_value_type, mux_env_pair, value, mux_bytes);

MUX_STATIC_ASSERT(caller_size, sizeof(mux_caller) == 6 * sizeof(size_t) + 16);
MUX_ASSERT_ALIGN_EQ(caller_align, mux_caller, size_t);
MUX_STATIC_ASSERT(caller_directory_offset, offsetof(mux_caller, directory) == 0);
MUX_STATIC_ASSERT(caller_home_offset, offsetof(mux_caller, home) == 2 * sizeof(size_t));
MUX_STATIC_ASSERT(caller_environment_offset,
                  offsetof(mux_caller, environment) == 4 * sizeof(size_t));
MUX_STATIC_ASSERT(caller_environment_count_offset,
                  offsetof(mux_caller, environment_count) == 5 * sizeof(size_t));
MUX_STATIC_ASSERT(caller_client_id_offset,
                  offsetof(mux_caller, client_id) == 6 * sizeof(size_t));
MUX_STATIC_ASSERT(caller_has_client_offset,
                  offsetof(mux_caller, has_client) == 6 * sizeof(size_t) + 4);
MUX_STATIC_ASSERT(caller_has_directory_offset,
                  offsetof(mux_caller, has_directory) == 6 * sizeof(size_t) + 8);
MUX_STATIC_ASSERT(caller_has_home_offset,
                  offsetof(mux_caller, has_home) == 6 * sizeof(size_t) + 12);
MUX_ASSERT_FIELD_TYPE(caller_directory_type, mux_caller, directory, mux_bytes);
MUX_ASSERT_FIELD_TYPE(caller_home_type, mux_caller, home, mux_bytes);
MUX_ASSERT_FIELD_TYPE(caller_environment_type, mux_caller, environment, const mux_env_pair *);
MUX_ASSERT_FIELD_TYPE(caller_environment_count_type, mux_caller, environment_count, size_t);
MUX_ASSERT_FIELD_TYPE(caller_client_id_type, mux_caller, client_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(caller_has_client_type, mux_caller, has_client, uint32_t);
MUX_ASSERT_FIELD_TYPE(caller_has_directory_type, mux_caller, has_directory, uint32_t);
MUX_ASSERT_FIELD_TYPE(caller_has_home_type, mux_caller, has_home, uint32_t);

MUX_STATIC_ASSERT(client_connect_size, sizeof(mux_client_connect) == 6 * sizeof(size_t) + 48);
MUX_ASSERT_ALIGN_EQ(client_connect_align, mux_client_connect, size_t);
MUX_STATIC_ASSERT(client_connect_name_offset, offsetof(mux_client_connect, name) == 0);
MUX_STATIC_ASSERT(client_connect_tty_offset,
                  offsetof(mux_client_connect, tty) == 2 * sizeof(size_t));
MUX_STATIC_ASSERT(client_connect_peer_user_offset,
                  offsetof(mux_client_connect, peer_user) == 4 * sizeof(size_t));
MUX_STATIC_ASSERT(client_connect_kind_offset,
                  offsetof(mux_client_connect, kind) == 6 * sizeof(size_t));
MUX_STATIC_ASSERT(client_connect_has_session_offset,
                  offsetof(mux_client_connect, has_session) == 6 * sizeof(size_t) + 4);
MUX_STATIC_ASSERT(client_connect_session_id_offset,
                  offsetof(mux_client_connect, session_id) == 6 * sizeof(size_t) + 8);
MUX_STATIC_ASSERT(client_connect_width_offset,
                  offsetof(mux_client_connect, width) == 6 * sizeof(size_t) + 12);
MUX_STATIC_ASSERT(client_connect_height_offset,
                  offsetof(mux_client_connect, height) == 6 * sizeof(size_t) + 16);
MUX_STATIC_ASSERT(client_connect_features_offset,
                  offsetof(mux_client_connect, features) == 6 * sizeof(size_t) + 20);
MUX_STATIC_ASSERT(client_connect_peer_kind_offset,
                  offsetof(mux_client_connect, peer_kind) == 6 * sizeof(size_t) + 24);
MUX_STATIC_ASSERT(client_connect_peer_uid_offset,
                  offsetof(mux_client_connect, peer_uid) == 6 * sizeof(size_t) + 28);
MUX_STATIC_ASSERT(client_connect_has_peer_gid_offset,
                  offsetof(mux_client_connect, has_peer_gid) == 6 * sizeof(size_t) + 32);
MUX_STATIC_ASSERT(client_connect_peer_gid_offset,
                  offsetof(mux_client_connect, peer_gid) == 6 * sizeof(size_t) + 36);
MUX_STATIC_ASSERT(client_connect_has_peer_user_offset,
                  offsetof(mux_client_connect, has_peer_user) == 6 * sizeof(size_t) + 40);
MUX_STATIC_ASSERT(client_connect_pad_offset,
                  offsetof(mux_client_connect, pad) == 6 * sizeof(size_t) + 44);
MUX_ASSERT_FIELD_TYPE(client_connect_name_type, mux_client_connect, name, mux_bytes);
MUX_ASSERT_FIELD_TYPE(client_connect_tty_type, mux_client_connect, tty, mux_bytes);
MUX_ASSERT_FIELD_TYPE(client_connect_peer_user_type, mux_client_connect, peer_user, mux_bytes);
MUX_ASSERT_FIELD_TYPE(client_connect_kind_type, mux_client_connect, kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_connect_has_session_type, mux_client_connect, has_session, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_connect_session_id_type, mux_client_connect, session_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_connect_width_type, mux_client_connect, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_connect_height_type, mux_client_connect, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_connect_features_type, mux_client_connect, features, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_connect_peer_kind_type, mux_client_connect, peer_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_connect_peer_uid_type, mux_client_connect, peer_uid, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_connect_has_peer_gid_type, mux_client_connect, has_peer_gid, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_connect_peer_gid_type, mux_client_connect, peer_gid, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_connect_has_peer_user_type, mux_client_connect, has_peer_user, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_connect_pad_type, mux_client_connect, pad, uint32_t);

MUX_STATIC_ASSERT(account_name_answer_size,
                  sizeof(mux_account_name_answer) == 2 * sizeof(size_t) + 8);
MUX_ASSERT_ALIGN_EQ(account_name_answer_align, mux_account_name_answer, size_t);
MUX_STATIC_ASSERT(account_name_answer_name_offset,
                  offsetof(mux_account_name_answer, name) == 0);
MUX_STATIC_ASSERT(account_name_answer_found_offset,
                  offsetof(mux_account_name_answer, found) == 2 * sizeof(size_t));
MUX_STATIC_ASSERT(account_name_answer_pad_offset,
                  offsetof(mux_account_name_answer, pad) == 2 * sizeof(size_t) + 4);
MUX_ASSERT_FIELD_TYPE(account_name_answer_name_type, mux_account_name_answer, name, mux_bytes);
MUX_ASSERT_FIELD_TYPE(account_name_answer_found_type, mux_account_name_answer, found, uint32_t);
MUX_ASSERT_FIELD_TYPE(account_name_answer_pad_type, mux_account_name_answer, pad, uint32_t);

MUX_STATIC_ASSERT(pane_key_modes_size, sizeof(mux_pane_key_modes) == 32);
MUX_ASSERT_ALIGN_EQ(pane_key_modes_align, mux_pane_key_modes, uint64_t);
MUX_STATIC_ASSERT(pane_key_modes_cursor_keys_offset,
                  offsetof(mux_pane_key_modes, cursor_keys) == 0);
MUX_STATIC_ASSERT(pane_key_modes_keypad_offset, offsetof(mux_pane_key_modes, keypad) == 4);
MUX_STATIC_ASSERT(pane_key_modes_bracketed_paste_offset,
                  offsetof(mux_pane_key_modes, bracketed_paste) == 8);
MUX_STATIC_ASSERT(pane_key_modes_extended_keys_offset,
                  offsetof(mux_pane_key_modes, extended_keys) == 12);
MUX_STATIC_ASSERT(pane_key_modes_extended_keys_format_offset,
                  offsetof(mux_pane_key_modes, extended_keys_format) == 16);
MUX_STATIC_ASSERT(pane_key_modes_pad_offset, offsetof(mux_pane_key_modes, pad) == 20);
MUX_STATIC_ASSERT(pane_key_modes_backspace_offset, offsetof(mux_pane_key_modes, backspace) == 24);
MUX_ASSERT_FIELD_TYPE(pane_key_modes_cursor_keys_type, mux_pane_key_modes, cursor_keys, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_key_modes_keypad_type, mux_pane_key_modes, keypad, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_key_modes_bracketed_paste_type,
                      mux_pane_key_modes, bracketed_paste, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_key_modes_extended_keys_type,
                      mux_pane_key_modes, extended_keys, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_key_modes_extended_keys_format_type,
                      mux_pane_key_modes, extended_keys_format, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_key_modes_pad_type, mux_pane_key_modes, pad, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_key_modes_backspace_type, mux_pane_key_modes, backspace, uint64_t);

MUX_STATIC_ASSERT(pane_cursor_size, sizeof(mux_pane_cursor) == 48);
MUX_ASSERT_ALIGN(pane_cursor_align, mux_pane_cursor, 4);
MUX_STATIC_ASSERT(pane_cursor_x_offset, offsetof(mux_pane_cursor, x) == 0);
MUX_STATIC_ASSERT(pane_cursor_y_offset, offsetof(mux_pane_cursor, y) == 4);
MUX_STATIC_ASSERT(pane_cursor_visible_offset, offsetof(mux_pane_cursor, visible) == 8);
MUX_STATIC_ASSERT(pane_cursor_saved_x_offset, offsetof(mux_pane_cursor, saved_x) == 12);
MUX_STATIC_ASSERT(pane_cursor_saved_y_offset, offsetof(mux_pane_cursor, saved_y) == 16);
MUX_STATIC_ASSERT(pane_cursor_blinking_offset, offsetof(mux_pane_cursor, blinking) == 20);
MUX_STATIC_ASSERT(pane_cursor_blinking_set_offset, offsetof(mux_pane_cursor, blinking_set) == 24);
MUX_STATIC_ASSERT(pane_cursor_very_visible_offset, offsetof(mux_pane_cursor, very_visible) == 28);
MUX_STATIC_ASSERT(pane_cursor_shape_offset, offsetof(mux_pane_cursor, shape) == 32);
MUX_STATIC_ASSERT(pane_cursor_has_colour_offset, offsetof(mux_pane_cursor, has_colour) == 36);
MUX_STATIC_ASSERT(pane_cursor_colour_offset, offsetof(mux_pane_cursor, colour) == 40);
MUX_STATIC_ASSERT(pane_cursor_pad_offset, offsetof(mux_pane_cursor, pad) == 44);
MUX_ASSERT_FIELD_TYPE(pane_cursor_x_type, mux_pane_cursor, x, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_cursor_y_type, mux_pane_cursor, y, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_cursor_visible_type, mux_pane_cursor, visible, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_cursor_saved_x_type, mux_pane_cursor, saved_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_cursor_saved_y_type, mux_pane_cursor, saved_y, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_cursor_blinking_type, mux_pane_cursor, blinking, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_cursor_blinking_set_type, mux_pane_cursor, blinking_set, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_cursor_very_visible_type, mux_pane_cursor, very_visible, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_cursor_shape_type, mux_pane_cursor, shape, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_cursor_has_colour_type, mux_pane_cursor, has_colour, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_cursor_colour_type, mux_pane_cursor, colour, int32_t);
MUX_ASSERT_FIELD_TYPE(pane_cursor_pad_type, mux_pane_cursor, pad, uint32_t);

MUX_STATIC_ASSERT(pane_history_size, sizeof(mux_pane_history) == 40);
MUX_ASSERT_ALIGN_EQ(pane_history_align, mux_pane_history, uint64_t);
MUX_STATIC_ASSERT(pane_history_size_offset, offsetof(mux_pane_history, size) == 0);
MUX_STATIC_ASSERT(pane_history_copy_offset_offset, offsetof(mux_pane_history, copy_offset) == 4);
MUX_STATIC_ASSERT(pane_history_copy_size_offset, offsetof(mux_pane_history, copy_size) == 8);
MUX_STATIC_ASSERT(pane_history_in_copy_offset, offsetof(mux_pane_history, in_copy) == 12);
MUX_STATIC_ASSERT(pane_history_bytes_offset, offsetof(mux_pane_history, bytes) == 16);
MUX_STATIC_ASSERT(pane_history_added_offset, offsetof(mux_pane_history, added) == 24);
MUX_STATIC_ASSERT(pane_history_collected_offset, offsetof(mux_pane_history, collected) == 28);
MUX_STATIC_ASSERT(pane_history_generation_offset, offsetof(mux_pane_history, generation) == 32);
MUX_STATIC_ASSERT(pane_history_pad_offset, offsetof(mux_pane_history, pad) == 36);
MUX_ASSERT_FIELD_TYPE(pane_history_size_type, mux_pane_history, size, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_history_copy_offset_type, mux_pane_history, copy_offset, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_history_copy_size_type, mux_pane_history, copy_size, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_history_in_copy_type, mux_pane_history, in_copy, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_history_bytes_type, mux_pane_history, bytes, uint64_t);
MUX_ASSERT_FIELD_TYPE(pane_history_added_type, mux_pane_history, added, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_history_collected_type, mux_pane_history, collected, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_history_generation_type, mux_pane_history, generation, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_history_pad_type, mux_pane_history, pad, uint32_t);

MUX_STATIC_ASSERT(pane_progress_bar_size, sizeof(mux_pane_progress_bar) == 8);
MUX_ASSERT_ALIGN(pane_progress_bar_align, mux_pane_progress_bar, 4);
MUX_STATIC_ASSERT(pane_progress_bar_state_offset, offsetof(mux_pane_progress_bar, state) == 0);
MUX_STATIC_ASSERT(pane_progress_bar_progress_offset,
                  offsetof(mux_pane_progress_bar, progress) == 4);
MUX_ASSERT_FIELD_TYPE(pane_progress_bar_state_type, mux_pane_progress_bar, state, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_progress_bar_progress_type, mux_pane_progress_bar, progress, uint32_t);

MUX_STATIC_ASSERT(pane_colours_size, sizeof(mux_pane_colours) == 8);
MUX_ASSERT_ALIGN(pane_colours_align, mux_pane_colours, 4);
MUX_STATIC_ASSERT(pane_colours_fg_offset, offsetof(mux_pane_colours, fg) == 0);
MUX_STATIC_ASSERT(pane_colours_bg_offset, offsetof(mux_pane_colours, bg) == 4);
MUX_ASSERT_FIELD_TYPE(pane_colours_fg_type, mux_pane_colours, fg, int32_t);
MUX_ASSERT_FIELD_TYPE(pane_colours_bg_type, mux_pane_colours, bg, int32_t);

MUX_STATIC_ASSERT(pane_scroll_region_size, sizeof(mux_pane_scroll_region) == 8);
MUX_ASSERT_ALIGN(pane_scroll_region_align, mux_pane_scroll_region, 4);
MUX_STATIC_ASSERT(pane_scroll_region_upper_offset, offsetof(mux_pane_scroll_region, upper) == 0);
MUX_STATIC_ASSERT(pane_scroll_region_lower_offset, offsetof(mux_pane_scroll_region, lower) == 4);
MUX_ASSERT_FIELD_TYPE(pane_scroll_region_upper_type, mux_pane_scroll_region, upper, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_scroll_region_lower_type, mux_pane_scroll_region, lower, uint32_t);

MUX_STATIC_ASSERT(pane_output_size, sizeof(mux_pane_output) == 16);
MUX_ASSERT_ALIGN_EQ(pane_output_align, mux_pane_output, uint64_t);
MUX_STATIC_ASSERT(pane_output_generation_offset, offsetof(mux_pane_output, generation) == 0);
MUX_STATIC_ASSERT(pane_output_unseen_changes_offset,
                  offsetof(mux_pane_output, unseen_changes) == 8);
MUX_STATIC_ASSERT(pane_output_pad_offset, offsetof(mux_pane_output, pad) == 12);
MUX_ASSERT_FIELD_TYPE(pane_output_generation_type, mux_pane_output, generation, uint64_t);
MUX_ASSERT_FIELD_TYPE(pane_output_unseen_changes_type, mux_pane_output, unseen_changes, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_output_pad_type, mux_pane_output, pad, uint32_t);

MUX_STATIC_ASSERT(pane_fact_size, sizeof(mux_pane_fact) == 168 + 4 * sizeof(size_t));
MUX_ASSERT_ALIGN_EQ(pane_fact_align, mux_pane_fact, uint64_t);
MUX_STATIC_ASSERT(pane_fact_kind_offset, offsetof(mux_pane_fact, kind) == 0);
MUX_STATIC_ASSERT(pane_fact_value_offset, offsetof(mux_pane_fact, value) == 4);
MUX_STATIC_ASSERT(pane_fact_bytes_offset, offsetof(mux_pane_fact, bytes) == 8);
MUX_STATIC_ASSERT(pane_fact_tabs_offset,
                  offsetof(mux_pane_fact, tabs) == 8 + 2 * sizeof(size_t));
MUX_STATIC_ASSERT(pane_fact_tabs_count_offset,
                  offsetof(mux_pane_fact, tabs_count) == 8 + 3 * sizeof(size_t));
MUX_STATIC_ASSERT(pane_fact_key_modes_offset,
                  offsetof(mux_pane_fact, key_modes) == 8 + 4 * sizeof(size_t));
MUX_STATIC_ASSERT(pane_fact_cursor_offset,
                  offsetof(mux_pane_fact, cursor) == 40 + 4 * sizeof(size_t));
MUX_STATIC_ASSERT(pane_fact_history_offset,
                  offsetof(mux_pane_fact, history) == 88 + 4 * sizeof(size_t));
MUX_STATIC_ASSERT(pane_fact_progress_bar_offset,
                  offsetof(mux_pane_fact, progress_bar) == 128 + 4 * sizeof(size_t));
MUX_STATIC_ASSERT(pane_fact_colours_offset,
                  offsetof(mux_pane_fact, colours) == 136 + 4 * sizeof(size_t));
MUX_STATIC_ASSERT(pane_fact_scroll_region_offset,
                  offsetof(mux_pane_fact, scroll_region) == 144 + 4 * sizeof(size_t));
MUX_STATIC_ASSERT(pane_fact_output_offset,
                  offsetof(mux_pane_fact, output) == 152 + 4 * sizeof(size_t));
MUX_ASSERT_FIELD_TYPE(pane_fact_kind_type, mux_pane_fact, kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_value_type, mux_pane_fact, value, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_bytes_type, mux_pane_fact, bytes, mux_bytes);
MUX_ASSERT_FIELD_TYPE(pane_fact_tabs_type, mux_pane_fact, tabs, const uint32_t *);
MUX_ASSERT_FIELD_TYPE(pane_fact_tabs_count_type, mux_pane_fact, tabs_count, size_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_key_modes_type, mux_pane_fact, key_modes, mux_pane_key_modes);
MUX_ASSERT_FIELD_TYPE(pane_fact_cursor_type, mux_pane_fact, cursor, mux_pane_cursor);
MUX_ASSERT_FIELD_TYPE(pane_fact_history_type, mux_pane_fact, history, mux_pane_history);
MUX_ASSERT_FIELD_TYPE(pane_fact_progress_bar_type,
                      mux_pane_fact, progress_bar, mux_pane_progress_bar);
MUX_ASSERT_FIELD_TYPE(pane_fact_colours_type, mux_pane_fact, colours, mux_pane_colours);
MUX_ASSERT_FIELD_TYPE(pane_fact_scroll_region_type,
                      mux_pane_fact, scroll_region, mux_pane_scroll_region);
MUX_ASSERT_FIELD_TYPE(pane_fact_output_type, mux_pane_fact, output, mux_pane_output);

MUX_STATIC_ASSERT(popup_fact_size, sizeof(mux_popup_fact) == 40);
MUX_ASSERT_ALIGN_EQ(popup_fact_align, mux_popup_fact, uint64_t);
MUX_STATIC_ASSERT(popup_fact_kind_offset, offsetof(mux_popup_fact, kind) == 0);
MUX_STATIC_ASSERT(popup_fact_mouse_modes_offset, offsetof(mux_popup_fact, mouse_modes) == 4);
MUX_STATIC_ASSERT(popup_fact_key_modes_offset, offsetof(mux_popup_fact, key_modes) == 8);
MUX_ASSERT_FIELD_TYPE(popup_fact_kind_type, mux_popup_fact, kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(popup_fact_mouse_modes_type, mux_popup_fact, mouse_modes, uint32_t);
MUX_ASSERT_FIELD_TYPE(popup_fact_key_modes_type, mux_popup_fact, key_modes, mux_pane_key_modes);

MUX_STATIC_ASSERT(capture_pane_request_size, sizeof(mux_capture_pane_request) == 60);
MUX_ASSERT_ALIGN(capture_pane_request_align, mux_capture_pane_request, 4);
MUX_STATIC_ASSERT(capture_pane_request_source_kind_offset,
                  offsetof(mux_capture_pane_request, source_kind) == 0);
MUX_STATIC_ASSERT(capture_pane_request_screen_offset,
                  offsetof(mux_capture_pane_request, screen) == 4);
MUX_STATIC_ASSERT(capture_pane_request_content_offset,
                  offsetof(mux_capture_pane_request, content) == 8);
MUX_STATIC_ASSERT(capture_pane_request_start_kind_offset,
                  offsetof(mux_capture_pane_request, start_kind) == 12);
MUX_STATIC_ASSERT(capture_pane_request_start_line_offset,
                  offsetof(mux_capture_pane_request, start_line) == 16);
MUX_STATIC_ASSERT(capture_pane_request_end_kind_offset,
                  offsetof(mux_capture_pane_request, end_kind) == 20);
MUX_STATIC_ASSERT(capture_pane_request_end_line_offset,
                  offsetof(mux_capture_pane_request, end_line) == 24);
MUX_STATIC_ASSERT(capture_pane_request_sequences_offset,
                  offsetof(mux_capture_pane_request, sequences) == 28);
MUX_STATIC_ASSERT(capture_pane_request_escape_offset,
                  offsetof(mux_capture_pane_request, escape) == 32);
MUX_STATIC_ASSERT(capture_pane_request_line_numbers_offset,
                  offsetof(mux_capture_pane_request, line_numbers) == 36);
MUX_STATIC_ASSERT(capture_pane_request_line_flags_offset,
                  offsetof(mux_capture_pane_request, line_flags) == 40);
MUX_STATIC_ASSERT(capture_pane_request_line_time_offset,
                  offsetof(mux_capture_pane_request, line_time) == 44);
MUX_STATIC_ASSERT(capture_pane_request_wrapped_lines_offset,
                  offsetof(mux_capture_pane_request, wrapped_lines) == 48);
MUX_STATIC_ASSERT(capture_pane_request_empty_cells_offset,
                  offsetof(mux_capture_pane_request, empty_cells) == 52);
MUX_STATIC_ASSERT(capture_pane_request_trailing_spaces_offset,
                  offsetof(mux_capture_pane_request, trailing_spaces) == 56);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_source_kind_type,
                      mux_capture_pane_request, source_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_screen_type,
                      mux_capture_pane_request, screen, uint32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_content_type,
                      mux_capture_pane_request, content, uint32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_start_kind_type,
                      mux_capture_pane_request, start_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_start_line_type,
                      mux_capture_pane_request, start_line, int32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_end_kind_type,
                      mux_capture_pane_request, end_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_end_line_type,
                      mux_capture_pane_request, end_line, int32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_sequences_type,
                      mux_capture_pane_request, sequences, uint32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_escape_type,
                      mux_capture_pane_request, escape, uint32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_line_numbers_type,
                      mux_capture_pane_request, line_numbers, uint32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_line_flags_type,
                      mux_capture_pane_request, line_flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_line_time_type,
                      mux_capture_pane_request, line_time, uint32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_wrapped_lines_type,
                      mux_capture_pane_request, wrapped_lines, uint32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_empty_cells_type,
                      mux_capture_pane_request, empty_cells, uint32_t);
MUX_ASSERT_FIELD_TYPE(capture_pane_request_trailing_spaces_type,
                      mux_capture_pane_request, trailing_spaces, uint32_t);

MUX_STATIC_ASSERT(pane_fact_query_size, sizeof(mux_pane_fact_query) == 24 + 2 * sizeof(size_t));
MUX_ASSERT_ALIGN_EQ(pane_fact_query_align, mux_pane_fact_query, size_t);
MUX_STATIC_ASSERT(pane_fact_query_kind_offset, offsetof(mux_pane_fact_query, kind) == 0);
MUX_STATIC_ASSERT(pane_fact_query_pane_id_offset, offsetof(mux_pane_fact_query, pane_id) == 4);
MUX_STATIC_ASSERT(pane_fact_query_param0_offset, offsetof(mux_pane_fact_query, param0) == 8);
MUX_STATIC_ASSERT(pane_fact_query_param1_offset, offsetof(mux_pane_fact_query, param1) == 12);
MUX_STATIC_ASSERT(pane_fact_query_param2_offset, offsetof(mux_pane_fact_query, param2) == 16);
MUX_STATIC_ASSERT(pane_fact_query_pad_offset, offsetof(mux_pane_fact_query, pad) == 20);
MUX_STATIC_ASSERT(pane_fact_query_pattern_offset, offsetof(mux_pane_fact_query, pattern) == 24);
MUX_ASSERT_FIELD_TYPE(pane_fact_query_kind_type, mux_pane_fact_query, kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_query_pane_id_type, mux_pane_fact_query, pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_query_param0_type, mux_pane_fact_query, param0, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_query_param1_type, mux_pane_fact_query, param1, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_query_param2_type, mux_pane_fact_query, param2, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_query_pad_type, mux_pane_fact_query, pad, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_query_pattern_type, mux_pane_fact_query, pattern, mux_bytes);

MUX_STATIC_ASSERT(pane_fact_answer_size, sizeof(mux_pane_fact_answer) == 40 + 4 * sizeof(size_t));
MUX_ASSERT_ALIGN_EQ(pane_fact_answer_align, mux_pane_fact_answer, size_t);
MUX_STATIC_ASSERT(pane_fact_answer_query_offset, offsetof(mux_pane_fact_answer, query) == 0);
MUX_STATIC_ASSERT(pane_fact_answer_value_kind_offset,
                  offsetof(mux_pane_fact_answer, value_kind) == 24 + 2 * sizeof(size_t));
MUX_STATIC_ASSERT(pane_fact_answer_has_matched_row_offset,
                  offsetof(mux_pane_fact_answer, has_matched_row) == 28 + 2 * sizeof(size_t));
MUX_STATIC_ASSERT(pane_fact_answer_matched_row_offset,
                  offsetof(mux_pane_fact_answer, matched_row) == 32 + 2 * sizeof(size_t));
MUX_STATIC_ASSERT(pane_fact_answer_pad_offset,
                  offsetof(mux_pane_fact_answer, pad) == 36 + 2 * sizeof(size_t));
MUX_STATIC_ASSERT(pane_fact_answer_bytes_offset,
                  offsetof(mux_pane_fact_answer, bytes) == 40 + 2 * sizeof(size_t));
MUX_ASSERT_FIELD_TYPE(pane_fact_answer_query_type,
                      mux_pane_fact_answer, query, mux_pane_fact_query);
MUX_ASSERT_FIELD_TYPE(pane_fact_answer_value_kind_type,
                      mux_pane_fact_answer, value_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_answer_has_matched_row_type,
                      mux_pane_fact_answer, has_matched_row, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_answer_matched_row_type,
                      mux_pane_fact_answer, matched_row, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_answer_pad_type, mux_pane_fact_answer, pad, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_fact_answer_bytes_type, mux_pane_fact_answer, bytes, mux_bytes);

MUX_STATIC_ASSERT(copy_done_size, sizeof(mux_copy_done) == 4 * sizeof(size_t) + 16);
MUX_ASSERT_ALIGN_EQ(copy_done_align, mux_copy_done, size_t);
MUX_STATIC_ASSERT(copy_done_copied_offset, offsetof(mux_copy_done, copied) == 0);
MUX_STATIC_ASSERT(copy_done_pipe_command_offset,
                  offsetof(mux_copy_done, pipe_command) == 2 * sizeof(size_t));
MUX_STATIC_ASSERT(copy_done_exited_offset,
                  offsetof(mux_copy_done, exited) == 4 * sizeof(size_t));
MUX_STATIC_ASSERT(copy_done_has_copied_offset,
                  offsetof(mux_copy_done, has_copied) == 4 * sizeof(size_t) + 4);
MUX_STATIC_ASSERT(copy_done_has_pipe_command_offset,
                  offsetof(mux_copy_done, has_pipe_command) == 4 * sizeof(size_t) + 8);
MUX_STATIC_ASSERT(copy_done_pad_offset,
                  offsetof(mux_copy_done, pad) == 4 * sizeof(size_t) + 12);
MUX_ASSERT_FIELD_TYPE(copy_done_copied_type, mux_copy_done, copied, mux_bytes);
MUX_ASSERT_FIELD_TYPE(copy_done_pipe_command_type, mux_copy_done, pipe_command, mux_bytes);
MUX_ASSERT_FIELD_TYPE(copy_done_exited_type, mux_copy_done, exited, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_done_has_copied_type, mux_copy_done, has_copied, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_done_has_pipe_command_type, mux_copy_done, has_pipe_command, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_done_pad_type, mux_copy_done, pad, uint32_t);

MUX_STATIC_ASSERT(copy_mode_request_size, sizeof(mux_copy_mode_request) == 80);
MUX_ASSERT_ALIGN(copy_mode_request_align, mux_copy_mode_request, 4);
MUX_STATIC_ASSERT(copy_mode_request_command_offset,
                  offsetof(mux_copy_mode_request, command) == 0);
MUX_STATIC_ASSERT(copy_mode_request_repeat_count_offset,
                  offsetof(mux_copy_mode_request, repeat_count) == 4);
MUX_STATIC_ASSERT(copy_mode_request_action_flags_offset,
                  offsetof(mux_copy_mode_request, action_flags) == 8);
MUX_STATIC_ASSERT(copy_mode_request_action_param_offset,
                  offsetof(mux_copy_mode_request, action_param) == 12);
MUX_STATIC_ASSERT(copy_mode_request_action_prefix_byte_offset,
                  offsetof(mux_copy_mode_request, action_prefix_byte) == 16);
MUX_STATIC_ASSERT(copy_mode_request_settings_source_offset,
                  offsetof(mux_copy_mode_request, settings_source) == 20);
MUX_STATIC_ASSERT(copy_mode_request_settings_mode_keys_offset,
                  offsetof(mux_copy_mode_request, settings_mode_keys) == 24);
MUX_STATIC_ASSERT(copy_mode_request_settings_cursor_drag_offset,
                  offsetof(mux_copy_mode_request, settings_cursor_drag) == 28);
MUX_STATIC_ASSERT(copy_mode_request_settings_line_selection_offset,
                  offsetof(mux_copy_mode_request, settings_line_selection) == 32);
MUX_STATIC_ASSERT(copy_mode_request_settings_selection_mode_offset,
                  offsetof(mux_copy_mode_request, settings_selection_mode) == 36);
MUX_STATIC_ASSERT(copy_mode_request_settings_flags_offset,
                  offsetof(mux_copy_mode_request, settings_flags) == 40);
MUX_STATIC_ASSERT(copy_mode_request_settings_line_numbers_offset,
                  offsetof(mux_copy_mode_request, settings_line_numbers) == 44);
MUX_STATIC_ASSERT(copy_mode_request_settings_line_numbers_option_offset,
                  offsetof(mux_copy_mode_request, settings_line_numbers_option) == 48);
MUX_STATIC_ASSERT(copy_mode_request_settings_recentre_state_offset,
                  offsetof(mux_copy_mode_request, settings_recentre_state) == 52);
MUX_STATIC_ASSERT(copy_mode_request_search_direction_offset,
                  offsetof(mux_copy_mode_request, search_direction) == 56);
MUX_STATIC_ASSERT(copy_mode_request_search_last_direction_offset,
                  offsetof(mux_copy_mode_request, search_last_direction) == 60);
MUX_STATIC_ASSERT(copy_mode_request_search_kind_offset,
                  offsetof(mux_copy_mode_request, search_kind) == 64);
MUX_STATIC_ASSERT(copy_mode_request_jump_kind_offset,
                  offsetof(mux_copy_mode_request, jump_kind) == 68);
MUX_STATIC_ASSERT(copy_mode_request_action_x_offset,
                  offsetof(mux_copy_mode_request, action_x) == 72);
MUX_STATIC_ASSERT(copy_mode_request_action_y_offset,
                  offsetof(mux_copy_mode_request, action_y) == 76);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_command_type,
                      mux_copy_mode_request, command, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_repeat_count_type,
                      mux_copy_mode_request, repeat_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_action_flags_type,
                      mux_copy_mode_request, action_flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_action_param_type,
                      mux_copy_mode_request, action_param, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_action_prefix_byte_type,
                      mux_copy_mode_request, action_prefix_byte, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_settings_source_type,
                      mux_copy_mode_request, settings_source, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_settings_mode_keys_type,
                      mux_copy_mode_request, settings_mode_keys, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_settings_cursor_drag_type,
                      mux_copy_mode_request, settings_cursor_drag, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_settings_line_selection_type,
                      mux_copy_mode_request, settings_line_selection, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_settings_selection_mode_type,
                      mux_copy_mode_request, settings_selection_mode, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_settings_flags_type,
                      mux_copy_mode_request, settings_flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_settings_line_numbers_type,
                      mux_copy_mode_request, settings_line_numbers, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_settings_line_numbers_option_type,
                      mux_copy_mode_request, settings_line_numbers_option, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_settings_recentre_state_type,
                      mux_copy_mode_request, settings_recentre_state, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_search_direction_type,
                      mux_copy_mode_request, search_direction, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_search_last_direction_type,
                      mux_copy_mode_request, search_last_direction, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_search_kind_type,
                      mux_copy_mode_request, search_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_jump_kind_type,
                      mux_copy_mode_request, jump_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_action_x_type,
                      mux_copy_mode_request, action_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(copy_mode_request_action_y_type,
                      mux_copy_mode_request, action_y, uint32_t);

MUX_STATIC_ASSERT(request_size, sizeof(mux_request) == 208);
MUX_ASSERT_ALIGN_EQ(request_align, mux_request, uint64_t);
MUX_STATIC_ASSERT(request_id_offset, offsetof(mux_request, id) == 0);
MUX_STATIC_ASSERT(request_target_request_id_offset,
                  offsetof(mux_request, target_request_id) == 8);
MUX_STATIC_ASSERT(request_kind_offset, offsetof(mux_request, kind) == 16);
MUX_STATIC_ASSERT(request_needs_completion_offset,
                  offsetof(mux_request, needs_completion) == 20);
MUX_STATIC_ASSERT(request_flags_offset, offsetof(mux_request, flags) == 24);
MUX_STATIC_ASSERT(request_pane_id_offset, offsetof(mux_request, pane_id) == 28);
MUX_STATIC_ASSERT(request_source_pane_id_offset, offsetof(mux_request, source_pane_id) == 32);
MUX_STATIC_ASSERT(request_client_id_offset, offsetof(mux_request, client_id) == 36);
MUX_STATIC_ASSERT(request_width_offset, offsetof(mux_request, width) == 40);
MUX_STATIC_ASSERT(request_height_offset, offsetof(mux_request, height) == 44);
MUX_STATIC_ASSERT(request_mode_offset, offsetof(mux_request, mode) == 48);
MUX_STATIC_ASSERT(request_delay_ms_offset, offsetof(mux_request, delay_ms) == 52);
MUX_STATIC_ASSERT(request_argument_count_offset, offsetof(mux_request, argument_count) == 56);
MUX_STATIC_ASSERT(request_env_count_offset, offsetof(mux_request, env_count) == 60);
MUX_STATIC_ASSERT(request_job_output_mode_offset,
                  offsetof(mux_request, job_output_mode) == 64);
MUX_STATIC_ASSERT(request_copy_mode_offset, offsetof(mux_request, copy_mode) == 68);
MUX_STATIC_ASSERT(request_capture_offset, offsetof(mux_request, capture) == 148);
MUX_ASSERT_FIELD_TYPE(request_id_type, mux_request, id, uint64_t);
MUX_ASSERT_FIELD_TYPE(request_target_request_id_type, mux_request, target_request_id, uint64_t);
MUX_ASSERT_FIELD_TYPE(request_kind_type, mux_request, kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_needs_completion_type, mux_request, needs_completion, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_flags_type, mux_request, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_pane_id_type, mux_request, pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_source_pane_id_type, mux_request, source_pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_client_id_type, mux_request, client_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_width_type, mux_request, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_height_type, mux_request, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_mode_type, mux_request, mode, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_delay_ms_type, mux_request, delay_ms, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_argument_count_type, mux_request, argument_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_env_count_type, mux_request, env_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_job_output_mode_type, mux_request, job_output_mode, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_copy_mode_type, mux_request, copy_mode, mux_copy_mode_request);
MUX_ASSERT_FIELD_TYPE(request_capture_type, mux_request, capture, mux_capture_pane_request);

MUX_STATIC_ASSERT(reply_size, sizeof(mux_reply) == 24);
MUX_ASSERT_ALIGN(reply_align, mux_reply, 4);
MUX_STATIC_ASSERT(reply_command_id_offset, offsetof(mux_reply, command_id) == 0);
MUX_STATIC_ASSERT(reply_has_command_id_offset, offsetof(mux_reply, has_command_id) == 4);
MUX_STATIC_ASSERT(reply_kind_offset, offsetof(mux_reply, kind) == 8);
MUX_STATIC_ASSERT(reply_line_count_offset, offsetof(mux_reply, line_count) == 12);
MUX_STATIC_ASSERT(reply_client_id_offset, offsetof(mux_reply, client_id) == 16);
MUX_STATIC_ASSERT(reply_exit_status_offset, offsetof(mux_reply, exit_status) == 20);
MUX_ASSERT_FIELD_TYPE(reply_command_id_type, mux_reply, command_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(reply_has_command_id_type, mux_reply, has_command_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(reply_kind_type, mux_reply, kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(reply_line_count_type, mux_reply, line_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(reply_client_id_type, mux_reply, client_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(reply_exit_status_type, mux_reply, exit_status, uint32_t);

MUX_STATIC_ASSERT(fixes_size, sizeof(mux_fixes) == 8);
MUX_ASSERT_ALIGN(fixes_align, mux_fixes, 4);
MUX_STATIC_ASSERT(fixes_count_offset, offsetof(mux_fixes, count) == 0);
MUX_STATIC_ASSERT(fixes_dropped_offset, offsetof(mux_fixes, dropped) == 4);
MUX_ASSERT_FIELD_TYPE(fixes_count_type, mux_fixes, count, uint32_t);
MUX_ASSERT_FIELD_TYPE(fixes_dropped_type, mux_fixes, dropped, uint32_t);

MUX_STATIC_ASSERT(output_counters_size, sizeof(mux_output_counters) == 24);
MUX_ASSERT_ALIGN(output_counters_align, mux_output_counters, 8);
MUX_STATIC_ASSERT(output_counters_dropped_requests_offset,
                  offsetof(mux_output_counters, dropped_requests) == 0);
MUX_STATIC_ASSERT(output_counters_dropped_replies_offset,
                  offsetof(mux_output_counters, dropped_replies) == 8);
MUX_STATIC_ASSERT(output_counters_dropped_differences_offset,
                  offsetof(mux_output_counters, dropped_differences) == 16);
MUX_ASSERT_FIELD_TYPE(output_counters_dropped_requests_type,
                      mux_output_counters, dropped_requests, uint64_t);
MUX_ASSERT_FIELD_TYPE(output_counters_dropped_replies_type,
                      mux_output_counters, dropped_replies, uint64_t);
MUX_ASSERT_FIELD_TYPE(output_counters_dropped_differences_type,
                      mux_output_counters, dropped_differences, uint64_t);

MUX_STATIC_ASSERT(request_headroom_size, sizeof(mux_request_headroom) == 16);
MUX_ASSERT_ALIGN(request_headroom_align, mux_request_headroom, 4);
MUX_STATIC_ASSERT(request_headroom_free_room_offset,
                  offsetof(mux_request_headroom, free_room) == 0);
MUX_STATIC_ASSERT(request_headroom_needed_room_offset,
                  offsetof(mux_request_headroom, needed_room) == 4);
MUX_STATIC_ASSERT(request_headroom_limit_offset,
                  offsetof(mux_request_headroom, limit) == 8);
MUX_STATIC_ASSERT(request_headroom_pending_offset,
                  offsetof(mux_request_headroom, pending) == 12);
MUX_ASSERT_FIELD_TYPE(request_headroom_free_room_type,
                      mux_request_headroom, free_room, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_headroom_needed_room_type,
                      mux_request_headroom, needed_room, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_headroom_limit_type,
                      mux_request_headroom, limit, uint32_t);
MUX_ASSERT_FIELD_TYPE(request_headroom_pending_type,
                      mux_request_headroom, pending, uint32_t);

MUX_STATIC_ASSERT(session_link_size, sizeof(mux_session_link) == 12);
MUX_ASSERT_ALIGN(session_link_align, mux_session_link, 4);
MUX_STATIC_ASSERT(session_link_index_offset, offsetof(mux_session_link, index) == 0);
MUX_STATIC_ASSERT(session_link_window_id_offset, offsetof(mux_session_link, window_id) == 4);
MUX_STATIC_ASSERT(session_link_flags_offset, offsetof(mux_session_link, flags) == 8);
MUX_ASSERT_FIELD_TYPE(session_link_index_type, mux_session_link, index, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_link_window_id_type, mux_session_link, window_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_link_flags_type, mux_session_link, flags, uint32_t);

MUX_STATIC_ASSERT(window_info_size, sizeof(mux_window_info) == 20);
MUX_ASSERT_ALIGN(window_info_align, mux_window_info, 4);
MUX_STATIC_ASSERT(window_info_id_offset, offsetof(mux_window_info, id) == 0);
MUX_STATIC_ASSERT(window_info_width_offset, offsetof(mux_window_info, width) == 4);
MUX_STATIC_ASSERT(window_info_height_offset, offsetof(mux_window_info, height) == 8);
MUX_STATIC_ASSERT(window_info_active_pane_id_offset,
                  offsetof(mux_window_info, active_pane_id) == 12);
MUX_STATIC_ASSERT(window_info_pane_count_offset, offsetof(mux_window_info, pane_count) == 16);
MUX_ASSERT_FIELD_TYPE(window_info_id_type, mux_window_info, id, uint32_t);
MUX_ASSERT_FIELD_TYPE(window_info_width_type, mux_window_info, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(window_info_height_type, mux_window_info, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(window_info_active_pane_id_type,
                      mux_window_info, active_pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(window_info_pane_count_type, mux_window_info, pane_count, uint32_t);

MUX_STATIC_ASSERT(pane_rect_size, sizeof(mux_pane_rect) == 56);
MUX_ASSERT_ALIGN(pane_rect_align, mux_pane_rect, 4);
MUX_STATIC_ASSERT(pane_rect_id_offset, offsetof(mux_pane_rect, id) == 0);
MUX_STATIC_ASSERT(pane_rect_window_id_offset, offsetof(mux_pane_rect, window_id) == 4);
MUX_STATIC_ASSERT(pane_rect_index_offset, offsetof(mux_pane_rect, index) == 8);
MUX_STATIC_ASSERT(pane_rect_x_offset, offsetof(mux_pane_rect, x) == 12);
MUX_STATIC_ASSERT(pane_rect_y_offset, offsetof(mux_pane_rect, y) == 16);
MUX_STATIC_ASSERT(pane_rect_width_offset, offsetof(mux_pane_rect, width) == 20);
MUX_STATIC_ASSERT(pane_rect_height_offset, offsetof(mux_pane_rect, height) == 24);
MUX_STATIC_ASSERT(pane_rect_pid_offset, offsetof(mux_pane_rect, pid) == 28);
MUX_STATIC_ASSERT(pane_rect_flags_offset, offsetof(mux_pane_rect, flags) == 32);
MUX_STATIC_ASSERT(pane_rect_full_x_offset, offsetof(mux_pane_rect, full_x) == 36);
MUX_STATIC_ASSERT(pane_rect_full_y_offset, offsetof(mux_pane_rect, full_y) == 40);
MUX_STATIC_ASSERT(pane_rect_full_width_offset, offsetof(mux_pane_rect, full_width) == 44);
MUX_STATIC_ASSERT(pane_rect_full_height_offset, offsetof(mux_pane_rect, full_height) == 48);
MUX_STATIC_ASSERT(pane_rect_active_point_offset, offsetof(mux_pane_rect, active_point) == 52);
MUX_ASSERT_FIELD_TYPE(pane_rect_id_type, mux_pane_rect, id, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_window_id_type, mux_pane_rect, window_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_index_type, mux_pane_rect, index, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_x_type, mux_pane_rect, x, int32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_y_type, mux_pane_rect, y, int32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_width_type, mux_pane_rect, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_height_type, mux_pane_rect, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_pid_type, mux_pane_rect, pid, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_flags_type, mux_pane_rect, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_full_x_type, mux_pane_rect, full_x, int32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_full_y_type, mux_pane_rect, full_y, int32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_full_width_type, mux_pane_rect, full_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_full_height_type, mux_pane_rect, full_height, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_rect_active_point_type, mux_pane_rect, active_point, uint32_t);

MUX_STATIC_ASSERT(client_info_size, sizeof(mux_client_info) == 24);
MUX_ASSERT_ALIGN(client_info_align, mux_client_info, 4);
MUX_STATIC_ASSERT(client_info_id_offset, offsetof(mux_client_info, id) == 0);
MUX_STATIC_ASSERT(client_info_has_session_offset,
                  offsetof(mux_client_info, has_session) == 4);
MUX_STATIC_ASSERT(client_info_session_id_offset, offsetof(mux_client_info, session_id) == 8);
MUX_STATIC_ASSERT(client_info_has_window_offset, offsetof(mux_client_info, has_window) == 12);
MUX_STATIC_ASSERT(client_info_current_window_id_offset,
                  offsetof(mux_client_info, current_window_id) == 16);
MUX_STATIC_ASSERT(client_info_current_window_index_offset,
                  offsetof(mux_client_info, current_window_index) == 20);
MUX_ASSERT_FIELD_TYPE(client_info_id_type, mux_client_info, id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_info_has_session_type, mux_client_info, has_session, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_info_session_id_type, mux_client_info, session_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_info_has_window_type, mux_client_info, has_window, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_info_current_window_id_type,
                      mux_client_info, current_window_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_info_current_window_index_type,
                      mux_client_info, current_window_index, uint32_t);

MUX_STATIC_ASSERT(format_target_size, sizeof(mux_format_target) == 4 * sizeof(size_t) + 72);
MUX_ASSERT_ALIGN_EQ(format_target_align, mux_format_target, uint64_t);
MUX_STATIC_ASSERT(format_target_buffer_offset, offsetof(mux_format_target, buffer) == 0);
MUX_STATIC_ASSERT(format_target_key_table_offset,
                  offsetof(mux_format_target, key_table) == 2 * sizeof(size_t));
MUX_STATIC_ASSERT(format_target_key_offset,
                  offsetof(mux_format_target, key) == 4 * sizeof(size_t));
MUX_STATIC_ASSERT(format_target_has_session_offset,
                  offsetof(mux_format_target, has_session) == 4 * sizeof(size_t) + 8);
MUX_STATIC_ASSERT(format_target_session_id_offset,
                  offsetof(mux_format_target, session_id) == 4 * sizeof(size_t) + 12);
MUX_STATIC_ASSERT(format_target_has_window_index_offset,
                  offsetof(mux_format_target, has_window_index) == 4 * sizeof(size_t) + 16);
MUX_STATIC_ASSERT(format_target_window_index_offset,
                  offsetof(mux_format_target, window_index) == 4 * sizeof(size_t) + 20);
MUX_STATIC_ASSERT(format_target_has_window_offset,
                  offsetof(mux_format_target, has_window) == 4 * sizeof(size_t) + 24);
MUX_STATIC_ASSERT(format_target_window_id_offset,
                  offsetof(mux_format_target, window_id) == 4 * sizeof(size_t) + 28);
MUX_STATIC_ASSERT(format_target_has_pane_offset,
                  offsetof(mux_format_target, has_pane) == 4 * sizeof(size_t) + 32);
MUX_STATIC_ASSERT(format_target_pane_id_offset,
                  offsetof(mux_format_target, pane_id) == 4 * sizeof(size_t) + 36);
MUX_STATIC_ASSERT(format_target_has_client_offset,
                  offsetof(mux_format_target, has_client) == 4 * sizeof(size_t) + 40);
MUX_STATIC_ASSERT(format_target_client_id_offset,
                  offsetof(mux_format_target, client_id) == 4 * sizeof(size_t) + 44);
MUX_STATIC_ASSERT(format_target_has_buffer_offset,
                  offsetof(mux_format_target, has_buffer) == 4 * sizeof(size_t) + 48);
MUX_STATIC_ASSERT(format_target_has_key_table_offset,
                  offsetof(mux_format_target, has_key_table) == 4 * sizeof(size_t) + 52);
MUX_STATIC_ASSERT(format_target_has_key_offset,
                  offsetof(mux_format_target, has_key) == 4 * sizeof(size_t) + 56);
MUX_STATIC_ASSERT(format_target_has_line_offset,
                  offsetof(mux_format_target, has_line) == 4 * sizeof(size_t) + 60);
MUX_STATIC_ASSERT(format_target_line_offset,
                  offsetof(mux_format_target, line) == 4 * sizeof(size_t) + 64);
MUX_STATIC_ASSERT(format_target_pad_offset,
                  offsetof(mux_format_target, pad) == 4 * sizeof(size_t) + 68);
MUX_ASSERT_FIELD_TYPE(format_target_buffer_type, mux_format_target, buffer, mux_bytes);
MUX_ASSERT_FIELD_TYPE(format_target_key_table_type, mux_format_target, key_table, mux_bytes);
MUX_ASSERT_FIELD_TYPE(format_target_key_type, mux_format_target, key, uint64_t);
MUX_ASSERT_FIELD_TYPE(format_target_has_session_type, mux_format_target, has_session, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_session_id_type, mux_format_target, session_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_has_window_index_type,
                      mux_format_target, has_window_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_window_index_type,
                      mux_format_target, window_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_has_window_type, mux_format_target, has_window, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_window_id_type, mux_format_target, window_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_has_pane_type, mux_format_target, has_pane, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_pane_id_type, mux_format_target, pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_has_client_type, mux_format_target, has_client, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_client_id_type, mux_format_target, client_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_has_buffer_type, mux_format_target, has_buffer, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_has_key_table_type,
                      mux_format_target, has_key_table, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_has_key_type, mux_format_target, has_key, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_has_line_type, mux_format_target, has_line, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_line_type, mux_format_target, line, uint32_t);
MUX_ASSERT_FIELD_TYPE(format_target_pad_type, mux_format_target, pad, uint32_t);

MUX_STATIC_ASSERT(startup_size, sizeof(mux_startup) == 8 * sizeof(size_t) + 16);
MUX_ASSERT_ALIGN_EQ(startup_align, mux_startup, size_t);
MUX_STATIC_ASSERT(startup_shell_offset, offsetof(mux_startup, shell) == 0);
MUX_STATIC_ASSERT(startup_editor_offset, offsetof(mux_startup, editor) == 2 * sizeof(size_t));
MUX_STATIC_ASSERT(startup_time_zone_offset, offsetof(mux_startup, time_zone) == 4 * sizeof(size_t));
MUX_STATIC_ASSERT(startup_global_environment_offset,
                  offsetof(mux_startup, global_environment) == 6 * sizeof(size_t));
MUX_STATIC_ASSERT(startup_global_environment_count_offset,
                  offsetof(mux_startup, global_environment_count) == 7 * sizeof(size_t));
MUX_STATIC_ASSERT(startup_has_shell_offset, offsetof(mux_startup, has_shell) == 8 * sizeof(size_t));
MUX_STATIC_ASSERT(startup_has_editor_offset,
                  offsetof(mux_startup, has_editor) == 8 * sizeof(size_t) + 4);
MUX_STATIC_ASSERT(startup_has_time_zone_offset,
                  offsetof(mux_startup, has_time_zone) == 8 * sizeof(size_t) + 8);
MUX_STATIC_ASSERT(startup_pad_offset, offsetof(mux_startup, pad) == 8 * sizeof(size_t) + 12);
MUX_ASSERT_FIELD_TYPE(startup_shell_type, mux_startup, shell, mux_bytes);
MUX_ASSERT_FIELD_TYPE(startup_editor_type, mux_startup, editor, mux_bytes);
MUX_ASSERT_FIELD_TYPE(startup_time_zone_type, mux_startup, time_zone, mux_bytes);
MUX_ASSERT_FIELD_TYPE(startup_global_environment_type,
                      mux_startup, global_environment, const mux_env_pair *);
MUX_ASSERT_FIELD_TYPE(startup_global_environment_count_type,
                      mux_startup, global_environment_count, size_t);
MUX_ASSERT_FIELD_TYPE(startup_has_shell_type, mux_startup, has_shell, uint32_t);
MUX_ASSERT_FIELD_TYPE(startup_has_editor_type, mux_startup, has_editor, uint32_t);
MUX_ASSERT_FIELD_TYPE(startup_has_time_zone_type, mux_startup, has_time_zone, uint32_t);
MUX_ASSERT_FIELD_TYPE(startup_pad_type, mux_startup, pad, uint32_t);

MUX_STATIC_ASSERT(host_info_size, sizeof(mux_host_info) == 6 * sizeof(size_t) + 32);
MUX_ASSERT_ALIGN_EQ(host_info_align, mux_host_info, uint64_t);
MUX_STATIC_ASSERT(host_info_host_offset, offsetof(mux_host_info, host) == 0);
MUX_STATIC_ASSERT(host_info_socket_path_offset,
                  offsetof(mux_host_info, socket_path) == 2 * sizeof(size_t));
MUX_STATIC_ASSERT(host_info_user_offset, offsetof(mux_host_info, user) == 4 * sizeof(size_t));
MUX_STATIC_ASSERT(host_info_start_time_sec_offset,
                  offsetof(mux_host_info, start_time_sec) == 6 * sizeof(size_t));
MUX_STATIC_ASSERT(host_info_pid_offset, offsetof(mux_host_info, pid) == 6 * sizeof(size_t) + 8);
MUX_STATIC_ASSERT(host_info_has_pid_offset,
                  offsetof(mux_host_info, has_pid) == 6 * sizeof(size_t) + 12);
MUX_STATIC_ASSERT(host_info_uid_offset, offsetof(mux_host_info, uid) == 6 * sizeof(size_t) + 16);
MUX_STATIC_ASSERT(host_info_has_uid_offset,
                  offsetof(mux_host_info, has_uid) == 6 * sizeof(size_t) + 20);
MUX_STATIC_ASSERT(host_info_has_start_time_offset,
                  offsetof(mux_host_info, has_start_time) == 6 * sizeof(size_t) + 24);
MUX_STATIC_ASSERT(host_info_pad_offset, offsetof(mux_host_info, pad) == 6 * sizeof(size_t) + 28);
MUX_ASSERT_FIELD_TYPE(host_info_host_type, mux_host_info, host, mux_bytes);
MUX_ASSERT_FIELD_TYPE(host_info_socket_path_type, mux_host_info, socket_path, mux_bytes);
MUX_ASSERT_FIELD_TYPE(host_info_user_type, mux_host_info, user, mux_bytes);
MUX_ASSERT_FIELD_TYPE(host_info_start_time_sec_type, mux_host_info, start_time_sec, int64_t);
MUX_ASSERT_FIELD_TYPE(host_info_pid_type, mux_host_info, pid, uint32_t);
MUX_ASSERT_FIELD_TYPE(host_info_has_pid_type, mux_host_info, has_pid, uint32_t);
MUX_ASSERT_FIELD_TYPE(host_info_uid_type, mux_host_info, uid, uint32_t);
MUX_ASSERT_FIELD_TYPE(host_info_has_uid_type, mux_host_info, has_uid, uint32_t);
MUX_ASSERT_FIELD_TYPE(host_info_has_start_time_type, mux_host_info, has_start_time, uint32_t);
MUX_ASSERT_FIELD_TYPE(host_info_pad_type, mux_host_info, pad, uint32_t);

MUX_STATIC_ASSERT(mouse_event_size, sizeof(mux_mouse_event) == 28);
MUX_ASSERT_ALIGN(mouse_event_align, mux_mouse_event, 4);
MUX_STATIC_ASSERT(mouse_event_x_offset, offsetof(mux_mouse_event, x) == 0);
MUX_STATIC_ASSERT(mouse_event_y_offset, offsetof(mux_mouse_event, y) == 4);
MUX_STATIC_ASSERT(mouse_event_kind_offset, offsetof(mux_mouse_event, kind) == 8);
MUX_STATIC_ASSERT(mouse_event_has_button_offset, offsetof(mux_mouse_event, has_button) == 12);
MUX_STATIC_ASSERT(mouse_event_button_offset, offsetof(mux_mouse_event, button) == 16);
MUX_STATIC_ASSERT(mouse_event_modifiers_offset, offsetof(mux_mouse_event, modifiers) == 20);
MUX_STATIC_ASSERT(mouse_event_encoding_offset, offsetof(mux_mouse_event, encoding) == 24);
MUX_ASSERT_FIELD_TYPE(mouse_event_x_type, mux_mouse_event, x, uint32_t);
MUX_ASSERT_FIELD_TYPE(mouse_event_y_type, mux_mouse_event, y, uint32_t);
MUX_ASSERT_FIELD_TYPE(mouse_event_kind_type, mux_mouse_event, kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(mouse_event_has_button_type, mux_mouse_event, has_button, uint32_t);
MUX_ASSERT_FIELD_TYPE(mouse_event_button_type, mux_mouse_event, button, uint32_t);
MUX_ASSERT_FIELD_TYPE(mouse_event_modifiers_type, mux_mouse_event, modifiers, uint32_t);
MUX_ASSERT_FIELD_TYPE(mouse_event_encoding_type, mux_mouse_event, encoding, uint32_t);

MUX_STATIC_ASSERT(pane_shell_mark_size, sizeof(mux_pane_shell_mark) == 12);
MUX_ASSERT_ALIGN(pane_shell_mark_align, mux_pane_shell_mark, 4);
MUX_STATIC_ASSERT(pane_shell_mark_kind_offset, offsetof(mux_pane_shell_mark, kind) == 0);
MUX_STATIC_ASSERT(pane_shell_mark_has_exit_status_offset,
                  offsetof(mux_pane_shell_mark, has_exit_status) == 4);
MUX_STATIC_ASSERT(pane_shell_mark_exit_status_offset,
                  offsetof(mux_pane_shell_mark, exit_status) == 8);
MUX_ASSERT_FIELD_TYPE(pane_shell_mark_kind_type, mux_pane_shell_mark, kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_shell_mark_has_exit_status_type,
                      mux_pane_shell_mark, has_exit_status, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_shell_mark_exit_status_type, mux_pane_shell_mark, exit_status, int32_t);

MUX_STATIC_ASSERT(cell_style_size, sizeof(mux_cell_style) == 16);
MUX_ASSERT_ALIGN(cell_style_align, mux_cell_style, 4);
MUX_STATIC_ASSERT(cell_style_fg_offset, offsetof(mux_cell_style, fg) == 0);
MUX_STATIC_ASSERT(cell_style_bg_offset, offsetof(mux_cell_style, bg) == 4);
MUX_STATIC_ASSERT(cell_style_us_offset, offsetof(mux_cell_style, us) == 8);
MUX_STATIC_ASSERT(cell_style_attrs_offset, offsetof(mux_cell_style, attrs) == 12);
MUX_ASSERT_FIELD_TYPE(cell_style_fg_type, mux_cell_style, fg, int32_t);
MUX_ASSERT_FIELD_TYPE(cell_style_bg_type, mux_cell_style, bg, int32_t);
MUX_ASSERT_FIELD_TYPE(cell_style_us_type, mux_cell_style, us, int32_t);
MUX_ASSERT_FIELD_TYPE(cell_style_attrs_type, mux_cell_style, attrs, uint32_t);

MUX_STATIC_ASSERT(range_name_size, sizeof(mux_range_name) == 20);
MUX_ASSERT_ALIGN(range_name_align, mux_range_name, 4);
MUX_STATIC_ASSERT(range_name_len_offset, offsetof(mux_range_name, len) == 0);
MUX_STATIC_ASSERT(range_name_bytes_offset, offsetof(mux_range_name, bytes) == 4);
MUX_STATIC_ASSERT(range_name_bytes_size, sizeof(((mux_range_name *)0)->bytes) == 16);
MUX_ASSERT_FIELD_TYPE(range_name_len_type, mux_range_name, len, uint32_t);
MUX_ASSERT_ARRAY_FIELD_TYPE(range_name_bytes_type, mux_range_name, bytes, uint8_t, 16);

MUX_STATIC_ASSERT(fill_cell_size, sizeof(mux_fill_cell) == 52);
MUX_ASSERT_ALIGN(fill_cell_align, mux_fill_cell, 4);
MUX_STATIC_ASSERT(fill_cell_len_offset, offsetof(mux_fill_cell, len) == 0);
MUX_STATIC_ASSERT(fill_cell_bytes_offset, offsetof(mux_fill_cell, bytes) == 4);
MUX_STATIC_ASSERT(fill_cell_bytes_size, sizeof(((mux_fill_cell *)0)->bytes) == 32);
MUX_STATIC_ASSERT(fill_cell_style_offset, offsetof(mux_fill_cell, style) == 36);
MUX_ASSERT_FIELD_TYPE(fill_cell_len_type, mux_fill_cell, len, uint32_t);
MUX_ASSERT_ARRAY_FIELD_TYPE(fill_cell_bytes_type, mux_fill_cell, bytes, uint8_t, 32);
MUX_ASSERT_FIELD_TYPE(fill_cell_style_type, mux_fill_cell, style, mux_cell_style);

MUX_STATIC_ASSERT(view_pane_size, sizeof(mux_view_pane) == 92);
MUX_ASSERT_ALIGN(view_pane_align, mux_view_pane, 4);
MUX_STATIC_ASSERT(view_pane_pane_id_offset, offsetof(mux_view_pane, pane_id) == 0);
MUX_STATIC_ASSERT(view_pane_index_offset, offsetof(mux_view_pane, index) == 4);
MUX_STATIC_ASSERT(view_pane_x_offset, offsetof(mux_view_pane, x) == 8);
MUX_STATIC_ASSERT(view_pane_y_offset, offsetof(mux_view_pane, y) == 12);
MUX_STATIC_ASSERT(view_pane_width_offset, offsetof(mux_view_pane, width) == 16);
MUX_STATIC_ASSERT(view_pane_height_offset, offsetof(mux_view_pane, height) == 20);
MUX_STATIC_ASSERT(view_pane_z_order_offset, offsetof(mux_view_pane, z_order) == 24);
MUX_STATIC_ASSERT(view_pane_flags_offset, offsetof(mux_view_pane, flags) == 28);
MUX_STATIC_ASSERT(view_pane_border_lines_offset, offsetof(mux_view_pane, border_lines) == 32);
MUX_STATIC_ASSERT(view_pane_border_status_offset, offsetof(mux_view_pane, border_status) == 36);
MUX_STATIC_ASSERT(view_pane_mode_kind_offset, offsetof(mux_view_pane, mode_kind) == 40);
MUX_STATIC_ASSERT(view_pane_border_style_offset, offsetof(mux_view_pane, border_style) == 44);
MUX_STATIC_ASSERT(view_pane_active_border_style_offset,
                  offsetof(mux_view_pane, active_border_style) == 60);
MUX_STATIC_ASSERT(view_pane_scrollbar_style_offset,
                  offsetof(mux_view_pane, scrollbar_style) == 76);
MUX_ASSERT_FIELD_TYPE(view_pane_pane_id_type, mux_view_pane, pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_index_type, mux_view_pane, index, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_x_type, mux_view_pane, x, int32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_y_type, mux_view_pane, y, int32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_width_type, mux_view_pane, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_height_type, mux_view_pane, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_z_order_type, mux_view_pane, z_order, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_flags_type, mux_view_pane, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_border_lines_type, mux_view_pane, border_lines, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_border_status_type, mux_view_pane, border_status, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_mode_kind_type, mux_view_pane, mode_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_border_style_type, mux_view_pane, border_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(view_pane_active_border_style_type,
                      mux_view_pane, active_border_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(view_pane_scrollbar_style_type,
                      mux_view_pane, scrollbar_style, mux_cell_style);

MUX_STATIC_ASSERT(view_run_size, sizeof(mux_view_run) == 48);
MUX_ASSERT_ALIGN(view_run_align, mux_view_run, 4);
MUX_STATIC_ASSERT(view_run_row_offset, offsetof(mux_view_run, row) == 0);
MUX_STATIC_ASSERT(view_run_col_offset, offsetof(mux_view_run, col) == 4);
MUX_STATIC_ASSERT(view_run_len_offset, offsetof(mux_view_run, len) == 8);
MUX_STATIC_ASSERT(view_run_kind_offset, offsetof(mux_view_run, kind) == 12);
MUX_STATIC_ASSERT(view_run_pane_id_offset, offsetof(mux_view_run, pane_id) == 16);
MUX_STATIC_ASSERT(view_run_has_pane_offset, offsetof(mux_view_run, has_pane) == 20);
MUX_STATIC_ASSERT(view_run_pane_x_offset, offsetof(mux_view_run, pane_x) == 24);
MUX_STATIC_ASSERT(view_run_pane_y_offset, offsetof(mux_view_run, pane_y) == 28);
MUX_STATIC_ASSERT(view_run_border_type_offset, offsetof(mux_view_run, border_type) == 32);
MUX_STATIC_ASSERT(view_run_border_lines_offset, offsetof(mux_view_run, border_lines) == 36);
MUX_STATIC_ASSERT(view_run_arrow_offset, offsetof(mux_view_run, arrow) == 40);
MUX_STATIC_ASSERT(view_run_flags_offset, offsetof(mux_view_run, flags) == 44);
MUX_ASSERT_FIELD_TYPE(view_run_row_type, mux_view_run, row, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_run_col_type, mux_view_run, col, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_run_len_type, mux_view_run, len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_run_kind_type, mux_view_run, kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_run_pane_id_type, mux_view_run, pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_run_has_pane_type, mux_view_run, has_pane, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_run_pane_x_type, mux_view_run, pane_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_run_pane_y_type, mux_view_run, pane_y, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_run_border_type_type, mux_view_run, border_type, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_run_border_lines_type, mux_view_run, border_lines, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_run_arrow_type, mux_view_run, arrow, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_run_flags_type, mux_view_run, flags, uint32_t);

MUX_STATIC_ASSERT(view_span_size, sizeof(mux_view_span) == 48);
MUX_ASSERT_ALIGN(view_span_align, mux_view_span, 4);
MUX_STATIC_ASSERT(view_span_col_offset, offsetof(mux_view_span, col) == 0);
MUX_STATIC_ASSERT(view_span_width_offset, offsetof(mux_view_span, width) == 4);
MUX_STATIC_ASSERT(view_span_text_offset_offset, offsetof(mux_view_span, text_offset) == 8);
MUX_STATIC_ASSERT(view_span_text_len_offset, offsetof(mux_view_span, text_len) == 12);
MUX_STATIC_ASSERT(view_span_has_link_offset, offsetof(mux_view_span, has_link) == 16);
MUX_STATIC_ASSERT(view_span_link_offset_offset, offsetof(mux_view_span, link_offset) == 20);
MUX_STATIC_ASSERT(view_span_link_len_offset, offsetof(mux_view_span, link_len) == 24);
MUX_STATIC_ASSERT(view_span_kind_offset, offsetof(mux_view_span, kind) == 28);
MUX_STATIC_ASSERT(view_span_style_offset, offsetof(mux_view_span, style) == 32);
MUX_ASSERT_FIELD_TYPE(view_span_col_type, mux_view_span, col, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_span_width_type, mux_view_span, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_span_text_offset_type, mux_view_span, text_offset, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_span_text_len_type, mux_view_span, text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_span_has_link_type, mux_view_span, has_link, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_span_link_offset_type, mux_view_span, link_offset, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_span_link_len_type, mux_view_span, link_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_span_kind_type, mux_view_span, kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_span_style_type, mux_view_span, style, mux_cell_style);

MUX_STATIC_ASSERT(view_range_size, sizeof(mux_view_range) == 36);
MUX_ASSERT_ALIGN(view_range_align, mux_view_range, 4);
MUX_STATIC_ASSERT(view_range_start_offset, offsetof(mux_view_range, start) == 0);
MUX_STATIC_ASSERT(view_range_end_offset, offsetof(mux_view_range, end) == 4);
MUX_STATIC_ASSERT(view_range_target_kind_offset, offsetof(mux_view_range, target_kind) == 8);
MUX_STATIC_ASSERT(view_range_target_id_offset, offsetof(mux_view_range, target_id) == 12);
MUX_STATIC_ASSERT(view_range_user_name_offset, offsetof(mux_view_range, user_name) == 16);
MUX_ASSERT_FIELD_TYPE(view_range_start_type, mux_view_range, start, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_range_end_type, mux_view_range, end, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_range_target_kind_type, mux_view_range, target_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_range_target_id_type, mux_view_range, target_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_range_user_name_type, mux_view_range, user_name, mux_range_name);

MUX_STATIC_ASSERT(view_status_line_size, sizeof(mux_view_status_line) == 24);
MUX_ASSERT_ALIGN(view_status_line_align, mux_view_status_line, 4);
MUX_STATIC_ASSERT(view_status_line_span_count_offset,
                  offsetof(mux_view_status_line, span_count) == 0);
MUX_STATIC_ASSERT(view_status_line_range_count_offset,
                  offsetof(mux_view_status_line, range_count) == 4);
MUX_STATIC_ASSERT(view_status_line_text_len_offset, offsetof(mux_view_status_line, text_len) == 8);
MUX_STATIC_ASSERT(view_status_line_link_len_offset, offsetof(mux_view_status_line, link_len) == 12);
MUX_STATIC_ASSERT(view_status_line_has_fill_offset, offsetof(mux_view_status_line, has_fill) == 16);
MUX_STATIC_ASSERT(view_status_line_fill_colour_offset,
                  offsetof(mux_view_status_line, fill_colour) == 20);
MUX_ASSERT_FIELD_TYPE(view_status_line_span_count_type,
                      mux_view_status_line, span_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_status_line_range_count_type,
                      mux_view_status_line, range_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_status_line_text_len_type, mux_view_status_line, text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_status_line_link_len_type, mux_view_status_line, link_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_status_line_has_fill_type, mux_view_status_line, has_fill, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_status_line_fill_colour_type,
                      mux_view_status_line, fill_colour, int32_t);

MUX_STATIC_ASSERT(view_pane_status_size, sizeof(mux_view_pane_status) == 52);
MUX_ASSERT_ALIGN(view_pane_status_align, mux_view_pane_status, 4);
MUX_STATIC_ASSERT(view_pane_status_pane_id_offset, offsetof(mux_view_pane_status, pane_id) == 0);
MUX_STATIC_ASSERT(view_pane_status_row_offset, offsetof(mux_view_pane_status, row) == 4);
MUX_STATIC_ASSERT(view_pane_status_col_offset, offsetof(mux_view_pane_status, col) == 8);
MUX_STATIC_ASSERT(view_pane_status_width_offset, offsetof(mux_view_pane_status, width) == 12);
MUX_STATIC_ASSERT(view_pane_status_offset_offset, offsetof(mux_view_pane_status, offset) == 16);
MUX_STATIC_ASSERT(view_pane_status_total_width_offset,
                  offsetof(mux_view_pane_status, total_width) == 20);
MUX_STATIC_ASSERT(view_pane_status_is_active_offset,
                  offsetof(mux_view_pane_status, is_active) == 24);
MUX_STATIC_ASSERT(view_pane_status_span_count_offset,
                  offsetof(mux_view_pane_status, span_count) == 28);
MUX_STATIC_ASSERT(view_pane_status_range_count_offset,
                  offsetof(mux_view_pane_status, range_count) == 32);
MUX_STATIC_ASSERT(view_pane_status_text_len_offset, offsetof(mux_view_pane_status, text_len) == 36);
MUX_STATIC_ASSERT(view_pane_status_link_len_offset, offsetof(mux_view_pane_status, link_len) == 40);
MUX_STATIC_ASSERT(view_pane_status_has_fill_offset, offsetof(mux_view_pane_status, has_fill) == 44);
MUX_STATIC_ASSERT(view_pane_status_fill_colour_offset,
                  offsetof(mux_view_pane_status, fill_colour) == 48);
MUX_ASSERT_FIELD_TYPE(view_pane_status_pane_id_type, mux_view_pane_status, pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_status_row_type, mux_view_pane_status, row, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_status_col_type, mux_view_pane_status, col, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_status_width_type, mux_view_pane_status, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_status_offset_type, mux_view_pane_status, offset, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_status_total_width_type,
                      mux_view_pane_status, total_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_status_is_active_type, mux_view_pane_status, is_active, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_status_span_count_type, mux_view_pane_status, span_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_status_range_count_type,
                      mux_view_pane_status, range_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_status_text_len_type, mux_view_pane_status, text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_status_link_len_type, mux_view_pane_status, link_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_status_has_fill_type, mux_view_pane_status, has_fill, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_pane_status_fill_colour_type,
                      mux_view_pane_status, fill_colour, int32_t);

MUX_STATIC_ASSERT(view_menu_size, sizeof(mux_view_menu) == 104);
MUX_ASSERT_ALIGN(view_menu_align, mux_view_menu, 4);
MUX_STATIC_ASSERT(view_menu_x_offset, offsetof(mux_view_menu, x) == 0);
MUX_STATIC_ASSERT(view_menu_y_offset, offsetof(mux_view_menu, y) == 4);
MUX_STATIC_ASSERT(view_menu_width_offset, offsetof(mux_view_menu, width) == 8);
MUX_STATIC_ASSERT(view_menu_height_offset, offsetof(mux_view_menu, height) == 12);
MUX_STATIC_ASSERT(view_menu_border_lines_offset, offsetof(mux_view_menu, border_lines) == 16);
MUX_STATIC_ASSERT(view_menu_has_selected_offset, offsetof(mux_view_menu, has_selected) == 20);
MUX_STATIC_ASSERT(view_menu_selected_offset, offsetof(mux_view_menu, selected) == 24);
MUX_STATIC_ASSERT(view_menu_style_offset, offsetof(mux_view_menu, style) == 28);
MUX_STATIC_ASSERT(view_menu_selected_style_offset, offsetof(mux_view_menu, selected_style) == 44);
MUX_STATIC_ASSERT(view_menu_border_style_offset, offsetof(mux_view_menu, border_style) == 60);
MUX_STATIC_ASSERT(view_menu_title_span_count_offset,
                  offsetof(mux_view_menu, title_span_count) == 76);
MUX_STATIC_ASSERT(view_menu_title_text_len_offset, offsetof(mux_view_menu, title_text_len) == 80);
MUX_STATIC_ASSERT(view_menu_title_link_len_offset, offsetof(mux_view_menu, title_link_len) == 84);
MUX_STATIC_ASSERT(view_menu_row_count_offset, offsetof(mux_view_menu, row_count) == 88);
MUX_STATIC_ASSERT(view_menu_title_range_count_offset,
                  offsetof(mux_view_menu, title_range_count) == 92);
MUX_STATIC_ASSERT(view_menu_title_has_fill_offset, offsetof(mux_view_menu, title_has_fill) == 96);
MUX_STATIC_ASSERT(view_menu_title_fill_colour_offset,
                  offsetof(mux_view_menu, title_fill_colour) == 100);
MUX_ASSERT_FIELD_TYPE(view_menu_x_type, mux_view_menu, x, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_y_type, mux_view_menu, y, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_width_type, mux_view_menu, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_height_type, mux_view_menu, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_border_lines_type, mux_view_menu, border_lines, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_has_selected_type, mux_view_menu, has_selected, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_selected_type, mux_view_menu, selected, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_style_type, mux_view_menu, style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(view_menu_selected_style_type, mux_view_menu, selected_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(view_menu_border_style_type, mux_view_menu, border_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(view_menu_title_span_count_type, mux_view_menu, title_span_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_title_text_len_type, mux_view_menu, title_text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_title_link_len_type, mux_view_menu, title_link_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_row_count_type, mux_view_menu, row_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_title_range_count_type, mux_view_menu, title_range_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_title_has_fill_type, mux_view_menu, title_has_fill, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_title_fill_colour_type, mux_view_menu, title_fill_colour, int32_t);

MUX_STATIC_ASSERT(view_menu_row_size, sizeof(mux_view_menu_row) == 44);
MUX_ASSERT_ALIGN(view_menu_row_align, mux_view_menu_row, 4);
MUX_STATIC_ASSERT(view_menu_row_flags_offset, offsetof(mux_view_menu_row, flags) == 0);
MUX_STATIC_ASSERT(view_menu_row_span_count_offset, offsetof(mux_view_menu_row, span_count) == 4);
MUX_STATIC_ASSERT(view_menu_row_text_len_offset, offsetof(mux_view_menu_row, text_len) == 8);
MUX_STATIC_ASSERT(view_menu_row_link_len_offset, offsetof(mux_view_menu_row, link_len) == 12);
MUX_STATIC_ASSERT(view_menu_row_style_offset, offsetof(mux_view_menu_row, style) == 16);
MUX_STATIC_ASSERT(view_menu_row_range_count_offset, offsetof(mux_view_menu_row, range_count) == 32);
MUX_STATIC_ASSERT(view_menu_row_has_fill_offset, offsetof(mux_view_menu_row, has_fill) == 36);
MUX_STATIC_ASSERT(view_menu_row_fill_colour_offset, offsetof(mux_view_menu_row, fill_colour) == 40);
MUX_ASSERT_FIELD_TYPE(view_menu_row_flags_type, mux_view_menu_row, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_row_span_count_type, mux_view_menu_row, span_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_row_text_len_type, mux_view_menu_row, text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_row_link_len_type, mux_view_menu_row, link_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_row_style_type, mux_view_menu_row, style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(view_menu_row_range_count_type, mux_view_menu_row, range_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_row_has_fill_type, mux_view_menu_row, has_fill, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_menu_row_fill_colour_type, mux_view_menu_row, fill_colour, int32_t);

MUX_STATIC_ASSERT(view_popup_size, sizeof(mux_view_popup) == 76);
MUX_ASSERT_ALIGN(view_popup_align, mux_view_popup, 4);
MUX_STATIC_ASSERT(view_popup_x_offset, offsetof(mux_view_popup, x) == 0);
MUX_STATIC_ASSERT(view_popup_y_offset, offsetof(mux_view_popup, y) == 4);
MUX_STATIC_ASSERT(view_popup_width_offset, offsetof(mux_view_popup, width) == 8);
MUX_STATIC_ASSERT(view_popup_height_offset, offsetof(mux_view_popup, height) == 12);
MUX_STATIC_ASSERT(view_popup_border_lines_offset, offsetof(mux_view_popup, border_lines) == 16);
MUX_STATIC_ASSERT(view_popup_style_offset, offsetof(mux_view_popup, style) == 20);
MUX_STATIC_ASSERT(view_popup_border_style_offset, offsetof(mux_view_popup, border_style) == 36);
MUX_STATIC_ASSERT(view_popup_title_span_count_offset,
                  offsetof(mux_view_popup, title_span_count) == 52);
MUX_STATIC_ASSERT(view_popup_title_text_len_offset,
                  offsetof(mux_view_popup, title_text_len) == 56);
MUX_STATIC_ASSERT(view_popup_title_link_len_offset,
                  offsetof(mux_view_popup, title_link_len) == 60);
MUX_STATIC_ASSERT(view_popup_title_range_count_offset,
                  offsetof(mux_view_popup, title_range_count) == 64);
MUX_STATIC_ASSERT(view_popup_title_has_fill_offset,
                  offsetof(mux_view_popup, title_has_fill) == 68);
MUX_STATIC_ASSERT(view_popup_title_fill_colour_offset,
                  offsetof(mux_view_popup, title_fill_colour) == 72);
MUX_ASSERT_FIELD_TYPE(view_popup_x_type, mux_view_popup, x, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_popup_y_type, mux_view_popup, y, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_popup_width_type, mux_view_popup, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_popup_height_type, mux_view_popup, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_popup_border_lines_type, mux_view_popup, border_lines, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_popup_style_type, mux_view_popup, style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(view_popup_border_style_type, mux_view_popup, border_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(view_popup_title_span_count_type,
                      mux_view_popup, title_span_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_popup_title_text_len_type, mux_view_popup, title_text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_popup_title_link_len_type, mux_view_popup, title_link_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_popup_title_range_count_type,
                      mux_view_popup, title_range_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_popup_title_has_fill_type, mux_view_popup, title_has_fill, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_popup_title_fill_colour_type,
                      mux_view_popup, title_fill_colour, int32_t);

MUX_STATIC_ASSERT(client_view_size, sizeof(mux_client_view) == 384);
MUX_ASSERT_ALIGN(client_view_align, mux_client_view, 4);
MUX_STATIC_ASSERT(client_view_client_id_offset, offsetof(mux_client_view, client_id) == 0);
MUX_STATIC_ASSERT(client_view_client_width_offset, offsetof(mux_client_view, client_width) == 4);
MUX_STATIC_ASSERT(client_view_client_height_offset, offsetof(mux_client_view, client_height) == 8);
MUX_STATIC_ASSERT(client_view_has_session_offset, offsetof(mux_client_view, has_session) == 12);
MUX_STATIC_ASSERT(client_view_session_id_offset, offsetof(mux_client_view, session_id) == 16);
MUX_STATIC_ASSERT(client_view_has_window_index_offset,
                  offsetof(mux_client_view, has_window_index) == 20);
MUX_STATIC_ASSERT(client_view_window_index_offset, offsetof(mux_client_view, window_index) == 24);
MUX_STATIC_ASSERT(client_view_has_window_offset, offsetof(mux_client_view, has_window) == 28);
MUX_STATIC_ASSERT(client_view_window_id_offset, offsetof(mux_client_view, window_id) == 32);
MUX_STATIC_ASSERT(client_view_window_width_offset, offsetof(mux_client_view, window_width) == 36);
MUX_STATIC_ASSERT(client_view_window_height_offset, offsetof(mux_client_view, window_height) == 40);
MUX_STATIC_ASSERT(client_view_viewport_x_offset, offsetof(mux_client_view, viewport_x) == 44);
MUX_STATIC_ASSERT(client_view_viewport_y_offset, offsetof(mux_client_view, viewport_y) == 48);
MUX_STATIC_ASSERT(client_view_viewport_width_offset,
                  offsetof(mux_client_view, viewport_width) == 52);
MUX_STATIC_ASSERT(client_view_viewport_height_offset,
                  offsetof(mux_client_view, viewport_height) == 56);
MUX_STATIC_ASSERT(client_view_has_status_row_offset,
                  offsetof(mux_client_view, has_status_row) == 60);
MUX_STATIC_ASSERT(client_view_status_row_offset, offsetof(mux_client_view, status_row) == 64);
MUX_STATIC_ASSERT(client_view_status_lines_offset, offsetof(mux_client_view, status_lines) == 68);
MUX_STATIC_ASSERT(client_view_window_row_offset, offsetof(mux_client_view, window_row) == 72);
MUX_STATIC_ASSERT(client_view_window_area_height_offset,
                  offsetof(mux_client_view, window_area_height) == 76);
MUX_STATIC_ASSERT(client_view_status_position_offset,
                  offsetof(mux_client_view, status_position) == 80);
MUX_STATIC_ASSERT(client_view_status_style_offset, offsetof(mux_client_view, status_style) == 84);
MUX_STATIC_ASSERT(client_view_border_status_offset,
                  offsetof(mux_client_view, border_status) == 100);
MUX_STATIC_ASSERT(client_view_border_lines_offset, offsetof(mux_client_view, border_lines) == 104);
MUX_STATIC_ASSERT(client_view_border_indicators_offset,
                  offsetof(mux_client_view, border_indicators) == 108);
MUX_STATIC_ASSERT(client_view_border_style_offset, offsetof(mux_client_view, border_style) == 112);
MUX_STATIC_ASSERT(client_view_active_border_style_offset,
                  offsetof(mux_client_view, active_border_style) == 128);
MUX_STATIC_ASSERT(client_view_has_active_pane_offset,
                  offsetof(mux_client_view, has_active_pane) == 144);
MUX_STATIC_ASSERT(client_view_active_pane_id_offset,
                  offsetof(mux_client_view, active_pane_id) == 148);
MUX_STATIC_ASSERT(client_view_has_marked_pane_offset,
                  offsetof(mux_client_view, has_marked_pane) == 152);
MUX_STATIC_ASSERT(client_view_marked_pane_id_offset,
                  offsetof(mux_client_view, marked_pane_id) == 156);
MUX_STATIC_ASSERT(client_view_status_override_kind_offset,
                  offsetof(mux_client_view, status_override_kind) == 160);
MUX_STATIC_ASSERT(client_view_status_override_row_offset,
                  offsetof(mux_client_view, status_override_row) == 164);
MUX_STATIC_ASSERT(client_view_status_override_x_offset,
                  offsetof(mux_client_view, status_override_x) == 168);
MUX_STATIC_ASSERT(client_view_status_override_width_offset,
                  offsetof(mux_client_view, status_override_width) == 172);
MUX_STATIC_ASSERT(client_view_status_override_style_offset,
                  offsetof(mux_client_view, status_override_style) == 176);
MUX_STATIC_ASSERT(client_view_has_menu_overlay_offset,
                  offsetof(mux_client_view, has_menu_overlay) == 192);
MUX_STATIC_ASSERT(client_view_menu_client_id_offset,
                  offsetof(mux_client_view, menu_client_id) == 196);
MUX_STATIC_ASSERT(client_view_has_display_panes_offset,
                  offsetof(mux_client_view, has_display_panes) == 200);
MUX_STATIC_ASSERT(client_view_display_panes_pane_id_offset,
                  offsetof(mux_client_view, display_panes_pane_id) == 204);
MUX_STATIC_ASSERT(client_view_display_panes_source_window_offset,
                  offsetof(mux_client_view, display_panes_source_window) == 208);
MUX_STATIC_ASSERT(client_view_display_panes_count_offset,
                  offsetof(mux_client_view, display_panes_count) == 212);
MUX_STATIC_ASSERT(client_view_display_panes_base_index_offset,
                  offsetof(mux_client_view, display_panes_base_index) == 216);
MUX_STATIC_ASSERT(client_view_pane_count_offset, offsetof(mux_client_view, pane_count) == 220);
MUX_STATIC_ASSERT(client_view_run_count_offset, offsetof(mux_client_view, run_count) == 224);
MUX_STATIC_ASSERT(client_view_pane_status_count_offset,
                  offsetof(mux_client_view, pane_status_count) == 228);
MUX_STATIC_ASSERT(client_view_status_line_count_offset,
                  offsetof(mux_client_view, status_line_count) == 232);
MUX_STATIC_ASSERT(client_view_override_span_count_offset,
                  offsetof(mux_client_view, override_span_count) == 236);
MUX_STATIC_ASSERT(client_view_override_text_len_offset,
                  offsetof(mux_client_view, override_text_len) == 240);
MUX_STATIC_ASSERT(client_view_override_link_len_offset,
                  offsetof(mux_client_view, override_link_len) == 244);
MUX_STATIC_ASSERT(client_view_override_raw_text_len_offset,
                  offsetof(mux_client_view, override_raw_text_len) == 248);
MUX_STATIC_ASSERT(client_view_has_override_cursor_x_offset,
                  offsetof(mux_client_view, has_override_cursor_x) == 252);
MUX_STATIC_ASSERT(client_view_override_cursor_x_offset,
                  offsetof(mux_client_view, override_cursor_x) == 256);
MUX_STATIC_ASSERT(client_view_inside_fill_offset, offsetof(mux_client_view, inside_fill) == 260);
MUX_STATIC_ASSERT(client_view_outside_fill_offset, offsetof(mux_client_view, outside_fill) == 312);
MUX_STATIC_ASSERT(client_view_has_popup_overlay_offset,
                  offsetof(mux_client_view, has_popup_overlay) == 364);
MUX_STATIC_ASSERT(client_view_popup_client_id_offset,
                  offsetof(mux_client_view, popup_client_id) == 368);
MUX_STATIC_ASSERT(client_view_override_range_count_offset,
                  offsetof(mux_client_view, override_range_count) == 372);
MUX_STATIC_ASSERT(client_view_override_has_fill_offset,
                  offsetof(mux_client_view, override_has_fill) == 376);
MUX_STATIC_ASSERT(client_view_override_fill_colour_offset,
                  offsetof(mux_client_view, override_fill_colour) == 380);
MUX_ASSERT_FIELD_TYPE(client_view_client_id_type, mux_client_view, client_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_client_width_type, mux_client_view, client_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_client_height_type, mux_client_view, client_height, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_has_session_type, mux_client_view, has_session, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_session_id_type, mux_client_view, session_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_has_window_index_type,
                      mux_client_view, has_window_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_window_index_type, mux_client_view, window_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_has_window_type, mux_client_view, has_window, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_window_id_type, mux_client_view, window_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_window_width_type, mux_client_view, window_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_window_height_type, mux_client_view, window_height, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_viewport_x_type, mux_client_view, viewport_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_viewport_y_type, mux_client_view, viewport_y, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_viewport_width_type, mux_client_view, viewport_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_viewport_height_type, mux_client_view, viewport_height, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_has_status_row_type, mux_client_view, has_status_row, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_status_row_type, mux_client_view, status_row, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_status_lines_type, mux_client_view, status_lines, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_window_row_type, mux_client_view, window_row, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_window_area_height_type,
                      mux_client_view, window_area_height, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_status_position_type, mux_client_view, status_position, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_status_style_type,
                      mux_client_view, status_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(client_view_border_status_type, mux_client_view, border_status, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_border_lines_type, mux_client_view, border_lines, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_border_indicators_type,
                      mux_client_view, border_indicators, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_border_style_type,
                      mux_client_view, border_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(client_view_active_border_style_type,
                      mux_client_view, active_border_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(client_view_has_active_pane_type, mux_client_view, has_active_pane, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_active_pane_id_type, mux_client_view, active_pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_has_marked_pane_type, mux_client_view, has_marked_pane, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_marked_pane_id_type, mux_client_view, marked_pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_status_override_kind_type,
                      mux_client_view, status_override_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_status_override_row_type,
                      mux_client_view, status_override_row, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_status_override_x_type,
                      mux_client_view, status_override_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_status_override_width_type,
                      mux_client_view, status_override_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_status_override_style_type,
                      mux_client_view, status_override_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(client_view_has_menu_overlay_type,
                      mux_client_view, has_menu_overlay, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_menu_client_id_type, mux_client_view, menu_client_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_has_display_panes_type,
                      mux_client_view, has_display_panes, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_display_panes_pane_id_type,
                      mux_client_view, display_panes_pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_display_panes_source_window_type,
                      mux_client_view, display_panes_source_window, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_display_panes_count_type,
                      mux_client_view, display_panes_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_display_panes_base_index_type,
                      mux_client_view, display_panes_base_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_pane_count_type, mux_client_view, pane_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_run_count_type, mux_client_view, run_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_pane_status_count_type,
                      mux_client_view, pane_status_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_status_line_count_type,
                      mux_client_view, status_line_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_override_span_count_type,
                      mux_client_view, override_span_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_override_text_len_type,
                      mux_client_view, override_text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_override_link_len_type,
                      mux_client_view, override_link_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_override_raw_text_len_type,
                      mux_client_view, override_raw_text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_has_override_cursor_x_type,
                      mux_client_view, has_override_cursor_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_override_cursor_x_type,
                      mux_client_view, override_cursor_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_inside_fill_type, mux_client_view, inside_fill, mux_fill_cell);
MUX_ASSERT_FIELD_TYPE(client_view_outside_fill_type, mux_client_view, outside_fill, mux_fill_cell);
MUX_ASSERT_FIELD_TYPE(client_view_has_popup_overlay_type,
                      mux_client_view, has_popup_overlay, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_popup_client_id_type,
                      mux_client_view, popup_client_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_override_range_count_type,
                      mux_client_view, override_range_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_override_has_fill_type,
                      mux_client_view, override_has_fill, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_view_override_fill_colour_type,
                      mux_client_view, override_fill_colour, int32_t);

MUX_STATIC_ASSERT(view_display_panes_size, sizeof(mux_view_display_panes) == 52);
MUX_ASSERT_ALIGN(view_display_panes_align, mux_view_display_panes, 4);
MUX_STATIC_ASSERT(view_display_panes_pane_id_offset,
                  offsetof(mux_view_display_panes, pane_id) == 0);
MUX_STATIC_ASSERT(view_display_panes_source_window_offset,
                  offsetof(mux_view_display_panes, source_window) == 4);
MUX_STATIC_ASSERT(view_display_panes_pane_count_offset,
                  offsetof(mux_view_display_panes, pane_count) == 8);
MUX_STATIC_ASSERT(view_display_panes_base_index_offset,
                  offsetof(mux_view_display_panes, base_index) == 12);
MUX_STATIC_ASSERT(view_display_panes_width_offset,
                  offsetof(mux_view_display_panes, width) == 16);
MUX_STATIC_ASSERT(view_display_panes_height_offset,
                  offsetof(mux_view_display_panes, height) == 20);
MUX_STATIC_ASSERT(view_display_panes_entry_count_offset,
                  offsetof(mux_view_display_panes, entry_count) == 24);
MUX_STATIC_ASSERT(view_display_panes_colour_offset,
                  offsetof(mux_view_display_panes, colour) == 28);
MUX_STATIC_ASSERT(view_display_panes_active_colour_offset,
                  offsetof(mux_view_display_panes, active_colour) == 32);
MUX_STATIC_ASSERT(view_display_panes_border_style_offset,
                  offsetof(mux_view_display_panes, border_style) == 36);
MUX_ASSERT_FIELD_TYPE(view_display_panes_pane_id_type,
                      mux_view_display_panes, pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_panes_source_window_type,
                      mux_view_display_panes, source_window, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_panes_pane_count_type,
                      mux_view_display_panes, pane_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_panes_base_index_type,
                      mux_view_display_panes, base_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_panes_width_type,
                      mux_view_display_panes, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_panes_height_type,
                      mux_view_display_panes, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_panes_entry_count_type,
                      mux_view_display_panes, entry_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_panes_colour_type,
                      mux_view_display_panes, colour, int32_t);
MUX_ASSERT_FIELD_TYPE(view_display_panes_active_colour_type,
                      mux_view_display_panes, active_colour, int32_t);
MUX_ASSERT_FIELD_TYPE(view_display_panes_border_style_type,
                      mux_view_display_panes, border_style, mux_cell_style);

MUX_STATIC_ASSERT(view_display_pane_entry_size, sizeof(mux_view_display_pane_entry) == 76);
MUX_ASSERT_ALIGN(view_display_pane_entry_align, mux_view_display_pane_entry, 4);
MUX_STATIC_ASSERT(view_display_pane_entry_pane_id_offset,
                  offsetof(mux_view_display_pane_entry, pane_id) == 0);
MUX_STATIC_ASSERT(view_display_pane_entry_number_offset,
                  offsetof(mux_view_display_pane_entry, number) == 4);
MUX_STATIC_ASSERT(view_display_pane_entry_key_byte_offset,
                  offsetof(mux_view_display_pane_entry, key_byte) == 8);
MUX_STATIC_ASSERT(view_display_pane_entry_x_offset,
                  offsetof(mux_view_display_pane_entry, x) == 12);
MUX_STATIC_ASSERT(view_display_pane_entry_y_offset,
                  offsetof(mux_view_display_pane_entry, y) == 16);
MUX_STATIC_ASSERT(view_display_pane_entry_width_offset,
                  offsetof(mux_view_display_pane_entry, width) == 20);
MUX_STATIC_ASSERT(view_display_pane_entry_height_offset,
                  offsetof(mux_view_display_pane_entry, height) == 24);
MUX_STATIC_ASSERT(view_display_pane_entry_flags_offset,
                  offsetof(mux_view_display_pane_entry, flags) == 28);
MUX_STATIC_ASSERT(view_display_pane_entry_colour_offset,
                  offsetof(mux_view_display_pane_entry, colour) == 32);
MUX_STATIC_ASSERT(view_display_pane_entry_style_offset,
                  offsetof(mux_view_display_pane_entry, style) == 36);
MUX_STATIC_ASSERT(view_display_pane_entry_format_span_count_offset,
                  offsetof(mux_view_display_pane_entry, format_span_count) == 52);
MUX_STATIC_ASSERT(view_display_pane_entry_format_text_len_offset,
                  offsetof(mux_view_display_pane_entry, format_text_len) == 56);
MUX_STATIC_ASSERT(view_display_pane_entry_format_link_len_offset,
                  offsetof(mux_view_display_pane_entry, format_link_len) == 60);
MUX_STATIC_ASSERT(view_display_pane_entry_format_range_count_offset,
                  offsetof(mux_view_display_pane_entry, format_range_count) == 64);
MUX_STATIC_ASSERT(view_display_pane_entry_format_has_fill_offset,
                  offsetof(mux_view_display_pane_entry, format_has_fill) == 68);
MUX_STATIC_ASSERT(view_display_pane_entry_format_fill_colour_offset,
                  offsetof(mux_view_display_pane_entry, format_fill_colour) == 72);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_pane_id_type,
                      mux_view_display_pane_entry, pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_number_type,
                      mux_view_display_pane_entry, number, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_key_byte_type,
                      mux_view_display_pane_entry, key_byte, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_x_type,
                      mux_view_display_pane_entry, x, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_y_type,
                      mux_view_display_pane_entry, y, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_width_type,
                      mux_view_display_pane_entry, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_height_type,
                      mux_view_display_pane_entry, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_flags_type,
                      mux_view_display_pane_entry, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_colour_type,
                      mux_view_display_pane_entry, colour, int32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_style_type,
                      mux_view_display_pane_entry, style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_format_span_count_type,
                      mux_view_display_pane_entry, format_span_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_format_text_len_type,
                      mux_view_display_pane_entry, format_text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_format_link_len_type,
                      mux_view_display_pane_entry, format_link_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_format_range_count_type,
                      mux_view_display_pane_entry, format_range_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_format_has_fill_type,
                      mux_view_display_pane_entry, format_has_fill, uint32_t);
MUX_ASSERT_FIELD_TYPE(view_display_pane_entry_format_fill_colour_type,
                      mux_view_display_pane_entry, format_fill_colour, int32_t);

MUX_STATIC_ASSERT(session_info_size, sizeof(mux_session_info) == 64);
MUX_ASSERT_ALIGN(session_info_align, mux_session_info, 8);
MUX_STATIC_ASSERT(session_info_id_offset, offsetof(mux_session_info, id) == 0);
MUX_STATIC_ASSERT(session_info_window_count_offset,
                  offsetof(mux_session_info, window_count) == 4);
MUX_STATIC_ASSERT(session_info_current_window_index_offset,
                  offsetof(mux_session_info, current_window_index) == 8);
MUX_STATIC_ASSERT(session_info_has_last_window_index_offset,
                  offsetof(mux_session_info, has_last_window_index) == 12);
MUX_STATIC_ASSERT(session_info_last_window_index_offset,
                  offsetof(mux_session_info, last_window_index) == 16);
MUX_STATIC_ASSERT(session_info_attached_count_offset,
                  offsetof(mux_session_info, attached_count) == 20);
MUX_STATIC_ASSERT(session_info_default_width_offset,
                  offsetof(mux_session_info, default_width) == 24);
MUX_STATIC_ASSERT(session_info_default_height_offset,
                  offsetof(mux_session_info, default_height) == 28);
MUX_STATIC_ASSERT(session_info_name_len_offset, offsetof(mux_session_info, name_len) == 32);
MUX_STATIC_ASSERT(session_info_has_group_offset, offsetof(mux_session_info, has_group) == 36);
MUX_STATIC_ASSERT(session_info_group_len_offset, offsetof(mux_session_info, group_len) == 40);
MUX_STATIC_ASSERT(session_info_pad_offset, offsetof(mux_session_info, pad) == 44);
MUX_STATIC_ASSERT(session_info_created_sec_offset, offsetof(mux_session_info, created_sec) == 48);
MUX_STATIC_ASSERT(session_info_activity_sec_offset, offsetof(mux_session_info, activity_sec) == 56);
MUX_ASSERT_FIELD_TYPE(session_info_id_type, mux_session_info, id, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_info_window_count_type, mux_session_info, window_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_info_current_window_index_type,
                      mux_session_info, current_window_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_info_has_last_window_index_type,
                      mux_session_info, has_last_window_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_info_last_window_index_type,
                      mux_session_info, last_window_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_info_attached_count_type, mux_session_info, attached_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_info_default_width_type, mux_session_info, default_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_info_default_height_type, mux_session_info, default_height, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_info_name_len_type, mux_session_info, name_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_info_has_group_type, mux_session_info, has_group, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_info_group_len_type, mux_session_info, group_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_info_pad_type, mux_session_info, pad, uint32_t);
MUX_ASSERT_FIELD_TYPE(session_info_created_sec_type, mux_session_info, created_sec, int64_t);
MUX_ASSERT_FIELD_TYPE(session_info_activity_sec_type, mux_session_info, activity_sec, int64_t);

MUX_STATIC_ASSERT(client_details_size, sizeof(mux_client_details) == 136);
MUX_ASSERT_ALIGN(client_details_align, mux_client_details, 8);
MUX_STATIC_ASSERT(client_details_id_offset, offsetof(mux_client_details, id) == 0);
MUX_STATIC_ASSERT(client_details_kind_offset, offsetof(mux_client_details, kind) == 4);
MUX_STATIC_ASSERT(client_details_has_session_offset,
                  offsetof(mux_client_details, has_session) == 8);
MUX_STATIC_ASSERT(client_details_session_id_offset,
                  offsetof(mux_client_details, session_id) == 12);
MUX_STATIC_ASSERT(client_details_has_last_session_offset,
                  offsetof(mux_client_details, has_last_session) == 16);
MUX_STATIC_ASSERT(client_details_last_session_id_offset,
                  offsetof(mux_client_details, last_session_id) == 20);
MUX_STATIC_ASSERT(client_details_width_offset, offsetof(mux_client_details, width) == 24);
MUX_STATIC_ASSERT(client_details_height_offset, offsetof(mux_client_details, height) == 28);
MUX_STATIC_ASSERT(client_details_cell_width_offset, offsetof(mux_client_details, cell_width) == 32);
MUX_STATIC_ASSERT(client_details_cell_height_offset,
                  offsetof(mux_client_details, cell_height) == 36);
MUX_STATIC_ASSERT(client_details_flags_offset, offsetof(mux_client_details, flags) == 40);
MUX_STATIC_ASSERT(client_details_features_offset, offsetof(mux_client_details, features) == 44);
MUX_STATIC_ASSERT(client_details_has_theme_offset, offsetof(mux_client_details, has_theme) == 48);
MUX_STATIC_ASSERT(client_details_theme_offset, offsetof(mux_client_details, theme) == 52);
MUX_STATIC_ASSERT(client_details_has_pan_window_offset,
                  offsetof(mux_client_details, has_pan_window) == 56);
MUX_STATIC_ASSERT(client_details_pan_window_id_offset,
                  offsetof(mux_client_details, pan_window_id) == 60);
MUX_STATIC_ASSERT(client_details_pan_ox_offset, offsetof(mux_client_details, pan_ox) == 64);
MUX_STATIC_ASSERT(client_details_pan_oy_offset, offsetof(mux_client_details, pan_oy) == 68);
MUX_STATIC_ASSERT(client_details_pan_oox_offset, offsetof(mux_client_details, pan_oox) == 72);
MUX_STATIC_ASSERT(client_details_pan_ooy_offset, offsetof(mux_client_details, pan_ooy) == 76);
MUX_STATIC_ASSERT(client_details_pan_osx_offset, offsetof(mux_client_details, pan_osx) == 80);
MUX_STATIC_ASSERT(client_details_pan_osy_offset, offsetof(mux_client_details, pan_osy) == 84);
MUX_STATIC_ASSERT(client_details_pan_oflag_offset, offsetof(mux_client_details, pan_oflag) == 88);
MUX_STATIC_ASSERT(client_details_overlay_flags_offset,
                  offsetof(mux_client_details, overlay_flags) == 92);
MUX_STATIC_ASSERT(client_details_name_len_offset, offsetof(mux_client_details, name_len) == 96);
MUX_STATIC_ASSERT(client_details_tty_len_offset, offsetof(mux_client_details, tty_len) == 100);
MUX_STATIC_ASSERT(client_details_key_table_len_offset,
                  offsetof(mux_client_details, key_table_len) == 104);
MUX_STATIC_ASSERT(client_details_message_len_offset,
                  offsetof(mux_client_details, message_len) == 108);
MUX_STATIC_ASSERT(client_details_created_sec_offset,
                  offsetof(mux_client_details, created_sec) == 112);
MUX_STATIC_ASSERT(client_details_activity_sec_offset,
                  offsetof(mux_client_details, activity_sec) == 120);
MUX_STATIC_ASSERT(client_details_activity_usec_offset,
                  offsetof(mux_client_details, activity_usec) == 128);
MUX_ASSERT_FIELD_TYPE(client_details_id_type, mux_client_details, id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_kind_type, mux_client_details, kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_has_session_type, mux_client_details, has_session, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_session_id_type, mux_client_details, session_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_has_last_session_type,
                      mux_client_details, has_last_session, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_last_session_id_type,
                      mux_client_details, last_session_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_width_type, mux_client_details, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_height_type, mux_client_details, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_cell_width_type, mux_client_details, cell_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_cell_height_type, mux_client_details, cell_height, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_flags_type, mux_client_details, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_features_type, mux_client_details, features, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_has_theme_type, mux_client_details, has_theme, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_theme_type, mux_client_details, theme, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_has_pan_window_type,
                      mux_client_details, has_pan_window, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_pan_window_id_type,
                      mux_client_details, pan_window_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_pan_ox_type, mux_client_details, pan_ox, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_pan_oy_type, mux_client_details, pan_oy, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_pan_oox_type, mux_client_details, pan_oox, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_pan_ooy_type, mux_client_details, pan_ooy, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_pan_osx_type, mux_client_details, pan_osx, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_pan_osy_type, mux_client_details, pan_osy, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_pan_oflag_type, mux_client_details, pan_oflag, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_overlay_flags_type,
                      mux_client_details, overlay_flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_name_len_type, mux_client_details, name_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_tty_len_type, mux_client_details, tty_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_key_table_len_type,
                      mux_client_details, key_table_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_message_len_type, mux_client_details, message_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(client_details_created_sec_type, mux_client_details, created_sec, int64_t);
MUX_ASSERT_FIELD_TYPE(client_details_activity_sec_type, mux_client_details, activity_sec, int64_t);
MUX_ASSERT_FIELD_TYPE(client_details_activity_usec_type,
                      mux_client_details, activity_usec, int64_t);

MUX_STATIC_ASSERT(control_pane_output_size, sizeof(mux_control_pane_output) == 8);
MUX_ASSERT_ALIGN(control_pane_output_align, mux_control_pane_output, 4);
MUX_STATIC_ASSERT(control_pane_output_flags_offset,
                  offsetof(mux_control_pane_output, flags) == 0);
MUX_STATIC_ASSERT(control_pane_output_pause_after_ms_offset,
                  offsetof(mux_control_pane_output, pause_after_ms) == 4);
MUX_ASSERT_FIELD_TYPE(control_pane_output_flags_type,
                      mux_control_pane_output, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(control_pane_output_pause_after_ms_type,
                      mux_control_pane_output, pause_after_ms, uint32_t);

MUX_STATIC_ASSERT(pane_facts_size, sizeof(mux_pane_facts) == 304);
MUX_ASSERT_ALIGN(pane_facts_align, mux_pane_facts, 8);
MUX_STATIC_ASSERT(pane_facts_pane_id_offset, offsetof(mux_pane_facts, pane_id) == 0);
MUX_STATIC_ASSERT(pane_facts_current_pid_offset, offsetof(mux_pane_facts, current_pid) == 4);
MUX_STATIC_ASSERT(pane_facts_alternate_screen_offset,
                  offsetof(mux_pane_facts, alternate_screen) == 8);
MUX_STATIC_ASSERT(pane_facts_mouse_modes_offset, offsetof(mux_pane_facts, mouse_modes) == 12);
MUX_STATIC_ASSERT(pane_facts_terminal_modes_offset, offsetof(mux_pane_facts, terminal_modes) == 16);
MUX_STATIC_ASSERT(pane_facts_flags_offset, offsetof(mux_pane_facts, flags) == 20);
MUX_STATIC_ASSERT(pane_facts_pipe_pid_offset, offsetof(mux_pane_facts, pipe_pid) == 24);
MUX_STATIC_ASSERT(pane_facts_last_theme_offset, offsetof(mux_pane_facts, last_theme) == 28);
MUX_STATIC_ASSERT(pane_facts_cmd_status_offset, offsetof(mux_pane_facts, cmd_status) == 32);
MUX_STATIC_ASSERT(pane_facts_dead_exit_kind_offset, offsetof(mux_pane_facts, dead_exit_kind) == 36);
MUX_STATIC_ASSERT(pane_facts_dead_exit_code_offset, offsetof(mux_pane_facts, dead_exit_code) == 40);
MUX_STATIC_ASSERT(pane_facts_tabs_count_offset, offsetof(mux_pane_facts, tabs_count) == 44);
MUX_STATIC_ASSERT(pane_facts_title_len_offset, offsetof(mux_pane_facts, title_len) == 48);
MUX_STATIC_ASSERT(pane_facts_working_directory_len_offset,
                  offsetof(mux_pane_facts, working_directory_len) == 52);
MUX_STATIC_ASSERT(pane_facts_current_command_len_offset,
                  offsetof(mux_pane_facts, current_command_len) == 56);
MUX_STATIC_ASSERT(pane_facts_cursor_character_len_offset,
                  offsetof(mux_pane_facts, cursor_character_len) == 60);
MUX_STATIC_ASSERT(pane_facts_search_string_len_offset,
                  offsetof(mux_pane_facts, search_string_len) == 64);
MUX_STATIC_ASSERT(pane_facts_path_len_offset, offsetof(mux_pane_facts, path_len) == 68);
MUX_STATIC_ASSERT(pane_facts_tty_len_offset, offsetof(mux_pane_facts, tty_len) == 72);
MUX_STATIC_ASSERT(pane_facts_start_path_len_offset, offsetof(mux_pane_facts, start_path_len) == 76);
MUX_STATIC_ASSERT(pane_facts_shell_len_offset, offsetof(mux_pane_facts, shell_len) == 80);
MUX_STATIC_ASSERT(pane_facts_sb_slider_y_offset, offsetof(mux_pane_facts, sb_slider_y) == 84);
MUX_STATIC_ASSERT(pane_facts_sb_slider_h_offset, offsetof(mux_pane_facts, sb_slider_h) == 88);
MUX_STATIC_ASSERT(pane_facts_start_command_count_offset,
                  offsetof(mux_pane_facts, start_command_count) == 92);
MUX_STATIC_ASSERT(pane_facts_dead_time_sec_offset, offsetof(mux_pane_facts, dead_time_sec) == 96);
MUX_STATIC_ASSERT(pane_facts_last_prompt_sec_offset,
                  offsetof(mux_pane_facts, last_prompt_sec) == 104);
MUX_STATIC_ASSERT(pane_facts_cmd_start_sec_offset, offsetof(mux_pane_facts, cmd_start_sec) == 112);
MUX_STATIC_ASSERT(pane_facts_cmd_end_sec_offset, offsetof(mux_pane_facts, cmd_end_sec) == 120);
MUX_STATIC_ASSERT(pane_facts_last_activity_ms_offset,
                  offsetof(mux_pane_facts, last_activity_ms) == 128);
MUX_STATIC_ASSERT(pane_facts_last_bell_ms_offset, offsetof(mux_pane_facts, last_bell_ms) == 136);
MUX_STATIC_ASSERT(pane_facts_key_modes_offset, offsetof(mux_pane_facts, key_modes) == 144);
MUX_STATIC_ASSERT(pane_facts_history_offset, offsetof(mux_pane_facts, history) == 176);
MUX_STATIC_ASSERT(pane_facts_output_offset, offsetof(mux_pane_facts, output) == 216);
MUX_STATIC_ASSERT(pane_facts_cursor_offset, offsetof(mux_pane_facts, cursor) == 232);
MUX_STATIC_ASSERT(pane_facts_progress_bar_offset, offsetof(mux_pane_facts, progress_bar) == 280);
MUX_STATIC_ASSERT(pane_facts_colours_offset, offsetof(mux_pane_facts, colours) == 288);
MUX_STATIC_ASSERT(pane_facts_scroll_region_offset, offsetof(mux_pane_facts, scroll_region) == 296);
MUX_ASSERT_FIELD_TYPE(pane_facts_pane_id_type, mux_pane_facts, pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_current_pid_type, mux_pane_facts, current_pid, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_alternate_screen_type, mux_pane_facts, alternate_screen, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_mouse_modes_type, mux_pane_facts, mouse_modes, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_terminal_modes_type, mux_pane_facts, terminal_modes, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_flags_type, mux_pane_facts, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_pipe_pid_type, mux_pane_facts, pipe_pid, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_last_theme_type, mux_pane_facts, last_theme, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_cmd_status_type, mux_pane_facts, cmd_status, int32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_dead_exit_kind_type, mux_pane_facts, dead_exit_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_dead_exit_code_type, mux_pane_facts, dead_exit_code, int32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_tabs_count_type, mux_pane_facts, tabs_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_title_len_type, mux_pane_facts, title_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_working_directory_len_type,
                      mux_pane_facts, working_directory_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_current_command_len_type,
                      mux_pane_facts, current_command_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_cursor_character_len_type,
                      mux_pane_facts, cursor_character_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_search_string_len_type,
                      mux_pane_facts, search_string_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_path_len_type, mux_pane_facts, path_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_tty_len_type, mux_pane_facts, tty_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_start_path_len_type, mux_pane_facts, start_path_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_shell_len_type, mux_pane_facts, shell_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_sb_slider_y_type, mux_pane_facts, sb_slider_y, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_sb_slider_h_type, mux_pane_facts, sb_slider_h, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_start_command_count_type,
                      mux_pane_facts, start_command_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_dead_time_sec_type, mux_pane_facts, dead_time_sec, int64_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_last_prompt_sec_type, mux_pane_facts, last_prompt_sec, int64_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_cmd_start_sec_type, mux_pane_facts, cmd_start_sec, int64_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_cmd_end_sec_type, mux_pane_facts, cmd_end_sec, int64_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_last_activity_ms_type, mux_pane_facts, last_activity_ms, uint64_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_last_bell_ms_type, mux_pane_facts, last_bell_ms, uint64_t);
MUX_ASSERT_FIELD_TYPE(pane_facts_key_modes_type, mux_pane_facts, key_modes, mux_pane_key_modes);
MUX_ASSERT_FIELD_TYPE(pane_facts_history_type, mux_pane_facts, history, mux_pane_history);
MUX_ASSERT_FIELD_TYPE(pane_facts_output_type, mux_pane_facts, output, mux_pane_output);
MUX_ASSERT_FIELD_TYPE(pane_facts_cursor_type, mux_pane_facts, cursor, mux_pane_cursor);
MUX_ASSERT_FIELD_TYPE(pane_facts_progress_bar_type,
                      mux_pane_facts, progress_bar, mux_pane_progress_bar);
MUX_ASSERT_FIELD_TYPE(pane_facts_colours_type, mux_pane_facts, colours, mux_pane_colours);
MUX_ASSERT_FIELD_TYPE(pane_facts_scroll_region_type,
                      mux_pane_facts, scroll_region, mux_pane_scroll_region);

MUX_STATIC_ASSERT(pane_mode_size, sizeof(mux_pane_mode) == 12);
MUX_ASSERT_ALIGN(pane_mode_align, mux_pane_mode, 4);
MUX_STATIC_ASSERT(pane_mode_top_mode_offset, offsetof(mux_pane_mode, top_mode) == 0);
MUX_STATIC_ASSERT(pane_mode_depth_offset, offsetof(mux_pane_mode, depth) == 4);
MUX_STATIC_ASSERT(pane_mode_has_prompt_offset, offsetof(mux_pane_mode, has_prompt) == 8);
MUX_ASSERT_FIELD_TYPE(pane_mode_top_mode_type, mux_pane_mode, top_mode, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_mode_depth_type, mux_pane_mode, depth, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_mode_has_prompt_type, mux_pane_mode, has_prompt, uint32_t);

MUX_STATIC_ASSERT(pane_clock_settings_size, sizeof(mux_pane_clock_settings) == 8);
MUX_ASSERT_ALIGN(pane_clock_settings_align, mux_pane_clock_settings, 4);
MUX_STATIC_ASSERT(pane_clock_settings_colour_offset,
                  offsetof(mux_pane_clock_settings, colour) == 0);
MUX_STATIC_ASSERT(pane_clock_settings_style_offset, offsetof(mux_pane_clock_settings, style) == 4);
MUX_ASSERT_FIELD_TYPE(pane_clock_settings_colour_type, mux_pane_clock_settings, colour, int32_t);
MUX_ASSERT_FIELD_TYPE(pane_clock_settings_style_type, mux_pane_clock_settings, style, uint32_t);

MUX_STATIC_ASSERT(pane_copy_settings_size, sizeof(mux_pane_copy_settings) == 224);
MUX_ASSERT_ALIGN(pane_copy_settings_align, mux_pane_copy_settings, 4);
MUX_STATIC_ASSERT(pane_copy_settings_source_pane_id_offset,
                  offsetof(mux_pane_copy_settings, source_pane_id) == 0);
MUX_STATIC_ASSERT(pane_copy_settings_repeat_prefix_offset,
                  offsetof(mux_pane_copy_settings, repeat_prefix) == 4);
MUX_STATIC_ASSERT(pane_copy_settings_source_offset, offsetof(mux_pane_copy_settings, source) == 8);
MUX_STATIC_ASSERT(pane_copy_settings_mode_keys_offset,
                  offsetof(mux_pane_copy_settings, mode_keys) == 12);
MUX_STATIC_ASSERT(pane_copy_settings_cursor_drag_offset,
                  offsetof(mux_pane_copy_settings, cursor_drag) == 16);
MUX_STATIC_ASSERT(pane_copy_settings_line_selection_offset,
                  offsetof(mux_pane_copy_settings, line_selection) == 20);
MUX_STATIC_ASSERT(pane_copy_settings_selection_mode_offset,
                  offsetof(mux_pane_copy_settings, selection_mode) == 24);
MUX_STATIC_ASSERT(pane_copy_settings_flags_offset, offsetof(mux_pane_copy_settings, flags) == 28);
MUX_STATIC_ASSERT(pane_copy_settings_wrap_search_offset,
                  offsetof(mux_pane_copy_settings, wrap_search) == 32);
MUX_STATIC_ASSERT(pane_copy_settings_line_numbers_offset,
                  offsetof(mux_pane_copy_settings, line_numbers) == 36);
MUX_STATIC_ASSERT(pane_copy_settings_line_numbers_option_offset,
                  offsetof(mux_pane_copy_settings, line_numbers_option) == 40);
MUX_STATIC_ASSERT(pane_copy_settings_recentre_state_offset,
                  offsetof(mux_pane_copy_settings, recentre_state) == 44);
MUX_STATIC_ASSERT(pane_copy_settings_search_direction_offset,
                  offsetof(mux_pane_copy_settings, search_direction) == 48);
MUX_STATIC_ASSERT(pane_copy_settings_search_last_direction_offset,
                  offsetof(mux_pane_copy_settings, search_last_direction) == 52);
MUX_STATIC_ASSERT(pane_copy_settings_search_kind_offset,
                  offsetof(mux_pane_copy_settings, search_kind) == 56);
MUX_STATIC_ASSERT(pane_copy_settings_jump_kind_offset,
                  offsetof(mux_pane_copy_settings, jump_kind) == 60);
MUX_STATIC_ASSERT(pane_copy_settings_search_text_len_offset,
                  offsetof(mux_pane_copy_settings, search_text_len) == 64);
MUX_STATIC_ASSERT(pane_copy_settings_jump_char_len_offset,
                  offsetof(mux_pane_copy_settings, jump_char_len) == 68);
MUX_STATIC_ASSERT(pane_copy_settings_word_separators_len_offset,
                  offsetof(mux_pane_copy_settings, word_separators_len) == 72);
MUX_STATIC_ASSERT(pane_copy_settings_position_format_len_offset,
                  offsetof(mux_pane_copy_settings, position_format_len) == 76);
MUX_STATIC_ASSERT(pane_copy_settings_mode_style_offset,
                  offsetof(mux_pane_copy_settings, mode_style) == 80);
MUX_STATIC_ASSERT(pane_copy_settings_selection_style_offset,
                  offsetof(mux_pane_copy_settings, selection_style) == 96);
MUX_STATIC_ASSERT(pane_copy_settings_match_style_offset,
                  offsetof(mux_pane_copy_settings, match_style) == 112);
MUX_STATIC_ASSERT(pane_copy_settings_current_match_style_offset,
                  offsetof(mux_pane_copy_settings, current_match_style) == 128);
MUX_STATIC_ASSERT(pane_copy_settings_mark_style_offset,
                  offsetof(mux_pane_copy_settings, mark_style) == 144);
MUX_STATIC_ASSERT(pane_copy_settings_position_style_offset,
                  offsetof(mux_pane_copy_settings, position_style) == 160);
MUX_STATIC_ASSERT(pane_copy_settings_line_number_style_offset,
                  offsetof(mux_pane_copy_settings, line_number_style) == 176);
MUX_STATIC_ASSERT(pane_copy_settings_current_line_number_style_offset,
                  offsetof(mux_pane_copy_settings, current_line_number_style) == 192);
MUX_STATIC_ASSERT(pane_copy_settings_current_line_style_offset,
                  offsetof(mux_pane_copy_settings, current_line_style) == 208);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_source_pane_id_type,
                      mux_pane_copy_settings, source_pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_repeat_prefix_type,
                      mux_pane_copy_settings, repeat_prefix, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_source_type, mux_pane_copy_settings, source, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_mode_keys_type,
                      mux_pane_copy_settings, mode_keys, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_cursor_drag_type,
                      mux_pane_copy_settings, cursor_drag, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_line_selection_type,
                      mux_pane_copy_settings, line_selection, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_selection_mode_type,
                      mux_pane_copy_settings, selection_mode, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_flags_type, mux_pane_copy_settings, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_wrap_search_type,
                      mux_pane_copy_settings, wrap_search, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_line_numbers_type,
                      mux_pane_copy_settings, line_numbers, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_line_numbers_option_type,
                      mux_pane_copy_settings, line_numbers_option, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_recentre_state_type,
                      mux_pane_copy_settings, recentre_state, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_search_direction_type,
                      mux_pane_copy_settings, search_direction, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_search_last_direction_type,
                      mux_pane_copy_settings, search_last_direction, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_search_kind_type,
                      mux_pane_copy_settings, search_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_jump_kind_type,
                      mux_pane_copy_settings, jump_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_search_text_len_type,
                      mux_pane_copy_settings, search_text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_jump_char_len_type,
                      mux_pane_copy_settings, jump_char_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_word_separators_len_type,
                      mux_pane_copy_settings, word_separators_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_position_format_len_type,
                      mux_pane_copy_settings, position_format_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_mode_style_type,
                      mux_pane_copy_settings, mode_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_selection_style_type,
                      mux_pane_copy_settings, selection_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_match_style_type,
                      mux_pane_copy_settings, match_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_current_match_style_type,
                      mux_pane_copy_settings, current_match_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_mark_style_type,
                      mux_pane_copy_settings, mark_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_position_style_type,
                      mux_pane_copy_settings, position_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_line_number_style_type,
                      mux_pane_copy_settings, line_number_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_current_line_number_style_type,
                      mux_pane_copy_settings, current_line_number_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(pane_copy_settings_current_line_style_type,
                      mux_pane_copy_settings, current_line_style, mux_cell_style);

MUX_STATIC_ASSERT(prompt_view_size, sizeof(mux_prompt_view) == 92);
MUX_ASSERT_ALIGN(prompt_view_align, mux_prompt_view, 4);
MUX_STATIC_ASSERT(prompt_view_owner_is_pane_offset, offsetof(mux_prompt_view, owner_is_pane) == 0);
MUX_STATIC_ASSERT(prompt_view_owner_id_offset, offsetof(mux_prompt_view, owner_id) == 4);
MUX_STATIC_ASSERT(prompt_view_row_offset, offsetof(mux_prompt_view, row) == 8);
MUX_STATIC_ASSERT(prompt_view_area_x_offset, offsetof(mux_prompt_view, area_x) == 12);
MUX_STATIC_ASSERT(prompt_view_area_width_offset, offsetof(mux_prompt_view, area_width) == 16);
MUX_STATIC_ASSERT(prompt_view_cursor_offset, offsetof(mux_prompt_view, cursor) == 20);
MUX_STATIC_ASSERT(prompt_view_cursor_column_offset, offsetof(mux_prompt_view, cursor_column) == 24);
MUX_STATIC_ASSERT(prompt_view_mode_offset, offsetof(mux_prompt_view, mode) == 28);
MUX_STATIC_ASSERT(prompt_view_prompt_type_offset, offsetof(mux_prompt_view, prompt_type) == 32);
MUX_STATIC_ASSERT(prompt_view_flags_offset, offsetof(mux_prompt_view, flags) == 36);
MUX_STATIC_ASSERT(prompt_view_style_offset, offsetof(mux_prompt_view, style) == 40);
MUX_STATIC_ASSERT(prompt_view_label_len_offset, offsetof(mux_prompt_view, label_len) == 56);
MUX_STATIC_ASSERT(prompt_view_text_len_offset, offsetof(mux_prompt_view, text_len) == 60);
MUX_STATIC_ASSERT(prompt_view_rendered_len_offset, offsetof(mux_prompt_view, rendered_len) == 64);
MUX_STATIC_ASSERT(prompt_view_span_count_offset, offsetof(mux_prompt_view, span_count) == 68);
MUX_STATIC_ASSERT(prompt_view_span_text_len_offset, offsetof(mux_prompt_view, span_text_len) == 72);
MUX_STATIC_ASSERT(prompt_view_span_link_len_offset, offsetof(mux_prompt_view, span_link_len) == 76);
MUX_STATIC_ASSERT(prompt_view_range_count_offset, offsetof(mux_prompt_view, range_count) == 80);
MUX_STATIC_ASSERT(prompt_view_has_fill_offset, offsetof(mux_prompt_view, has_fill) == 84);
MUX_STATIC_ASSERT(prompt_view_fill_colour_offset, offsetof(mux_prompt_view, fill_colour) == 88);
MUX_ASSERT_FIELD_TYPE(prompt_view_owner_is_pane_type, mux_prompt_view, owner_is_pane, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_owner_id_type, mux_prompt_view, owner_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_row_type, mux_prompt_view, row, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_area_x_type, mux_prompt_view, area_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_area_width_type, mux_prompt_view, area_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_cursor_type, mux_prompt_view, cursor, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_cursor_column_type, mux_prompt_view, cursor_column, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_mode_type, mux_prompt_view, mode, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_prompt_type_type, mux_prompt_view, prompt_type, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_flags_type, mux_prompt_view, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_style_type, mux_prompt_view, style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(prompt_view_label_len_type, mux_prompt_view, label_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_text_len_type, mux_prompt_view, text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_rendered_len_type, mux_prompt_view, rendered_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_span_count_type, mux_prompt_view, span_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_span_text_len_type, mux_prompt_view, span_text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_span_link_len_type, mux_prompt_view, span_link_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_range_count_type, mux_prompt_view, range_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_has_fill_type, mux_prompt_view, has_fill, uint32_t);
MUX_ASSERT_FIELD_TYPE(prompt_view_fill_colour_type, mux_prompt_view, fill_colour, int32_t);

MUX_STATIC_ASSERT(tree_view_size, sizeof(mux_tree_view) == 212);
MUX_ASSERT_ALIGN(tree_view_align, mux_tree_view, 4);
MUX_STATIC_ASSERT(tree_view_pane_id_offset, offsetof(mux_tree_view, pane_id) == 0);
MUX_STATIC_ASSERT(tree_view_mode_kind_offset, offsetof(mux_tree_view, mode_kind) == 4);
MUX_STATIC_ASSERT(tree_view_width_offset, offsetof(mux_tree_view, width) == 8);
MUX_STATIC_ASSERT(tree_view_height_offset, offsetof(mux_tree_view, height) == 12);
MUX_STATIC_ASSERT(tree_view_list_height_offset, offsetof(mux_tree_view, list_height) == 16);
MUX_STATIC_ASSERT(tree_view_total_lines_offset, offsetof(mux_tree_view, total_lines) == 20);
MUX_STATIC_ASSERT(tree_view_offset_offset, offsetof(mux_tree_view, offset) == 24);
MUX_STATIC_ASSERT(tree_view_has_current_offset, offsetof(mux_tree_view, has_current) == 28);
MUX_STATIC_ASSERT(tree_view_current_offset, offsetof(mux_tree_view, current) == 32);
MUX_STATIC_ASSERT(tree_view_tagged_count_offset, offsetof(mux_tree_view, tagged_count) == 36);
MUX_STATIC_ASSERT(tree_view_sort_order_offset, offsetof(mux_tree_view, sort_order) == 40);
MUX_STATIC_ASSERT(tree_view_preview_mode_offset, offsetof(mux_tree_view, preview_mode) == 44);
MUX_STATIC_ASSERT(tree_view_preview_view_offset, offsetof(mux_tree_view, preview_view) == 48);
MUX_STATIC_ASSERT(tree_view_preview_kind_offset, offsetof(mux_tree_view, preview_kind) == 52);
MUX_STATIC_ASSERT(tree_view_flags_offset, offsetof(mux_tree_view, flags) == 56);
MUX_STATIC_ASSERT(tree_view_preview_box_x_offset, offsetof(mux_tree_view, preview_box_x) == 60);
MUX_STATIC_ASSERT(tree_view_preview_box_y_offset, offsetof(mux_tree_view, preview_box_y) == 64);
MUX_STATIC_ASSERT(tree_view_preview_box_width_offset,
                  offsetof(mux_tree_view, preview_box_width) == 68);
MUX_STATIC_ASSERT(tree_view_preview_box_height_offset,
                  offsetof(mux_tree_view, preview_box_height) == 72);
MUX_STATIC_ASSERT(tree_view_preview_inner_x_offset, offsetof(mux_tree_view, preview_inner_x) == 76);
MUX_STATIC_ASSERT(tree_view_preview_inner_y_offset, offsetof(mux_tree_view, preview_inner_y) == 80);
MUX_STATIC_ASSERT(tree_view_preview_inner_width_offset,
                  offsetof(mux_tree_view, preview_inner_width) == 84);
MUX_STATIC_ASSERT(tree_view_preview_inner_height_offset,
                  offsetof(mux_tree_view, preview_inner_height) == 88);
MUX_STATIC_ASSERT(tree_view_help_box_x_offset, offsetof(mux_tree_view, help_box_x) == 92);
MUX_STATIC_ASSERT(tree_view_help_box_y_offset, offsetof(mux_tree_view, help_box_y) == 96);
MUX_STATIC_ASSERT(tree_view_help_box_width_offset, offsetof(mux_tree_view, help_box_width) == 100);
MUX_STATIC_ASSERT(tree_view_help_box_height_offset,
                  offsetof(mux_tree_view, help_box_height) == 104);
MUX_STATIC_ASSERT(tree_view_row_count_offset, offsetof(mux_tree_view, row_count) == 108);
MUX_STATIC_ASSERT(tree_view_filter_len_offset, offsetof(mux_tree_view, filter_len) == 112);
MUX_STATIC_ASSERT(tree_view_search_len_offset, offsetof(mux_tree_view, search_len) == 116);
MUX_STATIC_ASSERT(tree_view_preview_title_len_offset,
                  offsetof(mux_tree_view, preview_title_len) == 120);
MUX_STATIC_ASSERT(tree_view_preview_slot_count_offset,
                  offsetof(mux_tree_view, preview_slot_count) == 124);
MUX_STATIC_ASSERT(tree_view_preview_line_count_offset,
                  offsetof(mux_tree_view, preview_line_count) == 128);
MUX_STATIC_ASSERT(tree_view_help_line_count_offset,
                  offsetof(mux_tree_view, help_line_count) == 132);
MUX_STATIC_ASSERT(tree_view_selection_style_offset,
                  offsetof(mux_tree_view, selection_style) == 136);
MUX_STATIC_ASSERT(tree_view_border_style_offset, offsetof(mux_tree_view, border_style) == 152);
MUX_STATIC_ASSERT(tree_view_waiting_box_x_offset,
                  offsetof(mux_tree_view, waiting_box_x) == 168);
MUX_STATIC_ASSERT(tree_view_waiting_box_y_offset,
                  offsetof(mux_tree_view, waiting_box_y) == 172);
MUX_STATIC_ASSERT(tree_view_waiting_box_width_offset,
                  offsetof(mux_tree_view, waiting_box_width) == 176);
MUX_STATIC_ASSERT(tree_view_waiting_box_height_offset,
                  offsetof(mux_tree_view, waiting_box_height) == 180);
MUX_STATIC_ASSERT(tree_view_waiting_text_x_offset,
                  offsetof(mux_tree_view, waiting_text_x) == 184);
MUX_STATIC_ASSERT(tree_view_waiting_text_y_offset,
                  offsetof(mux_tree_view, waiting_text_y) == 188);
MUX_STATIC_ASSERT(tree_view_waiting_text_len_offset,
                  offsetof(mux_tree_view, waiting_text_len) == 192);
MUX_STATIC_ASSERT(tree_view_waiting_style_offset,
                  offsetof(mux_tree_view, waiting_style) == 196);
MUX_ASSERT_FIELD_TYPE(tree_view_pane_id_type, mux_tree_view, pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_mode_kind_type, mux_tree_view, mode_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_width_type, mux_tree_view, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_height_type, mux_tree_view, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_list_height_type, mux_tree_view, list_height, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_total_lines_type, mux_tree_view, total_lines, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_offset_type, mux_tree_view, offset, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_has_current_type, mux_tree_view, has_current, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_current_type, mux_tree_view, current, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_tagged_count_type, mux_tree_view, tagged_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_sort_order_type, mux_tree_view, sort_order, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_mode_type, mux_tree_view, preview_mode, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_view_type, mux_tree_view, preview_view, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_kind_type, mux_tree_view, preview_kind, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_flags_type, mux_tree_view, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_box_x_type, mux_tree_view, preview_box_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_box_y_type, mux_tree_view, preview_box_y, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_box_width_type, mux_tree_view, preview_box_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_box_height_type,
                      mux_tree_view, preview_box_height, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_inner_x_type, mux_tree_view, preview_inner_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_inner_y_type, mux_tree_view, preview_inner_y, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_inner_width_type,
                      mux_tree_view, preview_inner_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_inner_height_type,
                      mux_tree_view, preview_inner_height, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_help_box_x_type, mux_tree_view, help_box_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_help_box_y_type, mux_tree_view, help_box_y, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_help_box_width_type, mux_tree_view, help_box_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_help_box_height_type, mux_tree_view, help_box_height, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_row_count_type, mux_tree_view, row_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_filter_len_type, mux_tree_view, filter_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_search_len_type, mux_tree_view, search_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_title_len_type, mux_tree_view, preview_title_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_slot_count_type,
                      mux_tree_view, preview_slot_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_preview_line_count_type,
                      mux_tree_view, preview_line_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_help_line_count_type, mux_tree_view, help_line_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_selection_style_type,
                      mux_tree_view, selection_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(tree_view_border_style_type, mux_tree_view, border_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(tree_view_waiting_box_x_type, mux_tree_view, waiting_box_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_waiting_box_y_type, mux_tree_view, waiting_box_y, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_waiting_box_width_type,
                      mux_tree_view, waiting_box_width, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_waiting_box_height_type,
                      mux_tree_view, waiting_box_height, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_waiting_text_x_type, mux_tree_view, waiting_text_x, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_waiting_text_y_type, mux_tree_view, waiting_text_y, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_waiting_text_len_type, mux_tree_view, waiting_text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_waiting_style_type, mux_tree_view, waiting_style, mux_cell_style);

MUX_STATIC_ASSERT(tree_view_row_size, sizeof(mux_tree_view_row) == 36);
MUX_ASSERT_ALIGN(tree_view_row_align, mux_tree_view_row, 4);
MUX_STATIC_ASSERT(tree_view_row_line_index_offset, offsetof(mux_tree_view_row, line_index) == 0);
MUX_STATIC_ASSERT(tree_view_row_depth_offset, offsetof(mux_tree_view_row, depth) == 4);
MUX_STATIC_ASSERT(tree_view_row_flags_offset, offsetof(mux_tree_view_row, flags) == 8);
MUX_STATIC_ASSERT(tree_view_row_span_count_offset, offsetof(mux_tree_view_row, span_count) == 12);
MUX_STATIC_ASSERT(tree_view_row_text_len_offset, offsetof(mux_tree_view_row, text_len) == 16);
MUX_STATIC_ASSERT(tree_view_row_link_len_offset, offsetof(mux_tree_view_row, link_len) == 20);
MUX_STATIC_ASSERT(tree_view_row_range_count_offset, offsetof(mux_tree_view_row, range_count) == 24);
MUX_STATIC_ASSERT(tree_view_row_has_fill_offset, offsetof(mux_tree_view_row, has_fill) == 28);
MUX_STATIC_ASSERT(tree_view_row_fill_colour_offset, offsetof(mux_tree_view_row, fill_colour) == 32);
MUX_ASSERT_FIELD_TYPE(tree_view_row_line_index_type, mux_tree_view_row, line_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_row_depth_type, mux_tree_view_row, depth, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_row_flags_type, mux_tree_view_row, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_row_span_count_type, mux_tree_view_row, span_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_row_text_len_type, mux_tree_view_row, text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_row_link_len_type, mux_tree_view_row, link_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_row_range_count_type, mux_tree_view_row, range_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_row_has_fill_type, mux_tree_view_row, has_fill, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_view_row_fill_colour_type, mux_tree_view_row, fill_colour, int32_t);

MUX_STATIC_ASSERT(tree_preview_slot_size, sizeof(mux_tree_preview_slot) == 96);
MUX_ASSERT_ALIGN(tree_preview_slot_align, mux_tree_preview_slot, 4);
MUX_STATIC_ASSERT(tree_preview_slot_x_offset, offsetof(mux_tree_preview_slot, x) == 0);
MUX_STATIC_ASSERT(tree_preview_slot_y_offset, offsetof(mux_tree_preview_slot, y) == 4);
MUX_STATIC_ASSERT(tree_preview_slot_width_offset, offsetof(mux_tree_preview_slot, width) == 8);
MUX_STATIC_ASSERT(tree_preview_slot_height_offset, offsetof(mux_tree_preview_slot, height) == 12);
MUX_STATIC_ASSERT(tree_preview_slot_flags_offset, offsetof(mux_tree_preview_slot, flags) == 16);
MUX_STATIC_ASSERT(tree_preview_slot_pane_id_offset, offsetof(mux_tree_preview_slot, pane_id) == 20);
MUX_STATIC_ASSERT(tree_preview_slot_window_id_offset,
                  offsetof(mux_tree_preview_slot, window_id) == 24);
MUX_STATIC_ASSERT(tree_preview_slot_window_index_offset,
                  offsetof(mux_tree_preview_slot, window_index) == 28);
MUX_STATIC_ASSERT(tree_preview_slot_session_id_offset,
                  offsetof(mux_tree_preview_slot, session_id) == 32);
MUX_STATIC_ASSERT(tree_preview_slot_client_id_offset,
                  offsetof(mux_tree_preview_slot, client_id) == 36);
MUX_STATIC_ASSERT(tree_preview_slot_border_style_offset,
                  offsetof(mux_tree_preview_slot, border_style) == 40);
MUX_STATIC_ASSERT(tree_preview_slot_label_style_offset,
                  offsetof(mux_tree_preview_slot, label_style) == 56);
MUX_STATIC_ASSERT(tree_preview_slot_label_span_count_offset,
                  offsetof(mux_tree_preview_slot, label_span_count) == 72);
MUX_STATIC_ASSERT(tree_preview_slot_label_text_len_offset,
                  offsetof(mux_tree_preview_slot, label_text_len) == 76);
MUX_STATIC_ASSERT(tree_preview_slot_label_link_len_offset,
                  offsetof(mux_tree_preview_slot, label_link_len) == 80);
MUX_STATIC_ASSERT(tree_preview_slot_label_range_count_offset,
                  offsetof(mux_tree_preview_slot, label_range_count) == 84);
MUX_STATIC_ASSERT(tree_preview_slot_label_has_fill_offset,
                  offsetof(mux_tree_preview_slot, label_has_fill) == 88);
MUX_STATIC_ASSERT(tree_preview_slot_label_fill_colour_offset,
                  offsetof(mux_tree_preview_slot, label_fill_colour) == 92);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_x_type, mux_tree_preview_slot, x, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_y_type, mux_tree_preview_slot, y, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_width_type, mux_tree_preview_slot, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_height_type, mux_tree_preview_slot, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_flags_type, mux_tree_preview_slot, flags, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_pane_id_type, mux_tree_preview_slot, pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_window_id_type, mux_tree_preview_slot, window_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_window_index_type,
                      mux_tree_preview_slot, window_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_session_id_type,
                      mux_tree_preview_slot, session_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_client_id_type, mux_tree_preview_slot, client_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_border_style_type,
                      mux_tree_preview_slot, border_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_label_style_type,
                      mux_tree_preview_slot, label_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_label_span_count_type,
                      mux_tree_preview_slot, label_span_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_label_text_len_type,
                      mux_tree_preview_slot, label_text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_label_link_len_type,
                      mux_tree_preview_slot, label_link_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_label_range_count_type,
                      mux_tree_preview_slot, label_range_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_label_has_fill_type,
                      mux_tree_preview_slot, label_has_fill, uint32_t);
MUX_ASSERT_FIELD_TYPE(tree_preview_slot_label_fill_colour_type,
                      mux_tree_preview_slot, label_fill_colour, int32_t);

MUX_STATIC_ASSERT(switch_view_size, sizeof(mux_switch_view) == 64);
MUX_ASSERT_ALIGN(switch_view_align, mux_switch_view, 4);
MUX_STATIC_ASSERT(switch_view_pane_id_offset, offsetof(mux_switch_view, pane_id) == 0);
MUX_STATIC_ASSERT(switch_view_width_offset, offsetof(mux_switch_view, width) == 4);
MUX_STATIC_ASSERT(switch_view_height_offset, offsetof(mux_switch_view, height) == 8);
MUX_STATIC_ASSERT(switch_view_total_matches_offset, offsetof(mux_switch_view, total_matches) == 12);
MUX_STATIC_ASSERT(switch_view_offset_offset, offsetof(mux_switch_view, offset) == 16);
MUX_STATIC_ASSERT(switch_view_current_offset, offsetof(mux_switch_view, current) == 20);
MUX_STATIC_ASSERT(switch_view_row_count_offset, offsetof(mux_switch_view, row_count) == 24);
MUX_STATIC_ASSERT(switch_view_filter_len_offset, offsetof(mux_switch_view, filter_len) == 28);
MUX_STATIC_ASSERT(switch_view_mode_style_offset, offsetof(mux_switch_view, mode_style) == 32);
MUX_STATIC_ASSERT(switch_view_match_style_offset, offsetof(mux_switch_view, match_style) == 48);
MUX_ASSERT_FIELD_TYPE(switch_view_pane_id_type, mux_switch_view, pane_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_width_type, mux_switch_view, width, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_height_type, mux_switch_view, height, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_total_matches_type, mux_switch_view, total_matches, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_offset_type, mux_switch_view, offset, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_current_type, mux_switch_view, current, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_row_count_type, mux_switch_view, row_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_filter_len_type, mux_switch_view, filter_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_mode_style_type, mux_switch_view, mode_style, mux_cell_style);
MUX_ASSERT_FIELD_TYPE(switch_view_match_style_type, mux_switch_view, match_style, mux_cell_style);

MUX_STATIC_ASSERT(switch_view_row_size, sizeof(mux_switch_view_row) == 44);
MUX_ASSERT_ALIGN(switch_view_row_align, mux_switch_view_row, 4);
MUX_STATIC_ASSERT(switch_view_row_match_index_offset,
                  offsetof(mux_switch_view_row, match_index) == 0);
MUX_STATIC_ASSERT(switch_view_row_session_id_offset,
                  offsetof(mux_switch_view_row, session_id) == 4);
MUX_STATIC_ASSERT(switch_view_row_has_window_index_offset,
                  offsetof(mux_switch_view_row, has_window_index) == 8);
MUX_STATIC_ASSERT(switch_view_row_window_index_offset,
                  offsetof(mux_switch_view_row, window_index) == 12);
MUX_STATIC_ASSERT(switch_view_row_is_selected_offset,
                  offsetof(mux_switch_view_row, is_selected) == 16);
MUX_STATIC_ASSERT(switch_view_row_span_count_offset,
                  offsetof(mux_switch_view_row, span_count) == 20);
MUX_STATIC_ASSERT(switch_view_row_text_len_offset, offsetof(mux_switch_view_row, text_len) == 24);
MUX_STATIC_ASSERT(switch_view_row_link_len_offset, offsetof(mux_switch_view_row, link_len) == 28);
MUX_STATIC_ASSERT(switch_view_row_range_count_offset,
                  offsetof(mux_switch_view_row, range_count) == 32);
MUX_STATIC_ASSERT(switch_view_row_has_fill_offset, offsetof(mux_switch_view_row, has_fill) == 36);
MUX_STATIC_ASSERT(switch_view_row_fill_colour_offset,
                  offsetof(mux_switch_view_row, fill_colour) == 40);
MUX_ASSERT_FIELD_TYPE(switch_view_row_match_index_type,
                      mux_switch_view_row, match_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_row_session_id_type, mux_switch_view_row, session_id, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_row_has_window_index_type,
                      mux_switch_view_row, has_window_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_row_window_index_type,
                      mux_switch_view_row, window_index, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_row_is_selected_type,
                      mux_switch_view_row, is_selected, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_row_span_count_type, mux_switch_view_row, span_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_row_text_len_type, mux_switch_view_row, text_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_row_link_len_type, mux_switch_view_row, link_len, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_row_range_count_type, mux_switch_view_row, range_count, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_row_has_fill_type, mux_switch_view_row, has_fill, uint32_t);
MUX_ASSERT_FIELD_TYPE(switch_view_row_fill_colour_type,
                      mux_switch_view_row, fill_colour, int32_t);

/* Lifecycle and diagnostics. */

/*
 * Creates a new engine with the explicit capacities in *limits and writes the
 * handle to *out on MUX_OK. Reads *limits during the call only.
 * Returns:
 * - MUX_OK: writes *out with a live handle.
 * - MUX_INVALID_LIMIT: a limit is 0 or exceeds its MUX_*_MAX; *out untouched.
 * - MUX_BAD_ARGUMENT: limits or out is NULL, misaligned, or overlapping; *out untouched.
 * - MUX_PANIC: internal panic caught; *out untouched.
 */
int32_t mux_engine_create(const mux_limits *limits, mux_engine **out);

/*
 * Creates a new engine with explicit capacities in *limits, optional startup
 * settings in *startup (NULL for defaults), and optional static host facts in
 * *host_info (NULL for empty), writing the handle to *out on MUX_OK.
 * Returns MUX_OK, MUX_INVALID_LIMIT, MUX_TOO_LARGE, MUX_BAD_ARGUMENT, or
 * MUX_PANIC; *out untouched on error.
 */
int32_t mux_engine_create_with_startup(const mux_limits *limits,
                                       const mux_startup *startup,
                                       const mux_host_info *host_info,
                                       mux_engine **out);

/*
 * Replaces the static host facts stored on engine (NULL resets to empty).
 * Returns MUX_OK, MUX_TOO_LARGE, MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_set_host_info(mux_engine *engine, const mux_host_info *host_info);

/*
 * Marks the start of startup config loading (recording config errors until
 * mux_finish_startup_config).
 * Returns MUX_OK, MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_begin_startup_config(mux_engine *engine);

/*
 * Marks the end of startup config loading and flushes recorded config errors
 * as control-client notifications or a reply.
 * Returns MUX_OK, MUX_TOO_LARGE, MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_finish_startup_config(mux_engine *engine);

/*
 * Frees an engine handle. engine may be NULL (no-op) or a live handle returned
 * by mux_engine_create and not yet freed. Safe to call after MUX_PANIC. The
 * caller must not use engine again afterwards.
 */
void mux_engine_free(mux_engine *engine);

/*
 * Copies the raw diagnostic bytes of the last error recorded on engine into
 * data[0..*len] (not NUL-terminated). Usable even after MUX_PANIC to inspect
 * the recorded panic message. data may be NULL when cap == 0.
 * Returns:
 * - MUX_OK: writes data[0..*len] and *len; leaves the stored error intact.
 * - MUX_ABSENT: no error has been recorded; data and *len untouched.
 * - MUX_TOO_SMALL: writes only *len with the required byte count; data
 *   untouched and stored error left intact for retry.
 * - MUX_BAD_ARGUMENT / MUX_TOO_LARGE: invalid/overlapping pointers or cap
 *   exceeds MUX_OUTPUT_BYTES_MAX; data and *len untouched.
 * - MUX_PANIC: internal panic caught; data and *len untouched.
 */
int32_t mux_last_error(const mux_engine *engine, uint8_t *data, size_t cap,
                       size_t *len);

/*
 * Drains the deliberate-difference fix ids recorded since the last successful
 * mux_take_fixes call into data[0..*len] as out->count records, each a 4-byte
 * little-endian uint32_t byte length followed by that many ASCII bytes.
 * data may be NULL when cap == 0.
 * Returns:
 * - MUX_OK: writes *out (count and dropped), data[0..*len] and *len, then
 *   clears the pending fixes and dropped count (writes count=0, dropped=0,
 *   *len=0 when none were recorded).
 * - MUX_TOO_SMALL: writes only *len with the byte length needed; *out and data
 *   untouched, and the pending fixes and dropped count stay queued for retry.
 * - MUX_BAD_ARGUMENT / MUX_TOO_LARGE: invalid/overlapping pointers or cap
 *   exceeds MUX_OUTPUT_BYTES_MAX; *out, data and *len untouched.
 * - MUX_PANIC: handle panicked; *out, data and *len untouched.
 */
int32_t mux_take_fixes(mux_engine *engine, mux_fixes *out, uint8_t *data,
                       size_t cap, size_t *len);

/*
 * Parses a tmux key name in name[0..name_len] into a raw 64-bit key code
 * suitable for mux_submit_key and mux_pane_key_modes.backspace. Reads name
 * during the call only; name may be NULL when name_len == 0.
 * Returns:
 * - MUX_OK: writes *out_key.
 * - MUX_ABSENT: name is not a recognized key; *out_key untouched.
 * - MUX_NOT_BUILT: name is an unsupported key form; *out_key untouched.
 * - MUX_TOO_LARGE: name_len exceeds MUX_NAME_BYTES_MAX; *out_key untouched.
 * - MUX_BAD_ARGUMENT: invalid/overlapping pointers; *out_key untouched.
 * - MUX_PANIC: internal panic caught; *out_key untouched.
 */
int32_t mux_parse_key(const uint8_t *name, size_t name_len, uint64_t *out_key);

/* Command and event inputs. */

/*
 * Submits a command (or ';' command list) as argument_count byte slices at
 * time now_ms. caller may be NULL for an empty server caller; arguments may be
 * NULL when argument_count == 0; any mux_bytes with len == 0 may have
 * data == NULL. All input pointers are read during the call only.
 * Returns:
 * - MUX_OK: submitted; drain resulting requests with mux_next_request and
 *   replies with mux_next_reply.
 * - MUX_TOO_LARGE: argument_count exceeds MUX_ARGUMENTS_MAX, total bytes
 *   exceed MUX_COMMAND_SIZE_BYTES_MAX, caller paths/environment exceed limits,
 *   or pending replies/requests lack headroom.
 * - MUX_BAD_ARGUMENT: invalid/overlapping pointers or invalid caller flags.
 * - MUX_PANIC: handle panicked.
 */
int32_t mux_submit_command(mux_engine *engine, uint64_t now_ms,
                           const mux_caller *caller,
                           const mux_bytes *arguments, size_t argument_count);

/*
 * Submits a command list or config text in text[0..text_len] at time now_ms.
 * caller may be NULL for an empty server caller (config text); when caller
 * carries a client_id, the text is parsed as a command line from that client.
 * text may be NULL when text_len == 0. All input pointers are read during the
 * call only.
 * Returns:
 * - MUX_OK: submitted.
 * - MUX_TOO_LARGE: text_len exceeds MUX_COMMAND_SIZE_BYTES_MAX, caller
 *   exceeds limits, or pending replies/requests lack headroom.
 * - MUX_BAD_ARGUMENT: invalid/overlapping pointers or invalid caller flags.
 * - MUX_PANIC: handle panicked.
 */
int32_t mux_submit_command_text(mux_engine *engine, uint64_t now_ms,
                                const mux_caller *caller, const uint8_t *text,
                                size_t text_len);

/*
 * Connects a new client described by *spec at time now_ms. Reads *spec and its
 * name/tty slices during the call only. On success the engine queues a
 * MUX_REPLY_CLIENT_CONNECTED reply carrying the assigned client_id, or a
 * MUX_REPLY_ERROR reply when the engine refuses the connection, whatever the
 * cause. A refused connection never becomes a client and emits no requests,
 * and the host closes the connection itself. When the message is "access not
 * allowed" and the connection speaks the control protocol, the host first
 * writes the line "%exit access not allowed" and a line feed. Any other
 * refusal carries its own message, such as "limit reached for clients (max
 * 256)", and has no line of its own.
 * Returns:
 * - MUX_OK: submitted.
 * - MUX_TOO_LARGE: name or tty exceeds MUX_NAME_BYTES_MAX, or pending
 *   replies/requests lack headroom.
 * - MUX_BAD_ARGUMENT: invalid/overlapping pointers or invalid spec fields.
 * - MUX_PANIC: handle panicked.
 */
int32_t mux_submit_client_connect(mux_engine *engine, uint64_t now_ms,
                                  const mux_client_connect *spec);

/*
 * Attaches client_id to session_id at time now_ms.
 * Returns MUX_OK, MUX_TOO_LARGE (pending queues lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_submit_client_attach(mux_engine *engine, uint64_t now_ms,
                                 uint32_t client_id, uint32_t session_id);

/*
 * Reports a terminal size change for client_id to width x height at time now_ms.
 * Returns MUX_OK, MUX_TOO_LARGE (pending queues lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_submit_client_resize(mux_engine *engine, uint64_t now_ms,
                                 uint32_t client_id, uint32_t width,
                                 uint32_t height);

int32_t mux_submit_client_resume(mux_engine *engine, uint64_t now_ms,
                                 uint32_t client_id);

/*
 * Reports that client_id disconnected on the host side at time now_ms.
 * Only call this when the host initiates disconnect; when the engine emitted
 * MUX_REQUEST_DETACH_CLIENT or MUX_REQUEST_END_CLIENT, it has already removed
 * client_id, so the host closes the transport and does not call this function.
 * Returns MUX_OK, MUX_TOO_LARGE (pending queues lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_submit_client_disconnect(mux_engine *engine, uint64_t now_ms,
                                     uint32_t client_id);

/*
 * Submits a raw 64-bit key code from client_id at time now_ms.
 * Returns MUX_OK, MUX_TOO_LARGE (pending queues lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_submit_key(mux_engine *engine, uint64_t now_ms, uint32_t client_id,
                       uint64_t key);

/*
 * Submits a mouse event *event from client_id at time now_ms. Reads *event
 * during the call only.
 * Returns MUX_OK, MUX_TOO_LARGE (pending queues lack headroom),
 * MUX_BAD_ARGUMENT (invalid/overlapping pointers or invalid event fields),
 * or MUX_PANIC.
 */
int32_t mux_submit_mouse(mux_engine *engine, uint64_t now_ms,
                         uint32_t client_id, const mux_mouse_event *event);

/*
 * Reports a client focus change for client_id at time now_ms (focused must be
 * 0 or 1).
 * Returns MUX_OK, MUX_TOO_LARGE, MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_submit_client_focus(mux_engine *engine, uint64_t now_ms,
                                uint32_t client_id, uint32_t focused);

/*
 * Reports a client theme change for client_id at time now_ms (theme is
 * MUX_CLIENT_THEME_LIGHT or MUX_CLIENT_THEME_DARK).
 * Returns MUX_OK, MUX_TOO_LARGE, MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_submit_client_theme(mux_engine *engine, uint64_t now_ms,
                                uint32_t client_id, uint32_t theme);

/*
 * Reports that pane_id exited at time now_ms with exit_kind
 * (MUX_PANE_EXIT_EXITED or MUX_PANE_EXIT_SIGNALED) and exit/signal code.
 * Returns MUX_OK, MUX_TOO_LARGE (pending queues lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine or exit_kind), or MUX_PANIC.
 */
int32_t mux_submit_pane_exited(mux_engine *engine, uint64_t now_ms,
                               uint32_t pane_id, uint32_t exit_kind,
                               int32_t code);

/*
 * Reports coalesced output activity on pane_id with timestamp last_output_ms
 * at time now_ms.
 * Returns MUX_OK, MUX_TOO_LARGE (pending queues lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_submit_pane_activity(mux_engine *engine, uint64_t now_ms,
                                 uint32_t pane_id, uint64_t last_output_ms);

/*
 * Reports a bell mark on pane_id with timestamp last_output_ms at time now_ms.
 * Returns MUX_OK, MUX_TOO_LARGE (pending queues lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_submit_pane_bell(mux_engine *engine, uint64_t now_ms,
                             uint32_t pane_id, uint64_t last_output_ms);

/*
 * Pushes a host-observed pane fact *fact for pane_id at time now_ms. Reads
 * *fact and any nested bytes during the call only.
 * Returns:
 * - MUX_OK: submitted.
 * - MUX_TOO_LARGE: byte fact exceeds MUX_PANE_FACT_BYTES_MAX or pending queues
 *   lack headroom.
 * - MUX_BAD_ARGUMENT: invalid/overlapping pointers or invalid fact fields.
 * - MUX_PANIC: handle panicked.
 */
int32_t mux_submit_pane_fact(mux_engine *engine, uint64_t now_ms,
                             uint32_t pane_id, const mux_pane_fact *fact);

/*
 * Reports that the program in pane_id set the clipboard to data[0..data_len]
 * at time now_ms. data may be NULL when data_len == 0; read during the call
 * only.
 * Returns MUX_OK, MUX_TOO_LARGE (data_len exceeds MUX_CLIPBOARD_BYTES_MAX or
 * pending queues lack headroom), MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_submit_pane_set_clipboard(mux_engine *engine, uint64_t now_ms,
                                      uint32_t pane_id, const uint8_t *data,
                                      size_t data_len);

/*
 * Reports that the program in pane_id set the clipboard using OSC 52 selection
 * parameter selection[0..selection_len] and payload data[0..data_len] at time
 * now_ms. selection may be NULL when selection_len == 0; data may be NULL when
 * data_len == 0; both are read during the call only.
 * Returns MUX_OK, MUX_TOO_LARGE (selection_len exceeds
 * MUX_CLIPBOARD_SELECTION_BYTES_MAX, data_len exceeds MUX_CLIPBOARD_BYTES_MAX,
 * or pending queues lack headroom), MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_submit_pane_set_clipboard_selection(mux_engine *engine,
                                                uint64_t now_ms,
                                                uint32_t pane_id,
                                                const uint8_t *selection,
                                                size_t selection_len,
                                                const uint8_t *data,
                                                size_t data_len);

/*
 * Reports a shell integration mark *mark on pane_id at time now_ms. Reads
 * *mark during the call only.
 * Returns MUX_OK, MUX_TOO_LARGE, MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_submit_pane_shell_mark(mux_engine *engine, uint64_t now_ms,
                                   uint32_t pane_id,
                                   const mux_pane_shell_mark *mark);

/*
 * Reports that the host-side pipe attached to pane_id closed at time now_ms.
 * Returns MUX_OK, MUX_TOO_LARGE (pending queues lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_submit_pane_pipe_closed(mux_engine *engine, uint64_t now_ms,
                                    uint32_t pane_id);

/*
 * Reports that the popup terminal program on client_id exited at time now_ms
 * with exit_kind (MUX_PANE_EXIT_EXITED or MUX_PANE_EXIT_SIGNALED) and code.
 * Returns MUX_OK, MUX_TOO_LARGE (pending queues lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine or exit_kind), or MUX_PANIC.
 */
int32_t mux_submit_popup_exited(mux_engine *engine, uint64_t now_ms,
                                uint32_t client_id, uint32_t exit_kind,
                                int32_t code);

/*
 * Pushes a host-observed popup terminal fact *fact for client_id at time
 * now_ms. Reads *fact during the call only.
 * Returns MUX_OK, MUX_TOO_LARGE, MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_submit_popup_fact(mux_engine *engine, uint64_t now_ms,
                              uint32_t client_id, const mux_popup_fact *fact);

/*
 * Fires an external named event name[0..name_len] at time now_ms (waking hooks
 * or waiters subscribed to that name). Reads name during the call only; name
 * may be NULL when name_len == 0.
 * Returns MUX_OK, MUX_TOO_LARGE (name_len exceeds MUX_NAME_BYTES_MAX or
 * pending queues lack headroom), MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_submit_event(mux_engine *engine, uint64_t now_ms,
                         const uint8_t *name, size_t name_len);

/*
 * Pushes incremental stdout bytes data[0..data_len] from a popped in-flight
 * streaming MUX_REQUEST_RUN_JOB (MUX_JOB_OUTPUT_STREAM) identified by
 * request_id at time now_ms. data may be NULL when data_len == 0; read during
 * the call only. If request_id is unknown, already finished, or cancelled via
 * a popped MUX_REQUEST_CANCEL_JOB, returns MUX_ABSENT without inspecting data.
 * Returns MUX_BAD_ARGUMENT if request_id is a MUX_JOB_OUTPUT_ON_EXIT job or
 * pointers are invalid.
 * Returns MUX_OK, MUX_ABSENT, MUX_TOO_LARGE (data_len exceeds
 * MUX_FORMAT_JOB_OUTPUT_BYTES_MAX or pending queues lack headroom),
 * MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_submit_job_output(mux_engine *engine, uint64_t now_ms,
                              uint64_t request_id, const uint8_t *data,
                              size_t data_len);

/*
 * Advances timers by telling the engine that the deadline returned by
 * mux_deadline has arrived at time now_ms.
 * Returns MUX_OK, MUX_TOO_LARGE (pending queues lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_submit_deadline(mux_engine *engine, uint64_t now_ms);

/*
 * Request completions.
 *
 * For every mux_complete_* function:
 * - If request_id is unknown, has not yet been popped by mux_next_request,
 *   already completed, belongs to a request kind that needs no completion, or
 *   does not match the completion function's request kind (except
 *   mux_complete_failed, which accepts any popped waiting request), the call
 *   immediately returns MUX_ABSENT before inspecting or validating any payload
 *   pointer, length, or field, and changes nothing.
 * - If request_id matches a popped in-flight request of the right kind and
 *   payload validation fails (MUX_BAD_ARGUMENT or MUX_TOO_LARGE), the request
 *   remains in flight.
 */

/*
 * Completes a waiting MUX_REQUEST_START_PANE request with process id pid.
 * Returns MUX_OK, MUX_ABSENT, MUX_TOO_LARGE (pending requests lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_complete_started(mux_engine *engine, uint64_t now_ms,
                             uint64_t request_id, uint32_t pid);

/*
 * Completes a waiting MUX_REQUEST_RUN_JOB request with exit_status and raw
 * output[0..output_len]. output may be NULL when output_len == 0; read during
 * the call only.
 * For a MUX_JOB_OUTPUT_STREAM job, an output_len above
 * MUX_FORMAT_JOB_OUTPUT_BYTES_MAX returns MUX_TOO_LARGE before anything
 * reaches the engine, so the job stays waiting and the caller can complete or
 * fail it afterward (direct Rust Input::Completion ends the job with an
 * error).
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting output),
 * MUX_TOO_LARGE (output_len exceeds MUX_FORMAT_JOB_OUTPUT_BYTES_MAX for a
 * MUX_JOB_OUTPUT_STREAM job or MUX_COMPLETION_BYTES_MAX for a
 * MUX_JOB_OUTPUT_ON_EXIT job, or pending requests lack headroom),
 * MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_complete_job(mux_engine *engine, uint64_t now_ms,
                         uint64_t request_id, int32_t exit_status,
                         const uint8_t *output, size_t output_len);

/*
 * Completes a waiting MUX_REQUEST_READ_FILE request with raw file bytes
 * contents[0..contents_len]. contents may be NULL when contents_len == 0; read
 * during the call only.
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting contents),
 * MUX_TOO_LARGE (contents_len exceeds MUX_COMPLETION_BYTES_MAX or pending
 * requests lack headroom), MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_complete_file_read(mux_engine *engine, uint64_t now_ms,
                               uint64_t request_id, const uint8_t *contents,
                               size_t contents_len);

/*
 * Completes a waiting MUX_REQUEST_WRITE_FILE request.
 * Returns MUX_OK, MUX_ABSENT, MUX_TOO_LARGE (pending requests lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_complete_file_written(mux_engine *engine, uint64_t now_ms,
                                  uint64_t request_id);

/*
 * Completes a waiting MUX_REQUEST_GLOB_PATHS request with path_count matched
 * path byte slices. paths may be NULL when path_count == 0; read during the
 * call only.
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting paths),
 * MUX_TOO_LARGE (path_count exceeds MUX_GLOB_PATHS_MAX, total bytes exceed
 * MUX_COMPLETION_BYTES_MAX, or pending requests lack headroom),
 * MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_complete_glob(mux_engine *engine, uint64_t now_ms,
                          uint64_t request_id, const mux_bytes *paths,
                          size_t path_count);

/*
 * Completes a waiting MUX_REQUEST_COPY_MODE_ACTION request with *done. Reads
 * *done and its slices during the call only.
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting done),
 * MUX_TOO_LARGE (copied or pipe_command exceeds MUX_COMPLETION_BYTES_MAX or
 * pending requests lack headroom), MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_complete_copy_mode(mux_engine *engine, uint64_t now_ms,
                               uint64_t request_id, const mux_copy_done *done);

/*
 * Completes a waiting MUX_REQUEST_CAPTURE_PANE request.
 * result_kind is MUX_CAPTURE_RESULT_BYTES (bytes[0..bytes_len] holds the
 * captured output) or MUX_CAPTURE_RESULT_NO_ALTERNATE_SCREEN (bytes must be
 * NULL and bytes_len == 0). bytes may be NULL when bytes_len == 0; read during
 * the call only.
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting bytes),
 * MUX_TOO_LARGE (bytes_len exceeds MUX_CAPTURE_BYTES_MAX or pending requests
 * lack headroom), MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_complete_pane_captured(mux_engine *engine, uint64_t now_ms,
                                   uint64_t request_id, uint32_t result_kind,
                                   const uint8_t *bytes, size_t bytes_len);

/*
 * Completes a waiting MUX_REQUEST_CLEAR_PANE_HISTORY request. The host must
 * push any changed pane facts (such as MUX_PANE_FACT_HISTORY) before calling.
 * Returns MUX_OK, MUX_ABSENT, MUX_TOO_LARGE (pending requests lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_complete_clear_pane_history(mux_engine *engine, uint64_t now_ms,
                                        uint64_t request_id);

/*
 * Completes a waiting MUX_REQUEST_TRIM_PANE_HISTORY request. The host must
 * push any changed pane facts (such as MUX_PANE_FACT_HISTORY) before calling.
 * Returns MUX_OK, MUX_ABSENT, MUX_TOO_LARGE (pending requests lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_complete_trim_pane_history(mux_engine *engine, uint64_t now_ms,
                                       uint64_t request_id);

/*
 * Completes a waiting MUX_REQUEST_OPEN_PANE_PIPE request with process id pid.
 * Returns MUX_OK, MUX_ABSENT, MUX_TOO_LARGE (pending requests lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_complete_pipe_opened(mux_engine *engine, uint64_t now_ms,
                                 uint64_t request_id, uint32_t pid);

/*
 * Completes a waiting MUX_REQUEST_FEED_PANE_INPUT request.
 * Returns MUX_OK, MUX_ABSENT, MUX_TOO_LARGE (pending requests lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_complete_pane_input_finished(mux_engine *engine, uint64_t now_ms,
                                         uint64_t request_id);

/*
 * Completes a waiting MUX_REQUEST_QUERY_PANE_FACTS request with answer_count
 * answers. answers may be NULL when answer_count == 0; read during the call
 * only.
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting answers),
 * MUX_TOO_LARGE (answer_count, or the count the waiting request would hold
 * after the batch, exceeds MUX_PANE_FACT_CACHE_MAX, any pattern exceeds
 * MUX_PANE_SEARCH_PATTERN_BYTES_MAX, the bytes of the batch alone exceed
 * MUX_PANE_FACTS_TOTAL_BYTES_MAX with every answer counted and repeated
 * queries included, or what the waiting request would hold after the whole
 * batch exceeds that cap, where an answer to a query already held replaces
 * the held one and a repeated query in the batch keeps its last answer, or
 * pending requests lack headroom; the request stays waiting and can be
 * completed again, whereas direct Rust Input::Completion ends the waiting
 * command with an error),
 * MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_complete_pane_facts(mux_engine *engine, uint64_t now_ms,
                                uint64_t request_id,
                                const mux_pane_fact_answer *answers,
                                size_t answer_count);

/*
 * Completes a waiting MUX_REQUEST_OPEN_POPUP request.
 * If MUX_REQUEST_CLOSE_POPUP arrived before the host answered, the host closes
 * or drops the open and still answers with mux_complete_popup_opened or
 * mux_complete_failed; either releases the in-flight entry and changes nothing
 * else.
 * Returns MUX_OK, MUX_ABSENT, MUX_TOO_LARGE (pending requests lack headroom),
 * MUX_BAD_ARGUMENT (invalid engine), or MUX_PANIC.
 */
int32_t mux_complete_popup_opened(mux_engine *engine, uint64_t now_ms,
                                  uint64_t request_id);

/*
 * Completes a waiting MUX_REQUEST_CREATE_TEMP_FILE request with created file
 * path[0..path_len]. path may be NULL when path_len == 0; read during the call
 * only.
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting path),
 * MUX_TOO_LARGE (path_len exceeds MUX_TEMP_FILE_PATH_BYTES_MAX or pending
 * requests lack headroom), MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_complete_temp_file_created(mux_engine *engine, uint64_t now_ms,
                                       uint64_t request_id,
                                       const uint8_t *path, size_t path_len);

/*
 * Completes a waiting MUX_REQUEST_LOOKUP_ACCOUNT request.
 * found must be 0 or 1. When found == 0, id must be 0, name NULL, and
 * name_len 0. When found == 1, id holds the resolved uid/gid and
 * name[0..name_len] holds the resolved account name.
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting payload),
 * MUX_TOO_LARGE (name_len exceeds MUX_ACCOUNT_NAME_BYTES_MAX or pending
 * requests lack headroom), MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_complete_account_resolved(mux_engine *engine, uint64_t now_ms,
                                      uint64_t request_id, uint32_t found,
                                      uint32_t id, const uint8_t *name,
                                      size_t name_len);

/*
 * Completes a waiting MUX_REQUEST_LOOKUP_ACCOUNT_NAMES request with count
 * answers matching the request's query order.
 * names may be NULL when count == 0; read during the call only.
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting names),
 * MUX_TOO_LARGE (count exceeds MUX_SERVER_ACL_ENTRIES_MAX, an entry name_len
 * exceeds MUX_ACCOUNT_NAME_BYTES_MAX, or pending requests lack headroom),
 * MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_complete_account_names_resolved(mux_engine *engine, uint64_t now_ms,
                                            uint64_t request_id,
                                            const mux_account_name_answer *names,
                                            size_t count);

/*
 * Completes a waiting MUX_REQUEST_QUERY_TERMINALS request with raw report
 * text[0..text_len]. text may be NULL when text_len == 0; read during the call
 * only.
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting text),
 * MUX_TOO_LARGE (text_len exceeds MUX_HOST_REPORT_BYTES_MAX or pending
 * requests lack headroom), MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_complete_terminals_report(mux_engine *engine, uint64_t now_ms,
                                      uint64_t request_id,
                                      const uint8_t *text, size_t text_len);

/*
 * Completes a waiting MUX_REQUEST_QUERY_JOBS request with raw report
 * text[0..text_len]. text may be NULL when text_len == 0; read during the call
 * only.
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting text),
 * MUX_TOO_LARGE (text_len exceeds MUX_HOST_REPORT_BYTES_MAX or pending
 * requests lack headroom), MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_complete_jobs_report(mux_engine *engine, uint64_t now_ms,
                                 uint64_t request_id, const uint8_t *text,
                                 size_t text_len);

/*
 * Completes a waiting MUX_REQUEST_CHECK_EXECUTABLE request with executable
 * (MUX_EXECUTABLE_YES or MUX_EXECUTABLE_NO).
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting executable),
 * MUX_TOO_LARGE (pending requests lack headroom), MUX_BAD_ARGUMENT, or
 * MUX_PANIC.
 */
int32_t mux_complete_executable_checked(mux_engine *engine, uint64_t now_ms,
                                        uint64_t request_id,
                                        uint32_t executable);

/*
 * Completes any waiting request as failed with raw reason[0..reason_len].
 * reason may be NULL when reason_len == 0; read during the call only.
 * Returns MUX_OK, MUX_ABSENT (checked before inspecting reason),
 * MUX_TOO_LARGE (reason_len exceeds MUX_REASON_SIZE_BYTES_MAX or pending
 * requests lack headroom), MUX_BAD_ARGUMENT, or MUX_PANIC.
 */
int32_t mux_complete_failed(mux_engine *engine, uint64_t now_ms,
                            uint64_t request_id, const uint8_t *reason,
                            size_t reason_len);

/* Outputs and deadlines. */

/*
 * Pops the next queued host request into *out and payload[0..*len]. payload
 * may be NULL when cap == 0. See the MUX_REQUEST_* documentation for the
 * exact payload format of each request kind.
 * Returns:
 * - MUX_OK: writes *out, payload[0..*len] and *len, and pops the request.
 * - MUX_ABSENT: request queue is empty; *out, payload and *len untouched.
 * - MUX_TOO_SMALL: writes only *len with the byte length needed; *out and
 *   payload untouched, and the request stays queued at the head for retry.
 * - MUX_BAD_ARGUMENT / MUX_TOO_LARGE: invalid/overlapping pointers or cap
 *   exceeds MUX_OUTPUT_BYTES_MAX; *out, payload and *len untouched.
 * - MUX_PANIC: handle panicked; *out, payload and *len untouched.
 */
int32_t mux_next_request(mux_engine *engine, mux_request *out,
                         uint8_t *payload, size_t cap, size_t *len);

/*
 * Pops the next queued reply into *out and data[0..*len]. data may be NULL
 * when cap == 0.
 * - MUX_REPLY_OK: data receives out->line_count length-prefixed records (each
 *   a 4-byte little-endian uint32_t length followed by raw bytes).
 * - MUX_REPLY_EXIT_STATUS: out->exit_status holds the non-zero exit code and
 *   data receives out->line_count length-prefixed records.
 * - MUX_REPLY_OK_RAW / MUX_REPLY_ERROR / MUX_REPLY_NOT_BUILT: out->line_count
 *   is 0 and data[0..*len] receives raw bytes.
 * - MUX_REPLY_CLIENT_CONNECTED: out->client_id holds the new client id,
 *   out->line_count is 0, and *len is 0.
 * Returns:
 * - MUX_OK: writes *out, data[0..*len] and *len, and pops the reply.
 * - MUX_ABSENT: reply queue is empty; *out, data and *len untouched.
 * - MUX_TOO_SMALL: writes only *len with the byte length needed; *out and data
 *   untouched, and the reply stays queued at the head for retry.
 * - MUX_BAD_ARGUMENT / MUX_TOO_LARGE: invalid/overlapping pointers or cap
 *   exceeds MUX_OUTPUT_BYTES_MAX; *out, data and *len untouched.
 * - MUX_PANIC: handle panicked; *out, data and *len untouched.
 */
int32_t mux_next_reply(mux_engine *engine, mux_reply *out, uint8_t *data,
                       size_t cap, size_t *len);

/*
 * Reads the earliest armed deadline in milliseconds into *at_ms.
 * Returns:
 * - MUX_OK: writes *at_ms.
 * - MUX_ABSENT: no deadline is armed; *at_ms untouched.
 * - MUX_BAD_ARGUMENT: invalid/overlapping pointers; *at_ms untouched.
 * - MUX_PANIC: handle panicked; *at_ms untouched.
 */
int32_t mux_deadline(const mux_engine *engine, uint64_t *at_ms);

/*
 * Reads cumulative output drop counters (requests, replies and deliberate
 * differences) into *out.
 * Returns MUX_OK, MUX_BAD_ARGUMENT (invalid/overlapping pointers), or MUX_PANIC.
 */
int32_t mux_read_output_counters(const mux_engine *engine,
                                 mux_output_counters *out);

/*
 * Reads current request-queue headroom (free_room, needed_room, limit and
 * pending) into *out. An input or completion requires free_room >= needed_room.
 * Returns MUX_OK, MUX_BAD_ARGUMENT (invalid/overlapping pointers), or MUX_PANIC.
 */
int32_t mux_read_request_headroom(const mux_engine *engine,
                                  mux_request_headroom *out);

/* Read access and format expansion. */

/*
 * Copies all live session ids into out[0..*len]. cap is an element count; out
 * may be NULL when cap == 0.
 * Returns:
 * - MUX_OK: writes out[0..*len] and *len.
 * - MUX_TOO_SMALL: writes only *len with the element count needed; out untouched.
 * - MUX_BAD_ARGUMENT / MUX_TOO_LARGE: invalid/overlapping pointers or cap
 *   exceeds MUX_OUTPUT_BYTES_MAX / sizeof(uint32_t); out and *len untouched.
 * - MUX_PANIC: handle panicked; out and *len untouched.
 */
int32_t mux_read_sessions(const mux_engine *engine, uint32_t *out, size_t cap,
                          size_t *len);

/*
 * Copies all live window ids in ascending id order into out[0..*len]. cap is
 * an element count; out may be NULL when cap == 0.
 * Returns MUX_OK, MUX_TOO_SMALL (writes only *len), MUX_BAD_ARGUMENT,
 * MUX_TOO_LARGE, or MUX_PANIC.
 */
int32_t mux_read_windows(const mux_engine *engine, uint32_t *out, size_t cap,
                         size_t *len);

/*
 * Copies all live pane ids in ascending id order into out[0..*len]. cap is an
 * element count; out may be NULL when cap == 0.
 * Returns MUX_OK, MUX_TOO_SMALL (writes only *len), MUX_BAD_ARGUMENT,
 * MUX_TOO_LARGE, or MUX_PANIC.
 */
int32_t mux_read_panes(const mux_engine *engine, uint32_t *out, size_t cap,
                       size_t *len);

/*
 * Copies all connected client ids into out[0..*len]. cap is an element count;
 * out may be NULL when cap == 0.
 * Returns MUX_OK, MUX_TOO_SMALL (writes only *len), MUX_BAD_ARGUMENT,
 * MUX_TOO_LARGE, or MUX_PANIC.
 */
int32_t mux_read_clients(const mux_engine *engine, uint32_t *out, size_t cap,
                         size_t *len);

/*
 * Copies the window links of session_id in ascending link index order into
 * out[0..*len]. cap is an element count; out may be NULL when cap == 0.
 * Returns:
 * - MUX_OK: writes out[0..*len] and *len.
 * - MUX_ABSENT: session_id does not exist or has been removed; out and *len untouched.
 * - MUX_TOO_SMALL: writes only *len with the link count needed; out untouched.
 * - MUX_BAD_ARGUMENT / MUX_TOO_LARGE: invalid/overlapping pointers or cap
 *   exceeds MUX_OUTPUT_BYTES_MAX / sizeof(mux_session_link); out and *len untouched.
 * - MUX_PANIC: handle panicked; out and *len untouched.
 */
int32_t mux_read_session_links(const mux_engine *engine, uint32_t session_id,
                               mux_session_link *out, size_t cap, size_t *len);

/*
 * Reads window dimensions and active pane id for window_id into *out.
 * Returns:
 * - MUX_OK: writes *out.
 * - MUX_ABSENT: window_id does not exist or has been removed; *out untouched.
 * - MUX_BAD_ARGUMENT: invalid/overlapping pointers; *out untouched.
 * - MUX_PANIC: handle panicked; *out untouched.
 */
int32_t mux_read_window_info(const mux_engine *engine, uint32_t window_id,
                             mux_window_info *out);

/*
 * Copies the pane rectangles (including full rectangles and active_point) of
 * window_id in window pane order into out[0..*len]. cap is an element count;
 * out may be NULL when cap == 0.
 * Returns:
 * - MUX_OK: writes out[0..*len] and *len.
 * - MUX_ABSENT: window_id does not exist or has been removed; out and *len untouched.
 * - MUX_TOO_SMALL: writes only *len with the pane count needed; out untouched.
 * - MUX_BAD_ARGUMENT / MUX_TOO_LARGE: invalid/overlapping pointers or cap
 *   exceeds MUX_OUTPUT_BYTES_MAX / sizeof(mux_pane_rect); out and *len untouched.
 * - MUX_PANIC: handle panicked; out and *len untouched.
 */
int32_t mux_read_window_panes(const mux_engine *engine, uint32_t window_id,
                              mux_pane_rect *out, size_t cap, size_t *len);

/*
 * Reads the attached session and current window of client_id into *out.
 * Returns:
 * - MUX_OK: writes *out (has_session and has_window are 0 or 1).
 * - MUX_ABSENT: client_id does not exist or has been removed; *out untouched.
 * - MUX_BAD_ARGUMENT: invalid/overlapping pointers; *out untouched.
 * - MUX_PANIC: handle panicked; *out untouched.
 */
int32_t mux_read_client_info(const mux_engine *engine, uint32_t client_id,
                             mux_client_info *out);

/*
 * Expands the format template format[0..format_len] for *target (or an empty
 * server target when target == NULL) at time now_ms into out[0..*len] (raw
 * bytes, not NUL-terminated), using caller-supplied on-demand pane facts in
 * facts[0..fact_count]. Reads *target, format and facts during the call only;
 * format may be NULL when format_len == 0; facts may be NULL when
 * fact_count == 0; out may be NULL when cap == 0.
 * Any deliberate-difference fixes taken during expansion are recorded for
 * mux_take_fixes on MUX_OK only (not duplicated on MUX_TOO_SMALL retries).
 * Returns:
 * - MUX_OK: writes out[0..*len] and *len.
 * - MUX_NEED_FACTS: format needs on-demand pane facts not present in facts;
 *   writes a 4-byte little-endian uint32_t query_count followed by query_count
 *   packed query records (six 4-byte little-endian uint32_t fields: kind,
 *   pane_id, param0, param1, param2, pattern_len, then pattern_len bytes) into
 *   out[0..*len] and writes *len. Re-call with the answered facts appended.
 * - MUX_TOO_SMALL: writes only *len with the byte count needed (for either
 *   the expanded bytes or the MUX_NEED_FACTS query list); out untouched.
 * - MUX_NOT_BUILT: format uses an unbuilt feature; out and *len untouched.
 * - MUX_TOO_LARGE: format_len exceeds MUX_FORMAT_BYTES_MAX, facts exceed
 *   limits, cap exceeds MUX_OUTPUT_BYTES_MAX, or expansion exceeded
 *   step/output/compile limits; out and *len untouched.
 * - MUX_BAD_ARGUMENT: invalid/overlapping pointers or invalid target/fact
 *   fields; out and *len untouched.
 * - MUX_PANIC: handle panicked; out and *len untouched.
 */
int32_t mux_expand_format(const mux_engine *engine, uint64_t now_ms,
                          const mux_format_target *target,
                          const uint8_t *format, size_t format_len,
                          const mux_pane_fact_answer *facts, size_t fact_count,
                          uint8_t *out, size_t cap, size_t *len);

/* Client view snapshot and draw-data readers. */

/*
 * Builds the draw view for client_id at time now_ms into engine's reusable
 * view storage and writes header metadata and element/byte counts into *out.
 * A build can enqueue format-job requests (MUX_REQUEST_RUN_JOB /
 * MUX_REQUEST_CANCEL_JOB), arm the format-job tidy deadline, record pending
 * fixes, and on success clears MUX_CLIENT_FLAG_STATUSFORCE on client_id.
 * Drain any queued requests with mux_next_request.
 * The built view stays readable through mux_view_* until the next call to
 * mux_build_client_view or mux_build_client_view_with_facts. On any failing
 * status other than MUX_PANIC (MUX_ABSENT, MUX_NEED_FACTS, MUX_BAD_ARGUMENT,
 * MUX_NOT_BUILT, MUX_TOO_LARGE), engine's internal view storage is cleared and
 * marked absent (subsequent mux_view_* calls return MUX_ABSENT until a later
 * call returns MUX_OK, except mux_view_missing_facts after MUX_NEED_FACTS), and
 * *out is untouched. On MUX_PANIC the handle is poisoned and subsequent
 * mux_view_* calls return MUX_PANIC.
 * On MUX_NEED_FACTS, read the missing on-demand queries without rebuilding via
 * mux_view_missing_facts.
 * Returns:
 * - MUX_OK: writes *out.
 * - MUX_ABSENT: client_id does not exist or has been removed; *out untouched.
 * - MUX_NOT_BUILT / MUX_NEED_FACTS / MUX_TOO_LARGE: view/format error; *out untouched.
 * - MUX_BAD_ARGUMENT / MUX_PANIC: invalid/overlapping pointers or panicked handle.
 */
int32_t mux_build_client_view(mux_engine *engine, uint64_t now_ms,
                              uint32_t client_id, mux_client_view *out);

/*
 * Builds the draw view for client_id at time now_ms using caller-supplied
 * on-demand pane facts in facts[0..fact_count]. facts may be NULL when
 * fact_count == 0; missing_out may be NULL when missing_cap == 0. No facts are
 * stored on the engine. Like mux_build_client_view, a build can enqueue format
 * jobs, arm the format-job tidy deadline, record pending fixes, and on success
 * clears MUX_CLIENT_FLAG_STATUSFORCE on client_id. On any failing status other
 * than MUX_PANIC (MUX_BAD_ARGUMENT, MUX_ABSENT, MUX_NEED_FACTS, MUX_TOO_SMALL,
 * MUX_NOT_BUILT, MUX_TOO_LARGE), engine's internal view storage is cleared and
 * marked absent so earlier views cannot be read (subsequent mux_view_* calls
 * return MUX_ABSENT, except mux_view_missing_facts after MUX_NEED_FACTS or
 * MUX_TOO_SMALL for missing_out). On MUX_PANIC the handle is poisoned and
 * subsequent mux_view_* calls return MUX_PANIC.
 * Returns:
 * - MUX_OK: writes *out and sets *missing_len to 0; missing_out untouched.
 * - MUX_ABSENT: client_id does not exist or has been removed; *out,
 *   missing_out and *missing_len untouched.
 * - MUX_NEED_FACTS: view formats need on-demand pane facts not in facts;
 *   clears internal view storage, leaves *out untouched, writes a 4-byte
 *   little-endian uint32_t query_count followed by query_count packed query
 *   records (same layout as mux_expand_format) into missing_out[0..*missing_len]
 *   and sets *missing_len (also readable through mux_view_missing_facts).
 *   Re-call with the answered facts appended.
 * - MUX_TOO_SMALL: writes only *missing_len with the byte count needed for the
 *   MUX_NEED_FACTS query list (the query list is also kept in the handle for
 *   mux_view_missing_facts); *out and missing_out untouched.
 * - MUX_NOT_BUILT / MUX_TOO_LARGE / MUX_BAD_ARGUMENT / MUX_PANIC: view or
 *   argument error; *out untouched.
 */
int32_t mux_build_client_view_with_facts(mux_engine *engine, uint64_t now_ms,
                                         uint32_t client_id,
                                         const mux_pane_fact_answer *facts,
                                         size_t fact_count,
                                         mux_client_view *out,
                                         uint8_t *missing_out,
                                         size_t missing_cap,
                                         size_t *missing_len);

/*
 * Copies the packed on-demand pane fact query list recorded by the last
 * mux_build_client_view or mux_build_client_view_with_facts call that returned
 * MUX_NEED_FACTS, or by a mux_build_client_view_with_facts call that returned
 * MUX_TOO_SMALL because missing_out was too small, into out[0..*len] (same
 * 4-byte little-endian query_count plus packed query records as
 * mux_expand_format). out may be NULL when cap == 0.
 * Returns MUX_OK, MUX_ABSENT (the last view build neither returned
 * MUX_NEED_FACTS nor returned MUX_TOO_SMALL for missing_out), MUX_TOO_SMALL
 * (writes only *len), MUX_BAD_ARGUMENT, MUX_TOO_LARGE, or MUX_PANIC.
 */
int32_t mux_view_missing_facts(const mux_engine *engine, uint8_t *out,
                               size_t cap, size_t *len);

/*
 * Copies the panes of the last built view into out[0..*len]. cap is an element
 * count; out may be NULL when cap == 0.
 * Returns MUX_OK, MUX_ABSENT (no built view), MUX_TOO_SMALL (writes only *len),
 * MUX_BAD_ARGUMENT, MUX_TOO_LARGE, or MUX_PANIC.
 */
int32_t mux_view_panes(const mux_engine *engine, mux_view_pane *out,
                       size_t cap, size_t *len);

/*
 * Copies the window view cell runs of the last built view into out[0..*len].
 * Returns MUX_OK, MUX_ABSENT (no built view), MUX_TOO_SMALL (writes only *len),
 * MUX_BAD_ARGUMENT, MUX_TOO_LARGE, or MUX_PANIC.
 */
int32_t mux_view_runs(const mux_engine *engine, mux_view_run *out,
                      size_t cap, size_t *len);

/*
 * Reads span, range, text, link and fill metadata for status line line_index
 * (0..status_line_count) into *out. Returns MUX_ABSENT if no view is built or
 * line_index is past the end.
 * Returns MUX_OK, MUX_ABSENT, MUX_BAD_ARGUMENT, MUX_TOO_LARGE, or MUX_PANIC.
 */
int32_t mux_view_status_line_info(const mux_engine *engine,
                                  uint32_t line_index,
                                  mux_view_status_line *out);

/*
 * Copies spans of status line line_index into out[0..*len]. Each span's
 * text_offset/text_len and link_offset/link_len index the buffers returned by
 * mux_view_status_line_text and mux_view_status_line_links. Returns MUX_ABSENT
 * if no view is built or line_index is past the end.
 * Returns MUX_OK, MUX_ABSENT, MUX_TOO_SMALL, MUX_BAD_ARGUMENT, MUX_TOO_LARGE,
 * or MUX_PANIC.
 */
int32_t mux_view_status_line_spans(const mux_engine *engine,
                                   uint32_t line_index, mux_view_span *out,
                                   size_t cap, size_t *len);

/*
 * Copies clickable ranges of status line line_index into out[0..*len].
 * Returns MUX_ABSENT if no view is built or line_index is past the end.
 */
int32_t mux_view_status_line_ranges(const mux_engine *engine,
                                    uint32_t line_index, mux_view_range *out,
                                    size_t cap, size_t *len);

/*
 * Copies concatenated span text bytes of status line line_index into
 * out[0..*len]. Returns MUX_ABSENT if no view is built or line_index is past
 * the end.
 */
int32_t mux_view_status_line_text(const mux_engine *engine,
                                  uint32_t line_index, uint8_t *out,
                                  size_t cap, size_t *len);

/*
 * Copies concatenated span link bytes of status line line_index into
 * out[0..*len]. Returns MUX_ABSENT if no view is built or line_index is past
 * the end.
 */
int32_t mux_view_status_line_links(const mux_engine *engine,
                                   uint32_t line_index, uint8_t *out,
                                   size_t cap, size_t *len);

/* Copies pane border status line headers of the last built view into out[0..*len]. */
int32_t mux_view_pane_status_lines(const mux_engine *engine,
                                   mux_view_pane_status *out, size_t cap,
                                   size_t *len);

/*
 * Copies spans of pane status line index (0..pane_status_count) into
 * out[0..*len]. Returns MUX_ABSENT if no view is built or index is past the
 * end.
 */
int32_t mux_view_pane_status_spans(const mux_engine *engine, uint32_t index,
                                   mux_view_span *out, size_t cap,
                                   size_t *len);

/*
 * Copies clickable ranges of pane status line index into out[0..*len].
 * Returns MUX_ABSENT if no view is built or index is past the end.
 */
int32_t mux_view_pane_status_ranges(const mux_engine *engine, uint32_t index,
                                    mux_view_range *out, size_t cap,
                                    size_t *len);

/*
 * Copies concatenated span text bytes of pane status line index into
 * out[0..*len]. Returns MUX_ABSENT if no view is built or index is past the
 * end.
 */
int32_t mux_view_pane_status_text(const mux_engine *engine, uint32_t index,
                                  uint8_t *out, size_t cap, size_t *len);

/*
 * Copies concatenated span link bytes of pane status line index into
 * out[0..*len]. Returns MUX_ABSENT if no view is built or index is past the
 * end.
 */
int32_t mux_view_pane_status_links(const mux_engine *engine, uint32_t index,
                                   uint8_t *out, size_t cap, size_t *len);

/* Copies spans of the active status-bar message or prompt override into out[0..*len]. */
int32_t mux_view_override_spans(const mux_engine *engine, mux_view_span *out,
                                size_t cap, size_t *len);

/* Copies clickable ranges of the active status-bar override into out[0..*len]. */
int32_t mux_view_override_ranges(const mux_engine *engine, mux_view_range *out,
                                 size_t cap, size_t *len);

/* Copies concatenated span text bytes of the status-bar override into out[0..*len]. */
int32_t mux_view_override_text(const mux_engine *engine, uint8_t *out,
                               size_t cap, size_t *len);

/* Copies concatenated span link bytes of the status-bar override into out[0..*len]. */
int32_t mux_view_override_links(const mux_engine *engine, uint8_t *out,
                                size_t cap, size_t *len);

/* Copies raw unstyled text bytes of the status-bar override into out[0..*len]. */
int32_t mux_view_override_raw_text(const mux_engine *engine, uint8_t *out,
                                   size_t cap, size_t *len);

/*
 * Reads placement, border, styles, title sizes, and row count of the active
 * menu overlay into *out. Returns MUX_ABSENT if no view is built or the client
 * has no open menu.
 */
int32_t mux_view_menu_info(const mux_engine *engine, mux_view_menu *out);

/* Copies title spans of the active menu overlay into out[0..*len]. */
int32_t mux_view_menu_title_spans(const mux_engine *engine, mux_view_span *out,
                                  size_t cap, size_t *len);

/* Copies clickable title ranges of the active menu overlay into out[0..*len]. */
int32_t mux_view_menu_title_ranges(const mux_engine *engine,
                                   mux_view_range *out, size_t cap,
                                   size_t *len);

/* Copies concatenated title text bytes of the active menu overlay into out[0..*len]. */
int32_t mux_view_menu_title_text(const mux_engine *engine, uint8_t *out,
                                 size_t cap, size_t *len);

/* Copies concatenated title link bytes of the active menu overlay into out[0..*len]. */
int32_t mux_view_menu_title_links(const mux_engine *engine, uint8_t *out,
                                  size_t cap, size_t *len);

/* Copies menu row headers of the active menu overlay into out[0..*len]. */
int32_t mux_view_menu_rows(const mux_engine *engine, mux_view_menu_row *out,
                           size_t cap, size_t *len);

/*
 * Copies spans of menu row row_index (0..row_count) into out[0..*len].
 * Returns MUX_ABSENT if no view or menu is active or row_index is past the end.
 */
int32_t mux_view_menu_row_spans(const mux_engine *engine, uint32_t row_index,
                                mux_view_span *out, size_t cap, size_t *len);

/*
 * Copies clickable ranges of menu row row_index (0..row_count) into
 * out[0..*len]. Returns MUX_ABSENT if no view or menu is active or row_index
 * is past the end.
 */
int32_t mux_view_menu_row_ranges(const mux_engine *engine, uint32_t row_index,
                                 mux_view_range *out, size_t cap, size_t *len);

/*
 * Copies concatenated span text bytes of menu row row_index into out[0..*len].
 * Returns MUX_ABSENT if no view or menu is active or row_index is past the end.
 */
int32_t mux_view_menu_row_text(const mux_engine *engine, uint32_t row_index,
                               uint8_t *out, size_t cap, size_t *len);

/*
 * Copies concatenated span link bytes of menu row row_index into out[0..*len].
 * Returns MUX_ABSENT if no view or menu is active or row_index is past the end.
 */
int32_t mux_view_menu_row_links(const mux_engine *engine, uint32_t row_index,
                                uint8_t *out, size_t cap, size_t *len);

/*
 * Reads placement, border, styles, and title sizes of the active popup overlay
 * into *out. Returns MUX_ABSENT if no view is built or the client has no open
 * popup.
 */
int32_t mux_view_popup_info(const mux_engine *engine, mux_view_popup *out);

/* Copies title spans of the active popup overlay into out[0..*len]. */
int32_t mux_view_popup_title_spans(const mux_engine *engine,
                                   mux_view_span *out, size_t cap,
                                   size_t *len);

/* Copies clickable title ranges of the active popup overlay into out[0..*len]. */
int32_t mux_view_popup_title_ranges(const mux_engine *engine,
                                    mux_view_range *out, size_t cap,
                                    size_t *len);

/* Copies concatenated title text bytes of the active popup overlay into out[0..*len]. */
int32_t mux_view_popup_title_text(const mux_engine *engine, uint8_t *out,
                                  size_t cap, size_t *len);

/* Copies concatenated title link bytes of the active popup overlay into out[0..*len]. */
int32_t mux_view_popup_title_links(const mux_engine *engine, uint8_t *out,
                                   size_t cap, size_t *len);

/*
 * Reads pane-number overlay metadata (pane ids, counts, geometry, colours, and
 * border style) from the last built view into *out. Returns MUX_ABSENT if no
 * view is built or display-panes is not active on the client.
 */
int32_t mux_view_display_panes_info(const mux_engine *engine,
                                    mux_view_display_panes *out);

/* Copies display-panes entries of the last built view into out[0..*len]. */
int32_t mux_view_display_panes_entries(const mux_engine *engine,
                                       mux_view_display_pane_entry *out,
                                       size_t cap, size_t *len);

/*
 * Copies formatted label spans of display-panes entry index (0..entry_count)
 * into out[0..*len]. Returns MUX_ABSENT if no display-panes view is active,
 * index is past the end, or the entry has no formatted label.
 */
int32_t mux_view_display_panes_entry_format_spans(const mux_engine *engine,
                                                  uint32_t index,
                                                  mux_view_span *out,
                                                  size_t cap, size_t *len);

/*
 * Copies formatted label clickable ranges of display-panes entry index
 * (0..entry_count) into out[0..*len]. Returns MUX_ABSENT if no display-panes
 * view is active, index is past the end, or the entry has no formatted label.
 */
int32_t mux_view_display_panes_entry_format_ranges(const mux_engine *engine,
                                                   uint32_t index,
                                                   mux_view_range *out,
                                                   size_t cap, size_t *len);

/*
 * Copies formatted label text bytes of display-panes entry index into
 * out[0..*len]. Returns MUX_ABSENT if no display-panes view is active, index
 * is past the end, or the entry has no formatted label.
 */
int32_t mux_view_display_panes_entry_format_text(const mux_engine *engine,
                                                 uint32_t index, uint8_t *out,
                                                 size_t cap, size_t *len);

/*
 * Copies formatted label link bytes of display-panes entry index into
 * out[0..*len]. Returns MUX_ABSENT if no display-panes view is active, index
 * is past the end, or the entry has no formatted label.
 */
int32_t mux_view_display_panes_entry_format_links(const mux_engine *engine,
                                                  uint32_t index, uint8_t *out,
                                                  size_t cap, size_t *len);

/* Direct read access to sessions, windows, clients, panes, and pane modes. */

/*
 * Reads metadata and byte lengths for session_id into *out.
 * Returns MUX_ABSENT if session_id does not exist or has been removed.
 */
int32_t mux_read_session_info(const mux_engine *engine, uint32_t session_id,
                              mux_session_info *out);

/*
 * Copies raw name bytes of session_id into out[0..*len].
 * Returns MUX_ABSENT if session_id does not exist or has been removed.
 */
int32_t mux_read_session_name(const mux_engine *engine, uint32_t session_id,
                              uint8_t *out, size_t cap, size_t *len);

/*
 * Copies raw session group name bytes of session_id into out[0..*len].
 * Returns MUX_ABSENT if session_id does not exist, has been removed, or is not
 * in a group.
 */
int32_t mux_read_session_group(const mux_engine *engine, uint32_t session_id,
                               uint8_t *out, size_t cap, size_t *len);

/*
 * Copies raw name bytes of window_id into out[0..*len].
 * Returns MUX_ABSENT if window_id does not exist or has been removed.
 */
int32_t mux_read_window_name(const mux_engine *engine, uint32_t window_id,
                             uint8_t *out, size_t cap, size_t *len);

/*
 * Reads full client state, flags, features, pan state, activity stamps, and
 * byte lengths into *out. Returns MUX_ABSENT if client_id does not exist or
 * has been removed.
 */
int32_t mux_read_client_details(const mux_engine *engine, uint32_t client_id,
                                mux_client_details *out);

/*
 * Copies raw name bytes of client_id into out[0..*len].
 * Returns MUX_ABSENT if client_id does not exist or has been removed.
 */
int32_t mux_read_client_name(const mux_engine *engine, uint32_t client_id,
                             uint8_t *out, size_t cap, size_t *len);

/*
 * Copies raw tty bytes of client_id into out[0..*len].
 * Returns MUX_ABSENT if client_id does not exist or has been removed.
 */
int32_t mux_read_client_tty(const mux_engine *engine, uint32_t client_id,
                            uint8_t *out, size_t cap, size_t *len);

/*
 * Copies raw active key-table name bytes of client_id into out[0..*len].
 * Returns MUX_ABSENT if client_id does not exist or has been removed.
 */
int32_t mux_read_client_key_table(const mux_engine *engine, uint32_t client_id,
                                  uint8_t *out, size_t cap, size_t *len);

/*
 * Copies raw active status message bytes of client_id into out[0..*len].
 * Returns MUX_ABSENT if client_id does not exist, has been removed, or has no
 * active message.
 */
int32_t mux_read_client_message(const mux_engine *engine, uint32_t client_id,
                                uint8_t *out, size_t cap, size_t *len);

/*
 * Reads control-mode %output state (flags and pause-after threshold) for
 * client_id and pane_id into *out. Returns MUX_ABSENT if either id does not
 * exist or client_id is not a control client.
 */
int32_t mux_read_control_pane_output(const mux_engine *engine,
                                     uint32_t client_id, uint32_t pane_id,
                                     mux_control_pane_output *out);

/*
 * Reads all stored scalar pane facts, scrollbar state, start-command argument
 * count, and byte-slice lengths for pane_id into *out.
 * Returns MUX_ABSENT if pane_id does not exist or has been removed.
 */
int32_t mux_read_pane_facts(const mux_engine *engine, uint32_t pane_id,
                            mux_pane_facts *out);

/*
 * Copies raw bytes of the byte-valued pane fact selected by field
 * (MUX_PANE_BYTES_*) for pane_id into out[0..*len]. Returns MUX_BAD_ARGUMENT
 * for an unknown field, or MUX_ABSENT if pane_id does not exist, has been
 * removed, or the optional field (MUX_PANE_BYTES_CURSOR_CHARACTER) is unset.
 */
int32_t mux_read_pane_fact_bytes(const mux_engine *engine, uint32_t pane_id,
                                 uint32_t field, uint8_t *out, size_t cap,
                                 size_t *len);

/*
 * Copies custom tab-stop column indices for pane_id into out[0..*len].
 * Returns MUX_ABSENT if pane_id does not exist, has been removed, or uses
 * default tab stops.
 */
int32_t mux_read_pane_tabs(const mux_engine *engine, uint32_t pane_id,
                           uint32_t *out, size_t cap, size_t *len);

/*
 * Copies the start-command arguments of pane_id into out[0..*len] as
 * start_command_count length-prefixed records (each a 4-byte little-endian
 * uint32_t byte length followed by that many raw bytes; *len == 0 when
 * start_command_count == 0). out may be NULL when cap == 0.
 * Returns MUX_OK, MUX_ABSENT (pane_id does not exist or has been removed),
 * MUX_TOO_SMALL (writes only *len), MUX_BAD_ARGUMENT, MUX_TOO_LARGE, or
 * MUX_PANIC.
 */
int32_t mux_read_pane_start_command(const mux_engine *engine, uint32_t pane_id,
                                    uint8_t *out, size_t cap, size_t *len);

/*
 * Reads the top mode kind, mode stack depth, and pane prompt presence for
 * pane_id. Returns MUX_ABSENT if pane_id does not exist or has been removed.
 */
int32_t mux_read_pane_mode(const mux_engine *engine, uint32_t pane_id,
                           mux_pane_mode *out);

/*
 * Reads resolved clock-mode colour and clock-mode-style for pane_id at now_ms.
 * Returns MUX_ABSENT if pane_id does not exist or has been removed.
 */
int32_t mux_read_pane_clock_settings(const mux_engine *engine, uint64_t now_ms,
                                     uint32_t pane_id,
                                     mux_pane_clock_settings *out);

/*
 * Reads active copy-mode or view-mode settings, repeat prefix, source pane,
 * option flags, byte lengths, and all nine resolved copy-mode styles for
 * pane_id at now_ms. Returns MUX_ABSENT if pane_id does not exist, has been
 * removed, or is not in copy or view mode.
 */
int32_t mux_read_pane_copy_settings(const mux_engine *engine, uint64_t now_ms,
                                    uint32_t pane_id,
                                    mux_pane_copy_settings *out);

/*
 * Copies raw bytes of the copy-mode string field selected by field
 * (MUX_PANE_COPY_BYTES_*) for pane_id into out[0..*len]. Returns
 * MUX_BAD_ARGUMENT for an unknown field, or MUX_ABSENT if pane_id does not
 * exist, has been removed, is not in copy/view mode, or the optional
 * search/jump field is unset.
 */
int32_t mux_read_pane_copy_bytes(const mux_engine *engine, uint32_t pane_id,
                                 uint32_t field, uint8_t *out, size_t cap,
                                 size_t *len);

/* Prompt view snapshot and draw-data readers (client, pane, and switch prompts). */

/*
 * Builds the draw view for client_id's active prompt at now_ms into engine's
 * reusable prompt storage and fills *out (width == 0 uses client width).
 * On any failing status other than MUX_PANIC (MUX_ABSENT, MUX_BAD_ARGUMENT,
 * MUX_NOT_BUILT, MUX_TOO_LARGE), engine's internal prompt storage is cleared
 * and marked absent (subsequent mux_prompt_view_* calls return MUX_ABSENT
 * until a later call returns MUX_OK), and *out is untouched.
 */
int32_t mux_build_client_prompt_view(mux_engine *engine, uint64_t now_ms,
                                     uint32_t client_id, uint32_t width,
                                     mux_prompt_view *out);

/*
 * Builds the draw view for pane_id's active prompt (pane prompt or switch-mode
 * prompt) at now_ms into engine's reusable prompt storage and fills *out
 * (width/height == 0 use pane size). On any failing status other than
 * MUX_PANIC (MUX_ABSENT, MUX_BAD_ARGUMENT, MUX_NOT_BUILT, MUX_TOO_LARGE),
 * engine's internal prompt storage is cleared and marked absent (subsequent
 * mux_prompt_view_* calls return MUX_ABSENT until a later call returns
 * MUX_OK), and *out is untouched.
 */
int32_t mux_build_pane_prompt_view(mux_engine *engine, uint64_t now_ms,
                                   uint32_t pane_id, uint32_t width,
                                   uint32_t height, mux_prompt_view *out);

/* Copies raw label bytes of the last built prompt view into out[0..*len]. */
int32_t mux_prompt_view_label(const mux_engine *engine, uint8_t *out,
                              size_t cap, size_t *len);

/* Copies raw input text bytes of the last built prompt view into out[0..*len]. */
int32_t mux_prompt_view_text(const mux_engine *engine, uint8_t *out,
                             size_t cap, size_t *len);

/* Copies rendered unstyled prompt bytes of the last built prompt view into out[0..*len]. */
int32_t mux_prompt_view_rendered(const mux_engine *engine, uint8_t *out,
                                 size_t cap, size_t *len);

/* Copies styled spans of the last built prompt view into out[0..*len]. */
int32_t mux_prompt_view_spans(const mux_engine *engine, mux_view_span *out,
                              size_t cap, size_t *len);

/* Copies clickable ranges of the last built prompt view into out[0..*len]. */
int32_t mux_prompt_view_ranges(const mux_engine *engine, mux_view_range *out,
                               size_t cap, size_t *len);

/* Copies concatenated span text bytes of the last built prompt view into out[0..*len]. */
int32_t mux_prompt_view_span_text(const mux_engine *engine, uint8_t *out,
                                  size_t cap, size_t *len);

/* Copies concatenated span link bytes of the last built prompt view into out[0..*len]. */
int32_t mux_prompt_view_span_links(const mux_engine *engine, uint8_t *out,
                                   size_t cap, size_t *len);

/* Chooser (mode-tree) view snapshot and draw-data readers. */

/*
 * Builds the draw view for pane_id's active tree chooser (choose-tree,
 * choose-buffer, choose-client, customize-mode, find-window) at now_ms into
 * engine's reusable tree storage and fills *out (width/height == 0 use pane
 * size). A build can enqueue format-job requests (MUX_REQUEST_RUN_JOB /
 * MUX_REQUEST_CANCEL_JOB), arm the format-job tidy deadline, and record pending
 * fixes. Drain any queued requests with mux_next_request.
 * The built tree view stays readable through mux_tree_view_* until the next
 * call to mux_build_pane_tree_view or mux_build_pane_tree_view_with_facts. On
 * any failing status other than MUX_PANIC (MUX_ABSENT, MUX_NEED_FACTS,
 * MUX_BAD_ARGUMENT, MUX_NOT_BUILT, MUX_TOO_LARGE), engine's internal tree view
 * storage is cleared and marked absent (subsequent mux_tree_view_* calls return
 * MUX_ABSENT until a later call returns MUX_OK, except
 * mux_tree_view_missing_facts after MUX_NEED_FACTS), and *out is untouched. On
 * MUX_PANIC the handle is poisoned and subsequent mux_tree_view_* calls return
 * MUX_PANIC.
 * On MUX_NEED_FACTS, read the missing on-demand queries without rebuilding via
 * mux_tree_view_missing_facts.
 * Returns:
 * - MUX_OK: writes *out.
 * - MUX_ABSENT: pane_id does not exist, has been removed, or has no tree mode;
 *   *out untouched.
 * - MUX_NOT_BUILT / MUX_NEED_FACTS / MUX_TOO_LARGE: view/format error; *out untouched.
 * - MUX_BAD_ARGUMENT / MUX_PANIC: invalid/overlapping pointers or panicked handle.
 */
int32_t mux_build_pane_tree_view(mux_engine *engine, uint64_t now_ms,
                                 uint32_t pane_id, uint32_t width,
                                 uint32_t height, mux_tree_view *out);

/*
 * Builds the draw view for pane_id's active tree chooser at now_ms using
 * caller-supplied on-demand pane facts in facts[0..fact_count]. facts may be
 * NULL when fact_count == 0; missing_out may be NULL when missing_cap == 0. No
 * facts are stored on the engine. Like mux_build_pane_tree_view, a build can
 * enqueue format jobs, arm the format-job tidy deadline, and record pending
 * fixes. On any failing status other than MUX_PANIC (MUX_BAD_ARGUMENT,
 * MUX_ABSENT, MUX_NEED_FACTS, MUX_TOO_SMALL, MUX_NOT_BUILT, MUX_TOO_LARGE),
 * engine's internal tree view storage is cleared and marked absent so earlier
 * tree views cannot be read (subsequent mux_tree_view_* calls return
 * MUX_ABSENT, except mux_tree_view_missing_facts after MUX_NEED_FACTS or
 * MUX_TOO_SMALL for missing_out). On MUX_PANIC the handle is poisoned and
 * subsequent mux_tree_view_* calls return MUX_PANIC.
 * Returns:
 * - MUX_OK: writes *out and sets *missing_len to 0; missing_out untouched.
 * - MUX_ABSENT: pane_id does not exist, has been removed, or has no tree mode;
 *   *out, missing_out and *missing_len untouched.
 * - MUX_NEED_FACTS: tree view formats need on-demand pane facts not in facts;
 *   clears internal tree view storage, leaves *out untouched, writes a 4-byte
 *   little-endian uint32_t query_count followed by query_count packed query
 *   records (same layout as mux_expand_format) into missing_out[0..*missing_len]
 *   and sets *missing_len (also readable through mux_tree_view_missing_facts).
 *   Re-call with the answered facts appended.
 * - MUX_TOO_SMALL: writes only *missing_len with the byte count needed for the
 *   MUX_NEED_FACTS query list (the query list is also kept in the handle for
 *   mux_tree_view_missing_facts); *out and missing_out untouched.
 * - MUX_NOT_BUILT / MUX_TOO_LARGE / MUX_BAD_ARGUMENT / MUX_PANIC: view or
 *   argument error; *out untouched.
 */
int32_t mux_build_pane_tree_view_with_facts(mux_engine *engine, uint64_t now_ms,
                                            uint32_t pane_id, uint32_t width,
                                            uint32_t height,
                                            const mux_pane_fact_answer *facts,
                                            size_t fact_count,
                                            mux_tree_view *out,
                                            uint8_t *missing_out,
                                            size_t missing_cap,
                                            size_t *missing_len);

/*
 * Copies the packed on-demand pane fact query list recorded by the last
 * mux_build_pane_tree_view or mux_build_pane_tree_view_with_facts call that
 * returned MUX_NEED_FACTS, or by a mux_build_pane_tree_view_with_facts call
 * that returned MUX_TOO_SMALL because missing_out was too small, into
 * out[0..*len] (same 4-byte little-endian query_count plus packed query records
 * as mux_expand_format). out may be NULL when cap == 0.
 * Returns MUX_OK, MUX_ABSENT (the last tree view build neither returned
 * MUX_NEED_FACTS nor returned MUX_TOO_SMALL for missing_out), MUX_TOO_SMALL
 * (writes only *len), MUX_BAD_ARGUMENT, MUX_TOO_LARGE, or MUX_PANIC.
 */
int32_t mux_tree_view_missing_facts(const mux_engine *engine, uint8_t *out,
                                    size_t cap, size_t *len);

/* Copies visible row headers of the last built tree view into out[0..*len]. */
int32_t mux_tree_view_rows(const mux_engine *engine, mux_tree_view_row *out,
                           size_t cap, size_t *len);

/*
 * Copies styled spans of visible tree row index (0..row_count) into
 * out[0..*len]. Returns MUX_ABSENT if no tree view is built or index is past
 * the end.
 */
int32_t mux_tree_view_row_spans(const mux_engine *engine, uint32_t index,
                                mux_view_span *out, size_t cap, size_t *len);

/*
 * Copies clickable ranges of visible tree row index (0..row_count) into
 * out[0..*len]. Returns MUX_ABSENT if no tree view is built or index is past
 * the end.
 */
int32_t mux_tree_view_row_ranges(const mux_engine *engine, uint32_t index,
                                 mux_view_range *out, size_t cap, size_t *len);

/*
 * Copies concatenated span text bytes of visible tree row index into
 * out[0..*len]. Returns MUX_ABSENT if no tree view is built or index is past
 * the end.
 */
int32_t mux_tree_view_row_text(const mux_engine *engine, uint32_t index,
                               uint8_t *out, size_t cap, size_t *len);

/*
 * Copies concatenated span link bytes of visible tree row index into
 * out[0..*len]. Returns MUX_ABSENT if no tree view is built or index is past
 * the end.
 */
int32_t mux_tree_view_row_links(const mux_engine *engine, uint32_t index,
                                uint8_t *out, size_t cap, size_t *len);

/*
 * Copies raw active filter expression bytes of the last built tree view into
 * out[0..*len]. Returns MUX_ABSENT if no tree view is built or filter is inactive.
 */
int32_t mux_tree_view_filter(const mux_engine *engine, uint8_t *out,
                             size_t cap, size_t *len);

/*
 * Copies raw active search pattern bytes of the last built tree view into
 * out[0..*len]. Returns MUX_ABSENT if no tree view is built or search is inactive.
 */
int32_t mux_tree_view_search(const mux_engine *engine, uint8_t *out,
                             size_t cap, size_t *len);

/*
 * Copies raw preview border title bytes of the last built tree view into
 * out[0..*len]. Returns MUX_ABSENT if no tree view is built or preview is hidden.
 */
int32_t mux_tree_view_preview_title(const mux_engine *engine, uint8_t *out,
                                    size_t cap, size_t *len);

/* Copies preview pane-slot headers of the last built tree view into out[0..*len]. */
int32_t mux_tree_view_preview_slots(const mux_engine *engine,
                                    mux_tree_preview_slot *out, size_t cap,
                                    size_t *len);

/*
 * Copies styled label spans of preview slot index (0..preview_slot_count) into
 * out[0..*len]. Returns MUX_ABSENT if no tree view is built, index is past the
 * end, or the slot has no label.
 */
int32_t mux_tree_view_preview_slot_label_spans(const mux_engine *engine,
                                               uint32_t index,
                                               mux_view_span *out, size_t cap,
                                               size_t *len);

/*
 * Copies label clickable ranges of preview slot index (0..preview_slot_count)
 * into out[0..*len]. Returns MUX_ABSENT if no tree view is built, index is
 * past the end, or the slot has no label.
 */
int32_t mux_tree_view_preview_slot_label_ranges(const mux_engine *engine,
                                                uint32_t index,
                                                mux_view_range *out, size_t cap,
                                                size_t *len);

/*
 * Copies label text bytes of preview slot index into out[0..*len]. Returns
 * MUX_ABSENT if no tree view is built, index is past the end, or the slot has
 * no label.
 */
int32_t mux_tree_view_preview_slot_label_text(const mux_engine *engine,
                                              uint32_t index, uint8_t *out,
                                              size_t cap, size_t *len);

/*
 * Copies label link bytes of preview slot index into out[0..*len]. Returns
 * MUX_ABSENT if no tree view is built, index is past the end, or the slot has
 * no label.
 */
int32_t mux_tree_view_preview_slot_label_links(const mux_engine *engine,
                                               uint32_t index, uint8_t *out,
                                               size_t cap, size_t *len);

/* Copies line headers of the tree preview lines (info, buffer, or customize) into out[0..*len]. */
int32_t mux_tree_view_preview_lines(const mux_engine *engine,
                                    mux_view_status_line *out, size_t cap,
                                    size_t *len);

/*
 * Copies styled spans of tree preview line index (0..preview_line_count) into
 * out[0..*len]. Returns MUX_ABSENT if no tree view is built or index is past
 * the end.
 */
int32_t mux_tree_view_preview_line_spans(const mux_engine *engine,
                                         uint32_t index, mux_view_span *out,
                                         size_t cap, size_t *len);

/*
 * Copies clickable ranges of tree preview line index (0..preview_line_count)
 * into out[0..*len]. Returns MUX_ABSENT if no tree view is built or index is
 * past the end.
 */
int32_t mux_tree_view_preview_line_ranges(const mux_engine *engine,
                                          uint32_t index, mux_view_range *out,
                                          size_t cap, size_t *len);

/*
 * Copies span text bytes of tree preview line index into out[0..*len]. Returns
 * MUX_ABSENT if no tree view is built or index is past the end.
 */
int32_t mux_tree_view_preview_line_text(const mux_engine *engine,
                                        uint32_t index, uint8_t *out,
                                        size_t cap, size_t *len);

/*
 * Copies span link bytes of tree preview line index into out[0..*len]. Returns
 * MUX_ABSENT if no tree view is built or index is past the end.
 */
int32_t mux_tree_view_preview_line_links(const mux_engine *engine,
                                         uint32_t index, uint8_t *out,
                                         size_t cap, size_t *len);

/*
 * Copies line headers of the tree help overlay into out[0..*len].
 * Returns MUX_ABSENT if no tree view is built or the help overlay is hidden.
 */
int32_t mux_tree_view_help_lines(const mux_engine *engine,
                                 mux_view_status_line *out, size_t cap,
                                 size_t *len);

/*
 * Copies styled spans of tree help line index (0..help_line_count) into
 * out[0..*len]. Returns MUX_ABSENT if no tree view is built, help is hidden,
 * or index is past the end.
 */
int32_t mux_tree_view_help_line_spans(const mux_engine *engine, uint32_t index,
                                      mux_view_span *out, size_t cap,
                                      size_t *len);

/*
 * Copies clickable ranges of tree help line index (0..help_line_count) into
 * out[0..*len]. Returns MUX_ABSENT if no tree view is built, help is hidden, or
 * index is past the end.
 */
int32_t mux_tree_view_help_line_ranges(const mux_engine *engine, uint32_t index,
                                       mux_view_range *out, size_t cap,
                                       size_t *len);

/*
 * Copies span text bytes of tree help line index into out[0..*len]. Returns
 * MUX_ABSENT if no tree view is built, help is hidden, or index is past the
 * end.
 */
int32_t mux_tree_view_help_line_text(const mux_engine *engine, uint32_t index,
                                     uint8_t *out, size_t cap, size_t *len);

/*
 * Copies span link bytes of tree help line index into out[0..*len]. Returns
 * MUX_ABSENT if no tree view is built, help is hidden, or index is past the
 * end.
 */
int32_t mux_tree_view_help_line_links(const mux_engine *engine, uint32_t index,
                                      uint8_t *out, size_t cap, size_t *len);

/*
 * Copies the plain ASCII editor waiting-box text (for example
 * "WAITING FOR EDITOR" or "WAITING FOR EDITOR (PID N)") of the last built
 * tree view into out[0..*len]. The bytes stay readable from engine's reusable
 * tree view storage until the next mux_build_pane_tree_view or
 * mux_build_pane_tree_view_with_facts call or mux_engine_free.
 * Returns MUX_OK, MUX_ABSENT (no tree view built or
 * MUX_TREE_FLAG_WAITING_VISIBLE is not set), MUX_TOO_SMALL (writes only *len),
 * MUX_BAD_ARGUMENT, MUX_TOO_LARGE, or MUX_PANIC.
 */
int32_t mux_tree_view_waiting_text(const mux_engine *engine, uint8_t *out,
                                   size_t cap, size_t *len);

/* Switch-mode chooser view snapshot and draw-data readers. */

/*
 * Builds the draw view for pane_id's active switch-mode chooser at now_ms into
 * engine's reusable switch storage and fills *out (width/height == 0 use pane
 * size). On any failing status other than MUX_PANIC (MUX_ABSENT,
 * MUX_BAD_ARGUMENT, MUX_NOT_BUILT, MUX_TOO_LARGE), engine's internal switch
 * storage is cleared and marked absent (subsequent mux_switch_view_* calls
 * return MUX_ABSENT until a later call returns MUX_OK), and *out is untouched.
 * Read the embedded prompt via mux_build_pane_prompt_view.
 */
int32_t mux_build_pane_switch_view(mux_engine *engine, uint64_t now_ms,
                                   uint32_t pane_id, uint32_t width,
                                   uint32_t height, mux_switch_view *out);

/* Copies raw filter bytes of the last built switch view into out[0..*len]. */
int32_t mux_switch_view_filter(const mux_engine *engine, uint8_t *out,
                               size_t cap, size_t *len);

/* Copies visible row headers of the last built switch view into out[0..*len]. */
int32_t mux_switch_view_rows(const mux_engine *engine, mux_switch_view_row *out,
                             size_t cap, size_t *len);

/*
 * Copies styled spans of visible switch row index (0..row_count) into
 * out[0..*len]. Returns MUX_ABSENT if no switch view is built or index is past
 * the end.
 */
int32_t mux_switch_view_row_spans(const mux_engine *engine, uint32_t index,
                                  mux_view_span *out, size_t cap, size_t *len);

/*
 * Copies clickable ranges of visible switch row index (0..row_count) into
 * out[0..*len]. Returns MUX_ABSENT if no switch view is built or index is past
 * the end.
 */
int32_t mux_switch_view_row_ranges(const mux_engine *engine, uint32_t index,
                                   mux_view_range *out, size_t cap,
                                   size_t *len);

/*
 * Copies span text bytes of visible switch row index into out[0..*len].
 * Returns MUX_ABSENT if no switch view is built or index is past the end.
 */
int32_t mux_switch_view_row_text(const mux_engine *engine, uint32_t index,
                                 uint8_t *out, size_t cap, size_t *len);

/*
 * Copies span link bytes of visible switch row index into out[0..*len].
 * Returns MUX_ABSENT if no switch view is built or index is past the end.
 */
int32_t mux_switch_view_row_links(const mux_engine *engine, uint32_t index,
                                  uint8_t *out, size_t cap, size_t *len);

#ifdef __cplusplus
}
#endif

#endif
