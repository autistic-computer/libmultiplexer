use std::cmp::Ordering;

/// Field used to order sibling items in a [`Tree`].
///
/// Pass an initial order in [`TreeConfig::sort_order`] or press `O` to step
/// through a chooser's [`ChooserKind::sort_cycle`]. When an order does not
/// apply to an item's [`SortKeys`] variant, comparison falls back to raw byte
/// order of the item name (or pane title), except [`SortOrder::Order`].
///
/// [`Tree`]: crate::tree::Tree
/// [`TreeConfig::sort_order`]: crate::tree::TreeConfig::sort_order
/// [`ChooserKind::sort_cycle`]: crate::tree::ChooserKind::sort_cycle
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SortOrder {
    /// Most recent activity first for sessions, windows, and clients;
    /// ascending `active_point` for panes.
    Activity,
    /// Ascending creation timestamp (or pane id), and newest paste buffer
    /// first by descending `order`.
    Creation,
    /// Ascending numeric index (session id, window index, or pane index).
    /// Also accepted as `"key"` by [`SortOrder::parse`].
    Index,
    /// Key modifier order from tmux's sort vocabulary; unused by tree
    /// choosers.
    Modifier,
    /// Lexicographic byte order on item name or pane title. Also accepted as
    /// `"title"` by [`SortOrder::parse`].
    Name,
    /// Original order passed to [`Tree::rebuild`], ignoring [`SortKeys`].
    ///
    /// [`Tree::rebuild`]: crate::tree::Tree::rebuild
    Order,
    /// Cell area (`width * height`) for windows and panes, byte size for
    /// buffers, and width then height for clients.
    Size,
    /// Floating pane `z_index`, ascending.
    Z,
}

impl SortOrder {
    /// Parses an ASCII case-insensitive tmux `-O` sort name.
    ///
    /// Accepts `"key"` as an alias for [`SortOrder::Index`] and `"title"` as
    /// an alias for [`SortOrder::Name`].
    ///
    /// ```
    /// use multiplexer_modes::tree::SortOrder;
    ///
    /// assert_eq!(SortOrder::parse(b"KEY"), Some(SortOrder::Index));
    /// assert_eq!(SortOrder::parse(b"title"), Some(SortOrder::Name));
    /// assert_eq!(SortOrder::parse(b"unknown"), None);
    /// ```
    pub fn parse(input: &[u8]) -> Option<Self> {
        if input.eq_ignore_ascii_case(b"activity") {
            Some(Self::Activity)
        } else if input.eq_ignore_ascii_case(b"creation") {
            Some(Self::Creation)
        } else if input.eq_ignore_ascii_case(b"index") || input.eq_ignore_ascii_case(b"key") {
            Some(Self::Index)
        } else if input.eq_ignore_ascii_case(b"modifier") {
            Some(Self::Modifier)
        } else if input.eq_ignore_ascii_case(b"name") || input.eq_ignore_ascii_case(b"title") {
            Some(Self::Name)
        } else if input.eq_ignore_ascii_case(b"order") {
            Some(Self::Order)
        } else if input.eq_ignore_ascii_case(b"size") {
            Some(Self::Size)
        } else if input.eq_ignore_ascii_case(b"z") {
            Some(Self::Z)
        } else {
            None
        }
    }

    /// Returns the lowercase tmux sort name shown in preview titles.
    pub const fn as_bytes(self) -> &'static [u8] {
        match self {
            Self::Activity => b"activity",
            Self::Creation => b"creation",
            Self::Index => b"index",
            Self::Modifier => b"modifier",
            Self::Name => b"name",
            Self::Order => b"order",
            Self::Size => b"size",
            Self::Z => b"z",
        }
    }
}

/// Whether a [`SortOrder`] runs forward or reversed (`r` key).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SortDirection {
    Normal,
    Reversed,
}

impl SortDirection {
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Normal => Self::Reversed,
            Self::Reversed => Self::Normal,
        }
    }
}

