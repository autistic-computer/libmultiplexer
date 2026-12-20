use multiplexer_text::vis;

const DEFAULT_SHELL: &[u8] = b"/bin/sh";

pub(crate) fn check_name(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    text.chars().all(|ch| {
        if ch.is_ascii() {
            ('\x20'..='\x7e').contains(&ch)
        } else {
            true
        }
    })
}

pub(crate) fn clean_name_into(bytes: &[u8], out: &mut Vec<u8>) {
    out.reserve(bytes.len());
    for &byte in bytes {
        if byte == b'\\' {
            out.push(b'\\');
        }
        out.push(byte);
    }
}

pub(crate) fn clean_name(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    clean_name_into(bytes, &mut out);
    out
}

pub(crate) fn clean_untrusted_name(bytes: &[u8]) -> Option<Vec<u8>> {
    if !check_name(bytes) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len());
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'#' && bytes.get(index + 1) == Some(&b'(') {
            out.push(b'_');
        } else {
            if byte == b'\\' {
                out.push(b'\\');
            }
            out.push(byte);
        }
    }
    Some(out)
}

pub(crate) fn default_window_name(arguments: &[Vec<u8>]) -> Vec<u8> {
    if arguments.is_empty() {
        return parse_window_name(DEFAULT_SHELL);
    }
    let mut joined = Vec::new();
    for (index, part) in arguments.iter().enumerate() {
        if index > 0 {
            joined.push(b' ');
        }
        vis::escape_into(part, &mut joined);
    }
    parse_window_name(&joined)
}

pub(crate) fn parse_window_name_into(input: &[u8], out: &mut Vec<u8>) {
    let mut slice = input.strip_prefix(b"\"").unwrap_or(input);
    if let Some(quote) = slice.iter().position(|&byte| byte == b'"') {
        slice = &slice[..quote];
    }
    if let Some(rest) = slice.strip_prefix(b"exec ") {
        slice = rest;
    }
    while let Some(&first) = slice.first() {
        if first == b' ' || first == b'-' {
            slice = &slice[1..];
        } else {
            break;
        }
    }
    if let Some(space) = slice.iter().position(|&byte| byte == b' ') {
        slice = &slice[..space];
    }
    let mut end = slice.len();
    while end > 1 {
        let byte = slice[end - 1];
        if byte.is_ascii_alphanumeric() || byte.is_ascii_punctuation() {
            break;
        }
        end -= 1;
    }
    let trimmed = &slice[..end];
    let named = if trimmed.starts_with(b"/") {
        basename(trimmed)
    } else {
        trimmed
    };
    if check_name(named) {
        clean_name_into(named, out);
    }
}

pub(crate) fn parse_window_name(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    parse_window_name_into(input, &mut out);
    out
}

fn basename(path: &[u8]) -> &[u8] {
    let mut end = path.len();
    while end > 0 && path[end - 1] == b'/' {
        end -= 1;
    }
    if end == 0 {
        return b"/";
    }
    let stem = &path[..end];
    match stem.iter().rposition(|&byte| byte == b'/') {
        Some(slash) => &stem[slash + 1..],
        None => stem,
    }
}
