use std::cmp::Ordering;
use std::error::Error;
use std::fmt;

use multiplexer_lang::{
    Command, CommandAlias, ParseContext, ParseEnv, parse_string, print_list_into,
};
use multiplexer_text::colour::Colour;
use multiplexer_text::key::{KeyCode, KeyFormat};
use multiplexer_text::push_display;

use crate::spec::{OptionSpec, OptionType, RowId, map_name, search_builtin};
use crate::table::OPTION_TABLE;

/// Maximum user (`@`) options stored in a single [`OptionTree`].
pub const USER_OPTIONS_PER_TREE_MAX: u32 = 1_024;
/// Maximum items stored in a single array option.
pub const ARRAY_ITEMS_MAX: u32 = 1_024;
/// Maximum byte length of one string or command option value.
pub const VALUE_BYTES_MAX: u32 = 65_536;
/// Maximum byte length of a user option name or textual [`ArrayKey`].
pub const NAME_BYTES_MAX: u32 = 1_024;
/// Maximum distinct `@` user hook names registered across an [`OptionStore`].
pub const REGISTERED_USER_HOOKS_MAX: u32 = 1_024;
/// Maximum session option trees in one [`OptionStore`].
pub const SESSIONS_MAX: u32 = 1_024;
/// Maximum window option trees in one [`OptionStore`].
pub const WINDOWS_MAX: u32 = 8_192;
/// Maximum pane option trees in one [`OptionStore`].
pub const PANES_MAX: u32 = 16_384;

const _: () = assert!(USER_OPTIONS_PER_TREE_MAX > 0);
const _: () = assert!(ARRAY_ITEMS_MAX > 0);
const _: () = assert!(VALUE_BYTES_MAX >= NAME_BYTES_MAX);
const _: () = assert!(REGISTERED_USER_HOOKS_MAX > 0);
const _: () = assert!(PANES_MAX >= WINDOWS_MAX);
const _: () = assert!(WINDOWS_MAX >= SESSIONS_MAX);

const ARMED_HOOKS: [&[u8]; 12] = [
    b"after-set-option",
    b"after-set-hook",
    b"after-show-options",
    b"after-show-hooks",
    b"command-error",
    b"pane-resized",
    b"window-layout-changed",
    b"window-resized",
    b"window-renamed",
    b"alert-activity",
    b"alert-bell",
    b"alert-silence",
];

/// Identifier of a session option tree in an [`OptionStore`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(pub u32);

/// Identifier of a window option tree in an [`OptionStore`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(pub u32);

/// Identifier of a pane option tree in an [`OptionStore`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PaneId(pub u32);

/// One option tree scope inside an [`OptionStore`].
///
/// Inheritance walks at most two edges: `Session` inherits from
/// `GlobalSession`, and `Pane` inherits from its owning `Window` and then from
/// `GlobalWindow`. `Server` has no parent or children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Node {
    /// Server-wide options (`-s`). Has no parent.
    Server,
    /// Global session defaults (`-g`). Parent of every `Session`.
    GlobalSession,
    /// Global window defaults (`-gw`). Parent of every `Window`.
    GlobalWindow,
    /// Per-session overrides; inherits from `GlobalSession`.
    Session(SessionId),
    /// Per-window overrides; inherits from `GlobalWindow`.
    Window(WindowId),
    /// Per-pane overrides (`-p`); inherits from its owning `Window`.
    Pane(PaneId),
}

/// Caller-resolved scope ids for [`execute`] and [`execute_resolved_set`].
///
/// [`execute`]: crate::execute
/// [`execute_resolved_set`]: crate::execute_resolved_set
///
/// This crate does not parse tmux `-t` target strings; resolve the target
/// first and supply whichever scopes exist for the command.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub session: Option<SessionId>,
    pub window: Option<WindowId>,
    pub pane: Option<PaneId>,
}

/// Host values applied when creating an [`OptionStore`].
///
/// Passed to [`OptionStore::try_new`]. When `editor` is `Some`, its basename
/// (after the last `/`) also decides `status-keys` and `mode-keys`: `vi` if it
/// contains `vi`, and `emacs` otherwise, matching tmux's `VISUAL`/`EDITOR`
/// startup rule. When `editor` is `None`, `editor`, `status-keys` and
/// `mode-keys` keep their table defaults (`/usr/bin/vi`, `emacs`, `emacs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Startup {
    /// Value written to global `default-shell` (up to [`VALUE_BYTES_MAX`]
    /// bytes).
    pub shell: Vec<u8>,
    /// Optional value written to server `editor` (up to [`VALUE_BYTES_MAX`]
    /// bytes).
    pub editor: Option<Vec<u8>>,
}

/// A capacity or byte-length limit enforced by [`OptionStore`] was reached.
///
/// Each variant corresponds to one of the crate's `*_MAX` constants:
/// [`SESSIONS_MAX`], [`WINDOWS_MAX`], [`PANES_MAX`],
/// [`USER_OPTIONS_PER_TREE_MAX`], [`ARRAY_ITEMS_MAX`],
/// [`REGISTERED_USER_HOOKS_MAX`], [`NAME_BYTES_MAX`] and [`VALUE_BYTES_MAX`].
/// Any operation that returns `LimitError` leaves the store unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitError {
    TooManySessions { max: u32 },
    TooManyWindows { max: u32 },
    TooManyPanes { max: u32 },
    TooManyUserOptions { max: u32 },
    TooManyArrayItems { max: u32 },
    TooManyUserHooks { max: u32 },
    NameTooLong { len: u64, max: u32 },
    ValueTooLong { len: u64, max: u32 },
}

