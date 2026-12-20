use multiplexer_text::push_display;

use super::{FormatVariable, VariableView};

/// Key-binding row metadata exposed to `list-keys -F` format variables.
///
/// Attached to [`FormatTarget::key`] when formatting key bindings.
///
/// [`FormatTarget::key`]: crate::FormatTarget::key
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyFormatContext<'a> {
    /// Count of `-N` flags (`#{notes_only}`).
    pub notes_only: u32,
    /// Whether any listed binding repeats (`#{key_has_repeat}`).
    pub has_repeat: bool,
    /// Display width of the widest formatted key (`#{key_string_width}`).
    pub key_string_width: u32,
    /// Display width of the widest table name (`#{key_table_width}`).
    pub key_table_width: u32,
    /// Whether this binding repeats (`#{key_repeat}`).
    pub repeat: bool,
    /// Binding note text (`#{key_note}`).
    pub note: &'a [u8],
    /// Formatted prefix key (`#{key_prefix}`).
    pub prefix: &'a [u8],
    /// Key table name (`#{key_table}`).
    pub table: &'a [u8],
    /// Formatted key name (`#{key_string}`).
    pub key_string: &'a [u8],
    /// Formatted bound command (`#{key_command}`).
    pub command: &'a [u8],
}

pub(crate) const VARIABLES: &[FormatVariable] = &[
    FormatVariable {
        name: b"notes_only",
        eval: notes_only,
    },
    FormatVariable {
        name: b"key_has_repeat",
        eval: key_has_repeat,
    },
    FormatVariable {
        name: b"key_string_width",
        eval: key_string_width,
    },
    FormatVariable {
        name: b"key_table_width",
        eval: key_table_width,
    },
    FormatVariable {
        name: b"key_repeat",
        eval: key_repeat,
    },
    FormatVariable {
        name: b"key_note",
        eval: key_note,
    },
    FormatVariable {
        name: b"key_prefix",
        eval: key_prefix,
    },
    FormatVariable {
        name: b"key_table",
        eval: key_table,
    },
    FormatVariable {
        name: b"key_string",
        eval: key_string,
    },
    FormatVariable {
        name: b"key_command",
        eval: key_command,
    },
];

fn notes_only(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(key) = view.target.key {
        push_display(out, key.notes_only);
    }
}

fn key_has_repeat(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(key) = view.target.key {
        out.push(if key.has_repeat { b'1' } else { b'0' });
    }
}

fn key_string_width(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(key) = view.target.key {
        push_display(out, key.key_string_width);
    }
}

fn key_table_width(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(key) = view.target.key {
        push_display(out, key.key_table_width);
    }
}

fn key_repeat(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(key) = view.target.key {
        out.push(if key.repeat { b'1' } else { b'0' });
    }
}

fn key_note(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(key) = view.target.key {
        out.extend_from_slice(key.note);
    }
}

fn key_prefix(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(key) = view.target.key {
        out.extend_from_slice(key.prefix);
    }
}

fn key_table(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(key) = view.target.key {
        out.extend_from_slice(key.table);
    } else if let Some(table) = view.target.key_table {
        out.extend_from_slice(table);
    }
}

fn key_string(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(key) = view.target.key {
        out.extend_from_slice(key.key_string);
    }
}

fn key_command(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(key) = view.target.key {
        out.extend_from_slice(key.command);
    }
}
