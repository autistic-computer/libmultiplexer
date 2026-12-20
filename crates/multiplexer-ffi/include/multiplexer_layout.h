/*
 * C header for the layout module of libmultiplexer.
 * Requires C11 or C++11 for static layout and exact field-type assertions.
 */

#ifndef MULTIPLEXER_LAYOUT_H
#define MULTIPLEXER_LAYOUT_H

#include <stddef.h>
#include <stdint.h>

#if defined(__cplusplus)
#if __cplusplus < 201103L && (!defined(_MSVC_LANG) || _MSVC_LANG < 201103L)
#error "multiplexer_layout.h requires C11 or C++11"
#endif
#define MUX_LAYOUT_STATIC_ASSERT(name, condition) static_assert(condition, #name)
#define MUX_LAYOUT_ALIGNOF(type) alignof(type)
namespace mux_layout_detail {
template <typename A, typename B>
struct is_same {
    static constexpr bool value = false;
};
template <typename A>
struct is_same<A, A> {
    static constexpr bool value = true;
};
}
#define MUX_LAYOUT_ASSERT_FIELD_TYPE(name, type, field, expected_type) \
    static_assert( \
        mux_layout_detail::is_same<decltype(((type *)0)->field), expected_type>::value, \
        #name)
#elif defined(__STDC_VERSION__) && __STDC_VERSION__ >= 202311L
#define MUX_LAYOUT_STATIC_ASSERT(name, condition) static_assert(condition, #name)
#define MUX_LAYOUT_ALIGNOF(type) alignof(type)
#define MUX_LAYOUT_ASSERT_FIELD_TYPE(name, type, field, expected_type) \
    static_assert( \
        _Generic(&(((type *)0)->field), expected_type *: 1, default: 0), \
        #name)
#elif defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L
#define MUX_LAYOUT_STATIC_ASSERT(name, condition) _Static_assert(condition, #name)
#define MUX_LAYOUT_ALIGNOF(type) _Alignof(type)
#define MUX_LAYOUT_ASSERT_FIELD_TYPE(name, type, field, expected_type) \
    _Static_assert( \
        _Generic(&(((type *)0)->field), expected_type *: 1, default: 0), \
        #name)
#else
#error "multiplexer_layout.h requires C11 or C++11"
#endif

#ifdef __cplusplus
extern "C" {
#endif

/*
 * C header for the layout module of libmultiplexer.
 *
 * Borrowing contract:
 * - Live handle: every non-null mux_layout * must be a live handle returned by
 *   mux_layout_create and not yet freed by mux_layout_free.
 * - Threading and one call at a time: calls on the same handle must never
 *   overlap. A handle may be used from several threads only with external
 *   synchronization (a happens-before edge) between every two calls on it,
 *   including calls taking const mux_layout *, from mux_layout_create through
 *   mux_layout_free: the handle updates internal error and panic state even
 *   through const pointers, so unsynchronized cross-thread use is a data race.
 *   Distinct handles are independent.
 * - Aligned storage: every non-null pointer must point to storage aligned for
 *   its declared type.
 * - Extents inside one allocation: every pointer and length or capacity extent
 *   must lie within a single live allocation, initialized for inputs and
 *   writable for outputs.
 * - Inputs not written: input storage must remain valid and unmodified for the
 *   entire call.
 * - Outputs exclusive and outside the handle: every output parameter must be
 *   exclusively writable for the whole call, must not overlap any other output
 *   parameter, any input parameter, or the handle's own storage, and must not
 *   be read or written concurrently by anything else during the call.
 * - Validation before borrowing: each function checks what it can check
 *   (nullity, alignment, limits, address wrap, detectable overlap, and invalid
 *   argument values) before borrowing the handle and answers MUX_BAD_ARGUMENT
 *   (or MUX_TOO_LARGE past a limit) without writing any out-parameter, leaving
 *   the previous error and fix records as they were.
 * - Null is allowed only where documented: mux_layout_free(NULL), or an input
 *   or output buffer pointer when its length or capacity is 0.
 *
 * Out-parameter and status rules:
 * - Every function returns MUX_OK, MUX_ABSENT, or a negative status code
 *   unless it returns void.
 * - An out-parameter is written only on MUX_OK, except on MUX_TOO_SMALL where
 *   only *len is written with the required byte length or element count.
 * - Every input length and output capacity is bounded by a named limit before
 *   anything is copied.
 * - No Rust panic crosses this boundary. If a call panics internally, the
 *   handle records the message, answers MUX_PANIC on that call and all
 *   subsequent calls, and can still be inspected with mux_layout_last_error
 *   and freed with mux_layout_free.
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

/* Layout-specific failure status codes. */
enum {
    MUX_LAYOUT_NOT_FOUND = -100,
    MUX_LAYOUT_NO_SPACE = -101,
    MUX_LAYOUT_LAST_PANE = -102,
    MUX_LAYOUT_INVALID = -103,
    MUX_LAYOUT_UNSUPPORTED = -104,
    MUX_LAYOUT_NOT_FLOATING = -105,
    MUX_LAYOUT_ALREADY_FLOATING = -106,
    MUX_LAYOUT_MODAL_EXISTS = -107,
    MUX_LAYOUT_PANE_IS_MODAL = -108,
    MUX_LAYOUT_ZOOMED = -109,
    MUX_LAYOUT_NOT_ZOOMED = -110,
    MUX_LAYOUT_SINGLE_PANE = -111,
    MUX_LAYOUT_INVALID_POSITION = -112
};

#define MUX_LAYOUT_PANE_SIZE_MIN 1u
#define MUX_LAYOUT_WINDOW_SIZE_MAX 10000u
#define MUX_LAYOUT_DEPTH_MAX 256u
#define MUX_LAYOUT_WINDOW_PANES_MAX 1024u
#define MUX_LAYOUT_WINDOW_FLOATING_PANES_MAX 256u
#define MUX_LAYOUT_JSON_DEPTH_MAX 200u
#define MUX_LAYOUT_INPUT_BYTES_MAX 524288u
#define MUX_LAYOUT_OUTPUT_BYTES_MAX 1048576u
#define MUX_LAYOUT_FIXES_MAX 16u

enum {
    MUX_LAYOUT_AXIS_LEFT_RIGHT = 1,
    MUX_LAYOUT_AXIS_TOP_BOTTOM = 2
};

enum {
    MUX_LAYOUT_SIDE_AFTER = 1,
    MUX_LAYOUT_SIDE_BEFORE = 2
};

enum {
    MUX_LAYOUT_FOCUS_ATTACH = 1,
    MUX_LAYOUT_FOCUS_DETACH = 2
};

/*
 * Size specification kinds for mux_layout_size.kind.
 * When kind is MUX_LAYOUT_SIZE_DEFAULT, value must be 0.
 */
enum {
    MUX_LAYOUT_SIZE_DEFAULT = 0,
    MUX_LAYOUT_SIZE_CELLS = 1,
    MUX_LAYOUT_SIZE_PERCENT = 2
};

/*
 * Position specification kinds for mux_layout_position.kind.
 * When kind is MUX_LAYOUT_POSITION_DEFAULT, value must be 0.
 * When kind is MUX_LAYOUT_POSITION_PERCENT, value must be non-negative.
 */
enum {
    MUX_LAYOUT_POSITION_DEFAULT = 0,
    MUX_LAYOUT_POSITION_CELLS = 1,
    MUX_LAYOUT_POSITION_PERCENT = 2
};

enum {
    MUX_LAYOUT_ROTATE_UP = 1,
    MUX_LAYOUT_ROTATE_DOWN = 2
};

enum {
    MUX_LAYOUT_PRESET_EVEN_HORIZONTAL = 1,
    MUX_LAYOUT_PRESET_EVEN_VERTICAL = 2,
    MUX_LAYOUT_PRESET_MAIN_HORIZONTAL = 3,
    MUX_LAYOUT_PRESET_MAIN_HORIZONTAL_MIRRORED = 4,
    MUX_LAYOUT_PRESET_MAIN_VERTICAL = 5,
    MUX_LAYOUT_PRESET_MAIN_VERTICAL_MIRRORED = 6,
    MUX_LAYOUT_PRESET_TILED = 7
};

enum {
    MUX_LAYOUT_ZOOM_UNZOOM = 1,
    MUX_LAYOUT_ZOOM_PRESERVE = 2
};

enum {
    MUX_LAYOUT_SPLIT_TARGET = 1,
    MUX_LAYOUT_SPLIT_FULL = 2
};

enum {
    MUX_LAYOUT_BORDER_BORDERED = 1,
    MUX_LAYOUT_BORDER_NONE = 2
};

enum {
    MUX_LAYOUT_MODAL_REGULAR = 1,
    MUX_LAYOUT_MODAL_MODAL = 2
};

enum {
    MUX_LAYOUT_OVER_ZOOM_HIDE = 1,
    MUX_LAYOUT_OVER_ZOOM_FLOAT = 2
};

enum {
    MUX_LAYOUT_RESIZE_END = 1,
    MUX_LAYOUT_RESIZE_START = 2
};

enum {
    MUX_LAYOUT_Z_FRONT = 1,
    MUX_LAYOUT_Z_BACK = 2,
    MUX_LAYOUT_Z_FORWARD = 3,
    MUX_LAYOUT_Z_BACKWARD = 4,
    MUX_LAYOUT_Z_FORWARD_LOOP = 5,
    MUX_LAYOUT_Z_BACKWARD_LOOP = 6
};

enum {
    MUX_LAYOUT_PLACEMENT_TOP_LEFT = 1,
    MUX_LAYOUT_PLACEMENT_TOP_CENTER = 2,
    MUX_LAYOUT_PLACEMENT_TOP_RIGHT = 3,
    MUX_LAYOUT_PLACEMENT_CENTER_LEFT = 4,
    MUX_LAYOUT_PLACEMENT_CENTER = 5,
    MUX_LAYOUT_PLACEMENT_CENTER_RIGHT = 6,
    MUX_LAYOUT_PLACEMENT_BOTTOM_LEFT = 7,
    MUX_LAYOUT_PLACEMENT_BOTTOM_CENTER = 8,
    MUX_LAYOUT_PLACEMENT_BOTTOM_RIGHT = 9,
    MUX_LAYOUT_PLACEMENT_TOP_LEFT_CENTER = 10,
    MUX_LAYOUT_PLACEMENT_TOP_RIGHT_CENTER = 11,
    MUX_LAYOUT_PLACEMENT_BOTTOM_LEFT_CENTER = 12,
    MUX_LAYOUT_PLACEMENT_BOTTOM_RIGHT_CENTER = 13
};

/*
 * Bit flags in mux_layout_pane.flags and mux_layout_pane_state.flags.
 */
enum {
    MUX_LAYOUT_PANE_FLOATING = 1 << 0,
    MUX_LAYOUT_PANE_MODAL = 1 << 1,
    MUX_LAYOUT_PANE_ZOOMED = 1 << 2,
    MUX_LAYOUT_PANE_VISIBLE = 1 << 3
};

typedef struct mux_layout mux_layout;

typedef struct mux_layout_size {
    uint32_t kind;
    uint32_t value;
} mux_layout_size;

typedef struct mux_layout_position {
    uint32_t kind;
    int32_t value;
} mux_layout_position;

typedef struct mux_layout_split_options {
    uint32_t axis;
    uint32_t side;
    uint32_t focus;
    mux_layout_size size;
} mux_layout_split_options;

typedef struct mux_layout_split_with_options {
    uint32_t axis;
    uint32_t side;
    uint32_t scope;
    uint32_t focus;
    uint32_t zoom;
    uint32_t border;
    mux_layout_size size;
} mux_layout_split_with_options;

typedef struct mux_layout_preset_options {
    mux_layout_size main_width;
    mux_layout_size main_height;
    mux_layout_size other_width;
    mux_layout_size other_height;
    uint32_t max_columns;
} mux_layout_preset_options;

typedef struct mux_layout_floating_options {
    mux_layout_size width;
    mux_layout_size height;
    mux_layout_position x;
    mux_layout_position y;
    uint32_t border;
    uint32_t modal;
    uint32_t over_zoom;
    uint32_t focus;
    uint32_t zoom;
} mux_layout_floating_options;

typedef struct mux_layout_floating_move {
    mux_layout_position x;
    mux_layout_position y;
    int32_t dx;
    int32_t dy;
} mux_layout_floating_move;

typedef struct mux_layout_float_options {
    mux_layout_size width;
    mux_layout_size height;
    mux_layout_position x;
    mux_layout_position y;
    uint32_t border;
    uint32_t focus;
} mux_layout_float_options;

/*
 * Pane rectangle and state with unsigned coordinates.
 * active is 1 for the active pane and 0 otherwise.
 * flags is a bitmask of MUX_LAYOUT_PANE_*.
 * z_index is the pane's stacking rank (0 is frontmost floating; tiled panes
 * share the rank past the visible floating panes).
 * unzoomed_width and unzoomed_height are the pane's saved dimensions when the
 * window is not zoomed.
 * Because x and y are unsigned, mux_layout_find_pane and mux_layout_panes
 * return MUX_LAYOUT_INVALID_POSITION if a pane sits at a negative position;
 * use mux_layout_pane_state with mux_layout_find_pane_state or
 * mux_layout_pane_states to read negative positions.
 */
typedef struct mux_layout_pane {
    uint32_t id;
    uint32_t x;
    uint32_t y;
    uint32_t width;
    uint32_t height;
    uint32_t active;
    uint32_t flags;
    uint32_t z_index;
    uint32_t unzoomed_width;
    uint32_t unzoomed_height;
} mux_layout_pane;

/*
 * Pane rectangle and state with signed coordinates, carrying negative
 * floating-pane positions without loss. Field meanings match mux_layout_pane.
 */
typedef struct mux_layout_pane_state {
    uint32_t id;
    int32_t x;
    int32_t y;
    uint32_t width;
    uint32_t height;
    uint32_t active;
    uint32_t flags;
    uint32_t z_index;
    uint32_t unzoomed_width;
    uint32_t unzoomed_height;
} mux_layout_pane_state;

MUX_LAYOUT_STATIC_ASSERT(layout_size_size, sizeof(mux_layout_size) == 8);
MUX_LAYOUT_STATIC_ASSERT(layout_size_align, MUX_LAYOUT_ALIGNOF(mux_layout_size) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_size_kind_offset, offsetof(mux_layout_size, kind) == 0);
MUX_LAYOUT_STATIC_ASSERT(layout_size_value_offset, offsetof(mux_layout_size, value) == 4);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_size_kind_type, mux_layout_size, kind, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_size_value_type, mux_layout_size, value, uint32_t);

MUX_LAYOUT_STATIC_ASSERT(layout_position_size, sizeof(mux_layout_position) == 8);
MUX_LAYOUT_STATIC_ASSERT(layout_position_align, MUX_LAYOUT_ALIGNOF(mux_layout_position) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_position_kind_offset, offsetof(mux_layout_position, kind) == 0);
MUX_LAYOUT_STATIC_ASSERT(layout_position_value_offset, offsetof(mux_layout_position, value) == 4);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_position_kind_type, mux_layout_position, kind, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_position_value_type, mux_layout_position, value, int32_t);

MUX_LAYOUT_STATIC_ASSERT(layout_split_options_size, sizeof(mux_layout_split_options) == 20);
MUX_LAYOUT_STATIC_ASSERT(layout_split_options_align,
                         MUX_LAYOUT_ALIGNOF(mux_layout_split_options) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_split_options_axis_offset,
                         offsetof(mux_layout_split_options, axis) == 0);
MUX_LAYOUT_STATIC_ASSERT(layout_split_options_side_offset,
                         offsetof(mux_layout_split_options, side) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_split_options_focus_offset,
                         offsetof(mux_layout_split_options, focus) == 8);
MUX_LAYOUT_STATIC_ASSERT(layout_split_options_size_offset,
                         offsetof(mux_layout_split_options, size) == 12);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_split_options_axis_type,
                             mux_layout_split_options, axis, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_split_options_side_type,
                             mux_layout_split_options, side, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_split_options_focus_type,
                             mux_layout_split_options, focus, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_split_options_size_type,
                             mux_layout_split_options, size, mux_layout_size);

MUX_LAYOUT_STATIC_ASSERT(layout_split_with_options_size,
                         sizeof(mux_layout_split_with_options) == 32);
MUX_LAYOUT_STATIC_ASSERT(layout_split_with_options_align,
                         MUX_LAYOUT_ALIGNOF(mux_layout_split_with_options) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_split_with_options_axis_offset,
                         offsetof(mux_layout_split_with_options, axis) == 0);
MUX_LAYOUT_STATIC_ASSERT(layout_split_with_options_side_offset,
                         offsetof(mux_layout_split_with_options, side) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_split_with_options_scope_offset,
                         offsetof(mux_layout_split_with_options, scope) == 8);
MUX_LAYOUT_STATIC_ASSERT(layout_split_with_options_focus_offset,
                         offsetof(mux_layout_split_with_options, focus) == 12);
MUX_LAYOUT_STATIC_ASSERT(layout_split_with_options_zoom_offset,
                         offsetof(mux_layout_split_with_options, zoom) == 16);
MUX_LAYOUT_STATIC_ASSERT(layout_split_with_options_border_offset,
                         offsetof(mux_layout_split_with_options, border) == 20);
MUX_LAYOUT_STATIC_ASSERT(layout_split_with_options_size_offset,
                         offsetof(mux_layout_split_with_options, size) == 24);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_split_with_options_axis_type,
                             mux_layout_split_with_options, axis, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_split_with_options_side_type,
                             mux_layout_split_with_options, side, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_split_with_options_scope_type,
                             mux_layout_split_with_options, scope, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_split_with_options_focus_type,
                             mux_layout_split_with_options, focus, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_split_with_options_zoom_type,
                             mux_layout_split_with_options, zoom, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_split_with_options_border_type,
                             mux_layout_split_with_options, border, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_split_with_options_size_type,
                             mux_layout_split_with_options, size, mux_layout_size);

