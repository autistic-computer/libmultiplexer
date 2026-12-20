#!/usr/bin/env python3
from __future__ import annotations

import argparse
import checkout
import re
from dataclasses import dataclass
from pathlib import Path
from typing import Union

DEFAULT_BINDING_RE = re.compile(r'bytes\s+"((?:\\.|[^"\\])*)"')
KEY_ENTRY_RE = re.compile(r'\(bytes "([^"]+)",\s*([0-9]+)\)')
TABLE_ENTRY_RE = re.compile(
    r'\{\s*name\s*:=\s*bytes\s+"([^"]+)",\s*'
    r'alias\s*:=\s*(none|some\s*\(bytes\s+"([^"]+)"\)),\s*'
    r'template\s*:=\s*bytes\s+"([^"]*)"',
    re.S,
)

META = 0x0000_1000_0000_0000
CTRL = 0x0000_2000_0000_0000
SHIFT = 0x0000_4000_0000_0000
IMPLIED_META = 0x0008_0000_0000_0000
MASK_KEY = 0x0000_00FF_FFFF_FFFF
MASK_MODIFIERS = 0x0000_FF00_0000_0000
MASK_NORMALIZE = MASK_KEY | MASK_MODIFIERS
USER = 0x0000_0001_0000_0000
USER_MAX = 1_000
NONE = 0x0000_0002_0000_0000
ANY = NONE + 4

COMMAND_ALIASES = {
    b"split-pane": b"split-window",
    b"splitp": b"split-window",
    b"server-info": b"show-messages -JT",
    b"info": b"show-messages -JT",
    b"choose-window": b"choose-tree -w",
    b"choose-session": b"choose-tree -s",
}


@dataclass(frozen=True)
class CommandSpec:
    name: bytes
    alias: bytes | None
    template: bytes


@dataclass(frozen=True)
class ValueText:
    data: bytes


@dataclass(frozen=True)
class RawBlock:
    groups: list[list[RawValue]]


@dataclass(frozen=True)
class ValueBlock:
    commands: list[ParsedCmd]


RawValue = Union[ValueText, RawBlock]
Value = Union[ValueText, ValueBlock]


@dataclass
class FlagUse:
    count: int
    omitted: bool
    values: list[bytes]


@dataclass
class ParsedCmd:
    name: bytes
    flags: dict[int, FlagUse]
    positionals: list[Value]


@dataclass(frozen=True)
class DefaultBinding:
    table: bytes
    key: int
    repeat: bool
    note: bytes | None
    command: bytes


def default_tmuxspec(repo_root: Path) -> Path:
    return checkout.tmuxspec(repo_root)


def unescape_lean_string(raw: str) -> bytes:
    out = bytearray()
    i = 0
    while i < len(raw):
        ch = raw[i]
        if ch == "\\" and i + 1 < len(raw):
            nxt = raw[i + 1]
            if nxt == "\\":
                out.append(ord("\\"))
            elif nxt == '"':
                out.append(ord('"'))
            elif nxt == "n":
                out.append(10)
            elif nxt == "r":
                out.append(13)
            elif nxt == "t":
                out.append(9)
            else:
                raise ValueError(f"unsupported Lean string escape \\{nxt}")
            i += 2
        else:
            out.extend(ch.encode("utf-8"))
            i += 1
    return bytes(out)


def load_key_names(path: Path) -> list[tuple[bytes, int]]:
    text = path.read_text(encoding="utf-8")
    rows = [(name.encode("ascii"), int(code, 10)) for name, code in KEY_ENTRY_RE.findall(text)]
    if not rows:
        raise ValueError(f"no key names found in {path}")
    return rows


def load_command_table(path: Path) -> list[CommandSpec]:
    text = path.read_text(encoding="utf-8")
    specs: list[CommandSpec] = []
    for name, alias_raw, alias_name, template in TABLE_ENTRY_RE.findall(text):
        alias = None if alias_raw == "none" else alias_name.encode("ascii")
        specs.append(CommandSpec(name.encode("ascii"), alias, template.encode("ascii")))
    if len(specs) != 92:
        raise ValueError(f"expected 92 commands in {path}, found {len(specs)}")
    return specs


def load_default_strings(path: Path) -> list[bytes]:
    text = path.read_text(encoding="utf-8")
    rows = [unescape_lean_string(m) for m in DEFAULT_BINDING_RE.findall(text)]
    if not rows:
        raise ValueError(f"no default bindings found in {path}")
    return rows