impl LimitError {
    /// Returns the stable identifier for this limit.
    ///
    /// For example, `"limit.options.panes"`.
    pub const fn quirk_id(self) -> &'static str {
        match self {
            Self::TooManySessions { .. } => "limit.options.sessions",
            Self::TooManyWindows { .. } => "limit.options.windows",
            Self::TooManyPanes { .. } => "limit.options.panes",
            Self::TooManyUserOptions { .. } => "limit.options.user-options",
            Self::TooManyArrayItems { .. } => "limit.options.array-items",
            Self::TooManyUserHooks { .. } => "limit.options.user-hooks",
            Self::NameTooLong { .. } => "limit.options.name-bytes",
            Self::ValueTooLong { .. } => "limit.options.value-bytes",
        }
    }

    /// Formats this error as a UTF-8 byte message matching [`Display`].
    ///
    /// [`Display`]: fmt::Display
    pub fn to_bytes(self) -> Vec<u8> {
        self.to_string().into_bytes()
    }
}

impl fmt::Display for LimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::TooManySessions { max } => write!(f, "too many sessions (max {max})"),
            Self::TooManyWindows { max } => write!(f, "too many windows (max {max})"),
            Self::TooManyPanes { max } => write!(f, "too many panes (max {max})"),
            Self::TooManyUserOptions { max } => {
                write!(f, "too many user options in tree (max {max})")
            }
            Self::TooManyArrayItems { max } => write!(f, "too many array items (max {max})"),
            Self::TooManyUserHooks { max } => write!(f, "too many user hooks (max {max})"),
            Self::NameTooLong { len, max } => {
                write!(f, "option name too long ({len} bytes, max {max})")
            }
            Self::ValueTooLong { len, max } => {
                write!(f, "option value too long ({len} bytes, max {max})")
            }
        }
    }
}

impl Error for LimitError {}

/// Key of an item inside an [`OptionValue::Array`].
///
/// Numeric keys (`Index`) sort numerically before textual keys (`Text`), which
/// sort lexicographically by raw bytes. That order is the order items sit in
/// [`OptionEntry::array_items`] and print in `show-options`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArrayKey {
    Index(u32),
    Text(Vec<u8>),
}

impl ArrayKey {
    /// Appends the key as tmux prints it inside brackets: decimal digits for
    /// `Index` or raw bytes for `Text`.
    pub fn write_into(&self, output: &mut Vec<u8>) {
        self.as_ref().write_into(output);
    }

    /// Returns the length checked against [`NAME_BYTES_MAX`]: `0` for `Index`
    /// and the byte length for `Text`.
    pub fn byte_len(&self) -> usize {
        self.as_ref().byte_len()
    }

    pub(crate) fn as_ref(&self) -> ArrayKeyRef<'_> {
        match self {
            Self::Index(index) => ArrayKeyRef::Index(*index),
            Self::Text(bytes) => ArrayKeyRef::Text(bytes.as_slice()),
        }
    }
}

/// Borrowed form of [`ArrayKey`].
///
/// Returned by [`parse_array_key_ref`] and accepted by
/// [`OptionEntry::array_get_ref`].
///
/// [`parse_array_key_ref`]: crate::parse_array_key_ref
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArrayKeyRef<'a> {
    Index(u32),
    Text(&'a [u8]),
}

impl ArrayKeyRef<'_> {
    pub(crate) fn write_into(self, output: &mut Vec<u8>) {
        match self {
            Self::Index(index) => {
                push_display(output, index);
            }
            Self::Text(bytes) => output.extend_from_slice(bytes),
        }
    }

    pub(crate) const fn byte_len(self) -> usize {
        match self {
            Self::Index(_) => 0,
            Self::Text(bytes) => bytes.len(),
        }
    }

    pub(crate) fn to_owned_key(self) -> ArrayKey {
        match self {
            Self::Index(index) => ArrayKey::Index(index),
            Self::Text(bytes) => ArrayKey::Text(bytes.to_vec()),
        }
    }

    pub(crate) fn cmp_key(self, other: &ArrayKey) -> Ordering {
        match (self, other) {
            (Self::Index(a), ArrayKey::Index(b)) => a.cmp(b),
            (Self::Index(_), ArrayKey::Text(_)) => Ordering::Less,
            (Self::Text(_), ArrayKey::Index(_)) => Ordering::Greater,
            (Self::Text(a), ArrayKey::Text(b)) => a.cmp(b.as_slice()),
        }
    }
}

/// Typed value of a scalar option or of one item in an array option.
///
/// Each variant matches one variant of [`OptionType`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScalarValue {
    String(Vec<u8>),
    Number(i64),
    Key(KeyCode),
    Colour(Colour),
    Flag(bool),
    /// Zero-based index into [`OptionSpec::choices`].
    Choice(u32),
    Command(Vec<Command>),
}

impl ScalarValue {
    /// Appends tmux's printable form of this value to `output`.
    ///
    /// `spec` resolves [`ScalarValue::Choice`] into its choice name; when
    /// `spec` is `None` or the index is out of range, nothing is appended.
    /// `numeric_flag` formats [`ScalarValue::Flag`] as `1`/`0` when `true` and
    /// `on`/`off` when `false`. Strings are copied raw without quoting.
    ///
    /// Returns [`KeyFormat::TruncatedInTmux`] when formatting a key such as
    /// `User1000` that tmux truncates, while still writing the full name
    /// to `output`.
    ///
    /// ```
    /// use multiplexer_options::{ScalarValue, search_builtin};
    ///
    /// let mut out = Vec::new();
    /// ScalarValue::Flag(true).format_into(None, false, &mut out);
    /// assert_eq!(out, b"on");
    ///
    /// out.clear();
    /// ScalarValue::Flag(true).format_into(None, true, &mut out);
    /// assert_eq!(out, b"1");
    ///
    /// out.clear();
    /// let spec = search_builtin(b"status-position").map(|r| r.spec());
    /// ScalarValue::Choice(0).format_into(spec, false, &mut out);
    /// assert_eq!(out, b"top");
    /// ```
    pub fn format_into(
        &self,
        spec: Option<&OptionSpec>,
        numeric_flag: bool,
        output: &mut Vec<u8>,
    ) -> KeyFormat {
        match self {
            Self::String(bytes) => {
                output.extend_from_slice(bytes);
                KeyFormat::Formatted
            }
            Self::Command(commands) => {
                print_list_into(commands, output);
                KeyFormat::Formatted
            }
            Self::Number(number) => {
                push_display(output, number);
                KeyFormat::Formatted
            }
            Self::Key(code) => code.format_into(output),
            Self::Colour(colour) => {
                colour.write_into(output);
                KeyFormat::Formatted
            }
            Self::Flag(enabled) => {
                let text: &[u8] = if numeric_flag {
                    if *enabled { b"1" } else { b"0" }
                } else if *enabled {
                    b"on"
                } else {
                    b"off"
                };
                output.extend_from_slice(text);
                KeyFormat::Formatted
            }
            Self::Choice(index) => {
                if let Some(choice) = spec.and_then(|row| row.choices.get(*index as usize)) {
                    output.extend_from_slice(choice);
                }
                KeyFormat::Formatted
            }
        }
    }
}