MUX_LAYOUT_STATIC_ASSERT(layout_preset_options_size, sizeof(mux_layout_preset_options) == 36);
MUX_LAYOUT_STATIC_ASSERT(layout_preset_options_align,
                         MUX_LAYOUT_ALIGNOF(mux_layout_preset_options) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_preset_options_main_width_offset,
                         offsetof(mux_layout_preset_options, main_width) == 0);
MUX_LAYOUT_STATIC_ASSERT(layout_preset_options_main_height_offset,
                         offsetof(mux_layout_preset_options, main_height) == 8);
MUX_LAYOUT_STATIC_ASSERT(layout_preset_options_other_width_offset,
                         offsetof(mux_layout_preset_options, other_width) == 16);
MUX_LAYOUT_STATIC_ASSERT(layout_preset_options_other_height_offset,
                         offsetof(mux_layout_preset_options, other_height) == 24);
MUX_LAYOUT_STATIC_ASSERT(layout_preset_options_max_columns_offset,
                         offsetof(mux_layout_preset_options, max_columns) == 32);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_preset_options_main_width_type,
                             mux_layout_preset_options, main_width, mux_layout_size);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_preset_options_main_height_type,
                             mux_layout_preset_options, main_height, mux_layout_size);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_preset_options_other_width_type,
                             mux_layout_preset_options, other_width, mux_layout_size);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_preset_options_other_height_type,
                             mux_layout_preset_options, other_height, mux_layout_size);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_preset_options_max_columns_type,
                             mux_layout_preset_options, max_columns, uint32_t);

