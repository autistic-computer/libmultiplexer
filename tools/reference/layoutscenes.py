#!/usr/bin/env python3
import argparse
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import uuid

DROPPED_ENV = {"TMUX", "TMUX_PANE", "TMUX_TMPDIR", "TERM_PROGRAM"}
SECRET = re.compile(r"(TOKEN|SECRET|KEY|PASS|AUTH)", re.IGNORECASE)

PANE_FMT = "\t".join([
    "#{pane_id}",
    "#{pane_left}",
    "#{pane_top}",
    "#{pane_width}",
    "#{pane_height}",
    "#{pane_unzoomed_width}",
    "#{pane_unzoomed_height}",
    "#{pane_floating_flag}",
    "#{pane_modal_flag}",
    "#{pane_z}",
    "#{pane_active}",
])

WINDOW_FMT = "\t".join([
    "#{window_zoomed_flag}",
    "#{window_layout}",
    "#{window_visible_layout}",
])

PRESETS = [
    "even-horizontal",
    "even-vertical",
    "main-horizontal",
    "main-horizontal-mirrored",
    "main-vertical",
    "main-vertical-mirrored",
    "tiled",
]


class SetupError(Exception):
    pass


def lookup_preset(name):
    if name in PRESETS:
        return name
    matches = [p for p in PRESETS if p.startswith(name)]
    if len(matches) == 1:
        return matches[0]
    return None


def encode_size(raw):
    if raw is None:
        return "-"
    if raw.endswith("%"):
        return f"p{raw[:-1]}"
    return f"c{raw}"


def encode_pos(raw):
    if raw is None:
        return "-"
    if raw.endswith("%"):
        return f"p{raw[:-1]}"
    return f"c{raw}"


def parse_tmux_flags(argv, spec):
    take_arg = set()
    opt_arg = set()
    i = 0
    while i < len(spec):
        ch = spec[i]
        if i + 2 < len(spec) and spec[i + 1:i + 3] == "::":
            opt_arg.add(ch)
            i += 3
        elif i + 1 < len(spec) and spec[i + 1] == ":":
            take_arg.add(ch)
            i += 2
        else:
            i += 1
    flags = {}
    positionals = []
    idx = 0
    while idx < len(argv):
        tok = argv[idx]
        if tok == "--":
            positionals.extend(argv[idx + 1:])
            break
        if len(tok) < 2 or tok[0] != "-":
            positionals.extend(argv[idx:])
            break
        pos = 1
        while pos < len(tok):
            ch = tok[pos]
            if ch in take_arg:
                rest = tok[pos + 1:]
                if rest:
                    flags[ch] = rest
                else:
                    idx += 1
                    if idx >= len(argv):
                        raise SetupError(f"missing argument for -{ch} in {argv}")
                    flags[ch] = argv[idx]
                break
            if ch in opt_arg:
                rest = tok[pos + 1:]
                if rest:
                    flags[ch] = rest
                elif idx + 1 < len(argv):
                    nxt = argv[idx + 1]
                    if len(nxt) >= 2 and nxt[0] == "-" and (nxt[1] == "-" or nxt[1].isalpha()):
                        flags[ch] = None
                    else:
                        idx += 1
                        flags[ch] = nxt
                else:
                    flags[ch] = None
                break
            flags[ch] = True
            pos += 1
        idx += 1
    return flags, positionals


def parse_case_file(path):
    width, height = 80, 24
    commands = []
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError as exc:
        raise SetupError(f"cannot read case file {path}: {exc}") from exc
    for lineno, raw in enumerate(lines, 1):
        line = raw.strip()
        if not line:
            continue
        try:
            toks = shlex.split(line)
        except ValueError as exc:
            raise SetupError(f"{path}:{lineno}: invalid quoting: {exc}") from exc
        if not toks:
            continue
        if toks[0] == "size" and len(toks) == 3 and not commands:
            try:
                width = int(toks[1])
                height = int(toks[2])
            except ValueError as exc:
                raise SetupError(f"{path}:{lineno}: invalid size directive: {line}") from exc
            continue
        commands.append((line, toks))
    return width, height, commands


