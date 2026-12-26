use std::collections::BTreeMap;

use multiplexer_text::key::{self, KeyCode};

use crate::tree::customize::PendingCustomizePrompt;
use crate::tree::draw::{
    LineDrawInfo, PreviewRenderState, TreeFix, TreeLayoutMetrics, TreeView, VisibleLineRef,
    bound_offset, build_tree_view, clamp_offset, compute_preview_rects, compute_preview_scroll,
    compute_tree_height, write_preview_title_into,
};
use crate::tree::keys;
use crate::tree::limits::{
    COMMAND_BYTES_MAX, DEPTH_MAX, FILTER_BYTES_MAX, ITEM_NAME_BYTES_MAX, ITEM_TEXT_BYTES_MAX,
    ITEMS_MAX, SEARCH_BYTES_MAX, TreeError, WINDOW_SIZE_MAX, len_to_u32,
};
use crate::tree::sort::{SortDirection, SortKeys, SortOrder, compare_sort_keys};
use crate::tree::users::{
    Align, ChooserKind, CustomizeItem, CustomizeTarget, DrawAsParent, ExpandState, InitialMark,
    ItemId, ItemInput, ItemPayload, KeyOutcome, PreviewMode, PreviewScrollDirection, PreviewView,
    PromptAccept, PromptRequest, RebuildOutcome, SearchDirection, ShortcutKeys, TagPolicy,
    TreeConfig, TreeItem, TreeScope,
};

pub(crate) const MASK_FLAGS: u64 = 0x00ff_0000_0000_0000;

#[derive(Clone, Debug)]
pub(crate) struct Node {
    pub(crate) id: ItemId,
    pub(crate) parent: Option<u32>,
    pub(crate) original_index: u32,
    pub(crate) name: Vec<u8>,
    pub(crate) text: Option<Vec<u8>>,
    pub(crate) search_text: Vec<Vec<u8>>,
    pub(crate) tag_policy: TagPolicy,
    pub(crate) align: Align,
    pub(crate) draw_as_parent: DrawAsParent,
    pub(crate) custom_shortcut: Option<KeyCode>,
    pub(crate) sort_keys: SortKeys,
    pub(crate) payload: ItemPayload,
    pub(crate) expanded: bool,
    pub(crate) tagged: bool,
    pub(crate) children: Vec<u32>,
    pub(crate) line_index: Option<u32>,
}

#[derive(Clone, Debug)]
pub(crate) struct VisibleLine {
    pub(crate) node: u32,
    pub(crate) depth: u32,
    pub(crate) last: bool,
    pub(crate) flat: bool,
    pub(crate) shortcut_key: KeyCode,
    pub(crate) shortcut_bytes: Option<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PendingPrompt {
    Search,
    Filter,
    TreeCommand,
    TreeKillCurrent(ItemId),
    TreeKillTagged(Vec<ItemId>),
    CustomizeResetCurrent(ItemId),
    CustomizeResetTagged,
    CustomizeUnsetCurrent(ItemId),
    CustomizeUnsetTagged,
    CustomizeEdit(PendingCustomizePrompt),
}

/// State machine for tmux's tree choosers and `customize-mode`.
///
/// `Tree` owns the item hierarchy, visible line list, selection, scroll
/// offset, expand and tag flags, sort criteria, search and filter state,
/// preview state, help overlay flag, and pending prompts. It does no I/O,
/// expands no format strings, and executes no commands.
///
/// Drive it in four steps:
///
/// 1. Create a tree with [`Tree::try_new`].
/// 2. Supply formatted items with [`Tree::rebuild`]. If it returns
///    [`RebuildOutcome::FilterNoMatches`], call [`Tree::rebuild_unfiltered`]
///    with the unfiltered items so the chooser falls back to showing all rows.
/// 3. Feed keys via [`Tree::key`] (or [`Tree::key_from_menu`] from a context
///    menu), reply to prompts via [`Tree::answer_prompt`], and call
///    [`Tree::resize`] when the pane changes size.
/// 4. Render from [`Tree::view`], or without row allocation from
///    [`Tree::layout_metrics`] and [`Tree::visible_line_ref`].
///
/// # Example
///
/// ```
/// use multiplexer_modes::tree::{
///     ChooserKind, DrawAsParent, InitialMark, ItemId, ItemInput, ItemPayload,
///     KeyOutcome, PreviewMode, PreviewView, PromptAccept, RebuildOutcome,
///     ShortcutKeys, SortDirection, SortKeys, TagPolicy, Tree, TreeConfig,
/// };
/// use multiplexer_text::key::{KeyCode, KeyParse};
///
/// # fn key(name: &[u8]) -> KeyCode {
/// #     let KeyParse::Key(code) = KeyCode::parse(name) else {
/// #         unreachable!()
/// #     };
/// #     code
/// # }
/// # fn buf(id: u64, name: &[u8], order: u32) -> ItemInput {
/// #     ItemInput {
/// #         id: ItemId::new(id),
/// #         parent: None,
/// #         name: name.to_vec(),
/// #         text: Some(b"sample".to_vec()),
/// #         search_text: vec![name.to_vec()],
/// #         tag_policy: TagPolicy::Allowed,
/// #         initial_expanded: None,
/// #         align: None,
/// #         draw_as_parent: DrawAsParent::SelfItem,
/// #         shortcut: None,
/// #         sort_keys: SortKeys::Buffer {
/// #             order,
/// #             size: 6,
/// #             name: name.to_vec(),
/// #         },
/// #         payload: ItemPayload::Buffer { name: name.to_vec() },
/// #     }
/// # }
/// let mut tree = Tree::try_new(TreeConfig {
///     kind: ChooserKind::Buffer,
///     command: None,
///     sort_order: None,
///     sort_direction: SortDirection::Normal,
///     filter: None,
///     preview: PreviewMode::Off,
///     preview_view: PreviewView::Preview,
///     shortcut_keys: ShortcutKeys::Default,
///     auto_accept_prompts: PromptAccept::Ask,
///     customize_target: None,
///     width: 40,
///     height: 10,
/// })?;
/// assert_eq!(
///     tree.rebuild(
///         vec![buf(1, b"buf0", 2), buf(2, b"buf1", 1)],
///         Some(InitialMark::First),
///     )?,
///     RebuildOutcome::Ready,
/// );
/// assert_eq!(tree.view(40, 10).rows[0].rendered, b"(0) buf0: sample");
/// assert_eq!(tree.key(key(b"Down")), KeyOutcome::Changed);
/// assert_eq!(
///     tree.key(key(b"Enter")),
///     KeyOutcome::Chosen {
///         id: ItemId::new(2),
///         target: b"buf1".to_vec(),
///         command: b"paste-buffer -p -b 'buf1'".to_vec(),
///     },
/// );
/// # Ok::<(), multiplexer_modes::tree::TreeError>(())
/// ```
#[derive(Clone, Debug)]
pub struct Tree {
    pub(crate) kind: ChooserKind,
    pub(crate) command: Vec<u8>,
    pub(crate) sort_order: Option<SortOrder>,
    pub(crate) sort_direction: SortDirection,
    pub(crate) filter: Option<Vec<u8>>,
    pub(crate) no_matches: bool,
    pub(crate) search: Option<Vec<u8>>,
    pub(crate) search_dir: SearchDirection,
    pub(crate) search_icase: bool,
    pub(crate) preview: PreviewMode,
    pub(crate) preview_view: PreviewView,
    pub(crate) preview_offset: i32,
    pub(crate) shortcut_keys: ShortcutKeys,
    pub(crate) auto_accept: PromptAccept,
    pub(crate) customize_target: Option<CustomizeTarget>,
    pub(crate) help_visible: bool,
    pub(crate) hide_global: bool,
    pub(crate) hide_default: bool,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) tree_height: u32,
    pub(crate) layout_fix: Option<TreeFix>,
    pub(crate) current: u32,
    pub(crate) offset: u32,
    pub(crate) initialized: bool,
    pub(crate) tree_start: Option<(ItemId, ItemId, ItemId)>,
    pub(crate) nodes: Vec<Node>,
    pub(crate) roots: Vec<u32>,
    pub(crate) lines: Vec<VisibleLine>,
    pub(crate) all_order: Vec<u32>,
    pub(crate) pending_prompt: Option<(PendingPrompt, PromptRequest)>,
}