MUX_LAYOUT_STATIC_ASSERT(layout_floating_options_size,
                         sizeof(mux_layout_floating_options) == 52);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_options_align,
                         MUX_LAYOUT_ALIGNOF(mux_layout_floating_options) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_options_width_offset,
                         offsetof(mux_layout_floating_options, width) == 0);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_options_height_offset,
                         offsetof(mux_layout_floating_options, height) == 8);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_options_x_offset,
                         offsetof(mux_layout_floating_options, x) == 16);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_options_y_offset,
                         offsetof(mux_layout_floating_options, y) == 24);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_options_border_offset,
                         offsetof(mux_layout_floating_options, border) == 32);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_options_modal_offset,
                         offsetof(mux_layout_floating_options, modal) == 36);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_options_over_zoom_offset,
                         offsetof(mux_layout_floating_options, over_zoom) == 40);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_options_focus_offset,
                         offsetof(mux_layout_floating_options, focus) == 44);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_options_zoom_offset,
                         offsetof(mux_layout_floating_options, zoom) == 48);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_options_width_type,
                             mux_layout_floating_options, width, mux_layout_size);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_options_height_type,
                             mux_layout_floating_options, height, mux_layout_size);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_options_x_type,
                             mux_layout_floating_options, x, mux_layout_position);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_options_y_type,
                             mux_layout_floating_options, y, mux_layout_position);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_options_border_type,
                             mux_layout_floating_options, border, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_options_modal_type,
                             mux_layout_floating_options, modal, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_options_over_zoom_type,
                             mux_layout_floating_options, over_zoom, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_options_focus_type,
                             mux_layout_floating_options, focus, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_options_zoom_type,
                             mux_layout_floating_options, zoom, uint32_t);

