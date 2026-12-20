use std::{error::Error, fmt};

/// The error of [`ControlText::try_new`]: the bytes hold a NUL.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InteriorNulError {
    /// The index of the first NUL.
    pub offset: usize,
}

impl fmt::Display for InteriorNulError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "control text contains NUL byte at offset {}",
            self.offset
        )
    }
}

impl Error for InteriorNulError {}

/// Bytes for a text field of a [`Notification`]: anything but NUL.
///
/// tmux's names and messages are bytes with no promise of UTF-8, and it keeps
/// them as C strings, so a NUL cannot be part of one. The writers copy the
/// bytes as they are. Only [`Notification::Message`] escapes its text.
///
/// [`Notification`]: crate::Notification
/// [`Notification::Message`]: crate::Notification::Message
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct ControlText<'src>(&'src [u8]);

impl<'src> ControlText<'src> {
    /// Wraps `bytes`, which must hold no NUL.
    ///
    /// ```
    /// use multiplexer_control::{ControlText, InteriorNulError};
    ///
    /// assert!(ControlText::try_new(b"edit \xff").is_ok());
    /// assert_eq!(
    ///     ControlText::try_new(b"a\0b"),
    ///     Err(InteriorNulError { offset: 1 }),
    /// );
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`InteriorNulError`] with the index of the first NUL.
    pub fn try_new(bytes: &'src [u8]) -> Result<Self, InteriorNulError> {
        if let Some(offset) = bytes.iter().position(|&byte| byte == 0) {
            return Err(InteriorNulError { offset });
        }
        Ok(Self(bytes))
    }

    pub const fn as_bytes(self) -> &'src [u8] {
        self.0
    }

    pub const fn len(self) -> usize {
        self.0.len()
    }

    pub const fn is_empty(self) -> bool {
        self.0.is_empty()
    }
}

impl<'src> TryFrom<&'src [u8]> for ControlText<'src> {
    type Error = InteriorNulError;

    fn try_from(bytes: &'src [u8]) -> Result<Self, Self::Error> {
        Self::try_new(bytes)
    }
}

impl<'src> TryFrom<&'src str> for ControlText<'src> {
    type Error = InteriorNulError;

    fn try_from(text: &'src str) -> Result<Self, Self::Error> {
        Self::try_new(text.as_bytes())
    }
}

impl AsRef<[u8]> for ControlText<'_> {
    fn as_ref(&self) -> &[u8] {
        self.0
    }
}