impl Tree {
    /// Creates an empty chooser state from `config`.
    ///
    /// When `config.command` or `config.sort_order` is `None`, fills in the
    /// default for `config.kind`.
    ///
    /// # Errors
    ///
    /// Returns [`TreeError::WindowSizeTooLarge`],
    /// [`TreeError::TargetNameTooLong`], [`TreeError::FilterTooLong`], or
    /// [`TreeError::CommandTooLong`] when a configured value exceeds its
    /// limit.
    pub fn try_new(config: TreeConfig) -> Result<Self, TreeError> {
        validate_window_size(config.width, config.height)?;
        if let Some(target) = &config.customize_target {
            validate_target_name(&target.session_name)?;
        }
        if let Some(filter) = &config.filter {
            let bytes = len_to_u32(filter.len());
            if bytes > FILTER_BYTES_MAX {
                return Err(TreeError::FilterTooLong {
                    bytes,
                    max: FILTER_BYTES_MAX,
                });
            }
        }
        let command = match config.command {
            Some(cmd) => {
                let bytes = len_to_u32(cmd.len());
                if bytes > COMMAND_BYTES_MAX {
                    return Err(TreeError::CommandTooLong {
                        bytes,
                        max: COMMAND_BYTES_MAX,
                    });
                }
                cmd
            }
            None => config
                .kind
                .default_command()
                .map(<[u8]>::to_vec)
                .unwrap_or_default(),
        };
        let sort_order = config
            .sort_order
            .or_else(|| config.kind.default_sort_order());
        Ok(Self {
            kind: config.kind,
            command,
            sort_order,
            sort_direction: config.sort_direction,
            filter: config.filter,
            no_matches: false,
            search: None,
            search_dir: SearchDirection::Forward,
            search_icase: false,
            preview: config.preview,
            preview_view: config.preview_view,
            preview_offset: 0,
            shortcut_keys: config.shortcut_keys,
            auto_accept: config.auto_accept_prompts,
            customize_target: config.customize_target,
            help_visible: false,
            hide_global: false,
            hide_default: false,
            width: config.width,
            height: config.height,
            tree_height: config.height,
            layout_fix: None,
            current: 0,
            offset: 0,
            initialized: false,
            tree_start: None,
            nodes: Vec::new(),
            roots: Vec::new(),
            lines: Vec::new(),
            all_order: Vec::new(),
            pending_prompt: None,
        })
    }

    /// Replaces the tree items, preserving expand and tag flags by [`ItemId`].
    ///
    /// When `items` is empty and a filter is active, keeps existing items,
    /// sets [`Tree::filter_no_matches`], and returns
    /// [`RebuildOutcome::FilterNoMatches`]. Call [`Tree::rebuild_unfiltered`]
    /// with the unfiltered list to match tmux's fallback behavior.
    ///
    /// Applies `mark` only on the first successful rebuild; later rebuilds
    /// keep the previously selected [`ItemId`] (or clamp if it disappeared),
    /// while still updating stored [`InitialMark::TreeStart`] ids if given.
    /// Siblings are sorted by the active [`SortOrder`], and tags under
    /// collapsed ancestors are cleared.
    ///
    /// # Errors
    ///
    /// Returns [`TreeError`] if item count, depth, cycles, duplicate ids,
    /// missing parents, or name/text byte limits fail validation. On error,
    /// the previous items and selection stay unchanged.
    pub fn rebuild(
        &mut self,
        items: Vec<ItemInput>,
        mark: Option<InitialMark>,
    ) -> Result<RebuildOutcome, TreeError> {
        if items.is_empty() && self.filter.is_some() {
            self.no_matches = true;
            return Ok(RebuildOutcome::FilterNoMatches);
        }
        self.no_matches = false;
        self.install_items(items, mark)?;
        Ok(RebuildOutcome::Ready)
    }