MUX_LAYOUT_STATIC_ASSERT(layout_floating_move_size, sizeof(mux_layout_floating_move) == 24);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_move_align,
                         MUX_LAYOUT_ALIGNOF(mux_layout_floating_move) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_move_x_offset,
                         offsetof(mux_layout_floating_move, x) == 0);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_move_y_offset,
                         offsetof(mux_layout_floating_move, y) == 8);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_move_dx_offset,
                         offsetof(mux_layout_floating_move, dx) == 16);
MUX_LAYOUT_STATIC_ASSERT(layout_floating_move_dy_offset,
                         offsetof(mux_layout_floating_move, dy) == 20);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_move_x_type,
                             mux_layout_floating_move, x, mux_layout_position);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_move_y_type,
                             mux_layout_floating_move, y, mux_layout_position);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_move_dx_type,
                             mux_layout_floating_move, dx, int32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_floating_move_dy_type,
                             mux_layout_floating_move, dy, int32_t);

MUX_LAYOUT_STATIC_ASSERT(layout_float_options_size, sizeof(mux_layout_float_options) == 40);
MUX_LAYOUT_STATIC_ASSERT(layout_float_options_align,
                         MUX_LAYOUT_ALIGNOF(mux_layout_float_options) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_float_options_width_offset,
                         offsetof(mux_layout_float_options, width) == 0);
MUX_LAYOUT_STATIC_ASSERT(layout_float_options_height_offset,
                         offsetof(mux_layout_float_options, height) == 8);
MUX_LAYOUT_STATIC_ASSERT(layout_float_options_x_offset,
                         offsetof(mux_layout_float_options, x) == 16);
MUX_LAYOUT_STATIC_ASSERT(layout_float_options_y_offset,
                         offsetof(mux_layout_float_options, y) == 24);
