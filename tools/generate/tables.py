#!/usr/bin/env python3
from __future__ import annotations

import argparse
import subprocess
import sys
import tempfile
from pathlib import Path

import checkout

TABLES = (
    (
        "colour_names.py",
        {"--source": "Tmuxspec/Options/ColourNames.lean"},
        "crates/multiplexer-text/src/colour/table.rs",
    ),
    (
        "command_table.py",
        {"--source": "Tmuxspec/Parse/Table.lean"},
        "crates/multiplexer-lang/src/table_data.rs",
    ),
    (
        "key_names.py",
        {"--source": "Tmuxspec/Options/KeyNames.lean"},
        "crates/multiplexer-text/src/key/table.rs",
    ),
    (
        "options_table.py",
        {"--source": "Tmuxspec/Options/Table.lean"},
        "crates/multiplexer-options/src/table.rs",
    ),
    (
        "widths.py",
        {"--source": "Tmuxspec/Format/WidthTable.lean"},
        "crates/multiplexer-text/src/width_table.rs",
    ),
    (
        "default_bindings.py",
        {
            "--source": "Tmuxspec/Server/DefaultBindings.lean",
            "--table": "Tmuxspec/Parse/Table.lean",
            "--key-names": "Tmuxspec/Options/KeyNames.lean",
        },
        "crates/multiplexer-state/src/keys/defaults.rs",
    ),
)


def model_file(source: Path, commit: str, path: str, into: Path) -> Path:
    done = subprocess.run(["git", "-C", str(source), "show", f"{commit}:{path}"], capture_output=True)
    if done.returncode != 0:
        reason = done.stderr.decode("utf-8", "replace").strip()
        raise SystemExit(f"{source}: cannot read {path} at {commit}: {reason}")
    target = into / path.replace("/", "_")
    target.write_bytes(done.stdout)
    return target


def main() -> None:
    repo_root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", type=Path, default=checkout.tmuxspec(repo_root))
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()

    commit = (repo_root / "tools" / "reference" / "tmuxspec.commit").read_text(encoding="utf-8").strip()
    stale = []
    with tempfile.TemporaryDirectory() as scratch:
        scratch_dir = Path(scratch)
        for script, inputs, output in TABLES:
            written = scratch_dir / script.replace(".py", ".rs")
            command = [sys.executable, str(Path(__file__).with_name(script))]
            for flag, path in inputs.items():
                command += [flag, str(model_file(args.source, commit, path, scratch_dir))]
            subprocess.run(command + ["--output", str(written)], check=True)
            target = repo_root / output
            current = target.read_bytes() if target.is_file() else b""
            if current == written.read_bytes():
                continue
            if args.check:
                stale.append(output)
            else:
                target.write_bytes(written.read_bytes())
                print(f"wrote {output}")
    if stale:
        sys.exit("out of date, run python3 tools/generate/tables.py: " + ", ".join(stale))


if __name__ == "__main__":
    main()