/// Sortable attributes carried by an [`ItemInput`].
///
/// Sibling items of the same variant are compared according to the active
/// [`SortOrder`] and [`SortDirection`], breaking ties by raw byte order of
/// `name` (or `title` for panes). Items of different variants compare equal.
///
/// [`ItemInput`]: crate::tree::ItemInput
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SortKeys {
    /// No sort keys; items compare equal under every order except
    /// [`SortOrder::Order`].
    None,
    Session {
        id: u32,
        creation: u64,
        activity: u64,
        name: Vec<u8>,
    },
    Window {
        index: u32,
        creation: u64,
        activity: u64,
        width: u32,
        height: u32,
        name: Vec<u8>,
    },
    Pane {
        index: u32,
        id: u32,
        /// Activity counter compared ascending under [`SortOrder::Activity`].
        active_point: u64,
        width: u32,
        height: u32,
        z_index: u32,
        title: Vec<u8>,
    },
    Buffer {
        /// Paste buffer sequence number; higher values sort first under
        /// [`SortOrder::Creation`].
        order: u32,
        size: u64,
        name: Vec<u8>,
    },
    Client {
        width: u32,
        height: u32,
        creation: u64,
        activity: u64,
        name: Vec<u8>,
    },
}

pub(crate) fn next_sort_order(
    current: Option<SortOrder>,
    cycle: &[SortOrder],
) -> Option<SortOrder> {
    let first = *cycle.first()?;
    let Some(cur) = current else {
        return Some(first);
    };
    let Some(pos) = cycle.iter().position(|&candidate| candidate == cur) else {
        return Some(first);
    };
    Some(cycle.get(pos + 1).copied().unwrap_or(first))
}

pub(crate) fn compare_sort_keys(
    left: &SortKeys,
    right: &SortKeys,
    order: SortOrder,
    direction: SortDirection,
) -> Ordering {
    let base = match left {
        SortKeys::None => Ordering::Equal,
        SortKeys::Session { .. } => compare_sessions(left, right, order),
        SortKeys::Window { .. } => compare_windows(left, right, order),
        SortKeys::Pane { .. } => compare_panes(left, right, order),
        SortKeys::Buffer { .. } => compare_buffers(left, right, order),
        SortKeys::Client { .. } => compare_clients(left, right, order),
    };
    match direction {
        SortDirection::Normal => base,
        SortDirection::Reversed => base.reverse(),
    }
}

fn compare_sessions(left: &SortKeys, right: &SortKeys, order: SortOrder) -> Ordering {
    let (
        SortKeys::Session {
            id: a_id,
            creation: a_creation,
            activity: a_activity,
            name: a_name,
        },
        SortKeys::Session {
            id: b_id,
            creation: b_creation,
            activity: b_activity,
            name: b_name,
        },
    ) = (left, right)
    else {
        return Ordering::Equal;
    };
    compare_session(
        (*a_id, *a_creation, *a_activity, a_name),
        (*b_id, *b_creation, *b_activity, b_name),
        order,
    )
}

fn compare_windows(left: &SortKeys, right: &SortKeys, order: SortOrder) -> Ordering {
    let (
        SortKeys::Window {
            index: a_idx,
            creation: a_creation,
            activity: a_activity,
            width: a_w,
            height: a_h,
            name: a_name,
        },
        SortKeys::Window {
            index: b_idx,
            creation: b_creation,
            activity: b_activity,
            width: b_w,
            height: b_h,
            name: b_name,
        },
    ) = (left, right)
    else {
        return Ordering::Equal;
    };
    compare_window(
        (*a_idx, *a_creation, *a_activity, *a_w, *a_h, a_name),
        (*b_idx, *b_creation, *b_activity, *b_w, *b_h, b_name),
        order,
    )
}

fn compare_panes(left: &SortKeys, right: &SortKeys, order: SortOrder) -> Ordering {
    let (
        SortKeys::Pane {
            index: a_idx,
            id: a_id,
            active_point: a_act,
            width: a_w,
            height: a_h,
            z_index: a_z,
            title: a_title,
        },
        SortKeys::Pane {
            index: b_idx,
            id: b_id,
            active_point: b_act,
            width: b_w,
            height: b_h,
            z_index: b_z,
            title: b_title,
        },
    ) = (left, right)
    else {
        return Ordering::Equal;
    };
    compare_pane(
        (*a_idx, *a_id, *a_act, *a_w, *a_h, *a_z, a_title),
        (*b_idx, *b_id, *b_act, *b_w, *b_h, *b_z, b_title),
        order,
    )
}

fn compare_buffers(left: &SortKeys, right: &SortKeys, order: SortOrder) -> Ordering {
    let (
        SortKeys::Buffer {
            order: a_ord,
            size: a_size,
            name: a_name,
        },
        SortKeys::Buffer {
            order: b_ord,
            size: b_size,
            name: b_name,
        },
    ) = (left, right)
    else {
        return Ordering::Equal;
    };
    compare_buffer((*a_ord, *a_size, a_name), (*b_ord, *b_size, b_name), order)
}

