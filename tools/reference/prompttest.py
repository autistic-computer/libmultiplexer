#!/usr/bin/env python3
import argparse
import json
import os
from pathlib import Path
import random
import subprocess
import sys
import tempfile
import time
import uuid


class SetupError(Exception):
    pass


SPECIAL_KEY_BYTES = {
    "Escape": b"\x1bO[",
    "Enter": b"\x0d",
    "Tab": b"\x09",
    "Space": b" ",
    "C-Space": b"\x00",
    "BSpace": b"\x7f",
    "DC": b"\x1b[3~",
    "Home": b"\x1b[H",
    "End": b"\x1b[F",
    "Up": b"\x1b[A",
    "Down": b"\x1b[B",
    "Right": b"\x1b[C",
    "Left": b"\x1b[D",
    "PPage": b"\x1b[5~",
    "NPage": b"\x1b[6~",
    "C-Left": b"\x1b[1;5D",
    "C-Right": b"\x1b[1;5C",
    "F12": b"\x1b[24~",
    "KP/": b"\x1bOo",
    "KP*": b"\x1bOj",
    "KP-": b"\x1bOm",
    "KP7": b"\x1bOw",
    "KP8": b"\x1bOx",
    "KP9": b"\x1bOy",
    "KP+": b"\x1bOk",
    "KP4": b"\x1bOt",
    "KP5": b"\x1bOu",
    "KP6": b"\x1bOv",
    "KP1": b"\x1bOq",
    "KP2": b"\x1bOr",
    "KP3": b"\x1bOs",
    "KPEnter": b"\x1bOM",
    "KP0": b"\x1bOp",
    "KP.": b"\x1bOn",
}

DEFAULT_WORD_SEPARATORS = b"!\"#$%&'()*+,-./:;<=>?@[\\]^`{|}~"

PRINTABLE_POOL = [
    "a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m",
    "n", "o", "p", "q", "r", "s", "t", "u", "v", "w", "x", "y", "z",
    "A", "B", "C", "D", "E", "I", "S", "W", "X", "Z",
    "0", "1", "5", "9",
    "Space", "/", "-", ".", "_", ":", "!", "'", '"', "\\", "$", ";", "~", "^",
]

UTF8_POOL = [
    "\u00e9",
    "\u00f1",
    "\u4e2d",
    "\u32e1",
    "\U0001f600",
    "\u0301",
]

EMACS_EDIT_KEYS = [
    "Left", "Right", "Home", "End", "BSpace", "DC",
    "C-a", "C-b", "C-d", "C-e", "C-f", "C-h", "C-k",
    "C-n", "C-p", "C-t", "C-u", "C-v", "C-w", "C-y",
    "M-f", "M-b", "C-Left", "C-Right", "Up", "Down", "Tab",
    "KP0", "KP5", "KP/", "KP*", "KP-", "KP+", "KP.",
]

VI_INSERT_EDIT_KEYS = [
    "Left", "Right", "Home", "End", "BSpace", "DC",
    "C-a", "C-e", "C-h", "C-k", "C-n", "C-p", "C-t",
    "C-u", "C-v", "C-w", "C-y", "C-Left", "C-Right",
    "Up", "Down", "Tab", "KP1", "KP.", "Escape",
]

VI_COMMAND_KEYS = [
    "h", "j", "k", "l", "w", "W", "e", "E", "b", "B",
    "0", "^", "$", "x", "X", "d", "D", "C", "s", "S",
    "i", "I", "a", "A", "p", "BSpace", "C-h", "DC", "Escape",
]

INITIAL_POOL = [
    b"",
    b"abc",
    b"hello world",
    b"foo/bar-baz qux",
    b"  lead  mid  ",
    "a\u4e2db\u00e9c".encode("utf-8"),
    b"new-w",
    b"display-",
    b"set-opt",
    b"one:two/three",
]

