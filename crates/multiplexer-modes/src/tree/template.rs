use crate::tree::limits::{COMMAND_BYTES_MAX, TreeError, len_to_u32};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
}

/// Replace tmux command template placeholders with `replacement`.
///
/// Matches tmux's `cmd_template_replace` for template index 1:
///
/// - `%%` (first occurrence only) escapes `'` as `'\''`, for single-quoted
///   arguments.
/// - `%%%` (first occurrence only, sharing the one-shot flag with `%%`)
///   prefixes `"`, `\`, `$`, `;`, and `~` with `\`, for double-quoted
///   arguments.
/// - `%1` (every occurrence) inserts `replacement` verbatim.
/// - `%1%` (every occurrence) applies the same double-quote escaping as `%%%`.
///
/// ```
/// use multiplexer_modes::tree::replace_template;
///
/// assert_eq!(
///     replace_template(b"switch-client -Zt '%%'", b"=a'b:0.")?,
///     b"switch-client -Zt '=a'\\''b:0.'",
/// );
/// assert_eq!(
///     replace_template(b"echo '%%' '%%'", b"x")?,
///     b"echo 'x' '%%'",
/// );
/// assert_eq!(
///     replace_template(b"cmd %1 \"%1%\"", b"a$b")?,
///     b"cmd a$b \"a\\$b\"",
/// );
/// # Ok::<(), multiplexer_modes::tree::TreeError>(())
/// ```
///
/// # Errors
///
/// Returns [`TreeError::CommandTooLong`] if the template or expanded command
/// exceeds [`COMMAND_BYTES_MAX`] bytes.
pub fn replace_template(template: &[u8], replacement: &[u8]) -> Result<Vec<u8>, TreeError> {
    if !template.contains(&b'%') {
        check_len(template.len())?;
        return Ok(template.to_vec());
    }
    let mut output = Vec::with_capacity(template.len());
    let mut index = 0usize;
    let mut replaced = false;
    while index < template.len() {
        let byte = template[index];
        index += 1;
        if byte == b'%'
            && let Some((quote, next_index)) = match_placeholder(template, index, &mut replaced)
        {
            index = next_index;
            append_quoted(&mut output, replacement, quote)?;
            continue;
        }
        check_len(output.len().saturating_add(1))?;
        output.push(byte);
    }
    Ok(output)
}

fn match_placeholder(template: &[u8], index: usize, replaced: &mut bool) -> Option<(Quote, usize)> {
    let &next = template.get(index)?;
    if next == b'1' {
        if template.get(index + 1) == Some(&b'%') {
            Some((Quote::Double, index + 2))
        } else {
            Some((Quote::None, index + 1))
        }
    } else if next == b'%' && !*replaced {
        *replaced = true;
        if template.get(index + 1) == Some(&b'%') {
            Some((Quote::Double, index + 2))
        } else {
            Some((Quote::Single, index + 1))
        }
    } else {
        None
    }
}

fn append_quoted(output: &mut Vec<u8>, replacement: &[u8], quote: Quote) -> Result<(), TreeError> {
    for &byte in replacement {
        match quote {
            Quote::Single if byte == b'\'' => {
                check_len(output.len().saturating_add(4))?;
                output.extend_from_slice(b"'\\''");
            }
            Quote::Double if matches!(byte, b'"' | b'\\' | b'$' | b';' | b'~') => {
                check_len(output.len().saturating_add(2))?;
                output.push(b'\\');
                output.push(byte);
            }
            Quote::None | Quote::Single | Quote::Double => {
                check_len(output.len().saturating_add(1))?;
                output.push(byte);
            }
        }
    }
    Ok(())
}

fn check_len(len: usize) -> Result<(), TreeError> {
    let bytes = len_to_u32(len);
    if bytes > COMMAND_BYTES_MAX {
        return Err(TreeError::CommandTooLong {
            bytes,
            max: COMMAND_BYTES_MAX,
        });
    }
    Ok(())
}