def load_cases(cases_dir):
    if not cases_dir.is_dir():
        raise SetupError(f"cases directory not found: {cases_dir}")
    files = sorted(p for p in cases_dir.iterdir() if p.is_file() and p.suffix == ".txt")
    if not files:
        raise SetupError(f"no .txt case files in {cases_dir}")
    return [(path, *parse_case_file(path)) for path in files]


class TmuxSession:
    serial = 0

    def __init__(self, binary, scratch):
        TmuxSession.serial += 1
        self.binary = binary
        tag = f"lscene-{os.getpid()}-{TmuxSession.serial}-{uuid.uuid4().hex[:6]}"
        self.home = Path(scratch) / tag
        self.home.mkdir(parents=True)
        self.socket = Path(scratch) / f"{tag}.sock"
        self.env = {
            k: v
            for k, v in os.environ.items()
            if k not in DROPPED_ENV and not SECRET.search(k)
        }
        self.env["HOME"] = str(self.home)
        self.env["XDG_CONFIG_HOME"] = str(self.home / "config")

    def run(self, argv):
        done = subprocess.run(
            [self.binary, "-u", "-S", str(self.socket), "-f", "/dev/null", *argv],
            env=self.env,
            cwd=self.home,
            capture_output=True,
            stdin=subprocess.DEVNULL,
            timeout=30,
        )
        return subprocess.CompletedProcess(
            done.args,
            done.returncode,
            done.stdout.decode("utf-8", errors="surrogateescape"),
            done.stderr.decode("utf-8", errors="surrogateescape"),
        )

    def start(self, width, height):
        res = self.run([
            "new-session", "-d", "-s", "w", "-x", str(width), "-y", str(height), "cat", "-",
        ])
        if res.returncode != 0:
            raise SetupError(f"failed to start tmux session: {res.stderr.strip()}")
        opt = self.run(["set-option", "-g", "default-command", "cat -"])
        if opt.returncode != 0:
            raise SetupError(f"failed to set default-command: {opt.stderr.strip()}")

    def stop(self):
        self.run(["kill-server"])
        shutil.rmtree(self.home, ignore_errors=True)
        self.socket.unlink(missing_ok=True)

    def query_state(self, window_target="@0"):
        wres = self.run(["display-message", "-p", "-t", window_target, WINDOW_FMT])
        if wres.returncode != 0:
            raise RuntimeError(f"display-message failed: {wres.stderr.strip()}")
        wline = wres.stdout.rstrip("\n")
        parts = wline.split("\t", 2)
        if len(parts) != 3:
            raise RuntimeError(f"unexpected window format output: {wline!r}")
        pres = self.run(["list-panes", "-t", window_target, "-F", PANE_FMT])
        if pres.returncode != 0:
            raise RuntimeError(f"list-panes failed: {pres.stderr.strip()}")
        panes = []
        for row in pres.stdout.splitlines():
            cols = row.split("\t")
            if len(cols) != 11:
                raise RuntimeError(f"unexpected pane format row: {row!r}")
            panes.append({
                "pane_id": cols[0],
                "pane_left": int(cols[1]),
                "pane_top": int(cols[2]),
                "pane_width": int(cols[3]),
                "pane_height": int(cols[4]),
                "pane_unzoomed_width": int(cols[5]),
                "pane_unzoomed_height": int(cols[6]),
                "pane_floating_flag": int(cols[7]),
                "pane_modal_flag": int(cols[8]),
                "pane_z": int(cols[9]),
                "pane_active": int(cols[10]),
            })
        return {
            "window_zoomed_flag": int(parts[0]),
            "window_layout": parts[1],
            "window_visible_layout": parts[2],
            "panes": panes,
        }

    def max_pane_id(self):
        res = self.run(["list-panes", "-a", "-F", "#{pane_id}"])
        if res.returncode != 0:
            return 0
        ids = [int(line.strip()[1:]) for line in res.stdout.splitlines() if line.startswith("%")]
        return max(ids) if ids else 0


