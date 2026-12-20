//! Interactive tree choosers (`choose-tree`, `choose-buffer`, `choose-client`)
//! and `customize-mode`.
//!
//! [`Tree`] drives all four modes as a pure state machine matching tmux:
//! selection, scroll offset, expand and tag flags, sorting, searching,
//! filtering, preview layout, and pending prompts. It does no I/O and expands
//! no format strings. You pass pre-formatted [`ItemInput`] entries to
//! [`Tree::rebuild`], deliver keys via [`Tree::key`] and prompt answers via
//! [`Tree::answer_prompt`], carry out the returned [`KeyOutcome`], and render
//! rows from [`Tree::view`] or the allocation-free [`Tree::layout_metrics`]
//! and [`Tree::visible_line_ref`] accessors.
//!
//! Every name, label, text, filter, and command is raw bytes with no UTF-8
//! requirement. Every exported type is `Send` and `Sync`.

mod customize;
mod draw;
mod format_render;
mod keys;
mod limits;
mod sort;
mod state;
mod template;
mod users;

pub use draw::{
    ExpandMarker, PreviewScroll, Rect, TreeFix, TreeLayoutMetrics, TreeView, VisibleLineRef,
    VisibleRow,
};
pub use keys::MenuKeyCommands;
pub use limits::{
    COMMAND_BYTES_MAX, DEPTH_MAX, FILTER_BYTES_MAX, ITEM_NAME_BYTES_MAX, ITEM_TEXT_BYTES_MAX,
    ITEMS_MAX, SEARCH_BYTES_MAX, TreeError, WINDOW_SIZE_MAX,
};
pub use sort::{SortDirection, SortKeys, SortOrder};
pub use state::Tree;
pub use template::replace_template;
pub use users::{
    AfterCommands, Align, CallerRequest, ChooserKind, ClientDetachMode, ConfirmRequest,
    CustomizeEditorTarget, CustomizeEnvironment, CustomizeItem, CustomizeKeyField, CustomizeOption,
    CustomizeOptionKind, CustomizeRequest, CustomizeScope, CustomizeSection, CustomizeTarget,
    DEFAULT_KEY_FORMAT, DrawAsParent, ExpandState, InitialMark, ItemId, ItemInput, ItemPayload,
    KeyOutcome, PreviewMode, PreviewScrollDirection, PreviewView, PromptAccept, PromptKind,
    PromptRequest, RebuildOutcome, SearchDirection, ShortcutKeys, TagPolicy, TreeConfig, TreeItem,
    TreeScope, WINDOW_BUFFER_DEFAULT_COMMAND, WINDOW_BUFFER_DEFAULT_FORMAT,
    WINDOW_BUFFER_SORT_CYCLE, WINDOW_CLIENT_DEFAULT_COMMAND, WINDOW_CLIENT_DEFAULT_FORMAT,
    WINDOW_CLIENT_SORT_CYCLE, WINDOW_CUSTOMIZE_DEFAULT_FORMAT, WINDOW_CUSTOMIZE_PREVIEW_HEIGHT,
    WINDOW_TREE_DEFAULT_COMMAND, WINDOW_TREE_DEFAULT_FORMAT, WINDOW_TREE_SORT_CYCLE,
};

const _: () = {
    const fn assert_send_sync<T: Send + Sync + 'static>() {}
    assert_send_sync::<Tree>();
    assert_send_sync::<TreeConfig>();
    assert_send_sync::<TreeError>();
    assert_send_sync::<TreeView>();
    assert_send_sync::<TreeFix>();
    assert_send_sync::<PreviewScroll>();
    assert_send_sync::<PreviewScrollDirection>();
    assert_send_sync::<CustomizeTarget>();
    assert_send_sync::<VisibleRow>();
    assert_send_sync::<Rect>();
    assert_send_sync::<ItemInput>();
    assert_send_sync::<ItemId>();
    assert_send_sync::<ItemPayload>();
    assert_send_sync::<KeyOutcome>();
    assert_send_sync::<MenuKeyCommands>();
    assert_send_sync::<CallerRequest>();
    assert_send_sync::<CustomizeRequest>();
    assert_send_sync::<SortKeys>();
    assert_send_sync::<SortOrder>();
};
