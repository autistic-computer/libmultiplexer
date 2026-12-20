#!/usr/bin/env python3
import argparse
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys
import time
import unicodedata
import uuid


class SetupError(Exception):
    pass


ACS_TO_UTF8 = {
    "+": "\u2192",
    ",": "\u2190",
    "-": "\u2191",
    ".": "\u2193",
    "j": "\u2518",
    "k": "\u2510",
    "l": "\u250c",
    "m": "\u2514",
    "n": "\u253c",
    "q": "\u2500",
    "t": "\u251c",
    "u": "\u2524",
    "v": "\u2534",
    "w": "\u252c",
    "x": "\u2502",
    "~": "\u00b7",
}

SINGLE_GLYPHS = {
    "x": "\u2502",
    "q": "\u2500",
    "l": "\u250c",
    "k": "\u2510",
    "m": "\u2514",
    "j": "\u2518",
    "w": "\u252c",
    "v": "\u2534",
    "t": "\u251c",
    "u": "\u2524",
    "n": "\u253c",
    "~": "\u00b7",
}

DOUBLE_GLYPHS = {
    "x": "\u2551",
    "q": "\u2550",
    "l": "\u2554",
    "k": "\u2557",
    "m": "\u255a",
    "j": "\u255d",
    "w": "\u2566",
    "v": "\u2569",
    "t": "\u2560",
    "u": "\u2563",
    "n": "\u256c",
    "~": "\u00b7",
}

HEAVY_GLYPHS = {
    "x": "\u2503",
    "q": "\u2501",
    "l": "\u250f",
    "k": "\u2513",
    "m": "\u2517",
    "j": "\u251b",
    "w": "\u2533",
    "v": "\u253b",
    "t": "\u2523",
    "u": "\u252b",
    "n": "\u254b",
    "~": "\u00b7",
}

SIMPLE_GLYPHS = {
    "x": "|",
    "q": "-",
    "l": "+",
    "k": "+",
    "m": "+",
    "j": "+",
    "w": "+",
    "v": "+",
    "t": "+",
    "u": "+",
    "n": "+",
    "~": ".",
}

ROUNDED_GLYPHS = {
    "x": "\u2502",
    "q": "\u2500",
    "l": "\u256d",
    "k": "\u256e",
    "m": "\u2570",
    "j": "\u256f",
    "w": "\u252c",
    "v": "\u2534",
    "t": "\u251c",
    "u": "\u2524",
    "n": "\u253c",
    "~": "\u00b7",
}

BLINES_CHAR_TO_NAME = {
    "s": "single",
    "d": "double",
    "h": "heavy",
    "p": "simple",
    "n": "number",
    "_": "spaces",
    "0": "none",
}

ARROW_GLYPHS = {
    "<": "\u2190",
    ">": "\u2192",
    "^": "\u2191",
    "V": "\u2193",
}

BORDER_CODE_NAMES = {
    "x": "TopBottom",
    "q": "LeftRight",
    "l": "TopLeft",
    "k": "TopRight",
    "m": "BottomLeft",
    "j": "BottomRight",
    "w": "TopJoin",
    "v": "BottomJoin",
    "t": "LeftJoin",
    "u": "RightJoin",
    "n": "Join",
}

BASIC_COLOURS = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
]

BRIGHT_COLOURS = [
    "brightblack",
    "brightred",
    "brightgreen",
    "brightyellow",
    "brightblue",
    "brightmagenta",
    "brightcyan",
    "brightwhite",
]

US_COLOUR_MAP = {
    **{name: f"colour{idx}" for idx, name in enumerate(BASIC_COLOURS)},
    **{name: f"colour{idx + 8}" for idx, name in enumerate(BRIGHT_COLOURS)},
}

STYLE_ATTR_BITS = {
    "bold": 0x0001,
    "bright": 0x0001,
    "dim": 0x0002,
    "underscore": 0x0004,
    "blink": 0x0008,
    "reverse": 0x0010,
    "hidden": 0x0020,
    "italics": 0x0040,
    "acs": 0x0080,
    "strikethrough": 0x0100,
    "double-underscore": 0x0200,
    "curly-underscore": 0x0400,
    "dotted-underscore": 0x0800,
    "dashed-underscore": 0x1000,
    "overline": 0x2000,
}

EMPTY_CELL = (" ", "default", "default", "default", 0, None)
DEFAULT_FILL_CHARACTER = "#{?is_inside,#[bg=themedarkgrey] ,#[fg=themelightgrey]#[acs]~}"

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


def normalize_us_colour(colour):
    return US_COLOUR_MAP.get(colour, colour)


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


