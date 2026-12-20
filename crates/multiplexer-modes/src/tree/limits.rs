use std::fmt;

use crate::tree::ItemId;

/// Maximum items accepted in one [`Tree`] rebuild.
///
/// [`Tree`]: crate::tree::Tree
pub const ITEMS_MAX: u32 = 65_536;

/// Maximum parent-to-child nesting depth in a [`Tree`]; roots are depth `0`.
///
/// [`Tree`]: crate::tree::Tree
pub const DEPTH_MAX: u32 = 64;

/// Maximum length of a filter expression, in bytes.
pub const FILTER_BYTES_MAX: u32 = 16_384;

/// Maximum length of a search string, in bytes.
pub const SEARCH_BYTES_MAX: u32 = 16_384;

/// Maximum length of an item name or customize target session name, in bytes.
pub const ITEM_NAME_BYTES_MAX: u32 = 4_096;

/// Maximum length of an item's display text, in bytes.
pub const ITEM_TEXT_BYTES_MAX: u32 = 65_536;

/// Maximum length of a command template or expanded command, in bytes.
pub const COMMAND_BYTES_MAX: u32 = 65_536;

/// Maximum pane width or height accepted by a [`Tree`], in cells.
///
/// [`Tree`]: crate::tree::Tree
pub const WINDOW_SIZE_MAX: u32 = 10_000;

const _: () = {
    assert!(ITEMS_MAX > 0);
    assert!(DEPTH_MAX > 0);
    assert!(FILTER_BYTES_MAX > 0);
    assert!(SEARCH_BYTES_MAX > 0);
    assert!(ITEM_NAME_BYTES_MAX > 0);
    assert!(ITEM_TEXT_BYTES_MAX > 0);
    assert!(COMMAND_BYTES_MAX >= ITEM_NAME_BYTES_MAX);
    assert!(WINDOW_SIZE_MAX > 0);
};

/// Why a [`Tree`] operation or [`replace_template`] rejected its input.
///
/// [`Tree`]: crate::tree::Tree
/// [`replace_template`]: crate::tree::replace_template
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeError {
    /// More than [`ITEMS_MAX`] items were passed to a rebuild.
    TooManyItems { count: u32, max: u32 },
    /// An item's ancestor chain exceeds [`DEPTH_MAX`].
    DepthExceeded { id: ItemId, max: u32 },
    /// Two items in the same rebuild share an [`ItemId`].
    DuplicateItemId { id: ItemId },
    /// An item names a parent [`ItemId`] absent from the same rebuild.
    MissingParent { id: ItemId, parent: ItemId },
    /// Parent links form a cycle containing `id`.
    ParentCycle { id: ItemId },
    /// A filter expression exceeds [`FILTER_BYTES_MAX`] bytes.
    FilterTooLong { bytes: u32, max: u32 },
    /// A search query exceeds [`SEARCH_BYTES_MAX`] bytes.
    SearchTooLong { bytes: u32, max: u32 },
    /// An item name exceeds [`ITEM_NAME_BYTES_MAX`] bytes.
    ItemNameTooLong { id: ItemId, bytes: u32, max: u32 },
    /// An item's display text exceeds [`ITEM_TEXT_BYTES_MAX`] bytes.
    ItemTextTooLong { id: ItemId, bytes: u32, max: u32 },
    /// A command template or expanded command exceeds [`COMMAND_BYTES_MAX`]
    /// bytes.
    CommandTooLong { bytes: u32, max: u32 },
    /// A [`CustomizeTarget::session_name`] exceeds [`ITEM_NAME_BYTES_MAX`]
    /// bytes.
    ///
    /// [`CustomizeTarget::session_name`]:
    ///     crate::tree::CustomizeTarget::session_name
    TargetNameTooLong { bytes: u32, max: u32 },
    /// Either pane dimension exceeds [`WINDOW_SIZE_MAX`] cells.
    WindowSizeTooLarge { width: u32, height: u32, max: u32 },
}

impl fmt::Display for TreeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyItems { count, max } => {
                write!(f, "tree has {count} items, maximum is {max}")
            }
            Self::DepthExceeded { id, max } => {
                write!(f, "item {} exceeds maximum depth {max}", id.raw())
            }
            Self::DuplicateItemId { id } => {
                write!(f, "duplicate tree item id {}", id.raw())
            }
            Self::MissingParent { id, parent } => {
                write!(f, "item {} names missing parent {}", id.raw(), parent.raw())
            }
            Self::ParentCycle { id } => {
                write!(f, "item {} is part of a parent cycle", id.raw())
            }
            Self::FilterTooLong { bytes, max } => {
                write!(f, "filter is {bytes} bytes, maximum is {max}")
            }
            Self::SearchTooLong { bytes, max } => {
                write!(f, "search is {bytes} bytes, maximum is {max}")
            }
            Self::ItemNameTooLong { id, bytes, max } => {
                write!(
                    f,
                    "item {} name is {bytes} bytes, maximum is {max}",
                    id.raw()
                )
            }
            Self::ItemTextTooLong { id, bytes, max } => {
                write!(
                    f,
                    "item {} text is {bytes} bytes, maximum is {max}",
                    id.raw()
                )
            }
            Self::CommandTooLong { bytes, max } => {
                write!(f, "command is {bytes} bytes, maximum is {max}")
            }
            Self::TargetNameTooLong { bytes, max } => {
                write!(f, "target name is {bytes} bytes, maximum is {max}")
            }
            Self::WindowSizeTooLarge { width, height, max } => {
                write!(
                    f,
                    "window size {width}x{height} exceeds maximum {max}x{max}"
                )
            }
        }
    }
}

impl std::error::Error for TreeError {}

pub(crate) fn len_to_u32(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}
