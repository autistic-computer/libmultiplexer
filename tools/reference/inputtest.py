#!/usr/bin/env python3
import argparse
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import time
import uuid


class SetupError(Exception):
    pass


BUTTON_CODES = {
    1: 0,
    2: 1,
    3: 2,
    6: 66,
    7: 67,
    8: 128,
    9: 129,
    10: 130,
    11: 131,
}

MODIFIER_BITS = {
    "shift": 4,
    "meta": 8,
    "ctrl": 16,
}

HIT_FORMAT_SUFFIX = (
    "|#{mouse_x}|#{mouse_y}|#{mouse_pane}|#{mouse_status_line}|#{mouse_status_range}"
    "|#{mouse_all_flag}|#{mouse_any_flag}|#{mouse_button_flag}|#{mouse_sgr_flag}"
    "|#{mouse_standard_flag}|#{mouse_utf8_flag},"
)

PANE_READER_SCRIPT = (
    "import os,tty\n"
    "tty.setraw(0)\n"
    "for m in os.environ.get('MUX_PANE_INIT','').split(','):\n"
    "    if m:\n"
    "        os.write(1, f'\\x1b[?{m}h'.encode())\n"
    "fill = int(os.environ.get('MUX_PANE_FILL','0'))\n"
    "for _ in range(fill):\n"
    "    os.write(1, b'0123456789abcdefghij0123456789\\r\\n')\n"
    "os.write(1, b'READY\\r\\n')\n"
    "while True:\n"
    "    d = os.read(0, 64)\n"
    "    if not d:\n"
    "        break\n"
    "    os.write(1, d.hex().encode())\n"
)

PANE_READER_CMD = f"python3 -c {shlex.quote(PANE_READER_SCRIPT)}"

POPUP_READER_SCRIPT = (
    "import os,tty\n"
    "tty.setraw(0)\n"
    "path = os.environ['MUX_POPUP_LOG']\n"
    "while True:\n"
    "    d = os.read(0, 64)\n"
    "    if not d:\n"
    "        break\n"
    "    with open(path, 'a') as f:\n"
    "        f.write(d.hex())\n"
)

POPUP_READER_CMD = f"python3 -c {shlex.quote(POPUP_READER_SCRIPT)}"


def expand_popup_reader(argv):
    return [POPUP_READER_CMD if tok == "POPUP_READER" else tok for tok in argv]


def clean_env():
    env = dict(os.environ)
    env.pop("TMUX", None)
    env.pop("TMUX_PANE", None)
    env["LANG"] = "en_US.UTF-8"
    env["LC_ALL"] = "en_US.UTF-8"
    env["TERM"] = "tmux-256color"
    return env


def run_tmux(tmux_bin, sock, argv, env, check=True, timeout=10.0):
    cmd = [tmux_bin, "-u", "-L", sock, "-f", "/dev/null", *argv]
    proc = subprocess.run(
        cmd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=timeout,
    )
    if check and proc.returncode != 0:
        err = proc.stderr.decode("utf-8", "replace").strip()
        raise SetupError(f"tmux {argv!r} failed ({proc.returncode}): {err}")
    return proc


def kill_server(tmux_bin, sock, env):
    try:
        subprocess.run(
            [tmux_bin, "-u", "-L", sock, "kill-server"],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            timeout=5.0,
        )
    except (OSError, subprocess.SubprocessError):
        pass


def parse_bind_directive(rest, path, lineno):
    try:
        toks = shlex.split(rest)
    except ValueError as exc:
        raise SetupError(f"{path}:{lineno}: invalid quoting: {exc}") from exc
    repeat = False
    table = "prefix"
    idx = 0
    while idx < len(toks):
        tok = toks[idx]
        if tok == "-r":
            repeat = True
            idx += 1
        elif tok == "-T":
            if idx + 1 >= len(toks):
                raise SetupError(f"{path}:{lineno}: missing table after -T")
            table = toks[idx + 1]
            idx += 2
        elif tok == "-n":
            table = "root"
            idx += 1
        else:
            break
    rem = toks[idx:]
    if len(rem) == 2:
        key, tag = rem
        switch_table = None
    elif len(rem) == 4 and rem[2] == "switch":
        key, tag, _, switch_table = rem
    else:
        raise SetupError(
            f"{path}:{lineno}: expected 'bind: [-r] [-T TABLE] KEY TAG [switch TABLE]'"
        )
    return {
        "table": table,
        "repeat": repeat,
        "key": key,
        "tag": tag,
        "switch_table": switch_table,
    }


def parse_mouse_directive(rest, path, lineno):
    parts = rest.split()
    if len(parts) < 3:
        raise SetupError(f"{path}:{lineno}: invalid mouse directive: {rest}")
    kind = parts[0]
    if kind in ("down", "up", "drag"):
        if len(parts) not in (4, 5):
            raise SetupError(
                f"{path}:{lineno}: expected 'mouse: {kind} BTN X Y [MODS]'"
            )
        try:
            button = int(parts[1])
            x = int(parts[2])
            y = int(parts[3])
        except ValueError as exc:
            raise SetupError(f"{path}:{lineno}: invalid mouse numbers") from exc
        if button not in BUTTON_CODES:
            raise SetupError(f"{path}:{lineno}: unsupported button {button}")
        mods = parts[4] if len(parts) == 5 else "-"
        return {
            "type": "mouse",
            "kind": kind,
            "button": button,
            "x": x,
            "y": y,
            "mods": mods,
        }
    if kind in ("move", "wheel-up", "wheel-down"):
        if len(parts) not in (3, 4):
            raise SetupError(
                f"{path}:{lineno}: expected 'mouse: {kind} X Y [MODS]'"
            )
        try:
            x = int(parts[1])
            y = int(parts[2])
        except ValueError as exc:
            raise SetupError(f"{path}:{lineno}: invalid mouse numbers") from exc
        mods = parts[3] if len(parts) == 4 else "-"
        return {
            "type": "mouse",
            "kind": kind,
            "button": None,
            "x": x,
            "y": y,
            "mods": mods,
        }
    raise SetupError(f"{path}:{lineno}: unknown mouse kind '{kind}'")


