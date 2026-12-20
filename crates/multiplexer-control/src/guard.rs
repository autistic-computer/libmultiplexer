use std::{fmt, num::TryFromIntError};

use crate::{
    decimal::{I64_DECIMAL_LEN_MAX, U32_DECIMAL_LEN_MAX, format_i64, format_u32},
    output::BufferTooSmall,
};

/// The longest line [`write_guard`] can write, in bytes.
pub const GUARD_LINE_LEN_MAX: usize =
    b"%error ".len() + I64_DECIMAL_LEN_MAX + 1 + U32_DECIMAL_LEN_MAX + 1 + 1 + 1;

const _: () = assert!(GUARD_LINE_LEN_MAX == 41);

/// Which of the three guard lines a [`Guard`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GuardKind {
    /// `%begin`: the reply to a command starts here.
    Begin,
    /// `%end`: the command succeeded and its reply ends here.
    End,
    /// `%error`: the command failed and its reply ends here.
    Error,
}

/// The time on a guard line, in seconds since the Unix epoch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct GuardTime(i64);

impl GuardTime {
    pub const fn new(seconds: i64) -> Self {
        Self(seconds)
    }

    pub const fn seconds(self) -> i64 {
        self.0
    }
}

impl TryFrom<u64> for GuardTime {
    type Error = TryFromIntError;

    fn try_from(seconds: u64) -> Result<Self, Self::Error> {
        Ok(Self(i64::try_from(seconds)?))
    }
}

impl fmt::Display for GuardTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The number tmux gives each command it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct CommandNumber(u32);

impl CommandNumber {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for CommandNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// How the command a guard line is about reached the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommandSource {
    /// Some other way than the client sending it. Written as `0`.
    Other,
    /// The control client sent it. Written as `1`.
    Control,
}

/// One `%begin`, `%end` or `%error` line.
///
/// A client matches an `%end` or `%error` to its `%begin` by the time and the
/// number, so give both lines of a reply the same ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Guard {
    pub kind: GuardKind,
    pub time: GuardTime,
    pub number: CommandNumber,
    pub source: CommandSource,
}

/// Write a guard line, newline included, and return its length.
///
/// ```
/// use multiplexer_control::{
///     CommandNumber, CommandSource, GUARD_LINE_LEN_MAX, Guard, GuardKind,
///     GuardTime, write_guard,
/// };
///
/// let end = Guard {
///     kind: GuardKind::End,
///     time: GuardTime::new(1_363_006_971),
///     number: CommandNumber::new(2),
///     source: CommandSource::Other,
/// };
/// let mut line = [0u8; GUARD_LINE_LEN_MAX];
/// let len = write_guard(&end, &mut line)?;
/// assert_eq!(&line[..len], b"%end 1363006971 2 0\n");
/// # Ok::<(), multiplexer_control::BufferTooSmall>(())
/// ```
///
/// # Errors
///
/// Returns [`BufferTooSmall`] and leaves `output` untouched when the line does
/// not fit. A buffer of [`GUARD_LINE_LEN_MAX`] bytes always fits.
pub fn write_guard(guard: &Guard, output: &mut [u8]) -> Result<usize, BufferTooSmall> {
    let prefix: &[u8] = match guard.kind {
        GuardKind::Begin => b"%begin ",
        GuardKind::End => b"%end ",
        GuardKind::Error => b"%error ",
    };
    let flag = match guard.source {
        CommandSource::Other => b'0',
        CommandSource::Control => b'1',
    };
    let mut time_buf = [0u8; I64_DECIMAL_LEN_MAX];
    let mut number_buf = [0u8; U32_DECIMAL_LEN_MAX];
    let time = format_i64(guard.time.seconds(), &mut time_buf);
    let number = format_u32(guard.number.raw(), &mut number_buf);

    let required = prefix.len() + time.len() + 1 + number.len() + 1 + 1 + 1;
    let available = output.len();
    if available < required {
        return Err(BufferTooSmall {
            required,
            available,
        });
    }

    let mut pos = 0usize;
    output[pos..pos + prefix.len()].copy_from_slice(prefix);
    pos += prefix.len();
    output[pos..pos + time.len()].copy_from_slice(time);
    pos += time.len();
    output[pos] = b' ';
    pos += 1;
    output[pos..pos + number.len()].copy_from_slice(number);
    pos += number.len();
    output[pos] = b' ';
    pos += 1;
    output[pos] = flag;
    pos += 1;
    output[pos] = b'\n';
    pos += 1;
    assert_eq!(pos, required);
    assert_eq!(output[pos - 1], b'\n');
    Ok(required)
}
