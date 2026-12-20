#!/usr/bin/env python3
import argparse
import inspect
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile


class SetupError(Exception):
    pass


def parse_case_file(path):
    steps = []
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError as exc:
        raise SetupError(f"cannot read case file {path}: {exc}") from exc
    for lineno, raw in enumerate(lines, 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("tmux-only:"):
            rest = line[len("tmux-only:"):].strip()
            try:
                toks = shlex.split(rest)
            except ValueError as exc:
                raise SetupError(f"{path}:{lineno}: invalid quoting: {exc}") from exc
            if not toks:
                raise SetupError(f"{path}:{lineno}: empty tmux-only directive")
            steps.append({
                "kind": "tmux-only",
                "argv": [t.encode("utf-8") for t in toks],
                "raw": line,
            })
        elif line.startswith("caller-env:"):
            env = {}
            for tok in line[len("caller-env:"):].split():
                name, sep, value = tok.partition("=")
                if not sep or not name:
                    raise SetupError(f"{path}:{lineno}: caller-env wants NAME=VALUE: {tok}")
                env[name] = value
            steps.append({
                "kind": "caller-env",
                "env": env,
                "raw": line,
            })
        elif line.startswith("model-only:"):
            rest = line[len("model-only:"):].strip()
            if not rest:
                raise SetupError(f"{path}:{lineno}: empty model-only directive")
            steps.append({
                "kind": "model-only",
                "line": rest,
                "raw": line,
            })
        else:
            try:
                toks = shlex.split(line)
            except ValueError as exc:
                raise SetupError(f"{path}:{lineno}: invalid quoting: {exc}") from exc
            if not toks:
                continue
            steps.append({
                "kind": "both",
                "argv": [t.encode("utf-8") for t in toks],
                "raw": line,
            })
    return steps


def load_cases(cases_dir):
    if not cases_dir.is_dir():
        raise SetupError(f"cases directory not found: {cases_dir}")
    files = sorted(p for p in cases_dir.iterdir() if p.is_file() and p.suffix == ".txt")
    if not files:
        raise SetupError(f"no .txt case files in {cases_dir}")
    return [(path, parse_case_file(path)) for path in files]


def print_tmux_step(label, raw, ans):
    stdout = ans["stdout"].decode("utf-8", "replace")
    stderr = ans["stderr"].decode("utf-8", "replace")
    print(f"  [{label}] {raw}")
    print(f"    exit: {ans['exit']}")
    print(f"    stdout: {stdout!r}")
    print(f"    stderr: {stderr!r}")


def import_tmuxspec():
    compat_dir = (Path.cwd() / "compat").resolve()
    if not compat_dir.is_dir():
        raise SetupError(f"tmuxspec compat directory not found in cwd: {Path.cwd()}")
    compat_str = str(compat_dir)
    if compat_str not in sys.path:
        sys.path.insert(0, compat_str)
    try:
        import reference
        import servertest
    except ImportError as exc:
        raise SetupError(f"failed to import tmuxspec modules from {compat_dir}: {exc}") from exc
    return servertest, reference.check_reference


def run_case(servertest, tmux_bin, model_exe, tmux_only, case_idx, case_path, steps):
    prefix = []
    steps_total = 0
    steps_compared = 0
    tmux_ok = 0
    tmux_error = 0
    mismatch = None
    outside = None
    server_gone = None

    with tempfile.TemporaryDirectory(prefix="tmuxspec-seq-") as scratch_dir:
        server_args = {"scratch_dir": scratch_dir}
        if "sock_name" in inspect.signature(servertest.TmuxServer).parameters:
            server_args["sock_name"] = Path(scratch_dir).name
        server = servertest.TmuxServer(tmux_bin, **server_args)
        model = None
        try:
            try:
                server.start_empty()
            except (OSError, RuntimeError, ValueError) as exc:
                raise SetupError(f"{case_path.name}: failed to start tmux: {exc}") from exc

            if not tmux_only:
                try:
                    model = servertest.ServerModel(model_exe)
                    model.reset(server.shell_bytes, server.editor_bytes, server.model_global_env)
                    model.set_caller("-", os.fsencode(server.workdir), os.fsencode(server.home))
                except (OSError, RuntimeError, ValueError) as exc:
                    raise SetupError(f"{case_path.name}: failed to initialize model: {exc}") from exc

            if tmux_only:
                print(f"=== {case_path.name} ===")

            step_idx = 0
            for step in steps:
                kind = step["kind"]
                if kind == "tmux-only":
                    tmux_ans = server.run_step("-", "argv", step["argv"], collect_notes=False)
                    if tmux_only:
                        print_tmux_step("tmux-only", step["raw"], tmux_ans)
                    elif tmux_ans["exit"] != 0 or tmux_ans.get("timeout"):
                        err = tmux_ans["stderr"].decode("utf-8", "replace").strip()
                        raise SetupError(
                            f"{case_path.name}: tmux-only step failed (exit {tmux_ans['exit']}): {step['raw']}: {err}"
                        )
                    if not server.alive():
                        server_gone = {
                            "index": case_idx,
                            "source": case_path.name,
                            "step_index": step_idx,
                            "phase": "tmux-only",
                            "prefix": prefix,
                            "tmux": servertest.serialize_tmux_answer(tmux_ans, always_hex=True),
                        }
                        break
                    continue

                if kind == "caller-env":
                    server.cli_env = dict(server.env)
                    server.cli_env.update(step["env"])
                    if not tmux_only:
                        try:
                            model.set_caller_env("-", server.cli_env)
                        except (OSError, RuntimeError, ValueError) as exc:
                            raise SetupError(
                                f"{case_path.name}: caller-env step failed ({step['raw']}): {exc}"
                            ) from exc
                    continue

                if kind == "model-only":
                    if not tmux_only:
                        try:
                            model.send_ok(step["line"])
                        except (OSError, RuntimeError, ValueError) as exc:
                            raise SetupError(
                                f"{case_path.name}: model-only step failed ({step['line']}): {exc}"
                            ) from exc
                    continue

                argv = step["argv"]
                tmux_ans = server.run_step("-", "argv", argv, collect_notes=False)
                steps_total += 1
                prefix_item = {
                    "step_index": step_idx,
                    "client": "-",
                    **servertest.serialize_step_payload("argv", argv),
                }
                prefix.append(prefix_item)

                if tmux_ans["exit"] == 0 and tmux_ans["stderr"] == b"":
                    tmux_ok += 1
                else:
                    tmux_error += 1

                if tmux_only:
                    print_tmux_step(str(step_idx), step["raw"], tmux_ans)
                    if not server.alive():
                        server_gone = {
                            "index": case_idx,
                            "source": case_path.name,
                            "step_index": step_idx,
                            "phase": "step",
                            "prefix": prefix,
                            "tmux": servertest.serialize_tmux_answer(tmux_ans, always_hex=True),
                        }
                        break
                    step_idx += 1
                    continue

                if not server.alive():
                    server_gone = {
                        "index": case_idx,
                        "source": case_path.name,
                        "step_index": step_idx,
                        "phase": "step",
                        "prefix": prefix,
                        "tmux": servertest.serialize_tmux_answer(tmux_ans, always_hex=True),
                    }
                    break

                try:
                    model_ans = model.run("-", argv)
                except (OSError, RuntimeError, ValueError) as exc:
                    model_ans = {"protocol_error": str(exc)}

                steps_compared += 1
                if model_ans.get("outside"):
                    outside = {
                        "index": case_idx,
                        "source": case_path.name,
                        "step_index": step_idx,
                        "phase": "step",
                        "reason": model_ans.get("reason", ""),
                        "client": "-",
                        **servertest.serialize_step_payload("argv", argv, always_hex=True),
                        "prefix": prefix,
                    }
                    mismatch = {
                        "index": case_idx,
                        "source": case_path.name,
                        "phase": "step",
                        "step_index": step_idx,
                        "prefix": prefix,
                        "client": "-",
                        **servertest.serialize_step_payload("argv", argv, always_hex=True),
                        "tmux": servertest.serialize_tmux_answer(tmux_ans, always_hex=True),
                        "model": servertest.serialize_model_answer(model_ans, always_hex=True),
                    }
                    break

                if not servertest.answers_match(tmux_ans, model_ans):
                    mismatch = {
                        "index": case_idx,
                        "source": case_path.name,
                        "phase": "step",
                        "step_index": step_idx,
                        "prefix": prefix,
                        "client": "-",
                        **servertest.serialize_step_payload("argv", argv, always_hex=True),
                        "tmux": servertest.serialize_tmux_answer(tmux_ans, always_hex=True),
                        "model": servertest.serialize_model_answer(model_ans, always_hex=True),
                    }
                    break

                step_idx += 1
        finally:
            try:
                server.stop()
            finally:
                if model is not None:
                    model.close()

    return {
        "steps_total": steps_total,
        "steps_compared": steps_compared,
        "tmux_ok": tmux_ok,
        "tmux_error": tmux_error,
        "mismatch": mismatch,
        "outside": outside,
        "server_gone": server_gone,
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--tmux", required=True)
    parser.add_argument("--model", default=None)
    parser.add_argument("--cases", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--tmux-only", action="store_true")
    args = parser.parse_args()

    if not args.tmux_only and not args.model:
        parser.error("--model is required unless --tmux-only is set")

    try:
        cases_dir = Path(args.cases)
        cases = load_cases(cases_dir)
        if not args.tmux_only:
            model_path = Path(args.model)
            if not model_path.is_file():
                raise SetupError(f"model executable not found: {args.model}")
        servertest, check_reference = import_tmuxspec()
        try:
            tmux_bin, reference = check_reference(args.tmux)
        except SystemExit as exc:
            raise SetupError(str(exc)) from exc
        except (OSError, subprocess.SubprocessError) as exc:
            raise SetupError(f"tmux reference check failed: {exc}") from exc

        out_dir = Path(args.out)
        try:
            out_dir.mkdir(parents=True, exist_ok=True)
        except OSError as exc:
            raise SetupError(f"cannot create output directory {out_dir}: {exc}") from exc

        steps_total = 0
        steps_compared = 0
        tmux_ok = 0
        tmux_error = 0
        mismatches = []
        outside_list = []
        server_gone = []

        for case_idx, (case_path, steps) in enumerate(cases):
            rec = run_case(
                servertest,
                tmux_bin,
                args.model,
                args.tmux_only,
                case_idx,
                case_path,
                steps,
            )
            steps_total += rec["steps_total"]
            steps_compared += rec["steps_compared"]
            tmux_ok += rec["tmux_ok"]
            tmux_error += rec["tmux_error"]
            if rec["mismatch"] is not None:
                mismatches.append(rec["mismatch"])
            if rec["outside"] is not None:
                outside_list.append(rec["outside"])
            if rec["server_gone"] is not None:
                server_gone.append(rec["server_gone"])

        payload = {
            "mode": "sequences",
            "tmux_only": args.tmux_only,
            **reference,
            "cases_dir": str(cases_dir),
            "sequences": len(cases),
            "steps_total": steps_total,
            "steps_compared": steps_compared,
            "tmux_ok": tmux_ok,
            "tmux_error": tmux_error,
            "mismatched": len(mismatches),
            "outside_count": len(outside_list),
            "server_gone_count": len(server_gone),
            "mismatches": mismatches,
            "outside": outside_list,
            "server_gone": server_gone,
        }
        out_path = out_dir / "server-sequences.json"
        out_path.write_text(json.dumps(payload, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")

        if args.tmux_only:
            print(
                f"sequences: {len(cases)} sequences, {tmux_ok} accepted, {tmux_error} refused, "
                f"{len(server_gone)} ended the tmux server (tmux-only)"
            )
        else:
            print(
                f"sequences: {len(cases)} sequences, {steps_compared} steps compared, "
                f"{len(mismatches)} mismatched, {len(outside_list)} outside, "
                f"{len(server_gone)} ended the tmux server"
            )
        return 1 if (mismatches or server_gone) else 0
    except SetupError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
