#!/usr/bin/env python3
import argparse
import calendar
import hashlib
import json
import os
from pathlib import Path
import random
import re
import shlex
import subprocess
import sys
import tempfile
import time
import uuid


WINDOW_TREE_DEFAULT_FORMAT = (
    "#{?pane_format,"
    "#{?pane_marked,#[fg=thememagenta],}#{?pane_floating_flag,#[underscore],}"
    "#{pane_current_command}#[fg=themelightgrey]#{pane_flags}"
    "#{?#{&&:#{pane_title},#{!=:#{pane_title},#{host_short}}},: \"#{pane_title}\",}"
    ",window_format,"
    "#{?window_marked_flag,#[fg=thememagenta],}"
    "#{window_name}#[fg=themelightgrey]#{window_flags}"
    "#{?#{&&:#{==:#{window_panes},1},#{&&:#{pane_title},#{!=:#{pane_title},#{host_short}}}},: \"#{pane_title}\",}"
    ","
    "#[fg=themelightgrey]#{session_windows} windows"
    "#{?session_grouped, (group #{session_group}: #{session_group_list}),}"
    "#{?session_attached, (attached),}"
    "}"
)

WINDOW_BUFFER_DEFAULT_FORMAT = "#{t/p:buffer_created}: #{buffer_sample}"

WINDOW_CLIENT_DEFAULT_FORMAT = (
    "#[fg=themelightgrey]#{t/p:client_activity}: session #[default]#{session_name}"
)

OPTION_UNITS = {
    "escape-time": "milliseconds",
    "prefix-timeout": "milliseconds",
    "assume-paste-time": "milliseconds",
    "display-time": "milliseconds",
    "history-limit": "lines",
    "initial-repeat-time": "milliseconds",
    "lock-after-time": "seconds",
    "repeat-time": "milliseconds",
    "status-interval": "seconds",
    "display-panes-time": "milliseconds",
    "pane-scrollbars-timeout": "milliseconds",
}

FLAG_OPTIONS = {
    "clear-on-attach",
    "destroy-unattached",
    "exit-empty",
    "exit-unattached",
    "focus-events",
    "mouse",
    "renumber-windows",
    "set-titles",
    "status",
    "aggressive-resize",
    "allow-passthrough",
    "allow-rename",
    "alternate-screen",
    "automatic-rename",
    "monitor-activity",
    "monitor-bell",
    "remain-on-exit",
    "synchronize-panes",
    "wrap-search",
    "xterm-keys",
}

ARRAY_OPTIONS = {
    "command-alias",
    "codepoint-widths",
    "terminal-features",
    "terminal-overrides",
    "user-keys",
    "pane-colours",
    "status-format",
    "update-environment",
}