PASTE_POOL = [
    None,
    b"pasted",
    b"line1\nline2",
    "clip\u4e2d!".encode("utf-8"),
    b"a'b\"c",
]

HISTORY_SEEDS = [
    [("command", b"alpha"), ("command", b"beta/gamma")],
    [("command", b"one two"), ("search", "find\u4e2d".encode("utf-8"))],
    [("search", b"needle"), ("search", b"haystack")],
]


def key_to_pty_bytes(name):
    if name in SPECIAL_KEY_BYTES:
        return SPECIAL_KEY_BYTES[name]
    if name.startswith("C-") and len(name) == 3:
        ch = name[2].lower()
        if "a" <= ch <= "z":
            code = ord(ch) - ord("a") + 1
            if code in (0x09, 0x0a, 0x0d):
                raise SetupError(f"ambiguous PTY control key: {name}")
            return bytes([code])
    if name.startswith("M-") and len(name) == 3:
        ch = name[2]
        if 0x20 <= ord(ch) <= 0x7e and ch not in ("[", "O"):
            return b"\x1b" + ch.encode("ascii")
    raw = name.encode("utf-8")
    if len(name) == 1 and ord(name) >= 0x20:
        return raw
    raise SetupError(f"unsupported key for PTY encoding: {name!r}")


LAYOUT_NAMES = [
    b"even-horizontal",
    b"even-vertical",
    b"main-horizontal",
    b"main-horizontal-mirrored",
    b"main-vertical",
    b"main-vertical-mirrored",
    b"tiled",
]


def format_driver_input(case, completions, later_completions):
    lines = [
        f"kind {case['kind']}",
        f"mode {case['mode']}",
        f"type {case['type']}",
    ]
    if case["flags"]:
        lines.append("flags " + ",".join(case["flags"]))
    if case["prompts"] is not None:
        lines.append("prompts_hex " + (case["prompts"].hex() or "-"))
    if case["initial"] is not None:
        lines.append("initial_hex " + (case["initial"].hex() or "-"))
    if case["template"] is not None:
        lines.append("template_hex " + (case["template"].hex() or "-"))
    if case["word_separators"] is not None:
        lines.append("word_separators_hex " + (case["word_separators"].hex() or "-"))
    if case["paste"] is not None:
        lines.append("paste_hex " + (case["paste"].hex() or "-"))
    if case["confirm_key"] is not None:
        lines.append("confirm_key_hex " + (case["confirm_key"].hex() or "-"))
    if case["default_yes"]:
        lines.append("default_yes 1")
    if case["history_limit"] is not None:
        lines.append(f"history_limit {case['history_limit']}")
    for htype, hbytes in case["history"]:
        lines.append(f"history {htype} " + (hbytes.hex() or "-"))
    for cand in completions:
        lines.append("complete_hex " + cand.hex())
    for cand in later_completions:
        lines.append("complete_later_hex " + cand.hex())
    for key in case["keys"]:
        if key == " ":
            lines.append("key Space")
        else:
            lines.append("key_hex " + key.encode("utf-8").hex())
    return ("\n".join(lines) + "\n").encode("utf-8")


