#!/usr/bin/env python3
import argparse
import checkout
import re
from pathlib import Path

ARRAY_START_RE = re.compile(
    r"^\s*(?:private\s+)?def\s+widthRanges\b.*:=\s*#\[\s*$"
)
ROW_RE = re.compile(
    r"^\(\s*0x([0-9a-fA-F]+)\s*,\s*0x([0-9a-fA-F]+)\s*,\s*(true|false)\s*\)\s*(,?)$"
)


def default_source(repo_root: Path) -> Path:
    return checkout.tmuxspec(repo_root) / "Tmuxspec" / "Format" / "WidthTable.lean"


def format_hex(value: int) -> str:
    if value <= 0xFFFF:
        return f"0x{value:04x}"
    return f"0x{value >> 16:x}_{value & 0xFFFF:04x}"


def parse_ranges(lean_text: str) -> list[tuple[int, int, int]]:
    rows: list[tuple[int, int, int]] = []
    in_array = False
    found_array = False
    expect_end = False

    for line_no, raw_line in enumerate(lean_text.splitlines(), start=1):
        if not in_array:
            if ARRAY_START_RE.match(raw_line):
                if found_array:
                    raise ValueError(
                        f"line {line_no}: duplicate widthRanges array declaration"
                    )
                in_array = True
                found_array = True
            continue

        stripped = raw_line.strip()
        if not stripped:
            continue
        if stripped == "]":
            in_array = False
            continue
        if expect_end:
            raise ValueError(
                f"line {line_no}: unexpected row after entry without trailing comma: {stripped!r}"
            )

        match = ROW_RE.fullmatch(stripped)
        if match is None:
            raise ValueError(f"line {line_no}: invalid width range row: {stripped!r}")

        first_hex, last_hex, wide_flag, comma = match.groups()
        first = int(first_hex, 16)
        last = int(last_hex, 16)
        width = 2 if wide_flag == "true" else 0
        if first > last:
            raise ValueError(f"line {line_no}: inverted range: {first:#x}..={last:#x}")
        if rows and rows[-1][1] >= first:
            raise ValueError(
                f"line {line_no}: unsorted or overlapping range: {rows[-1][1]:#x} >= {first:#x}"
            )
        rows.append((first, last, width))
        if not comma:
            expect_end = True

    if not found_array:
        raise ValueError("widthRanges array declaration not found")
    if in_array:
        raise ValueError("unterminated widthRanges array")
    if not rows:
        raise ValueError("no width ranges found")
    return rows


def render_rust(rows: list[tuple[int, int, int]]) -> str:
    lines = [
        "#[derive(Clone, Copy, Debug, PartialEq, Eq)]",
        "pub(crate) struct WidthRange {",
        "    pub(crate) first: u32,",
        "    pub(crate) last: u32,",
        "    pub(crate) width: u8,",
        "}",
        "",
        "#[rustfmt::skip]",
        "pub(crate) const WIDTH_RANGES: &[WidthRange] = &[",
    ]
    for first, last, width in rows:
        lines.append(
            f"    WidthRange {{ first: {format_hex(first)}, last: {format_hex(last)}, width: {width} }},"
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
        default=repo_root / "crates" / "multiplexer-text" / "src" / "width_table.rs",
    )
    args = parser.parse_args()
    lean_text = args.source.read_text(encoding="utf-8")
    rows = parse_ranges(lean_text)
    args.output.write_text(render_rust(rows), encoding="utf-8")


if __name__ == "__main__":
    main()