    /// Replaces the tree items with an unfiltered fallback list.
    ///
    /// Sets [`Tree::filter_no_matches`] to `self.filter().is_some()` so the
    /// preview title reports `(filter: no matches)` while showing all items.
    ///
    /// # Errors
    ///
    /// Fails with the same item validation [`TreeError`] variants as
    /// [`Tree::rebuild`], leaving previous items and selection unchanged.
    pub fn rebuild_unfiltered(
        &mut self,
        items: Vec<ItemInput>,
        mark: Option<InitialMark>,
    ) -> Result<(), TreeError> {
        self.no_matches = self.filter.is_some();
        self.install_items(items, mark)
    }

    /// Updates the pane dimensions in cells and recomputes layout.
    ///
    /// # Errors
    ///
    /// Returns [`TreeError::WindowSizeTooLarge`] and leaves dimensions
    /// unchanged if `width` or `height` exceeds [`WINDOW_SIZE_MAX`].
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), TreeError> {
        validate_window_size(width, height)?;
        self.width = width;
        self.height = height;
        self.recompute_layout();
        Ok(())
    }

    /// Processes a key press and returns what changed or what you must do.
    ///
    /// Returns [`KeyOutcome::Closed`] immediately if no lines are visible.
    /// While [`Tree::help_visible`] is true, ignores focus and mouse keys and
    /// dismisses help on any other key. Otherwise checks row shortcuts first,
    /// then shared navigation and tree keys, then mode-specific keys.
    pub fn key(&mut self, key: KeyCode) -> KeyOutcome {
        keys::handle_key(self, key)
    }

    /// Processes a key that comes with no client key event: a choice from a
    /// context menu, or a key sent by `send-keys` without `-K`.
    ///
    /// Matches tmux, which passes no mouse event for these: unlike
    /// [`Tree::key`], `t` toggles the current item's tag without advancing
    /// selection downward.
    pub fn key_from_menu(&mut self, key: KeyCode) -> KeyOutcome {
        keys::handle_menu_key(self, key)
    }

    /// Predicts the commands and auto-accepted kills `key` on `line` would
    /// trigger from a context menu, without mutating the tree.
    ///
    /// Returns an empty [`MenuKeyCommands`] if the tree is empty, help is
    /// visible, or `line` is out of range.
    ///
    /// [`MenuKeyCommands`]: crate::tree::MenuKeyCommands
    pub fn preview_menu_commands(&self, line: u32, key: KeyCode) -> keys::MenuKeyCommands {
        keys::preview_menu_commands(self, line, key)
    }

    /// Moves selection to visible line index `line` without scrolling.
    ///
    /// Resets `preview_offset` to `0` and returns [`KeyOutcome::Changed`], or
    /// [`KeyOutcome::Unchanged`] if `line` is out of range or already
    /// selected. Call [`Tree::check_selected`] afterward if you also want the
    /// scroll offset clamped to reveal `line`.
    pub fn select_line(&mut self, line: u32) -> KeyOutcome {
        if line >= self.line_count() || line == self.current {
            return KeyOutcome::Unchanged;
        }
        self.current = line;
        self.preview_offset = 0;
        KeyOutcome::Changed
    }

    /// Sets the selected visible line before dispatching a context-menu key.
    ///
    /// Ignores out-of-range indices and leaves `offset` and `preview_offset`
    /// untouched.
    pub fn select_line_from_menu(&mut self, line: u32) {
        if line < self.line_count() {
            self.current = line;
        }
    }

    /// Expands the selected item if collapsed and rebuilds visible lines.
    pub fn expand_current(&mut self) {
        let Ok(cur) = usize::try_from(self.current) else {
            return;
        };
        let Some(line) = self.lines.get(cur) else {
            return;
        };
        let Ok(node_idx) = usize::try_from(line.node) else {
            return;
        };
        let Some(node) = self.nodes.get_mut(node_idx) else {
            return;
        };
        if !node.expanded {
            node.expanded = true;
            let target_id = node.id;
            self.rebuild_lines_preserving(Some(target_id));
        }
    }

    /// Selects the visible line for `id`, clamping scroll offset.
    ///
    /// Resets `preview_offset` to `0` if selection moved and returns `true`.
    /// Returns `false` if `id` is absent or hidden under a collapsed parent.
    pub fn select_item(&mut self, id: ItemId) -> bool {
        let prev = self.current();
        if self.select_id(id) {
            if self.current() != prev {
                self.preview_offset = 0;
            }
            return true;
        }
        false
    }

    /// Shifts the horizontal `choose-tree` preview strip by one slot and
    /// clamps the offset.
    ///
    /// Returns [`KeyOutcome::Unchanged`] when empty or when the chooser kind
    /// is not [`ChooserKind::Tree`].
    pub fn scroll_preview(&mut self, direction: PreviewScrollDirection) -> KeyOutcome {
        if self.lines.is_empty() || !matches!(self.kind, ChooserKind::Tree(_)) {
            return KeyOutcome::Unchanged;
        }
        match direction {
            PreviewScrollDirection::Left => {
                self.preview_offset = self.preview_offset.saturating_sub(1);
            }
            PreviewScrollDirection::Right => {
                self.preview_offset = self.preview_offset.saturating_add(1);
            }
        }
        self.clamp_preview_offset();
        KeyOutcome::Changed
    }

    /// Runs the `Enter` action for the currently selected line.
    ///
    /// Returns [`KeyOutcome::Closed`] when no lines are visible.
    pub fn activate_current(&mut self) -> KeyOutcome {
        keys::activate_current(self)
    }

    /// Delivers the user's reply (`Some`) or cancellation (`None`) to the
    /// pending prompt.
    ///
    /// Consumes the pending prompt from a prior [`KeyOutcome::Prompt`] or
    /// [`KeyOutcome::Confirm`], or returns `Ok(KeyOutcome::Unchanged)` if none
    /// is pending. Confirmations accept only `Some(b"y")` or `Some(b"Y")`.
    ///
    /// # Errors
    ///
    /// Returns [`TreeError::SearchTooLong`], [`TreeError::FilterTooLong`], or
    /// [`TreeError::CommandTooLong`] when the reply or expanded command
    /// exceeds its limit. The pending prompt is cleared even on error, while
    /// prior search, filter, and tree items stay intact.
    pub fn answer_prompt(&mut self, input: Option<&[u8]>) -> Result<KeyOutcome, TreeError> {
        keys::answer_prompt(self, input)
    }

    /// Renders visible rows and preview layout for a pane of `width` by
    /// `height` cells.
    ///
    /// Allocates plain-text rows with tmux style tags stripped and does not
    /// mutate stored dimensions. For styled rendering without row allocation,
    /// use [`Tree::layout_metrics`] and [`Tree::visible_line_ref`].
    pub fn view(&self, width: u32, height: u32) -> TreeView {
        let mut draw_lines = Vec::with_capacity(self.lines.len());
        for (line_idx, line) in self.lines.iter().enumerate() {
            let node = &self.nodes[line.node as usize];
            let (parent_last, parent_name) = match node.parent {
                Some(parent_idx) => {
                    let parent = &self.nodes[parent_idx as usize];
                    let p_last = parent
                        .line_index
                        .and_then(|li| self.lines.get(li as usize))
                        .is_some_and(|pl| pl.last);
                    (p_last, Some(parent.name.as_slice()))
                }
                None => (false, None),
            };
            draw_lines.push(LineDrawInfo {
                id: node.id,
                line_index: len_to_u32(line_idx),
                depth: line.depth,
                last: line.last,
                flat: line.flat,
                parent_last,
                has_children: !node.children.is_empty(),
                expanded: node.expanded,
                tagged: node.tagged,
                align: node.align,
                draw_as_parent: node.draw_as_parent,
                parent_name,
                shortcut: line.shortcut_bytes.as_deref(),
                name: &node.name,
                text: node.text.as_deref(),
            });
        }
        let state = PreviewRenderState {
            kind: self.kind,
            preview: self.preview,
            preview_view: self.preview_view,
            preview_offset: self.preview_offset,
            preview_children: self.current_preview_children(),
            sort_order: self.sort_order,
            sort_direction: self.sort_direction,
            has_filter: self.filter.is_some(),
            no_matches: self.no_matches,
            help_visible: self.help_visible,
            current: self.current,
            offset: self.offset,
            tree_height: self.tree_height,
            lines: &draw_lines,
        };
        build_tree_view(width, height, &state)
    }

    /// Updates the target session, window, and pane labels shown in
    /// `customize-mode` prompt labels.
    ///
    /// # Errors
    ///
    /// Returns [`TreeError::TargetNameTooLong`] and leaves the previous target
    /// unchanged if `session_name` exceeds [`ITEM_NAME_BYTES_MAX`] bytes.
    pub fn set_customize_target(
        &mut self,
        target: Option<CustomizeTarget>,
    ) -> Result<(), TreeError> {
        if let Some(target) = &target {
            validate_target_name(&target.session_name)?;
        }
        self.customize_target = target;
        Ok(())
    }

    pub const fn kind(&self) -> ChooserKind {
        self.kind
    }

    /// Returns the [`ItemId`] of the selected line, or `None` when empty.
    pub fn current(&self) -> Option<ItemId> {
        self.lines
            .get(self.current as usize)
            .map(|line| self.nodes[line.node as usize].id)
    }

    /// Returns the 0-based visible line index of the selection, or `None` when
    /// empty.
    pub fn current_line(&self) -> Option<u32> {
        (!self.lines.is_empty()).then_some(self.current)
    }

    /// Returns the number of currently visible lines (excluding collapsed
    /// descendants).
    pub fn line_count(&self) -> u32 {
        len_to_u32(self.lines.len())
    }

    /// Returns the 0-based index of the first visible line in the viewport.
    pub const fn offset(&self) -> u32 {
        self.offset
    }

    pub const fn width(&self) -> u32 {
        self.width
    }

    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Returns the rows reserved for the item list at the current pane height.
    pub const fn tree_height(&self) -> u32 {
        self.tree_height
    }

    /// Returns `true` if `id` exists anywhere in the tree, visible or
    /// collapsed.
    pub fn contains_item(&self, id: ItemId) -> bool {
        self.nodes.iter().any(|node| node.id == id)
    }

    /// Returns the layout fix applied at the current pane size, if any.
    pub const fn layout_fix(&self) -> Option<TreeFix> {
        self.layout_fix
    }

    pub const fn sort_order(&self) -> Option<SortOrder> {
        self.sort_order
    }

    pub const fn sort_direction(&self) -> SortDirection {
        self.sort_direction
    }

    pub fn filter(&self) -> Option<&[u8]> {
        self.filter.as_deref()
    }

    /// Returns `true` when the active filter matched nothing and a fallback
    /// list is shown.
    pub const fn filter_no_matches(&self) -> bool {
        self.no_matches
    }

    pub fn search(&self) -> Option<&[u8]> {
        self.search.as_deref()
    }

    pub const fn search_direction(&self) -> SearchDirection {
        self.search_dir
    }

    /// Returns `true` if the active search matches ASCII case-insensitively
    /// (smart-case when the query has no ASCII uppercase bytes).
    pub const fn search_icase(&self) -> bool {
        self.search_icase
    }

    /// Computes list, alignment, and preview geometry for `width` by `height`
    /// cells without allocating.
    pub fn layout_metrics(&self, width: u32, height: u32) -> TreeLayoutMetrics {
        let line_count = len_to_u32(self.lines.len());
        let (tree_height, fix) = compute_tree_height(self.kind, self.preview, height, line_count);
        let offset = if tree_height == self.tree_height {
            bound_offset(line_count, tree_height, self.offset)
        } else {
            clamp_offset(line_count, tree_height, self.current, self.offset)
        };
        let mut key_column_width = 0u32;
        let mut align_widths = [0u32; DEPTH_MAX as usize + 1];
        if self.lines.is_empty() || width == 0 || tree_height == 0 {
            return TreeLayoutMetrics {
                width,
                height,
                tree_height,
                offset,
                row_start: offset,
                row_end: offset,
                key_column_width,
                align_widths,
                preview_box: None,
                preview_inner: None,
                preview_scroll: None,
                fix,
            };
        }
        for line in &self.lines {
            if let Some(shortcut) = &line.shortcut_bytes {
                let candidate = len_to_u32(shortcut.len()).saturating_add(3);
                if candidate > key_column_width {
                    key_column_width = candidate;
                }
            }
            let node = &self.nodes[line.node as usize];
            if node.align != Align::None {
                let depth = (line.depth as usize).min(DEPTH_MAX as usize);
                let name_len = len_to_u32(node.name.len());
                if name_len > align_widths[depth] {
                    align_widths[depth] = name_len;
                }
            }
        }
        let row_end = line_count.min(offset.saturating_add(tree_height));
        let (preview_box, preview_inner) =
            compute_preview_rects(width, height, tree_height, self.preview);
        let preview_scroll = preview_inner.and_then(|inner| {
            if self.preview_view != PreviewView::Preview {
                return None;
            }
            let (total, active) = self.current_preview_children()?;
            compute_preview_scroll(inner.width, total, active, self.preview_offset)
        });
        TreeLayoutMetrics {
            width,
            height,
            tree_height,
            offset,
            row_start: offset,
            row_end,
            key_column_width,
            align_widths,
            preview_box,
            preview_inner,
            preview_scroll,
            fix,
        }
    }

    /// Returns borrowed display data for visible line `line_index`, or `None`
    /// if out of range.
    pub fn visible_line_ref(&self, line_index: u32) -> Option<VisibleLineRef<'_>> {
        let line = self.lines.get(line_index as usize)?;
        let node = &self.nodes[line.node as usize];
        let (parent_last, parent_name) = match node.parent {
            Some(parent_idx) => {
                let parent = &self.nodes[parent_idx as usize];
                let p_last = parent
                    .line_index
                    .and_then(|li| self.lines.get(li as usize))
                    .is_some_and(|pl| pl.last);
                (p_last, Some(parent.name.as_slice()))
            }
            None => (false, None),
        };
        Some(VisibleLineRef {
            id: node.id,
            line_index,
            depth: line.depth,
            last: line.last,
            flat: line.flat,
            parent_last,
            has_children: !node.children.is_empty(),
            expanded: node.expanded,
            tagged: node.tagged,
            align: node.align,
            draw_as_parent: node.draw_as_parent,
            parent_name,
            shortcut: line.shortcut_bytes.as_deref(),
            name: &node.name,
            text: node.text.as_deref(),
            payload: &node.payload,
            is_current: line_index == self.current,
        })
    }

    /// Returns the item whose preview should be drawn for the current line.
    ///
    /// Follows [`DrawAsParent::Parent`] to the parent node when set, as used
    /// by `customize-mode` key-binding sub-fields.
    pub fn current_preview_item(&self) -> Option<(ItemId, &[u8], &ItemPayload)> {
        let line = self.lines.get(self.current as usize)?;
        let mut node = &self.nodes[line.node as usize];
        if node.draw_as_parent == DrawAsParent::Parent
            && let Some(parent_idx) = node.parent
        {
            node = &self.nodes[parent_idx as usize];
        }
        Some((node.id, node.name.as_slice(), &node.payload))
    }

    /// Writes the preview box title for a pane of `width` cells into `out`,
    /// clearing `out` first.
    ///
    /// Returns `false` (leaving `out` empty) when there is no current item,
    /// `width <= 2`, or the formatted title exceeds `width - 2` bytes. Reuses
    /// `out`'s existing capacity.
    pub fn write_preview_title(&self, width: u32, out: &mut Vec<u8>) -> bool {
        let Some((_, name, _)) = self.current_preview_item() else {
            out.clear();
            return false;
        };
        write_preview_title_into(
            name,
            width,
            self.kind,
            self.sort_order,
            self.sort_direction,
            self.preview_view,
            self.filter.is_some(),
            self.no_matches,
            out,
        )
    }

    pub const fn preview(&self) -> PreviewMode {
        self.preview
    }

    pub const fn preview_view(&self) -> PreviewView {
        self.preview_view
    }

    /// Returns the horizontal scroll delta applied to the `choose-tree`
    /// preview strip.
    pub const fn preview_offset(&self) -> i32 {
        self.preview_offset
    }

    /// Returns `true` while the `F1` / `C-h` help overlay is shown.
    pub const fn help_visible(&self) -> bool {
        self.help_visible
    }

    /// Returns `true` when `H` has toggled hiding global options in
    /// `customize-mode`.
    pub const fn hide_global(&self) -> bool {
        self.hide_global
    }

    /// Returns `true` when `C` has toggled hiding default options in
    /// `customize-mode`.
    pub const fn hide_default(&self) -> bool {
        self.hide_default
    }

    /// Returns the number of tagged visible lines.
    pub fn tagged_count(&self) -> u32 {
        let mut count = 0u32;
        for line in &self.lines {
            if self.nodes[line.node as usize].tagged {
                count = count.saturating_add(1);
            }
        }
        count
    }

    /// Returns the [`ItemId`] of every tagged visible line, in visible order.
    pub fn tagged_ids(&self) -> Vec<ItemId> {
        let mut ids = Vec::new();
        for line in &self.lines {
            let node = &self.nodes[line.node as usize];
            if node.tagged {
                ids.push(node.id);
            }
        }
        ids
    }

    pub fn is_expanded(&self, id: ItemId) -> bool {
        self.nodes
            .iter()
            .find(|node| node.id == id)
            .is_some_and(|node| node.expanded)
    }

    pub fn is_tagged(&self, id: ItemId) -> bool {
        self.nodes
            .iter()
            .find(|node| node.id == id)
            .is_some_and(|node| node.tagged)
    }

    /// Returns the prompt waiting for [`Tree::answer_prompt`], if any.
    pub fn pending_prompt(&self) -> Option<&PromptRequest> {
        self.pending_prompt.as_ref().map(|(_, req)| req)
    }

    fn install_items(
        &mut self,
        items: Vec<ItemInput>,
        mark: Option<InitialMark>,
    ) -> Result<(), TreeError> {
        let count = len_to_u32(items.len());
        if count > ITEMS_MAX {
            return Err(TreeError::TooManyItems {
                count,
                max: ITEMS_MAX,
            });
        }
        let saved_current = self.current();
        let saved_flags: BTreeMap<ItemId, (bool, bool)> = self
            .nodes
            .iter()
            .map(|node| (node.id, (node.expanded, node.tagged)))
            .collect();
        let (mut nodes, roots) = build_validated_nodes(self.kind, self.initialized, items)?;
        apply_saved_flags(&mut nodes, &roots, &saved_flags);
        self.nodes = nodes;
        self.roots = roots;
        self.resort_all();
        self.rebuild_lines();
        let target_id = self.resolve_mark(mark, saved_current);
        self.initialized = true;
        self.recompute_layout();
        self.select_target_or_clamp(target_id);
        self.clamp_preview_offset();
        Ok(())
    }

    fn resolve_mark(
        &mut self,
        mark: Option<InitialMark>,
        saved_current: Option<ItemId>,
    ) -> Option<ItemId> {
        if let Some(InitialMark::TreeStart {
            session,
            window,
            pane,
            ..
        }) = mark
        {
            self.tree_start = Some((session, window, pane));
        }
        if self.initialized {
            return saved_current;
        }
        match mark {
            Some(InitialMark::TreeStart {
                session,
                window,
                pane,
                window_pane_count,
            }) => match self.kind {
                ChooserKind::Tree(TreeScope::Sessions) => Some(session),
                ChooserKind::Tree(TreeScope::Windows) => Some(window),
                ChooserKind::Tree(TreeScope::Panes) => {
                    if window_pane_count == 1 {
                        Some(window)
                    } else {
                        Some(pane)
                    }
                }
                ChooserKind::Buffer | ChooserKind::Client | ChooserKind::Customize => self
                    .lines
                    .first()
                    .map(|line| self.nodes[line.node as usize].id),
            },
            Some(InitialMark::Item(id)) => Some(id),
            Some(InitialMark::First) | None => self
                .lines
                .first()
                .map(|line| self.nodes[line.node as usize].id),
        }
    }

    pub(crate) fn resort_and_rebuild_preserving(&mut self, target_id: Option<ItemId>) {
        self.clear_tags_under_collapsed();
        self.resort_all();
        self.rebuild_lines();
        self.recompute_layout();
        self.select_target_or_clamp(target_id);
        self.clamp_preview_offset();
    }

    pub(crate) fn rebuild_lines_preserving(&mut self, target_id: Option<ItemId>) {
        self.clear_tags_under_collapsed();
        self.rebuild_lines();
        self.recompute_layout();
        self.select_target_or_clamp(target_id);
        self.clamp_preview_offset();
    }

    pub(crate) fn recompute_layout(&mut self) {
        let line_count = len_to_u32(self.lines.len());
        let (tree_height, layout_fix) =
            compute_tree_height(self.kind, self.preview, self.height, line_count);
        self.tree_height = tree_height;
        self.layout_fix = layout_fix;
        self.check_selected();
        self.clamp_preview_offset();
    }

    pub(crate) fn current_preview_children(&self) -> Option<(u32, u32)> {
        let line = self.lines.get(self.current as usize)?;
        match &self.nodes[line.node as usize].payload {
            ItemPayload::Tree(TreeItem::Session {
                window_count,
                active_window,
                ..
            }) => Some((*window_count, *active_window)),
            ItemPayload::Tree(TreeItem::Window {
                pane_count,
                active_pane,
                ..
            }) => Some((*pane_count, *active_pane)),
            ItemPayload::Tree(TreeItem::Pane { .. })
            | ItemPayload::Buffer { .. }
            | ItemPayload::Client { .. }
            | ItemPayload::Customize(_) => None,
        }
    }

    pub(crate) fn clamp_preview_offset(&mut self) {
        if !matches!(self.kind, ChooserKind::Tree(_))
            || self.preview == PreviewMode::Off
            || self.preview_view != PreviewView::Preview
        {
            return;
        }
        let preview_height = self.height.saturating_sub(self.tree_height);
        if self.height <= 4 || self.tree_height < 2 || preview_height <= 4 || self.width <= 4 {
            return;
        }
        let Some((total, active)) = self.current_preview_children() else {
            return;
        };
        if let Some(scroll) =
            compute_preview_scroll(self.width - 4, total, active, self.preview_offset)
        {
            self.preview_offset = scroll.offset;
        }
    }

    /// Clamps [`Tree::offset`] so the current line lies inside the list
    /// viewport.
    pub fn check_selected(&mut self) {
        let line_count = len_to_u32(self.lines.len());
        self.offset = clamp_offset(line_count, self.tree_height, self.current, self.offset);
    }

    pub(crate) fn select_id(&mut self, id: ItemId) -> bool {
        if let Some(pos) = self
            .lines
            .iter()
            .position(|line| self.nodes[line.node as usize].id == id)
        {
            self.current = len_to_u32(pos);
            self.check_selected();
            return true;
        }
        let line_count = len_to_u32(self.lines.len());
        if self.current >= line_count && line_count > 0 {
            self.current = line_count - 1;
            self.check_selected();
        }
        false
    }

    fn select_target_or_clamp(&mut self, target_id: Option<ItemId>) {
        if let Some(id) = target_id {
            let _ = self.select_id(id);
            return;
        }
        let line_count = len_to_u32(self.lines.len());
        if line_count == 0 {
            self.current = 0;
            self.offset = 0;
        } else if self.current >= line_count {
            self.current = line_count - 1;
            self.check_selected();
        }
    }

    fn resort_all(&mut self) {
        if self.kind.sort_cycle().is_empty() {
            return;
        }
        let Some(order) = self.sort_order else {
            return;
        };
        let direction = self.sort_direction;
        let nodes = &self.nodes;
        sort_list(&mut self.roots, nodes, order, direction);
        let mut child_lists: Vec<Vec<u32>> = self
            .nodes
            .iter_mut()
            .map(|node| std::mem::take(&mut node.children))
            .collect();
        for list in &mut child_lists {
            sort_list(list, &self.nodes, order, direction);
        }
        for (node, list) in self.nodes.iter_mut().zip(child_lists) {
            node.children = list;
        }
    }

    fn clear_tags_under_collapsed(&mut self) {
        let mut stack: Vec<(u32, bool)> = Vec::with_capacity(self.nodes.len());
        for &root in self.roots.iter().rev() {
            stack.push((root, true));
        }
        while let Some((idx, parent_expanded)) = stack.pop() {
            let node = &mut self.nodes[idx as usize];
            if !parent_expanded {
                node.tagged = false;
            }
            let child_parent_expanded = node.expanded;
            for &child in node.children.iter().rev() {
                stack.push((child, child_parent_expanded));
            }
        }
    }

    pub(crate) fn clear_descendant_tags(&mut self, root_idx: u32) {
        let mut stack = self.nodes[root_idx as usize].children.clone();
        while let Some(idx) = stack.pop() {
            let node = &mut self.nodes[idx as usize];
            node.tagged = false;
            stack.extend_from_slice(&node.children);
        }
    }

    pub(crate) fn rebuild_lines(&mut self) {
        for node in &mut self.nodes {
            node.line_index = None;
        }
        self.lines.clear();
        self.all_order.clear();
        self.build_all_order();
        self.build_visible_lines();
    }

    fn build_all_order(&mut self) {
        let mut stack = Vec::with_capacity(self.nodes.len());
        for &root in self.roots.iter().rev() {
            stack.push(root);
        }
        while let Some(idx) = stack.pop() {
            self.all_order.push(idx);
            for &child in self.nodes[idx as usize].children.iter().rev() {
                stack.push(child);
            }
        }
    }

    fn build_visible_lines(&mut self) {
        let root_flat = self
            .roots
            .iter()
            .all(|&idx| self.nodes[idx as usize].children.is_empty());
        let mut stack: Vec<(u32, u32, bool, bool)> = Vec::with_capacity(self.nodes.len());
        push_sibling_frames(&self.roots, 0, root_flat, &mut stack);
        while let Some((idx, depth, last, flat)) = stack.pop() {
            let line_index = len_to_u32(self.lines.len());
            self.nodes[idx as usize].line_index = Some(line_index);
            let shortcut_key = self.shortcut_for(idx, line_index);
            let shortcut_bytes = format_shortcut_key(shortcut_key);
            self.lines.push(VisibleLine {
                node: idx,
                depth,
                last,
                flat,
                shortcut_key,
                shortcut_bytes,
            });
            let node = &self.nodes[idx as usize];
            if node.expanded && !node.children.is_empty() {
                let child_flat = node
                    .children
                    .iter()
                    .all(|&c| self.nodes[c as usize].children.is_empty());
                push_sibling_frames(&node.children, depth + 1, child_flat, &mut stack);
            }
        }
    }

    fn shortcut_for(&self, node_idx: u32, line_index: u32) -> KeyCode {
        if let Some(custom) = self.nodes[node_idx as usize].custom_shortcut {
            if custom == KeyCode::UNKNOWN || custom == KeyCode::NONE {
                return KeyCode::NONE;
            }
            return KeyCode::from_raw(custom.raw() & !MASK_FLAGS);
        }
        match self.shortcut_keys {
            ShortcutKeys::None => KeyCode::NONE,
            ShortcutKeys::Default => {
                if line_index < 10 {
                    KeyCode::from_raw(u64::from(b'0') + u64::from(line_index))
                } else if line_index < 36 {
                    KeyCode::from_raw(key::META | (u64::from(b'a') + u64::from(line_index - 10)))
                } else {
                    KeyCode::NONE
                }
            }
        }
    }
}