def parse_case_file(path):
    case = {
        "name": path.name,
        "kind": "prompt",
        "mode": "emacs",
        "type": "command",
        "flags": [],
        "prompts": None,
        "initial": None,
        "template": None,
        "word_separators": None,
        "paste": None,
        "confirm_key": None,
        "default_yes": False,
        "history_limit": None,
        "history": [],
        "keys": [],
    }
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError as exc:
        raise SetupError(f"cannot read case file {path}: {exc}") from exc
    for lineno, raw in enumerate(lines, 1):
        line = raw.rstrip("\r\n")
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if " " in line:
            field, value = line.split(" ", 1)
        else:
            field, value = line, ""
        if field == "kind":
            case["kind"] = value
        elif field == "mode":
            case["mode"] = value
        elif field == "type":
            case["type"] = value
        elif field == "flags":
            case["flags"] = [t for t in value.split(",") if t]
        elif field == "prompts":
            case["prompts"] = value.encode("utf-8")
        elif field == "prompts_hex":
            case["prompts"] = b"" if value in ("", "-") else bytes.fromhex(value)
        elif field == "initial":
            case["initial"] = value.encode("utf-8")
        elif field == "initial_hex":
            case["initial"] = b"" if value in ("", "-") else bytes.fromhex(value)
        elif field == "template":
            case["template"] = value.encode("utf-8")
        elif field == "template_hex":
            case["template"] = b"" if value in ("", "-") else bytes.fromhex(value)
        elif field == "word_separators":
            case["word_separators"] = value.encode("utf-8")
        elif field == "word_separators_hex":
            case["word_separators"] = b"" if value in ("", "-") else bytes.fromhex(value)
        elif field == "paste":
            case["paste"] = value.encode("utf-8")
        elif field == "paste_hex":
            case["paste"] = b"" if value in ("", "-") else bytes.fromhex(value)
        elif field == "confirm_key":
            case["confirm_key"] = value.encode("utf-8")
        elif field == "default_yes":
            case["default_yes"] = value == "1"
        elif field == "history_limit":
            case["history_limit"] = int(value)
        elif field == "history":
            htype, htext = value.split(" ", 1)
            case["history"].append((htype, htext.encode("utf-8")))
        elif field == "history_hex":
            htype, hhex = value.split(" ", 1)
            case["history"].append((htype, b"" if hhex in ("", "-") else bytes.fromhex(hhex)))
        elif field == "keys":
            for tok in value.split():
                case["keys"].append(tok)
        elif field == "key":
            case["keys"].append(value)
        else:
            raise SetupError(f"{path}:{lineno}: unknown field {field!r}")
    return case


def load_fixed_cases(cases_dir):
    if not cases_dir.is_dir():
        raise SetupError(f"cases directory not found: {cases_dir}")
    files = sorted(p for p in cases_dir.iterdir() if p.is_file() and p.suffix == ".txt")
    if not files:
        raise SetupError(f"no .txt case files in {cases_dir}")
    return [parse_case_file(path) for path in files]


def generate_random_cases(count, seed):
    rng = random.Random(seed)
    cases = []
    for idx in range(count):
        mode = "emacs" if rng.random() < 0.5 else "vi"
        ptype = "command" if rng.random() < 0.7 else "search"
        initial = rng.choice(INITIAL_POOL)
        paste = rng.choice(PASTE_POOL)
        history = list(rng.choice(HISTORY_SEEDS)) if rng.random() < 0.25 else []
        word_sep = None if rng.random() < 0.8 else b"/-:."
        flags = []
        if rng.random() < 0.1:
            flags.append("bspace_exit")
        length = rng.randint(8, 35)
        keys = []
        vi_cmd = False
        for _ in range(length):
            r = rng.random()
            if mode == "emacs":
                if r < 0.42:
                    keys.append(rng.choice(PRINTABLE_POOL))
                elif r < 0.54:
                    keys.append(rng.choice(UTF8_POOL))
                elif r < 0.985:
                    keys.append(rng.choice(EMACS_EDIT_KEYS))
                elif r < 0.99:
                    keys.append("KPEnter")
                else:
                    keys.append(rng.choice(["Escape", "C-c", "C-g"]))
            else:
                if not vi_cmd:
                    if r < 0.36:
                        keys.append(rng.choice(PRINTABLE_POOL))
                    elif r < 0.47:
                        keys.append(rng.choice(UTF8_POOL))
                    elif r < 0.80:
                        k = rng.choice(VI_INSERT_EDIT_KEYS)
                        keys.append(k)
                        if k == "Escape":
                            vi_cmd = True
                    elif r < 0.985:
                        keys.append("Escape")
                        vi_cmd = True
                    elif r < 0.99:
                        keys.append("KPEnter")
                    else:
                        keys.append(rng.choice(["C-c", "C-g"]))
                else:
                    if r < 0.985:
                        k = rng.choice(VI_COMMAND_KEYS)
                        keys.append(k)
                        if k in ("i", "I", "a", "A", "s", "S", "C"):
                            vi_cmd = False
                    else:
                        keys.append(rng.choice(["q", "C-c"]))
        keys.extend(["Enter", "Enter"])
        cases.append({
            "name": f"random-{seed}-{idx:04d}",
            "kind": "prompt",
            "mode": mode,
            "type": ptype,
            "flags": flags,
            "prompts": None,
            "initial": initial,
            "template": None,
            "word_separators": word_sep,
            "paste": paste,
            "confirm_key": None,
            "default_yes": False,
            "history_limit": None,
            "history": history,
            "keys": keys,
        })
    return cases


