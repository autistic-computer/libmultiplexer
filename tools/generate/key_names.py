#!/usr/bin/env python3
from __future__ import annotations

import argparse
import checkout
import re
from pathlib import Path

TABLE_START_RE = re.compile(
    r"^(?:private\s+)?def\s+\w+\s*:\s*List\s*\(Bytes\s*×\s*Nat\)\s*:=\s*\[\s*$"
)
ENTRY_RE = re.compile(r'^\(bytes "([^"]+)",\s*([0-9]+)\),?$')


def default_source(repo_root: Path) -> Path:
    return checkout.tmuxspec(repo_root) / "Tmuxspec" / "Options" / "KeyNames.lean"


def format_u64_hex(value: int) -> str:
    if value <= 0xFFFF:
        return f"0x{value:04x}"
    raw = f"{value:016x}"
    return f"0x{raw[0:4]}_{raw[4:8]}_{raw[8:12]}_{raw[12:16]}"


def parse_entries(lean_text: str) -> list[tuple[str, int]]:
    rows: list[tuple[str, int]] = []
    in_table = False
    tables = 0
    for line_no, raw_line in enumerate(lean_text.splitlines(), 1):
        stripped = raw_line.strip()
        if not in_table:
            if TABLE_START_RE.fullmatch(stripped):
                in_table = True
                tables += 1
            elif stripped.startswith("(bytes "):
                raise ValueError(f"line {line_no}: row outside table body: {stripped}")
            continue
        if stripped == "]":
            in_table = False
            continue
        if not stripped:
            continue
        match = ENTRY_RE.fullmatch(stripped)
        if match is None:
            raise ValueError(f"line {line_no}: cannot parse row: {stripped}")
        name, code_str = match.groups()
        code = int(code_str, 10)
        if code < 0 or code >= (1 << 64):
            raise ValueError(f"line {line_no}: key code out of range for {name}: {code}")
        rows.append((name, code))
    if in_table:
        raise ValueError("unterminated key names table body")
    if tables == 0 or not rows:
        raise ValueError("no key names found")
    return rows


def render_rust(rows: list[tuple[str, int]]) -> str:
    lines = [
        "#[derive(Clone, Copy, Debug, PartialEq, Eq)]",
        "pub(super) struct NamedKey {",
        "    pub(super) name: &'static [u8],",
        "    pub(super) code: u64,",
        "}",
        "",
        "#[rustfmt::skip]",
        "pub(super) const NAMED_KEYS: &[NamedKey] = &[",
    ]
    for name, code in rows:
        escaped = name.replace("\\", "\\\\").replace('"', '\\"')
        lines.append(
            f'    NamedKey {{ name: b"{escaped}", code: {format_u64_hex(code)} }},'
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
        default=repo_root / "crates" / "multiplexer-text" / "src" / "key" / "table.rs",
    )
    args = parser.parse_args()
    lean_text = args.source.read_text(encoding="utf-8")
    rows = parse_entries(lean_text)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(render_rust(rows), encoding="utf-8")


if __name__ == "__main__":
    main()