MUX_LAYOUT_STATIC_ASSERT(layout_float_options_border_offset,
                         offsetof(mux_layout_float_options, border) == 32);
MUX_LAYOUT_STATIC_ASSERT(layout_float_options_focus_offset,
                         offsetof(mux_layout_float_options, focus) == 36);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_float_options_width_type,
                             mux_layout_float_options, width, mux_layout_size);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_float_options_height_type,
                             mux_layout_float_options, height, mux_layout_size);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_float_options_x_type,
                             mux_layout_float_options, x, mux_layout_position);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_float_options_y_type,
                             mux_layout_float_options, y, mux_layout_position);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_float_options_border_type,
                             mux_layout_float_options, border, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_float_options_focus_type,
                             mux_layout_float_options, focus, uint32_t);

MUX_LAYOUT_STATIC_ASSERT(layout_pane_size, sizeof(mux_layout_pane) == 40);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_align, MUX_LAYOUT_ALIGNOF(mux_layout_pane) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_id_offset, offsetof(mux_layout_pane, id) == 0);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_x_offset, offsetof(mux_layout_pane, x) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_y_offset, offsetof(mux_layout_pane, y) == 8);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_width_offset, offsetof(mux_layout_pane, width) == 12);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_height_offset, offsetof(mux_layout_pane, height) == 16);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_active_offset, offsetof(mux_layout_pane, active) == 20);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_flags_offset, offsetof(mux_layout_pane, flags) == 24);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_z_index_offset, offsetof(mux_layout_pane, z_index) == 28);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_unzoomed_width_offset,
                         offsetof(mux_layout_pane, unzoomed_width) == 32);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_unzoomed_height_offset,
                         offsetof(mux_layout_pane, unzoomed_height) == 36);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_id_type, mux_layout_pane, id, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_x_type, mux_layout_pane, x, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_y_type, mux_layout_pane, y, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_width_type, mux_layout_pane, width, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_height_type, mux_layout_pane, height, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_active_type, mux_layout_pane, active, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_flags_type, mux_layout_pane, flags, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_z_index_type, mux_layout_pane, z_index, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_unzoomed_width_type,
                             mux_layout_pane, unzoomed_width, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_unzoomed_height_type,
                             mux_layout_pane, unzoomed_height, uint32_t);

MUX_LAYOUT_STATIC_ASSERT(layout_pane_state_size, sizeof(mux_layout_pane_state) == 40);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_state_align, MUX_LAYOUT_ALIGNOF(mux_layout_pane_state) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_state_id_offset, offsetof(mux_layout_pane_state, id) == 0);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_state_x_offset, offsetof(mux_layout_pane_state, x) == 4);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_state_y_offset, offsetof(mux_layout_pane_state, y) == 8);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_state_width_offset,
                         offsetof(mux_layout_pane_state, width) == 12);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_state_height_offset,
                         offsetof(mux_layout_pane_state, height) == 16);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_state_active_offset,
                         offsetof(mux_layout_pane_state, active) == 20);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_state_flags_offset,
                         offsetof(mux_layout_pane_state, flags) == 24);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_state_z_index_offset,
                         offsetof(mux_layout_pane_state, z_index) == 28);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_state_unzoomed_width_offset,
                         offsetof(mux_layout_pane_state, unzoomed_width) == 32);
MUX_LAYOUT_STATIC_ASSERT(layout_pane_state_unzoomed_height_offset,
                         offsetof(mux_layout_pane_state, unzoomed_height) == 36);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_state_id_type, mux_layout_pane_state, id, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_state_x_type, mux_layout_pane_state, x, int32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_state_y_type, mux_layout_pane_state, y, int32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_state_width_type, mux_layout_pane_state, width, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_state_height_type,
                             mux_layout_pane_state, height, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_state_active_type,
                             mux_layout_pane_state, active, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_state_flags_type, mux_layout_pane_state, flags, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_state_z_index_type,
                             mux_layout_pane_state, z_index, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_state_unzoomed_width_type,
                             mux_layout_pane_state, unzoomed_width, uint32_t);
MUX_LAYOUT_ASSERT_FIELD_TYPE(layout_pane_state_unzoomed_height_type,
                             mux_layout_pane_state, unzoomed_height, uint32_t);

/* Lifecycle. */

/*
 * Creates a layout of width x height cells containing one active pane with id
 * first_pane_id. width and height must be in
 * [MUX_LAYOUT_PANE_SIZE_MIN, MUX_LAYOUT_WINDOW_SIZE_MAX].
 */
int32_t mux_layout_create(uint32_t width, uint32_t height,
                          uint32_t first_pane_id, mux_layout **out);

/*
 * Frees a layout handle. layout must be NULL or a live handle returned by
 * mux_layout_create, not yet freed, and not in use by another call. The caller
 * must not use layout again after this call. Checks alignment before
 * reclaiming the handle.
 */
void mux_layout_free(mux_layout *layout);

/* Tiled operations. */

/*
 * Splits target_pane using options and writes the allocated pane id to
 * *out_pane_id on MUX_OK. Returns MUX_LAYOUT_NOT_FOUND, MUX_LAYOUT_NO_SPACE,
 * MUX_TOO_LARGE (pane limit, floating pane limit, depth limit, or pane id
 * exhaustion), or MUX_BAD_ARGUMENT.
 */
int32_t mux_layout_split(mux_layout *layout, uint32_t target_pane,
                         const mux_layout_split_options *options,
                         uint32_t *out_pane_id);

/*
 * Splits the full window using options and writes the allocated pane id to
 * *out_pane_id on MUX_OK.
 */
int32_t mux_layout_split_full(mux_layout *layout,
                              const mux_layout_split_options *options,
                              uint32_t *out_pane_id);