def parse_key_code(names: list[tuple[bytes, int]], text: bytes) -> int:
    if not text:
        raise ValueError("empty key")
    low = text.lower()
    if low == b"none":
        return NONE
    if low == b"any":
        return ANY
    mods = 0
    rest = text
    if len(rest) >= 2 and rest[0] == ord("^"):
        if len(rest) == 2:
            return (rest[1:2].lower()[0]) | CTRL
        mods |= CTRL
        rest = rest[1:]
    while len(rest) >= 2 and rest[1] == ord("-"):
        prefix = rest[0:1].lower()
        if prefix == b"c":
            mods |= CTRL
        elif prefix == b"m":
            mods |= META
        elif prefix == b"s":
            mods |= SHIFT
        else:
            raise ValueError(f"unknown modifier in key {text!r}")
        rest = rest[2:]
    if len(rest) == 1 and 32 <= rest[0] <= 127:
        return (rest[0] | mods) & MASK_NORMALIZE
    rest_low = rest.lower()
    for name, code in names:
        if name.lower() == rest_low:
            base = code if (mods & META) else (code & ~IMPLIED_META)
            return (base | mods) & MASK_NORMALIZE
    raise ValueError(f"unknown key {text!r}")


def lex_command_list(src: bytes, start: int = 0, stop_on_brace: bool = False) -> tuple[list[list[RawValue]], int]:
    commands: list[list[RawValue]] = []
    current: list[RawValue] = []
    i = start
    n = len(src)
    while i < n:
        while i < n and src[i] in (ord(" "), ord("\t")):
            i += 1
        if i >= n:
            break
        b = src[i]
        if b == ord("}") and stop_on_brace:
            if current:
                commands.append(current)
            return commands, i + 1
        if b == ord(";"):
            if current:
                commands.append(current)
                current = []
            i += 1
            continue
        if b == ord("{"):
            nested_groups, i = lex_command_list(src, i + 1, stop_on_brace=True)
            current.append(RawBlock(nested_groups))
            continue
        word = bytearray()
        while i < n:
            ch = src[i]
            if ch in (ord(" "), ord("\t"), ord(";")):
                break
            if ch == ord("}") and stop_on_brace:
                break
            if ch == ord("'"):
                i += 1
                while i < n and src[i] != ord("'"):
                    word.append(src[i])
                    i += 1
                if i >= n:
                    raise ValueError(f"unterminated single quote in {src!r}")
                i += 1
            elif ch == ord('"'):
                i += 1
                while i < n and src[i] != ord('"'):
                    if src[i] == ord("\\") and i + 1 < n and src[i + 1] in (ord('"'), ord("\\"), ord("$")):
                        word.append(src[i + 1])
                        i += 2
                    else:
                        word.append(src[i])
                        i += 1
                if i >= n:
                    raise ValueError(f"unterminated double quote in {src!r}")
                i += 1
            elif ch == ord("\\") and i + 1 < n:
                word.append(src[i + 1])
                i += 2
            else:
                word.append(ch)
                i += 1
        current.append(ValueText(bytes(word)))
    if stop_on_brace:
        raise ValueError(f"unterminated block in {src!r}")
    if current:
        commands.append(current)
    return commands, i


def lookup_command(table: list[CommandSpec], name: bytes) -> CommandSpec:
    found: CommandSpec | None = None
    ambiguous = False
    for spec in table:
        if spec.alias == name:
            return spec
        if not spec.name.startswith(name):
            continue
        if found is not None:
            ambiguous = True
        found = spec
        if spec.name == name:
            return spec
    if ambiguous or found is None:
        raise ValueError(f"command lookup failed for {name!r}")
    return found


def flag_mode(template: bytes, flag: int) -> str | None:
    if not (chr(flag).isascii() and chr(flag).isalnum()):
        return None
    idx = template.find(bytes([flag]))
    if idx < 0:
        return None
    if idx + 1 < len(template) and template[idx + 1] == ord(":"):
        if idx + 2 < len(template) and template[idx + 2] == ord(":"):
            return "optional"
        return "required"
    return "bare"


def skips_optional(arg: bytes) -> bool:
    return len(arg) >= 2 and arg[0] == ord("-") and (arg[1] == ord("-") or chr(arg[1]).isalpha())


def record_flag(flags: dict[int, FlagUse], flag: int, omitted: bool, value: bytes | None) -> None:
    if flag in flags:
        entry = flags[flag]
        entry.count += 1
        if value is not None:
            entry.values.append(value)
    else:
        flags[flag] = FlagUse(1, omitted, [] if value is None else [value])