fn validate_window_size(width: u32, height: u32) -> Result<(), TreeError> {
    if width > WINDOW_SIZE_MAX || height > WINDOW_SIZE_MAX {
        return Err(TreeError::WindowSizeTooLarge {
            width,
            height,
            max: WINDOW_SIZE_MAX,
        });
    }
    Ok(())
}

fn validate_target_name(name: &[u8]) -> Result<(), TreeError> {
    let bytes = len_to_u32(name.len());
    if bytes > ITEM_NAME_BYTES_MAX {
        return Err(TreeError::TargetNameTooLong {
            bytes,
            max: ITEM_NAME_BYTES_MAX,
        });
    }
    Ok(())
}

fn build_validated_nodes(
    kind: ChooserKind,
    initialized: bool,
    items: Vec<ItemInput>,
) -> Result<(Vec<Node>, Vec<u32>), TreeError> {
    let id_to_index = index_and_validate_items(&items)?;
    let parents = resolve_parents(&items, &id_to_index)?;
    validate_depths_and_cycles(&items, &parents)?;
    let mut nodes = Vec::with_capacity(items.len());
    let mut roots = Vec::new();
    for (idx, (item, parent)) in items.into_iter().zip(parents).enumerate() {
        let idx_u32 = len_to_u32(idx);
        let expanded = default_expanded(kind, initialized, item.initial_expanded, &item.payload);
        let align = item.align.unwrap_or_else(|| default_align(&item.payload));
        if parent.is_none() {
            roots.push(idx_u32);
        }
        nodes.push(Node {
            id: item.id,
            parent,
            original_index: idx_u32,
            name: item.name,
            text: item.text,
            search_text: item.search_text,
            tag_policy: item.tag_policy,
            align,
            draw_as_parent: item.draw_as_parent,
            custom_shortcut: item.shortcut,
            sort_keys: item.sort_keys,
            payload: item.payload,
            expanded,
            tagged: false,
            children: Vec::new(),
            line_index: None,
        });
    }
    for idx in 0..nodes.len() {
        if let Some(parent_idx) = nodes[idx].parent {
            nodes[parent_idx as usize].children.push(len_to_u32(idx));
        }
    }
    Ok((nodes, roots))
}