class DriverProc:
    def __init__(self, exe):
        self.proc = subprocess.Popen(
            [exe],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )

    def send(self, line):
        data = (line + "\n").encode("utf-8", errors="surrogateescape")
        self.proc.stdin.write(data)
        self.proc.stdin.flush()
        reply = self.proc.stdout.readline()
        if not reply:
            err = self.proc.stderr.read().decode("utf-8", errors="replace")
            raise RuntimeError(f"driver exited on {line!r}: {err}")
        return reply.decode("utf-8", errors="surrogateescape").rstrip("\n")

    def state(self):
        raw = self.send("scene-state")
        return json.loads(raw)

    def close(self):
        try:
            self.proc.stdin.close()
        except OSError:
            pass
        try:
            self.proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.proc.kill()


def translate_command(toks, window_panes, cur_width, cur_height):
    cmd = toks[0]
    args = toks[1:]

    if cmd in ("new-window", "display-message", "list-panes"):
        return None

    if cmd == "new-pane":
        flags, _ = parse_tmux_flags(args, "AbB:Cc:Dde:EfF:hIkl:KLMm:Op:PR:s:S:t:T:vWx:X:y:Y:Z")
        tgt = flags.get("t", "active")
        if tgt != "active" and tgt not in window_panes:
            return None
        border = "none" if flags.get("B") == "none" else "bordered"
        focus = "detach" if "d" in flags else "attach"
        zoom = "preserve" if "Z" in flags else "unzoom"
        if "L" in flags:
            axis = "h" if "h" in flags else "v"
            side = "b" if "b" in flags else "a"
            scope = "full" if "f" in flags else "target"
            size = encode_size(flags["l"]) if "l" in flags else (
                f"p{flags['p']}" if "p" in flags else "-"
            )
            return f"scene-split {tgt} {axis} {side} {scope} {size} {focus} {zoom} {border}"
        width = encode_size(flags.get("x"))
        height = encode_size(flags.get("y"))
        x_pos = encode_pos(flags.get("X"))
        y_pos = encode_pos(flags.get("Y"))
        modal = "modal" if "O" in flags else "regular"
        over = "over" if ("A" in flags or "O" in flags) else "hide"
        return f"scene-new-pane {tgt} {width} {height} {x_pos} {y_pos} {border} {modal} {over} {focus} {zoom}"

    if cmd == "split-window":
        flags, _ = parse_tmux_flags(args, "bB:c:de:EfF:hIkl:m:p:PR:s:S:t:T:vWZ")
        tgt = flags.get("t", "active")
        if tgt != "active" and tgt not in window_panes:
            return None
        axis = "h" if "h" in flags else "v"
        side = "b" if "b" in flags else "a"
        scope = "full" if "f" in flags else "target"
        size = encode_size(flags["l"]) if "l" in flags else (
            f"p{flags['p']}" if "p" in flags else "-"
        )
        focus = "detach" if "d" in flags else "attach"
        zoom = "preserve" if "Z" in flags else "unzoom"
        border = "none" if flags.get("B") == "none" else "bordered"
        return f"scene-split {tgt} {axis} {side} {scope} {size} {focus} {zoom} {border}"

    if cmd == "resize-pane":
        flags, pos = parse_tmux_flags(args, "D::L::MR::Tt:U::x:y:Z")
        tgt = flags.get("t", "active")
        if "Z" in flags:
            return f"scene-zoom-toggle {tgt}"
        width = encode_size(flags.get("x"))
        height = encode_size(flags.get("y"))
        default_adj = pos[0] if pos else "1"
        adjs = []
        for ch, axis, anchor in [("U", "v", "s"), ("D", "v", "e"), ("L", "h", "s"), ("R", "h", "e")]:
            if ch in flags:
                val = flags[ch] if flags[ch] is not None else default_adj
                adjs.append(f"{axis}:{val}:{anchor}")
        tail = (" " + " ".join(adjs)) if adjs else ""
        return f"scene-resize {tgt} {width} {height}{tail}"

    if cmd in ("move-pane", "join-pane"):
        spec = "bdD::fhMvl:L::P:R::s:t:U::X:Y:z:" if cmd == "move-pane" else "bdfhvp:l:s:t:"
        flags, _ = parse_tmux_flags(args, spec)
        tgt = flags.get("t", "active")
        if cmd == "move-pane":
            if "P" in flags:
                return f"scene-place {tgt} {flags['P']}"
            if "z" in flags:
                return f"scene-z {tgt} {flags['z']}"
            if any(k in flags for k in ("X", "Y", "U", "D", "L", "R")):
                x_pos = encode_pos(flags.get("X"))
                y_pos = encode_pos(flags.get("Y"))
                dx = 0
                dy = 0
                for ch in ("U", "D", "L", "R"):
                    if ch in flags:
                        step = int(flags[ch]) if flags[ch] is not None else 1
                        if ch == "U":
                            dy -= step
                        elif ch == "D":
                            dy += step
                        elif ch == "L":
                            dx -= step
                        else:
                            dx += step
                return f"scene-move {tgt} {x_pos} {y_pos} {dx} {dy}"
        src = flags.get("s", "active")
        axis = "h" if "h" in flags else "v"
        side = "b" if "b" in flags else "a"
        scope = "full" if "f" in flags else "target"
        size = encode_size(flags["l"]) if "l" in flags else (
            f"p{flags['p']}" if "p" in flags else "-"
        )
        focus = "detach" if "d" in flags else "attach"
        if src != "active" and src not in window_panes:
            return f"scene-join-ext {src} {tgt} {axis} {side} {scope} {size} {focus}"
        return f"scene-join {src} {tgt} {axis} {side} {scope} {size} {focus}"

    if cmd == "break-pane":
        flags, _ = parse_tmux_flags(args, "abdPF:n:s:t:Wx:X:y:Y:")
        if "W" not in flags:
            raise SetupError(f"break-pane without -W is outside single-window layout: {toks}")
        src = flags.get("s", "active")
        width = encode_size(flags.get("x"))
        height = encode_size(flags.get("y"))
        x_pos = encode_pos(flags.get("X"))
        y_pos = encode_pos(flags.get("Y"))
        focus = "detach" if "d" in flags else "attach"
        return f"scene-float {src} {width} {height} {x_pos} {y_pos} bordered {focus}"

    if cmd == "select-layout":
        flags, pos = parse_tmux_flags(args, "Enopt:")
        tgt = flags.get("t", "active")
        if "E" in flags:
            return f"scene-spread {tgt}"
        if not pos:
            raise SetupError(f"select-layout without argument unsupported in scene: {toks}")
        arg = pos[0]
        preset = lookup_preset(arg)
        if preset is not None:
            return f"scene-preset {preset}"
        return f"scene-select-layout {arg}"

    if cmd == "kill-pane":
        flags, _ = parse_tmux_flags(args, "af:t:")
        tgt = flags.get("t", "active")
        return f"scene-kill {tgt}"

    if cmd == "resize-window":
        flags, pos = parse_tmux_flags(args, "aADLRt:Ux:y:")
        adj = int(pos[0]) if pos else 1
        w = int(flags["x"]) if "x" in flags else cur_width
        h = int(flags["y"]) if "y" in flags else cur_height
        if "L" in flags:
            w = max(1, w - adj)
        elif "R" in flags:
            w += adj
        elif "U" in flags:
            h = max(1, h - adj)
        elif "D" in flags:
            h += adj
        return f"scene-window {w} {h}"

    if cmd == "select-pane":
        flags, _ = parse_tmux_flags(args, "DdegLlMmP:RT:t:UZ")
        zoom = "preserve" if "Z" in flags else "unzoom"
        if "l" in flags:
            return f"scene-last-pane {zoom}"
        tgt = flags.get("t", "active")
        return f"scene-select-pane {tgt} {zoom}"

    if cmd == "last-pane":
        flags, _ = parse_tmux_flags(args, "det:Z")
        zoom = "preserve" if "Z" in flags else "unzoom"
        return f"scene-last-pane {zoom}"

    if cmd == "swap-pane":
        flags, _ = parse_tmux_flags(args, "dDs:t:UZ")
        focus = "detach" if "d" in flags else "attach"
        zoom = "preserve" if "Z" in flags else "unzoom"
        tgt = flags.get("t", "active")
        if "D" in flags:
            return f"scene-swap-step {tgt} D {focus} {zoom}"
        if "U" in flags:
            return f"scene-swap-step {tgt} U {focus} {zoom}"
        src = flags.get("s", "active")
        return f"scene-swap {src} {tgt} {focus} {zoom}"

    if cmd == "rotate-window":
        flags, _ = parse_tmux_flags(args, "Dt:UZ")
        zoom = "preserve" if "Z" in flags else "unzoom"
        direction = "D" if "D" in flags else "U"
        return f"scene-rotate {direction} {zoom}"

    raise SetupError(f"unsupported command in layoutscenes: {toks}")