MOUSE_BUTTON_CODES = {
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

MOUSE_MODIFIER_BITS = {
    "shift": 4,
    "meta": 8,
    "ctrl": 16,
}


def normalize_mouse_modifiers(raw):
    if raw is None:
        return "-", 0
    if isinstance(raw, list):
        tokens = [str(tok).strip() for tok in raw if str(tok).strip()]
    else:
        text = str(raw).strip()
        if text in ("", "-", "none"):
            return "-", 0
        tokens = [tok.strip() for tok in text.split("+") if tok.strip()]
    if not tokens:
        return "-", 0
    bits = 0
    for tok in tokens:
        if tok not in MOUSE_MODIFIER_BITS:
            raise SetupError(f"unknown mouse modifier '{tok}'")
        bits |= MOUSE_MODIFIER_BITS[tok]
    return "+".join(tokens), bits


def encode_sgr_mouse(action):
    act = action["action"]
    mods_raw = action.get("modifiers", action.get("mods"))
    _, mods = normalize_mouse_modifiers(mods_raw)
    x1 = int(action["x"]) + 1
    y1 = int(action["y"]) + 1
    if act == "down":
        btn = int(action["button"])
        if btn not in MOUSE_BUTTON_CODES:
            raise SetupError(f"unknown mouse button {btn}")
        code = MOUSE_BUTTON_CODES[btn] | mods
        return f"\x1b[<{code};{x1};{y1}M"
    if act == "up":
        btn = int(action["button"])
        if btn not in MOUSE_BUTTON_CODES:
            raise SetupError(f"unknown mouse button {btn}")
        code = MOUSE_BUTTON_CODES[btn] | mods
        return f"\x1b[<{code};{x1};{y1}m"
    if act == "drag":
        btn = int(action["button"])
        if btn not in MOUSE_BUTTON_CODES:
            raise SetupError(f"unknown mouse button {btn}")
        code = 32 | MOUSE_BUTTON_CODES[btn] | mods
        return f"\x1b[<{code};{x1};{y1}M"
    if act == "move":
        code = 32 | 3 | mods
        return f"\x1b[<{code};{x1};{y1}M"
    if act == "wheel-up":
        code = 64 | mods
        return f"\x1b[<{code};{x1};{y1}M"
    if act == "wheel-down":
        code = 65 | mods
        return f"\x1b[<{code};{x1};{y1}M"
    raise SetupError(f"unsupported mouse action '{act}'")


def format_driver_mouse_line(action):
    act = action["action"]
    mods_str, _ = normalize_mouse_modifiers(action.get("modifiers", action.get("mods")))
    x = int(action["x"])
    y = int(action["y"])
    if act in ("down", "up", "drag"):
        btn = str(int(action["button"]))
    elif act in ("move", "wheel-up", "wheel-down"):
        btn = "-"
    else:
        raise SetupError(f"unsupported mouse action '{act}'")
    return f"mouse\t{act}\t{btn}\t{x}\t{y}\t{mods_str}"


def case_needs_engine(case):
    if case.get("engine_only"):
        return True
    return any(
        action.get("kind") in ("mouse", "wait", "command", "open_editor")
        for action in case.get("actions", [])
    )


class SetupError(Exception):
    pass


def clean_env():
    env = os.environ.copy()
    env.pop("TMUX", None)
    env.pop("TMUX_PANE", None)
    env["LANG"] = "en_US.UTF-8"
    env["LC_ALL"] = "en_US.UTF-8"
    env["TZ"] = "UTC"
    return env


def hex_bytes(data):
    if isinstance(data, str):
        data = data.encode("utf-8")
    return data.hex()


def unhex_str(text):
    return bytes.fromhex(text).decode("utf-8", "replace")


def run_tmux(tmux_bin, sock, args, check=True, timeout=10.0):
    cmd = [tmux_bin, "-L", sock, *args]
    res = subprocess.run(
        cmd,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=clean_env(),
        timeout=timeout,
    )
    if check and res.returncode != 0:
        err = res.stderr.decode("utf-8", "replace").strip()
        raise SetupError(f"tmux {' '.join(args)} failed ({res.returncode}): {err}")
    return res


def wait_until(predicate, timeout=3.0, step=0.02):
    deadline = time.monotonic() + timeout
    while True:
        val = predicate()
        if val:
            return val
        if time.monotonic() >= deadline:
            return None
        time.sleep(step)


class NestedTmux:
    def __init__(self, tmux_bin, tag):
        self.tmux_bin = tmux_bin
        self.inner = f"tree-in-{os.getpid()}-{tag}-{uuid.uuid4().hex[:6]}"
        self.outer = f"tree-out-{os.getpid()}-{tag}-{uuid.uuid4().hex[:6]}"
        self.outer_started = False
        self.inner_started = False
        self.attached_at = None

    def inner_cmd(self, args, check=True):
        return run_tmux(self.tmux_bin, self.inner, args, check=check)

    def outer_cmd(self, args, check=True):
        return run_tmux(self.tmux_bin, self.outer, args, check=check)

    def start_inner(self, setup_cmds):
        first = True
        for cmd in setup_cmds:
            if first:
                self.inner_cmd(["-f", "/dev/null", *cmd])
                self.inner_started = True
                first = False
            else:
                self.inner_cmd(cmd)
        if not self.inner_started:
            self.inner_cmd(["-f", "/dev/null", "new-session", "-d", "-s", "alpha", "-x", "80", "-y", "24", "sleep 300"])
            self.inner_started = True

    def attach_outer(self, session, width, height, extra_clients=()):
        attach_cmd = (
            f"env -u TMUX -u TMUX_PANE LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8 "
            f"{shlex.quote(self.tmux_bin)} -u -L {shlex.quote(self.inner)} attach -t {shlex.quote(session)}"
        )
        self.outer_cmd([
            "-f", "/dev/null", "new-session", "-d", "-s", "outer",
            "-x", str(width), "-y", str(height), attach_cmd,
        ])
        self.outer_started = True
        expected_clients = 1
        for idx, extra in enumerate(extra_clients, 1):
            extra_sess = extra["session"]
            ew = extra.get("width", width)
            eh = extra.get("height", height)
            ecmd = (
                f"env -u TMUX -u TMUX_PANE LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8 "
                f"{shlex.quote(self.tmux_bin)} -u -L {shlex.quote(self.inner)} attach -t {shlex.quote(extra_sess)}"
            )
            self.outer_cmd([
                "new-session", "-d", "-s", f"outer{idx}",
                "-x", str(ew), "-y", str(eh), ecmd,
            ])
            expected_clients += 1
        ok = wait_until(lambda: self.client_count() >= expected_clients, timeout=4.0)
        if not ok:
            raise SetupError(f"timed out waiting for {expected_clients} attached clients")
        self.attached_at = time.monotonic()
        time.sleep(0.1)

    def escape_delay_s(self):
        if self.attached_at is not None and time.monotonic() - self.attached_at < 5.5:
            return 0.55
        return 0.04

    def client_count(self):
        res = self.inner_cmd(["list-clients"], check=False)
        if res.returncode != 0:
            return 0
        lines = [line for line in res.stdout.splitlines() if line.strip()]
        return len(lines)

    def pane_size(self, target):
        res = self.inner_cmd(["display-message", "-t", target, "-p", "#{pane_width} #{pane_height}"])
        parts = res.stdout.decode("utf-8").strip().split()
        return int(parts[0]), int(parts[1])

    def pane_in_mode(self, target):
        res = self.inner_cmd(["display-message", "-t", target, "-p", "#{pane_in_mode} #{pane_mode}"])
        text = res.stdout.decode("utf-8").strip()
        parts = text.split(" ", 1)
        in_mode = parts[0] == "1"
        mode_name = parts[1] if len(parts) > 1 else ""
        return in_mode, mode_name

    def send_key(self, key_name):
        if key_name.startswith("M-") and len(key_name) == 3:
            self.outer_cmd(["send-keys", "-t", "outer:0.0", "Escape", key_name[2]])
        elif key_name == ";":
            self.outer_cmd(["send-keys", "-t", "outer:0.0", "\\;"])
        else:
            self.outer_cmd(["send-keys", "-t", "outer:0.0", key_name])

    def send_mouse(self, action):
        seq = encode_sgr_mouse(action)
        self.outer_cmd(["send-keys", "-t", "outer:0.0", "-l", "--", seq])

    def send_literal_prompt(self, text):
        if text:
            self.outer_cmd(["send-keys", "-t", "outer:0.0", "-l", text])
        self.outer_cmd(["send-keys", "-t", "outer:0.0", "Enter"])

    def capture_outer(self):
        res = self.outer_cmd(["capture-pane", "-p", "-t", "outer:0.0"])
        lines = res.stdout.decode("utf-8", "replace").splitlines()
        cur = self.outer_cmd(["display-message", "-t", "outer:0.0", "-p", "#{cursor_y}"])
        cursor_y = int(cur.stdout.decode("utf-8").strip())
        return lines, cursor_y

    def close(self):
        if self.outer_started:
            run_tmux(self.tmux_bin, self.outer, ["kill-server"], check=False)
        if self.inner_started:
            run_tmux(self.tmux_bin, self.inner, ["kill-server"], check=False)


def stable_id(kind_tag, key):
    digest = hashlib.blake2b(f"{kind_tag}:{key}".encode("utf-8"), digest_size=8).digest()
    return int.from_bytes(digest, "big")


def parse_tmux_show_value(raw):
    raw = raw.strip()
    if len(raw) >= 2 and raw[0] == '"' and raw[-1] == '"':
        inner = raw[1:-1]
        out = []
        idx = 0
        while idx < len(inner):
            ch = inner[idx]
            if ch == "\\" and idx + 1 < len(inner):
                nxt = inner[idx + 1]
                if nxt in ('"', "\\", "$"):
                    out.append(nxt)
                    idx += 2
                    continue
                if nxt == "t":
                    out.append("\t")
                    idx += 2
                    continue
                if nxt == "n":
                    out.append("\n")
                    idx += 2
                    continue
            out.append(ch)
            idx += 1
        return "".join(out)
    if len(raw) >= 2 and raw[0] == "'" and raw[-1] == "'":
        return raw[1:-1]
    return raw


def display_width(text):
    return len(text)


def unescape_tmux_cmd_list(cmd):
    out = []
    in_single = False
    in_double = False
    idx = 0
    length = len(cmd)
    while idx < length:
        ch = cmd[idx]
        if in_single:
            out.append(ch)
            if ch == "'":
                in_single = False
            idx += 1
            continue
        if in_double:
            if ch == "\\" and idx + 1 < length:
                out.append(cmd[idx:idx + 2])
                idx += 2
                continue
            out.append(ch)
            if ch == '"':
                in_double = False
            idx += 1
            continue
        if ch == "'":
            in_single = True
            out.append(ch)
            idx += 1
            continue
        if ch == '"':
            in_double = True
            out.append(ch)
            idx += 1
            continue
        if cmd[idx:idx + 4] == " \\; ":
            out.append(" ; ")
            idx += 4
            continue
        if cmd[idx:idx + 6] == " \\;\\; ":
            out.append(" ;; ")
            idx += 6
            continue
        out.append(ch)
        idx += 1
    return "".join(out)


def load_recorded_fixes():
    path = Path(__file__).resolve().parents[2] / "conformance" / "differences-tree.json"
    if not path.is_file():
        return set()
    data = json.loads(path.read_text(encoding="utf-8"))
    return {
        entry["id"]
        for entry in data.get("differences", [])
        if entry.get("decision") == "fix"
    }


def query_tree_items(env, target_pane, fmt, filter_expr=None):
    sep = "\x1f"
    sess_fmt = f"#{{session_id}}{sep}#{{session_name}}{sep}{fmt}"
    s_raw = env.inner_cmd(["list-sessions", "-F", sess_fmt]).stdout.decode("utf-8", "replace").splitlines()
    s_create = [
        line.strip()
        for line in env.inner_cmd(["list-sessions", "-O", "creation", "-F", "#{session_id}"]).stdout.decode().splitlines()
        if line.strip()
    ]
    s_act = [
        line.strip()
        for line in env.inner_cmd(["list-sessions", "-O", "activity", "-F", "#{session_id}"]).stdout.decode().splitlines()
        if line.strip()
    ]
    s_create_rank = {sid: idx for idx, sid in enumerate(s_create)}
    s_act_rank = {sid: len(s_act) - idx for idx, sid in enumerate(s_act)}

    items = []
    sess_id_map = {}
    win_id_map = {}
    pane_id_map = {}
    win_pane_counts = {}

    for line in s_raw:
        if not line:
            continue
        sid_str, sname, stext = line.split(sep, 2)
        sid_num = int(sid_str.lstrip("$"))
        s_item_id = (1 << 48) | sid_num
        sess_id_map[sid_str] = s_item_id

        win_fmt = (
            f"#{{window_index}}{sep}#{{window_name}}{sep}"
            f"#{{window_width}}{sep}#{{window_height}}{sep}#{{window_active}}{sep}{fmt}"
        )
        w_raw = [
            x
            for x in env.inner_cmd(["list-windows", "-t", f"={sname}:", "-F", win_fmt]).stdout.decode("utf-8", "replace").splitlines()
            if x
        ]
        w_create = [
            x.strip()
            for x in env.inner_cmd(["list-windows", "-t", f"={sname}:", "-O", "creation", "-F", "#{window_index}"]).stdout.decode().splitlines()
            if x.strip()
        ]
        w_act = [
            x.strip()
            for x in env.inner_cmd(["list-windows", "-t", f"={sname}:", "-O", "activity", "-F", "#{window_index}"]).stdout.decode().splitlines()
            if x.strip()
        ]
        w_create_rank = {w: i for i, w in enumerate(w_create)}
        w_act_rank = {w: len(w_act) - i for i, w in enumerate(w_act)}

        sess_window_count = len(w_raw)
        sess_active_window = 0
        sess_children = []
        for w_pos, wline in enumerate(w_raw):
            widx_str, wname, ww, wh, wactive, wtext = wline.split(sep, 5)
            if wactive == "1":
                sess_active_window = w_pos
            widx = int(widx_str)
            w_item_id = (2 << 48) | (sid_num << 24) | widx
            win_id_map[(sid_str, widx)] = w_item_id

            pane_fmt = (
                f"#{{pane_id}}{sep}#{{pane_index}}{sep}#{{pane_title}}{sep}"
                f"#{{pane_current_command}}{sep}#{{pane_width}}{sep}#{{pane_height}}{sep}{fmt}"
            )
            p_args = ["list-panes", "-t", f"={sname}:{widx}", "-F", pane_fmt]
            if filter_expr is not None:
                p_args = ["list-panes", "-t", f"={sname}:{widx}", "-f", filter_expr, "-F", pane_fmt]
            p_raw = env.inner_cmd(p_args).stdout.decode("utf-8", "replace").splitlines()
            all_panes = [
                x
                for x in env.inner_cmd(["list-panes", "-t", f"={sname}:{widx}", "-F", f"#{{pane_id}}{sep}#{{pane_active}}"]).stdout.decode().splitlines()
                if x.strip()
            ]
            win_pane_count = len(all_panes)
            win_active_pane = 0
            for p_pos, pl in enumerate(all_panes):
                _, pactive = pl.split(sep, 1)
                if pactive == "1":
                    win_active_pane = p_pos
            win_pane_counts[(sid_str, widx)] = win_pane_count
            p_act = [
                x.strip()
                for x in env.inner_cmd(["list-panes", "-t", f"={sname}:{widx}", "-O", "activity", "-F", "#{pane_id}"]).stdout.decode().splitlines()
                if x.strip()
            ]
            p_z = [
                x.strip()
                for x in env.inner_cmd(["list-panes", "-t", f"={sname}:{widx}", "-O", "z", "-F", "#{pane_id}"]).stdout.decode().splitlines()
                if x.strip()
            ]
            p_act_rank = {p: i for i, p in enumerate(p_act)}
            p_z_rank = {p: i for i, p in enumerate(p_z)}

            pane_items = []
            for pline in p_raw:
                if not pline:
                    continue
                pid_str, pidx_str, ptitle, pcmd, pw, ph, ptext = pline.split(sep, 6)
                pid_num = int(pid_str.lstrip("%"))
                pidx = int(pidx_str)
                p_item_id = (3 << 48) | pid_num
                pane_id_map[(sid_str, widx, pid_str)] = p_item_id
                pane_items.append(
                    format_driver_item(
                        item_id=p_item_id,
                        parent_id=w_item_id,
                        name=pidx_str,
                        text=ptext,
                        tag="allow",
                        align="auto",
                        draw_as_parent="0",
                        expanded="auto",
                        search=[pcmd],
                        sort_spec=f"pane:{pidx}:{pid_num}:{p_act_rank.get(pid_str, 0)}:{pw}:{ph}:{p_z_rank.get(pid_str, 0)}:{hex_bytes(ptitle)}",
                        payload_spec=f"pane:{sid_num}:{hex_bytes(sname)}:{widx}:{pid_num}:{pidx}",
                    )
                )
            if pane_items:
                sess_children.append(
                    format_driver_item(
                        item_id=w_item_id,
                        parent_id=s_item_id,
                        name=widx_str,
                        text=wtext,
                        tag="allow",
                        align="auto",
                        draw_as_parent="0",
                        expanded="auto",
                        search=[wname],
                        sort_spec=f"window:{widx}:{w_create_rank.get(widx_str, 0)}:{w_act_rank.get(widx_str, 0)}:{ww}:{wh}:{hex_bytes(wname)}",
                        payload_spec=f"window:{sid_num}:{hex_bytes(sname)}:{widx}:{win_pane_count}:{win_active_pane}",
                    )
                )
                sess_children.extend(pane_items)
        if sess_children:
            items.append(
                format_driver_item(
                    item_id=s_item_id,
                    parent_id=None,
                    name=sname,
                    text=stext,
                    tag="allow",
                    align="auto",
                    draw_as_parent="0",
                    expanded="auto",
                    search=[sname],
                    sort_spec=f"session:{sid_num}:{s_create_rank.get(sid_str, 0)}:{s_act_rank.get(sid_str, 0)}:{hex_bytes(sname)}",
                    payload_spec=f"session:{sid_num}:{hex_bytes(sname)}:{sess_window_count}:{sess_active_window}",
                )
            )
            items.extend(sess_children)

    cur_info = env.inner_cmd([
        "display-message", "-t", target_pane, "-p",
        f"#{{session_id}}{sep}#{{window_index}}{sep}#{{pane_id}}",
    ]).stdout.decode("utf-8").strip().split(sep)
    cur_sid, cur_widx, cur_pid = cur_info[0], int(cur_info[1]), cur_info[2]
    mark = None
    if cur_sid in sess_id_map and (cur_sid, cur_widx) in win_id_map and (cur_sid, cur_widx, cur_pid) in pane_id_map:
        mark = (
            f"mark\ttree\t{sess_id_map[cur_sid]}\t{win_id_map[(cur_sid, cur_widx)]}\t"
            f"{pane_id_map[(cur_sid, cur_widx, cur_pid)]}\t{win_pane_counts[(cur_sid, cur_widx)]}"
        )
    return items, mark


def query_buffer_items(env, fmt, filter_expr=None):
    sep = "\x1f"
    b_fmt = f"#{{buffer_name}}{sep}#{{buffer_size}}{sep}{fmt}"
    all_order = [
        line.strip()
        for line in env.inner_cmd(["list-buffers", "-O", "creation", "-F", "#{buffer_name}"]).stdout.decode("utf-8", "replace").splitlines()
        if line.strip()
    ]
    order_rank = {name: len(all_order) - idx for idx, name in enumerate(all_order)}
    args = ["list-buffers", "-F", b_fmt]
    if filter_expr is not None:
        args = ["list-buffers", "-f", filter_expr, "-F", b_fmt]
    raw = env.inner_cmd(args).stdout.decode("utf-8", "replace").splitlines()
    items = []
    for line in raw:
        if not line:
            continue
        bname, bsize, btext = line.split(sep, 2)
        bdata = env.inner_cmd(["show-buffer", "-b", bname]).stdout
        items.append(
            format_driver_item(
                item_id=stable_id("buffer", bname),
                parent_id=None,
                name=bname,
                text=btext,
                tag="allow",
                align="auto",
                draw_as_parent="0",
                expanded="auto",
                search=[bname.encode("utf-8"), bdata],
                sort_spec=f"buffer:{order_rank.get(bname, 0)}:{bsize}:{hex_bytes(bname)}",
                payload_spec=f"buffer:{hex_bytes(bname)}",
            )
        )
    return items, "mark\tfirst"


def query_client_items(env, fmt, filter_expr=None):
    sep = "\x1f"
    c_fmt = f"#{{client_name}}{sep}#{{client_tty}}{sep}#{{client_width}}{sep}#{{client_height}}{sep}{fmt}"
    c_create = [
        x.strip()
        for x in env.inner_cmd(["list-clients", "-O", "creation", "-F", "#{client_name}"]).stdout.decode().splitlines()
        if x.strip()
    ]
    c_act = [
        x.strip()
        for x in env.inner_cmd(["list-clients", "-O", "activity", "-F", "#{client_name}"]).stdout.decode().splitlines()
        if x.strip()
    ]
    create_rank = {name: idx for idx, name in enumerate(c_create)}
    act_rank = {name: len(c_act) - idx for idx, name in enumerate(c_act)}
    args = ["list-clients", "-F", c_fmt]
    if filter_expr is not None:
        args = ["list-clients", "-f", filter_expr, "-F", c_fmt]
    raw = env.inner_cmd(args).stdout.decode("utf-8", "replace").splitlines()
    items = []
    for line in raw:
        if not line:
            continue
        cname, ctty, cw, ch, ctext = line.split(sep, 4)
        items.append(
            format_driver_item(
                item_id=stable_id("client", cname),
                parent_id=None,
                name=cname,
                text=ctext,
                tag="allow",
                align="auto",
                draw_as_parent="0",
                expanded="auto",
                search=[cname],
                sort_spec=f"client:{cw}:{ch}:{create_rank.get(cname, 0)}:{act_rank.get(cname, 0)}:{hex_bytes(cname)}",
                payload_spec=f"client:{hex_bytes(ctty)}",
            )
        )
    return items, "mark\tfirst"


def query_option_entries(env, show_args):
    lines = env.inner_cmd(show_args, check=False).stdout.decode("utf-8", "replace").splitlines()
    entries = []
    arrays = {}
    order = []
    for line in lines:
        if not line:
            continue
        parts = line.split(" ", 1)
        raw_name = parts[0]
        raw_val = parse_tmux_show_value(parts[1]) if len(parts) > 1 else ""
        if "[" in raw_name and raw_name.endswith("]"):
            base, rest = raw_name.split("[", 1)
            akey = rest[:-1]
            if base not in arrays:
                arrays[base] = []
                order.append((base, True))
            arrays[base].append((akey, raw_val))
        else:
            if raw_name in ARRAY_OPTIONS or raw_name.startswith("after-") or raw_name.startswith("alert-") or raw_name.startswith("client-") or raw_name.startswith("pane-") and len(parts) == 1 and raw_name.endswith("-exited"):
                if raw_name not in arrays:
                    arrays[raw_name] = []
                    order.append((raw_name, True))
            else:
                entries.append((raw_name, False, raw_val))
                order.append((raw_name, False))
    user_opts = []
    builtin_opts = []
    seen = set()
    scalar_map = {name: val for name, _, val in entries}
    for name, is_arr in order:
        if name in seen:
            continue
        seen.add(name)
        item = (name, True, arrays.get(name, [])) if is_arr else (name, False, scalar_map.get(name, ""))
        if name.startswith("@"):
            user_opts.append(item)
        else:
            builtin_opts.append(item)
    user_opts.sort(key=lambda e: e[0].encode("utf-8"))
    builtin_opts.sort(key=lambda e: e[0].encode("utf-8"))
    return user_opts + builtin_opts


def query_customize_target(env, target_pane):
    sep = "\x1f"
    info = env.inner_cmd([
        "display-message", "-t", target_pane, "-p",
        f"#{{session_name}}{sep}#{{window_index}}{sep}#{{pane_index}}",
    ]).stdout.decode("utf-8", "replace").rstrip("\r\n").split(sep)
    return f"customize_target\t{hex_bytes(info[0])}\t{info[1]}\t{info[2]}"


def query_customize_items(env, target_pane, filter_names=None):
    items = []
    next_id = 1

    def add_section(title, section_spec):
        nonlocal next_id
        sid = next_id
        next_id += 1
        items.append(
            format_driver_item(
                item_id=sid,
                parent_id=None,
                name=title,
                text=None,
                tag="deny",
                align="none",
                draw_as_parent="0",
                expanded="0",
                search=[title],
                sort_spec="none",
                payload_spec=f"customize:section:{section_spec}",
            )
        )
        return sid

    def add_options_section(title, section_spec, base_args, scope_str, is_hook):
        nonlocal next_id
        sec_id = add_section(title, section_spec)
        entries = query_option_entries(env, base_args)
        for name, is_arr, val in entries:
            if filter_names is not None and name not in filter_names:
                continue
            oid = next_id
            next_id += 1
            unit = OPTION_UNITS.get(name, "")
            opt_kind = "flag" if name in FLAG_OPTIONS else "editable"
            if is_arr or is_hook:
                items.append(
                    format_driver_item(
                        item_id=oid,
                        parent_id=sec_id,
                        name=name,
                        text=None,
                        tag="allow",
                        align="none",
                        draw_as_parent="0",
                        expanded="0",
                        search=[name],
                        sort_spec="none",
                        payload_spec=f"customize:option:{hex_bytes(name)}:-:{scope_str}:{opt_kind}:1:{1 if is_hook else 0}:0:",
                    )
                )
                arr_list = val if isinstance(val, list) else []
                for akey, aval in arr_list:
                    aid = next_id
                    next_id += 1
                    full_name = f"{name}[{akey}]"
                    atext = f"#[fg=themelightgrey]#[ignore]{aval}"
                    items.append(
                        format_driver_item(
                            item_id=aid,
                            parent_id=oid,
                            name=full_name,
                            text=atext,
                            tag="allow",
                            align="none",
                            draw_as_parent="0",
                            expanded="1",
                            search=[full_name],
                            sort_spec="none",
                            payload_spec=f"customize:option:{hex_bytes(name)}:{hex_bytes(akey)}:{scope_str}:{opt_kind}:1:{1 if is_hook else 0}:0:{hex_bytes(aval)}",
                        )
                    )
            else:
                unit_suffix = f" {unit}" if unit else ""
                otext = f"#[fg=themelightgrey]#[ignore]{val}{unit_suffix}"
                items.append(
                    format_driver_item(
                        item_id=oid,
                        parent_id=sec_id,
                        name=name,
                        text=otext,
                        tag="allow",
                        align="none",
                        draw_as_parent="0",
                        expanded="0",
                        search=[name],
                        sort_spec="none",
                        payload_spec=f"customize:option:{hex_bytes(name)}:-:{scope_str}:{opt_kind}:0:0:0:{hex_bytes(val)}",
                    )
                )

    add_options_section("Server Options", "server-options", ["show-options", "-s"], "server", False)
    add_options_section("Session Options", "session-options", ["show-options", "-g"], "global-session", False)
    add_options_section("Window & Pane Options", "window-pane-options", ["show-options", "-gw"], "global-window", False)
    add_options_section("Session Hooks", "session-hooks", ["show-hooks", "-g"], "global-session", True)
    add_options_section("Window & Pane Hooks", "window-pane-hooks", ["show-hooks", "-gw"], "global-window", True)

    def add_env_section(title, section_spec, env_args, scope_str):
        nonlocal next_id
        sec_id = add_section(title, section_spec)
        if filter_names is not None:
            return
        raw = env.inner_cmd(env_args, check=False).stdout.decode("utf-8", "replace").splitlines()
        for line in raw:
            if not line:
                continue
            eid = next_id
            next_id += 1
            if line.startswith("-"):
                ename = line[1:]
                items.append(
                    format_driver_item(
                        item_id=eid,
                        parent_id=sec_id,
                        name=line,
                        text=None,
                        tag="allow",
                        align="none",
                        draw_as_parent="0",
                        expanded="0",
                        search=[line],
                        sort_spec="none",
                        payload_spec=f"customize:env:{hex_bytes(ename)}:{scope_str}:-",
                    )
                )
            elif "=" in line:
                ename, eval_s = line.split("=", 1)
                etext = f"#[fg=themelightgrey]#[ignore]{eval_s}"
                items.append(
                    format_driver_item(
                        item_id=eid,
                        parent_id=sec_id,
                        name=ename,
                        text=etext,
                        tag="allow",
                        align="none",
                        draw_as_parent="0",
                        expanded="0",
                        search=[ename],
                        sort_spec="none",
                        payload_spec=f"customize:env:{hex_bytes(ename)}:{scope_str}:{hex_bytes(eval_s)}",
                    )
                )

    add_env_section("Global Environment", "global-env", ["show-environment", "-g"], "global-env")
    add_env_section("Session Environment", "session-env", ["show-environment", "-t", target_pane], "session-env")

    sep = "\x1f"
    key_fmt = f"#{{key_table}}{sep}#{{key_string}}{sep}#{{key_repeat}}{sep}#{{key_note}}{sep}#{{key_command}}"
    key_lines = env.inner_cmd(["list-keys", "-F", key_fmt]).stdout.decode("utf-8", "replace").splitlines()
    tables = {}
    for line in key_lines:
        if not line:
            continue
        tname, kstr, krep, knote, kcmd = line.split(sep, 4)
        tables.setdefault(tname, []).append((kstr, krep, knote, unescape_tmux_cmd_list(kcmd)))
    for tname in sorted(tables.keys(), key=lambda t: t.encode("utf-8")):
        sec_id = add_section(f"Key Table - {tname}", f"key-table:{hex_bytes(tname)}")
        if filter_names is not None:
            continue
        for kstr, krep, knote, kcmd in tables[tname]:
            kid = next_id
            next_id += 1
            items.append(
                format_driver_item(
                    item_id=kid,
                    parent_id=sec_id,
                    name=kstr,
                    text=None,
                    tag="allow",
                    align="none",
                    draw_as_parent="0",
                    expanded="0",
                    search=[kstr],
                    sort_spec="none",
                    payload_spec=f"customize:key:{hex_bytes(tname)}:{hex_bytes(kstr)}:1",
                )
            )
            cmd_id = next_id
            next_id += 1
            items.append(
                format_driver_item(
                    item_id=cmd_id,
                    parent_id=kid,
                    name="Command",
                    text=f"#[fg=themelightgrey]#[ignore]{kcmd}",
                    tag="deny",
                    align="none",
                    draw_as_parent="1",
                    expanded="1",
                    search=["Command"],
                    sort_spec="none",
                    payload_spec=f"customize:keyfield:{hex_bytes(tname)}:{hex_bytes(kstr)}:command:{hex_bytes(kcmd)}",
                )
            )
            note_id = next_id
            next_id += 1
            note_text = f"#[fg=themelightgrey]#[ignore]{knote}" if knote else ""
            note_payload = hex_bytes(knote) if knote else "-"
            items.append(
                format_driver_item(
                    item_id=note_id,
                    parent_id=kid,
                    name="Note",
                    text=note_text,
                    tag="deny",
                    align="none",
                    draw_as_parent="1",
                    expanded="1",
                    search=["Note"],
                    sort_spec="none",
                    payload_spec=f"customize:keyfield:{hex_bytes(tname)}:{hex_bytes(kstr)}:note:{note_payload}",
                )
            )
            rep_id = next_id
            next_id += 1
            rep_val = "on" if krep == "1" else "off"
            items.append(
                format_driver_item(
                    item_id=rep_id,
                    parent_id=kid,
                    name="Repeat",
                    text=f"#[fg=themelightgrey]#[ignore]{rep_val}",
                    tag="deny",
                    align="none",
                    draw_as_parent="1",
                    expanded="1",
                    search=["Repeat"],
                    sort_spec="none",
                    payload_spec=f"customize:keyfield:{hex_bytes(tname)}:{hex_bytes(kstr)}:repeat",
                )
            )
    return items, "mark\tfirst"


def format_driver_item(
    item_id,
    parent_id,
    name,
    text,
    tag,
    align,
    draw_as_parent,
    expanded,
    search,
    sort_spec,
    payload_spec,
):
    parent_s = "-" if parent_id is None else str(parent_id)
    text_s = "-" if text is None else hex_bytes(text)
    search_s = "-" if not search else ",".join(hex_bytes(s) for s in search)
    return "\t".join([
        "item",
        str(item_id),
        parent_s,
        hex_bytes(name),
        text_s,
        tag,
        align,
        draw_as_parent,
        expanded,
        search_s,
        sort_spec,
        payload_spec,
    ])


def run_driver(model_exe, payload_lines, log_fixes=True, engine_mode=False):
    data = ("\n".join(payload_lines) + "\n").encode("utf-8")
    env = os.environ.copy()
    if not log_fixes:
        env.pop("MUX_DIFFERENCES_LOG", None)
    cmd = [model_exe, "--engine"] if engine_mode else [model_exe]
    res = subprocess.run(
        cmd,
        input=data,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
        timeout=10.0,
    )
    if res.returncode != 0:
        err = res.stderr.decode("utf-8", "replace").strip()
        raise SetupError(f"tree-driver failed ({res.returncode}): {err}")
    return parse_driver_output(res.stdout.decode("utf-8", "replace").splitlines())


def parse_driver_output(lines):
    out = {
        "closed": False,
        "step_fixes": [],
        "chosen": None,
        "commands": [],
        "requests": [],
        "messages": [],
        "options": {},
        "prompt": None,
        "snapshots": [],
        "final_view": None,
    }
    cur_view = None
    for line in lines:
        parts = line.split("\t")
        tag = parts[0]
        if tag == "closed":
            out["closed"] = parts[1] == "1"
        elif tag == "step_fixes":
            if parts[1] == "none":
                out["step_fixes"] = []
            else:
                out["step_fixes"] = [f for f in parts[1].split(",") if f]
        elif tag == "chosen":
            out["chosen"] = (unhex_str(parts[1]), unhex_str(parts[2]))
        elif tag == "cmd":
            out["commands"].append(unhex_str(parts[1]))
        elif tag == "request":
            out["requests"].append("\t".join(parts[1:]))
        elif tag == "message":
            out["messages"].append(unhex_str(parts[1]))
        elif tag == "option":
            out["options"][unhex_str(parts[1])] = unhex_str(parts[2])
        elif tag == "prompt":
            out["prompt"] = {
                "kind": parts[1],
                "label": unhex_str(parts[2]),
                "initial": unhex_str(parts[3]),
                "rendered": unhex_str(parts[4]) if len(parts) > 4 else None,
                "span_text": unhex_str(parts[5]) if len(parts) > 5 else None,
            }
        elif tag == "snapshot_begin":
            cur_view = {
                "rows": [],
                "screen_lines": [],
                "preview_scroll": None,
                "preview_kind": None,
                "help_visible": False,
                "help_box": None,
                "fix": None,
                "fixes": [],
            }
        elif tag == "snapshot_end":
            out["snapshots"].append(cur_view)
            cur_view = None
        elif tag == "final_view_begin":
            cur_view = {
                "rows": [],
                "screen_lines": [],
                "preview_scroll": None,
                "preview_kind": None,
                "help_visible": False,
                "help_box": None,
                "fix": None,
                "fixes": [],
            }
        elif tag == "final_view_end":
            out["final_view"] = cur_view
            cur_view = None
        elif cur_view is not None:
            if tag == "tree_height":
                cur_view["tree_height"] = int(parts[1])
            elif tag == "offset":
                cur_view["offset"] = int(parts[1])
            elif tag == "current_row":
                cur_view["current_row"] = None if parts[1] == "-" else int(parts[1])
            elif tag == "preview_box":
                if parts[1] == "none":
                    cur_view["preview_box"] = None
                else:
                    cur_view["preview_box"] = [int(x) for x in parts[1:5]]
            elif tag == "preview_title":
                cur_view["preview_title"] = None if parts[1] == "none" else unhex_str(parts[1])
            elif tag == "preview_kind":
                cur_view["preview_kind"] = parts[1]
            elif tag == "help_visible":
                cur_view["help_visible"] = parts[1] == "1"
            elif tag == "help_box":
                if parts[1] == "none":
                    cur_view["help_box"] = None
                else:
                    cur_view["help_box"] = [int(x) for x in parts[1:5]]
            elif tag == "preview_scroll":
                if parts[1] == "none":
                    cur_view["preview_scroll"] = None
                else:
                    cur_view["preview_scroll"] = {
                        "start": int(parts[1]),
                        "end": int(parts[2]),
                        "total": int(parts[3]),
                        "offset": int(parts[4]),
                        "has_left": parts[5] == "1",
                        "has_right": parts[6] == "1",
                    }
            elif tag == "fix":
                if parts[1] == "none":
                    cur_view["fix"] = None
                    cur_view["fixes"] = []
                else:
                    fids = [p for p in parts[1].split(",") if p]
                    cur_view["fixes"] = fids
                    cur_view["fix"] = fids[0] if fids else None
            elif tag == "row":
                cur_view["rows"].append({
                    "line_index": int(parts[1]),
                    "is_current": parts[2] == "1",
                    "tagged": parts[3] == "1",
                    "rendered": unhex_str(parts[4]),
                })
            elif tag == "screen_line":
                cur_view["screen_lines"].append(unhex_str(parts[2]))
    return out


def compare_view(captured_lines, cursor_y, pane_w, pane_h, driver_view, recorded_fixes):
    tree_h = driver_view["tree_height"]
    fix_id = driver_view.get("fix")
    expected_rows = [row["rendered"] for row in driver_view["rows"]]
    while len(expected_rows) < tree_h:
        expected_rows.append("")
    actual_rows = [
        captured_lines[i] if i < len(captured_lines) else ""
        for i in range(tree_h)
    ]
    if fix_id is not None and fix_id in recorded_fixes:
        if fix_id == "modes.tree-customize-short-screen-blank":
            if (
                2 <= pane_h <= 12
                and all(line == "" for line in actual_rows)
                and any(line != "" for line in expected_rows)
            ):
                return None, fix_id
        elif fix_id == "modes.tree-big-preview-one-row-wraps":
            if (
                pane_h == 1
                and tree_h == 1
                and actual_rows
                and expected_rows
                and actual_rows[0] != ""
                and expected_rows[0] != ""
            ):
                return None, fix_id
    if actual_rows != expected_rows:
        return {
            "kind": "rows",
            "tree_height": tree_h,
            "actual_rows": actual_rows,
            "expected_rows": expected_rows,
        }, None
    if driver_view["current_row"] is not None and cursor_y != driver_view["current_row"]:
        return {
            "kind": "current_row",
            "actual_cursor_y": cursor_y,
            "expected_current_row": driver_view["current_row"],
        }, None
    pbox = driver_view["preview_box"]
    if pbox is not None:
        _, py, pw, ph = pbox
        top_line = captured_lines[py] if py < len(captured_lines) else ""
        bot_line = captured_lines[py + ph - 1] if (py + ph - 1) < len(captured_lines) else ""
        ptitle = driver_view["preview_title"]
        if ptitle is not None:
            fill = max(0, pw - 2 - display_width(ptitle))
            expected_top = "\u250c" + ptitle + ("\u2500" * fill) + "\u2510"
        else:
            expected_top = "\u250c" + ("\u2500" * max(0, pw - 2)) + "\u2510"
        if top_line != expected_top:
            return {
                "kind": "preview_top_border",
                "py": py,
                "actual": top_line,
                "expected": expected_top,
            }, None
        expected_bot = "\u2514" + ("\u2500" * max(0, pw - 2)) + "\u2518"
        if bot_line != expected_bot:
            return {
                "kind": "preview_bottom_border",
                "bot_y": py + ph - 1,
                "actual": bot_line,
                "expected": expected_bot,
            }, None
        pscroll = driver_view.get("preview_scroll")
        if pscroll is not None:
            mid_y = py + 1 + ((ph - 2) // 2)
            mid_line = captured_lines[mid_y] if mid_y < len(captured_lines) else ""
            actual_left = len(mid_line) > 4 and mid_line[2] == "<" and mid_line[4] == "\u2502"
            actual_right = (
                len(mid_line) >= pane_w - 2
                and pane_w >= 6
                and mid_line[pane_w - 3] == ">"
                and mid_line[pane_w - 5] == "\u2502"
            )
            if actual_left != pscroll["has_left"] or actual_right != pscroll["has_right"]:
                return {
                    "kind": "preview_scroll",
                    "mid_y": mid_y,
                    "actual_left": actual_left,
                    "actual_right": actual_right,
                    "expected_left": pscroll["has_left"],
                    "expected_right": pscroll["has_right"],
                    "line": mid_line,
                }, None
    else:
        for row_idx in range(tree_h, pane_h):
            line = captured_lines[row_idx] if row_idx < len(captured_lines) else ""
            if line.startswith("\u250c"):
                return {
                    "kind": "unexpected_preview",
                    "row": row_idx,
                    "actual": line,
                }, None
    return None, None


def normalize_client_info_host_row(line):
    m = re.match(r"^(│ Client Name   │ .+? \(PID )\d+\)\s*│$", line)
    if m:
        return f"{m.group(1)}<PID>)│"
    m = re.match(r"^(│ Terminal Type │ ).+?│$", line)
    if m:
        return f"{m.group(1)}<TERMTYPE>│"
    m = re.match(r"^(│ TERM          │ ).+?│$", line)
    if m:
        return f"{m.group(1)}<TERM>│"
    m = re.match(r"^(│ Size          │ \d+x\d+ \(cell )\d+x\d+\)\s*│$", line)
    if m:
        return f"{m.group(1)}<CELL>)│"
    m = re.match(r"^(│ Bytes Written │ )\d+ \(\d+( discarded\))\s*│$", line)
    if m:
        return f"{m.group(1)}<BYTES> (<DISC>{m.group(2)}│"
    return line


CLIENT_INFO_TIME_ROW = re.compile(
    r"^│ ((?:Created|Activity|Attach|Attached) Time)\s+│ (.+?) \((\d+)s\)\s*│$"
)

CUSTOMIZE_FORMAT_LEAK_FIXES = frozenset({
    "modes.tree-customize-format-key-note-leaks",
    "modes.tree-customize-format-option-value-leaks",
    "modes.tree-customize-format-options-leak-to-env",
})


def client_info_time_row(line):
    m = CLIENT_INFO_TIME_ROW.match(line)
    if m is None:
        return None
    try:
        parsed = time.strptime(m.group(2), "%a %b %d %H:%M:%S %Y")
    except ValueError:
        return None
    stamp = calendar.timegm(parsed)
    if time.asctime(time.gmtime(stamp)) != m.group(2):
        return None
    return m.group(1), stamp, int(m.group(3))


def client_info_time_rows_agree(actual, expected):
    act = client_info_time_row(actual)
    exp = client_info_time_row(expected)
    if act is None or exp is None or act[0] != exp[0]:
        return False
    stamps_close = abs(act[1] - exp[1]) <= 1
    ages_close = abs(act[2] - exp[2]) <= 1
    clocks_close = abs((act[1] + act[2]) - (exp[1] + exp[2])) <= 1
    return stamps_close and ages_close and clocks_close


def diff_allowed_for_customize_leak(diff, active_leak_fixes, tree_h, driver_view):
    if driver_view.get("help_visible"):
        return False
    if diff["row"] < tree_h:
        return True
    pbox = driver_view.get("preview_box")
    if (
        "modes.tree-customize-format-key-note-leaks" in active_leak_fixes
        and pbox is not None
        and diff["row"] == pbox[1]
        and diff["actual"].startswith("\u250c")
        and diff["actual"].endswith("\u2510")
        and diff["expected"].startswith("\u250c")
        and diff["expected"].endswith("\u2510")
    ):
        return True
    return False


def diff_allowed_for_stale_preview_offset(diff, driver_view):
    if driver_view.get("help_visible"):
        return False
    pbox = driver_view.get("preview_box")
    if pbox is None or pbox[3] < 3:
        return False
    top = pbox[1]
    bottom = pbox[1] + pbox[3] - 1
    return top < diff["row"] < bottom


def compare_engine_view(
    captured_lines, cursor_y, pane_w, pane_h, driver_view, recorded_fixes, step_fixes=None
):
    tree_h = driver_view["tree_height"]
    fix_id = driver_view.get("fix")
    fix_ids = driver_view.get("fixes") or ([fix_id] if fix_id is not None else [])
    expected_screen = list(driver_view["screen_lines"])
    while len(expected_screen) < pane_h:
        expected_screen.append("")
    actual_screen = [
        captured_lines[i] if i < len(captured_lines) else ""
        for i in range(pane_h)
    ]
    for fid in fix_ids:
        if fid not in recorded_fixes:
            continue
        actual_rows = actual_screen[:tree_h]
        expected_rows = expected_screen[:tree_h]
        if fid == "modes.tree-customize-short-screen-blank":
            if (
                2 <= pane_h <= 12
                and all(line == "" for line in actual_rows)
                and any(line != "" for line in expected_rows)
            ):
                return None, fid
        elif fid == "modes.tree-big-preview-one-row-wraps":
            if (
                pane_h == 1
                and tree_h == 1
                and actual_rows
                and expected_rows
                and actual_rows[0] != ""
                and expected_rows[0] != ""
            ):
                return None, fid
    diffs = []
    for row_idx in range(pane_h):
        act_row = actual_screen[row_idx]
        exp_row = expected_screen[row_idx]
        if act_row != exp_row:
            if normalize_client_info_host_row(act_row) == normalize_client_info_host_row(exp_row):
                continue
            if client_info_time_rows_agree(act_row, exp_row):
                continue
            diffs.append({
                "row": row_idx,
                "actual": act_row,
                "expected": exp_row,
            })
    applied_fix = None
    if diffs:
        active_leak_fixes = [
            fid
            for fid in fix_ids
            if fid in CUSTOMIZE_FORMAT_LEAK_FIXES and fid in recorded_fixes
        ]
        if (
            active_leak_fixes
            and any(line != "" for line in actual_screen[:tree_h])
            and any(line != "" for line in expected_screen[:tree_h])
            and all(
                diff_allowed_for_customize_leak(d, active_leak_fixes, tree_h, driver_view)
                for d in diffs
            )
        ):
            applied_fix = active_leak_fixes[0]
        elif (
            step_fixes
            and PREVIEW_MOUSE_STALE_FIX in step_fixes
            and PREVIEW_MOUSE_STALE_FIX in recorded_fixes
            and all(diff_allowed_for_stale_preview_offset(d, driver_view) for d in diffs)
        ):
            applied_fix = PREVIEW_MOUSE_STALE_FIX
        else:
            return {
                "kind": "screen_lines",
                "tree_height": tree_h,
                "pane_size": [pane_w, pane_h],
                "diffs": diffs,
                "actual_screen": actual_screen,
                "expected_screen": expected_screen,
            }, None
    if not driver_view.get("help_visible") and driver_view["current_row"] is not None:
        if cursor_y != driver_view["current_row"]:
            return {
                "kind": "current_row",
                "actual_cursor_y": cursor_y,
                "expected_current_row": driver_view["current_row"],
            }, None
    return None, applied_fix


def wait_for_view_match(
    env, pane_w, pane_h, driver_view, recorded_fixes, timeout=0.6, engine_mode=False, step_fixes=None
):
    deadline = time.monotonic() + timeout
    last_diff = None
    last_cap = ([], 0)
    view_fixes = driver_view.get("fixes") or (
        [driver_view["fix"]] if driver_view.get("fix") else []
    )
    if (
        "modes.tree-customize-short-screen-blank" in view_fixes
        or any(f in CUSTOMIZE_FORMAT_LEAK_FIXES for f in view_fixes)
    ):
        time.sleep(0.08)
    while True:
        lines, cy = env.capture_outer()
        last_cap = (lines, cy)
        if engine_mode:
            diff, fix_id = compare_engine_view(
                lines, cy, pane_w, pane_h, driver_view, recorded_fixes, step_fixes=step_fixes
            )
        else:
            diff, fix_id = compare_view(lines, cy, pane_w, pane_h, driver_view, recorded_fixes)
        if diff is None:
            return None, fix_id, last_cap
        last_diff = diff
        if time.monotonic() >= deadline:
            return last_diff, None, last_cap
        time.sleep(0.03)


def wait_for_prompt_match(env, pane_h, expected_prompt, timeout=0.6):
    deadline = time.monotonic() + timeout
    expected_prefix = expected_prompt["label"] + expected_prompt["initial"]
    last_line = ""
    while True:
        lines, _ = env.capture_outer()
        prompt_line = lines[pane_h - 1] if pane_h - 1 < len(lines) else ""
        last_line = prompt_line
        if prompt_line.startswith(expected_prefix):
            return None
        if time.monotonic() >= deadline:
            return {
                "kind": "prompt",
                "actual": last_line,
                "expected_prefix": expected_prefix,
                "driver_prompt": expected_prompt,
            }
        time.sleep(0.03)


def build_open_command(case):
    chooser = case["chooser"]
    flags = list(case.get("flags", []))
    template = case.get("template")
    if chooser in ("tree-panes", "tree-windows", "tree-sessions"):
        cmd = ["choose-tree"]
        if chooser == "tree-sessions" and "-s" not in flags:
            cmd.append("-s")
        elif chooser == "tree-windows" and "-w" not in flags:
            cmd.append("-w")
        cmd.extend(flags)
        if template is not None:
            cmd.append(template)
        return cmd
    if chooser == "buffer":
        cmd = ["choose-buffer", *flags]
        if template is not None:
            cmd.append(template)
        return cmd
    if chooser == "client":
        cmd = ["choose-client", *flags]
        if template is not None:
            cmd.append(template)
        return cmd
    if chooser == "customize":
        return ["customize-mode", *flags]
    raise SetupError(f"unknown chooser: {chooser}")


def extract_flag_config(case):
    flags = case.get("flags", [])
    fmt = None
    flt = None
    order = None
    reversed_flag = False
    n_count = 0
    info_view = False
    keys_none = False
    auto_accept = False
    idx = 0
    while idx < len(flags):
        tok = flags[idx]
        if tok in ("-F", "-f", "-O", "-K"):
            val = flags[idx + 1]
            if tok == "-F":
                fmt = val
            elif tok == "-f":
                flt = val
            elif tok == "-O":
                order = val
            elif tok == "-K" and val == "":
                keys_none = True
            idx += 2
            continue
        if tok.startswith("-") and not tok.startswith("--"):
            for ch in tok[1:]:
                if ch == "r":
                    reversed_flag = True
                elif ch == "N":
                    n_count += 1
                elif ch == "i":
                    info_view = True
                elif ch == "y":
                    auto_accept = True
        idx += 1
    preview = "normal" if n_count == 0 else ("off" if n_count == 1 else "big")
    view = "info" if info_view else "preview"
    return {
        "format": fmt,
        "filter": flt,
        "order": order,
        "reversed": reversed_flag,
        "preview": preview,
        "view": view,
        "keys_none": keys_none,
        "auto_accept": auto_accept,
    }


def default_format_for(chooser):
    if chooser in ("tree-panes", "tree-windows", "tree-sessions"):
        return WINDOW_TREE_DEFAULT_FORMAT
    if chooser == "buffer":
        return WINDOW_BUFFER_DEFAULT_FORMAT
    if chooser == "client":
        return WINDOW_CLIENT_DEFAULT_FORMAT
    return ""


def query_items_for_case(env, case, target_pane, fmt, filter_expr):
    chooser = case["chooser"]
    if chooser in ("tree-panes", "tree-windows", "tree-sessions"):
        return query_tree_items(env, target_pane, fmt, filter_expr)
    if chooser == "buffer":
        return query_buffer_items(env, fmt, filter_expr)
    if chooser == "client":
        return query_client_items(env, fmt, filter_expr)
    if chooser == "customize":
        return query_customize_items(env, target_pane, case.get("customize_filter_names"))
    raise SetupError(f"unknown chooser: {chooser}")


def wait_for_buffer_count(env, expected, timeout=2.0):
    def check():
        res = env.inner_cmd(["list-buffers", "-F", "#{buffer_name}"], check=False)
        if res.returncode != 0:
            return expected == 0
        lines = [line for line in res.stdout.splitlines() if line.strip()]
        return len(lines) == expected
    return wait_until(check, timeout=timeout)


def query_pane_facts(env):
    sep = "\x1f"
    raw_panes = env.inner_cmd([
        "list-panes", "-a", "-F",
        f"#{{pane_id}}{sep}#{{pane_title}}{sep}#{{pane_current_command}}{sep}#{{pane_tty}}{sep}#{{pane_pid}}{sep}#{{pane_current_path}}{sep}#{{history_all_bytes}}",
    ]).stdout.decode("utf-8", "replace").splitlines()
    pane_facts = []
    for line in raw_panes:
        if not line:
            continue
        pid_s, ptitle, pcmd, ptty, ppid, ppath, phab = line.split(sep, 6)
        pane_facts.append((
            int(pid_s.lstrip("%")),
            ptitle,
            pcmd,
            ptty,
            int(ppid or "0"),
            ppath,
            phab,
        ))
    return pane_facts


def query_engine_bootstrap(env, attach_session, width, height, target_pane):
    sep = "\x1f"
    host = env.inner_cmd(["display-message", "-p", "#{host}"]).stdout.decode("utf-8", "replace").rstrip("\r\n")
    cwd = env.inner_cmd(["display-message", "-p", "#{session_path}"]).stdout.decode("utf-8", "replace").rstrip("\r\n")
    created_lines = env.inner_cmd(["list-sessions", "-F", "#{session_created}"]).stdout.decode("utf-8", "replace").splitlines()
    created_secs = [int(s) for s in created_lines if s.strip().isdigit()]
    now_ms = (min(created_secs) if created_secs else int(time.time())) * 1000
    raw_clients = env.inner_cmd([
        "list-clients", "-F",
        f"#{{session_name}}{sep}#{{client_name}}{sep}#{{client_tty}}{sep}#{{client_width}}{sep}#{{client_height}}",
    ]).stdout.decode("utf-8", "replace").splitlines()
    clients = []
    for line in raw_clients:
        if not line:
            continue
        sess, cname, ctty, cw, ch = line.split(sep, 4)
        clients.append((sess, cname, ctty, int(cw), int(ch)))
    primary_idx = 0
    for idx, (sess, _, _, cw, ch) in enumerate(clients):
        if sess == attach_session and cw == width and ch == height:
            primary_idx = idx
            break
    if primary_idx != 0 and clients:
        clients.insert(0, clients.pop(primary_idx))
    pane_facts = query_pane_facts(env)
    tpid_s = env.inner_cmd([
        "display-message", "-t", target_pane, "-p", "#{pane_id}",
    ]).stdout.decode("utf-8", "replace").strip()
    target_pid = int(tpid_s.lstrip("%"))
    return host, cwd, now_ms, clients, pane_facts, target_pid


def build_engine_header(host, cwd, now_ms, setup_cmds, clients, pane_facts, target_pid, open_cmd, files=()):
    lines = [
        f"host\t{hex_bytes(host)}",
        f"cwd\t{hex_bytes(cwd)}",
        f"now\t{now_ms}",
    ]
    for fpath, fdata in files:
        lines.append(f"file\t{hex_bytes(fpath)}\t{hex_bytes(fdata)}")
    effective_setup = setup_cmds if setup_cmds else [
        ["new-session", "-d", "-s", "alpha", "-x", "80", "-y", "24", "sleep 300"]
    ]
    for argv in effective_setup:
        lines.append("setup\t" + "\t".join(hex_bytes(a) for a in argv))
    for sess, cname, ctty, cw, ch in clients:
        lines.append(f"client\t{hex_bytes(sess)}\t{hex_bytes(cname)}\t{hex_bytes(ctty)}\t{cw}\t{ch}")
    for pid, ptitle, pcmd, ptty, ppid, ppath, phab in pane_facts:
        lines.append(
            f"pane_fact\t{pid}\t{hex_bytes(ptitle)}\t{hex_bytes(pcmd)}\t"
            f"{hex_bytes(ptty)}\t{ppid}\t{hex_bytes(ppath)}"
        )
        lines.append(f"pane_history_all_bytes\t{pid}\t{hex_bytes(phab)}")
    lines.append(f"target_pane\t{target_pid}")
    lines.append("open\t" + "\t".join(hex_bytes(a) for a in open_cmd))
    return lines


PREVIEW_MOUSE_CHOICE_FIXES = (
    "modes.tree-preview-mouse-past-end",
    "modes.tree-preview-mouse-hidden-pane",
)
PREVIEW_MOUSE_STALE_FIX = "modes.tree-preview-mouse-stale-slots"


def active_preview_mouse_choice_fixes(driver_res, recorded_fixes, actual_opt, expected_opt):
    if not actual_opt or not expected_opt:
        return []
    reported = driver_res.get("step_fixes", [])
    return [
        fid
        for fid in PREVIEW_MOUSE_CHOICE_FIXES
        if fid in reported and fid in recorded_fixes
    ]


def has_preview_mouse_stale_fix(driver_res, recorded_fixes):
    return (
        PREVIEW_MOUSE_STALE_FIX in driver_res.get("step_fixes", [])
        and PREVIEW_MOUSE_STALE_FIX in recorded_fixes
    )


def sync_engine_clock(clock, driver_lines):
    now = time.monotonic()
    if clock[0] is not None:
        delta_ms = int(round((now - clock[0]) * 1000.0))
        if delta_ms > 0:
            driver_lines.append(f"advance_ms\t{delta_ms}")
    clock[0] = now


def execute_case_engine(tmux_bin, model_exe, tmux_only, case_name, case, recorded_fixes):
    width = case.get("width", 80)
    height = case.get("height", 24)
    attach_session = case.get("attach", "alpha")
    target_pane = case.get("target_pane", f"{attach_session}:0.0")
    extra_clients = case.get("extra_clients", [])

    env = NestedTmux(tmux_bin, case_name.replace(".", "_"))
    files_dir = None
    driver_files = []
    try:
        setup_cmds = [list(cmd) for cmd in case.get("setup", [])]
        case_files = case.get("files")
        if case_files:
            files_dir = tempfile.TemporaryDirectory(prefix="treetest-files-")
            for fname, content in sorted(case_files.items()):
                fpath = str(Path(files_dir.name) / fname)
                Path(fpath).write_text(content, encoding="utf-8")
                driver_files.append((fpath, content))
            setup_cmds = [
                [arg.replace("{FILES_DIR}", files_dir.name) for arg in cmd]
                for cmd in setup_cmds
            ]
        env.start_inner(setup_cmds)
        env.attach_outer(attach_session, width, height, extra_clients=extra_clients)

        host, cwd, now_ms, clients, pane_facts, target_pid = query_engine_bootstrap(
            env, attach_session, width, height, target_pane
        )
        target_ref = f"%{target_pid}"
        open_cmd = build_open_command(case)
        full_open = [*open_cmd[:1], "-t", target_pane, *open_cmd[1:]]
        env.inner_cmd(full_open)
        entered = wait_until(lambda: env.pane_in_mode(target_ref)[0], timeout=3.0)
        if not entered:
            raise SetupError(f"{case_name}: failed to enter mode with {open_cmd}")
        pane_w, pane_h = env.pane_size(target_ref)

        driver_lines = build_engine_header(
            host,
            cwd,
            now_ms,
            setup_cmds,
            clients,
            pane_facts,
            target_pid,
            full_open,
            files=driver_files,
        )
        if case.get("check_option"):
            driver_lines.append(f"check_option\t{hex_bytes(case['check_option'])}")

        applied_fixes = []
        snapshot_count = 0
        clock = [None]
        known_panes = {pf[0] for pf in pane_facts}
        actions = case.get("actions", [])
        for action in actions:
            kind = action["kind"]
            if kind == "key":
                if clock[0] is not None:
                    sync_engine_clock(clock, driver_lines)
                env.send_key(action["key"])
                time.sleep(env.escape_delay_s() if action["key"] == "Escape" else 0.025)
                act_s = env.inner_cmd(
                    ["display-message", "-t", target_ref, "-p", "#{session_activity}"],
                    check=False,
                ).stdout.decode("utf-8", "replace").strip()
                if clock[0] is None and act_s.isdigit():
                    driver_lines.append(f"set_now\t{int(act_s) * 1000}")
                driver_lines.append(f"key\t{action['key']}")
            elif kind == "mouse":
                if clock[0] is None:
                    driver_lines.append(f"set_now\t{int(time.time() * 1000)}")
                    clock[0] = time.monotonic()
                else:
                    sync_engine_clock(clock, driver_lines)
                env.send_mouse(action)
                driver_lines.append(format_driver_mouse_line(action))
                time.sleep(0.01)
            elif kind == "wait":
                ms = int(action["ms"])
                time.sleep(ms / 1000.0)
                if clock[0] is not None:
                    sync_engine_clock(clock, driver_lines)
                else:
                    driver_lines.append(f"advance_ms\t{ms}")
            elif kind == "open_editor":
                if clock[0] is not None:
                    sync_engine_clock(clock, driver_lines)
                before_ids = {pf[0] for pf in query_pane_facts(env)}
                key_name = action.get("key", "e")
                env.send_key(key_name)
                editor_fact = [None]

                def _find_editor():
                    for pf in query_pane_facts(env):
                        if pf[0] not in before_ids and pf[4] > 0:
                            editor_fact[0] = pf
                            return True
                    return False

                if not wait_until(_find_editor, timeout=3.0):
                    raise SetupError(f"{case_name}: timed out waiting for editor pane")
                pid, ptitle, pcmd, ptty, ppid, ppath, _phab = editor_fact[0]
                known_panes.add(pid)
                driver_lines.append(f"next_start_pid\t{ppid}")
                driver_lines.append(f"key\t{key_name}")
                driver_lines.append(
                    f"sync_pane_fact\t{pid}\t{hex_bytes(ptitle)}\t{hex_bytes(pcmd)}\t"
                    f"{hex_bytes(ptty)}\t{ppid}\t{hex_bytes(ppath)}"
                )
            elif kind == "command":
                if clock[0] is not None:
                    sync_engine_clock(clock, driver_lines)
                argv = [str(arg) for arg in action["argv"]]
                env.inner_cmd(argv)
                time.sleep(0.05)
                pane_w, pane_h = env.pane_size(target_ref)
                driver_lines.append("command\t" + "\t".join(hex_bytes(a) for a in argv))
                for pid, ptitle, pcmd, ptty, ppid, ppath, _phab in query_pane_facts(env):
                    if pid not in known_panes:
                        known_panes.add(pid)
                        driver_lines.append(
                            f"sync_pane_fact\t{pid}\t{hex_bytes(ptitle)}\t{hex_bytes(pcmd)}\t"
                            f"{hex_bytes(ptty)}\t{ppid}\t{hex_bytes(ppath)}"
                        )
            elif kind == "prompt":
                if clock[0] is not None:
                    sync_engine_clock(clock, driver_lines)
                time.sleep(0.05)
                env.send_literal_prompt(action["text"])
                time.sleep(0.05)
                driver_lines.append(f"prompt\t{hex_bytes(action['text'])}")
            elif kind == "confirm":
                if clock[0] is not None:
                    sync_engine_clock(clock, driver_lines)
                time.sleep(0.05)
                env.send_key(action["key"])
                time.sleep(0.05)
                driver_lines.append(f"confirm\t{action['key']}")
            elif kind == "prompt_cancel":
                if clock[0] is not None:
                    sync_engine_clock(clock, driver_lines)
                time.sleep(0.05)
                env.send_key("C-c")
                time.sleep(0.05)
                driver_lines.append("prompt_cancel")
            elif kind == "resize":
                if clock[0] is not None:
                    sync_engine_clock(clock, driver_lines)
                new_w = action["width"]
                new_h = action["height"]
                expected_ph = action.get("pane_height", new_h - 1)
                env.outer_cmd(["resize-window", "-t", "outer:0", "-x", str(new_w), "-y", str(new_h)])
                resized = wait_until(
                    lambda: env.pane_size(target_ref) == (new_w, expected_ph),
                    timeout=3.0,
                )
                if not resized:
                    got_w, got_h = env.pane_size(target_ref)
                    raise SetupError(f"{case_name}: resize to {new_w}x{expected_ph} stuck at {got_w}x{got_h}")
                pane_w, pane_h = env.pane_size(target_ref)
                driver_lines.append(f"resize\t{new_w}\t{new_h}")
                time.sleep(0.05)
            elif kind == "rebuild":
                if "wait_buffers" in action:
                    if not wait_for_buffer_count(env, action["wait_buffers"], timeout=3.0):
                        raise SetupError(f"{case_name}: timed out waiting for {action['wait_buffers']} buffers")
                if "wait_clients" in action:
                    if not wait_until(lambda: env.client_count() == action["wait_clients"], timeout=3.0):
                        raise SetupError(f"{case_name}: timed out waiting for {action['wait_clients']} clients")
            elif kind == "rebuild_clear":
                pass
            elif kind == "snapshot":
                if clock[0] is not None:
                    sync_engine_clock(clock, driver_lines)
                else:
                    driver_lines.append(f"set_now\t{int(time.time()) * 1000}")
                driver_lines.append("snapshot")
                if not tmux_only:
                    probe_res = run_driver(model_exe, driver_lines, log_fixes=False, engine_mode=True)
                    diff, fix_id, _ = wait_for_view_match(
                        env,
                        pane_w,
                        pane_h,
                        probe_res["snapshots"][snapshot_count],
                        recorded_fixes,
                        engine_mode=True,
                        step_fixes=probe_res.get("step_fixes"),
                    )
                    if diff is not None:
                        return {
                            "name": case_name,
                            "status": "mismatch",
                            "phase": f"snapshot_{snapshot_count}",
                            "diff": diff,
                        }
                    if fix_id is not None and fix_id not in applied_fixes:
                        applied_fixes.append(fix_id)
                snapshot_count += 1
            elif kind == "snapshot_prompt":
                if clock[0] is not None:
                    sync_engine_clock(clock, driver_lines)
                driver_lines.append("snapshot_prompt")
                if not tmux_only:
                    probe_res = run_driver(model_exe, driver_lines, log_fixes=False, engine_mode=True)
                    if probe_res["prompt"] is None:
                        return {
                            "name": case_name,
                            "status": "mismatch",
                            "phase": "prompt",
                            "diff": {"kind": "missing_driver_prompt"},
                        }
                    diff = wait_for_prompt_match(env, pane_h, probe_res["prompt"])
                    if diff is not None:
                        return {
                            "name": case_name,
                            "status": "mismatch",
                            "phase": "prompt",
                            "diff": diff,
                        }
                    if "expect_label" in action and probe_res["prompt"]["label"] != action["expect_label"]:
                        return {
                            "name": case_name,
                            "status": "mismatch",
                            "phase": "prompt_label",
                            "diff": {
                                "kind": "prompt_label",
                                "actual": probe_res["prompt"]["label"],
                                "expected": action["expect_label"],
                            },
                        }
                    if "expect_initial" in action and probe_res["prompt"]["initial"] != action["expect_initial"]:
                        return {
                            "name": case_name,
                            "status": "mismatch",
                            "phase": "prompt_initial",
                            "diff": {
                                "kind": "prompt_initial",
                                "actual": probe_res["prompt"]["initial"],
                                "expected": action["expect_initial"],
                            },
                        }
            else:
                raise SetupError(f"{case_name}: unknown action kind {kind}")

        if clock[0] is not None:
            sync_engine_clock(clock, driver_lines)
        driver_res = None if tmux_only else run_driver(model_exe, driver_lines, log_fixes=True, engine_mode=True)

        stale_closed_in_tmux = False
        if driver_res is not None and driver_res["closed"]:
            left_mode = wait_until(lambda: not env.pane_in_mode(target_ref)[0], timeout=2.0)
            if not left_mode:
                return {
                    "name": case_name,
                    "status": "mismatch",
                    "phase": "close",
                    "diff": {"kind": "expected_closed", "tmux_in_mode": True},
                }
        else:
            time.sleep(0.06)
            in_mode, _ = env.pane_in_mode(target_ref)
            if not tmux_only and not in_mode:
                if has_preview_mouse_stale_fix(driver_res, recorded_fixes):
                    stale_closed_in_tmux = True
                    if PREVIEW_MOUSE_STALE_FIX not in applied_fixes:
                        applied_fixes.append(PREVIEW_MOUSE_STALE_FIX)
                else:
                    return {
                        "name": case_name,
                        "status": "mismatch",
                        "phase": "open",
                        "diff": {"kind": "expected_open", "tmux_in_mode": False},
                    }
            if not tmux_only and not stale_closed_in_tmux and snapshot_count == 0:
                diff, fix_id, _ = wait_for_view_match(
                    env,
                    pane_w,
                    pane_h,
                    driver_res["final_view"],
                    recorded_fixes,
                    engine_mode=True,
                    step_fixes=driver_res.get("step_fixes"),
                )
                if diff is not None:
                    return {
                        "name": case_name,
                        "status": "mismatch",
                        "phase": "final_view",
                        "diff": diff,
                    }
                if fix_id is not None and fix_id not in applied_fixes:
                    applied_fixes.append(fix_id)

        if not tmux_only and case.get("check_option"):
            opt_name = case["check_option"]
            actual_opt = env.inner_cmd(["show-options", "-gv", opt_name], check=False).stdout.decode("utf-8", "replace").rstrip("\r\n")
            expected_opt = driver_res["options"].get(opt_name, "")
            if actual_opt != expected_opt:
                if stale_closed_in_tmux and expected_opt == "" and actual_opt != "":
                    pass
                else:
                    choice_fixes = (
                        active_preview_mouse_choice_fixes(
                            driver_res, recorded_fixes, actual_opt, expected_opt
                        )
                        if driver_res["closed"]
                        else []
                    )
                    if choice_fixes:
                        for fid in choice_fixes:
                            if fid not in applied_fixes:
                                applied_fixes.append(fid)
                    else:
                        return {
                            "name": case_name,
                            "status": "mismatch",
                            "phase": "choice",
                            "diff": {
                                "kind": "choice",
                                "option": opt_name,
                                "actual": actual_opt,
                                "expected": expected_opt,
                            },
                        }

        return {"name": case_name, "status": "ok", "recorded_fixes": applied_fixes}
    finally:
        env.close()
        if files_dir is not None:
            files_dir.cleanup()


def execute_case(tmux_bin, model_exe, tmux_only, case_name, case, recorded_fixes):
    width = case.get("width", 80)
    height = case.get("height", 24)
    attach_session = case.get("attach", "alpha")
    target_pane = case.get("target_pane", f"{attach_session}:0.0")
    extra_clients = case.get("extra_clients", [])
    fcfg = extract_flag_config(case)
    fmt = fcfg["format"] if fcfg["format"] is not None else default_format_for(case["chooser"])

    env = NestedTmux(tmux_bin, case_name.replace(".", "_"))
    try:
        env.start_inner(case.get("setup", []))
        env.attach_outer(attach_session, width, height, extra_clients=extra_clients)
        pane_w, pane_h = env.pane_size(target_pane)

        open_cmd = build_open_command(case)
        env.inner_cmd([*open_cmd[:1], "-t", target_pane, *open_cmd[1:]])
        entered = wait_until(lambda: env.pane_in_mode(target_pane)[0], timeout=3.0)
        if not entered:
            raise SetupError(f"{case_name}: failed to enter mode with {open_cmd}")

        initial_items, mark = query_items_for_case(env, case, target_pane, fmt, fcfg["filter"])
        unfiltered_items = None
        if fcfg["filter"] is not None and not initial_items:
            unfiltered_items, mark = query_items_for_case(env, case, target_pane, fmt, None)

        driver_lines = [
            f"chooser\t{case['chooser']}",
            f"size\t{pane_w}\t{pane_h}",
            f"preview\t{fcfg['preview']}",
            f"view\t{fcfg['view']}",
            f"keys_mode\t{'none' if fcfg['keys_none'] else 'default'}",
            f"auto_accept\t{1 if fcfg['auto_accept'] else 0}",
        ]
        if case["chooser"] == "customize":
            driver_lines.append(query_customize_target(env, target_pane))
        if fcfg["order"] is not None or fcfg["reversed"]:
            ord_s = fcfg["order"] if fcfg["order"] is not None else "none"
            dir_s = "reversed" if fcfg["reversed"] else "normal"
            driver_lines.append(f"sort\t{ord_s}\t{dir_s}")
        if case.get("template") is not None:
            driver_lines.append(f"command\t{hex_bytes(case['template'])}")
        if fcfg["filter"] is not None:
            driver_lines.append(f"filter\t{hex_bytes(fcfg['filter'])}")
        if mark is not None:
            driver_lines.append(mark)
        driver_lines.extend(initial_items)
        if unfiltered_items is not None:
            for item_line in unfiltered_items:
                driver_lines.append("unfiltered_" + item_line)

        applied_fixes = []
        snapshot_count = 0
        actions = case.get("actions", [])
        for action in actions:
            kind = action["kind"]
            if kind == "key":
                env.send_key(action["key"])
                time.sleep(0.025)
                driver_lines.append(f"key\t{action['key']}")
            elif kind == "mouse":
                env.send_mouse(action)
                time.sleep(0.025)
            elif kind == "wait":
                ms = int(action["ms"])
                time.sleep(ms / 1000.0)
            elif kind == "prompt":
                time.sleep(0.05)
                env.send_literal_prompt(action["text"])
                time.sleep(0.05)
                driver_lines.append(f"prompt\t{hex_bytes(action['text'])}")
                if action.get("rebuild_filter") is not None:
                    flt_expr = action["rebuild_filter"] or None
                    refreshed, _ = query_items_for_case(env, case, target_pane, fmt, flt_expr)
                    driver_lines.append("rebuild_begin")
                    driver_lines.extend(refreshed)
                    driver_lines.append("rebuild_end")
                    if flt_expr is not None and not refreshed:
                        unfilt, _ = query_items_for_case(env, case, target_pane, fmt, None)
                        driver_lines.append("unfiltered_begin")
                        driver_lines.extend(unfilt)
                        driver_lines.append("unfiltered_end")
            elif kind == "confirm":
                time.sleep(0.05)
                env.send_key(action["key"])
                time.sleep(0.05)
                driver_lines.append(f"prompt\t{hex_bytes(action['key'])}")
            elif kind == "prompt_cancel":
                time.sleep(0.05)
                env.send_key("C-c")
                time.sleep(0.05)
                driver_lines.append("prompt_cancel")
            elif kind == "resize":
                new_w = action["width"]
                new_h = action["height"]
                expected_ph = action.get("pane_height", new_h - 1)
                env.outer_cmd(["resize-window", "-t", "outer:0", "-x", str(new_w), "-y", str(new_h)])
                resized = wait_until(
                    lambda: env.pane_size(target_pane) == (new_w, expected_ph),
                    timeout=3.0,
                )
                if not resized:
                    got_w, got_h = env.pane_size(target_pane)
                    raise SetupError(f"{case_name}: resize to {new_w}x{expected_ph} stuck at {got_w}x{got_h}")
                pane_w, pane_h = env.pane_size(target_pane)
                driver_lines.append(f"resize\t{pane_w}\t{pane_h}")
                time.sleep(0.05)
            elif kind == "rebuild":
                if "wait_buffers" in action:
                    if not wait_for_buffer_count(env, action["wait_buffers"], timeout=3.0):
                        raise SetupError(f"{case_name}: timed out waiting for {action['wait_buffers']} buffers")
                if "wait_clients" in action:
                    if not wait_until(lambda: env.client_count() == action["wait_clients"], timeout=3.0):
                        raise SetupError(f"{case_name}: timed out waiting for {action['wait_clients']} clients")
                refreshed, _ = query_items_for_case(env, case, target_pane, fmt, fcfg["filter"])
                driver_lines.append("rebuild_begin")
                driver_lines.extend(refreshed)
                driver_lines.append("rebuild_end")
            elif kind == "rebuild_clear":
                unfilt, _ = query_items_for_case(env, case, target_pane, fmt, None)
                driver_lines.append("rebuild_begin")
                driver_lines.extend(unfilt)
                driver_lines.append("rebuild_end")
            elif kind == "snapshot":
                driver_lines.append("snapshot")
                if not tmux_only:
                    probe_res = run_driver(model_exe, driver_lines, log_fixes=False)
                    diff, fix_id, _ = wait_for_view_match(
                        env, pane_w, pane_h, probe_res["snapshots"][snapshot_count], recorded_fixes
                    )
                    if diff is not None:
                        return {
                            "name": case_name,
                            "status": "mismatch",
                            "phase": f"snapshot_{snapshot_count}",
                            "diff": diff,
                        }
                    if fix_id is not None and fix_id not in applied_fixes:
                        applied_fixes.append(fix_id)
                snapshot_count += 1
            elif kind == "snapshot_prompt":
                if not tmux_only:
                    probe_res = run_driver(model_exe, driver_lines, log_fixes=False)
                    if probe_res["prompt"] is None:
                        return {
                            "name": case_name,
                            "status": "mismatch",
                            "phase": "prompt",
                            "diff": {"kind": "missing_driver_prompt"},
                        }
                    diff = wait_for_prompt_match(env, pane_h, probe_res["prompt"])
                    if diff is not None:
                        return {
                            "name": case_name,
                            "status": "mismatch",
                            "phase": "prompt",
                            "diff": diff,
                        }
                    if "expect_label" in action and probe_res["prompt"]["label"] != action["expect_label"]:
                        return {
                            "name": case_name,
                            "status": "mismatch",
                            "phase": "prompt_label",
                            "diff": {
                                "kind": "prompt_label",
                                "actual": probe_res["prompt"]["label"],
                                "expected": action["expect_label"],
                            },
                        }
                    if "expect_initial" in action and probe_res["prompt"]["initial"] != action["expect_initial"]:
                        return {
                            "name": case_name,
                            "status": "mismatch",
                            "phase": "prompt_initial",
                            "diff": {
                                "kind": "prompt_initial",
                                "actual": probe_res["prompt"]["initial"],
                                "expected": action["expect_initial"],
                            },
                        }
            else:
                raise SetupError(f"{case_name}: unknown action kind {kind}")

        driver_res = None if tmux_only else run_driver(model_exe, driver_lines, log_fixes=True)

        if driver_res is not None and driver_res["closed"]:
            left_mode = wait_until(lambda: not env.pane_in_mode(target_pane)[0], timeout=2.0)
            if not left_mode:
                return {
                    "name": case_name,
                    "status": "mismatch",
                    "phase": "close",
                    "diff": {"kind": "expected_closed", "tmux_in_mode": True},
                }
        else:
            time.sleep(0.06)
            in_mode, _ = env.pane_in_mode(target_pane)
            if not tmux_only and not in_mode:
                return {
                    "name": case_name,
                    "status": "mismatch",
                    "phase": "open",
                    "diff": {"kind": "expected_open", "tmux_in_mode": False},
                }
            if not tmux_only and snapshot_count == 0:
                diff, fix_id, _ = wait_for_view_match(
                    env, pane_w, pane_h, driver_res["final_view"], recorded_fixes
                )
                if diff is not None:
                    return {
                        "name": case_name,
                        "status": "mismatch",
                        "phase": "final_view",
                        "diff": diff,
                    }
                if fix_id is not None and fix_id not in applied_fixes:
                    applied_fixes.append(fix_id)

        if not tmux_only and "expect_requests" in case:
            expected_reqs = case["expect_requests"]
            if driver_res["requests"] != expected_reqs:
                return {
                    "name": case_name,
                    "status": "mismatch",
                    "phase": "requests",
                    "diff": {
                        "kind": "requests",
                        "actual": driver_res["requests"],
                        "expected": expected_reqs,
                    },
                }

        if not tmux_only and case.get("check_option"):
            opt_name = case["check_option"]
            actual_opt = env.inner_cmd(["show-options", "-gv", opt_name], check=False).stdout.decode("utf-8", "replace").rstrip("\r\n")
            expected_opt = expected_results_from_driver(driver_res, case)
            if actual_opt != expected_opt:
                return {
                    "name": case_name,
                    "status": "mismatch",
                    "phase": "choice",
                    "diff": {
                        "kind": "choice",
                        "option": opt_name,
                        "actual": actual_opt,
                        "expected": expected_opt,
                    },
                }

        return {"name": case_name, "status": "ok", "recorded_fixes": applied_fixes}
    finally:
        env.close()


def expected_results_from_driver(driver_res, case):
    if "expected_option_value" in case:
        return case["expected_option_value"]
    out = []
    for cmd in driver_res["commands"]:
        marker = "@results '"
        if marker in cmd:
            part = cmd.split(marker, 1)[1]
            if part.endswith("'"):
                part = part[:-1]
            part = part.replace("'\\''", "'")
            out.append(part)
        else:
            marker2 = "@result '"
            if marker2 in cmd:
                part = cmd.split(marker2, 1)[1]
                if part.endswith("'"):
                    part = part[:-1]
                part = part.replace("'\\''", "'")
                return part
    return "".join(out)


def random_tree_shapes(height):
    wide = (
        "wide",
        "alpha",
        "alpha:0.0",
        [
            ["new-session", "-d", "-s", "alpha", "-n", "zed", "-x", "80", "-y", str(height), "sleep 300"],
            ["set-option", "-s", "escape-time", "10"],
            ["set-option", "-g", "prefix", "None"],
            ["set-option", "-g", "mouse", "on"],
            ["new-window", "-t", "alpha", "-n", "ant", "sleep 300"],
            ["split-window", "-t", "alpha:1", "sleep 300"],
            ["new-window", "-t", "alpha", "-n", "mid", "sleep 300"],
            ["new-session", "-d", "-s", "gamma", "-n", "gwin", "-x", "80", "-y", str(height), "sleep 300"],
            ["new-window", "-t", "gamma", "-n", "gwin2", "sleep 300"],
            ["new-session", "-d", "-s", "beta", "-n", "bwin", "-x", "80", "-y", str(height), "sleep 300"],
            ["split-window", "-t", "beta:0", "sleep 300"],
            ["select-window", "-t", "alpha:0"],
        ],
    )
    tall = (
        "tall",
        "s0",
        "s0:0.0",
        [
            ["new-session", "-d", "-s", "s0", "-n", "w0", "-x", "80", "-y", str(height), "sleep 300"],
            ["set-option", "-s", "escape-time", "10"],
            ["set-option", "-g", "prefix", "None"],
            ["set-option", "-g", "mouse", "on"],
            ["new-window", "-t", "s0", "-n", "w1", "sleep 300"],
            ["new-window", "-t", "s0", "-n", "w2", "sleep 300"],
            ["split-window", "-h", "-t", "s0:2", "sleep 300"],
            ["split-window", "-h", "-t", "s0:2", "sleep 300"],
            ["split-window", "-h", "-t", "s0:2", "sleep 300"],
            ["new-window", "-t", "s0", "-n", "w3", "sleep 300"],
            ["new-window", "-t", "s0", "-n", "w4", "sleep 300"],
            ["new-session", "-d", "-s", "s1", "-n", "solo", "-x", "80", "-y", str(height), "sleep 300"],
            ["new-session", "-d", "-s", "s'2", "-n", "qa", "-x", "80", "-y", str(height), "sleep 300"],
            ["new-window", "-t", "s'2", "-n", "qb", "sleep 300"],
            ["new-session", "-d", "-s", "s3", "-n", "k0", "-x", "80", "-y", str(height), "sleep 300"],
            ["new-window", "-t", "s3", "-n", "k1", "sleep 300"],
            ["new-window", "-t", "s3", "-n", "k2", "sleep 300"],
            ["new-window", "-t", "s3", "-n", "k3", "sleep 300"],
            ["new-session", "-d", "-s", "s4", "-n", "p0", "-x", "80", "-y", str(height), "sleep 300"],
            ["split-window", "-h", "-t", "s4:0", "sleep 300"],
            ["split-window", "-h", "-t", "s4:0", "sleep 300"],
            ["select-window", "-t", "s0:0"],
        ],
    )
    return [wide, tall]


def random_mouse_nav_steps(rng, pane_w, pane_h, preview_mode, last_click_btn):
    out = []
    choice = rng.choice(("wheel", "row_click", "mod_click", "menu_row", "menu_preview"))
    if choice == "menu_preview" and (pane_h < 20 or preview_mode == "off"):
        choice = "menu_row"
    x = rng.randint(2, max(2, pane_w - 3))
    list_max = pane_h - 1 if preview_mode == "off" else max(0, min(5, pane_h // 2 - 1))
    if choice == "wheel":
        act = rng.choice(("wheel-up", "wheel-down"))
        y = rng.randint(0, pane_h - 1)
        out.append({"kind": "mouse", "action": act, "x": x, "y": y})
    elif choice == "row_click":
        if last_click_btn == 1:
            out.append({"kind": "wait", "ms": 400})
        y = rng.randint(0, list_max)
        out.append({"kind": "mouse", "action": "down", "button": 1, "x": x, "y": y})
        out.append({"kind": "mouse", "action": "up", "button": 1, "x": x, "y": y})
        last_click_btn = 1
    elif choice == "mod_click":
        mod = rng.choice(("ctrl", "meta", "shift"))
        y = rng.randint(0, pane_h - 1)
        out.append({"kind": "mouse", "action": "down", "button": 1, "x": x, "y": y, "modifiers": mod})
        out.append({"kind": "mouse", "action": "up", "button": 1, "x": x, "y": y, "modifiers": mod})
    elif choice == "menu_row":
        if last_click_btn == 3:
            out.append({"kind": "wait", "ms": 400})
        y = rng.randint(0, min(3, list_max))
        out.append({"kind": "mouse", "action": "down", "button": 3, "x": x, "y": y})
        finish = rng.choice(("t", "T", "Right", "Escape", "release"))
        if finish == "release":
            out.append({"kind": "mouse", "action": "up", "button": 3, "x": x, "y": y})
        else:
            out.append({"kind": "key", "key": finish})
        last_click_btn = 3
    else:
        if last_click_btn == 3:
            out.append({"kind": "wait", "ms": 400})
        y = pane_h - 3
        out.append({"kind": "mouse", "action": "down", "button": 3, "x": x, "y": y})
        finish = rng.choice(("<", ">", "Escape"))
        out.append({"kind": "key", "key": finish})
        last_click_btn = 3
    return out, last_click_btn


def random_mouse_end_steps(rng, pane_w, pane_h, preview_mode, info_view, last_click_btn):
    choices = ["double_click", "menu_open"]
    if pane_h >= 20 and preview_mode != "off" and not info_view:
        choices.append("preview_click")
    if pane_h >= 16:
        choices.append("menu_mouse_pick")
    pick = rng.choice(choices)
    list_max = pane_h - 1 if preview_mode == "off" else max(0, min(3, pane_h // 2 - 1))
    if pick == "double_click":
        out = []
        if last_click_btn == 1:
            out.append({"kind": "wait", "ms": 400})
        x = rng.randint(2, max(2, pane_w - 3))
        y = rng.randint(0, list_max)
        out.extend([
            {"kind": "mouse", "action": "down", "button": 1, "x": x, "y": y},
            {"kind": "mouse", "action": "up", "button": 1, "x": x, "y": y},
            {"kind": "mouse", "action": "down", "button": 1, "x": x, "y": y},
            {"kind": "mouse", "action": "up", "button": 1, "x": x, "y": y},
            {"kind": "wait", "ms": 450},
        ])
        return out
    if pick == "preview_click":
        out = []
        if last_click_btn == 1:
            out.append({"kind": "wait", "ms": 400})
        x = rng.choice((2, 12, 36, 60, 77))
        y = pane_h - 3
        out.extend([
            {"kind": "mouse", "action": "down", "button": 1, "x": x, "y": y},
            {"kind": "mouse", "action": "up", "button": 1, "x": x, "y": y},
        ])
        return out
    if pick == "menu_mouse_pick":
        out = []
        if last_click_btn == 3:
            out.append({"kind": "wait", "ms": 400})
        target_y = rng.choice((6, 8))
        out.extend([
            {"kind": "mouse", "action": "down", "button": 3, "x": 10, "y": 1},
            {"kind": "mouse", "action": "drag", "button": 3, "x": 10, "y": target_y},
            {"kind": "mouse", "action": "up", "button": 3, "x": 10, "y": target_y},
        ])
        return out
    out = []
    if last_click_btn == 3:
        out.append({"kind": "wait", "ms": 400})
    x = rng.randint(4, max(4, pane_w - 5))
    if pane_h >= 20 and preview_mode != "off" and rng.random() < 0.4:
        y = pane_h - 3
    else:
        y = rng.randint(0, list_max)
    out.append({"kind": "mouse", "action": "down", "button": 3, "x": x, "y": y})
    return out


def close_random_mode(env, target_pane):
    if not env.pane_in_mode(target_pane)[0]:
        return
    env.send_key("q")
    if wait_until(lambda: not env.pane_in_mode(target_pane)[0], timeout=1.5):
        return
    env.send_key("Escape")
    time.sleep(env.escape_delay_s())
    if wait_until(lambda: not env.pane_in_mode(target_pane)[0], timeout=0.5):
        return
    env.send_key("q")
    wait_until(lambda: not env.pane_in_mode(target_pane)[0], timeout=1.5)


def send_random_engine_step(env, step, driver_lines, clock):
    kind = step["kind"]
    if kind == "key":
        sync_engine_clock(clock, driver_lines)
        env.send_key(step["key"])
        driver_lines.append(f"key\t{step['key']}")
        if step["key"] == "Escape":
            time.sleep(env.escape_delay_s())
            sync_engine_clock(clock, driver_lines)
    elif kind == "mouse":
        sync_engine_clock(clock, driver_lines)
        env.send_mouse(step)
        driver_lines.append(format_driver_mouse_line(step))
        time.sleep(0.01)
    elif kind == "wait":
        ms = int(step["ms"])
        time.sleep(ms / 1000.0)
        sync_engine_clock(clock, driver_lines)


def run_random_sequences(tmux_bin, model_exe, tmux_only, count, seed, recorded_fixes, engine_mode=False):
    rng = random.Random(seed)
    mismatches = []
    rand_fixes = []
    passed = 0
    screen_heights = (24, 13, 8)
    nav_keys = [
        "Up", "Down", "j", "k", "C-p", "C-n",
        "PPage", "NPage", "C-b", "C-f", "g", "G", "Home", "End",
        "Left", "Right", "h", "l", "-", "+", "M--", "M-+",
        "t", "T", "C-t", "O", "r", "v", "<", ">", "i", "H",
    ]
    end_keys = [
        "Enter", "Enter", "q", "Escape", "0", "1", "2", "9",
        "v", ">", "<", "Down", "O",
    ]
    scopes = [
        ("tree-panes", []),
        ("tree-windows", ["-w"]),
        ("tree-sessions", ["-s"]),
    ]
    template = "set-option -g @result '%%'"

    buckets = [
        (shape_idx, height)
        for height in screen_heights
        for shape_idx in (0, 1)
    ]
    base_n, extra_n = divmod(count, len(buckets))
    seq_idx = 0

    for bucket_idx, (shape_idx, height) in enumerate(buckets):
        bucket_count = base_n + (1 if bucket_idx < extra_n else 0)
        if bucket_count == 0:
            continue
        shape_name, attach_session, target_pane, setup = random_tree_shapes(height)[shape_idx]
        env = NestedTmux(tmux_bin, f"rand-{seed}-{shape_name}-{height}")
        try:
            env.start_inner(setup)
            env.attach_outer(attach_session, 80, height)
            pane_w, pane_h = env.pane_size(target_pane)
            eng_boot = (
                query_engine_bootstrap(env, attach_session, 80, height, target_pane)
                if engine_mode
                else None
            )

            prev_had_click = False
            for _ in range(bucket_count):
                chooser, base_flags = rng.choice(scopes)
                flags = list(base_flags)
                if rng.random() < 0.25:
                    flags.append("-r")
                if rng.random() < 0.25:
                    flags.append("-N")
                seq_len = rng.randint(4, 14)
                preview_mode = "off" if "-N" in flags else "normal"
                info_view = False
                last_click_btn = None
                steps = []
                crate_keys = []
                for _ in range(seq_len):
                    if rng.random() < 0.22:
                        m_steps, last_click_btn = random_mouse_nav_steps(
                            rng, pane_w, pane_h, preview_mode, last_click_btn
                        )
                        steps.extend(m_steps)
                    else:
                        k = rng.choice(nav_keys)
                        if k == "v":
                            preview_mode = {"normal": "off", "off": "big", "big": "normal"}[preview_mode]
                        elif k == "i":
                            info_view = not info_view
                        steps.append({"kind": "key", "key": k})
                        crate_keys.append(k)
                if rng.random() < 0.30:
                    end_steps = random_mouse_end_steps(
                        rng, pane_w, pane_h, preview_mode, info_view, last_click_btn
                    )
                    crate_end_keys = []
                else:
                    end_key = rng.choice(end_keys)
                    end_steps = [{"kind": "key", "key": end_key}]
                    crate_end_keys = [end_key]

                seq_has_click = any(
                    s["kind"] == "mouse" and s["action"] == "down"
                    for s in (*steps, *end_steps)
                )
                if engine_mode and prev_had_click and seq_has_click:
                    time.sleep(0.38)
                prev_had_click = seq_has_click

                env.inner_cmd(["set-option", "-gu", "@result"], check=False)
                open_cmd = ["choose-tree", "-t", target_pane, *flags, template]
                env.inner_cmd(open_cmd)
                if not wait_until(lambda: env.pane_in_mode(target_pane)[0], timeout=3.0):
                    raise SetupError(f"random[{seq_idx}]: failed to enter choose-tree")

                if engine_mode:
                    host, cwd, now_ms, clients, pane_facts, target_pid = eng_boot
                    driver_lines = build_engine_header(
                        host, cwd, now_ms, setup, clients, pane_facts, target_pid, open_cmd
                    )
                    driver_lines.append(f"check_option\t{hex_bytes('@result')}")
                    driver_lines.append(f"set_now\t{int(time.time() * 1000)}")
                    clock = [time.monotonic()]
                    for step in steps:
                        send_random_engine_step(env, step, driver_lines, clock)
                    if not any(s["kind"] == "mouse" for s in end_steps):
                        act_s = env.inner_cmd(
                            ["display-message", "-t", target_pane, "-p", "#{session_activity}"],
                            check=False,
                        ).stdout.decode("utf-8", "replace").strip()
                        if act_s.isdigit():
                            driver_lines.append(f"set_now\t{int(act_s) * 1000}")
                    for step in end_steps:
                        send_random_engine_step(env, step, driver_lines, clock)
                    time.sleep(0.03)
                    sync_engine_clock(clock, driver_lines)
                    driver_res = None if tmux_only else run_driver(
                        model_exe, driver_lines, log_fixes=True, engine_mode=True
                    )
                else:
                    items, mark = query_tree_items(env, target_pane, WINDOW_TREE_DEFAULT_FORMAT, None)
                    fcfg = extract_flag_config({"flags": flags})
                    driver_lines = [
                        f"chooser\t{chooser}",
                        f"size\t{pane_w}\t{pane_h}",
                        f"preview\t{fcfg['preview']}",
                        f"view\t{fcfg['view']}",
                        "keys_mode\tdefault",
                        "auto_accept\t0",
                        f"command\t{hex_bytes(template)}",
                    ]
                    if fcfg["reversed"]:
                        driver_lines.append("sort\tnone\treversed")
                    if mark is not None:
                        driver_lines.append(mark)
                    driver_lines.extend(items)
                    for k in crate_keys:
                        driver_lines.append(f"key\t{k}")
                    for k in crate_end_keys:
                        driver_lines.append(f"key\t{k}")

                    driver_res = None if tmux_only else run_driver(model_exe, driver_lines, log_fixes=True)

                    for k in crate_keys:
                        env.send_key(k)
                    for k in crate_end_keys:
                        env.send_key(k)

                if not tmux_only:
                    if driver_res["closed"]:
                        if not wait_until(lambda: not env.pane_in_mode(target_pane)[0], timeout=2.0):
                            mismatches.append({
                                "name": f"random-{seq_idx}",
                                "shape": shape_name,
                                "height": height,
                                "chooser": chooser,
                                "flags": flags,
                                "steps": steps,
                                "end_steps": end_steps,
                                "phase": "close",
                                "diff": {"kind": "expected_closed"},
                            })
                            close_random_mode(env, target_pane)
                            seq_idx += 1
                            continue
                        actual_choice = env.inner_cmd(["show-options", "-gv", "@result"], check=False).stdout.decode("utf-8", "replace").rstrip("\r\n")
                        if engine_mode:
                            expected_choice = driver_res["options"].get("@result", "")
                        else:
                            expected_choice = driver_res["chosen"][0] if driver_res["chosen"] is not None else ""
                        if actual_choice != expected_choice:
                            choice_fixes = (
                                active_preview_mouse_choice_fixes(
                                    driver_res, recorded_fixes, actual_choice, expected_choice
                                )
                                if engine_mode
                                else []
                            )
                            if choice_fixes:
                                for fid in choice_fixes:
                                    rand_fixes.append({"name": f"random-{seq_idx}", "id": fid})
                            else:
                                mismatches.append({
                                    "name": f"random-{seq_idx}",
                                    "shape": shape_name,
                                    "height": height,
                                    "chooser": chooser,
                                    "flags": flags,
                                    "steps": steps,
                                    "end_steps": end_steps,
                                    "phase": "choice",
                                    "diff": {
                                        "kind": "choice",
                                        "actual": actual_choice,
                                        "expected": expected_choice,
                                    },
                                })
                                seq_idx += 1
                                continue
                    else:
                        diff, fix_id, _ = wait_for_view_match(
                            env,
                            pane_w,
                            pane_h,
                            driver_res["final_view"],
                            recorded_fixes,
                            timeout=0.8,
                            engine_mode=engine_mode,
                            step_fixes=driver_res.get("step_fixes"),
                        )
                        in_mode, _ = env.pane_in_mode(target_pane)
                        if not in_mode:
                            if engine_mode and has_preview_mouse_stale_fix(driver_res, recorded_fixes):
                                rand_fixes.append({
                                    "name": f"random-{seq_idx}",
                                    "id": PREVIEW_MOUSE_STALE_FIX,
                                })
                                passed += 1
                                seq_idx += 1
                                continue
                            mismatches.append({
                                "name": f"random-{seq_idx}",
                                "shape": shape_name,
                                "height": height,
                                "chooser": chooser,
                                "flags": flags,
                                "steps": steps,
                                "end_steps": end_steps,
                                "phase": "open",
                                "diff": {"kind": "expected_open"},
                            })
                            seq_idx += 1
                            continue
                        if diff is not None:
                            mismatches.append({
                                "name": f"random-{seq_idx}",
                                "shape": shape_name,
                                "height": height,
                                "chooser": chooser,
                                "flags": flags,
                                "steps": steps,
                                "end_steps": end_steps,
                                "phase": "final_view",
                                "diff": diff,
                            })
                            close_random_mode(env, target_pane)
                            seq_idx += 1
                            continue
                        if fix_id is not None:
                            rand_fixes.append({"name": f"random-{seq_idx}", "id": fix_id})
                        close_random_mode(env, target_pane)
                else:
                    wait_until(lambda: not env.pane_in_mode(target_pane)[0], timeout=1.0)
                    close_random_mode(env, target_pane)
                passed += 1
                seq_idx += 1
        finally:
            env.close()
    return passed, mismatches, rand_fixes


def import_reference_checker():
    compat_dir = (Path.cwd() / "compat").resolve()
    if compat_dir.is_dir():
        compat_str = str(compat_dir)
        if compat_str not in sys.path:
            sys.path.insert(0, compat_str)
        import reference
        return reference.check_reference
    return lambda tmux_path: (tmux_path, {"tmux": tmux_path})


def load_cases(cases_dir):
    path = Path(cases_dir)
    if not path.is_dir():
        raise SetupError(f"cases directory not found: {cases_dir}")
    files = sorted(p for p in path.iterdir() if p.is_file() and p.suffix == ".json")
    if not files:
        raise SetupError(f"no .json case files in {cases_dir}")
    out = []
    for f in files:
        try:
            data = json.loads(f.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            raise SetupError(f"cannot load {f}: {exc}") from exc
        out.append((f.name, data))
    return out


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--tmux", required=True)
    parser.add_argument("--model", default=None)
    parser.add_argument("--cases", default=None)
    parser.add_argument("--random", type=int, default=0)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--out", required=True)
    parser.add_argument("--tmux-only", action="store_true")
    parser.add_argument("--engine", action="store_true")
    args = parser.parse_args()

    if not args.tmux_only and not args.model:
        parser.error("--model is required unless --tmux-only is set")
    if not args.cases and args.random <= 0:
        parser.error("at least one of --cases or --random must be provided")

    try:
        if not args.tmux_only and not Path(args.model).is_file():
            raise SetupError(f"model executable not found: {args.model}")
        check_reference = import_reference_checker()
        try:
            tmux_bin, ref_info = check_reference(args.tmux)
        except SystemExit as exc:
            raise SetupError(str(exc)) from exc
        except (OSError, subprocess.SubprocessError) as exc:
            raise SetupError(f"tmux reference check failed: {exc}") from exc

        recorded_fix_ids = load_recorded_fixes()
        out_dir = Path(args.out)
        out_dir.mkdir(parents=True, exist_ok=True)

        case_passed = 0
        case_skipped = 0
        case_mismatches = []
        case_fixes = []
        if args.cases:
            for name, case in load_cases(args.cases):
                if not args.engine and not args.tmux_only and case_needs_engine(case):
                    case_skipped += 1
                    continue
                if args.engine:
                    rec = execute_case_engine(
                        tmux_bin, args.model, args.tmux_only, name, case, recorded_fix_ids
                    )
                else:
                    rec = execute_case(
                        tmux_bin, args.model, args.tmux_only, name, case, recorded_fix_ids
                    )
                if rec["status"] == "ok":
                    case_passed += 1
                    for fix_id in rec.get("recorded_fixes", []):
                        case_fixes.append({"name": name, "id": fix_id})
                else:
                    case_mismatches.append(rec)

        rand_passed = 0
        rand_mismatches = []
        rand_fixes = []
        if args.random > 0:
            rand_passed, rand_mismatches, rand_fixes = run_random_sequences(
                tmux_bin,
                args.model,
                args.tmux_only,
                args.random,
                args.seed,
                recorded_fix_ids,
                engine_mode=args.engine,
            )

        all_mismatches = case_mismatches + rand_mismatches
        all_fixes = case_fixes + rand_fixes
        fix_counts = {}
        for item in all_fixes:
            fix_counts[item["id"]] = fix_counts.get(item["id"], 0) + 1
        payload = {
            "mode": "tree",
            "tmux_only": args.tmux_only,
            **ref_info,
            "cases_dir": args.cases,
            "cases_passed": case_passed,
            "cases_skipped": case_skipped,
            "cases_mismatched": len(case_mismatches),
            "random_requested": args.random,
            "random_seed": args.seed,
            "random_passed": rand_passed,
            "random_mismatched": len(rand_mismatches),
            "recorded_fixes_count": len(all_fixes),
            "recorded_fixes_by_id": fix_counts,
            "recorded_fixes": all_fixes,
            "mismatched": len(all_mismatches),
            "mismatches": all_mismatches,
        }
        (out_dir / "tree.json").write_text(
            json.dumps(payload, indent=1, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )
        fix_summary = ""
        if all_fixes:
            parts = [f"{fid}={cnt}" for fid, cnt in sorted(fix_counts.items())]
            fix_summary = f", {len(all_fixes)} recorded fixes ({', '.join(parts)})"
        else:
            fix_summary = ", 0 recorded fixes"
        print(
            f"tree: {case_passed} cases ok, {len(case_mismatches)} cases mismatched, "
            f"{case_skipped} cases skipped, "
            f"{rand_passed}/{args.random} random ok (seed {args.seed}), "
            f"{len(rand_mismatches)} random mismatched{fix_summary}"
        )
        return 1 if all_mismatches else 0
    except SetupError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
