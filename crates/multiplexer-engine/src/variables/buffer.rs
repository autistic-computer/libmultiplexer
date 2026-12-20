use multiplexer_state::buffers::{self, Buffer};
use multiplexer_text::push_display;

use super::{FormatVariable, VariableView};

pub(crate) const VARIABLES: &[FormatVariable] = &[
    FormatVariable {
        name: b"buffer_created",
        eval: buffer_created,
    },
    FormatVariable {
        name: b"buffer_full",
        eval: buffer_full,
    },
    FormatVariable {
        name: b"buffer_name",
        eval: buffer_name,
    },
    FormatVariable {
        name: b"buffer_sample",
        eval: buffer_sample,
    },
    FormatVariable {
        name: b"buffer_size",
        eval: buffer_size,
    },
];

fn resolve_buffer<'a>(view: &'a VariableView<'_>) -> Option<Buffer<'a>> {
    match view.target.buffer {
        Some(name) => view.buffers.get_name(name),
        None => view.buffers.top(),
    }
}

fn c_string_prefix(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|&byte| byte == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

fn buffer_created(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(buffer) = resolve_buffer(view)
        && buffer.created != 0
    {
        push_display(out, buffer.created);
    }
}

fn buffer_full(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(buffer) = resolve_buffer(view) {
        view.mark_present();
        out.extend_from_slice(c_string_prefix(buffer.data));
    }
}

fn buffer_name(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(buffer) = resolve_buffer(view) {
        view.mark_present();
        out.extend_from_slice(buffer.name);
    }
}

fn buffer_sample(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(buffer) = resolve_buffer(view) {
        view.mark_present();
        out.extend_from_slice(&buffers::make_sample(buffer.data));
    }
}

fn buffer_size(view: &VariableView<'_>, out: &mut Vec<u8>) {
    if let Some(buffer) = resolve_buffer(view) {
        push_display(out, buffer.data.len());
    }
}