def import_check_reference():
    compat_dir = (Path.cwd() / "compat").resolve()
    if not compat_dir.is_dir():
        return None
    compat_str = str(compat_dir)
    if compat_str not in sys.path:
        sys.path.insert(0, compat_str)
    try:
        import reference
    except ImportError:
        return None
    return reference.check_reference


class NestedTmux:
    def __init__(self, tmux_bin, tmpdir):
        self.tmux = tmux_bin
        self.tmpdir = tmpdir
        tag = f"{os.getpid()}-{uuid.uuid4().hex[:6]}"
        self.out_sock = f"prompt-out-{tag}"
        self.in_sock = f"prompt-in-{tag}"
        self.env = os.environ.copy()
        self.env.pop("TMUX", None)
        self.env.pop("TMUX_PANE", None)
        self.env["TMUX_TMPDIR"] = tmpdir
        self.env["TERM"] = "screen"
        self.env["LC_ALL"] = "C.UTF-8"
        self.env["LANG"] = "C.UTF-8"
        self.client = None
        self.completions = []
        self.later_completions = []
        self.sync_seq = 0

    def _cmd(self, sock, *args):
        return [self.tmux, "-u", "-L", sock, "-f", "/dev/null", *args]

    def run_in(self, *args, check=True, stdin_bytes=None):
        res = subprocess.run(
            self._cmd(self.in_sock, *args),
            input=stdin_bytes,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=self.env,
            timeout=10,
        )
        if check and res.returncode != 0:
            raise SetupError(
                f"inner tmux failed ({res.returncode}): {args!r}: {res.stderr.decode('utf-8', 'replace')}"
            )
        return res

    def run_out(self, *args, check=True):
        res = subprocess.run(
            self._cmd(self.out_sock, *args),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=self.env,
            timeout=10,
        )
        if check and res.returncode != 0:
            raise SetupError(
                f"outer tmux failed ({res.returncode}): {args!r}: {res.stderr.decode('utf-8', 'replace')}"
            )
        return res

    def start(self):
        self.run_in(
            "new-session", "-d", "-s", "inner", "-x", "80", "-y", "24",
            "sh", "-c", "trap '' INT QUIT TSTP; stty raw -echo 2>/dev/null || true; while :; do cat >/dev/null; sleep 1; done",
        )
        self.run_in("set-option", "-g", "remain-on-exit", "on")
        self.run_in("set-option", "-g", "prefix", "None")
        self.run_in("set-option", "-g", "escape-time", "0")
        self.run_in("set-option", "-g", "status", "on")
        self.run_in("set-option", "-g", "window-size", "manual")
        self.run_in("unbind-key", "-a", "-T", "root")
        self.run_in("bind-key", "-n", "F12", "set-option", "-g", "@sync", "1")

        attach_cmd = (
            f"stty erase '^?'; exec {self.tmux} -u -L {self.in_sock} -f /dev/null attach-session -t inner"
        )
        self.run_out("new-session", "-d", "-s", "outer", "-x", "80", "-y", "24", "sh", "-c", attach_cmd)
        self.run_out("set-option", "-g", "status", "off")
        self.run_out("set-option", "-g", "prefix", "None")
        self.run_out("set-option", "-g", "escape-time", "0")

        deadline = time.monotonic() + 10.0
        while time.monotonic() < deadline:
            res = self.run_in("list-clients", "-F", "#{client_name}", check=False)
            lines = [ln for ln in res.stdout.decode("utf-8", "replace").splitlines() if ln.strip()]
            if lines:
                self.client = lines[0].strip()
                break
            time.sleep(0.02)
        if not self.client:
            raise SetupError("inner client did not attach within 10s")

        self._load_completions()
        self.drain_sync()

    def _load_completions(self):
        names = set()
        res = self.run_in("list-commands")
        for line in res.stdout.splitlines():
            if line:
                first = line.split(b" ", 1)[0]
                if first:
                    names.add(first)
        res_alias = self.run_in("show-options", "-g", "command-alias", check=False)
        for line in res_alias.stdout.splitlines():
            if b" " in line:
                val = line.split(b" ", 1)[1]
                if val.startswith(b'"') and val.endswith(b'"') and len(val) >= 2:
                    val = val[1:-1]
                if b"=" in val:
                    alias_name = val.split(b"=", 1)[0]
                    if alias_name:
                        names.add(alias_name)
        self.completions = sorted(names)
        later = set(LAYOUT_NAMES)
        for scope in ("-sH", "-gH", "-gwH"):
            res_options = self.run_in("show-options", scope)
            for line in res_options.stdout.splitlines():
                name = line.split(b" ", 1)[0].split(b"[", 1)[0]
                if name:
                    later.add(name)
        self.later_completions = sorted(later)

    def stop(self):
        for sock in (self.out_sock, self.in_sock):
            try:
                subprocess.run(
                    self._cmd(sock, "kill-server"),
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    env=self.env,
                    timeout=5,
                )
            except (OSError, subprocess.SubprocessError):
                pass

    def send_pty_bytes(self, payload):
        if not payload:
            return
        hex_args = [f"{b:02x}" for b in payload]
        self.run_out("send-keys", "-t", "outer:0.0", "-H", *hex_args)

    def drain_sync(self, timeout=5.0):
        self.sync_seq += 1
        token = str(self.sync_seq)
        self.run_in("bind-key", "-n", "F12", "set-option", "-g", "@sync", token)
        self.run_in("set-option", "-g", "@sync", "0")
        self.send_pty_bytes(SPECIAL_KEY_BYTES["F12"])
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            res = self.run_in("show-options", "-gqv", "@sync")
            if res.stdout.strip() == token.encode("ascii"):
                return True
            time.sleep(0.005)
        return False

    def wait_opened(self, token, timeout=5.0):
        deadline = time.monotonic() + timeout
        expected = token.encode("ascii")
        while time.monotonic() < deadline:
            res = self.run_in("show-options", "-gqv", "@opened")
            if res.stdout.strip() == expected:
                return
            time.sleep(0.003)
        raise SetupError(f"prompt did not open within {timeout}s")

    def seed_history(self, entries):
        for idx, (htype, hbytes) in enumerate(entries):
            token = f"seed-{self.sync_seq}-{idx}"
            self.run_in("set-option", "-g", "@opened", "0")
            cmd = self._cmd(
                self.in_sock,
                "set-option", "-g", "@opened", token, ";",
                "command-prompt", "-l", "-t", self.client, "-T", htype,
                "-I", hbytes, "set-option -g @seed 1",
            )
            proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=self.env)
            try:
                self.wait_opened(token)
                self.send_pty_bytes(b"\x0d")
                proc.wait(timeout=5)
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait()

    def clear_buffers(self):
        while True:
            res = self.run_in("list-buffers", check=False)
            if res.returncode != 0 or not res.stdout.strip():
                break
            self.run_in("delete-buffer", check=False)

    def capture_prompt_view(self, timeout=1.0):
        deadline = time.monotonic() + timeout
        last_line = ""
        last_cx = 0
        while True:
            cur = self.run_out(
                "display-message", "-t", "outer:0.0", "-p", "#{cursor_x} #{cursor_y}"
            ).stdout.decode("utf-8", "replace").strip().split()
            cx = int(cur[0]) if len(cur) >= 2 and cur[0].isdigit() else 0
            cy = int(cur[1]) if len(cur) >= 2 and cur[1].isdigit() else 0
            cap = self.run_out(
                "capture-pane", "-t", "outer:0.0", "-p", "-S", "23", "-E", "23"
            ).stdout.decode("utf-8", "replace").splitlines()
            line = cap[0].rstrip(" ") if cap else ""
            last_line = line
            last_cx = cx
            if cy == 23 and not line.startswith("[inner] "):
                return f"view {cx} {line.encode('utf-8').hex()}"
            if time.monotonic() >= deadline:
                return f"view {last_cx} {last_line.encode('utf-8').hex()}"
            time.sleep(0.01)

    def run_case(self, case_idx, case, capture_view=False):
        sentinel = f"__PROMPT_UNSET_{case_idx}__".encode("ascii")
        self.run_in("clear-prompt-history")
        self.clear_buffers()
        self.run_in("set-option", "-g", "status-keys", case["mode"])
        ws = case["word_separators"] if case["word_separators"] is not None else DEFAULT_WORD_SEPARATORS
        self.run_in("set-option", "-g", "word-separators", ws)
        hlimit = str(case["history_limit"] if case["history_limit"] is not None else 100)
        self.run_in("set-option", "-g", "prompt-history-limit", hlimit)
        if case["paste"] is not None:
            self.run_in("load-buffer", "-", stdin_bytes=case["paste"])
        if case["history"]:
            self.seed_history(case["history"])

        self.run_in("set-option", "-g", "@result", sentinel)
        self.run_in("set-option", "-g", "@opened", "0")
        self.sync_seq += 1
        sync_token = str(self.sync_seq)
        self.run_in("bind-key", "-n", "F12", "set-option", "-g", "@sync", sync_token)
        self.run_in("set-option", "-g", "@sync", "0")

        open_token = f"open-{case_idx}-{sync_token}"
        is_incremental = "incremental" in case["flags"] or "i" in case["flags"]
        cmd = self._build_prompt_cmd(open_token, case)
        pty_bytes = b"".join(key_to_pty_bytes(k) for k in case["keys"])
        view_line = None

        if is_incremental:
            res = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=self.env, timeout=10)
            if res.returncode != 0:
                raise SetupError(f"incremental command-prompt failed: {res.stderr.decode('utf-8', 'replace')}")
            if capture_view:
                view_line = self.capture_prompt_view()
            self.send_pty_bytes(pty_bytes + SPECIAL_KEY_BYTES["F12"])
            closed = self._wait_sync(sync_token, timeout=5.0)
            if not closed:
                self._force_close()
            raw_val = self._read_result()
            if not closed:
                outcome = format_outcome_line("open", raw_val)
            elif raw_val == sentinel:
                outcome = "cancelled"
            else:
                outcome = format_outcome_line("accepted", raw_val)
            return f"{view_line}\n{outcome}" if capture_view else outcome

        proc = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=self.env)
        closed = False
        try:
            self.wait_opened(open_token)
            if capture_view:
                view_line = self.capture_prompt_view()
            self.send_pty_bytes(pty_bytes + SPECIAL_KEY_BYTES["F12"])
            try:
                proc.wait(timeout=3.0)
                closed = True
            except subprocess.TimeoutExpired:
                closed = False
            if closed:
                if not self._wait_sync(sync_token, timeout=5.0):
                    raise SetupError(f"case {case['name']}: sync sentinel did not arrive")
            else:
                self._force_close()
                proc.wait(timeout=5.0)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait()

        raw_val = self._read_result()
        if case["kind"] == "confirm":
            if not closed:
                outcome = "open"
            elif raw_val == b"CONFIRMED":
                outcome = "confirmed"
            elif raw_val == sentinel:
                outcome = "declined"
            else:
                raise SetupError(f"unexpected confirm @result: {raw_val!r}")
        elif not closed:
            outcome = format_outcome_line("open", b"")
        elif raw_val == sentinel:
            outcome = "cancelled"
        else:
            outcome = format_outcome_line("accepted", raw_val)
        return f"{view_line}\n{outcome}" if capture_view else outcome

    def _build_prompt_cmd(self, open_token, case):
        if case["kind"] == "confirm":
            args = ["confirm-before", "-t", self.client]
            if case["default_yes"]:
                args.append("-y")
            if case["confirm_key"] is not None:
                args.extend(["-c", case["confirm_key"]])
            if case["prompts"] is not None:
                args.extend(["-p", case["prompts"]])
            args.append("set-option -g @result CONFIRMED")
            return self._cmd(self.in_sock, "set-option", "-g", "@opened", open_token, ";", *args)

        args = ["command-prompt", "-t", self.client, "-T", case["type"]]
        flag_map = {
            "single": "-1",
            "1": "-1",
            "numeric": "-N",
            "N": "-N",
            "incremental": "-i",
            "i": "-i",
            "key": "-k",
            "k": "-k",
            "bspace_exit": "-e",
            "e": "-e",
            "literal": "-l",
            "l": "-l",
        }
        for flag in case["flags"]:
            if flag in flag_map:
                args.append(flag_map[flag])
        if case["prompts"] is not None:
            args.extend(["-p", case["prompts"]])
        if case["initial"] is not None:
            args.extend(["-I", case["initial"]])
        if case["template"] is not None:
            tpl = b"set-option -g @result '" + case["template"] + b"'"
        else:
            tpl = b"set-option -g @result '%%'"
        args.append(tpl)
        return self._cmd(self.in_sock, "set-option", "-g", "@opened", open_token, ";", *args)

    def _wait_sync(self, token, timeout=5.0):
        deadline = time.monotonic() + timeout
        expected = token.encode("ascii")
        while time.monotonic() < deadline:
            res = self.run_in("show-options", "-gqv", "@sync")
            if res.stdout.strip() == expected:
                return True
            time.sleep(0.004)
        return False

    def _force_close(self):
        self.send_pty_bytes(SPECIAL_KEY_BYTES["Escape"] + b"\x03")
        self.drain_sync(timeout=3.0)

    def _read_result(self):
        res = self.run_in("show-options", "-gv", "@result")
        data = res.stdout
        if data.endswith(b"\n"):
            data = data[:-1]
        return data


