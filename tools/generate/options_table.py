#!/usr/bin/env python3
from __future__ import annotations

import argparse
import checkout
import json
import re
from pathlib import Path


def default_source(repo_root: Path) -> Path:
    return checkout.tmuxspec(repo_root) / "Tmuxspec" / "Options" / "Table.lean"


class LeanCursor:
    def __init__(self, text: str, pos: int = 0) -> None:
        self.text = text
        self.pos = pos

    def skip_ws(self) -> None:
        while self.pos < len(self.text) and self.text[self.pos].isspace():
            self.pos += 1

    def consume(self, literal: str) -> None:
        self.skip_ws()
        if not self.text.startswith(literal, self.pos):
            snippet = self.text[self.pos : self.pos + 40]
            raise ValueError(f"expected {literal!r} at {self.pos}, got {snippet!r}")
        self.pos += len(literal)

    def try_consume(self, literal: str) -> bool:
        self.skip_ws()
        if self.text.startswith(literal, self.pos):
            self.pos += len(literal)
            return True
        return False

    def read_ident(self) -> str:
        self.skip_ws()
        match = re.match(r"[A-Za-z_][A-Za-z0-9_]*", self.text[self.pos :])
        if not match:
            raise ValueError(f"expected ident at {self.pos}")
        self.pos += len(match.group(0))
        return match.group(0)

    def read_int(self) -> int:
        self.skip_ws()
        match = re.match(r"-?[0-9]+", self.text[self.pos :])
        if not match:
            raise ValueError(f"expected int at {self.pos}")
        self.pos += len(match.group(0))
        return int(match.group(0), 10)

    def read_bool(self) -> bool:
        ident = self.read_ident()
        if ident == "true":
            return True
        if ident == "false":
            return False
        raise ValueError(f"expected bool, got {ident!r}")

    def read_string_literal(self) -> bytes:
        self.consume('"')
        out = bytearray()
        while self.pos < len(self.text):
            ch = self.text[self.pos]
            self.pos += 1
            if ch == '"':
                return bytes(out)
            if ch == "\\":
                if self.pos >= len(self.text):
                    raise ValueError("unterminated escape")
                esc = self.text[self.pos]
                self.pos += 1
                if esc == '"':
                    out.append(ord('"'))
                elif esc == "\\":
                    out.append(ord("\\"))
                elif esc == "n":
                    out.append(ord("\n"))
                elif esc == "r":
                    out.append(ord("\r"))
                elif esc == "t":
                    out.append(ord("\t"))
                else:
                    raise ValueError(f"unknown escape \\{esc}")
            else:
                out.extend(ch.encode("utf-8"))
        raise ValueError("unterminated string literal")

    def read_bytes(self) -> bytes:
        self.skip_ws()
        if self.try_consume("("):
            value = self.read_bytes()
            self.consume(")")
            return value
        if self.try_consume("bytes"):
            return self.read_string_literal()
        if self.try_consume("["):
            out = bytearray()
            self.skip_ws()
            if self.try_consume("]"):
                return bytes(out)
            while True:
                n = self.read_int()
                if n < 0 or n > 255:
                    raise ValueError(f"byte out of range: {n}")
                out.append(n)
                if not self.try_consume(","):
                    break
            self.consume("]")
            return bytes(out)
        snippet = self.text[self.pos : self.pos + 40]
        raise ValueError(f"expected bytes expr at {self.pos}, got {snippet!r}")

    def read_bytes_list(self) -> list[bytes]:
        self.consume("[")
        items: list[bytes] = []
        self.skip_ws()
        if self.try_consume("]"):
            return items
        while True:
            items.append(self.read_bytes())
            if not self.try_consume(","):
                break
        self.consume("]")
        return items

    def read_opt_bytes(self) -> bytes | None:
        self.skip_ws()
        if self.try_consume("none"):
            return None
        self.consume("some")
        return self.read_bytes()

    def read_opt_bytes_list(self) -> list[bytes] | None:
        self.skip_ws()
        if self.try_consume("none"):
            return None
        self.consume("some")
        return self.read_bytes_list()