def diff_states(tmux_state, model_state):
    reasons = []
    for key in ("window_zoomed_flag", "window_layout", "window_visible_layout"):
        if tmux_state[key] != model_state[key]:
            reasons.append(f"{key}: tmux={tmux_state[key]!r} model={model_state[key]!r}")
    t_panes = tmux_state["panes"]
    m_panes = model_state["panes"]
    if len(t_panes) != len(m_panes):
        reasons.append(f"pane_count: tmux={len(t_panes)} model={len(m_panes)}")
        return reasons
    for idx, (tp, mp) in enumerate(zip(t_panes, m_panes)):
        for field in (
            "pane_id",
            "pane_left",
            "pane_top",
            "pane_width",
            "pane_height",
            "pane_unzoomed_width",
            "pane_unzoomed_height",
            "pane_floating_flag",
            "pane_modal_flag",
            "pane_z",
            "pane_active",
        ):
            if tp[field] != mp[field]:
                reasons.append(
                    f"pane[{idx}]({tp['pane_id']}).{field}: tmux={tp[field]!r} model={mp[field]!r}"
                )
    return reasons


def run_case(tmux_bin, model_exe, tmux_only, case_path, width, height, commands):
    steps_compared = 0
    mismatch = None
    history = []

    with tempfile.TemporaryDirectory(prefix="layoutscenes-") as scratch:
        tmux = TmuxSession(tmux_bin, scratch)
        driver = None
        try:
            tmux.start(width, height)
            cur_w, cur_h = width, height
            if not tmux_only:
                driver = DriverProc(model_exe)
                init_reply = driver.send(f"scene-init {width} {height}")
                if init_reply != "ok":
                    raise SetupError(f"{case_path.name}: driver init failed: {init_reply}")
                t_init = tmux.query_state("@0")
                m_init = driver.state()
                init_diffs = diff_states(t_init, m_init)
                if init_diffs:
                    mismatch = {
                        "case": case_path.name,
                        "step": 0,
                        "command": f"init {width} {height}",
                        "history": [],
                        "reasons": init_diffs,
                        "tmux": t_init,
                        "model": m_init,
                    }
                    return steps_compared, mismatch

            for step_idx, (raw_line, toks) in enumerate(commands, 1):
                before_state = tmux.query_state("@0")
                window_panes = {p["pane_id"] for p in before_state["panes"]}
                if toks[0] == "resize-window":
                    wsize = tmux.run(["display-message", "-p", "-t", "@0", "#{window_width} #{window_height}"])
                    if wsize.returncode == 0:
                        w_s, h_s = wsize.stdout.strip().split()
                        cur_w, cur_h = int(w_s), int(h_s)
                driver_cmd = translate_command(toks, window_panes, cur_w, cur_h)

                t_res = tmux.run(toks)
                t_ok = t_res.returncode == 0
                history.append(raw_line)

                t_state = tmux.query_state("@0")
                if tmux_only:
                    print(f"[{case_path.name}:{step_idx}] {raw_line} -> exit={t_res.returncode}")
                    print(f"  window: zoomed={t_state['window_zoomed_flag']} layout={t_state['window_layout']}")
                    print(f"  visible: {t_state['window_visible_layout']}")
                    for p in t_state["panes"]:
                        print(f"  pane {p}")
                    continue

                if driver_cmd is None:
                    next_id = tmux.max_pane_id() + 1
                    sync_reply = driver.send(f"scene-next-id {next_id}")
                    if sync_reply != "ok":
                        raise RuntimeError(f"scene-next-id failed: {sync_reply}")
                    m_ok = t_ok
                    m_reply = "ok"
                else:
                    m_reply = driver.send(driver_cmd)
                    m_ok = m_reply == "ok"

                m_state = driver.state()
                steps_compared += 1
                reasons = []
                if t_ok != m_ok:
                    reasons.append(
                        f"status: tmux_exit={t_res.returncode} tmux_err={t_res.stderr.strip()!r} model_reply={m_reply!r}"
                    )
                reasons.extend(diff_states(t_state, m_state))
                if reasons:
                    mismatch = {
                        "case": case_path.name,
                        "step": step_idx,
                        "command": raw_line,
                        "driver_command": driver_cmd,
                        "history": list(history),
                        "tmux_exit": t_res.returncode,
                        "tmux_stderr": t_res.stderr.strip(),
                        "model_reply": m_reply,
                        "reasons": reasons,
                        "tmux": t_state,
                        "model": m_state,
                    }
                    break
        finally:
            try:
                tmux.stop()
            finally:
                if driver is not None:
                    driver.close()

    return steps_compared, mismatch


