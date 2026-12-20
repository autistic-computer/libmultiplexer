#!/usr/bin/env python3
import argparse
import checkout
import re
from pathlib import Path

ENTRY_RE = re.compile(
    r'\{\s*name\s*:=\s*bytes\s*"([^"]*)",\s*'
    r'alias\s*:=\s*(none|some\s*\(bytes\s*"([^"]*)"\)),\s*'
    r'template\s*:=\s*bytes\s*"([^"]*)",\s*'
    r'lower\s*:=\s*(\d+),\s*'
    r'upper\s*:=\s*(none|some\s*(\d+)),\s*'
    r'usage\s*:=\s*bytes\s*"([^"]*)",\s*'
    r'policy\s*:=\s*([^\n]+?)\s*\}',
    re.MULTILINE,
)

RULE_FLAG_RE = re.compile(r'^\(\.flagPresent\s+(\d+),\s*(\.[a-zA-Z]+)\)$')
RULE_INDEX_RE = re.compile(r'^\(\.indexIn\s+\[([0-9,\s]*)\],\s*(\.[a-zA-Z]+)\)$')


def default_source(repo_root: Path) -> Path:
    return checkout.tmuxspec(repo_root) / "Tmuxspec" / "Parse" / "Table.lean"


def rust_bytes(value: str) -> str:
    escaped = value.replace("\\", "\\\\").replace('"', '\\"')
    return f'b"{escaped}"'


def rust_kind(name: str) -> str:
    return "".join(part.capitalize() for part in name.split("-"))


def rust_pos_kind(token: str) -> str:
    mapping = {
        ".string": "PosKind::String",
        ".commands": "PosKind::Commands",
        ".either": "PosKind::Either",
    }
    if token not in mapping:
        raise ValueError(f"unsupported PosKind: {token}")
    return mapping[token]


def split_top_level(text: str) -> list[str]:
    parts: list[str] = []
    depth = 0
    start = 0
    for idx, ch in enumerate(text):
        if ch in "([":
            depth += 1
        elif ch in ")]":
            depth -= 1
        elif ch == "," and depth == 0:
            part = text[start:idx].strip()
            if part:
                parts.append(part)
            start = idx + 1
    tail = text[start:].strip()
    if tail:
        parts.append(tail)
    return parts


def parse_policy(raw: str) -> str:
    text = raw.strip()
    if text == "none":
        return "None"
    if text == "some (.menuItems)":
        return "Some(PosPolicy::MenuItems)"
    match = re.match(r"^some\s*\(\.rules\s*\[(.*)\]\s*(\.[a-zA-Z]+)\)$", text)
    if not match:
        raise ValueError(f"unsupported policy: {text}")
    rules_body = match.group(1).strip()
    fallback = rust_pos_kind(match.group(2))
    if not rules_body:
        return f"Some(PosPolicy::Rules {{ rules: &[], fallback: {fallback} }})"
    rendered_rules: list[str] = []
    for rule_text in split_top_level(rules_body):
        flag_match = RULE_FLAG_RE.match(rule_text)
        if flag_match:
            flag_byte = int(flag_match.group(1))
            kind = rust_pos_kind(flag_match.group(2))
            rendered_rules.append(
                f"PosRule {{ test: PosTest::FlagPresent({flag_byte}), kind: {kind} }}"
            )
            continue
        index_match = RULE_INDEX_RE.match(rule_text)
        if index_match:
            indices = [tok.strip() for tok in index_match.group(1).split(",") if tok.strip()]
            kind = rust_pos_kind(index_match.group(2))
            idx_list = ", ".join(indices)
            rendered_rules.append(
                f"PosRule {{ test: PosTest::IndexIn(&[{idx_list}]), kind: {kind} }}"
            )
            continue
        raise ValueError(f"unsupported policy rule: {rule_text}")
    joined = ", ".join(rendered_rules)
    return f"Some(PosPolicy::Rules {{ rules: &[{joined}], fallback: {fallback} }})"


def parse_entries(lean_text: str) -> list[dict[str, object]]:
    entries: list[dict[str, object]] = []
    for match in ENTRY_RE.finditer(lean_text):
        name = match.group(1)
        alias = match.group(3)
        template = match.group(4)
        lower = int(match.group(5))
        upper = int(match.group(7)) if match.group(7) is not None else None
        usage = match.group(8)
        policy = parse_policy(match.group(9))
        entries.append(
            {
                "name": name,
                "kind": rust_kind(name),
                "alias": alias,
                "template": template,
                "lower": lower,
                "upper": upper,
                "usage": usage,
                "policy": policy,
            }
        )
    if len(entries) != 92:
        raise ValueError(f"expected 92 command entries, found {len(entries)}")
    return entries


def render_rust(entries: list[dict[str, object]]) -> str:
    lines = [
        "use crate::table::{ArgsTemplate, CommandEntry, CommandKind, PosKind, PosPolicy, PosRule, PosTest};",
        "",
        f"/// Metadata for all {len(entries)} tmux commands, indexed by [`CommandKind::index`].",
        "///",
        "/// Every entry in this table has `template: Some(...)`.",
        "#[rustfmt::skip]",
        f"pub const COMMAND_TABLE: [CommandEntry; {len(entries)}] = [",
    ]
    for entry in entries:
        alias = "None" if entry["alias"] is None else f"Some({rust_bytes(str(entry['alias']))})"
        upper = "None" if entry["upper"] is None else f"Some({entry['upper']})"
        lines.append("    CommandEntry {")
        lines.append(f"        kind: CommandKind::{entry['kind']},")
        lines.append(f"        name: {rust_bytes(str(entry['name']))},")
        lines.append(f"        alias: {alias},")
        lines.append("        template: Some(ArgsTemplate {")
        lines.append(f"            flags: {rust_bytes(str(entry['template']))},")
        lines.append(f"            lower: {entry['lower']},")
        lines.append(f"            upper: {upper},")
        lines.append(f"            usage: {rust_bytes(str(entry['usage']))},")
        lines.append("        }),")
        lines.append("    },")
    lines.append("];")
    lines.append("")
    lines.append(f"/// Positional-value policies for all {len(entries)} commands, indexed by")
    lines.append("/// [`CommandKind::index`].")
    lines.append("///")
    lines.append("/// `None` means every positional argument must be a string")
    lines.append("/// ([`PosKind::String`]).")
    lines.append("#[rustfmt::skip]")
    lines.append(f"pub const COMMAND_POLICIES: [Option<PosPolicy>; {len(entries)}] = [")
    for entry in entries:
        lines.append(f"    {entry['policy']},")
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
        default=repo_root / "crates" / "multiplexer-lang" / "src" / "table_data.rs",
    )
    args = parser.parse_args()
    lean_text = args.source.read_text(encoding="utf-8")
    entries = parse_entries(lean_text)
    args.output.write_text(render_rust(entries), encoding="utf-8")


if __name__ == "__main__":
    main()