def parse_row(cur: LeanCursor) -> dict[str, object]:
    cur.consume("{")
    fields: dict[str, object] = {}
    while True:
        cur.skip_ws()
        if cur.try_consume("}"):
            break
        key = cur.read_ident()
        cur.consume(":=")
        if key == "name":
            fields[key] = cur.read_bytes()
        elif key == "type":
            cur.consume(".")
            fields[key] = cur.read_ident()
        elif key in (
            "server",
            "session",
            "window",
            "pane",
            "isArray",
            "isHook",
            "isStyle",
            "isColour",
        ):
            fields[key] = cur.read_bool()
        elif key in ("minimum", "maximum", "defaultNum"):
            fields[key] = cur.read_int()
        elif key == "choices":
            fields[key] = cur.read_bytes_list()
        elif key in ("defaultStr", "separator", "pattern", "unit"):
            fields[key] = cur.read_opt_bytes()
        elif key == "defaultArr":
            fields[key] = cur.read_opt_bytes_list()
        else:
            raise ValueError(f"unknown row field: {key}")
        cur.try_consume(",")
    return fields


def parse_catalog(lean_text: str) -> tuple[list[dict[str, object]], list[tuple[bytes, bytes]]]:
    rows_marker = lean_text.find("rows := #[")
    if rows_marker == -1:
        raise ValueError("missing rows marker")
    cur = LeanCursor(lean_text, rows_marker + len("rows := #["))
    rows: list[dict[str, object]] = []
    while True:
        cur.skip_ws()
        if cur.try_consume("]"):
            break
        rows.append(parse_row(cur))
        cur.try_consume(",")

    cur.consume("renames := [")
    renames: list[tuple[bytes, bytes]] = []
    while True:
        cur.skip_ws()
        if cur.try_consume("]"):
            break
        cur.consume("(")
        src = cur.read_bytes()
        cur.consume(",")
        dst = cur.read_bytes()
        cur.consume(")")
        renames.append((src, dst))
        cur.try_consume(",")
    return rows, renames


def rust_bytes(data: bytes) -> str:
    parts = ['b"']
    for b in data:
        if b == ord("\\"):
            parts.append("\\\\")
        elif b == ord('"'):
            parts.append('\\"')
        elif b == ord("\n"):
            parts.append("\\n")
        elif b == ord("\r"):
            parts.append("\\r")
        elif b == ord("\t"):
            parts.append("\\t")
        elif 0x20 <= b <= 0x7E:
            parts.append(chr(b))
        else:
            parts.append(f"\\x{b:02x}")
    parts.append('"')
    return "".join(parts)


def rust_opt_bytes(data: bytes | None) -> str:
    if data is None:
        return "None"
    return f"Some({rust_bytes(data)})"


def format_dec(value: int) -> str:
    if value < 10_000:
        return str(value)
    return f"{value:_}"


def format_u64(value: int) -> str:
    if value <= 0xFFFF:
        return str(value)
    raw = f"{value:016x}"
    return f"0x{raw[0:4]}_{raw[4:8]}_{raw[8:12]}_{raw[12:16]}"


TYPE_MAP = {
    "string": "OptionType::String",
    "number": "OptionType::Number",
    "key": "OptionType::Key",
    "colour": "OptionType::Colour",
    "flag": "OptionType::Flag",
    "choice": "OptionType::Choice",
    "command": "OptionType::Command",
}


def load_texts(path: Path, rows: list[dict[str, object]]) -> dict[bytes, bytes]:
    raw = json.loads(path.read_text(encoding="utf-8"))
    texts = {name.encode("utf-8"): text.encode("utf-8") for name, text in raw.items()}
    names = {row["name"] for row in rows}
    unknown = sorted(name for name in texts if name not in names)
    if unknown:
        raise ValueError(f"descriptions for options not in the table: {unknown}")
    return texts