def format_outcome_line(tag, data):
    if not data:
        return f"{tag} -"
    return f"{tag} {data.hex()}"


def run_driver(model_exe, case, completions, later_completions, engine_mode=False):
    stdin_bytes = format_driver_input(case, completions, later_completions)
    cmd = [model_exe, "--engine"] if engine_mode else [model_exe]
    res = subprocess.run(
        cmd,
        input=stdin_bytes,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=10,
    )
    if res.returncode != 0:
        raise SetupError(
            f"driver failed on {case['name']} (exit {res.returncode}): {res.stderr.decode('utf-8', 'replace')}"
        )
    return res.stdout.decode("utf-8", "replace").strip()


def serialize_case(case):
    return {
        "name": case["name"],
        "kind": case["kind"],
        "mode": case["mode"],
        "type": case["type"],
        "flags": case["flags"],
        "prompts_hex": None if case["prompts"] is None else case["prompts"].hex(),
        "initial_hex": None if case["initial"] is None else case["initial"].hex(),
        "template_hex": None if case["template"] is None else case["template"].hex(),
        "word_separators_hex": None if case["word_separators"] is None else case["word_separators"].hex(),
        "paste_hex": None if case["paste"] is None else case["paste"].hex(),
        "confirm_key_hex": None if case["confirm_key"] is None else case["confirm_key"].hex(),
        "default_yes": case["default_yes"],
        "history": [[t, b.hex()] for t, b in case["history"]],
        "keys": case["keys"],
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--tmux", required=True)
    parser.add_argument("--model", default=None)
    parser.add_argument("--out", required=True)
    parser.add_argument("--random", type=int, default=0)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--cases", default=None)
    parser.add_argument("--tmux-only", action="store_true")
    parser.add_argument("--engine", action="store_true")
    args = parser.parse_args()

    if not args.tmux_only and not args.model:
        parser.error("--model is required unless --tmux-only is set")
    if args.random <= 0 and not args.cases:
        parser.error("pass --random N and/or --cases DIR")

    try:
        cases = []
        fixed_count = 0
        if args.cases:
            fixed = load_fixed_cases(Path(args.cases))
            fixed_count = len(fixed)
            cases.extend(fixed)
        if args.random > 0:
            cases.extend(generate_random_cases(args.random, args.seed))

        if not args.tmux_only and not Path(args.model).is_file():
            raise SetupError(f"model executable not found: {args.model}")

        check_reference = import_check_reference()
        if check_reference is not None:
            try:
                tmux_bin, reference = check_reference(args.tmux)
            except SystemExit as exc:
                raise SetupError(str(exc)) from exc
        else:
            tmux_bin = args.tmux
            reference = {"tmux": tmux_bin}

        out_dir = Path(args.out)
        out_dir.mkdir(parents=True, exist_ok=True)

        mismatches = []
        accepted = 0
        cancelled = 0
        confirmed = 0
        declined = 0

        with tempfile.TemporaryDirectory(prefix="mux-prompttest-") as tmpdir:
            nested = NestedTmux(tmux_bin, tmpdir)
            try:
                nested.start()
                for idx, case in enumerate(cases):
                    tmux_out = nested.run_case(idx, case, capture_view=args.engine)
                    outcome_line = tmux_out.splitlines()[-1]
                    tag = outcome_line.split(" ", 1)[0]
                    if tag == "accepted":
                        accepted += 1
                    elif tag == "cancelled":
                        cancelled += 1
                    elif tag == "confirmed":
                        confirmed += 1
                    elif tag == "declined":
                        declined += 1
                    if args.tmux_only:
                        continue
                    model_out = run_driver(
                        args.model,
                        case,
                        nested.completions,
                        nested.later_completions,
                        engine_mode=args.engine,
                    )
                    if tmux_out != model_out:
                        mismatches.append({
                            "index": idx,
                            "name": case["name"],
                            "tmux": tmux_out,
                            "model": model_out,
                            "case": serialize_case(case),
                        })
            finally:
                nested.stop()

        payload = {
            "mode": "prompt",
            "tmux_only": args.tmux_only,
            **reference,
            "seed": args.seed,
            "random_count": args.random,
            "fixed_count": fixed_count,
            "total": len(cases),
            "accepted": accepted,
            "cancelled": cancelled,
            "confirmed": confirmed,
            "declined": declined,
            "mismatched": len(mismatches),
            "mismatches": mismatches,
        }
        out_path = out_dir / "prompt-report.json"
        out_path.write_text(json.dumps(payload, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")

        summary = (
            f"prompt: {len(cases)} cases ({args.random} random, {fixed_count} fixed), "
            f"{accepted} accepted, {cancelled} cancelled, {confirmed} confirmed, {declined} declined, "
            f"{len(mismatches)} mismatched"
        )
        if args.tmux_only:
            summary += " (tmux-only)"
        print(summary)
        return 1 if mismatches else 0
    except SetupError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
