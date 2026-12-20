use std::{fmt, num::NonZeroU32};

const _: () = assert!(size_of::<usize>() >= size_of::<u32>());
const _: () = assert!(size_of::<Option<SessionSlot>>() == 4);
const _: () = assert!(size_of::<Option<SessionGroupSlot>>() == 4);
const _: () = assert!(size_of::<Option<WindowSlot>>() == 4);
const _: () = assert!(size_of::<Option<LinkSlot>>() == 4);
const _: () = assert!(size_of::<Option<PaneSlot>>() == 4);
const _: () = assert!(size_of::<Option<ClientSlot>>() == 4);

/// A session id, which tmux writes as `$3`.
///
/// [`State::allocate_session_id`] hands out ids in strictly increasing order
/// and never reuses one.
///
/// ```
/// use multiplexer_state::SessionId;
///
/// assert_eq!(SessionId::new(3).to_string(), "$3");
/// ```
///
/// [`State::allocate_session_id`]: crate::State::allocate_session_id
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct SessionId(pub(crate) u32);

impl SessionId {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "${}", self.0)
    }
}

/// A window id, which tmux writes as `@3`.
///
/// [`State::allocate_window_id`] hands out ids in strictly increasing order
/// and never reuses one.
///
/// [`State::allocate_window_id`]: crate::State::allocate_window_id
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct WindowId(pub(crate) u32);

impl WindowId {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for WindowId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "@{}", self.0)
    }
}

/// A pane id, which tmux writes as `%3`.
///
/// [`State::allocate_pane_id`] hands out ids in strictly increasing order and
/// never reuses one.
///
/// [`State::allocate_pane_id`]: crate::State::allocate_pane_id
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct PaneId(pub(crate) u32);

impl PaneId {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for PaneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "%{}", self.0)
    }
}

/// A client id, formatted by `Display` as `c3`.
///
/// [`State::allocate_client_id`] hands out ids in strictly increasing order
/// and never reuses one.
///
/// [`State::allocate_client_id`]: crate::State::allocate_client_id
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct ClientId(pub(crate) u32);

impl ClientId {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for ClientId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "c{}", self.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub(crate) struct SessionSlot(NonZeroU32);

impl SessionSlot {
    pub(crate) fn from_index(index: u32) -> Self {
        let one_based = index
            .checked_add(1)
            .expect("session slot index fits in u32");
        Self(NonZeroU32::new(one_based).expect("one-based slot index is non-zero"))
    }

    pub(crate) const fn index(self) -> u32 {
        self.0.get() - 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub(crate) struct SessionGroupSlot(NonZeroU32);

impl SessionGroupSlot {
    pub(crate) fn from_index(index: u32) -> Self {
        let one_based = index
            .checked_add(1)
            .expect("session group slot index fits in u32");
        Self(NonZeroU32::new(one_based).expect("one-based slot index is non-zero"))
    }

    pub(crate) const fn index(self) -> u32 {
        self.0.get() - 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub(crate) struct WindowSlot(NonZeroU32);

impl WindowSlot {
    pub(crate) fn from_index(index: u32) -> Self {
        let one_based = index.checked_add(1).expect("window slot index fits in u32");
        Self(NonZeroU32::new(one_based).expect("one-based slot index is non-zero"))
    }

    pub(crate) const fn index(self) -> u32 {
        self.0.get() - 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub(crate) struct LinkSlot(NonZeroU32);

impl LinkSlot {
    pub(crate) fn from_index(index: u32) -> Self {
        let one_based = index.checked_add(1).expect("link slot index fits in u32");
        Self(NonZeroU32::new(one_based).expect("one-based slot index is non-zero"))
    }

    pub(crate) const fn index(self) -> u32 {
        self.0.get() - 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub(crate) struct PaneSlot(NonZeroU32);

impl PaneSlot {
    pub(crate) fn from_index(index: u32) -> Self {
        let one_based = index.checked_add(1).expect("pane slot index fits in u32");
        Self(NonZeroU32::new(one_based).expect("one-based slot index is non-zero"))
    }

    pub(crate) const fn index(self) -> u32 {
        self.0.get() - 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub(crate) struct ClientSlot(NonZeroU32);

impl ClientSlot {
    pub(crate) fn from_index(index: u32) -> Self {
        let one_based = index.checked_add(1).expect("client slot index fits in u32");
        Self(NonZeroU32::new(one_based).expect("one-based slot index is non-zero"))
    }

    pub(crate) const fn index(self) -> u32 {
        self.0.get() - 1
    }
}