/// One key-value pair inside an [`OptionValue::Array`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArrayItem {
    pub key: ArrayKey,
    pub value: ScalarValue,
}

/// Value stored in an [`OptionEntry`]: either a single scalar or an array.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptionValue {
    Scalar(ScalarValue),
    /// Items kept sorted by [`ArrayKey`] (`Index` ascending, then `Text`).
    Array(Vec<ArrayItem>),
}

/// Name of an [`OptionEntry`]: a built-in table row or an `@` user option.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryName {
    Builtin(RowId),
    User(Vec<u8>),
}

impl EntryName {
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Builtin(row) => row.spec().name,
            Self::User(bytes) => bytes,
        }
    }

    /// Returns the [`RowId`] for a built-in entry, or `None` for a user
    /// option.
    pub const fn row(&self) -> Option<RowId> {
        match self {
            Self::Builtin(row) => Some(*row),
            Self::User(_) => None,
        }
    }

    pub const fn is_user(&self) -> bool {
        matches!(self, Self::User(_))
    }
}

/// One option stored in an [`OptionTree`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionEntry {
    pub name: EntryName,
    pub value: OptionValue,
}

impl OptionEntry {
    /// Returns the [`OptionSpec`] for a built-in entry, or `None` for a user
    /// option.
    pub fn spec(&self) -> Option<&'static OptionSpec> {
        self.name.row().map(RowId::spec)
    }

    /// Returns `true` if this is a built-in array option.
    ///
    /// Always returns `false` for user (`@`) options.
    pub fn is_array(&self) -> bool {
        self.spec().is_some_and(|spec| spec.flags.is_array())
    }

    /// Returns `true` for a user option or a built-in [`OptionType::String`]
    /// option.
    pub fn is_string(&self) -> bool {
        self.spec()
            .is_none_or(|spec| spec.option_type == OptionType::String)
    }

    /// Returns the sorted array items, or an empty slice for a scalar entry.
    pub fn array_items(&self) -> &[ArrayItem] {
        match &self.value {
            OptionValue::Array(items) => items,
            OptionValue::Scalar(_) => &[],
        }
    }

    /// Looks up an item by `key` with binary search, returning `None` for
    /// scalars or missing keys.
    pub fn array_get(&self, key: &ArrayKey) -> Option<&ScalarValue> {
        self.array_get_ref(key.as_ref())
    }

    /// Same as [`OptionEntry::array_get`], taking a borrowed [`ArrayKeyRef`].
    pub fn array_get_ref(&self, key: ArrayKeyRef<'_>) -> Option<&ScalarValue> {
        let items = self.array_items();
        let pos = items
            .binary_search_by(|item| key.cmp_key(&item.key).reverse())
            .ok()?;
        Some(&items[pos].value)
    }

    /// Appends this entry's formatted value to `output`.
    ///
    /// Passes `numeric_flag` to [`ScalarValue::format_into`]. For a scalar
    /// entry, `key` is ignored. For an array entry with `Some(key)`, formats
    /// that item or writes nothing if `key` is absent. For an array entry with
    /// `None`, joins every item in key order with single ASCII spaces.
    ///
    /// Returns [`KeyFormat::TruncatedInTmux`] if any formatted key would be
    /// truncated in tmux.
    pub fn format_into(
        &self,
        key: Option<&ArrayKey>,
        numeric_flag: bool,
        output: &mut Vec<u8>,
    ) -> KeyFormat {
        self.format_into_ref(key.map(ArrayKey::as_ref), numeric_flag, output)
    }

    pub(crate) fn format_into_ref(
        &self,
        key: Option<ArrayKeyRef<'_>>,
        numeric_flag: bool,
        output: &mut Vec<u8>,
    ) -> KeyFormat {
        let spec = self.spec();
        match &self.value {
            OptionValue::Scalar(scalar) => scalar.format_into(spec, numeric_flag, output),
            OptionValue::Array(items) => match key {
                Some(target_key) => match self.array_get_ref(target_key) {
                    Some(scalar) => scalar.format_into(spec, numeric_flag, output),
                    None => KeyFormat::Formatted,
                },
                None => format_array_joined(items, spec, numeric_flag, output),
            },
        }
    }
}

fn format_array_joined(
    items: &[ArrayItem],
    spec: Option<&OptionSpec>,
    numeric_flag: bool,
    output: &mut Vec<u8>,
) -> KeyFormat {
    let mut overall = KeyFormat::Formatted;
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            output.push(b' ');
        }
        match item.value.format_into(spec, numeric_flag, output) {
            KeyFormat::Formatted => {}
            KeyFormat::TruncatedInTmux => overall = KeyFormat::TruncatedInTmux,
        }
    }
    overall
}

/// Sorted collection of [`OptionEntry`] values owned by a single [`Node`].
///
/// Entries stay sorted by raw name bytes and hold at most
/// [`USER_OPTIONS_PER_TREE_MAX`] user (`@`) entries per tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OptionTree {
    entries: Vec<OptionEntry>,
    user_count: u32,
}