fn compare_clients(left: &SortKeys, right: &SortKeys, order: SortOrder) -> Ordering {
    let (
        SortKeys::Client {
            width: a_w,
            height: a_h,
            creation: a_creation,
            activity: a_activity,
            name: a_name,
        },
        SortKeys::Client {
            width: b_w,
            height: b_h,
            creation: b_creation,
            activity: b_activity,
            name: b_name,
        },
    ) = (left, right)
    else {
        return Ordering::Equal;
    };
    compare_client(
        (*a_w, *a_h, *a_creation, *a_activity, a_name),
        (*b_w, *b_h, *b_creation, *b_activity, b_name),
        order,
    )
}

fn compare_session(
    a: (u32, u64, u64, &[u8]),
    b: (u32, u64, u64, &[u8]),
    order: SortOrder,
) -> Ordering {
    let primary = match order {
        SortOrder::Index => a.0.cmp(&b.0),
        SortOrder::Creation => a.1.cmp(&b.1),
        SortOrder::Activity => b.2.cmp(&a.2),
        SortOrder::Name => a.3.cmp(b.3),
        SortOrder::Modifier | SortOrder::Order | SortOrder::Size | SortOrder::Z => Ordering::Equal,
    };
    primary.then_with(|| a.3.cmp(b.3))
}

fn compare_window(
    a: (u32, u64, u64, u32, u32, &[u8]),
    b: (u32, u64, u64, u32, u32, &[u8]),
    order: SortOrder,
) -> Ordering {
    let primary = match order {
        SortOrder::Index => a.0.cmp(&b.0),
        SortOrder::Creation => a.1.cmp(&b.1),
        SortOrder::Activity => b.2.cmp(&a.2),
        SortOrder::Name => a.5.cmp(b.5),
        SortOrder::Size => {
            let area_a = u64::from(a.3).saturating_mul(u64::from(a.4));
            let area_b = u64::from(b.3).saturating_mul(u64::from(b.4));
            area_a.cmp(&area_b)
        }
        SortOrder::Modifier | SortOrder::Order | SortOrder::Z => Ordering::Equal,
    };
    primary.then_with(|| a.5.cmp(b.5))
}

fn compare_pane(
    a: (u32, u32, u64, u32, u32, u32, &[u8]),
    b: (u32, u32, u64, u32, u32, u32, &[u8]),
    order: SortOrder,
) -> Ordering {
    let primary = match order {
        SortOrder::Activity => a.2.cmp(&b.2),
        SortOrder::Creation => a.1.cmp(&b.1),
        SortOrder::Size => {
            let area_a = u64::from(a.3).saturating_mul(u64::from(a.4));
            let area_b = u64::from(b.3).saturating_mul(u64::from(b.4));
            area_a.cmp(&area_b)
        }
        SortOrder::Index => a.0.cmp(&b.0),
        SortOrder::Name => a.6.cmp(b.6),
        SortOrder::Z => a.5.cmp(&b.5),
        SortOrder::Modifier | SortOrder::Order => Ordering::Equal,
    };
    primary.then_with(|| a.6.cmp(b.6))
}

fn compare_buffer(a: (u32, u64, &[u8]), b: (u32, u64, &[u8]), order: SortOrder) -> Ordering {
    let primary = match order {
        SortOrder::Name => a.2.cmp(b.2),
        SortOrder::Creation => b.0.cmp(&a.0),
        SortOrder::Size => a.1.cmp(&b.1),
        SortOrder::Activity
        | SortOrder::Index
        | SortOrder::Modifier
        | SortOrder::Order
        | SortOrder::Z => Ordering::Equal,
    };
    primary.then_with(|| a.2.cmp(b.2))
}

fn compare_client(
    a: (u32, u32, u64, u64, &[u8]),
    b: (u32, u32, u64, u64, &[u8]),
    order: SortOrder,
) -> Ordering {
    let primary = match order {
        SortOrder::Name => a.4.cmp(b.4),
        SortOrder::Size => a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)),
        SortOrder::Creation => a.2.cmp(&b.2),
        SortOrder::Activity => b.3.cmp(&a.3),
        SortOrder::Index | SortOrder::Modifier | SortOrder::Order | SortOrder::Z => Ordering::Equal,
    };
    primary.then_with(|| a.4.cmp(b.4))
}