def build_command(table: list[CommandSpec], raw: list[Union[RawValue, Value]]) -> ParsedCmd:
    if not raw or not isinstance(raw[0], ValueText):
        raise ValueError(f"expected command name in {raw!r}")
    cmd_name = raw[0].data
    if cmd_name in COMMAND_ALIASES:
        alias_groups, _ = lex_command_list(COMMAND_ALIASES[cmd_name])
        if len(alias_groups) != 1:
            raise ValueError(f"unexpected alias expansion for {cmd_name!r}")
        raw = alias_groups[0] + raw[1:]
        assert isinstance(raw[0], ValueText)
        cmd_name = raw[0].data
    spec = lookup_command(table, cmd_name)
    flags: dict[int, FlagUse] = {}
    i = 1
    while i < len(raw):
        val = raw[i]
        if not isinstance(val, ValueText) or len(val.data) < 2 or val.data[0] != ord("-"):
            break
        if val.data == b"--":
            i += 1
            break
        cluster = val.data[1:]
        i += 1
        for pos, ch in enumerate(cluster):
            mode = flag_mode(spec.template, ch)
            if mode is None:
                raise ValueError(f"unknown flag -{chr(ch)} for {spec.name!r}")
            rest = cluster[pos + 1 :]
            if mode == "bare":
                record_flag(flags, ch, False, None)
                continue
            if rest:
                record_flag(flags, ch, False, rest)
            elif i < len(raw):
                nxt = raw[i]
                if not isinstance(nxt, ValueText):
                    raise ValueError(f"flag -{chr(ch)} requires string value")
                if mode == "optional" and skips_optional(nxt.data):
                    record_flag(flags, ch, True, None)
                else:
                    record_flag(flags, ch, False, nxt.data)
                    i += 1
            elif mode == "optional":
                record_flag(flags, ch, True, None)
            else:
                raise ValueError(f"missing argument for -{chr(ch)} on {spec.name!r}")
            break
    positionals: list[Value] = []
    for val in raw[i:]:
        if isinstance(val, RawBlock):
            nested = [build_command(table, group) for group in val.groups]
            positionals.append(ValueBlock(nested))
        else:
            positionals.append(val)
    return ParsedCmd(spec.name, flags, positionals)


def escape_arg(value: bytes) -> bytes:
    if not value:
        return b"''"
    dquoted = b" #';${}%"
    if any(b in dquoted for b in value):
        quote = "double"
    elif ord('"') in value:
        quote = "single"
    else:
        quote = "bare"
    if len(value) == 1 and value[0] != ord(" ") and (quote != "bare" or value[0] == ord("~")):
        return b"\\" + value
    escaped = vis_bytes(quote, value)
    if quote == "single":
        return b"'" + escaped + b"'"
    if quote == "double":
        if escaped.startswith(b"~"):
            return b'"\\' + escaped + b'"'
        return b'"' + escaped + b'"'
    if escaped.startswith(b"~"):
        return b"\\" + escaped
    return escaped


def vis_bytes(quote: str, data: bytes) -> bytes:
    out = bytearray()
    n = len(data)
    for idx, b in enumerate(data):
        nxt = data[idx + 1] if idx + 1 < n else None
        if quote == "double" and b == ord("$") and nxt is not None and (
            chr(nxt).isalpha() or nxt in (ord("_"), ord("{"))
        ):
            out.extend(b"\\$")
        elif 0x20 <= b <= 0x7E:
            if b == ord("\\") or (quote == "double" and b == ord('"')):
                out.append(ord("\\"))
            out.append(b)
        elif b == 7:
            out.extend(b"\\a")
        elif b == 8:
            out.extend(b"\\b")
        elif b == 9:
            out.extend(b"\\t")
        elif b == 10:
            out.extend(b"\\n")
        elif b == 11:
            out.extend(b"\\v")
        elif b == 12:
            out.extend(b"\\f")
        elif b == 13:
            out.extend(b"\\r")
        else:
            out.extend(f"\\{b:03o}".encode("ascii"))
    return bytes(out)


def print_cmd(cmd: ParsedCmd) -> bytes:
    words: list[bytes] = [cmd.name]
    ordered = sorted(cmd.flags.items(), key=lambda pair: pair[0])
    bare = bytearray()
    for flag, use in ordered:
        if not use.omitted and not use.values:
            bare.extend([flag] * use.count)
    if bare:
        words.append(b"-" + bytes(bare))
    last_omitted = False
    for flag, use in ordered:
        if use.omitted:
            words.append(bytes([ord("-"), flag]))
            last_omitted = True
        elif use.values:
            for val in use.values:
                words.append(bytes([ord("-"), flag]))
                words.append(escape_arg(val))
            last_omitted = False
    if last_omitted:
        words.append(b"--")
    for val in cmd.positionals:
        if isinstance(val, ValueText):
            words.append(escape_arg(val.data))
        else:
            inner = print_list(val.commands, escaped=False)
            if inner:
                words.append(b"{ " + inner + b" }")
            else:
                words.append(b"{  }")
    return b" ".join(words)