/*
 * Resizes target_pane along axis by delta cells. Returns MUX_ABSENT if
 * target_pane is not found or has no ancestor split along axis. Otherwise
 * returns MUX_OK, including when delta is 0 (which leaves all pane sizes
 * unchanged) or when no neighbor can shrink further.
 */
int32_t mux_layout_resize_pane(mux_layout *layout, uint32_t target_pane,
                               uint32_t axis, int64_t delta);

/*
 * Resizes target_pane along axis to an absolute size (MUX_LAYOUT_SIZE_CELLS or
 * MUX_LAYOUT_SIZE_PERCENT; MUX_LAYOUT_SIZE_DEFAULT returns MUX_BAD_ARGUMENT).
 * Returns MUX_TOO_LARGE if the requested width or height exceeds the limit,
 * MUX_ABSENT if target_pane is not found or has no ancestor split along axis,
 * or MUX_OK otherwise (including when the target size already matches or no
 * neighbor can shrink further).
 */
int32_t mux_layout_resize_pane_to(mux_layout *layout, uint32_t target_pane,
                                  uint32_t axis, const mux_layout_size *size);

/*
 * Resizes the window to width x height cells and refits the tree.
 */
int32_t mux_layout_resize_window(mux_layout *layout, uint32_t width,
                                 uint32_t height);

/*
 * Removes pane_id from the layout. Returns MUX_OK, MUX_LAYOUT_NOT_FOUND, or
 * MUX_LAYOUT_LAST_PANE.
 */
int32_t mux_layout_remove(mux_layout *layout, uint32_t pane_id);

/*
 * Swaps source_pane and target_pane with the given focus policy. Returns
 * MUX_OK if applied, MUX_ABSENT if no-op, or MUX_LAYOUT_PANE_IS_MODAL if
 * either pane is modal.
 */
int32_t mux_layout_swap_panes(mux_layout *layout, uint32_t source_pane,
                              uint32_t target_pane, uint32_t focus);

/*
 * Rotates panes in direction (MUX_LAYOUT_ROTATE_UP or MUX_LAYOUT_ROTATE_DOWN).
 */
int32_t mux_layout_rotate(mux_layout *layout, uint32_t direction);

/*
 * Starting at target_pane's immediate parent, evenly distributes the direct
 * pane children of a split node. If that parent cannot change (for example,
 * its direct panes are already even or it has fewer than two), climbs to each
 * enclosing ancestor split until one changes. Returns MUX_OK if a split
 * changed or MUX_ABSENT if target_pane is not found or no ancestor changed.
 */
int32_t mux_layout_spread(mux_layout *layout, uint32_t target_pane);

/*
 * Selects pane_id as the active pane. Returns MUX_OK if found or MUX_ABSENT if
 * pane_id is not in the layout.
 */
int32_t mux_layout_select_pane(mux_layout *layout, uint32_t pane_id);

/*
 * Applies a preset (MUX_LAYOUT_PRESET_*). Returns MUX_OK or
 * MUX_LAYOUT_NO_SPACE.
 */
int32_t mux_layout_select_preset(mux_layout *layout, uint32_t preset);

/*
 * Applies the next preset in cycle order and writes its id to *out_preset on
 * MUX_OK.
 */
int32_t mux_layout_select_next_preset(mux_layout *layout,
                                      uint32_t *out_preset);

/*
 * Applies the previous preset in cycle order and writes its id to *out_preset
 * on MUX_OK.
 */
int32_t mux_layout_select_previous_preset(mux_layout *layout,
                                          uint32_t *out_preset);

/*
 * Re-applies the last selected preset. Returns MUX_OK, MUX_ABSENT if no preset
 * has been selected yet, or MUX_LAYOUT_NO_SPACE.
 */
int32_t mux_layout_repeat_last_preset(mux_layout *layout);

/*
 * Replaces the preset options used by main-* and tiled presets.
 */
int32_t mux_layout_set_preset_options(mux_layout *layout,
                                      const mux_layout_preset_options *options);

/*
 * Applies a classic v1 or JSON v2 layout string (including floating panes)
 * from data[0..len]. data may be NULL when len == 0. Returns MUX_OK,
 * MUX_TOO_LARGE when len exceeds MUX_LAYOUT_INPUT_BYTES_MAX, or
 * MUX_LAYOUT_INVALID (inspect mux_layout_last_error for tmux's cause bytes).
 */
int32_t mux_layout_select_layout(mux_layout *layout, const uint8_t *data,
                                 size_t len);

/* Zoom. */

/*
 * Zooms target_pane to fill the window. Returns MUX_OK, MUX_LAYOUT_NOT_FOUND,
 * MUX_LAYOUT_ZOOMED, or MUX_LAYOUT_SINGLE_PANE.
 */
int32_t mux_layout_zoom(mux_layout *layout, uint32_t target_pane);

/*
 * Unzooms the window. Returns MUX_OK or MUX_LAYOUT_NOT_ZOOMED.
 */
int32_t mux_layout_unzoom(mux_layout *layout);

/*
 * Toggles zoom on target_pane: unzooms if currently zoomed, zooms target_pane
 * otherwise. Returns MUX_OK if applied, MUX_ABSENT if the window has a single
 * pane, or MUX_LAYOUT_NOT_FOUND if target_pane is not in the layout.
 */
int32_t mux_layout_toggle_zoom(mux_layout *layout, uint32_t target_pane);

/*
 * Writes 1 to *out_zoomed if the window is zoomed and 0 otherwise.
 */
int32_t mux_layout_is_zoomed(const mux_layout *layout, uint32_t *out_zoomed);

/*
 * Writes the zoomed pane id to *out_pane_id and returns MUX_OK, or returns
 * MUX_ABSENT without writing *out_pane_id if the window is not zoomed.
 */
int32_t mux_layout_zoomed_pane(const mux_layout *layout, uint32_t *out_pane_id);