fn index_and_validate_items(items: &[ItemInput]) -> Result<BTreeMap<ItemId, u32>, TreeError> {
    let mut id_to_index = BTreeMap::new();
    for (idx, item) in items.iter().enumerate() {
        let idx_u32 = len_to_u32(idx);
        if id_to_index.insert(item.id, idx_u32).is_some() {
            return Err(TreeError::DuplicateItemId { id: item.id });
        }
        let name_len = len_to_u32(item.name.len());
        if name_len > ITEM_NAME_BYTES_MAX {
            return Err(TreeError::ItemNameTooLong {
                id: item.id,
                bytes: name_len,
                max: ITEM_NAME_BYTES_MAX,
            });
        }
        if let Some(text) = &item.text {
            let text_len = len_to_u32(text.len());
            if text_len > ITEM_TEXT_BYTES_MAX {
                return Err(TreeError::ItemTextTooLong {
                    id: item.id,
                    bytes: text_len,
                    max: ITEM_TEXT_BYTES_MAX,
                });
            }
        }
    }
    Ok(id_to_index)
}

fn resolve_parents(
    items: &[ItemInput],
    id_to_index: &BTreeMap<ItemId, u32>,
) -> Result<Vec<Option<u32>>, TreeError> {
    let mut parents = Vec::with_capacity(items.len());
    for item in items {
        let parent = match item.parent {
            None => None,
            Some(parent_id) => {
                let Some(&parent_idx) = id_to_index.get(&parent_id) else {
                    return Err(TreeError::MissingParent {
                        id: item.id,
                        parent: parent_id,
                    });
                };
                Some(parent_idx)
            }
        };
        parents.push(parent);
    }
    Ok(parents)
}