def parse_case_file(path):
    width = 80
    height = 24
    engine_only = False
    steps = []
    expect_ranges = []
    expect_pane_ranges = []
    expect_owners = []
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
            continue
        if line == "engine-only: true":
            engine_only = True
            continue
        if line.startswith("key:"):
            parts = line[len("key:"):].split()
            if len(parts) != 1:
                raise SetupError(f"{path}:{lineno}: expected 'key: KEY'")
            steps.append({"type": "key", "key": parts[0]})
            continue
        if line.startswith("mouse:"):
            rest = line[len("mouse:"):].strip()
            steps.append(parse_mouse_directive(rest, path, lineno))
            continue
        if line.startswith("expect-range:"):
            parts = line[len("expect-range:"):].split()
            if len(parts) != 4:
                raise SetupError(
                    f"{path}:{lineno}: expected 'expect-range: LINE START END TARGET'"
                )
            try:
                expect_ranges.append(
                    (int(parts[0]), int(parts[1]), int(parts[2]), parts[3])
                )
            except ValueError as exc:
                raise SetupError(f"{path}:{lineno}: invalid expect-range") from exc
            continue
        if line.startswith("expect-pane-range:"):
            parts = line[len("expect-pane-range:"):].split()
            if len(parts) != 4:
                raise SetupError(
                    f"{path}:{lineno}: expected 'expect-pane-range: PANE_INDEX START END TARGET'"
                )
            try:
                expect_pane_ranges.append(
                    (int(parts[0]), int(parts[1]), int(parts[2]), parts[3])
                )
            except ValueError as exc:
                raise SetupError(f"{path}:{lineno}: invalid expect-pane-range") from exc
            continue
        if line.startswith("expect-owner:"):
            parts = line[len("expect-owner:"):].split()
            if len(parts) != 3:
                raise SetupError(
                    f"{path}:{lineno}: expected 'expect-owner: ROW COL OWNER'"
                )
            try:
                expect_owners.append((int(parts[0]), int(parts[1]), parts[2]))
            except ValueError as exc:
                raise SetupError(f"{path}:{lineno}: invalid expect-owner") from exc
            continue
        try:
            toks = shlex.split(line)
        except ValueError as exc:
            raise SetupError(f"{path}:{lineno}: invalid quoting: {exc}") from exc
        if toks:
            steps.append({"type": "cmd", "argv": toks})
    return {
        "name": path.name,
        "width": width,
        "height": height,
        "engine_only": engine_only,
        "steps": steps,
        "expect_ranges": expect_ranges,
        "expect_pane_ranges": expect_pane_ranges,
        "expect_owners": expect_owners,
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
        raise SetupError(f"failed to import reference from {compat_dir}: {exc}") from exc
    return reference.check_reference


def char_display_width(ch):
    code = ord(ch)
    if code < 0x20 or code == 0x7F:
        return 0
    if ch in ("\u2066", "\u2069"):
        return 0
    cat = unicodedata.category(ch)
    if cat in ("Mn", "Me", "Cf"):
        return 0
    eaw = unicodedata.east_asian_width(ch)
    if eaw in ("W", "F"):
        return 2
    return 1


def apply_sgr_params(raw, state):
    if raw == "":
        state["fg"] = "default"
        state["bg"] = "default"
        state["us"] = "default"
        state["attrs"] &= 0x0080
        return
    tokens = raw.split(";")
    idx = 0
    while idx < len(tokens):
        tok = tokens[idx]
        idx += 1
        if tok == "":
            tok = "0"
        if ":" in tok:
            sub = tok.split(":")
            head = sub[0]
            if head == "4" and len(sub) >= 2:
                state["attrs"] &= ~0x1E04
                sub_code = sub[1]
                if sub_code == "1":
                    state["attrs"] |= 0x0004
                elif sub_code == "2":
                    state["attrs"] |= 0x0200
                elif sub_code == "3":
                    state["attrs"] |= 0x0400
                elif sub_code == "4":
                    state["attrs"] |= 0x0800
                elif sub_code == "5":
                    state["attrs"] |= 0x1000
                continue
            if head == "5" and len(sub) >= 2 and sub[1] == "3":
                state["attrs"] |= 0x2000
                continue
            if head in ("38", "48", "58") and len(sub) >= 3:
                key = {"38": "fg", "48": "bg", "58": "us"}[head]
                if sub[1] == "5":
                    state[key] = f"colour{int(sub[2])}"
                elif sub[1] == "2":
                    rgb_parts = sub[2:] if len(sub) == 5 else sub[3:]
                    if len(rgb_parts) >= 3:
                        r, g, b = int(rgb_parts[0]), int(rgb_parts[1]), int(rgb_parts[2])
                        state[key] = f"#{r:02x}{g:02x}{b:02x}"
                continue
            continue
        try:
            code = int(tok)
        except ValueError:
            continue
        if code == 0:
            state["fg"] = "default"
            state["bg"] = "default"
            state["us"] = "default"
            state["attrs"] &= 0x0080
        elif code == 1:
            state["attrs"] |= 0x0001
        elif code == 2:
            state["attrs"] |= 0x0002
        elif code == 3:
            state["attrs"] |= 0x0040
        elif code == 4:
            state["attrs"] = (state["attrs"] & ~0x1E04) | 0x0004
        elif code == 5:
            state["attrs"] |= 0x0008
        elif code == 7:
            state["attrs"] |= 0x0010
        elif code == 8:
            state["attrs"] |= 0x0020
        elif code == 9:
            state["attrs"] |= 0x0100
        elif code == 22:
            state["attrs"] &= ~0x0003
        elif code == 23:
            state["attrs"] &= ~0x0040
        elif code == 24:
            state["attrs"] &= ~0x1E04
        elif code == 25:
            state["attrs"] &= ~0x0008
        elif code == 27:
            state["attrs"] &= ~0x0010
        elif code == 28:
            state["attrs"] &= ~0x0020
        elif code == 29:
            state["attrs"] &= ~0x0100
        elif code == 53:
            state["attrs"] |= 0x2000
        elif code == 55:
            state["attrs"] &= ~0x2000
        elif 30 <= code <= 37:
            state["fg"] = BASIC_COLOURS[code - 30]
        elif code == 39:
            state["fg"] = "default"
        elif 90 <= code <= 97:
            state["fg"] = BRIGHT_COLOURS[code - 90]
        elif 40 <= code <= 47:
            state["bg"] = BASIC_COLOURS[code - 40]
        elif code == 49:
            state["bg"] = "default"
        elif 100 <= code <= 107:
            state["bg"] = BRIGHT_COLOURS[code - 100]
        elif code == 59:
            state["us"] = "default"
        elif code in (38, 48, 58):
            key = {38: "fg", 48: "bg", 58: "us"}[code]
            if idx < len(tokens):
                mode = tokens[idx]
                idx += 1
                if mode == "5" and idx < len(tokens):
                    state[key] = f"colour{int(tokens[idx])}"
                    idx += 1
                elif mode == "2" and idx + 2 < len(tokens):
                    r = int(tokens[idx])
                    g = int(tokens[idx + 1])
                    b = int(tokens[idx + 2])
                    idx += 3
                    state[key] = f"#{r:02x}{g:02x}{b:02x}"


def apply_osc_payload(payload, state):
    if not payload.startswith("8;"):
        return
    rest = payload[2:]
    if ";" not in rest:
        return
    _, uri = rest.split(";", 1)
    state["link"] = uri if uri else None


def parse_captured_line(line, width, state):
    cells = []
    i = 0
    n = len(line)
    while i < n:
        ch = line[i]
        if ch == "\x1b":
            if i + 1 < n and line[i + 1] == "[":
                j = i + 2
                while j < n and not ("@" <= line[j] <= "~"):
                    j += 1
                if j < n:
                    if line[j] == "m":
                        apply_sgr_params(line[i + 2 : j], state)
                    i = j + 1
                    continue
            elif i + 1 < n and line[i + 1] == "]":
                j = i + 2
                payload_end = j
                while j < n:
                    if line[j] == "\x07":
                        payload_end = j
                        j += 1
                        break
                    if line[j] == "\x1b" and j + 1 < n and line[j + 1] == "\\":
                        payload_end = j
                        j += 2
                        break
                    j += 1
                    payload_end = j
                apply_osc_payload(line[i + 2 : payload_end], state)
                i = j
                continue
            i += 1
            continue
        if ch == "\x0e":
            state["acs"] = True
            state["attrs"] |= 0x0080
            i += 1
            continue
        if ch == "\x0f":
            state["acs"] = False
            state["attrs"] &= ~0x0080
            i += 1
            continue
        if ch in ("\u2066", "\u2069"):
            i += 1
            continue
        out_ch = ACS_TO_UTF8.get(ch, ch) if state["acs"] else ch
        w = char_display_width(out_ch)
        if w == 0:
            if cells:
                if cells[-1][0] is not None:
                    prev = cells[-1]
                    cells[-1] = (prev[0] + out_ch, prev[1], prev[2], prev[3], prev[4], prev[5])
                    if out_ch == "\ufe0f":
                        cells.append((None, "default", prev[2], "default", 0, None))
                elif len(cells) >= 2 and cells[-2][0] is not None:
                    prev = cells[-2]
                    cells[-2] = (prev[0] + out_ch, prev[1], prev[2], prev[3], prev[4], prev[5])
            i += 1
            continue
        us = normalize_us_colour(state["us"])
        cells.append((out_ch, state["fg"], state["bg"], us, state["attrs"], state["link"]))
        if w == 2:
            cells.append((None, "default", state["bg"], "default", 0, None))
        i += 1
    state["link"] = None
    while len(cells) < width:
        cells.append(EMPTY_CELL)
    return cells[:width]


def parse_captured_screen(raw_text, width, height):
    lines = raw_text.splitlines()
    while len(lines) < height:
        lines.append("")
    state = {
        "fg": "default",
        "bg": "default",
        "us": "default",
        "attrs": 0,
        "acs": False,
        "link": None,
    }
    return [parse_captured_line(lines[y], width, state) for y in range(height)]


def parse_style_tuple(parts):
    return (
        parts[0],
        parts[1],
        normalize_us_colour(parts[2]),
        int(parts[3], 16),
    )


def parse_driver_output(raw_text):
    layout = {}
    view_rows = {}
    bstyle_rows = {}
    bowner_rows = {}
    bowner_idx_rows = {}
    blines_rows = {}
    bpane_rows = {}
    pane_statuses = {}
    pane_status_spans = {}
    pane_status_ranges = []
    status_rows = {}
    status_spans = {}
    status_ranges = []
    override = None
    override_spans = []
    menu = None
    menu_title_spans = []
    menu_rows = {}
    menu_row_spans = {}
    popup = None
    popup_title_spans = []
    display_panes = None
    display_pane_entries = []
    display_pane_format_spans = {}
    meta = {"panes": [], "panes_by_id": {}}

    for raw in raw_text.splitlines():
        line = raw.rstrip("\r\n")
        if not line:
            continue
        parts = line.split(" ")
        tag = parts[0]
        if tag == "META_CLIENT":
            meta["client_w"] = int(parts[1])
            meta["client_h"] = int(parts[2])
        elif tag == "META_OFFSET":
            meta["ox"] = int(parts[1])
            meta["oy"] = int(parts[2])
        elif tag == "META_BORDER_LINES":
            meta["border_lines"] = parts[1]
        elif tag == "META_BORDER_STYLE":
            meta["border_style_tuple"] = parse_style_tuple(parts[1:5])
        elif tag == "META_ACTIVE_BORDER_STYLE":
            meta["active_border_style_tuple"] = parse_style_tuple(parts[1:5])
        elif tag == "META_FILL_INSIDE":
            meta["fill_inside"] = (decode_hex(parts[1]), parse_style_tuple(parts[2:6]))
        elif tag == "META_FILL_OUTSIDE":
            meta["fill_outside"] = (decode_hex(parts[1]), parse_style_tuple(parts[2:6]))
        elif tag == "META_PANE":
            pane_rec = {"id": int(parts[1]), "index": int(parts[2])}
            if len(parts) >= 16:
                pane_rec["border_lines"] = parts[3]
                pane_rec["border_style_tuple"] = parse_style_tuple(parts[4:8])
                pane_rec["active_border_style_tuple"] = parse_style_tuple(parts[8:12])
                pane_rec["scrollbar_style_tuple"] = parse_style_tuple(parts[12:16])
            meta["panes"].append(pane_rec)
            meta["panes_by_id"][pane_rec["id"]] = pane_rec
        elif tag == "LAYOUT":
            for item in parts[1:]:
                k, v = item.split("=", 1)
                layout[k] = None if v == "-" else int(v)
        elif tag == "VIEW":
            view_rows[int(parts[1])] = parts[2] if len(parts) > 2 else ""
        elif tag == "BSTYLE":
            bstyle_rows[int(parts[1])] = parts[2] if len(parts) > 2 else ""
        elif tag == "BOWNER":
            bowner_rows[int(parts[1])] = parts[2] if len(parts) > 2 else ""
        elif tag == "BOWNER_IDX":
            bowner_idx_rows[int(parts[1])] = (
                parts[2].split(",") if len(parts) > 2 and parts[2] else []
            )
        elif tag == "BLINES":
            blines_rows[int(parts[1])] = parts[2] if len(parts) > 2 else ""
        elif tag == "BPANE":
            bpane_rows[int(parts[1])] = (
                parts[2].split(",") if len(parts) > 2 and parts[2] else []
            )
        elif tag == "PANE_STATUS":
            pane_id = int(parts[1])
            pane_statuses[pane_id] = {
                "row": int(parts[2]),
                "col": int(parts[3]),
                "width": int(parts[4]),
                "offset": int(parts[5]),
                "total_width": int(parts[6]),
                "active": parts[7] == "1",
                "underlay": parts[8] if len(parts) > 8 else "",
            }
        elif tag == "PANE_STATUS_SPAN":
            pane_id = int(parts[1])
            pane_status_spans.setdefault(pane_id, []).append(parse_span_parts(parts[2:]))
        elif tag == "PANE_STATUS_RANGE":
            pane_status_ranges.append(
                (int(parts[1]), int(parts[2]), int(parts[3]), parts[4])
            )
        elif tag == "STATUS_ROW":
            status_rows[int(parts[2])] = {
                "screen_row": int(parts[1]),
                "text": decode_hex(parts[3]),
            }
        elif tag == "STATUS_SPAN":
            line_idx = int(parts[1])
            status_spans.setdefault(line_idx, []).append(parse_span_parts(parts[2:]))
        elif tag == "STATUS_RANGE":
            status_ranges.append(
                (int(parts[1]), int(parts[2]), int(parts[3]), parts[4])
            )
        elif tag == "OVERRIDE":
            override = {
                "kind": parts[1],
                "row": int(parts[2]),
                "area_x": int(parts[3]),
                "area_width": int(parts[4]),
                "style": parse_style_tuple(parts[5:9]),
                "has_fill": int(parts[9]) if len(parts) > 9 else 1,
            }
        elif tag == "OVERRIDE_SPAN":
            override_spans.append(parse_span_parts(parts[2:]))
        elif tag == "MENU":
            menu = {
                "x": int(parts[1]),
                "y": int(parts[2]),
                "width": int(parts[3]),
                "height": int(parts[4]),
                "border_lines": parts[5],
                "selected": int(parts[7]) if parts[6] == "1" else None,
                "style": parse_style_tuple(parts[8:12]),
                "selected_style": parse_style_tuple(parts[12:16]),
                "border_style": parse_style_tuple(parts[16:20]),
            }
        elif tag == "MENU_TITLE_SPAN":
            menu_title_spans.append(parse_span_parts(parts[2:]))
        elif tag == "MENU_ROW":
            idx = int(parts[1])
            menu_rows[idx] = {
                "is_sep": parts[2] == "1",
                "is_disabled": parts[3] == "1",
                "is_selected": parts[4] == "1",
                "style": parse_style_tuple(parts[5:9]),
            }
        elif tag == "MENU_ROW_SPAN":
            idx = int(parts[1])
            menu_row_spans.setdefault(idx, []).append(parse_span_parts(parts[2:]))
        elif tag == "POPUP":
            popup = {
                "x": int(parts[1]),
                "y": int(parts[2]),
                "width": int(parts[3]),
                "height": int(parts[4]),
                "border_lines": parts[5],
                "style": parse_style_tuple(parts[6:10]),
                "border_style": parse_style_tuple(parts[10:14]),
            }
        elif tag == "POPUP_TITLE_SPAN":
            popup_title_spans.append(parse_span_parts(parts[2:]))
        elif tag == "DISPLAY_PANES":
            display_panes = {
                "pane": int(parts[1]),
                "source_window": int(parts[2]),
                "x": int(parts[3]),
                "y": int(parts[4]),
                "width": int(parts[5]),
                "height": int(parts[6]),
                "pane_count": int(parts[7]),
                "base_index": int(parts[8]),
                "border_style": parse_style_tuple(parts[9:13]),
                "colour": parts[13],
                "active_colour": parts[14],
            }
        elif tag == "DISPLAY_PANE_ENTRY":
            display_pane_entries.append({
                "pane": int(parts[1]),
                "number": int(parts[2]),
                "key": None if parts[3] == "-" else parts[3],
                "x": int(parts[4]),
                "y": int(parts[5]),
                "width": int(parts[6]),
                "height": int(parts[7]),
                "active": parts[8] == "1",
                "floating": parts[9] == "1",
                "colour": parts[10],
                "has_format": parts[11] == "1",
            })
        elif tag == "DISPLAY_PANE_FORMAT_SPAN":
            num = int(parts[1])
            display_pane_format_spans.setdefault(num, []).append(parse_span_parts(parts[2:]))

    return {
        "layout": layout,
        "view": view_rows,
        "bstyle": bstyle_rows,
        "bowner": bowner_rows,
        "bowner_idx": bowner_idx_rows,
        "blines": blines_rows,
        "bpane": bpane_rows,
        "pane_statuses": pane_statuses,
        "pane_status_spans": pane_status_spans,
        "pane_status_ranges": pane_status_ranges,
        "status_rows": status_rows,
        "status_spans": status_spans,
        "status_ranges": status_ranges,
        "override": override,
        "override_spans": override_spans,
        "menu": menu,
        "menu_title_spans": menu_title_spans,
        "menu_rows": menu_rows,
        "menu_row_spans": menu_row_spans,
        "popup": popup,
        "popup_title_spans": popup_title_spans,
        "display_panes": display_panes,
        "display_pane_entries": display_pane_entries,
        "display_pane_format_spans": display_pane_format_spans,
        "meta": meta,
    }


def parse_span_parts(parts):
    link_bytes = decode_hex(parts[8]) if len(parts) > 8 else b""
    return {
        "col": int(parts[0]),
        "width": int(parts[1]),
        "kind": parts[2],
        "fg": parts[3],
        "bg": parts[4],
        "us": normalize_us_colour(parts[5]),
        "attrs": int(parts[6], 16),
        "text": decode_hex(parts[7]),
        "link": link_bytes.decode("utf-8", "replace") if link_bytes else None,
    }


def decode_hex(raw):
    if raw == "-":
        return b""
    return bytes.fromhex(raw)


def encode_hex(data):
    if not data:
        return "-"
    return data.hex()


def measure_and_apply_spans(cells, spans, width, skip_background, owner_label, span_diffs):
    expected_col = 0
    for idx, span in enumerate(spans):
        start_col = span["col"]
        declared_w = span["width"]
        if start_col != expected_col or start_col + declared_w > width:
            span_diffs.append(
                {
                    "owner": owner_label,
                    "span_index": idx,
                    "expected_col": expected_col,
                    "actual_col": start_col,
                    "declared_width": declared_w,
                    "row_width": width,
                }
            )
        col = start_col
        text = span["text"].decode("utf-8", "replace")
        fg = span["fg"]
        bg = span["bg"]
        us = span["us"]
        attrs = span["attrs"]
        link = span["link"]
        write_cells = not (skip_background and span["kind"] == "B")
        last_width = 0
        for ch in text:
            w = char_display_width(ch)
            if w == 0:
                if write_cells and last_width > 0:
                    target = col - last_width
                    if 0 <= target < width and cells[target][0] is not None:
                        prev = cells[target]
                        cells[target] = (prev[0] + ch, prev[1], prev[2], prev[3], prev[4], prev[5])
                if ch == "\ufe0f" and last_width == 1:
                    if write_cells and col < width:
                        cells[col] = (None, "default", bg, "default", 0, None)
                    col += 1
                    last_width = 2
                continue
            if write_cells and col < width:
                cells[col] = (ch, fg, bg, us, attrs, link)
                if w == 2 and col + 1 < width:
                    cells[col + 1] = (None, "default", bg, "default", 0, None)
            col += w
            last_width = w
        rendered_w = col - start_col
        if rendered_w != declared_w:
            span_diffs.append(
                {
                    "owner": owner_label,
                    "span_index": idx,
                    "declared_width": declared_w,
                    "rendered_width": rendered_w,
                    "text": text,
                }
            )
        expected_col = start_col + declared_w
    if width > 0 and expected_col != width:
        span_diffs.append(
            {
                "owner": owner_label,
                "expected_total_width": width,
                "actual_total_width": expected_col,
            }
        )


def expand_spans_to_cells(spans, width, owner_label, span_diffs):
    cells = [EMPTY_CELL for _ in range(width)]
    measure_and_apply_spans(cells, spans, width, False, owner_label, span_diffs)
    return cells


def border_glyph_for(code, border_lines, owner_char):
    if code in ARROW_GLYPHS:
        return ARROW_GLYPHS[code]
    if code == "~":
        return "\u00b7"
    if border_lines == "single":
        return SINGLE_GLYPHS[code]
    if border_lines == "double":
        return DOUBLE_GLYPHS[code]
    if border_lines == "heavy":
        return HEAVY_GLYPHS[code]
    if border_lines == "simple":
        return SIMPLE_GLYPHS[code]
    if border_lines == "rounded":
        return ROUNDED_GLYPHS[code]
    if border_lines == "number":
        return owner_char
    if border_lines in ("spaces", "padded", "none"):
        return " "
    return SINGLE_GLYPHS[code]


def resolve_fill_cell(fill_meta, default_cell):
    if fill_meta is None:
        return default_cell
    raw_bytes, (fg, bg, us, attrs) = fill_meta
    ch = raw_bytes.decode("utf-8", "replace") if raw_bytes else " "
    if attrs & 0x0080:
        ch = ACS_TO_UTF8.get(ch, ch)
        attrs &= ~0x0080
    return (ch, fg, bg, us, attrs, None)


def parse_border_style(style_str):
    fg = "default"
    bg = "default"
    us = "default"
    attrs = 0
    for tok in style_str.replace(",", " ").split():
        low = tok.lower()
        if low == "default":
            fg = "default"
            bg = "default"
            us = "default"
            attrs = 0
        elif low == "none":
            attrs = 0
        elif low.startswith("fg="):
            fg = low[3:]
        elif low.startswith("bg="):
            bg = low[3:]
        elif low.startswith("us="):
            us = low[3:]
        elif low.startswith("no") and len(low) > 2:
            for word in low[2:].split("|"):
                if word in STYLE_ATTR_BITS:
                    attrs &= ~STYLE_ATTR_BITS[word]
        else:
            for word in low.split("|"):
                if word in STYLE_ATTR_BITS:
                    attrs |= STYLE_ATTR_BITS[word]
    return fg, bg, normalize_us_colour(us), attrs


def build_expected_screen(driver_out, meta, span_diffs):
    client_w = meta["client_w"]
    client_h = meta["client_h"]
    layout = driver_out["layout"]
    win_row = layout["window_row"]
    win_h = layout["window_height"]
    border_lines = meta["border_lines"]
    if "border_style_tuple" in meta:
        inactive_fg, inactive_bg, inactive_us, inactive_attrs = meta["border_style_tuple"]
    else:
        inactive_fg, inactive_bg, inactive_us, inactive_attrs = parse_border_style(
            meta["border_style"]
        )
    if "active_border_style_tuple" in meta:
        active_fg, active_bg, active_us, active_attrs = meta["active_border_style_tuple"]
    else:
        active_fg, active_bg, active_us, active_attrs = parse_border_style(
            meta["active_border_style"]
        )

    screen = [
        [EMPTY_CELL for _ in range(client_w)]
        for _ in range(client_h)
    ]

    inside_fill = resolve_fill_cell(
        meta.get("fill_inside"),
        (" ", "default", "#4d4d4d", "default", 0, None),
    )
    outside_fill = resolve_fill_cell(
        meta.get("fill_outside"),
        ("\u00b7", "#b3b3b3", "default", "default", 0, None),
    )
    panes_by_id = meta.get("panes_by_id", {})
    blines_rows = driver_out.get("blines", {})
    bpane_rows = driver_out.get("bpane", {})

    for y in range(win_h):
        view_line = driver_out["view"][y]
        bstyle_line = driver_out["bstyle"][y]
        bowner_line = driver_out["bowner"][y]
        blines_line = blines_rows.get(y, "")
        bpane_line = bpane_rows.get(y, [])
        sy = win_row + y
        for x in range(client_w):
            code = view_line[x]
            pane_tok = bpane_line[x] if x < len(bpane_line) else "."
            pane_id = int(pane_tok) if pane_tok not in (".", "") else None
            pane_meta = panes_by_id.get(pane_id) if pane_id is not None else None
            if code == ".":
                screen[sy][x] = EMPTY_CELL
            elif code == "E":
                screen[sy][x] = inside_fill
            elif code == "~":
                screen[sy][x] = outside_fill
            elif code == "S":
                screen[sy][x] = EMPTY_CELL
            elif code in ("T", "L", "P"):
                if code == "P":
                    screen[sy][x] = EMPTY_CELL
                else:
                    sfg, sbg, sus, sattrs = (
                        pane_meta["scrollbar_style_tuple"]
                        if pane_meta and "scrollbar_style_tuple" in pane_meta
                        else ("default", "default", "default", 0)
                    )
                    if code == "L":
                        screen[sy][x] = (" ", sbg, sfg, sus, sattrs, None)
                    else:
                        screen[sy][x] = (" ", sfg, sbg, sus, sattrs, None)
            else:
                cell_blines = (
                    BLINES_CHAR_TO_NAME.get(blines_line[x], border_lines)
                    if x < len(blines_line)
                    else border_lines
                )
                glyph = border_glyph_for(code, cell_blines, bowner_line[x])
                flag = bstyle_line[x]
                if flag in ("a", "A"):
                    if pane_meta and "active_border_style_tuple" in pane_meta:
                        fg, bg, us, attrs = pane_meta["active_border_style_tuple"]
                    else:
                        fg, bg, us, attrs = active_fg, active_bg, active_us, active_attrs
                else:
                    if pane_meta and "border_style_tuple" in pane_meta:
                        fg, bg, us, attrs = pane_meta["border_style_tuple"]
                    else:
                        fg, bg, us, attrs = (
                            inactive_fg,
                            inactive_bg,
                            inactive_us,
                            inactive_attrs,
                        )
                if flag in ("I", "A"):
                    attrs ^= 0x0010
                screen[sy][x] = (glyph, fg, bg, us, attrs, None)

    pane_index_by_id = {p["id"]: p["index"] for p in meta["panes"]}
    for pane_id, ps in driver_out["pane_statuses"].items():
        sy = win_row + ps["row"]
        owner_char = str(pane_index_by_id.get(pane_id, 0) % 10)
        pane_meta = panes_by_id.get(pane_id)
        pane_blines = (
            pane_meta["border_lines"]
            if pane_meta and "border_lines" in pane_meta
            else border_lines
        )
        if ps["active"]:
            if pane_meta and "active_border_style_tuple" in pane_meta:
                bfg, bbg, bus, battrs = pane_meta["active_border_style_tuple"]
            else:
                bfg, bbg, bus, battrs = active_fg, active_bg, active_us, active_attrs
        else:
            if pane_meta and "border_style_tuple" in pane_meta:
                bfg, bbg, bus, battrs = pane_meta["border_style_tuple"]
            else:
                bfg, bbg, bus, battrs = (
                    inactive_fg,
                    inactive_bg,
                    inactive_us,
                    inactive_attrs,
                )
        total_w = ps["total_width"]
        row_cells = []
        for idx in range(total_w):
            ucode = ps["underlay"][idx] if idx < len(ps["underlay"]) else "q"
            ug = border_glyph_for(ucode, pane_blines, owner_char)
            row_cells.append((ug, bfg, bbg, bus, battrs, None))
        spans = driver_out["pane_status_spans"].get(pane_id, [])
        measure_and_apply_spans(
            row_cells, spans, total_w, True, f"pane:{pane_id}", span_diffs
        )
        view_row = driver_out["view"].get(ps["row"], "")
        bp_row = bpane_rows.get(ps["row"], [])
        for dx in range(ps["width"]):
            src_i = ps["offset"] + dx
            dst_x = ps["col"] + dx
            if src_i < len(row_cells) and dst_x < client_w:
                if bp_row:
                    if dst_x >= len(view_row) or view_row[dst_x] != "S":
                        continue
                    bp_tok = bp_row[dst_x] if dst_x < len(bp_row) else "."
                    if bp_tok != str(pane_id):
                        continue
                screen[sy][dst_x] = row_cells[src_i]

    status_row = layout["status_row"]
    if status_row is not None:
        for idx in range(layout["status_lines"]):
            sy = status_row + idx
            spans = driver_out["status_spans"].get(idx, [])
            screen[sy] = expand_spans_to_cells(
                spans, client_w, f"status:{idx}", span_diffs
            )

    ov = driver_out.get("override")
    if ov is not None:
        ov_row = ov["row"]
        ax = ov["area_x"]
        aw = ov["area_width"]
        if 0 <= ov_row < client_h and aw > 0:
            ofg, obg, ous, oattrs = ov["style"]
            has_fill = ov.get("has_fill", 1) != 0
            if has_fill:
                ov_cells = [(" ", ofg, obg, ous, oattrs, None) for _ in range(aw)]
            else:
                ov_cells = [
                    screen[ov_row][ax + dx] if ax + dx < client_w else EMPTY_CELL
                    for dx in range(aw)
                ]
            measure_and_apply_spans(
                ov_cells,
                driver_out["override_spans"],
                aw,
                not has_fill,
                "override",
                span_diffs,
            )
            for dx in range(aw):
                if ax + dx < client_w:
                    screen[ov_row][ax + dx] = ov_cells[dx]

    menu = driver_out.get("menu")
    if menu is not None:
        apply_menu_overlay(screen, menu, driver_out, win_row, win_h, client_w, meta, span_diffs)

    popup = driver_out.get("popup")
    if popup is not None:
        apply_popup_overlay(screen, popup, driver_out, client_w, client_h, span_diffs)

    display_panes = driver_out.get("display_panes")
    if display_panes is not None:
        apply_display_panes_overlay(
            screen, display_panes, driver_out, win_row, win_h, client_w, meta, span_diffs
        )

    return screen


def apply_menu_overlay(screen, menu, driver_out, win_row, win_h, client_w, meta, span_diffs):
    ox = meta.get("ox", 0)
    oy = meta.get("oy", 0)
    mx = menu["x"] - ox
    my = menu["y"] - oy
    mw = menu["width"]
    mh = menu["height"]
    blines = menu["border_lines"]
    bfg, bbg, bus, battrs = menu["border_style"]
    mfg, mbg, mus, mattrs = menu["style"]

    def put(wx, wy, cell):
        if 0 <= wx < client_w and 0 <= wy < win_h:
            screen[win_row + wy][wx] = cell

    if blines != "none" and mw >= 2 and mh >= 2:
        put(mx, my, (border_glyph_for("l", blines, "0"), bfg, bbg, bus, battrs, None))
        for dx in range(1, mw - 1):
            put(mx + dx, my, (border_glyph_for("q", blines, "0"), bfg, bbg, bus, battrs, None))
        put(mx + mw - 1, my, (border_glyph_for("k", blines, "0"), bfg, bbg, bus, battrs, None))
        put(mx, my + mh - 1, (border_glyph_for("m", blines, "0"), bfg, bbg, bus, battrs, None))
        for dx in range(1, mw - 1):
            put(mx + dx, my + mh - 1, (border_glyph_for("q", blines, "0"), bfg, bbg, bus, battrs, None))
        put(mx + mw - 1, my + mh - 1, (border_glyph_for("j", blines, "0"), bfg, bbg, bus, battrs, None))
        for dy in range(1, mh - 1):
            put(mx, my + dy, (border_glyph_for("x", blines, "0"), bfg, bbg, bus, battrs, None))
            put(mx + mw - 1, my + dy, (border_glyph_for("x", blines, "0"), bfg, bbg, bus, battrs, None))
        title_spans = driver_out.get("menu_title_spans", [])
        if title_spans and mw > 4:
            tw = mw - 4
            tcells = [
                (border_glyph_for("q", blines, "0"), bfg, bbg, bus, battrs, None)
                for _ in range(tw)
            ]
            measure_and_apply_spans(tcells, title_spans, tw, True, "menu:title", span_diffs)
            for dx in range(tw):
                put(mx + 2 + dx, my, tcells[dx])

    menu_rows = driver_out.get("menu_rows", {})
    menu_row_spans = driver_out.get("menu_row_spans", {})
    inner_w = max(0, mw - 4)
    for idx in sorted(menu_rows):
        row = menu_rows[idx]
        ry = my + 1 + idx
        if row["is_sep"]:
            if blines == "none":
                for dx in range(mw):
                    put(mx + dx, ry, (" ", mfg, mbg, mus, mattrs, None))
            else:
                put(mx, ry, (border_glyph_for("t", blines, "0"), bfg, bbg, bus, battrs, None))
                for dx in range(1, mw - 1):
                    put(mx + dx, ry, (border_glyph_for("q", blines, "0"), bfg, bbg, bus, battrs, None))
                put(mx + mw - 1, ry, (border_glyph_for("u", blines, "0"), bfg, bbg, bus, battrs, None))
        else:
            rfg, rbg, rus, rattrs = row["style"]
            for dx in range(1, mw - 1):
                put(mx + dx, ry, (" ", rfg, rbg, rus, rattrs, None))
            spans = menu_row_spans.get(idx, [])
            if inner_w > 0 and spans:
                rcells = [(" ", rfg, rbg, rus, rattrs, None) for _ in range(inner_w)]
                measure_and_apply_spans(
                    rcells, spans, inner_w, True, f"menu:row:{idx}", span_diffs
                )
                for dx in range(inner_w):
                    put(mx + 2 + dx, ry, rcells[dx])


def apply_popup_overlay(screen, popup, driver_out, client_w, client_h, span_diffs):
    px = popup["x"]
    py = popup["y"]
    pw = popup["width"]
    ph = popup["height"]
    blines = popup["border_lines"]
    pfg, pbg, pus, pattrs = popup["style"]
    bfg, bbg, bus, battrs = popup["border_style"]

    def put(sx, sy, cell):
        if 0 <= sx < client_w and 0 <= sy < client_h:
            screen[sy][sx] = cell

    interior_cell = (" ", pfg, pbg, pus, pattrs, None)
    if blines != "none" and pw > 2 and ph > 2:
        for dy in range(1, ph - 1):
            for dx in range(1, pw - 1):
                put(px + dx, py + dy, interior_cell)
        put(px, py, (border_glyph_for("l", blines, "0"), bfg, bbg, bus, battrs, None))
        for dx in range(1, pw - 1):
            put(px + dx, py, (border_glyph_for("q", blines, "0"), bfg, bbg, bus, battrs, None))
        put(px + pw - 1, py, (border_glyph_for("k", blines, "0"), bfg, bbg, bus, battrs, None))
        put(px, py + ph - 1, (border_glyph_for("m", blines, "0"), bfg, bbg, bus, battrs, None))
        for dx in range(1, pw - 1):
            put(px + dx, py + ph - 1, (border_glyph_for("q", blines, "0"), bfg, bbg, bus, battrs, None))
        put(px + pw - 1, py + ph - 1, (border_glyph_for("j", blines, "0"), bfg, bbg, bus, battrs, None))
        for dy in range(1, ph - 1):
            put(px, py + dy, (border_glyph_for("x", blines, "0"), bfg, bbg, bus, battrs, None))
            put(px + pw - 1, py + dy, (border_glyph_for("x", blines, "0"), bfg, bbg, bus, battrs, None))
        title_spans = driver_out.get("popup_title_spans", [])
        if title_spans and pw > 4:
            tw = pw - 4
            tcells = [
                (border_glyph_for("q", blines, "0"), bfg, bbg, bus, battrs, None)
                for _ in range(tw)
            ]
            measure_and_apply_spans(tcells, title_spans, tw, True, "popup:title", span_diffs)
            for dx in range(tw):
                put(px + 2 + dx, py, tcells[dx])
    else:
        for dy in range(ph):
            for dx in range(pw):
                put(px + dx, py + dy, interior_cell)


CLOCK_DIGITS = (
    ((1, 1, 1, 1, 1), (1, 0, 0, 0, 1), (1, 0, 0, 0, 1), (1, 0, 0, 0, 1), (1, 1, 1, 1, 1)),
    ((0, 0, 0, 0, 1), (0, 0, 0, 0, 1), (0, 0, 0, 0, 1), (0, 0, 0, 0, 1), (0, 0, 0, 0, 1)),
    ((1, 1, 1, 1, 1), (0, 0, 0, 0, 1), (1, 1, 1, 1, 1), (1, 0, 0, 0, 0), (1, 1, 1, 1, 1)),
    ((1, 1, 1, 1, 1), (0, 0, 0, 0, 1), (1, 1, 1, 1, 1), (0, 0, 0, 0, 1), (1, 1, 1, 1, 1)),
    ((1, 0, 0, 0, 1), (1, 0, 0, 0, 1), (1, 1, 1, 1, 1), (0, 0, 0, 0, 1), (0, 0, 0, 0, 1)),
    ((1, 1, 1, 1, 1), (1, 0, 0, 0, 0), (1, 1, 1, 1, 1), (0, 0, 0, 0, 1), (1, 1, 1, 1, 1)),
    ((1, 1, 1, 1, 1), (1, 0, 0, 0, 0), (1, 1, 1, 1, 1), (1, 0, 0, 0, 1), (1, 1, 1, 1, 1)),
    ((1, 1, 1, 1, 1), (0, 0, 0, 0, 1), (0, 0, 0, 0, 1), (0, 0, 0, 0, 1), (0, 0, 0, 0, 1)),
    ((1, 1, 1, 1, 1), (1, 0, 0, 0, 1), (1, 1, 1, 1, 1), (1, 0, 0, 0, 1), (1, 1, 1, 1, 1)),
    ((1, 1, 1, 1, 1), (1, 0, 0, 0, 1), (1, 1, 1, 1, 1), (0, 0, 0, 0, 1), (1, 1, 1, 1, 1)),
)

DISPLAY_PANES_BORDER_MASK_TO_CODE = {
    0x1: "x",
    0x2: "x",
    0x3: "x",
    0x4: "q",
    0x8: "q",
    0xC: "q",
    0xA: "l",
    0x6: "k",
    0x9: "m",
    0x5: "j",
    0xE: "w",
    0xD: "v",
    0xB: "t",
    0x7: "u",
    0xF: "n",
}


def apply_display_panes_overlay(
    screen, dp, driver_out, win_row, win_h, client_w, meta, span_diffs
):
    ox = meta.get("ox", 0)
    oy = meta.get("oy", 0)
    base_x = dp["x"] - ox
    base_y = dp["y"] - oy
    dsx = dp["width"]
    dsy = dp["height"]
    bfg, bbg, bus, battrs = dp["border_style"]
    border_lines = meta.get("border_lines", "single")
    entries = driver_out.get("display_pane_entries", [])
    fmt_spans = driver_out.get("display_pane_format_spans", {})

    def put(dx, dy, cell):
        wx = base_x + dx
        wy = base_y + dy
        if 0 <= wx < client_w and 0 <= wy < win_h:
            screen[win_row + wy][wx] = cell

    covered = [[False for _ in range(dsx)] for _ in range(dsy)]
    for entry in entries:
        if entry["floating"]:
            continue
        for dy in range(entry["y"], min(dsy, entry["y"] + entry["height"])):
            for dx in range(entry["x"], min(dsx, entry["x"] + entry["width"])):
                covered[dy][dx] = True

    for dy in range(dsy):
        for dx in range(dsx):
            if covered[dy][dx]:
                put(dx, dy, EMPTY_CELL)
                continue
            mask = 0
            if dy > 0 and not covered[dy - 1][dx]:
                mask |= 0x1
            if dy + 1 < dsy and not covered[dy + 1][dx]:
                mask |= 0x2
            if dx > 0 and not covered[dy][dx - 1]:
                mask |= 0x4
            if dx + 1 < dsx and not covered[dy][dx + 1]:
                mask |= 0x8
            code = DISPLAY_PANES_BORDER_MASK_TO_CODE.get(mask, "x")
            glyph = border_glyph_for(code, border_lines, "0")
            put(dx, dy, (glyph, bfg, bbg, bus, battrs, None))

    for entry in entries:
        ex = entry["x"]
        ey = entry["y"]
        ew = entry["width"]
        eh = entry["height"]
        colour = entry["colour"]
        buf = str(entry["number"])
        lbuf = entry["key"] if entry["number"] > 9 and entry["key"] is not None else ""
        if ew < len(buf):
            continue
        has_fmt = entry["has_format"]
        big_w = (len(buf) * 6) - 1
        if ew < big_w or eh < (7 if has_fmt else 5):
            width = len(buf)
            if lbuf and ew >= len(buf) + len(lbuf) + 1:
                width += len(lbuf) + 1
            cx = ex + (ew - width) // 2
            cy = ey + eh // 2
            text = f"{buf} {lbuf}" if width > len(buf) else buf
            for idx, ch in enumerate(text):
                put(cx + idx, cy, (ch, colour, "default", "default", 0, None))
            if has_fmt and eh > 1:
                spans = fmt_spans.get(entry["number"], [])
                fcells = [EMPTY_CELL for _ in range(ew)]
                measure_and_apply_spans(
                    fcells, spans, ew, True, f"display-pane:{entry['number']}", span_diffs
                )
                for idx in range(ew):
                    put(ex + idx, ey, fcells[idx])
        else:
            px = (ew - big_w) // 2
            py = (eh - 5) // 2
            for ch in buf:
                if "0" <= ch <= "9":
                    digit = CLOCK_DIGITS[ord(ch) - ord("0")]
                    for j in range(5):
                        for i in range(5):
                            if digit[j][i]:
                                put(ex + px + i, ey + py + j, (" ", "default", colour, "default", 0, None))
                    px += 6
            if eh > 6:
                if has_fmt:
                    spans = fmt_spans.get(entry["number"], [])
                    fcells = [EMPTY_CELL for _ in range(ew)]
                    measure_and_apply_spans(
                        fcells, spans, ew, True, f"display-pane:{entry['number']}", span_diffs
                    )
                    for idx in range(ew):
                        put(ex + idx, ey, fcells[idx])
                if lbuf:
                    cx = ex + px - len(lbuf) - 1
                    cy = ey + py + 5
                    for idx, ch in enumerate(lbuf):
                        put(cx + idx, cy, (ch, colour, "default", "default", 0, None))


def query_option(tmux_bin, sock, env, opt_name, window=False, target=None):
    targs = ["-t", target] if target else []
    flags = ["-wqv"] if window else ["-qv"]
    proc = run_tmux(
        tmux_bin, sock, ["show-options", *flags, *targs, opt_name], env, check=False
    )
    val = proc.stdout.decode("utf-8", "replace").strip()
    if val:
        return val
    gflags = ["-wgqv"] if window else ["-gqv"]
    proc = run_tmux(tmux_bin, sock, ["show-options", *gflags, opt_name], env, check=False)
    return proc.stdout.decode("utf-8", "replace").strip()


def query_pane_option(tmux_bin, sock, env, target, opt_name):
    proc = run_tmux(
        tmux_bin, sock, ["show-options", "-pqv", "-t", target, opt_name], env, check=False
    )
    return proc.stdout.decode("utf-8", "replace").strip()


def parse_scrollbar_dims(style_str):
    width = 1
    pad = 0
    for tok in style_str.replace(",", " ").split():
        low = tok.lower()
        if low.startswith("width="):
            try:
                width = max(1, int(low[6:]))
            except ValueError:
                pass
        elif low.startswith("pad="):
            try:
                pad = max(0, int(low[4:]))
            except ValueError:
                pass
    return width, pad


def compute_scrollbar_slider(sb_h, hist_size, in_copy, copy_off, copy_size):
    if sb_h <= 0:
        return 0, 1
    if not in_copy:
        total = sb_h + hist_size
        if total <= 0:
            return 0, 1
        slider_h = int(sb_h * (sb_h / total))
        slider_y = sb_h - slider_h
    else:
        total = copy_size + sb_h
        if total <= 0:
            return 0, 1
        slider_h = int(sb_h * (sb_h / total))
        slider_y = int((sb_h + 1) * (copy_off / total))
    if slider_h < 1:
        slider_h = 1
    if slider_y >= sb_h:
        slider_y = sb_h - 1
    return slider_y, slider_h


def wait_for_client(tmux_bin, inner_sock, env, width, height, timeout=5.0):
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
            if len(parts) == 3 and int(parts[1]) == width and int(parts[2]) == height:
                return parts[0]
        time.sleep(0.02)
    raise SetupError(f"inner client did not attach at {width}x{height}")


def capture_stable(tmux_bin, outer_sock, env, timeout=3.0):
    deadline = time.monotonic() + timeout
    last = None
    stable = 0
    while time.monotonic() < deadline:
        proc = run_tmux(
            tmux_bin,
            outer_sock,
            ["capture-pane", "-p", "-e", "-N", "-t", "outer:0.0"],
            env,
            check=True,
        )
        current = proc.stdout.decode("utf-8", "replace")
        if current == last:
            stable += 1
            if stable >= 4:
                return current
        else:
            last = current
            stable = 0
        time.sleep(0.03)
    return last if last is not None else ""


def parse_status_lines_value(raw):
    if raw == "off":
        return 0
    if raw == "on" or raw == "":
        return 1
    return int(raw)


def normalize_border_status(raw):
    if raw in ("top", "bottom", "off"):
        return raw
    return "off"


def format_cell_diff(cell):
    return {
        "ch": cell[0],
        "fg": cell[1],
        "bg": cell[2],
        "us": cell[3],
        "attrs": f"{cell[4]:04x}",
        "link": cell[5],
    }


def compare_screens(expected, actual, width, height):
    diffs = []
    for y in range(height):
        for x in range(width):
            exp = expected[y][x]
            act = actual[y][x]
            if exp != act:
                diffs.append(
                    {
                        "row": y,
                        "col": x,
                        "expected": format_cell_diff(exp),
                        "actual": format_cell_diff(act),
                    }
                )
                if len(diffs) >= 20:
                    return diffs
    return diffs


def screen_plain_lines(screen):
    out = []
    for row in screen:
        chars = []
        for cell in row:
            if cell[0] is not None:
                chars.append(cell[0])
        out.append("".join(chars))
    return out


def collect_border_types(driver_out):
    found = set()
    for line in driver_out["view"].values():
        for ch in line:
            if ch in BORDER_CODE_NAMES:
                found.add(BORDER_CODE_NAMES[ch])
    return sorted(found)


def check_expected_owners(case, driver_out):
    owner_diffs = []
    win_row = driver_out["layout"]["window_row"]
    bowner_idx = driver_out["bowner_idx"]
    for row, col, expected_owner in case["expect_owners"]:
        view_y = row - win_row
        row_tokens = bowner_idx.get(view_y, [])
        actual_owner = row_tokens[col] if 0 <= col < len(row_tokens) else None
        if actual_owner != expected_owner:
            owner_diffs.append(
                {
                    "row": row,
                    "col": col,
                    "expected": expected_owner,
                    "actual": actual_owner,
                }
            )
    return owner_diffs


def run_case(tmux_bin, model_exe, tmux_only, engine_mode, case_idx, case):
    env = clean_env()
    tag = f"{os.getpid()}-{case_idx}-{uuid.uuid4().hex[:6]}"
    inner_sock = f"view-in-{tag}"
    outer_sock = f"view-out-{tag}"
    width = case["width"]
    height = case["height"]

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
                "sleep 300",
            ],
            env,
        )
        base_cmds = [
            ["set-option", "-g", "default-command", "sleep 300"],
            ["set-option", "-g", "status-interval", "0"],
            ["set-option", "-g", "escape-time", "0"],
            ["set-option", "-g", "set-titles", "off"],
            ["set-option", "-g", "automatic-rename", "off"],
            ["set-option", "-g", "window-size", "latest"],
            ["set-option", "-g", "status-style", "fg=black,bg=green"],
            ["set-option", "-g", "status-format[0]", "STATUS"],
            ["set-window-option", "-g", "pane-border-style", "fg=green"],
            ["set-window-option", "-g", "pane-active-border-style", "fg=red"],
            ["set-window-option", "-g", "pane-border-format", " #{pane_index} "],
        ]
        for argv in base_cmds:
            run_tmux(tmux_bin, inner_sock, argv, env)

        attach_cmd = (
            f"env -u TMUX -u TMUX_PANE LANG=en_US.UTF-8 LC_ALL=en_US.UTF-8 "
            f"TERM=tmux-256color {shlex.quote(tmux_bin)} -u -L {shlex.quote(inner_sock)} "
            f"attach-session -t s0"
        )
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
                "-x",
                str(width),
                "-y",
                str(height),
                attach_cmd,
            ],
            env,
        )
        client_tty = wait_for_client(tmux_bin, inner_sock, env, width, height)

        for step in case["steps"]:
            if step["type"] == "cmd":
                run_tmux(tmux_bin, inner_sock, step["argv"], env)
            elif step["type"] == "mouse":
                seq = encode_sgr_mouse(step)
                run_tmux(
                    tmux_bin,
                    outer_sock,
                    ["send-keys", "-t", "outer:0.0", "-l", "--", seq],
                    env,
                )
                time.sleep(0.05)
            else:
                run_tmux(
                    tmux_bin,
                    outer_sock,
                    ["send-keys", "-t", "outer:0.0", step["key"]],
                    env,
                )
                time.sleep(0.6 if step["key"] in ("Escape", "C-[") else 0.1)

        run_tmux(tmux_bin, inner_sock, ["refresh-client", "-t", client_tty], env)
        captured_raw = capture_stable(tmux_bin, outer_sock, env)
        actual_screen = parse_captured_screen(captured_raw, width, height)

        client_target = (
            run_tmux(
                tmux_bin,
                inner_sock,
                [
                    "display-message",
                    "-p",
                    "-c",
                    client_tty,
                    "#{session_name}:#{window_index}",
                ],
                env,
            )
            .stdout.decode("utf-8", "replace")
            .strip()
        )
        client_sess = client_target.split(":", 1)[0]

        if engine_mode and not tmux_only:
            facts_out = run_tmux(
                tmux_bin,
                inner_sock,
                [
                    "list-panes",
                    "-t",
                    client_target,
                    "-F",
                    "#{pane_id}\t#{cursor_x}\t#{cursor_y}\t#{cursor_flag}\t#{history_size}\t#{pane_in_mode}\t#{scroll_position}",
                ],
                env,
            ).stdout.decode("utf-8", "replace")
            eng_lines = [f"size {width} {height}"]
            for argv in base_cmds:
                eng_lines.append(
                    "base " + " ".join(encode_hex(a.encode("utf-8")) for a in argv)
                )
            for step in case["steps"]:
                if step["type"] == "cmd":
                    eng_lines.append(
                        "cmd "
                        + " ".join(encode_hex(a.encode("utf-8")) for a in step["argv"])
                    )
                elif step["type"] == "mouse":
                    if step["button"] is not None:
                        eng_lines.append(
                            f"mouse {step['kind']} {step['button']} {step['x']} {step['y']} {step['mods']}"
                        )
                    else:
                        eng_lines.append(
                            f"mouse {step['kind']} {step['x']} {step['y']} {step['mods']}"
                        )
                else:
                    eng_lines.append(f"key {step['key']}")
            for fline in facts_out.splitlines():
                if not fline.strip():
                    continue
                fparts = fline.split("\t")
                pid_n = int(fparts[0].lstrip("%"))
                cx_n = int(fparts[1] or "0")
                cy_n = int(fparts[2] or "0")
                cflag_n = int(fparts[3] or "1")
                hsize_n = int(fparts[4] or "0")
                in_mode_n = int(fparts[5] or "0")
                spos_n = int(fparts[6] or "0")
                if (cx_n, cy_n, cflag_n) != (0, 0, 1):
                    eng_lines.append(f"fact-cursor {pid_n} {cx_n} {cy_n} {cflag_n}")
                if hsize_n > 0 or in_mode_n == 1:
                    copy_off = max(0, hsize_n - spos_n) if in_mode_n == 1 else 0
                    eng_lines.append(
                        f"fact-history {pid_n} {hsize_n} {copy_off} {hsize_n} {in_mode_n}"
                    )
            eng_stdin = ("\n".join(eng_lines) + "\n").encode("utf-8")
            drv = subprocess.run(
                [model_exe, "--engine"],
                input=eng_stdin,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                timeout=10.0,
            )
            if drv.returncode != 0:
                err = drv.stderr.decode("utf-8", "replace").strip()
                raise SetupError(
                    f"{case['name']}: view-driver --engine failed ({drv.returncode}): {err}"
                )
            driver_out = parse_driver_output(drv.stdout.decode("utf-8", "replace"))
            meta = driver_out["meta"]
            cw = meta["client_w"]
            ch = meta["client_h"]
            panes = meta["panes"]
            span_diffs = []
            expected_screen = build_expected_screen(driver_out, meta, span_diffs)
            diffs = compare_screens(expected_screen, actual_screen, cw, ch)
            range_diffs = []
            got_ranges = driver_out["status_ranges"]
            if got_ranges != case["expect_ranges"]:
                range_diffs.append(
                    {"expected": case["expect_ranges"], "actual": got_ranges}
                )
            pane_index_by_id = {p["id"]: p["index"] for p in panes}
            got_pane_ranges = [
                (pane_index_by_id.get(pid, pid), start, end, target)
                for pid, start, end, target in driver_out["pane_status_ranges"]
            ]
            pane_range_diffs = []
            if got_pane_ranges != case["expect_pane_ranges"]:
                pane_range_diffs.append(
                    {"expected": case["expect_pane_ranges"], "actual": got_pane_ranges}
                )
            owner_diffs = check_expected_owners(case, driver_out)
            border_types = collect_border_types(driver_out)
            ok = (
                not diffs
                and not range_diffs
                and not pane_range_diffs
                and not span_diffs
                and not owner_diffs
            )
            record = {
                "name": case["name"],
                "ok": ok,
                "cells_compared": cw * ch,
                "diffs": diffs,
                "range_diffs": range_diffs,
                "pane_range_diffs": pane_range_diffs,
                "span_diffs": span_diffs,
                "owner_diffs": owner_diffs,
                "border_types": border_types,
            }
            if not record["ok"]:
                record["expected_lines"] = screen_plain_lines(expected_screen)
                record["actual_lines"] = screen_plain_lines(actual_screen)
            return record

        geom_out = run_tmux(
            tmux_bin,
            inner_sock,
            [
                "display-message",
                "-p",
                "-c",
                client_tty,
                "#{client_width}\t#{client_height}\t#{window_width}\t#{window_height}\t#{window_offset_x}\t#{window_offset_y}",
            ],
            env,
        ).stdout.decode("utf-8", "replace").rstrip("\n")
        geom_parts = geom_out.split("\t")
        cw = int(geom_parts[0])
        ch = int(geom_parts[1])
        ww = int(geom_parts[2])
        wh = int(geom_parts[3])
        ox = int(geom_parts[4]) if len(geom_parts) > 4 and geom_parts[4] else 0
        oy = int(geom_parts[5]) if len(geom_parts) > 5 and geom_parts[5] else 0

        border_status = normalize_border_status(
            query_option(
                tmux_bin,
                inner_sock,
                env,
                "pane-border-status",
                window=True,
                target=client_target,
            )
        )
        border_lines = (
            query_option(
                tmux_bin,
                inner_sock,
                env,
                "pane-border-lines",
                window=True,
                target=client_target,
            )
            or "single"
        )
        border_indicators = (
            query_option(
                tmux_bin,
                inner_sock,
                env,
                "pane-border-indicators",
                window=True,
                target=client_target,
            )
            or "colour"
        )
        fill_char_raw = query_option(
            tmux_bin,
            inner_sock,
            env,
            "fill-character",
            window=True,
            target=client_target,
        )
        sb_mode = (
            query_option(
                tmux_bin,
                inner_sock,
                env,
                "pane-scrollbars",
                window=True,
                target=client_target,
            )
            or "off"
        )
        sb_pos = (
            query_option(
                tmux_bin,
                inner_sock,
                env,
                "pane-scrollbars-position",
                window=True,
                target=client_target,
            )
            or "right"
        )
        sb_left = 1 if sb_pos == "left" else 0
        status_lines = parse_status_lines_value(
            query_option(
                tmux_bin, inner_sock, env, "status", window=False, target=client_sess
            )
        )
        status_position = (
            query_option(
                tmux_bin,
                inner_sock,
                env,
                "status-position",
                window=False,
                target=client_sess,
            )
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
        border_style = (
            run_tmux(
                tmux_bin,
                inner_sock,
                ["display-message", "-p", "-c", client_tty, "#{E:pane-border-style}"],
                env,
            )
            .stdout.decode("utf-8", "replace")
            .rstrip("\n")
        )
        active_border_style = (
            run_tmux(
                tmux_bin,
                inner_sock,
                [
                    "display-message",
                    "-p",
                    "-c",
                    client_tty,
                    "#{E:pane-active-border-style}",
                ],
                env,
            )
            .stdout.decode("utf-8", "replace")
            .rstrip("\n")
        )

        panes_out = run_tmux(
            tmux_bin,
            inner_sock,
            [
                "list-panes",
                "-t",
                client_target,
                "-F",
                "#{pane_id}\t#{pane_index}\t#{pane_z}\t#{pane_left}\t#{pane_top}\t#{pane_width}\t#{pane_height}"
                "\t#{pane_active}\t#{pane_marked}\t#{session_marked}\t#{window_marked_flag}"
                "\t#{pane_floating_flag}\t#{history_size}\t#{pane_in_mode}\t#{scroll_position}",
            ],
            env,
        ).stdout.decode("utf-8", "replace")
        panes = []
        for pline in panes_out.splitlines():
            if not pline.strip():
                continue
            (
                pid_s,
                pidx_s,
                pz_s,
                px_s,
                py_s,
                pw_s,
                ph_s,
                pact_s,
                pmark_s,
                smark_s,
                wmark_s,
                pfloat_s,
                phist_s,
                pmode_s,
                pspos_s,
            ) = pline.split("\t")
            is_floating = int(pfloat_s or "0") == 1
            pane_blines = (
                query_pane_option(tmux_bin, inner_sock, env, pid_s, "pane-border-lines")
                if is_floating
                else ""
            ) or border_lines
            pane_bstatus = normalize_border_status(
                query_pane_option(tmux_bin, inner_sock, env, pid_s, "pane-border-status")
                or border_status
            ) if is_floating else border_status
            pane_bstyle = (
                run_tmux(
                    tmux_bin,
                    inner_sock,
                    [
                        "display-message",
                        "-p",
                        "-c",
                        client_tty,
                        "-t",
                        pid_s,
                        "#{E:pane-border-style}",
                    ],
                    env,
                )
                .stdout.decode("utf-8", "replace")
                .rstrip("\n")
            )
            pane_abstyle = (
                run_tmux(
                    tmux_bin,
                    inner_sock,
                    [
                        "display-message",
                        "-p",
                        "-c",
                        client_tty,
                        "-t",
                        pid_s,
                        "#{E:pane-active-border-style}",
                    ],
                    env,
                )
                .stdout.decode("utf-8", "replace")
                .rstrip("\n")
            )
            pane_sbstyle = (
                run_tmux(
                    tmux_bin,
                    inner_sock,
                    [
                        "display-message",
                        "-p",
                        "-c",
                        client_tty,
                        "-t",
                        pid_s,
                        "#{E:pane-scrollbars-style}",
                    ],
                    env,
                )
                .stdout.decode("utf-8", "replace")
                .rstrip("\n")
            )
            pfmt = b""
            if pane_bstatus != "off":
                pfmt = run_tmux(
                    tmux_bin,
                    inner_sock,
                    [
                        "display-message",
                        "-p",
                        "-c",
                        client_tty,
                        "-t",
                        pid_s,
                        "#{T:pane-border-format}",
                    ],
                    env,
                ).stdout.rstrip(b"\n")
            is_marked = (
                1
                if int(pmark_s or "0") == 1
                and int(smark_s or "0") == 1
                and int(wmark_s or "0") == 1
                else 0
            )
            in_copy = int(pmode_s or "0") == 1
            hist_size = int(phist_s or "0")
            scroll_pos = int(pspos_s or "0")
            sb_active = (sb_mode == "on") or (sb_mode == "modal" and in_copy)
            sb_info = None
            if sb_active:
                sb_w, sb_pad = parse_scrollbar_dims(pane_sbstyle)
                copy_off = max(0, hist_size - scroll_pos) if in_copy else 0
                sl_y, sl_h = compute_scrollbar_slider(
                    int(ph_s), hist_size, in_copy, copy_off, hist_size
                )
                sb_info = (sb_w, sb_pad, sl_y, sl_h, sb_left, 0)
            panes.append(
                {
                    "id": int(pid_s.lstrip("%")),
                    "index": int(pidx_s),
                    "pane_z": int(pz_s) if pz_s else 0,
                    "x": int(px_s),
                    "y": int(py_s),
                    "w": int(pw_s),
                    "h": int(ph_s),
                    "active": int(pact_s),
                    "marked": is_marked,
                    "floating": 1 if is_floating else 0,
                    "border_lines": pane_blines,
                    "border_status": pane_bstatus,
                    "border_style": pane_bstyle,
                    "active_border_style": pane_abstyle,
                    "scrollbar_style": pane_sbstyle,
                    "scrollbar": sb_info,
                    "format": pfmt,
                }
            )

        z_ranked = sorted(panes, key=lambda item: (item["pane_z"], item["id"]))
        z_order_by_id = {item["id"]: rank for rank, item in enumerate(z_ranked)}
        for pane in panes:
            pane["z_order"] = z_order_by_id[pane["id"]]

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

        if tmux_only:
            print(f"=== {case['name']} ({cw}x{ch}, window {ww}x{wh}) ===")
            for row_idx, line_text in enumerate(screen_plain_lines(actual_screen)):
                print(f"{row_idx:02d}| {line_text}")
            return {
                "name": case["name"],
                "ok": True,
                "diffs": [],
                "range_diffs": [],
                "pane_range_diffs": [],
                "span_diffs": [],
                "owner_diffs": [],
                "border_types": [],
            }

        driver_in_lines = [
            f"client {cw} {ch}",
            f"window {ww} {wh}",
            f"offset {ox} {oy}",
            f"border-status {border_status}",
            f"border-lines {border_lines}",
            f"border-indicators {border_indicators}",
            f"status-lines {status_lines}",
            f"status-position {status_position}",
            f"status-style {encode_hex(status_style.encode('utf-8'))}",
            f"border-style {encode_hex(border_style.encode('utf-8'))}",
            f"active-border-style {encode_hex(active_border_style.encode('utf-8'))}",
        ]
        if fill_char_raw and fill_char_raw != DEFAULT_FILL_CHARACTER:
            exp_fill = run_tmux(
                tmux_bin,
                inner_sock,
                ["display-message", "-p", "-c", client_tty, fill_char_raw],
                env,
            ).stdout.rstrip(b"\n")
            driver_in_lines.append(f"fill-inside-fmt {encode_hex(exp_fill)}")
            driver_in_lines.append(f"fill-outside-fmt {encode_hex(exp_fill)}")
        for p in panes:
            driver_in_lines.append(
                f"pane {p['id']} {p['index']} {p['x']} {p['y']} {p['w']} {p['h']} "
                f"{p['active']} {p['marked']} {encode_hex(p['format'])} {p['z_order']}"
            )
            driver_in_lines.append(
                f"pane-extra {p['id']} {p['floating']} {p['border_lines']} {p['border_status']} "
                f"{encode_hex(p['border_style'].encode('utf-8'))} "
                f"{encode_hex(p['active_border_style'].encode('utf-8'))} "
                f"{encode_hex(p['scrollbar_style'].encode('utf-8'))}"
            )
            if p["scrollbar"] is not None:
                sb_w, sb_pad, sl_y, sl_h, sb_l, sb_ov = p["scrollbar"]
                driver_in_lines.append(
                    f"pane-scrollbar {p['id']} {sb_w} {sb_pad} {sl_y} {sl_h} {sb_l} {sb_ov}"
                )
        for idx in range(status_lines):
            driver_in_lines.append(f"status {idx} {encode_hex(status_formats[idx])}")
        driver_stdin = ("\n".join(driver_in_lines) + "\n").encode("utf-8")

        drv = subprocess.run(
            [model_exe],
            input=driver_stdin,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=10.0,
        )
        if drv.returncode != 0:
            err = drv.stderr.decode("utf-8", "replace").strip()
            raise SetupError(f"{case['name']}: view-driver failed ({drv.returncode}): {err}")

        driver_out = parse_driver_output(drv.stdout.decode("utf-8", "replace"))
        drv_meta = driver_out["meta"]
        meta = {
            "client_w": cw,
            "client_h": ch,
            "ox": ox,
            "oy": oy,
            "border_lines": border_lines,
            "border_style": border_style,
            "active_border_style": active_border_style,
            "panes": drv_meta["panes"] if drv_meta["panes"] else panes,
            "panes_by_id": drv_meta.get("panes_by_id", {}),
            "fill_inside": drv_meta.get("fill_inside"),
            "fill_outside": drv_meta.get("fill_outside"),
        }
        span_diffs = []
        expected_screen = build_expected_screen(driver_out, meta, span_diffs)
        diffs = compare_screens(expected_screen, actual_screen, cw, ch)

        range_diffs = []
        got_ranges = driver_out["status_ranges"]
        if got_ranges != case["expect_ranges"]:
            range_diffs.append(
                {
                    "expected": case["expect_ranges"],
                    "actual": got_ranges,
                }
            )

        pane_index_by_id = {p["id"]: p["index"] for p in panes}
        got_pane_ranges = [
            (pane_index_by_id.get(pid, pid), start, end, target)
            for pid, start, end, target in driver_out["pane_status_ranges"]
        ]
        pane_range_diffs = []
        if got_pane_ranges != case["expect_pane_ranges"]:
            pane_range_diffs.append(
                {
                    "expected": case["expect_pane_ranges"],
                    "actual": got_pane_ranges,
                }
            )

        owner_diffs = check_expected_owners(case, driver_out)
        border_types = collect_border_types(driver_out)

        ok = (
            not diffs
            and not range_diffs
            and not pane_range_diffs
            and not span_diffs
            and not owner_diffs
        )
        record = {
            "name": case["name"],
            "ok": ok,
            "cells_compared": cw * ch,
            "diffs": diffs,
            "range_diffs": range_diffs,
            "pane_range_diffs": pane_range_diffs,
            "span_diffs": span_diffs,
            "owner_diffs": owner_diffs,
            "border_types": border_types,
        }
        if not record["ok"]:
            record["expected_lines"] = screen_plain_lines(expected_screen)
            record["actual_lines"] = screen_plain_lines(actual_screen)
        return record
    finally:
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
        total_cells = 0
        mismatched = []
        skipped = []
        border_type_counts = {name: 0 for name in BORDER_CODE_NAMES.values()}
        for idx, case in enumerate(cases):
            if not args.engine and not args.tmux_only and case["engine_only"]:
                skipped.append(case["name"])
                results.append({"name": case["name"], "ok": True, "skipped": True})
                continue
            rec = run_case(tmux_bin, args.model, args.tmux_only, args.engine, idx, case)
            results.append(rec)
            total_cells += rec.get("cells_compared", 0)
            for btype in rec.get("border_types", []):
                border_type_counts[btype] = border_type_counts.get(btype, 0) + 1
            if not rec["ok"]:
                mismatched.append(rec)

        run_count = len(cases) - len(skipped)
        payload = {
            "mode": "view",
            "tmux_only": args.tmux_only,
            **reference,
            "cases_dir": str(cases_dir),
            "cases": run_count,
            "skipped": len(skipped),
            "skipped_cases": skipped,
            "cells_compared": total_cells,
            "mismatched": len(mismatched),
            "border_type_cases": border_type_counts,
            "results": results,
        }
        out_path = out_dir / "view.json"
        out_path.write_text(
            json.dumps(payload, indent=1, ensure_ascii=False) + "\n",
            encoding="utf-8",
        )

        if args.tmux_only:
            print(f"view: {run_count} cases captured (tmux-only)")
        else:
            skip_note = f", {len(skipped)} skipped (engine-only)" if skipped else ""
            print(
                f"view: {run_count} cases{skip_note}, {total_cells} cells compared, "
                f"{len(mismatched)} mismatched"
            )
            for bad in mismatched:
                print(
                    f"  MISMATCH {bad['name']}: {len(bad['diffs'])} cell diff(s), "
                    f"{len(bad['range_diffs'])} range diff(s), "
                    f"{len(bad['pane_range_diffs'])} pane range diff(s), "
                    f"{len(bad['span_diffs'])} span diff(s), "
                    f"{len(bad['owner_diffs'])} owner diff(s)"
                )
        return 1 if mismatched else 0
    except SetupError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