def import_check_reference():
    compat_dir = (Path.cwd() / "compat").resolve()
    if compat_dir.is_dir():
        compat_str = str(compat_dir)
        if compat_str not in sys.path:
            sys.path.insert(0, compat_str)
        try:
            import reference
            return reference.check_reference
        except ImportError:
            pass
    return None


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
        if not args.tmux_only and not Path(args.model).is_file():
            raise SetupError(f"model executable not found: {args.model}")

        check_reference = import_check_reference()
        if check_reference is not None:
            try:
                tmux_bin, reference = check_reference(args.tmux)
            except SystemExit as exc:
                raise SetupError(str(exc)) from exc
            except (OSError, subprocess.SubprocessError) as exc:
                raise SetupError(f"tmux reference check failed: {exc}") from exc
        else:
            tmux_bin = args.tmux
            reference = {"tmux_binary": args.tmux}

        out_dir = Path(args.out)
        out_dir.mkdir(parents=True, exist_ok=True)

        total_steps = 0
        mismatches = []
        for case_path, width, height, commands in cases:
            compared, mismatch = run_case(
                tmux_bin,
                args.model,
                args.tmux_only,
                case_path,
                width,
                height,
                commands,
            )
            total_steps += compared
            if mismatch is not None:
                mismatches.append(mismatch)

        payload = {
            "mode": "layoutscenes",
            "tmux_only": args.tmux_only,
            **reference,
            "cases_dir": str(cases_dir),
            "cases": len(cases),
            "steps_compared": total_steps,
            "mismatched": len(mismatches),
            "mismatches": mismatches,
        }
        report_path = out_dir / "layoutscenes.json"
        report_path.write_text(json.dumps(payload, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")

        print(
            f"layoutscenes: {len(cases)} cases, {total_steps} steps compared, {len(mismatches)} mismatched"
        )
        for item in mismatches:
            print(f"  MISMATCH {item['case']} step {item['step']} ({item['command']}):", file=sys.stderr)
            for reason in item["reasons"][:6]:
                print(f"    {reason}", file=sys.stderr)
        return 1 if mismatches else 0
    except SetupError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