fn validate_depths_and_cycles(
    items: &[ItemInput],
    parents: &[Option<u32>],
) -> Result<(), TreeError> {
    let mut depths: Vec<Option<u32>> = vec![None; items.len()];
    let mut path = Vec::with_capacity((DEPTH_MAX + 2) as usize);
    for start in 0..items.len() {
        if depths[start].is_some() {
            continue;
        }
        path.clear();
        let mut cursor = len_to_u32(start);
        let base_depth = loop {
            if let Some(known) = depths[cursor as usize] {
                break known;
            }
            if path.contains(&cursor) {
                return Err(TreeError::ParentCycle {
                    id: items[cursor as usize].id,
                });
            }
            path.push(cursor);
            if len_to_u32(path.len()) > DEPTH_MAX + 1 {
                return Err(TreeError::DepthExceeded {
                    id: items[start].id,
                    max: DEPTH_MAX,
                });
            }
            match parents[cursor as usize] {
                None => break 0,
                Some(parent) => cursor = parent,
            }
        };
        let mut depth = base_depth;
        if let Some(&last) = path.last()
            && parents[last as usize].is_some()
        {
            depth = depth.saturating_add(1);
        }
        for &node_idx in path.iter().rev() {
            if depth > DEPTH_MAX {
                return Err(TreeError::DepthExceeded {
                    id: items[node_idx as usize].id,
                    max: DEPTH_MAX,
                });
            }
            depths[node_idx as usize] = Some(depth);
            depth = depth.saturating_add(1);
        }
    }
    Ok(())
}