impl OptionTree {
    /// Returns all entries stored directly on this tree, sorted by name bytes.
    pub fn entries(&self) -> &[OptionEntry] {
        &self.entries
    }

    /// Looks up `name` in this tree only, trying [`map_name`] on a miss.
    ///
    /// Does not walk parent trees or expand prefix abbreviations.
    pub fn get(&self, name: &[u8]) -> Option<&OptionEntry> {
        if let Ok(index) = self.find_index(name) {
            return Some(&self.entries[index]);
        }
        let mapped = map_name(name);
        if mapped != name
            && let Ok(index) = self.find_index(mapped)
        {
            return Some(&self.entries[index]);
        }
        None
    }

    pub(crate) fn can_upsert_user(&self, name: &[u8]) -> Result<(), LimitError> {
        if self.find_index(name).is_ok() {
            return Ok(());
        }
        if self.user_count >= USER_OPTIONS_PER_TREE_MAX {
            return Err(LimitError::TooManyUserOptions {
                max: USER_OPTIONS_PER_TREE_MAX,
            });
        }
        Ok(())
    }

    pub(crate) fn set_array_item(
        &mut self,
        row: RowId,
        key: ArrayKey,
        value: ScalarValue,
    ) -> Result<(), LimitError> {
        check_name_len(key.byte_len())?;
        let name = row.spec().name;
        match self.find_index(name) {
            Ok(index) => match &mut self.entries[index].value {
                OptionValue::Array(items) => insert_array_item(items, key, value),
                OptionValue::Scalar(_) => {
                    self.entries[index].value = OptionValue::Array(vec![ArrayItem { key, value }]);
                    Ok(())
                }
            },
            Err(insert_at) => {
                self.entries.insert(
                    insert_at,
                    OptionEntry {
                        name: EntryName::Builtin(row),
                        value: OptionValue::Array(vec![ArrayItem { key, value }]),
                    },
                );
                Ok(())
            }
        }
    }

    pub(crate) fn remove_array_item_ref(&mut self, name: &[u8], key: ArrayKeyRef<'_>) {
        let index = if let Ok(index) = self.find_index(name) {
            Some(index)
        } else {
            let mapped = map_name(name);
            if mapped == name {
                None
            } else {
                self.find_index(mapped).ok()
            }
        };
        let Some(index) = index else {
            return;
        };
        if let OptionValue::Array(items) = &mut self.entries[index].value {
            remove_array_item_ref(items, key);
        }
    }

    pub(crate) fn upsert(&mut self, entry: OptionEntry) -> Result<(), LimitError> {
        let is_user = entry.name.is_user();
        let name = entry.name.as_bytes();
        match self.find_index(name) {
            Ok(index) => {
                self.entries[index] = entry;
                Ok(())
            }
            Err(insert_at) => {
                if is_user && self.user_count >= USER_OPTIONS_PER_TREE_MAX {
                    return Err(LimitError::TooManyUserOptions {
                        max: USER_OPTIONS_PER_TREE_MAX,
                    });
                }
                if is_user {
                    self.user_count = self
                        .user_count
                        .checked_add(1)
                        .expect("user_count bounded by USER_OPTIONS_PER_TREE_MAX");
                }
                self.entries.insert(insert_at, entry);
                Ok(())
            }
        }
    }

    pub(crate) fn remove(&mut self, name: &[u8]) -> bool {
        let Ok(index) = self.find_index(name) else {
            return false;
        };
        let removed = self.entries.remove(index);
        if removed.name.is_user() {
            self.user_count = self
                .user_count
                .checked_sub(1)
                .expect("user_count tracks user entries");
        }
        true
    }

