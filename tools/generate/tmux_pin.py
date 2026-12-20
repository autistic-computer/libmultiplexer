#!/usr/bin/env python3
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

VERSION_RE = re.compile(r"[0-9]+\.[0-9]+[a-z]?")
COMMIT_RE = re.compile(r"[0-9a-f]{40}")
CARGO_VERSION_RE = re.compile(
    r'^version = "([0-9]+\.[0-9]+\.[0-9]+)(?:\+tmux\.[0-9a-z.]+)?"$', re.MULTILINE
)
HEADER_VERSION_RE = re.compile(r'^#define MUX_TMUX_VERSION "[^"\n]*"$', re.MULTILINE)
HEADER_COMMIT_RE = re.compile(r'^#define MUX_TMUX_COMMIT "[^"\n]*"$', re.MULTILINE)
PROSE_VERSION_RE = re.compile(r"(?<=\btmux )[0-9]+\.[0-9]+[a-z]?(?![0-9a-z])")
README_VERSION_RE = re.compile(r"^version:\u00a0[^<\n]*<br>$", re.MULTILINE)
NOTICE_PIN_RE = re.compile(r"at the [0-9]+\.[0-9]+[a-z]? tag, commit `[0-9a-f]{40}`")
CONFORMANCE_PIN_RE = re.compile(r"(?<=\btmux )[0-9]+\.[0-9]+[a-z]? at commit `[0-9a-f]{40}`")


def read_pin(path: Path) -> tuple[str, str]:
    fields: dict[str, str] = {}
    for line_no, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        key, separator, value = line.partition("=")
        if not separator or key in fields:
            raise ValueError(f"{path}:{line_no}: expected one key=value per key: {line}")
        fields[key] = value
    if sorted(fields) != ["commit", "version"]:
        raise ValueError(f"{path}: expected the keys version and commit, found {sorted(fields)}")
    version = fields["version"]
    commit = fields["commit"]
    if VERSION_RE.fullmatch(version) is None:
        raise ValueError(f"{path}: version is not MAJOR.MINOR and an optional letter: {version}")
    if COMMIT_RE.fullmatch(commit) is None:
        raise ValueError(f"{path}: commit is not 40 lowercase hex digits: {commit}")
    return version, commit


def replace_once(pattern: re.Pattern[str], replacement: str, text: str, path: Path) -> str:
    result, count = pattern.subn(lambda _: replacement, text)
    if count != 1:
        raise ValueError(f"{path}: expected one line matching {pattern.pattern}, found {count}")
    return result


def render_rust(version: str, commit: str) -> str:
    lines = [
        "/// The upstream tmux release this crate restates.",
        "///",
        "/// The `version` format variable reports it, and a new pane receives it as",
        "/// `TERM_PROGRAM_VERSION`.",
        f'pub const TMUX_VERSION: &str = "{version}";',
        "",
        "/// The commit of the upstream tmux repository behind [`TMUX_VERSION`].",
        "///",
        "/// Every comparison with tmux runs against a tmux built from this commit.",
        f'pub const TMUX_COMMIT: &str = "{commit}";',
        "",
    ]
    return "\n".join(lines)


def render_header(text: str, version: str, commit: str, path: Path) -> str:
    text = replace_once(HEADER_VERSION_RE, f'#define MUX_TMUX_VERSION "{version}"', text, path)
    return replace_once(HEADER_COMMIT_RE, f'#define MUX_TMUX_COMMIT "{commit}"', text, path)


def render_cargo(text: str, version: str, path: Path) -> str:
    match = CARGO_VERSION_RE.search(text)
    if match is None:
        raise ValueError(f"{path}: no workspace version line")
    return replace_once(CARGO_VERSION_RE, f'version = "{match.group(1)}+tmux.{version}"', text, path)


def replace_all(pattern: re.Pattern[str], replacement: str, text: str, path: Path) -> str:
    result, count = pattern.subn(lambda _: replacement, text)
    if count == 0:
        raise ValueError(f"{path}: nothing matches {pattern.pattern}")
    return result


def render_readme(text: str, version: str, cargo_text: str, path: Path) -> str:
    match = CARGO_VERSION_RE.search(cargo_text)
    if match is None:
        raise ValueError("Cargo.toml: no workspace version line")
    text = replace_once(
        README_VERSION_RE, f"version:\u00a0{match.group(1)}+tmux.{version}<br>", text, path
    )
    return replace_all(PROSE_VERSION_RE, version, text, path)


def main() -> int:
    repo_root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser()
    parser.add_argument("--pin", type=Path, default=repo_root / "tools" / "reference" / "tmux.pin")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()

    rust = repo_root / "crates" / "multiplexer-engine" / "src" / "upstream.rs"
    header = repo_root / "crates" / "multiplexer-ffi" / "include" / "multiplexer.h"
    cargo = repo_root / "Cargo.toml"
    readme = repo_root / "README.md"
    embedding = repo_root / "EMBEDDING.md"
    notice = repo_root / "NOTICE.md"
    conformance = repo_root / "docs" / "conformance.md"
    try:
        version, commit = read_pin(args.pin)
        cargo_text = render_cargo(cargo.read_text(encoding="utf-8"), version, cargo)
        outputs = {
            rust: render_rust(version, commit),
            header: render_header(header.read_text(encoding="utf-8"), version, commit, header),
            cargo: cargo_text,
            readme: render_readme(readme.read_text(encoding="utf-8"), version, cargo_text, readme),
            embedding: replace_all(
                PROSE_VERSION_RE, version, embedding.read_text(encoding="utf-8"), embedding
            ),
            notice: replace_once(
                NOTICE_PIN_RE,
                f"at the {version} tag, commit `{commit}`",
                notice.read_text(encoding="utf-8"),
                notice,
            ),
            conformance: replace_once(
                CONFORMANCE_PIN_RE,
                f"{version} at commit `{commit}`",
                conformance.read_text(encoding="utf-8"),
                conformance,
            ),
        }
    except (OSError, ValueError) as error:
        print(f"tmux_pin.py: {error}", file=sys.stderr)
        return 2

    stale = [
        path
        for path, text in outputs.items()
        if not path.is_file() or path.read_text(encoding="utf-8") != text
    ]
    if args.check:
        for path in stale:
            print(
                f"{path.relative_to(repo_root)} does not match {args.pin.name}:"
                " run tools/generate/tmux_pin.py",
                file=sys.stderr,
            )
        return 1 if stale else 0
    for path in stale:
        path.write_text(outputs[path], encoding="utf-8")
    return 0


if __name__ == "__main__":
    sys.exit(main())
