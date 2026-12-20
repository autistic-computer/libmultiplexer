use crate::{JSON_DEPTH_MAX, WINDOW_PANES_MAX};

const ERROR_CONTEXT_BYTES: usize = 8;
const V2_WRAPPER_TOKENS: u32 = 12;
const V2_PANE_TOKENS_MAX: u32 = 59;
const V2_NODE_TOKENS_MAX: u32 = 40;
const V2_BINARY_DUMP_TOKENS_MAX: u32 = V2_WRAPPER_TOKENS
    + WINDOW_PANES_MAX * V2_PANE_TOKENS_MAX
    + (WINDOW_PANES_MAX - 1) * (V2_NODE_TOKENS_MAX + 1)
    + 1;
const JSON_TOKENS_MAX_U32: u32 = 131_072;
const JSON_TOKENS_MAX: usize = 131_072;

const _: () = assert!(JSON_TOKENS_MAX_U32 >= V2_BINARY_DUMP_TOKENS_MAX);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum JsonValue<'a> {
    String(&'a [u8]),
    Number(i64),
    Boolean(bool),
    Object(Vec<(&'a [u8], JsonValue<'a>)>),
    Array(Vec<JsonValue<'a>>),
}

impl<'a> JsonValue<'a> {
    pub(crate) fn find(&self, key: &[u8]) -> Option<&JsonValue<'a>> {
        let Self::Object(fields) = self else {
            return None;
        };
        fields
            .iter()
            .find_map(|(name, value)| (*name == key).then_some(value))
    }

    fn field(&self, key: &str, expected: &str) -> Result<&JsonValue<'a>, Vec<u8>> {
        let value = self
            .find(key.as_bytes())
            .ok_or_else(|| format!("key \"{key}\" not found").into_bytes())?;
        if value.kind_label() == expected {
            Ok(value)
        } else {
            Err(format!("key \"{key}\" expected {expected}").into_bytes())
        }
    }

    const fn kind_label(&self) -> &'static str {
        match self {
            Self::String(_) => "a string",
            Self::Number(_) => "a number",
            Self::Boolean(_) => "a boolean",
            Self::Object(_) => "an object",
            Self::Array(_) => "an array",
        }
    }

    pub(crate) fn string(&self, key: &str) -> Result<&'a [u8], Vec<u8>> {
        match self.field(key, "a string")? {
            Self::String(raw) => Ok(raw),
            _ => unreachable!("field checked string kind"),
        }
    }

    pub(crate) fn number(&self, key: &str) -> Result<i64, Vec<u8>> {
        match self.field(key, "a number")? {
            Self::Number(num) => Ok(*num),
            _ => unreachable!("field checked number kind"),
        }
    }

    pub(crate) fn boolean(&self, key: &str) -> Result<bool, Vec<u8>> {
        match self.field(key, "a boolean")? {
            Self::Boolean(flag) => Ok(*flag),
            _ => unreachable!("field checked boolean kind"),
        }
    }

    pub(crate) fn object(&self, key: &str) -> Result<&JsonValue<'a>, Vec<u8>> {
        self.field(key, "an object")
    }

    pub(crate) fn array(&self, key: &str) -> Result<&[JsonValue<'a>], Vec<u8>> {
        match self.field(key, "an array")? {
            Self::Array(items) => Ok(items),
            _ => unreachable!("field checked array kind"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TokenKind {
    OpenObject,
    CloseObject,
    OpenArray,
    CloseArray,
    Comma,
    Colon,
    Quote,
    Value,
    Eof,
}

#[derive(Clone, Copy, Debug)]
struct Token {
    kind: TokenKind,
    offset: usize,
    len: usize,
}

pub(crate) fn c_string_prefix(input: &[u8]) -> &[u8] {
    match input.iter().position(|&b| b == 0) {
        Some(end) => &input[..end],
        None => input,
    }
}

pub(crate) const fn is_c_space(byte: u8) -> bool {
    byte == b' ' || (byte >= 9 && byte <= 13)
}

const fn is_json_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

const fn is_bare_delimiter(byte: u8) -> bool {
    matches!(byte, b']' | b'}' | b',') || is_c_space(byte)
}

pub(crate) fn fail_at(input: &[u8], reason: &str, offset: usize) -> Vec<u8> {
    let rest = &input[offset.min(input.len())..];
    if rest.is_empty() {
        return reason.as_bytes().to_vec();
    }
    let shown = &rest[..rest.len().min(ERROR_CONTEXT_BYTES)];
    let mut out = Vec::with_capacity(reason.len() + 2 + shown.len() + 3);
    out.extend_from_slice(reason.as_bytes());
    out.extend_from_slice(b": ");
    out.extend_from_slice(shown);
    if rest.len() > ERROR_CONTEXT_BYTES {
        out.extend_from_slice(b"...");
    }
    out
}

pub(crate) fn parse_value(input: &[u8]) -> Result<JsonValue<'_>, Vec<u8>> {
    if input.is_empty() {
        return Err(b"empty input".to_vec());
    }
    let tokens = tokenize(input)?;
    let mut parser = Parser {
        input,
        tokens: &tokens,
        cursor: 0,
    };
    if parser.peek().kind != TokenKind::OpenObject {
        return Err(parser.fail("expected object", parser.peek().offset));
    }
    let value = parser.parse_root_object()?;
    if parser.peek().kind != TokenKind::Eof {
        return Err(parser.fail("unexpected trailing data", parser.peek().offset));
    }
    Ok(value)
}

fn tokenize(input: &[u8]) -> Result<Vec<Token>, Vec<u8>> {
    let mut tokens = Vec::new();
    let mut in_string = false;
    let mut cursor = 0_usize;
    let mut last_loc = 0_usize;
    while cursor < input.len() {
        let loc = cursor;
        last_loc = loc;
        let byte = input[cursor];
        let kind = if in_string && byte != b'"' {
            TokenKind::Value
        } else {
            match byte {
                b if is_json_space(b) => {
                    cursor += 1;
                    continue;
                }
                b'{' => TokenKind::OpenObject,
                b'}' => TokenKind::CloseObject,
                b'[' => TokenKind::OpenArray,
                b']' => TokenKind::CloseArray,
                b'"' => TokenKind::Quote,
                b':' => TokenKind::Colon,
                b',' => TokenKind::Comma,
                _ => TokenKind::Value,
            }
        };
        let len = if kind == TokenKind::Value {
            let prev = tokens.last().map(|tok: &Token| tok.kind);
            let scanned = scan_value(prev, &input[loc..])
                .ok_or_else(|| fail_at(input, "tokenization error", loc))?;
            cursor += scanned - 1;
            scanned
        } else {
            1
        };
        if tokens.len() >= JSON_TOKENS_MAX {
            return Err(fail_at(input, "tokenization error", loc));
        }
        tokens.push(Token {
            kind,
            offset: loc,
            len,
        });
        if kind == TokenKind::Quote {
            in_string = !in_string;
        }
        cursor += 1;
    }
    tokens.push(Token {
        kind: TokenKind::Eof,
        offset: last_loc,
        len: 0,
    });
    Ok(tokens)
}

fn scan_value(previous: Option<TokenKind>, slice: &[u8]) -> Option<usize> {
    match previous? {
        TokenKind::Quote => scan_string(slice),
        TokenKind::Colon => {
            let mut scan = 0_usize;
            loop {
                if scan >= slice.len() {
                    return None;
                }
                scan += 1;
                if let Some(&next) = slice.get(scan) {
                    if is_bare_delimiter(next) {
                        return Some(scan);
                    }
                } else {
                    return None;
                }
            }
        }
        _ => None,
    }
}

fn scan_string(slice: &[u8]) -> Option<usize> {
    let mut scan = 0_usize;
    while let Some(&byte) = slice.get(scan) {
        if byte == b'"' {
            return Some(scan);
        }
        if byte < 0x20 {
            return None;
        }
        if byte != b'\\' {
            scan += 1;
            continue;
        }
        scan += 1;
        let escaped = *slice.get(scan)?;
        match escaped {
            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => scan += 1,
            b'u' => {
                for offset in 1..=4 {
                    if !slice.get(scan + offset)?.is_ascii_hexdigit() {
                        return None;
                    }
                }
                scan += 5;
            }
            _ => return None,
        }
    }
    None
}

struct Parser<'a, 't> {
    input: &'a [u8],
    tokens: &'t [Token],
    cursor: usize,
}

enum Frame<'a> {
    Object {
        fields: Vec<(&'a [u8], JsonValue<'a>)>,
        pending_key: Option<&'a [u8]>,
    },
    Array {
        members: Vec<JsonValue<'a>>,
    },
}

impl<'a> Parser<'a, '_> {
    fn peek(&self) -> Token {
        self.tokens[self.cursor.min(self.tokens.len() - 1)]
    }

    fn kind_at(&self, delta: usize) -> TokenKind {
        self.tokens
            .get(self.cursor + delta)
            .map_or(TokenKind::Eof, |tok| tok.kind)
    }

    fn slice(&self, tok: Token) -> &'a [u8] {
        &self.input[tok.offset..tok.offset + tok.len]
    }

    fn fail(&self, reason: &str, offset: usize) -> Vec<u8> {
        fail_at(self.input, reason, offset)
    }

    fn parse_root_object(&mut self) -> Result<JsonValue<'a>, Vec<u8>> {
        self.cursor += 1;
        let mut object_depth = 1_usize;
        let mut stack: Vec<Frame<'a>> = vec![Frame::Object {
            fields: Vec::new(),
            pending_key: None,
        }];
        loop {
            let Some(top) = stack.last_mut() else {
                unreachable!("parser stack emptied without returning root");
            };
            match top {
                Frame::Object {
                    fields,
                    pending_key,
                } => {
                    if let Some(done) = self.step_object(fields, pending_key, &mut object_depth)? {
                        match done {
                            StepAction::EnterObject => {
                                stack.push(Frame::Object {
                                    fields: Vec::new(),
                                    pending_key: None,
                                });
                            }
                            StepAction::EnterArray => {
                                stack.push(Frame::Array {
                                    members: Vec::new(),
                                });
                            }
                            StepAction::Close => {
                                let Some(Frame::Object { fields, .. }) = stack.pop() else {
                                    unreachable!("top frame was Object");
                                };
                                object_depth -= 1;
                                let finished = JsonValue::Object(fields);
                                if stack.is_empty() {
                                    return Ok(finished);
                                }
                                self.attach_value(&mut stack, finished)?;
                            }
                        }
                    }
                }
                Frame::Array { .. } => {
                    if self.peek().kind == TokenKind::CloseArray {
                        self.cursor += 1;
                        let Some(Frame::Array { members }) = stack.pop() else {
                            unreachable!("top frame was Array");
                        };
                        let finished = JsonValue::Array(members);
                        self.attach_value(&mut stack, finished)?;
                    } else if self.peek().kind == TokenKind::OpenObject {
                        object_depth += 1;
                        if object_depth > JSON_DEPTH_MAX {
                            return Err(self.fail("parse depth exceeded", self.peek().offset));
                        }
                        self.cursor += 1;
                        stack.push(Frame::Object {
                            fields: Vec::new(),
                            pending_key: None,
                        });
                    } else {
                        return Err(self.fail("invalid array member", self.peek().offset));
                    }
                }
            }
        }
    }

    fn step_object(
        &mut self,
        fields: &mut Vec<(&'a [u8], JsonValue<'a>)>,
        pending_key: &mut Option<&'a [u8]>,
        object_depth: &mut usize,
    ) -> Result<Option<StepAction>, Vec<u8>> {
        if self.peek().kind == TokenKind::CloseObject {
            self.cursor += 1;
            return Ok(Some(StepAction::Close));
        }
        let key = self.parse_quoted("invalid key")?;
        if fields.iter().any(|(existing, _)| *existing == key) {
            return Err(self.fail("duplicate key", self.peek().offset));
        }
        if self.peek().kind != TokenKind::Colon {
            return Err(self.fail("missing colon", self.peek().offset));
        }
        self.cursor += 1;
        match self.peek().kind {
            TokenKind::Quote => {
                let raw = self.parse_quoted("invalid string")?;
                fields.push((key, JsonValue::String(raw)));
                self.expect_after_entry(TokenKind::CloseObject, "invalid object")?;
                Ok(None)
            }
            TokenKind::Value => {
                let value = self.parse_bare()?;
                fields.push((key, value));
                self.expect_after_entry(TokenKind::CloseObject, "invalid object")?;
                Ok(None)
            }
            TokenKind::OpenObject => {
                *object_depth += 1;
                if *object_depth > JSON_DEPTH_MAX {
                    return Err(self.fail("parse depth exceeded", self.peek().offset));
                }
                self.cursor += 1;
                *pending_key = Some(key);
                Ok(Some(StepAction::EnterObject))
            }
            TokenKind::OpenArray => {
                self.cursor += 1;
                *pending_key = Some(key);
                Ok(Some(StepAction::EnterArray))
            }
            _ => Err(self.fail("unexpected value when parsing object", self.peek().offset)),
        }
    }

    fn attach_value(
        &mut self,
        stack: &mut [Frame<'a>],
        value: JsonValue<'a>,
    ) -> Result<(), Vec<u8>> {
        let Some(parent) = stack.last_mut() else {
            unreachable!("attach_value requires parent frame");
        };
        match parent {
            Frame::Object {
                fields,
                pending_key,
            } => {
                let key = pending_key
                    .take()
                    .expect("object frame must hold pending key");
                fields.push((key, value));
                self.expect_after_entry(TokenKind::CloseObject, "invalid object")
            }
            Frame::Array { members } => {
                members.push(value);
                self.expect_after_entry(TokenKind::CloseArray, "invalid array")
            }
        }
    }

    fn expect_after_entry(&mut self, close: TokenKind, reason: &str) -> Result<(), Vec<u8>> {
        if self.peek().kind == TokenKind::Comma {
            if self.kind_at(1) == close {
                return Err(self.fail(reason, self.peek().offset));
            }
            self.cursor += 1;
            Ok(())
        } else if self.peek().kind == close {
            Ok(())
        } else {
            Err(self.fail(reason, self.peek().offset))
        }
    }

    fn parse_quoted(&mut self, reason: &str) -> Result<&'a [u8], Vec<u8>> {
        let start = self.peek().offset;
        if self.peek().kind != TokenKind::Quote {
            return Err(self.fail(reason, start));
        }
        self.cursor += 1;
        let value = self.peek();
        if value.kind != TokenKind::Value {
            return Err(self.fail(reason, start));
        }
        self.cursor += 1;
        if self.peek().kind != TokenKind::Quote {
            return Err(self.fail(reason, start));
        }
        self.cursor += 1;
        Ok(self.slice(value))
    }

    fn parse_bare(&mut self) -> Result<JsonValue<'a>, Vec<u8>> {
        let tok = self.peek();
        let raw = self.slice(tok);
        let negative = raw.first() == Some(&b'-');
        let digits = if negative { &raw[1..] } else { raw };
        if digits.first().is_some_and(u8::is_ascii_digit) {
            let number = parse_i64_strict(negative, digits)
                .ok_or_else(|| self.fail("invalid number", tok.offset))?;
            self.cursor += 1;
            Ok(JsonValue::Number(number))
        } else if raw == b"true" {
            self.cursor += 1;
            Ok(JsonValue::Boolean(true))
        } else if raw == b"false" {
            self.cursor += 1;
            Ok(JsonValue::Boolean(false))
        } else {
            Err(self.fail("invalid boolean", tok.offset))
        }
    }
}

enum StepAction {
    EnterObject,
    EnterArray,
    Close,
}

fn parse_i64_strict(negative: bool, digits: &[u8]) -> Option<i64> {
    if digits.is_empty() || (digits[0] == b'0' && digits.len() != 1) {
        return None;
    }
    let limit = if negative {
        9_223_372_036_854_775_808_u64
    } else {
        9_223_372_036_854_775_807_u64
    };
    let mut acc = 0_u64;
    for &byte in digits {
        if !byte.is_ascii_digit() {
            return None;
        }
        let digit = u64::from(byte - b'0');
        acc = acc.checked_mul(10)?.checked_add(digit)?;
        if acc > limit {
            return None;
        }
    }
    if negative {
        if acc == 9_223_372_036_854_775_808_u64 {
            Some(i64::MIN)
        } else {
            let signed = i64::try_from(acc).ok()?;
            Some(-signed)
        }
    } else {
        i64::try_from(acc).ok()
    }
}