    fn find_index(&self, name: &[u8]) -> Result<usize, usize> {
        self.entries
            .binary_search_by(|entry| entry.name.as_bytes().cmp(name))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SessionTree {
    id: SessionId,
    tree: OptionTree,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WindowTree {
    id: WindowId,
    tree: OptionTree,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PaneTree {
    id: PaneId,
    window: WindowId,
    tree: OptionTree,
}

/// All option trees of a multiplexer instance, with tmux inheritance.
///
/// Holds the three always-present root trees (`Server`, `GlobalSession` and
/// `GlobalWindow`), populated with tmux's defaults on
/// [`OptionStore::try_new`], plus per-session, per-window and per-pane
/// override trees managed with `add_*`, `remove_*` and
/// [`OptionStore::reparent_pane`]. It also tracks `@` user hook names
/// registered through `set-hook`.
///
/// Inheritance walks from a child to its parent via [`OptionStore::get`]:
/// `Pane` -> owning `Window` -> `GlobalWindow`, and `Session` ->
/// `GlobalSession`. `Server` has no parent or children.
///
/// # Example
///
/// ```
/// use multiplexer_options::{
///     Node, OptionStore, OptionValue, PaneId, ScalarValue, SessionId,
///     Startup, WindowId,
/// };
///
/// let mut store = OptionStore::try_new(&Startup {
///     shell: b"/bin/sh".to_vec(),
///     editor: Some(b"/usr/bin/vim".to_vec()),
/// })?;
/// store.add_session(SessionId(0))?;
/// store.add_window(WindowId(0))?;
/// store.add_pane(PaneId(0), WindowId(0))?;
///
/// let pane = Node::Pane(PaneId(0));
/// let (owner, entry) = store.get(pane, b"mode-keys").unwrap();
/// assert_eq!(owner, Node::GlobalWindow);
/// assert_eq!(entry.value, OptionValue::Scalar(ScalarValue::Choice(1)));
/// assert!(store.get_only(pane, b"mode-keys").is_none());
/// # Ok::<(), multiplexer_options::LimitError>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionStore {
    server: OptionTree,
    global_session: OptionTree,
    global_window: OptionTree,
    sessions: Vec<SessionTree>,
    windows: Vec<WindowTree>,
    panes: Vec<PaneTree>,
    registered_user_hooks: Vec<Vec<u8>>,
}

impl OptionStore {
    /// Creates a store with tmux defaults and applies `startup`.
    ///
    /// Populates [`Node::Server`], [`Node::GlobalSession`] and
    /// [`Node::GlobalWindow`] from [`OPTION_TABLE`], writes `startup.shell` to
    /// global `default-shell`, and when `startup.editor` is `Some`, writes
    /// server `editor` and sets global `status-keys` and `mode-keys` to `vi`
    /// if the editor's basename contains `vi` or `emacs` otherwise.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError::ValueTooLong`] if `startup.shell` or
    /// `startup.editor` exceeds [`VALUE_BYTES_MAX`] bytes.
    pub fn try_new(startup: &Startup) -> Result<Self, LimitError> {
        check_value_len(&startup.shell)?;
        if let Some(editor) = &startup.editor {
            check_value_len(editor)?;
        }
        let mut store = Self {
            server: OptionTree::default(),
            global_session: OptionTree::default(),
            global_window: OptionTree::default(),
            sessions: Vec::new(),
            windows: Vec::new(),
            panes: Vec::new(),
            registered_user_hooks: Vec::new(),
        };
        store.populate_defaults();
        store.apply_startup(startup)?;
        Ok(store)
    }

    /// Registers an empty option tree for session `id`.
    ///
    /// Does nothing and returns `Ok(())` if `id` is already registered.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError::TooManySessions`] when adding a new session would
    /// exceed [`SESSIONS_MAX`].
    pub fn add_session(&mut self, id: SessionId) -> Result<(), LimitError> {
        match self.sessions.binary_search_by_key(&id, |item| item.id) {
            Ok(_) => Ok(()),
            Err(insert_at) => {
                let count = u32::try_from(self.sessions.len()).unwrap_or(u32::MAX);
                if count >= SESSIONS_MAX {
                    return Err(LimitError::TooManySessions { max: SESSIONS_MAX });
                }
                self.sessions.insert(
                    insert_at,
                    SessionTree {
                        id,
                        tree: OptionTree::default(),
                    },
                );
                Ok(())
            }
        }
    }

    /// Registers an empty option tree for window `id`.
    ///
    /// Does nothing and returns `Ok(())` if `id` is already registered.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError::TooManyWindows`] when adding a new window would
    /// exceed [`WINDOWS_MAX`].
    pub fn add_window(&mut self, id: WindowId) -> Result<(), LimitError> {
        match self.windows.binary_search_by_key(&id, |item| item.id) {
            Ok(_) => Ok(()),
            Err(insert_at) => {
                let count = u32::try_from(self.windows.len()).unwrap_or(u32::MAX);
                if count >= WINDOWS_MAX {
                    return Err(LimitError::TooManyWindows { max: WINDOWS_MAX });
                }
                self.windows.insert(
                    insert_at,
                    WindowTree {
                        id,
                        tree: OptionTree::default(),
                    },
                );
                Ok(())
            }
        }
    }

    /// Registers an empty option tree for pane `id` under `window`.
    ///
    /// If `id` is already registered, returns `Ok(())` without changing its
    /// existing tree or parent window; call [`OptionStore::reparent_pane`] to
    /// move an existing pane. Does not require `window` to be registered yet.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError::TooManyPanes`] when adding a new pane would
    /// exceed [`PANES_MAX`].
    pub fn add_pane(&mut self, id: PaneId, window: WindowId) -> Result<(), LimitError> {
        match self.panes.binary_search_by_key(&id, |item| item.id) {
            Ok(_) => Ok(()),
            Err(insert_at) => {
                let count = u32::try_from(self.panes.len()).unwrap_or(u32::MAX);
                if count >= PANES_MAX {
                    return Err(LimitError::TooManyPanes { max: PANES_MAX });
                }
                self.panes.insert(
                    insert_at,
                    PaneTree {
                        id,
                        window,
                        tree: OptionTree::default(),
                    },
                );
                Ok(())
            }
        }
    }

    /// Changes the parent window of an existing pane.
    ///
    /// Use after moving a pane between windows. Does nothing if `id` is not
    /// registered.
    pub fn reparent_pane(&mut self, id: PaneId, window: WindowId) {
        if let Ok(index) = self.panes.binary_search_by_key(&id, |item| item.id) {
            self.panes[index].window = window;
        }
    }

    /// Removes the option tree for session `id`, if present.
    pub fn remove_session(&mut self, id: SessionId) {
        if let Ok(index) = self.sessions.binary_search_by_key(&id, |item| item.id) {
            self.sessions.remove(index);
        }
    }

    /// Removes the option tree for window `id`, if present.
    ///
    /// Does not remove pane trees whose parent was `id`.
    pub fn remove_window(&mut self, id: WindowId) {
        if let Ok(index) = self.windows.binary_search_by_key(&id, |item| item.id) {
            self.windows.remove(index);
        }
    }

    /// Removes the option tree for pane `id`, if present.
    pub fn remove_pane(&mut self, id: PaneId) {
        if let Ok(index) = self.panes.binary_search_by_key(&id, |item| item.id) {
            self.panes.remove(index);
        }
    }

    /// Returns the option tree for `node`, if registered.
    ///
    /// The three root nodes always return `Some`; unregistered session, window
    /// and pane ids return `None`.
    pub fn tree(&self, node: Node) -> Option<&OptionTree> {
        match node {
            Node::Server => Some(&self.server),
            Node::GlobalSession => Some(&self.global_session),
            Node::GlobalWindow => Some(&self.global_window),
            Node::Session(id) => self
                .sessions
                .binary_search_by_key(&id, |item| item.id)
                .ok()
                .map(|index| &self.sessions[index].tree),
            Node::Window(id) => self
                .windows
                .binary_search_by_key(&id, |item| item.id)
                .ok()
                .map(|index| &self.windows[index].tree),
            Node::Pane(id) => self
                .panes
                .binary_search_by_key(&id, |item| item.id)
                .ok()
                .map(|index| &self.panes[index].tree),
        }
    }

    pub(crate) fn tree_mut(&mut self, node: Node) -> Option<&mut OptionTree> {
        match node {
            Node::Server => Some(&mut self.server),
            Node::GlobalSession => Some(&mut self.global_session),
            Node::GlobalWindow => Some(&mut self.global_window),
            Node::Session(id) => self
                .sessions
                .binary_search_by_key(&id, |item| item.id)
                .ok()
                .map(|index| &mut self.sessions[index].tree),
            Node::Window(id) => self
                .windows
                .binary_search_by_key(&id, |item| item.id)
                .ok()
                .map(|index| &mut self.windows[index].tree),
            Node::Pane(id) => self
                .panes
                .binary_search_by_key(&id, |item| item.id)
                .ok()
                .map(|index| &mut self.panes[index].tree),
        }
    }

    /// Returns the parent of `node` in the inheritance hierarchy.
    ///
    /// Returns `Some(Node::GlobalSession)` for any `Session`,
    /// `Some(Node::GlobalWindow)` for any `Window`, the owning `Window` for a
    /// registered `Pane`, and `None` for the three root nodes or an
    /// unregistered pane.
    pub fn parent(&self, node: Node) -> Option<Node> {
        match node {
            Node::Server | Node::GlobalSession | Node::GlobalWindow => None,
            Node::Session(_) => Some(Node::GlobalSession),
            Node::Window(_) => Some(Node::GlobalWindow),
            Node::Pane(id) => self
                .panes
                .binary_search_by_key(&id, |item| item.id)
                .ok()
                .map(|index| Node::Window(self.panes[index].window)),
        }
    }

    /// Looks up `name` on `node` alone without walking parent trees.
    ///
    /// Applies [`map_name`] on a miss, does not expand abbreviations, and does
    /// not allocate.
    pub fn get_only(&self, node: Node, name: &[u8]) -> Option<&OptionEntry> {
        self.tree(node)?.get(name)
    }

    /// Looks up `name` starting at `node` and walking parents until found.
    ///
    /// Returns the owning [`Node`] together with its entry. Applies
    /// [`map_name`] at each level, does not expand abbreviations, and does not
    /// allocate.
    pub fn get(&self, node: Node, name: &[u8]) -> Option<(Node, &OptionEntry)> {
        let mut current = Some(node);
        let mut depth = 0u32;
        while let Some(here) = current {
            assert!(depth < 3, "option tree parent chain depth exceeded 3");
            if let Some(entry) = self.get_only(here, name) {
                return Some((here, entry));
            }
            current = self.parent(here);
            depth += 1;
        }
        None
    }

    /// Writes a built-in scalar directly to `node` without command validation.
    ///
    /// Requires the exact built-in name (no renames or prefixes) and does not
    /// check scope, option type, style, colour or shell validity. Returns
    /// `Ok(false)` without changing the store when `name` is not a built-in or
    /// `node` is not registered.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError::ValueTooLong`] if `value` is a
    /// [`ScalarValue::String`] longer than [`VALUE_BYTES_MAX`] bytes.
    pub fn set_builtin_scalar(
        &mut self,
        node: Node,
        name: &[u8],
        value: ScalarValue,
    ) -> Result<bool, LimitError> {
        if let ScalarValue::String(ref bytes) = value {
            check_value_len(bytes)?;
        }
        let Some(row) = search_builtin(name) else {
            return Ok(false);
        };
        let Some(tree) = self.tree_mut(node) else {
            return Ok(false);
        };
        tree.upsert(OptionEntry {
            name: EntryName::Builtin(row),
            value: OptionValue::Scalar(value),
        })?;
        Ok(true)
    }

    /// Returns the raw `alias=command` slices from server `command-alias`.
    pub fn command_aliases(&self) -> Vec<&[u8]> {
        let Some(entry) = self.get_only(Node::Server, b"command-alias") else {
            return Vec::new();
        };
        entry
            .array_items()
            .iter()
            .filter_map(|item| {
                if let ScalarValue::String(text) = &item.value {
                    Some(text.as_slice())
                } else {
                    None
                }
            })
            .collect()
    }

    /// Parses server `command-alias` entries into [`CommandAlias`] values.
    ///
    /// Entries without `=` are skipped.
    pub fn parsed_command_aliases(&self) -> Vec<CommandAlias> {
        let Some(entry) = self.get_only(Node::Server, b"command-alias") else {
            return Vec::new();
        };
        entry
            .array_items()
            .iter()
            .filter_map(|item| match &item.value {
                ScalarValue::String(text) => CommandAlias::from_definition(text),
                _ => None,
            })
            .collect()
    }

    /// Returns `true` if server `command-alias` defines an alias named `name`.
    pub fn has_command_alias(&self, name: &[u8]) -> bool {
        self.command_aliases().iter().any(|entry| {
            entry
                .iter()
                .position(|&byte| byte == b'=')
                .is_some_and(|eq| &entry[..eq] == name)
        })
    }

    /// Returns `true` if `name` has ever been set with `set-hook`.
    ///
    /// Registered user hooks stay registered even after being unset, so
    /// `show-options` without `-H` continues to hide them, matching tmux.
    pub fn is_user_hook_registered(&self, name: &[u8]) -> bool {
        self.registered_user_hooks
            .binary_search_by(|existing| existing.as_slice().cmp(name))
            .is_ok()
    }

    /// Returns `true` if any tree holds a non-empty armed built-in hook.
    ///
    /// Checks the 12 built-in hooks that option commands can trigger in a full
    /// server: `after-set-option`, `after-set-hook`, `after-show-options`,
    /// `after-show-hooks`, `command-error`, `pane-resized`,
    /// `window-layout-changed`, `window-resized`, `window-renamed`,
    /// `alert-activity`, `alert-bell` and `alert-silence`. Used by [`execute`]
    /// to report [`NotCoveredReason::ArmedHook`].
    ///
    /// [`NotCoveredReason::ArmedHook`]: crate::NotCoveredReason::ArmedHook
    /// [`execute`]: crate::execute
    pub fn has_armed_hook(&self) -> bool {
        tree_has_armed_hook(&self.server)
            || tree_has_armed_hook(&self.global_session)
            || tree_has_armed_hook(&self.global_window)
            || self.sessions.iter().any(|s| tree_has_armed_hook(&s.tree))
            || self.windows.iter().any(|w| tree_has_armed_hook(&w.tree))
            || self.panes.iter().any(|p| tree_has_armed_hook(&p.tree))
    }

    pub(crate) fn can_register_user_hook(&self, name: &[u8]) -> bool {
        self.is_user_hook_registered(name)
            || u32::try_from(self.registered_user_hooks.len()).unwrap_or(u32::MAX)
                < REGISTERED_USER_HOOKS_MAX
    }

    pub(crate) fn register_user_hook(&mut self, name: &[u8]) -> Result<(), LimitError> {
        match self
            .registered_user_hooks
            .binary_search_by(|existing| existing.as_slice().cmp(name))
        {
            Ok(_) => Ok(()),
            Err(insert_at) => {
                let count = u32::try_from(self.registered_user_hooks.len()).unwrap_or(u32::MAX);
                if count >= REGISTERED_USER_HOOKS_MAX {
                    return Err(LimitError::TooManyUserHooks {
                        max: REGISTERED_USER_HOOKS_MAX,
                    });
                }
                self.registered_user_hooks.insert(insert_at, name.to_vec());
                Ok(())
            }
        }
    }

    pub(crate) fn panes_in_window(&self, window: WindowId) -> Vec<PaneId> {
        self.panes
            .iter()
            .filter(|pane| pane.window == window)
            .map(|pane| pane.id)
            .collect()
    }

    pub(crate) fn can_upsert_user(&self, node: Node, name: &[u8]) -> Result<(), LimitError> {
        let Some(tree) = self.tree(node) else {
            return Ok(());
        };
        tree.can_upsert_user(name)
    }

    pub(crate) fn set_array_item(
        &mut self,
        node: Node,
        row: RowId,
        key: ArrayKey,
        value: ScalarValue,
    ) -> Result<(), LimitError> {
        let Some(tree) = self.tree_mut(node) else {
            return Ok(());
        };
        tree.set_array_item(row, key, value)
    }

    pub(crate) fn remove_array_item_ref(&mut self, node: Node, name: &[u8], key: ArrayKeyRef<'_>) {
        if let Some(tree) = self.tree_mut(node) {
            tree.remove_array_item_ref(name, key);
        }
    }

    pub(crate) fn upsert_entry(
        &mut self,
        node: Node,
        entry: OptionEntry,
    ) -> Result<(), LimitError> {
        let Some(tree) = self.tree_mut(node) else {
            return Ok(());
        };
        tree.upsert(entry)
    }

    pub(crate) fn remove_entry(&mut self, node: Node, name: &[u8]) {
        if let Some(tree) = self.tree_mut(node) {
            let _ = tree.remove(name);
        }
    }

    /// Writes a user string option directly to `node`.
    ///
    /// Does not check for a leading `@` and does not register `name` as a user
    /// hook. Does nothing if `node` is not registered.
    ///
    /// # Errors
    ///
    /// Returns [`LimitError::NameTooLong`], [`LimitError::ValueTooLong`] or
    /// [`LimitError::TooManyUserOptions`] if a limit is exceeded, leaving the
    /// store unchanged.
    pub fn set_user_string(
        &mut self,
        node: Node,
        name: &[u8],
        value: Vec<u8>,
    ) -> Result<(), LimitError> {
        check_name_len(name.len())?;
        check_value_len(&value)?;
        let entry = OptionEntry {
            name: EntryName::User(name.to_vec()),
            value: OptionValue::Scalar(ScalarValue::String(value)),
        };
        self.upsert_entry(node, entry)
    }

    fn populate_defaults(&mut self) {
        for (index, spec) in OPTION_TABLE.iter().enumerate() {
            let row = RowId::from_index(u16::try_from(index).expect("table fits in u16"));
            let entry = default_entry(row);
            if spec.scopes.is_server() {
                self.server
                    .upsert(entry.clone())
                    .expect("builtin default insert cannot hit user limit");
            }
            if spec.scopes.is_session() {
                self.global_session
                    .upsert(entry.clone())
                    .expect("builtin default insert cannot hit user limit");
            }
            if spec.scopes.is_window() {
                self.global_window
                    .upsert(entry)
                    .expect("builtin default insert cannot hit user limit");
            }
        }
    }

    fn apply_startup(&mut self, startup: &Startup) -> Result<(), LimitError> {
        let shell_row = search_builtin(b"default-shell").expect("default-shell in table");
        self.global_session.upsert(OptionEntry {
            name: EntryName::Builtin(shell_row),
            value: OptionValue::Scalar(ScalarValue::String(startup.shell.clone())),
        })?;
        if let Some(editor) = &startup.editor {
            let editor_row = search_builtin(b"editor").expect("editor in table");
            self.server.upsert(OptionEntry {
                name: EntryName::Builtin(editor_row),
                value: OptionValue::Scalar(ScalarValue::String(editor.clone())),
            })?;
            let basename = match editor.iter().rposition(|&byte| byte == b'/') {
                Some(pos) => &editor[pos + 1..],
                None => editor.as_slice(),
            };
            let mode: u32 = u32::from(contains_subslice(basename, b"vi"));
            let status_keys = search_builtin(b"status-keys").expect("status-keys in table");
            let mode_keys = search_builtin(b"mode-keys").expect("mode-keys in table");
            self.global_session.upsert(OptionEntry {
                name: EntryName::Builtin(status_keys),
                value: OptionValue::Scalar(ScalarValue::Choice(mode)),
            })?;
            self.global_window.upsert(OptionEntry {
                name: EntryName::Builtin(mode_keys),
                value: OptionValue::Scalar(ScalarValue::Choice(mode)),
            })?;
        }
        Ok(())
    }
}

pub(crate) fn default_entry(row: RowId) -> OptionEntry {
    let spec = row.spec();
    let value = if spec.flags.is_array() {
        OptionValue::Array(default_array_items(spec))
    } else {
        OptionValue::Scalar(default_scalar(spec))
    };
    OptionEntry {
        name: EntryName::Builtin(row),
        value,
    }
}

fn default_array_items(spec: &OptionSpec) -> Vec<ArrayItem> {
    if let Some(parts) = spec.default_arr {
        return parts
            .iter()
            .enumerate()
            .map(|(index, part)| ArrayItem {
                key: ArrayKey::Index(u32::try_from(index).expect("default array fits in u32")),
                value: ScalarValue::String(part.to_vec()),
            })
            .collect();
    }
    let Some(text) = spec.default_str else {
        return Vec::new();
    };
    if text.is_empty() {
        return Vec::new();
    }
    let separator = spec.separator.unwrap_or(b" ,");
    if separator.is_empty() {
        return vec![ArrayItem {
            key: ArrayKey::Index(0),
            value: ScalarValue::String(text.to_vec()),
        }];
    }
    split_nonempty_parts(text, separator)
        .enumerate()
        .map(|(index, part)| ArrayItem {
            key: ArrayKey::Index(u32::try_from(index).expect("default parts fit in u32")),
            value: ScalarValue::String(part.to_vec()),
        })
        .collect()
}

fn default_scalar(spec: &OptionSpec) -> ScalarValue {
    match spec.option_type {
        OptionType::String => ScalarValue::String(spec.default_str.unwrap_or(b"").to_vec()),
        OptionType::Number => {
            ScalarValue::Number(i64::try_from(spec.default_num).expect("default num fits in i64"))
        }
        OptionType::Key => ScalarValue::Key(KeyCode::from_raw(spec.default_num)),
        OptionType::Colour => ScalarValue::Colour(Colour::from_raw(
            i32::try_from(spec.default_num).expect("default colour fits in i32"),
        )),
        OptionType::Flag => ScalarValue::Flag(spec.default_num != 0),
        OptionType::Choice => ScalarValue::Choice(
            u32::try_from(spec.default_num).expect("default choice fits in u32"),
        ),
        OptionType::Command => {
            let text = spec.default_str.unwrap_or(b"");
            let commands = if text.is_empty() {
                Vec::new()
            } else {
                let mut env = ParseEnv::new();
                parse_string(&ParseContext::empty(), &mut env, text)
                    .result
                    .unwrap_or_default()
            };
            ScalarValue::Command(commands)
        }
    }
}

pub(crate) fn split_nonempty_parts<'a>(
    text: &'a [u8],
    separator: &'a [u8],
) -> impl Iterator<Item = &'a [u8]> {
    text.split(move |byte| separator.contains(byte))
        .filter(|part| !part.is_empty())
}

pub(crate) fn insert_array_item(
    items: &mut Vec<ArrayItem>,
    key: ArrayKey,
    value: ScalarValue,
) -> Result<(), LimitError> {
    check_name_len(key.byte_len())?;
    match items.binary_search_by(|item| item.key.cmp(&key)) {
        Ok(index) => {
            items[index].value = value;
            Ok(())
        }
        Err(insert_at) => {
            let count = u32::try_from(items.len()).unwrap_or(u32::MAX);
            if count >= ARRAY_ITEMS_MAX {
                return Err(LimitError::TooManyArrayItems {
                    max: ARRAY_ITEMS_MAX,
                });
            }
            items.insert(insert_at, ArrayItem { key, value });
            Ok(())
        }
    }
}

pub(crate) fn remove_array_item_ref(items: &mut Vec<ArrayItem>, key: ArrayKeyRef<'_>) {
    if let Ok(index) = items.binary_search_by(|item| key.cmp_key(&item.key).reverse()) {
        items.remove(index);
    }
}

pub(crate) fn first_numeric_gap(items: &[ArrayItem]) -> u32 {
    let mut next: u32 = 0;
    for item in items {
        let ArrayKey::Index(index) = item.key else {
            break;
        };
        match index.cmp(&next) {
            Ordering::Equal => {
                if next == u32::MAX {
                    return u32::MAX;
                }
                next += 1;
            }
            Ordering::Greater => break,
            Ordering::Less => {}
        }
    }
    next
}

pub(crate) fn check_value_len_bytes(len: usize) -> Result<(), LimitError> {
    if len > VALUE_BYTES_MAX as usize {
        return Err(LimitError::ValueTooLong {
            len: u64::try_from(len).unwrap_or(u64::MAX),
            max: VALUE_BYTES_MAX,
        });
    }
    Ok(())
}

pub(crate) fn check_value_len(bytes: &[u8]) -> Result<(), LimitError> {
    check_value_len_bytes(bytes.len())
}

pub(crate) fn check_name_len(len: usize) -> Result<(), LimitError> {
    if len > NAME_BYTES_MAX as usize {
        return Err(LimitError::NameTooLong {
            len: u64::try_from(len).unwrap_or(u64::MAX),
            max: NAME_BYTES_MAX,
        });
    }
    Ok(())
}

pub(crate) fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn tree_has_armed_hook(tree: &OptionTree) -> bool {
    tree.entries().iter().any(|entry| {
        ARMED_HOOKS.contains(&entry.name.as_bytes())
            && match &entry.value {
                OptionValue::Array(items) => !items.is_empty(),
                OptionValue::Scalar(_) => true,
            }
    })
}
