use std::mem;

use crate::model::{
    COMMAND_BYTES_MAX, FORMAT_DEPTH_MAX, LexToken, ParseContext, ParseEnv, ParseFix, ParseFixes,
    ParseLimit, ParseLimitError, PercentNulKind, TOTAL_BYTES_MAX, Token, USER_NAME_BYTES_MAX,
    VAR_NAME_BYTES_MAX,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Quote {
    Bare,
    Single,
    Double,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StringNullMode {
    RawBytes,
    CStringSource,
}

struct WordState {
    buf: Vec<u8>,
    fixes: ParseFixes,
    structural_fixes: ParseFixes,
    quoted_hash_prefix: Option<Vec<u8>>,
    ff_count: u32,
    just_saw_bare_ff: bool,
    saw_cstring_nul: bool,
}

impl WordState {
    const fn new() -> Self {
        Self {
            buf: Vec::new(),
            fixes: ParseFixes::EMPTY,
            structural_fixes: ParseFixes::EMPTY,
            quoted_hash_prefix: None,
            ff_count: 0,
            just_saw_bare_ff: false,
            saw_cstring_nul: false,
        }
    }

    fn note_ff(&mut self, state: Quote) {
        self.fixes.record(ParseFix::ByteFfAsEof);
        self.ff_count = self.ff_count.saturating_add(1);
        if self.ff_count >= 2 || state != Quote::Bare {
            self.structural_fixes.record(ParseFix::ByteFfAsEof);
        } else {
            self.just_saw_bare_ff = true;
        }
    }

    fn note_next_byte(&mut self, state: Quote, byte: u8) {
        if self.just_saw_bare_ff {
            self.just_saw_bare_ff = false;
            if state == Quote::Bare && matches!(byte, b'{' | b'#' | b'%' | b'~') {
                self.structural_fixes.record(ParseFix::ByteFfAsEof);
            }
        }
    }
}

pub(crate) struct Lexer<'src, 'budget> {
    input: &'src [u8],
    off: usize,
    line: u32,
    escapes: u32,
    eol: bool,
    eof: bool,
    condition: bool,
    null_mode: StringNullMode,
    first_error: Option<(Vec<u8>, Option<ParseLimitError>)>,
    total_bytes: &'budget mut u32,
    saw_ff: bool,
    saw_ff_new: bool,
    last_ff_off: Option<usize>,
    saw_cstring_nul: bool,
    pending_structural: ParseFixes,
    pending_cstring_nul: bool,
}

impl<'src, 'budget> Lexer<'src, 'budget> {
    pub(crate) fn new(
        input: &'src [u8],
        first_line: u32,
        null_mode: StringNullMode,
        total_bytes: &'budget mut u32,
    ) -> Self {
        Self {
            input,
            off: 0,
            line: first_line,
            escapes: 0,
            eol: false,
            eof: false,
            condition: false,
            null_mode,
            first_error: None,
            total_bytes,
            saw_ff: false,
            saw_ff_new: false,
            last_ff_off: None,
            saw_cstring_nul: false,
            pending_structural: ParseFixes::EMPTY,
            pending_cstring_nul: false,
        }
    }

    pub(crate) const fn line(&self) -> u32 {
        self.line
    }

    pub(crate) fn take_diagnostic(&mut self) -> Option<(Vec<u8>, Option<ParseLimitError>)> {
        self.first_error.take()
    }

    fn fail(&mut self, message: &[u8]) {
        if self.first_error.is_none() {
            self.first_error = Some((message.to_vec(), None));
        }
    }

    fn fail_limit(&mut self, kind: ParseLimit) {
        if self.first_error.is_none() {
            let error = ParseLimitError::new(kind);
            self.first_error = Some((error.to_bytes(), Some(error)));
        }
    }

    fn unget(&mut self, ch: Option<u8>) {
        if ch.is_some() && self.off > 0 {
            self.off -= 1;
        }
    }

    fn read(&mut self) -> Option<u8> {
        if self.escapes > 0 {
            self.escapes -= 1;
            return Some(b'\\');
        }
        loop {
            let Some(&byte) = self.input.get(self.off) else {
                if self.escapes == 0 {
                    return None;
                }
                self.escapes -= 1;
                return Some(b'\\');
            };
            if byte == 0xff {
                self.saw_ff = true;
                if self.last_ff_off != Some(self.off) {
                    self.last_ff_off = Some(self.off);
                    self.saw_ff_new = true;
                }
            }
            if byte == 0 && self.null_mode == StringNullMode::CStringSource {
                self.saw_cstring_nul = true;
            }
            if byte == b'\\' {
                self.off += 1;
                self.escapes = self.escapes.saturating_add(1);
                continue;
            }
            if byte == b'\n' && (self.escapes & 1) == 1 {
                self.off += 1;
                self.escapes -= 1;
                self.line = self.line.saturating_add(1);
                continue;
            }
            if self.escapes == 0 {
                self.off += 1;
                return Some(byte);
            }
            self.escapes -= 1;
            return Some(b'\\');
        }
    }

    fn take_saw_ff(&mut self) -> bool {
        self.saw_ff_new = false;
        mem::replace(&mut self.saw_ff, false)
    }

    fn take_saw_ff_distinct(&mut self) -> (bool, bool) {
        let saw = mem::replace(&mut self.saw_ff, false);
        let distinct = mem::replace(&mut self.saw_ff_new, false);
        (saw, distinct)
    }

    fn take_saw_cstring_nul(&mut self) -> bool {
        mem::replace(&mut self.saw_cstring_nul, false)
    }

    fn push_word_bytes(&mut self, buf: &mut Vec<u8>, add: &[u8]) -> Result<(), ()> {
        let Some(next_len) = buf.len().checked_add(add.len()) else {
            self.fail_limit(ParseLimit::CommandBytes);
            return Err(());
        };
        if next_len > COMMAND_BYTES_MAX as usize {
            self.fail_limit(ParseLimit::CommandBytes);
            return Err(());
        }
        let Ok(add_u32) = u32::try_from(add.len()) else {
            self.fail_limit(ParseLimit::CommandBytes);
            return Err(());
        };
        let Some(next_total) = self.total_bytes.checked_add(add_u32) else {
            self.fail_limit(ParseLimit::InputBytes);
            return Err(());
        };
        if next_total > TOTAL_BYTES_MAX {
            self.fail_limit(ParseLimit::InputBytes);
            return Err(());
        }
        *self.total_bytes = next_total;
        buf.extend_from_slice(add);
        Ok(())
    }

    fn push_word_byte(&mut self, buf: &mut Vec<u8>, byte: u8) -> Result<(), ()> {
        self.push_word_bytes(buf, &[byte])
    }

    pub(crate) fn next_token(&mut self, ctx: &ParseContext<'_>, env: &ParseEnv) -> LexToken {
        if self.eol {
            self.line = self.line.saturating_add(1);
        }
        self.eol = false;
        let condition = self.condition;
        self.condition = false;
        loop {
            self.saw_ff = false;
            self.saw_cstring_nul = false;
            let Some(ch) = self.read() else {
                let token = if self.eof {
                    Token::Eof
                } else {
                    self.eof = true;
                    Token::Newline
                };
                let mut out = LexToken::plain(token);
                out.structural_fixes
                    .merge(mem::take(&mut self.pending_structural));
                return out;
            };
            if is_space(ch) {
                continue;
            }
            let had_pending_cstring_nul = self.pending_cstring_nul;
            if ch == b'#' {
                if let Some(mut token) = self.scan_hash(condition) {
                    self.attach_pending(&mut token, had_pending_cstring_nul);
                    return token;
                }
                continue;
            }
            let mut token = self.dispatch_byte(ch, ctx, env);
            self.attach_pending(&mut token, had_pending_cstring_nul);
            return token;
        }
    }

    fn attach_pending(&mut self, token: &mut LexToken, had_pending_cstring_nul: bool) {
        token
            .structural_fixes
            .merge(mem::take(&mut self.pending_structural));
        if had_pending_cstring_nul && !matches!(token.token, Token::Newline | Token::Eof) {
            token.structural_fixes.record(ParseFix::EscapedNulTruncates);
            self.pending_cstring_nul = false;
        }
    }

    fn dispatch_byte(&mut self, mut ch: u8, ctx: &ParseContext<'_>, env: &ParseEnv) -> LexToken {
        let leading_ff = self.take_saw_ff();
        let leading_nul = self.take_saw_cstring_nul();
        if ch == b'\r' {
            let next = self.read();
            if next == Some(b'\n') {
                ch = b'\n';
            } else {
                self.saw_ff = false;
                self.saw_cstring_nul = false;
                self.unget(next);
            }
        }
        match ch {
            b'\n' => {
                self.eol = true;
                LexToken::plain(Token::Newline)
            }
            b';' => LexToken::plain(Token::Semicolon),
            b'{' => LexToken::plain(Token::LBrace),
            b'}' => LexToken::plain(Token::RBrace),
            b'%' => self.scan_percent(),
            other => {
                let mut token = self.scan_word(other, leading_ff, leading_nul, ctx, env);
                if other == 0xff {
                    token.structural_fixes.record(ParseFix::ByteFfAsEof);
                }
                token
            }
        }
    }

    fn scan_hash(&mut self, condition: bool) -> Option<LexToken> {
        self.saw_ff = false;
        self.saw_cstring_nul = false;
        let next = self.read()?;
        if condition && next == b'{' {
            return Some(self.scan_format());
        }
        if next == b'\n' {
            self.line = self.line.saturating_add(1);
            return Some(LexToken::plain(Token::Newline));
        }
        let mut ff_seen = next == 0xff || self.take_saw_ff();
        let mut line_at_ff = self.line;
        let mut non_space_after_ff = false;
        let mut cstring_nul_seen = self.null_mode == StringNullMode::CStringSource
            && (next == 0 || self.take_saw_cstring_nul());
        while let Some(byte) = self.read() {
            let saw_ff = self.take_saw_ff();
            let saw_nul = self.take_saw_cstring_nul();
            if byte == b'\n' {
                self.line = self.line.saturating_add(1);
                if cstring_nul_seen {
                    self.pending_cstring_nul = true;
                }
                let mut tok = LexToken::plain(Token::Newline);
                if non_space_after_ff {
                    tok.structural_fixes.record(ParseFix::ByteFfAsEof);
                } else if ff_seen {
                    tok.comment_ff_eol = true;
                }
                return Some(tok);
            }
            if ff_seen && (!is_space(byte) || self.line > line_at_ff) {
                non_space_after_ff = true;
            }
            if !ff_seen && (byte == 0xff || saw_ff) {
                ff_seen = true;
                line_at_ff = self.line;
            }
            if self.null_mode == StringNullMode::CStringSource && (byte == 0 || saw_nul) {
                cstring_nul_seen = true;
            }
        }
        if non_space_after_ff {
            self.pending_structural.record(ParseFix::ByteFfAsEof);
        }
        None
    }

    fn scan_format(&mut self) -> LexToken {
        let mut buf = Vec::new();
        let mut fixes = ParseFixes::EMPTY;
        if self.push_word_bytes(&mut buf, b"#{").is_err() {
            return LexToken::plain(Token::Error);
        }
        let mut depth: u32 = 1;
        loop {
            self.saw_ff = false;
            let Some(ch) = self.read() else {
                return format_error_token(fixes);
            };
            if ch == 0xff || self.take_saw_ff() {
                fixes.record(ParseFix::ByteFfAsEof);
            }
            if ch == b'\n' {
                return format_error_token(fixes);
            }
            if ch == b'#' {
                if self
                    .scan_format_hash(&mut buf, &mut depth, &mut fixes)
                    .is_err()
                {
                    return format_error_token(fixes);
                }
            } else if ch == b'}' {
                if self.push_word_byte(&mut buf, b'}').is_err() {
                    return format_error_token(fixes);
                }
                depth -= 1;
                if depth == 0 {
                    if buf.contains(&0) {
                        fixes.record(ParseFix::EscapedNulTruncates);
                    }
                    return LexToken {
                        token: Token::Format(buf),
                        fixes,
                        structural_fixes: ParseFixes::EMPTY,
                        comment_ff_eol: false,
                        quoted_hash_prefix: None,
                        percent_nul: None,
                    };
                }
            } else if self.push_word_byte(&mut buf, ch).is_err() {
                return format_error_token(fixes);
            }
        }
    }

    fn scan_format_hash(
        &mut self,
        buf: &mut Vec<u8>,
        depth: &mut u32,
        fixes: &mut ParseFixes,
    ) -> Result<(), ()> {
        self.saw_ff = false;
        let Some(next) = self.read() else {
            return Err(());
        };
        if next == 0xff || self.take_saw_ff() {
            fixes.record(ParseFix::ByteFfAsEof);
        }
        if next == b'\n' {
            return Err(());
        }
        if next == b'{' {
            if *depth >= FORMAT_DEPTH_MAX {
                self.fail_limit(ParseLimit::FormatDepth);
                return Err(());
            }
            *depth += 1;
        }
        self.push_word_bytes(buf, &[b'#', next])
    }

    fn scan_percent(&mut self) -> LexToken {
        let mut word = Vec::new();
        if self.push_word_byte(&mut word, b'%').is_err() {
            return LexToken::plain(Token::Error);
        }
        let mut saw_ff = false;
        let mut line_at_ff: Option<u32> = None;
        let mut line_at_nul: Option<u32> = None;
        while let Some(byte) = self.read() {
            if byte == 0xff || self.take_saw_ff() {
                saw_ff = true;
                if line_at_ff.is_none() {
                    line_at_ff = Some(self.line);
                }
            }
            if byte == 0 && line_at_nul.is_none() {
                line_at_nul = Some(self.line);
            }
            if is_space(byte) || byte == b'\n' {
                self.unget(Some(byte));
                break;
            }
            if self.push_word_byte(&mut word, byte).is_err() {
                return LexToken::plain(Token::Error);
            }
        }
        if word
            .iter()
            .all(|&byte| byte == b'%' || byte.is_ascii_digit())
        {
            return LexToken::plain(Token::Word(word));
        }
        self.condition = true;
        let token = match word.as_slice() {
            b"%hidden" => Token::Hidden,
            b"%if" => Token::If,
            b"%else" => Token::Else,
            b"%elif" => Token::Elif,
            b"%endif" => Token::Endif,
            _ => Token::Error,
        };
        let mut out = LexToken::plain(token);
        if out.token == Token::Error {
            out.percent_nul = classify_percent_nul(&word);
            if self.null_mode == StringNullMode::CStringSource && out.percent_nul.is_some() {
                out.structural_fixes.record(ParseFix::EscapedNulTruncates);
                out.percent_nul = None;
            }
            if self.null_mode == StringNullMode::RawBytes {
                if line_at_nul.is_some_and(|line| self.line > line) {
                    out.structural_fixes.record(ParseFix::NulEndsPercentKeyword);
                }
                if line_at_ff.is_some_and(|line| self.line > line) {
                    out.structural_fixes.record(ParseFix::ByteFfAsEof);
                }
            }
            if saw_ff && percent_ff_changes_token(&word) {
                out.fixes.record(ParseFix::ByteFfAsEof);
            }
        }
        out
    }

    fn scan_word(
        &mut self,
        first: u8,
        leading_ff: bool,
        leading_nul: bool,
        ctx: &ParseContext<'_>,
        env: &ParseEnv,
    ) -> LexToken {
        let mut word = WordState::new();
        let mut state = Quote::Bare;
        let mut last: Option<Quote> = None;
        let mut current = Some(first);
        if leading_ff {
            word.note_ff(state);
        }
        if leading_nul {
            self.pending_cstring_nul = true;
        }
        while let Some(byte) = current {
            if state == Quote::Bare && is_word_end(byte) {
                self.unget(Some(byte));
                break;
            }
            if state == Quote::Bare && byte == b'\r' {
                let next = self.read();
                if next == Some(b'\n') {
                    self.unget(Some(b'\n'));
                    break;
                }
                self.saw_ff = false;
                self.saw_cstring_nul = false;
                self.unget(next);
                if self.push_word_byte(&mut word.buf, b'\r').is_err() {
                    return word_error_token(word);
                }
                last = Some(state);
                current = self.read_word_byte(state, &mut word);
                continue;
            }
            if byte == b'\n' {
                if self.push_word_byte(&mut word.buf, b'\n').is_err() {
                    return word_error_token(word);
                }
                current = self.scan_quoted_line(state, &mut word);
                continue;
            }
            if let Some(next_state) = quote_transition(state, byte) {
                state = next_state;
                current = self.read_word_byte(state, &mut word);
                continue;
            }
            if self
                .scan_word_body(byte, state, last, ctx, env, &mut word)
                .is_err()
            {
                return word_error_token(word);
            }
            last = Some(state);
            current = self.read_word_byte(state, &mut word);
        }
        if word.buf.contains(&0) {
            word.fixes.record(ParseFix::EscapedNulTruncates);
        }
        let token = if is_assignment(&word.buf) {
            Token::Equals(word.buf)
        } else {
            Token::Word(word.buf)
        };
        LexToken {
            token,
            fixes: word.fixes,
            structural_fixes: word.structural_fixes,
            comment_ff_eol: false,
            quoted_hash_prefix: word.quoted_hash_prefix,
            percent_nul: None,
        }
    }

    fn read_word_byte(&mut self, state: Quote, word: &mut WordState) -> Option<u8> {
        self.saw_ff = false;
        self.saw_ff_new = false;
        self.saw_cstring_nul = false;
        let ch = self.read();
        let (saw, distinct) = self.take_saw_ff_distinct();
        if saw {
            if distinct {
                word.note_ff(state);
            } else {
                word.fixes.record(ParseFix::ByteFfAsEof);
            }
        } else if let Some(byte) = ch {
            word.note_next_byte(state, byte);
        }
        if self.take_saw_cstring_nul() {
            self.pending_cstring_nul = true;
        }
        ch
    }

    fn scan_word_body(
        &mut self,
        byte: u8,
        state: Quote,
        last: Option<Quote>,
        ctx: &ParseContext<'_>,
        env: &ParseEnv,
        word: &mut WordState,
    ) -> Result<(), ()> {
        if state != Quote::Single && byte == b'\\' {
            return self.scan_escape(state, word);
        }
        if state != Quote::Single && byte == b'~' && last != Some(state) {
            return self.scan_tilde(state, ctx, env, word);
        }
        if state != Quote::Single && byte == b'$' {
            return self.scan_variable(state, env, word);
        }
        if byte == 0 && self.null_mode == StringNullMode::CStringSource {
            word.saw_cstring_nul = true;
        }
        self.push_word_byte(&mut word.buf, byte)
    }

    fn scan_quoted_line(&mut self, state: Quote, word: &mut WordState) -> Option<u8> {
        self.line = self.line.saturating_add(1);
        let mut ch = self.read_word_byte(Quote::Double, word);
        while let Some(byte) = ch {
            if is_space(byte) {
                ch = self.read_word_byte(Quote::Double, word);
            } else {
                break;
            }
        }
        if ch != Some(b'#') {
            return ch;
        }
        self.saw_ff = false;
        self.saw_cstring_nul = false;
        let byte = self.read()?;
        let mut ff_in_comment = byte == 0xff || self.take_saw_ff();
        if self.take_saw_cstring_nul() {
            self.pending_cstring_nul = true;
            word.saw_cstring_nul = true;
        }
        if is_protected_hash(byte) {
            self.unget(Some(byte));
            return Some(b'#');
        }
        let mut nul_comment = false;
        if byte == 0 {
            if word.quoted_hash_prefix.is_none() {
                let mut prefix = word.buf.clone();
                prefix.push(b'#');
                word.quoted_hash_prefix = Some(prefix);
            }
            word.fixes.record(ParseFix::NulProtectsQuotedHash);
            nul_comment = true;
        }
        while let Some(next) = self.read() {
            let saw_ff = self.take_saw_ff();
            if self.take_saw_cstring_nul() {
                self.pending_cstring_nul = true;
                word.saw_cstring_nul = true;
            }
            if ff_in_comment {
                word.note_ff(Quote::Double);
            }
            if nul_comment && nul_comment_changes_syntax(state, next) {
                word.structural_fixes
                    .record(ParseFix::NulProtectsQuotedHash);
            }
            if next == b'\n' {
                return Some(b'\n');
            }
            if next == 0xff || saw_ff {
                ff_in_comment = true;
            }
        }
        None
    }

    fn scan_escape(&mut self, state: Quote, word: &mut WordState) -> Result<(), ()> {
        let Some(byte) = self.read_word_byte(state, word) else {
            return Err(());
        };
        if (b'0'..=b'3').contains(&byte) {
            return self.scan_octal(state, byte - b'0', word);
        }
        if (b'4'..=b'7').contains(&byte) {
            self.fail(b"invalid octal escape");
            return Err(());
        }
        match byte {
            b'u' => self.scan_unicode(state, 4, b"invalid \\u argument", word),
            b'U' => self.scan_unicode(state, 8, b"invalid \\U argument", word),
            _ => {
                let decoded = match byte {
                    b'a' => 7,
                    b'b' => 8,
                    b'e' => 27,
                    b'f' => 12,
                    b's' => 32,
                    b'v' => 11,
                    b'r' => 13,
                    b'n' => 10,
                    b't' => 9,
                    other => other,
                };
                if byte == 0 && self.null_mode == StringNullMode::CStringSource {
                    word.saw_cstring_nul = true;
                }
                self.push_word_byte(&mut word.buf, decoded)
            }
        }
    }

    fn scan_octal(&mut self, state: Quote, first: u8, word: &mut WordState) -> Result<(), ()> {
        let Some(second) = self
            .read_word_byte(state, word)
            .filter(|byte| (b'0'..=b'7').contains(byte))
        else {
            self.fail(b"invalid octal escape");
            return Err(());
        };
        let Some(third) = self
            .read_word_byte(state, word)
            .filter(|byte| (b'0'..=b'7').contains(byte))
        else {
            self.fail(b"invalid octal escape");
            return Err(());
        };
        let value = first * 64 + (second - b'0') * 8 + (third - b'0');
        self.push_word_byte(&mut word.buf, value)
    }

    fn scan_unicode(
        &mut self,
        state: Quote,
        digits: u8,
        message: &[u8],
        word: &mut WordState,
    ) -> Result<(), ()> {
        let mut code: u32 = 0;
        for _ in 0..digits {
            let Some(byte) = self.read_word_byte(state, word) else {
                return Err(());
            };
            if byte == b'\n' {
                return Err(());
            }
            let Some(digit) = hex_value(byte) else {
                self.fail(message);
                return Err(());
            };
            code = code.wrapping_mul(16).wrapping_add(u32::from(digit));
        }
        if let Some(ch) = char::from_u32(code) {
            let mut encoded = [0u8; 4];
            let slice = ch.encode_utf8(&mut encoded).as_bytes();
            return self.push_word_bytes(&mut word.buf, slice);
        }
        if code > 0x10_FFFF && code <= 0x7FFF_FFFF {
            word.fixes.record(ParseFix::UnicodeAboveMax);
        }
        self.fail(message);
        Err(())
    }

    fn scan_variable(
        &mut self,
        state: Quote,
        env: &ParseEnv,
        word: &mut WordState,
    ) -> Result<(), ()> {
        let Some(first) = self.read_word_byte(state, word) else {
            return Err(());
        };
        let mut name = Vec::new();
        if first == b'{' {
            self.scan_braced_variable(state, &mut name, word)?;
        } else if is_var(first, true) {
            name.push(first);
            self.scan_bare_variable(state, &mut name, word)?;
        } else {
            self.push_word_byte(&mut word.buf, b'$')?;
            self.unget(Some(first));
            return Ok(());
        }
        if let Some(value) = env.get(&name) {
            self.push_word_bytes(&mut word.buf, value)?;
        }
        Ok(())
    }

    fn scan_braced_variable(
        &mut self,
        state: Quote,
        name: &mut Vec<u8>,
        word: &mut WordState,
    ) -> Result<(), ()> {
        loop {
            let Some(byte) = self.read_word_byte(state, word) else {
                self.fail(b"invalid environment variable");
                return Err(());
            };
            if byte == b'}' {
                return Ok(());
            }
            if !is_var(byte, false) {
                self.fail(b"invalid environment variable");
                return Err(());
            }
            if name.len() == VAR_NAME_BYTES_MAX as usize {
                self.fail(b"environment variable is too long");
                return Err(());
            }
            name.push(byte);
        }
    }

    fn scan_bare_variable(
        &mut self,
        state: Quote,
        name: &mut Vec<u8>,
        word: &mut WordState,
    ) -> Result<(), ()> {
        loop {
            let next = self.read_word_byte(state, word);
            let Some(byte) = next else {
                return Ok(());
            };
            if !is_var(byte, false) {
                self.unget(Some(byte));
                return Ok(());
            }
            if name.len() == VAR_NAME_BYTES_MAX as usize {
                self.fail(b"environment variable is too long");
                return Err(());
            }
            name.push(byte);
        }
    }

    fn scan_tilde(
        &mut self,
        state: Quote,
        ctx: &ParseContext<'_>,
        env: &ParseEnv,
        word: &mut WordState,
    ) -> Result<(), ()> {
        let mut name = Vec::new();
        while let Some(byte) = self.read_word_byte(state, word) {
            if is_tilde_stop(byte) {
                self.unget(Some(byte));
                break;
            }
            if name.len() == USER_NAME_BYTES_MAX as usize {
                self.fail(b"user name is too long");
                return Err(());
            }
            name.push(byte);
        }
        let home = if name.is_empty() {
            env.get(b"HOME")
                .filter(|value| !value.is_empty())
                .or(ctx.home)
        } else {
            ctx.user_homes
                .iter()
                .find(|entry| entry.user == name)
                .map(|entry| entry.path.as_slice())
        };
        let Some(path) = home else {
            return Err(());
        };
        self.push_word_bytes(&mut word.buf, path)
    }
}

fn format_error_token(fixes: ParseFixes) -> LexToken {
    LexToken {
        token: Token::Error,
        fixes,
        structural_fixes: ParseFixes::EMPTY,
        comment_ff_eol: false,
        quoted_hash_prefix: None,
        percent_nul: None,
    }
}

fn word_error_token(mut word: WordState) -> LexToken {
    if word.saw_cstring_nul {
        word.structural_fixes.record(ParseFix::EscapedNulTruncates);
    }
    LexToken {
        token: Token::Error,
        fixes: word.fixes,
        structural_fixes: word.structural_fixes,
        comment_ff_eol: false,
        quoted_hash_prefix: word.quoted_hash_prefix,
        percent_nul: None,
    }
}

fn classify_percent_nul(word: &[u8]) -> Option<PercentNulKind> {
    let nul_pos = word.iter().position(|&byte| byte == 0)?;
    let prefix = &word[..nul_pos];
    if prefix
        .iter()
        .all(|&byte| byte == b'%' || byte.is_ascii_digit())
    {
        return Some(PercentNulKind::Number);
    }
    match prefix {
        b"%hidden" => Some(PercentNulKind::Hidden),
        b"%if" => Some(PercentNulKind::If),
        b"%elif" => Some(PercentNulKind::Elif),
        b"%else" => Some(PercentNulKind::Else),
        b"%endif" => Some(PercentNulKind::Endif),
        _ => None,
    }
}

fn percent_ff_changes_token(word: &[u8]) -> bool {
    let Some(ff_pos) = word.iter().position(|&byte| byte == 0xff) else {
        return false;
    };
    let prefix = &word[..ff_pos];
    if prefix
        .iter()
        .all(|&byte| byte == b'%' || byte.is_ascii_digit())
    {
        return true;
    }
    matches!(
        prefix,
        b"%hidden" | b"%if" | b"%elif" | b"%else" | b"%endif"
    )
}

const fn is_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

const fn is_word_end(byte: u8) -> bool {
    is_space(byte) || byte == b'\n' || byte == b';' || byte == b'}'
}

const fn is_tilde_stop(byte: u8) -> bool {
    is_space(byte) || byte == 0 || byte == b'\n' || byte == b'/' || byte == b'"' || byte == b'\''
}

const fn is_protected_hash(byte: u8) -> bool {
    matches!(byte, b',' | b'#' | b'{' | b'}' | b':')
}

const fn nul_comment_changes_syntax(state: Quote, byte: u8) -> bool {
    match state {
        Quote::Double => matches!(byte, b'"' | b'\\' | b'$' | b'~'),
        Quote::Single => byte == b'\'',
        Quote::Bare => false,
    }
}

const fn is_var(byte: u8, first: bool) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || (!first && byte.is_ascii_digit())
}

const fn quote_transition(state: Quote, byte: u8) -> Option<Quote> {
    match (state, byte) {
        (Quote::Bare, b'\'') => Some(Quote::Single),
        (Quote::Bare, b'"') => Some(Quote::Double),
        (Quote::Single, b'\'') | (Quote::Double, b'"') => Some(Quote::Bare),
        _ => None,
    }
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

fn is_assignment(word: &[u8]) -> bool {
    let Some((&first, rest)) = word.split_first() else {
        return false;
    };
    if !is_var(first, true) {
        return false;
    }
    for &byte in rest {
        if byte == b'=' {
            return true;
        }
        if !is_var(byte, false) {
            return false;
        }
    }
    false
}