def parse_client_directive(rest, path, lineno):
    parts = rest.split()
    if len(parts) == 1:
        return {"name": parts[0], "readonly": False}
    if len(parts) == 2 and parts[1] == "readonly":
        return {"name": parts[0], "readonly": True}
    raise SetupError(f"{path}:{lineno}: expected 'client: NAME [readonly]'")


def parse_case_file(path):
    width = 80
    height = 24
    engine_only = False
    check_geom = False
    check_copy_drag = False
    check_popup = False
    pre_setup = []
    clients = []
    setup = []
    bindings = []
    bind_cmds = []
    actions = []
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError as exc:
        raise SetupError(f"cannot read case file {path}: {exc}") from exc

    for lineno, raw in enumerate(lines, 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("size:"):
            parts = line[len("size:"):].split()
            if len(parts) != 2:
                raise SetupError(f"{path}:{lineno}: expected 'size: W H'")
            try:
                width = int(parts[0])
                height = int(parts[1])
            except ValueError as exc:
                raise SetupError(f"{path}:{lineno}: invalid size") from exc
        elif line == "engine-only: true":
            engine_only = True
        elif line == "check-geom: true":
            check_geom = True
        elif line == "check-copy-drag: true":
            check_copy_drag = True
        elif line == "check-popup: true":
            check_popup = True
        elif line.startswith("pre-setup:"):
            rest = line[len("pre-setup:"):].strip()
            try:
                toks = shlex.split(rest)
            except ValueError as exc:
                raise SetupError(f"{path}:{lineno}: invalid quoting: {exc}") from exc
            if not toks:
                raise SetupError(f"{path}:{lineno}: empty pre-setup directive")
            pre_setup.append(toks)
        elif line.startswith("client:"):
            rest = line[len("client:"):].strip()
            clients.append(parse_client_directive(rest, path, lineno))
        elif line.startswith("setup:"):
            rest = line[len("setup:"):].strip()
            try:
                toks = shlex.split(rest)
            except ValueError as exc:
                raise SetupError(f"{path}:{lineno}: invalid quoting: {exc}") from exc
            if not toks:
                raise SetupError(f"{path}:{lineno}: empty setup directive")
            setup.append(toks)
        elif line.startswith("bind:"):
            rest = line[len("bind:"):].strip()
            bindings.append(parse_bind_directive(rest, path, lineno))
        elif line.startswith("bind-cmd:"):
            rest = line[len("bind-cmd:"):].strip()
            try:
                toks = shlex.split(rest)
            except ValueError as exc:
                raise SetupError(f"{path}:{lineno}: invalid quoting: {exc}") from exc
            if len(toks) < 2:
                raise SetupError(f"{path}:{lineno}: invalid bind-cmd directive")
            bind_cmds.append(["bind-key", *toks])
        elif line.startswith("wait:"):
            rest = line[len("wait:"):].strip()
            try:
                ms = int(rest)
            except ValueError as exc:
                raise SetupError(f"{path}:{lineno}: invalid wait ms") from exc
            if ms < 0:
                raise SetupError(f"{path}:{lineno}: negative wait ms")
            actions.append({"type": "wait", "ms": ms})
        elif line.startswith("key:"):
            parts = line[len("key:"):].split()
            if len(parts) == 1:
                actions.append({"type": "key", "client": "A", "key": parts[0]})
            elif len(parts) == 2:
                actions.append({"type": "key", "client": parts[0], "key": parts[1]})
            else:
                raise SetupError(f"{path}:{lineno}: expected 'key: [CLIENT] KEY'")
        elif line.startswith("cmd:"):
            rest = line[len("cmd:"):].strip()
            try:
                toks = shlex.split(rest)
            except ValueError as exc:
                raise SetupError(f"{path}:{lineno}: invalid quoting: {exc}") from exc
            if not toks:
                raise SetupError(f"{path}:{lineno}: empty cmd directive")
            actions.append({"type": "cmd", "argv": toks})
        elif line.startswith("mouse:"):
            rest = line[len("mouse:"):].strip()
            actions.append(parse_mouse_directive(rest, path, lineno))
        else:
            raise SetupError(f"{path}:{lineno}: unknown directive: {line}")

    return {
        "name": path.name,
        "width": width,
        "height": height,
        "engine_only": engine_only,
        "check_geom": check_geom,
        "check_copy_drag": check_copy_drag,
        "check_popup": check_popup,
        "pre_setup": pre_setup,
        "clients": clients,
        "setup": setup,
        "bindings": bindings,
        "bind_cmds": bind_cmds,
        "actions": actions,
    }


def load_cases(cases_dir):
    if not cases_dir.is_dir():
        raise SetupError(f"cases directory not found: {cases_dir}")
    files = sorted(
        p for p in cases_dir.iterdir() if p.is_file() and p.suffix == ".txt"
    )
    if not files:
        raise SetupError(f"no .txt case files in {cases_dir}")
    return [parse_case_file(path) for path in files]


def import_reference_checker():
    compat_dir = (Path.cwd() / "compat").resolve()
    if not compat_dir.is_dir():
        raise SetupError(f"tmuxspec compat directory not found in cwd: {Path.cwd()}")
    compat_str = str(compat_dir)
    if compat_str not in sys.path:
        sys.path.insert(0, compat_str)
    try:
        import reference
    except ImportError as exc:
        raise SetupError(
            f"failed to import reference from {compat_dir}: {exc}"
        ) from exc
    return reference.check_reference


def wait_for_new_client(tmux_bin, inner_sock, env, width, height, seen_ttys, timeout=5.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        proc = run_tmux(
            tmux_bin,
            inner_sock,
            ["list-clients", "-F", "#{client_tty}\t#{client_width}\t#{client_height}"],
            env,
            check=False,
        )
        out = proc.stdout.decode("utf-8", "replace").strip()
        for line in out.splitlines():
            parts = line.split("\t")
            if (
                len(parts) == 3
                and parts[0] not in seen_ttys
                and int(parts[1]) == width
                and int(parts[2]) == height
            ):
                return parts[0]
        time.sleep(0.02)
    raise SetupError(f"inner client did not attach at {width}x{height}")


def wait_for_panes_ready(tmux_bin, inner_sock, env, timeout=5.0):
    out = run_tmux(
        tmux_bin,
        inner_sock,
        ["list-panes", "-s", "-t", "s0", "-F", "#{pane_id}"],
        env,
    ).stdout.decode("utf-8", "replace")
    pane_ids = [line.strip() for line in out.splitlines() if line.strip()]
    deadline = time.monotonic() + timeout
    for pane_id in pane_ids:
        while True:
            cap = run_tmux(
                tmux_bin,
                inner_sock,
                ["capture-pane", "-p", "-t", pane_id],
                env,
            ).stdout.decode("utf-8", "replace")
            if any(line.strip() == "READY" for line in cap.splitlines()):
                break
            if time.monotonic() >= deadline:
                raise SetupError(f"pane {pane_id} did not print READY")
            time.sleep(0.02)
    return pane_ids


def capture_pane_hex(tmux_bin, inner_sock, env, pane_id):
    cap = run_tmux(
        tmux_bin,
        inner_sock,
        ["capture-pane", "-p", "-J", "-t", pane_id],
        env,
    ).stdout.decode("utf-8", "replace")
    lines = cap.splitlines()
    ready_idx = None
    for idx, line in enumerate(lines):
        if line.strip() == "READY":
            ready_idx = idx
            break
    if ready_idx is None:
        raise SetupError(f"pane {pane_id} capture missing READY marker")
    hex_text = "".join(line.strip() for line in lines[ready_idx + 1 :])
    return hex_text if hex_text else "-"


def capture_stable(tmux_bin, outer_sock, target, env, timeout=3.0):
    deadline = time.monotonic() + timeout
    last = None
    stable = 0
    while time.monotonic() < deadline:
        proc = run_tmux(
            tmux_bin,
            outer_sock,
            ["capture-pane", "-p", "-t", target],
            env,
            check=True,
        )
        current = proc.stdout.decode("utf-8", "replace")
        if current == last:
            stable += 1
            if stable >= 4:
                return
        else:
            last = current
            stable = 0
        time.sleep(0.03)


def query_option(tmux_bin, sock, env, opt_name, scope="session"):
    if scope == "server":
        proc = run_tmux(
            tmux_bin, sock, ["show-options", "-sqv", opt_name], env, check=False
        )
        return proc.stdout.decode("utf-8", "replace").strip()
    if scope == "window":
        proc = run_tmux(
            tmux_bin, sock, ["show-options", "-wqv", opt_name], env, check=False
        )
        val = proc.stdout.decode("utf-8", "replace").strip()
        if val:
            return val
        proc = run_tmux(
            tmux_bin, sock, ["show-options", "-wgqv", opt_name], env, check=False
        )
        return proc.stdout.decode("utf-8", "replace").strip()
    proc = run_tmux(
        tmux_bin, sock, ["show-options", "-qv", opt_name], env, check=False
    )
    val = proc.stdout.decode("utf-8", "replace").strip()
    if val:
        return val
    proc = run_tmux(
        tmux_bin, sock, ["show-options", "-gqv", opt_name], env, check=False
    )
    return proc.stdout.decode("utf-8", "replace").strip()


def query_terminal_bpaste(tmux_bin, sock, env):
    proc = run_tmux(
        tmux_bin, sock, ["show-options", "-s", "terminal-overrides"], env, check=False
    )
    out = proc.stdout.decode("utf-8", "replace")
    return 0 if "Enbp@" in out else 1


def query_status_formats(tmux_bin, inner_sock, client_tty, status_lines, env):
    status_formats = {}
    for idx in range(status_lines):
        raw_fmt = run_tmux(
            tmux_bin,
            inner_sock,
            [
                "display-message",
                "-p",
                "-c",
                client_tty,
                f"#{{T:status-format[{idx}]}}",
            ],
            env,
        ).stdout.rstrip(b"\n")
        status_formats[idx] = raw_fmt
    return status_formats


def query_client_tables(tmux_bin, inner_sock, client_map, env):
    tables = []
    for cname in sorted(client_map):
        tty = client_map[cname]["tty"]
        tbl = (
            run_tmux(
                tmux_bin,
                inner_sock,
                ["display-message", "-p", "-c", tty, "#{client_key_table}"],
                env,
            )
            .stdout.decode("utf-8", "replace")
            .strip()
        )
        tables.append(f"{cname} {tbl}")
    return tables


def encode_hex(data):
    if not data:
        return "-"
    return data.hex()


def parse_status_lines_value(raw):
    if raw == "off":
        return 0
    if raw in ("on", ""):
        return 1
    return int(raw)


def normalize_border_status(raw):
    if raw in ("top", "bottom", "off"):
        return raw
    return "off"


def modifier_bits(mods_str):
    if mods_str in ("-", "none", ""):
        return 0
    bits = 0
    for tok in mods_str.split("+"):
        if tok not in MODIFIER_BITS:
            raise SetupError(f"unknown mouse modifier '{tok}'")
        bits |= MODIFIER_BITS[tok]
    return bits


def encode_sgr_mouse(action):
    mods = modifier_bits(action["mods"])
    kind = action["kind"]
    x1 = action["x"] + 1
    y1 = action["y"] + 1
    if kind == "down":
        code = BUTTON_CODES[action["button"]] | mods
        return f"\x1b[<{code};{x1};{y1}M"
    if kind == "up":
        code = BUTTON_CODES[action["button"]] | mods
        return f"\x1b[<{code};{x1};{y1}m"
    if kind == "drag":
        code = 32 | BUTTON_CODES[action["button"]] | mods
        return f"\x1b[<{code};{x1};{y1}M"
    if kind == "move":
        code = 32 | 3 | mods
        return f"\x1b[<{code};{x1};{y1}M"
    if kind == "wheel-up":
        code = 64 | mods
        return f"\x1b[<{code};{x1};{y1}M"
    if kind == "wheel-down":
        code = 65 | mods
        return f"\x1b[<{code};{x1};{y1}M"
    raise SetupError(f"unsupported mouse kind: {kind}")


def parse_hits_string(raw):
    if not raw:
        return []
    parts = raw.split(",")
    if parts and parts[-1] == "":
        parts.pop()
    return parts


def parse_driver_output(raw):
    hits = []
    panes = []
    tables = []
    geoms = []
    copy_drags = []
    popup_hex = "-"
    for line in raw.splitlines():
        if line.startswith("HIT "):
            hits.append(line[4:])
        elif line.startswith("PANE "):
            panes.append(line[5:])
        elif line.startswith("TABLE "):
            tables.append(line[6:])
        elif line.startswith("GEOM "):
            geoms.append(line[5:])
        elif line.startswith("COPY_DRAG "):
            copy_drags.append(line[10:])
        elif line.startswith("POPUP "):
            popup_hex = line[6:]
    return hits, panes, tables, geoms, copy_drags, popup_hex


def attach_command(tmux_bin, inner_sock, readonly):
    ro_flag = " -r" if readonly else ""
    return (
        f"env -u TMUX -u TMUX_PANE LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8 "
        f"TERM=tmux-256color {shlex.quote(tmux_bin)} -u -L {shlex.quote(inner_sock)} "
        f"attach-session{ro_flag} -t s0"
    )


def pane_sort_key(pane_id):
    return int(pane_id.lstrip("%"))


def run_case(tmux_bin, model_exe, tmux_only, engine_mode, case_idx, case):
    env = clean_env()
    tag = f"{os.getpid()}-{case_idx}-{uuid.uuid4().hex[:6]}"
    inner_sock = f"input-in-{tag}"
    outer_sock = f"input-out-{tag}"
    width = case["width"]
    height = case["height"]
    is_key_case = any(a["type"] == "key" for a in case["actions"])

    client_specs = {"A": False}
    for spec in case["clients"]:
        client_specs[spec["name"]] = spec["readonly"]

    popup_log_path = None
    if case["check_popup"]:
        fd, popup_log_path = tempfile.mkstemp(prefix=f"mux-popup-{tag}-")
        os.close(fd)

    try:
        run_tmux(
            tmux_bin,
            inner_sock,
            [
                "new-session",
                "-d",
                "-s",
                "s0",
                "-n",
                "w0",
                "-x",
                str(width),
                "-y",
                str(height),
                PANE_READER_CMD,
            ],
            env,
        )
        base_cmds = [
            ["set-option", "-g", "default-command", PANE_READER_CMD],
            ["set-option", "-g", "status-interval", "0"],
            ["set-option", "-s", "escape-time", "10"],
            ["set-option", "-g", "set-titles", "off"],
            ["set-option", "-g", "automatic-rename", "off"],
            ["set-option", "-g", "window-size", "latest"],
            ["set-option", "-g", "assume-paste-time", "0"],
            ["set-option", "-g", "status-style", "fg=black,bg=green"],
            ["set-option", "-g", "status-format[0]", "STATUS"],
            ["set-option", "-g", "@hits", ""],
            ["unbind-key", "-a", "-T", "root"],
            ["unbind-key", "-a", "-T", "prefix"],
            ["unbind-key", "-a", "-T", "copy-mode"],
            ["unbind-key", "-a", "-T", "copy-mode-vi"],
        ]
        for argv in base_cmds:
            run_tmux(tmux_bin, inner_sock, argv, env)
        if popup_log_path is not None:
            run_tmux(
                tmux_bin,
                inner_sock,
                ["set-environment", "-g", "MUX_POPUP_LOG", popup_log_path],
                env,
            )
        for argv in case["pre_setup"]:
            run_tmux(tmux_bin, inner_sock, expand_popup_reader(argv), env)

        seen_ttys = set()
        client_map = {}
        run_tmux(
            tmux_bin,
            outer_sock,
            [
                "start-server",
                ";",
                "set-option",
                "-g",
                "status",
                "off",
                ";",
                "set-option",
                "-s",
                "escape-time",
                "0",
                ";",
                "new-session",
                "-d",
                "-s",
                "outer",
                "-n",
                "A",
                "-x",
                str(width),
                "-y",
                str(height),
                attach_command(tmux_bin, inner_sock, client_specs["A"]),
            ],
            env,
        )
        client_a_tty = wait_for_new_client(
            tmux_bin, inner_sock, env, width, height, seen_ttys
        )
        seen_ttys.add(client_a_tty)
        client_map["A"] = {
            "tty": client_a_tty,
            "outer": "outer:A.0",
            "readonly": client_specs["A"],
        }

        for cname in sorted(client_specs):
            if cname == "A":
                continue
            run_tmux(
                tmux_bin,
                outer_sock,
                [
                    "new-window",
                    "-d",
                    "-t",
                    "outer",
                    "-n",
                    cname,
                    attach_command(tmux_bin, inner_sock, client_specs[cname]),
                ],
                env,
            )
            ctty = wait_for_new_client(
                tmux_bin, inner_sock, env, width, height, seen_ttys
            )
            seen_ttys.add(ctty)
            client_map[cname] = {
                "tty": ctty,
                "outer": f"outer:{cname}.0",
                "readonly": client_specs[cname],
            }

        for argv in case["setup"]:
            run_tmux(tmux_bin, inner_sock, expand_popup_reader(argv), env)

        all_pane_ids = wait_for_panes_ready(tmux_bin, inner_sock, env)

        bind_cmds = []
        for b in case["bindings"]:
            hit_fmt = b["tag"] + HIT_FORMAT_SUFFIX
            cmd = ["bind-key"]
            if b["repeat"]:
                cmd.append("-r")
            if b["switch_table"] is not None:
                body = (
                    f'set-option -gFa @hits "{hit_fmt}" ; '
                    f"switch-client -T {b['switch_table']}"
                )
                cmd.extend(["-T", b["table"], b["key"], body])
            else:
                cmd.extend(
                    ["-T", b["table"], b["key"], "set-option", "-gFa", "@hits", hit_fmt]
                )
            bind_cmds.append(cmd)
            run_tmux(tmux_bin, inner_sock, cmd, env)
        for cmd in case["bind_cmds"]:
            bind_cmds.append(cmd)
            run_tmux(tmux_bin, inner_sock, expand_popup_reader(cmd), env)

        for info in client_map.values():
            run_tmux(tmux_bin, inner_sock, ["refresh-client", "-t", info["tty"]], env)
        capture_stable(tmux_bin, outer_sock, client_map["A"]["outer"], env)

        client_tty = client_map["A"]["tty"]
        geom_out = (
            run_tmux(
                tmux_bin,
                inner_sock,
                [
                    "display-message",
                    "-p",
                    "-c",
                    client_tty,
                    "#{session_id}\t#{window_id}\t#{client_width}\t#{client_height}"
                    "\t#{window_width}\t#{window_height}\t#{window_offset_x}\t#{window_offset_y}",
                ],
                env,
            )
            .stdout.decode("utf-8", "replace")
            .rstrip("\n")
        )
        gparts = geom_out.split("\t")
        sess_id = gparts[0]
        win_id = gparts[1]
        cw = int(gparts[2])
        ch = int(gparts[3])
        ww = int(gparts[4])
        wh = int(gparts[5])
        ox = int(gparts[6]) if len(gparts) > 6 and gparts[6] else 0
        oy = int(gparts[7]) if len(gparts) > 7 and gparts[7] else 0

        border_status = normalize_border_status(
            query_option(tmux_bin, inner_sock, env, "pane-border-status", scope="window")
        )
        pane_scrollbars = (
            query_option(tmux_bin, inner_sock, env, "pane-scrollbars", scope="window")
            or "off"
        )
        sb_pos = (
            query_option(
                tmux_bin, inner_sock, env, "pane-scrollbars-position", scope="window"
            )
            or "right"
        )
        status_lines = parse_status_lines_value(
            query_option(tmux_bin, inner_sock, env, "status", scope="session")
        )
        status_position = (
            query_option(tmux_bin, inner_sock, env, "status-position", scope="session")
            or "bottom"
        )
        status_style = (
            run_tmux(
                tmux_bin,
                inner_sock,
                ["display-message", "-p", "-c", client_tty, "#{E:status-style}"],
                env,
            )
            .stdout.decode("utf-8", "replace")
            .rstrip("\n")
        )

        opt_prefix = query_option(tmux_bin, inner_sock, env, "prefix", scope="session") or "C-b"
        opt_prefix2 = query_option(tmux_bin, inner_sock, env, "prefix2", scope="session") or "None"
        opt_key_table = query_option(tmux_bin, inner_sock, env, "key-table", scope="session") or "root"
        opt_repeat_time = query_option(tmux_bin, inner_sock, env, "repeat-time", scope="session") or "500"
        opt_initial_repeat = (
            query_option(tmux_bin, inner_sock, env, "initial-repeat-time", scope="session") or "0"
        )
        opt_prefix_timeout = (
            query_option(tmux_bin, inner_sock, env, "prefix-timeout", scope="server") or "0"
        )
        opt_assume_paste = (
            query_option(tmux_bin, inner_sock, env, "assume-paste-time", scope="session") or "0"
        )
        opt_mouse = query_option(tmux_bin, inner_sock, env, "mouse", scope="session") or "off"
        opt_bpaste = query_terminal_bpaste(tmux_bin, inner_sock, env)

        all_panes_out = run_tmux(
            tmux_bin,
            inner_sock,
            [
                "list-panes",
                "-s",
                "-t",
                "s0",
                "-F",
                "#{window_id}\t#{pane_id}\t#{pane_left}\t#{pane_top}\t#{pane_width}\t#{pane_height}"
                "\t#{pane_active}\t#{mouse_standard_flag}\t#{mouse_button_flag}\t#{mouse_all_flag}"
                "\t#{mouse_sgr_flag}\t#{mouse_utf8_flag}",
            ],
            env,
        ).stdout.decode("utf-8", "replace")
        panes = []
        active_pane_by_window = {}
        all_pane_ids_set = set(all_pane_ids)
        for pline in all_panes_out.splitlines():
            if not pline.strip():
                continue
            (
                p_wid,
                pid_s,
                px_s,
                py_s,
                pw_s,
                ph_s,
                pact_s,
                f_std,
                f_btn,
                f_all,
                f_sgr,
                f_utf8,
            ) = pline.split("\t")
            rec = {
                "id": pid_s,
                "x": int(px_s),
                "y": int(py_s),
                "w": int(pw_s),
                "h": int(ph_s),
                "active": int(pact_s),
                "std": int(f_std or "0"),
                "btn": int(f_btn or "0"),
                "all": int(f_all or "0"),
                "sgr": int(f_sgr or "0"),
                "utf8": int(f_utf8 or "0"),
            }
            all_pane_ids_set.add(pid_s)
            if p_wid == win_id:
                panes.append(rec)
            if rec["active"] == 1:
                active_pane_by_window[p_wid] = rec

        winlinks_out = run_tmux(
            tmux_bin,
            inner_sock,
            ["list-windows", "-F", "#{window_index}\t#{window_id}"],
            env,
        ).stdout.decode("utf-8", "replace")
        winlinks = []
        for wline in winlinks_out.splitlines():
            if not wline.strip():
                continue
            widx_s, wid_s = wline.split("\t")
            winlinks.append((int(widx_s), wid_s))

        sessions_out = run_tmux(
            tmux_bin,
            inner_sock,
            ["list-sessions", "-F", "#{session_id}"],
            env,
        ).stdout.decode("utf-8", "replace")
        session_ids = [s.strip() for s in sessions_out.splitlines() if s.strip()]

        status_formats = query_status_formats(
            tmux_bin, inner_sock, client_tty, status_lines, env
        )
        initial_status_formats = dict(status_formats)

        driver_events = []
        engine_events = []
        tmux_tables = []
        clock_ms = 0
        last_action_mono = time.monotonic()

        for action in case["actions"]:
            atype = action["type"]
            if atype == "wait":
                target_sec = action["ms"] / 1000.0
                elapsed = time.monotonic() - last_action_mono
                remaining = target_sec - elapsed
                if remaining > 0.0:
                    time.sleep(remaining)
                last_action_mono = time.monotonic()
                clock_ms += action["ms"]
                if is_key_case:
                    tmux_tables.extend(
                        query_client_tables(tmux_bin, inner_sock, client_map, env)
                    )
                    driver_events.append(f"event {clock_ms} check-tables")
                    engine_events.append(f"event {clock_ms} check-tables")
            elif atype == "key":
                cname = action["client"]
                if cname not in client_map:
                    raise SetupError(f"{case['name']}: unknown client '{cname}'")
                run_tmux(
                    tmux_bin,
                    outer_sock,
                    ["send-keys", "-t", client_map[cname]["outer"], action["key"]],
                    env,
                )
                last_action_mono = time.monotonic()
                if cname == "A":
                    ev_line = f"event {clock_ms} key {action['key']}"
                else:
                    ev_line = f"event {clock_ms} client-key {cname} {action['key']}"
                driver_events.append(ev_line)
                engine_events.append(ev_line)
                if is_key_case:
                    time.sleep(0.03)
                    tmux_tables.extend(
                        query_client_tables(tmux_bin, inner_sock, client_map, env)
                    )
                    driver_events.append(f"event {clock_ms} check-tables")
                    engine_events.append(f"event {clock_ms} check-tables")
            elif atype == "cmd":
                run_tmux(tmux_bin, inner_sock, expand_popup_reader(action["argv"]), env)
                for info in client_map.values():
                    run_tmux(
                        tmux_bin,
                        inner_sock,
                        ["refresh-client", "-S", "-t", info["tty"]],
                        env,
                    )
                last_action_mono = time.monotonic()
                engine_events.append(
                    f"event {clock_ms} cmd "
                    + " ".join(encode_hex(a.encode("utf-8")) for a in action["argv"])
                )
                updated_formats = query_status_formats(
                    tmux_bin, inner_sock, client_tty, status_lines, env
                )
                for idx in range(status_lines):
                    if updated_formats[idx] != status_formats.get(idx):
                        status_formats[idx] = updated_formats[idx]
                        driver_events.append(
                            f"event {clock_ms} status {idx} {encode_hex(updated_formats[idx])}"
                        )
                if is_key_case:
                    time.sleep(0.02)
                    tmux_tables.extend(
                        query_client_tables(tmux_bin, inner_sock, client_map, env)
                    )
                    driver_events.append(f"event {clock_ms} check-tables")
                    engine_events.append(f"event {clock_ms} check-tables")
            elif atype == "mouse":
                seq = encode_sgr_mouse(action)
                run_tmux(
                    tmux_bin,
                    outer_sock,
                    ["send-keys", "-t", client_map["A"]["outer"], "-l", "--", seq],
                    env,
                )
                last_action_mono = time.monotonic()
                if action["button"] is not None:
                    ev_line = (
                        f"event {clock_ms} mouse {action['kind']} {action['button']} "
                        f"{action['x']} {action['y']} {action['mods']}"
                    )
                else:
                    ev_line = (
                        f"event {clock_ms} mouse {action['kind']} "
                        f"{action['x']} {action['y']} {action['mods']}"
                    )
                driver_events.append(ev_line)
                engine_events.append(ev_line)

        time.sleep(0.10)
        raw_hits = query_option(tmux_bin, inner_sock, env, "@hits", scope="session")
        tmux_hits = parse_hits_string(raw_hits)
        live_panes_out = run_tmux(
            tmux_bin,
            inner_sock,
            ["list-panes", "-s", "-t", "s0", "-F", "#{pane_id}"],
            env,
        ).stdout.decode("utf-8", "replace")
        live_pane_ids = sorted(
            (line.strip() for line in live_panes_out.splitlines() if line.strip()),
            key=pane_sort_key,
        )
        tmux_panes = []
        for pid in live_pane_ids:
            tmux_panes.append(f"{pid} {capture_pane_hex(tmux_bin, inner_sock, env, pid)}")
        tmux_geoms = []
        if case["check_geom"]:
            g_out = run_tmux(
                tmux_bin,
                inner_sock,
                [
                    "list-panes",
                    "-s",
                    "-t",
                    "s0",
                    "-F",
                    "#{pane_id} #{pane_left} #{pane_top} #{pane_width} #{pane_height} #{pane_active} #{pane_in_mode}",
                ],
                env,
            ).stdout.decode("utf-8", "replace")
            tmux_geoms = [line.strip() for line in g_out.splitlines() if line.strip()]
        tmux_copy_drags = []
        if case["check_copy_drag"]:
            d_out = run_tmux(
                tmux_bin,
                inner_sock,
                [
                    "list-panes",
                    "-s",
                    "-t",
                    "s0",
                    "-F",
                    "#{pane_id}\t#{selection_present}\t#{selection_start_x}\t#{selection_start_y}\t#{selection_end_x}\t#{selection_end_y}",
                ],
                env,
            ).stdout.decode("utf-8", "replace")
            for line in d_out.splitlines():
                parts = line.split("\t")
                if len(parts) == 6 and parts[1] == "1":
                    tmux_copy_drags.append(
                        f"{parts[0]} {parts[2]} {parts[3]} {parts[4]} {parts[5]}"
                    )

        tmux_popup = "-"
        if popup_log_path is not None:
            try:
                raw_popup = Path(popup_log_path).read_text(encoding="utf-8").strip()
            except OSError:
                raw_popup = ""
            if raw_popup:
                tmux_popup = raw_popup

        if tmux_only:
            print(f"=== {case['name']} ({len(tmux_hits)} hits) ===")
            for h in tmux_hits:
                print(f"  HIT   {h}")
            for p in tmux_panes:
                print(f"  PANE  {p}")
            for t in tmux_tables:
                print(f"  TABLE {t}")
            for g in tmux_geoms:
                print(f"  GEOM  {g}")
            for d in tmux_copy_drags:
                print(f"  DRAG  {d}")
            if case["check_popup"]:
                print(f"  POPUP {tmux_popup}")
            return {
                "name": case["name"],
                "ok": True,
                "tmux_hits": tmux_hits,
                "model_hits": tmux_hits,
                "tmux_panes": tmux_panes,
                "model_panes": tmux_panes,
                "tmux_tables": tmux_tables,
                "model_tables": tmux_tables,
                "tmux_geoms": tmux_geoms,
                "model_geoms": tmux_geoms,
                "tmux_copy_drags": tmux_copy_drags,
                "model_copy_drags": tmux_copy_drags,
                "tmux_popup": tmux_popup,
                "model_popup": tmux_popup,
            }

        if engine_mode:
            eng_lines = [f"size {width} {height}"]
            for argv in base_cmds + case["pre_setup"]:
                eng_lines.append(
                    "pre-cmd " + " ".join(encode_hex(a.encode("utf-8")) for a in argv)
                )
            for cname in sorted(client_map):
                ro = 1 if client_map[cname]["readonly"] else 0
                eng_lines.append(f"client {cname} {ro}")
            for argv in case["setup"]:
                eng_lines.append(
                    "setup-cmd " + " ".join(encode_hex(a.encode("utf-8")) for a in argv)
                )
            for argv in bind_cmds:
                eng_lines.append(
                    "bind-cmd " + " ".join(encode_hex(a.encode("utf-8")) for a in argv)
                )
            eng_lines.extend(engine_events)
            eng_lines.append(f"finish {clock_ms}")
            driver_stdin = ("\n".join(eng_lines) + "\n").encode("utf-8")
            drv_argv = [model_exe, "--engine"]
        else:
            driver_lines = [
                f"client {cw} {ch}",
                f"window {win_id} {ww} {wh}",
                f"session {sess_id}",
                f"offset {ox} {oy}",
                f"border-status {border_status}",
                f"scrollbar-position {sb_pos}",
                f"status-lines {status_lines}",
                f"status-position {status_position}",
                f"status-style {encode_hex(status_style.encode('utf-8'))}",
                f"opt prefix {opt_prefix}",
                f"opt prefix2 {opt_prefix2}",
                f"opt key-table {opt_key_table}",
                f"opt repeat-time {opt_repeat_time}",
                f"opt initial-repeat-time {opt_initial_repeat}",
                f"opt prefix-timeout {opt_prefix_timeout}",
                f"opt assume-paste-time {opt_assume_paste}",
                f"opt mouse {1 if opt_mouse == 'on' else 0}",
                f"opt terminal-bracketed-paste {opt_bpaste}",
            ]
            for cname in sorted(client_map):
                ro = 1 if client_map[cname]["readonly"] else 0
                driver_lines.append(f"client-add {cname} {ro}")
            for p in panes:
                if pane_scrollbars == "on":
                    driver_lines.append(
                        f"pane {p['id']} {p['x']} {p['y']} {p['w']} {p['h']} {p['active']} 1 0 "
                        f"1 1 0 1 0 0 {p['h']}"
                    )
                else:
                    driver_lines.append(
                        f"pane {p['id']} {p['x']} {p['y']} {p['w']} {p['h']} {p['active']} 1 0"
                    )
                driver_lines.append(
                    f"pane-modes {p['id']} {p['std']} {p['btn']} {p['all']} {p['sgr']} {p['utf8']}"
                )
            for pid in sorted(all_pane_ids_set, key=pane_sort_key):
                driver_lines.append(f"track-pane {pid}")
            for widx, wid in winlinks:
                ap = active_pane_by_window.get(wid)
                if ap is not None:
                    driver_lines.append(
                        f"winlink {widx} {wid} {ap['id']} {ap['x']} {ap['y']} {ap['w']} {ap['h']} "
                        f"{ap['std']} {ap['btn']} {ap['all']} {ap['sgr']} {ap['utf8']}"
                    )
                else:
                    driver_lines.append(f"winlink {widx} {wid}")
            for sid in session_ids:
                driver_lines.append(f"session-id {sid}")
            for idx in range(status_lines):
                driver_lines.append(
                    f"status {idx} {encode_hex(initial_status_formats[idx])}"
                )
            for b in case["bindings"]:
                rep = 1 if b["repeat"] else 0
                if b["switch_table"] is not None:
                    driver_lines.append(
                        f"bind {b['table']} {rep} {b['key']} {b['tag']} {b['switch_table']}"
                    )
                else:
                    driver_lines.append(
                        f"bind {b['table']} {rep} {b['key']} {b['tag']}"
                    )
            driver_lines.extend(driver_events)
            driver_lines.append(f"finish {clock_ms}")
            driver_stdin = ("\n".join(driver_lines) + "\n").encode("utf-8")
            drv_argv = [model_exe]

        drv = subprocess.run(
            drv_argv,
            input=driver_stdin,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=10.0,
        )
        if drv.returncode != 0:
            err = drv.stderr.decode("utf-8", "replace").strip()
            raise SetupError(
                f"{case['name']}: input-driver failed ({drv.returncode}): {err}"
            )
        (
            model_hits,
            model_panes,
            model_tables,
            model_geoms,
            model_copy_drags,
            model_popup,
        ) = parse_driver_output(drv.stdout.decode("utf-8", "replace"))

        ok = (
            tmux_hits == model_hits
            and tmux_panes == model_panes
            and tmux_tables == model_tables
            and (not case["check_geom"] or tmux_geoms == model_geoms)
            and (not case["check_copy_drag"] or tmux_copy_drags == model_copy_drags)
            and (not case["check_popup"] or tmux_popup == model_popup)
        )
        return {
            "name": case["name"],
            "ok": ok,
            "tmux_hits": tmux_hits,
            "model_hits": model_hits,
            "tmux_panes": tmux_panes,
            "model_panes": model_panes,
            "tmux_tables": tmux_tables,
            "model_tables": model_tables,
            "tmux_geoms": tmux_geoms,
            "model_geoms": model_geoms if case["check_geom"] else [],
            "tmux_copy_drags": tmux_copy_drags,
            "model_copy_drags": model_copy_drags if case["check_copy_drag"] else [],
            "tmux_popup": tmux_popup if case["check_popup"] else "-",
            "model_popup": model_popup if case["check_popup"] else "-",
        }
    finally:
        if popup_log_path is not None:
            try:
                os.unlink(popup_log_path)
            except OSError:
                pass
        kill_server(tmux_bin, outer_sock, env)
        kill_server(tmux_bin, inner_sock, env)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--tmux", required=True)
    parser.add_argument("--model", default=None)
    parser.add_argument("--cases", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--tmux-only", action="store_true")
    parser.add_argument("--engine", action="store_true")
    args = parser.parse_args()

    if not args.tmux_only and not args.model:
        parser.error("--model is required unless --tmux-only is set")

    try:
        cases_dir = Path(args.cases)
        cases = load_cases(cases_dir)
        if not args.tmux_only and not Path(args.model).is_file():
            raise SetupError(f"model executable not found: {args.model}")
        check_reference = import_reference_checker()
        try:
            tmux_bin, reference = check_reference(args.tmux)
        except SystemExit as exc:
            raise SetupError(str(exc)) from exc
        except (OSError, subprocess.SubprocessError) as exc:
            raise SetupError(f"tmux reference check failed: {exc}") from exc

        out_dir = Path(args.out)
        out_dir.mkdir(parents=True, exist_ok=True)

        results = []
        total_hits = 0
        total_panes = 0
        total_tables = 0
        mismatched = []
        skipped = []
        for idx, case in enumerate(cases):
            if not args.engine and not args.tmux_only and case["engine_only"]:
                skipped.append(case["name"])
                results.append({"name": case["name"], "ok": True, "skipped": True})
                continue
            rec = run_case(tmux_bin, args.model, args.tmux_only, args.engine, idx, case)
            results.append(rec)
            total_hits += len(rec["tmux_hits"])
            total_panes += len(rec["tmux_panes"])
            total_tables += len(rec["tmux_tables"])
            if not rec["ok"]:
                mismatched.append(rec)

        run_count = len(cases) - len(skipped)
        payload = {
            "mode": "input",
            "tmux_only": args.tmux_only,
            **reference,
            "cases_dir": str(cases_dir),
            "cases": run_count,
            "skipped": len(skipped),
            "skipped_cases": skipped,
            "hits_compared": total_hits,
            "panes_compared": total_panes,
            "tables_compared": total_tables,
            "mismatched": len(mismatched),
            "results": results,
        }
        out_path = out_dir / "input.json"
        out_path.write_text(
            json.dumps(payload, indent=1, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )

        if args.tmux_only:
            print(
                f"input: {run_count} cases captured, {total_hits} hits, "
                f"{total_panes} panes, {total_tables} tables (tmux-only)"
            )
        else:
            skip_note = f", {len(skipped)} skipped (engine-only)" if skipped else ""
            print(
                f"input: {run_count} cases{skip_note}, {total_hits} hits, "
                f"{total_panes} panes, {total_tables} tables compared, "
                f"{len(mismatched)} mismatched"
            )
            for bad in mismatched:
                print(f"  MISMATCH {bad['name']}:")
                if bad["tmux_hits"] != bad["model_hits"]:
                    print(f"    tmux hits:    {bad['tmux_hits']}")
                    print(f"    model hits:   {bad['model_hits']}")
                if bad["tmux_panes"] != bad["model_panes"]:
                    print(f"    tmux panes:   {bad['tmux_panes']}")
                    print(f"    model panes:  {bad['model_panes']}")
                if bad["tmux_tables"] != bad["model_tables"]:
                    print(f"    tmux tables:  {bad['tmux_tables']}")
                    print(f"    model tables: {bad['model_tables']}")
                if bad.get("tmux_geoms") != bad.get("model_geoms"):
                    print(f"    tmux geoms:   {bad.get('tmux_geoms')}")
                    print(f"    model geoms:  {bad.get('model_geoms')}")
                if bad.get("tmux_copy_drags") != bad.get("model_copy_drags"):
                    print(f"    tmux drags:   {bad.get('tmux_copy_drags')}")
                    print(f"    model drags:  {bad.get('model_copy_drags')}")
                if bad.get("tmux_popup") != bad.get("model_popup"):
                    print(f"    tmux popup:   {bad.get('tmux_popup')}")
                    print(f"    model popup:  {bad.get('model_popup')}")
        return 1 if mismatched else 0
    except SetupError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