def print_list(commands: list[ParsedCmd], escaped: bool) -> bytes:
    sep = b" \\; " if escaped else b" ; "
    return sep.join(print_cmd(cmd) for cmd in commands)


def compile_default_binding(
    table: list[CommandSpec], key_names: list[tuple[bytes, int]], line: bytes
) -> DefaultBinding:
    groups, _ = lex_command_list(line)
    if len(groups) != 1:
        raise ValueError(f"expected one command in default binding: {line!r}")
    cmd = build_command(table, groups[0])
    if cmd.name != b"bind-key" or len(cmd.positionals) < 2:
        raise ValueError(f"bad default binding command: {line!r}")
    if ord("T") in cmd.flags:
        tbl = cmd.flags[ord("T")].values[-1]
    elif ord("n") in cmd.flags:
        tbl = b"root"
    else:
        tbl = b"prefix"
    repeat = ord("r") in cmd.flags
    note = cmd.flags[ord("N")].values[-1] if ord("N") in cmd.flags else None
    key_val = cmd.positionals[0]
    if not isinstance(key_val, ValueText):
        raise ValueError(f"non-text key in default binding: {line!r}")
    key_code = parse_key_code(key_names, key_val.data)
    body = cmd.positionals[1:]
    if len(body) == 1 and isinstance(body[0], ValueBlock):
        body_cmds = body[0].commands
    elif len(body) == 1 and isinstance(body[0], ValueText):
        nested, _ = lex_command_list(body[0].data)
        body_cmds = [build_command(table, g) for g in nested]
    else:
        body_cmds = [build_command(table, body)]
    return DefaultBinding(tbl, key_code, repeat, note, print_list(body_cmds, escaped=True))


def format_u64_hex(value: int) -> str:
    if value <= 0xFFFF:
        return f"0x{value:04x}"
    raw = f"{value:016x}"
    return f"0x{raw[0:4]}_{raw[4:8]}_{raw[8:12]}_{raw[12:16]}"


def rust_byte_literal(data: bytes) -> str:
    out = ['b"']
    for b in data:
        if b == ord("\\"):
            out.append("\\\\")
        elif b == ord('"'):
            out.append('\\"')
        elif 0x20 <= b <= 0x7E:
            out.append(chr(b))
        else:
            out.append(f"\\x{b:02x}")
    out.append('"')
    return "".join(out)


def render_rust(bindings: list[DefaultBinding]) -> str:
    lines = [
        "#[derive(Clone, Copy, Debug, PartialEq, Eq)]",
        "pub(super) struct DefaultBinding {",
        "    pub(super) table: &'static [u8],",
        "    pub(super) key: u64,",
        "    pub(super) repeat: bool,",
        "    pub(super) note: Option<&'static [u8]>,",
        "    pub(super) command: &'static [u8],",
        "}",
        "",
        "#[rustfmt::skip]",
        "pub(super) const DEFAULT_BINDINGS: &[DefaultBinding] = &[",
    ]
    for item in bindings:
        note_str = "None" if item.note is None else f"Some({rust_byte_literal(item.note)})"
        repeat_str = "true" if item.repeat else "false"
        lines.append(
            "    DefaultBinding { "
            f"table: {rust_byte_literal(item.table)}, "
            f"key: {format_u64_hex(item.key)}, "
            f"repeat: {repeat_str}, "
            f"note: {note_str}, "
            f"command: {rust_byte_literal(item.command)} "
            "},"
        )
    lines.append("];")
    lines.append("")
    return "\n".join(lines)


def main() -> None:
    repo_root = Path(__file__).resolve().parents[2]
    tmuxspec_root = default_tmuxspec(repo_root)
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--source",
        type=Path,
        default=tmuxspec_root / "Tmuxspec" / "Server" / "DefaultBindings.lean",
    )
    parser.add_argument(
        "--table",
        type=Path,
        default=tmuxspec_root / "Tmuxspec" / "Parse" / "Table.lean",
    )
    parser.add_argument(
        "--key-names",
        type=Path,
        default=tmuxspec_root / "Tmuxspec" / "Options" / "KeyNames.lean",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=repo_root / "crates" / "multiplexer-state" / "src" / "keys" / "defaults.rs",
    )
    args = parser.parse_args()
    table = load_command_table(args.table)
    key_names = load_key_names(args.key_names)
    raw_lines = load_default_strings(args.source)
    bindings = [compile_default_binding(table, key_names, line) for line in raw_lines]
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(render_rust(bindings), encoding="utf-8")


if __name__ == "__main__":
    main()