fn apply_saved_flags(
    nodes: &mut [Node],
    roots: &[u32],
    saved_flags: &BTreeMap<ItemId, (bool, bool)>,
) {
    let mut stack: Vec<(u32, bool)> = Vec::with_capacity(nodes.len());
    for &root in roots.iter().rev() {
        stack.push((root, true));
    }
    while let Some((idx, parent_expanded)) = stack.pop() {
        let node = &mut nodes[idx as usize];
        if let Some(&(saved_expanded, saved_tagged)) = saved_flags.get(&node.id) {
            node.expanded = saved_expanded;
            node.tagged = parent_expanded && saved_tagged;
        }
        let child_parent_expanded = node.expanded;
        for &child in node.children.iter().rev() {
            stack.push((child, child_parent_expanded));
        }
    }
}

fn default_expanded(
    kind: ChooserKind,
    initialized: bool,
    explicit: Option<ExpandState>,
    payload: &ItemPayload,
) -> bool {
    if let Some(state) = explicit {
        return state == ExpandState::Expanded;
    }
    match payload {
        ItemPayload::Tree(tree_item) => {
            if initialized {
                return true;
            }
            !matches!(
                (kind, tree_item),
                (
                    ChooserKind::Tree(TreeScope::Sessions),
                    TreeItem::Session { .. }
                ) | (
                    ChooserKind::Tree(TreeScope::Sessions | TreeScope::Windows),
                    TreeItem::Window { .. },
                )
            )
        }
        ItemPayload::Buffer { .. } | ItemPayload::Client { .. } => true,
        ItemPayload::Customize(item) => match item {
            CustomizeItem::Section(_)
            | CustomizeItem::Environment(_)
            | CustomizeItem::KeyBinding { .. } => false,
            CustomizeItem::Option(option) => option.array_key.is_some(),
            CustomizeItem::KeyField { .. } => true,
        },
    }
}

