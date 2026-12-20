use std::{fmt, io::Write as _};

/// Appends the text `value` displays as to `output`.
///
/// Pass [`format_args!`] to append several values and literal text in one
/// call. Nothing is allocated beyond what `output` needs to grow.
///
/// ```
/// use multiplexer_text::push_display;
///
/// let mut target = b"select-pane -t %".to_vec();
/// push_display(&mut target, 7);
/// push_display(&mut target, format_args!(" -T {}", "logs"));
/// assert_eq!(target, b"select-pane -t %7 -T logs");
/// ```
///
/// # Panics
///
/// Panics if the [`Display`](fmt::Display) implementation of `value` returns
/// an error, which no implementation in `std` does.
pub fn push_display(output: &mut Vec<u8>, value: impl fmt::Display) {
    write!(output, "{value}").expect("a Vec<u8> takes every write, so only Display can fail");
}