def render_rust(
    rows: list[dict[str, object]],
    renames: list[tuple[bytes, bytes]],
    texts: dict[bytes, bytes],
) -> str:
    hooks = sum(1 for row in rows if row["isHook"])
    lines = [
        "use crate::spec::{OptionFlags, OptionRename, OptionSpec, OptionType, ScopeMask};",
        "",
        f"/// Built-in option definitions for tmux, including its {hooks} built-in hooks.",
        "///",
        f"/// The table holds {len(rows)} rows in tmux's own grouping rather than alphabetical",
        "/// order. Look up a row by exact name with [`search_builtin`], resolve",
        "/// abbreviations and renames with [`match_option_name`], or index a row with",
        "/// [`RowId::index`].",
        "///",
        "/// [`RowId::index`]: crate::RowId::index",
        "/// [`match_option_name`]: crate::match_option_name",
        "/// [`search_builtin`]: crate::search_builtin",
        "#[rustfmt::skip]",
        "pub const OPTION_TABLE: &[OptionSpec] = &[",
    ]
    for row in rows:
        scope_bits = (
            (1 if row["server"] else 0)
            | (2 if row["session"] else 0)
            | (4 if row["window"] else 0)
            | (8 if row["pane"] else 0)
        )
        flag_bits = (
            (1 if row["isArray"] else 0)
            | (2 if row["isHook"] else 0)
            | (4 if row["isStyle"] else 0)
            | (8 if row["isColour"] else 0)
        )
        choices = row["choices"]
        assert isinstance(choices, list)
        choices_str = ", ".join(rust_bytes(c) for c in choices)
        default_arr = row["defaultArr"]
        if default_arr is None:
            default_arr_str = "None"
        else:
            assert isinstance(default_arr, list)
            arr_items = ", ".join(rust_bytes(item) for item in default_arr)
            default_arr_str = f"Some(&[{arr_items}])"
        lines.append("    OptionSpec {")
        lines.append(f"        name: {rust_bytes(row['name'])},")
        lines.append(f"        option_type: {TYPE_MAP[str(row['type'])]},")
        lines.append(f"        scopes: ScopeMask::from_bits({scope_bits}),")
        lines.append(f"        flags: OptionFlags::from_bits({flag_bits}),")
        lines.append(f"        minimum: {format_dec(int(row['minimum']))},")
        lines.append(f"        maximum: {format_dec(int(row['maximum']))},")
        lines.append(f"        choices: &[{choices_str}],")
        lines.append(f"        default_str: {rust_opt_bytes(row['defaultStr'])},")
        lines.append(f"        default_num: {format_u64(int(row['defaultNum']))},")
        lines.append(f"        default_arr: {default_arr_str},")
        lines.append(f"        separator: {rust_opt_bytes(row['separator'])},")
        lines.append(f"        pattern: {rust_opt_bytes(row['pattern'])},")
        lines.append(f"        unit: {rust_opt_bytes(row['unit'])},")
        lines.append(f"        text: {rust_opt_bytes(texts.get(row['name']))},")
        lines.append("    },")
    lines.append("];")
    lines.append("")
    lines.append("/// Legacy option names mapped to the names tmux uses now.")
    lines.append("///")
    lines.append(f"/// Contains the {len(renames)} US `color` spellings mapped to tmux's `colour` names,")
    lines.append("/// consulted by [`map_name`] and [`match_option_name`].")
    lines.append("///")
    lines.append("/// [`map_name`]: crate::map_name")
    lines.append("/// [`match_option_name`]: crate::match_option_name")
    lines.append("#[rustfmt::skip]")
    lines.append("pub const OPTION_RENAMES: &[OptionRename] = &[")
    for src, dst in renames:
        lines.append(
            f"    OptionRename {{ from: {rust_bytes(src)}, to: {rust_bytes(dst)} }},"
        )
    lines.append("];")
    lines.append("")
    return "\n".join(lines)


def main() -> None:
    repo_root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", type=Path, default=default_source(repo_root))
    parser.add_argument(
        "--output",
        type=Path,
        default=repo_root / "crates" / "multiplexer-options" / "src" / "table.rs",
    )
    parser.add_argument(
        "--texts",
        type=Path,
        default=Path(__file__).resolve().with_name("option_texts.json"),
    )
    args = parser.parse_args()
    lean_text = args.source.read_text(encoding="utf-8")
    rows, renames = parse_catalog(lean_text)
    texts = load_texts(args.texts, rows)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(render_rust(rows, renames, texts), encoding="utf-8")


if __name__ == "__main__":
    main()