/*
 * Splits target_pane with explicit scope, zoom policy, and floating border
 * options, writing the allocated pane id to *out_pane_id on MUX_OK.
 */
int32_t mux_layout_split_with(mux_layout *layout, uint32_t target_pane,
                              const mux_layout_split_with_options *options,
                              uint32_t *out_pane_id);

/*
 * Selects pane_id with the given zoom policy (MUX_LAYOUT_ZOOM_UNZOOM or
 * MUX_LAYOUT_ZOOM_PRESERVE). Returns MUX_OK if found or MUX_ABSENT if not.
 */
int32_t mux_layout_select_pane_with_zoom(mux_layout *layout, uint32_t pane_id,
                                         uint32_t zoom);

/*
 * Swaps source_pane and target_pane with the given focus and zoom policies.
 * Returns MUX_OK if applied, MUX_ABSENT if no-op, or MUX_LAYOUT_PANE_IS_MODAL.
 */
int32_t mux_layout_swap_panes_with_zoom(mux_layout *layout,
                                        uint32_t source_pane,
                                        uint32_t target_pane, uint32_t focus,
                                        uint32_t zoom);

/*
 * Rotates panes in direction with the given zoom policy.
 */
int32_t mux_layout_rotate_with_zoom(mux_layout *layout, uint32_t direction,
                                    uint32_t zoom);

/* Floating panes. */

/*
 * Adds a floating pane anchored at target_pane using options and writes the
 * allocated pane id to *out_pane_id on MUX_OK. Returns MUX_LAYOUT_NOT_FOUND,
 * MUX_LAYOUT_MODAL_EXISTS, MUX_LAYOUT_INVALID_POSITION, MUX_TOO_LARGE, or
 * MUX_BAD_ARGUMENT.
 */
int32_t mux_layout_add_floating_pane(mux_layout *layout, uint32_t target_pane,
                                     const mux_layout_floating_options *options,
                                     uint32_t *out_pane_id);

/*
 * Moves floating target_pane by absolute and/or relative offsets. Returns
 * MUX_OK if moved, MUX_ABSENT if position is unchanged, MUX_LAYOUT_NOT_FOUND,
 * MUX_LAYOUT_NOT_FLOATING, MUX_LAYOUT_INVALID_POSITION, or MUX_BAD_ARGUMENT.
 */
int32_t mux_layout_move_floating_pane(mux_layout *layout, uint32_t target_pane,
                                      const mux_layout_floating_move *spec);

/*
 * Places floating target_pane at a named position (MUX_LAYOUT_PLACEMENT_*).
 * Returns MUX_OK, MUX_LAYOUT_NOT_FOUND, MUX_LAYOUT_NOT_FLOATING, or
 * MUX_BAD_ARGUMENT.
 */
int32_t mux_layout_place_floating_pane(mux_layout *layout, uint32_t target_pane,
                                       uint32_t placement);

/*
 * Resizes floating target_pane along axis by delta cells keeping the edge
 * selected by anchor (MUX_LAYOUT_RESIZE_END or MUX_LAYOUT_RESIZE_START)
 * moving. Returns MUX_OK, MUX_LAYOUT_NOT_FOUND, MUX_LAYOUT_NOT_FLOATING, or
 * MUX_BAD_ARGUMENT.
 */
int32_t mux_layout_resize_floating_pane(mux_layout *layout,
                                        uint32_t target_pane, uint32_t axis,
                                        int64_t delta, uint32_t anchor);

/*
 * Resizes floating target_pane along axis to an absolute size
 * (MUX_LAYOUT_SIZE_CELLS or MUX_LAYOUT_SIZE_PERCENT). Returns MUX_OK,
 * MUX_LAYOUT_NOT_FOUND, MUX_LAYOUT_NOT_FLOATING, MUX_TOO_LARGE, or
 * MUX_BAD_ARGUMENT.
 */
int32_t mux_layout_resize_floating_pane_to(mux_layout *layout,
                                           uint32_t target_pane, uint32_t axis,
                                           const mux_layout_size *size);

/*
 * Moves floating target_pane in the stacking order (MUX_LAYOUT_Z_*). Returns
 * MUX_OK, MUX_LAYOUT_NOT_FOUND, MUX_LAYOUT_NOT_FLOATING, or MUX_BAD_ARGUMENT.
 */
int32_t mux_layout_reorder_floating_pane(mux_layout *layout,
                                         uint32_t target_pane,
                                         uint32_t movement);

/*
 * Sets floating target_pane's stacking rank (0 is frontmost). Returns MUX_OK,
 * MUX_LAYOUT_NOT_FOUND, or MUX_LAYOUT_NOT_FLOATING.
 */
int32_t mux_layout_set_floating_z_index(mux_layout *layout,
                                        uint32_t target_pane, uint32_t z_index);

/*
 * Converts tiled target_pane to a floating pane using options. Returns MUX_OK,
 * MUX_LAYOUT_NOT_FOUND, MUX_LAYOUT_PANE_IS_MODAL, MUX_LAYOUT_ALREADY_FLOATING,
 * MUX_LAYOUT_ZOOMED, MUX_TOO_LARGE, MUX_LAYOUT_INVALID_POSITION, or
 * MUX_BAD_ARGUMENT.
 */
int32_t mux_layout_float_pane(mux_layout *layout, uint32_t target_pane,
                              const mux_layout_float_options *options);

/*
 * Converts floating target_pane back into the tiled tree with focus policy.
 * Returns MUX_OK, MUX_LAYOUT_NOT_FOUND, MUX_LAYOUT_PANE_IS_MODAL,
 * MUX_LAYOUT_NOT_FLOATING, MUX_LAYOUT_NO_SPACE, or MUX_BAD_ARGUMENT.
 */
int32_t mux_layout_retile_pane(mux_layout *layout, uint32_t target_pane,
                               uint32_t focus);