const fn default_align(payload: &ItemPayload) -> Align {
    match payload {
        ItemPayload::Tree(TreeItem::Window { .. } | TreeItem::Pane { .. }) => Align::Right,
        ItemPayload::Tree(TreeItem::Session { .. })
        | ItemPayload::Buffer { .. }
        | ItemPayload::Client { .. }
        | ItemPayload::Customize(_) => Align::None,
    }
}

fn sort_list(list: &mut [u32], nodes: &[Node], order: SortOrder, direction: SortDirection) {
    if list.len() < 2 {
        return;
    }
    crate::small_sort::sort_stable_by_key(list, |&idx| nodes[idx as usize].original_index);
    if order == SortOrder::Order {
        if direction == SortDirection::Reversed {
            list.reverse();
        }
        return;
    }
    crate::small_sort::sort_stable_by(list, |&a, &b| {
        compare_sort_keys(
            &nodes[a as usize].sort_keys,
            &nodes[b as usize].sort_keys,
            order,
            direction,
        )
    });
}

fn push_sibling_frames(
    siblings: &[u32],
    depth: u32,
    flat: bool,
    stack: &mut Vec<(u32, u32, bool, bool)>,
) {
    for (pos, &idx) in siblings.iter().enumerate().rev() {
        let last = pos + 1 == siblings.len();
        stack.push((idx, depth, last, flat));
    }
}

fn format_shortcut_key(code: KeyCode) -> Option<Vec<u8>> {
    if code == KeyCode::NONE {
        return None;
    }
    let mut out = Vec::new();
    let _ = code.format_into(&mut out);
    Some(out)
}

pub(crate) fn validate_search_len(bytes: &[u8]) -> Result<(), TreeError> {
    let len = len_to_u32(bytes.len());
    if len > SEARCH_BYTES_MAX {
        return Err(TreeError::SearchTooLong {
            bytes: len,
            max: SEARCH_BYTES_MAX,
        });
    }
    Ok(())
}

pub(crate) fn validate_filter_len(bytes: &[u8]) -> Result<(), TreeError> {
    let len = len_to_u32(bytes.len());
    if len > FILTER_BYTES_MAX {
        return Err(TreeError::FilterTooLong {
            bytes: len,
            max: FILTER_BYTES_MAX,
        });
    }
    Ok(())
}
