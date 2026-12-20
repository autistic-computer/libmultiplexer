#!/usr/bin/env python3
import argparse
import os
from pathlib import Path

from sequences import import_tmuxspec


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--tmux", required=True)
    parser.add_argument("--model", required=True)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--jobs", type=int, default=min(3, os.cpu_count() or 1))
    args = parser.parse_args()

    harness, check_reference = import_tmuxspec()
    tmux, reference = check_reference(args.tmux)
    coverage = harness.query_coverage(args.model)
    specs, scenarios = harness.load_corpus_sequences("", coverage=coverage)
    records = harness.execute_sequences(
        specs, tmux, args.model, tmux_only=False, jobs=args.jobs, all_forms=False,
        coverage=coverage,
    )
    for record in records:
        spec = record["spec"]
        if (record["outside"] is None and record["mismatch"] is None
                and not record["server_gone"] and record["steps_compared"] == len(spec["steps"])):
            spec.pop("expected_outside", None)
    args.out.mkdir(parents=True, exist_ok=True)
    return harness.summarize_and_write(
        "corpus", records, args.out / "server-corpus.json",
        {**reference, "seeds": [], "scenarios_dir": str(scenarios), "chains": True,
         "check_notes": True, "skip_known": None},
        tmux_only=False,
    )


if __name__ == "__main__":
    raise SystemExit(main())