/*
 * Sets the border style (MUX_LAYOUT_BORDER_*) recorded for pane_id. Returns
 * MUX_OK, MUX_LAYOUT_NOT_FOUND, or MUX_BAD_ARGUMENT.
 */
int32_t mux_layout_set_pane_border(mux_layout *layout, uint32_t pane_id,
                                   uint32_t border);

/*
 * Writes the modal pane id to *out_pane_id and returns MUX_OK, or returns
 * MUX_ABSENT without writing *out_pane_id if no modal pane exists.
 */
int32_t mux_layout_modal_pane(const mux_layout *layout, uint32_t *out_pane_id);

/* Reading. */

int32_t mux_layout_window_size(const mux_layout *layout, uint32_t *width,
                               uint32_t *height);

int32_t mux_layout_pane_count(const mux_layout *layout, uint32_t *count);

/*
 * Reads one pane's unsigned record by id. Returns MUX_OK, MUX_ABSENT if not
 * found, or MUX_LAYOUT_INVALID_POSITION if the pane has a negative coordinate.
 */
int32_t mux_layout_find_pane(const mux_layout *layout, uint32_t pane_id,
                             mux_layout_pane *out);

/*
 * Copies all panes in pane order into out[0..*len]. cap is an element count;
 * out may be NULL when cap == 0. On MUX_TOO_SMALL, writes only *len with the
 * element count needed. Returns MUX_LAYOUT_INVALID_POSITION without writing
 * out or *len if any pane has a negative coordinate.
 */
int32_t mux_layout_panes(const mux_layout *layout, mux_layout_pane *out,
                         size_t cap, size_t *len);

/*
 * Reads one pane's signed record by id, carrying negative coordinates. Returns
 * MUX_OK or MUX_ABSENT if not found.
 */
int32_t mux_layout_find_pane_state(const mux_layout *layout, uint32_t pane_id,
                                   mux_layout_pane_state *out);

/*
 * Copies all panes with signed coordinates in pane order into out[0..*len].
 * cap is an element count; out may be NULL when cap == 0. On MUX_TOO_SMALL,
 * writes only *len with the element count needed.
 */
int32_t mux_layout_pane_states(const mux_layout *layout,
                               mux_layout_pane_state *out, size_t cap,
                               size_t *len);

/*
 * Copies pane ids in pane order into out[0..*len]. cap is an element count;
 * out may be NULL when cap == 0. On MUX_TOO_SMALL, writes only *len with the
 * element count needed.
 */
int32_t mux_layout_pane_order(const mux_layout *layout, uint32_t *out,
                              size_t cap, size_t *len);

/*
 * Copies pane ids in stacking order (front to back) into out[0..*len]. cap is
 * an element count; out may be NULL when cap == 0. On MUX_TOO_SMALL, writes
 * only *len with the element count needed.
 */
int32_t mux_layout_z_order(const mux_layout *layout, uint32_t *out, size_t cap,
                           size_t *len);

int32_t mux_layout_read_preset_options(const mux_layout *layout,
                                       mux_layout_preset_options *out);

/*
 * Reads the last selected preset id, or returns MUX_ABSENT if none was
 * selected yet.
 */
int32_t mux_layout_last_preset(const mux_layout *layout, uint32_t *out_preset);

/*
 * Writes the saved classic v1 layout string bytes (not NUL-terminated) into
 * data[0..*len]. data may be NULL when cap == 0. On MUX_TOO_SMALL, writes only
 * *len with the byte length needed.
 */
int32_t mux_layout_dump_v1(const mux_layout *layout, uint8_t *data, size_t cap,
                           size_t *len);

/*
 * Writes the visible classic v1 layout string bytes (not NUL-terminated) into
 * data[0..*len]. data may be NULL when cap == 0. On MUX_TOO_SMALL, writes only
 * *len with the byte length needed.
 */
int32_t mux_layout_dump_visible_v1(const mux_layout *layout, uint8_t *data,
                                   size_t cap, size_t *len);

/*
 * Writes the saved JSON v2 layout string bytes (not NUL-terminated) into
 * data[0..*len] using pane_base_index for pane indices. data may be NULL when
 * cap == 0. On MUX_TOO_SMALL, writes only *len with the byte length needed.
 */
int32_t mux_layout_dump_v2(const mux_layout *layout, uint32_t pane_base_index,
                           uint8_t *data, size_t cap, size_t *len);

/*
 * Writes the visible JSON v2 layout string bytes (not NUL-terminated) into
 * data[0..*len] using pane_base_index for pane indices. data may be NULL when
 * cap == 0. On MUX_TOO_SMALL, writes only *len with the byte length needed.
 */
int32_t mux_layout_dump_visible_v2(const mux_layout *layout,
                                   uint32_t pane_base_index, uint8_t *data,
                                   size_t cap, size_t *len);

/* Errors and recorded fixes. */

/*
 * Copies tmux's raw message bytes for the last error into data[0..*len] (not
 * NUL-terminated; arbitrary non-UTF-8 bytes are preserved). Returns MUX_ABSENT
 * if no error has occurred on this handle. On MUX_TOO_SMALL, writes only *len
 * and keeps the error intact for retry. data may be NULL when cap == 0.
 */
int32_t mux_layout_last_error(const mux_layout *layout, uint8_t *data,
                              size_t cap, size_t *len);

/*
 * Copies the fix ids taken in the last mutating operation into data[0..*len]
 * as *count records, each a 4-byte little-endian uint32_t byte length followed
 * by that many ASCII bytes. Returns MUX_OK with *count == 0 and *len == 0 when
 * no fixes were taken. On MUX_TOO_SMALL, writes only *len and leaves *count
 * untouched. data may be NULL when cap == 0.
 */
int32_t mux_layout_last_fixes(const mux_layout *layout, uint32_t *count,
                              uint8_t *data, size_t cap, size_t *len);

#ifdef __cplusplus
}
#endif

#endif
