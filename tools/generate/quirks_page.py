#!/usr/bin/env python3
import argparse
import checkout
import json
import re
import shlex
import subprocess
import sys
import textwrap
from pathlib import Path

REGISTRY = "compat/quirks.json"
HARNESS_RULES = ("compat/server_known.json", "compat/layout_json_known.json")
HARNESS_NOTES = "docs/differences.md"

HARNESS_RULE_RECORDS = {
    "upstream-tmux-last-session-aba": "server.client-last-session-dangling-pointer",
    "upstream-tmux-last-session-aba-switch": "server.client-last-session-dangling-pointer",
}

SAME = "same as tmux"
FIXED = "fixed"
OPEN = "not covered"
STATES = (SAME, FIXED, OPEN)

STATE_MEANS = {
    SAME: "The library keeps the behavior and answers as tmux does.",
    FIXED: (
        "The library answers differently on purpose. A record under `conformance/` holds the "
        "commands, tmux's answer and the library's."
    ),
    OPEN: (
        "Nothing is settled yet: the fix is decided and has no record, the quirk needs a part "
        "the library does not have, or no decision is written down."
    ),
}

FORMS = ("parse", "find", "format", "options", "stores", "server")
FORM_KEYS = {"commands", "observe", "client", "clients", "steps", "env", "pane"}
EXPECT_KEYS = {
    "alive",
    "hung",
    "lines",
    "exit",
    "stdout",
    "stderr",
    "stderr_any",
    "stdout_hex",
    "pane_hex",
}
PARSE_EXPECT_KEYS = {"ok", "printed_hex", "output_hex", "error", "hidden"}
PARSE_LABELS = {"string": "Command string", "argv": "Argument list", "file": "Config file"}

FORM_STARTS = (
    ("window", "`Start` creates the server and its one session."),
    ("parse", "The server starts with `exit-empty` off and no session."),
    (
        "find",
        "The server starts with `exit-empty` off, `default-command` set to `cat` and "
        "`automatic-rename` off for every window.",
    ),
    (
        "format",
        "The server starts with `exit-empty` off, `default-command` set to `cat` and "
        "`automatic-rename` off for every window.",
    ),
    (
        "options",
        "A setup that begins with `new-session` starts the server. Any other starts it with "
        "`exit-empty` off.",
    ),
    (
        "stores",
        "A setup that begins with `new-session` starts the server. Any other starts it with "
        "`exit-empty` off.",
    ),
    ("server", "The server starts with `exit-empty` off and `automatic-rename` off for every window."),
)

FIELD_MEANS = (
    (
        "Start",
        "The `tmux` call that starts the server. Every call in a replay uses `-f /dev/null` "
        "unless the entry has a config.",
    ),
    (
        "Config, File",
        "The config the server starts with and the files it reads. `{dir}` stands for the "
        "folder that holds them.",
    ),
    ("Setup, Commands", "One `tmux` call each, in order."),
    ("Environment", "Variables set for the observing call."),
    (
        "Clients, Steps",
        "Control mode clients (`tmux -C attach-session`) attached to the named sessions, "
        "then what happens, in order.",
    ),
    ("Client", "One control mode client attached to that session sends the observe line."),
    ("Observe", "The last call. What it prints is the quirk."),
    (
        "Command string",
        "Bytes tmux parses as commands. They go in with `set-option -s default-client-command` "
        "and come back with `show-options -sv default-client-command`.",
    ),
    (
        "Argument list",
        "Arguments tmux parses as commands. They go in with `bind-key` and come back with "
        "`list-keys -F '#{key_command}'`.",
    ),
    ("Config file", "Bytes given to `source-file -n -v -` on standard input."),
    ("tmux prints", "Standard output, one line of output per line of the cell."),
    ("Reason", "Why tmux does it, read from its source."),
    ("Last seen in", "The last tmux version that had the bug. `tmux prints` is from that version."),
    ("Fixed in", "The tmux version and commit that fixed it."),
    ("tmux now", "What tmux does since the fix."),
    ("Library prints", "The library's answer to the same replay."),
    (
        "Recorded run",
        "The commands of the library's record, where they are not the replay's. `tmux there` "
        "and `Library there` are the two answers to that run.",
    ),
    ("`\\n`, `\\xNN`", "One byte that has no printable form."),
)

PROSE_SPECIAL = re.compile(r"([\\`*\[<|~$&])")
LONE_UNDERSCORE = re.compile(r"(?<![A-Za-z0-9])_|_(?![A-Za-z0-9])")
LINK = re.compile(r"\s*\[[^\]]*\]\([^)]*\)")
NOTE_ROW = re.compile(r"^\|\s*`([^`|]+)`\s*\|(.*)\|\s*$")
SENTENCE_END = re.compile(r"(?<=[.!?])\s+")
LINK_TEXT = re.compile(r"\[[^\]]*\]\(")


def default_source(repo_root: Path) -> Path:
    return checkout.tmuxspec(repo_root)


def read_source(source: Path, commit, path: str) -> str:
    if commit is None:
        return (source / path).read_text(encoding="utf-8")
    done = subprocess.run(
        ["git", "-C", str(source), "show", f"{commit}:{path}"],
        capture_output=True,
    )
    if done.returncode != 0:
        reason = done.stderr.decode("utf-8", "replace").strip()
        raise SystemExit(f"{source}: cannot read {path} at {commit}: {reason}")
    return done.stdout.decode("utf-8")


def fixed_upstream(registry) -> list:
    resolved = registry.get("resolved", [])
    for quirk in resolved:
        check_keys(f"{quirk['id']} fixed", quirk["fixed"], {"version", "commit"})
    return resolved


def load_records(directory: Path) -> dict:
    records = {}
    for path in sorted(directory.glob("differences*.json")):
        for record in json.loads(path.read_text(encoding="utf-8"))["differences"]:
            records.setdefault(record["id"], []).append((path.name, record))
    return records


def load_decisions(path: Path) -> dict:
    listed = json.loads(path.read_text(encoding="utf-8"))["decisions"]
    return {entry["id"]: entry for entry in listed}


def check_keys(where: str, found, allowed) -> None:
    extra = sorted(set(found) - set(allowed))
    if extra:
        raise SystemExit(f"{where}: unknown keys {', '.join(extra)}")


def library_state(quirk_id: str, records: dict, decisions: dict) -> str:
    kinds = {record["decision"] for _, record in records.get(quirk_id, [])}
    check_keys(f"record {quirk_id}", kinds, {"fix", "keep", "deferred"})
    if "fix" in kinds:
        return FIXED
    if "keep" in kinds:
        return SAME
    if not kinds and decisions.get(quirk_id, {}).get("proposal") == "keep":
        return SAME
    return OPEN


def fix_record(quirk_id: str, records: dict):
    for _, record in records.get(quirk_id, []):
        if record["decision"] == "fix":
            return record
    return None


def visible(text: str) -> str:
    out = []
    for ch in text:
        if ch == "\n":
            out.append("\\n")
        elif ch == "\t":
            out.append("\\t")
        elif ord(ch) < 0x20 or ord(ch) == 0x7F:
            out.append(f"\\x{ord(ch):02x}")
        else:
            out.append(ch)
    return "".join(out)


def bytes_text(data: bytes) -> str:
    return "".join(chr(b) if 0x20 <= b < 0x7F else f"\\x{b:02x}" for b in data)


def printable(data: bytes) -> bool:
    return all(0x20 <= b < 0x7F or b == 0x0A for b in data)


def code(text: str) -> str:
    shown = visible(text)
    if not shown:
        return "(empty)"
    if "\\|" in shown:
        escaped = "".join(ch if ch.isalnum() or ch == " " else f"&#{ord(ch)};" for ch in shown)
        return f"<code>{escaped}</code>"
    longest = max((len(run) for run in re.findall(r"`+", shown)), default=0)
    fence = "`" * (longest + 1)
    edge_tick = shown[0] == "`" or shown[-1] == "`"
    edge_space = shown[0] == " " and shown[-1] == " " and shown.strip() != ""
    pad = " " if edge_tick or edge_space else ""
    return fence + pad + shown.replace("|", "\\|") + pad + fence


def prose(text: str) -> str:
    flat = " ".join(text.split())
    return LONE_UNDERSCORE.sub(r"\\_", PROSE_SPECIAL.sub(r"\\\1", flat))


def lines_cell(lines) -> str:
    if not lines:
        return "nothing"
    return "<br>".join("(empty line)" if line == "" else code(line) for line in lines)


def text_lines(text: str) -> str:
    lines = text.split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    if not lines:
        return "empty"
    runs = []
    for line in lines:
        if runs and runs[-1][0] == line:
            runs[-1][1] += 1
        else:
            runs.append([line, 1])
    shown = []
    for line, count in runs:
        cell = "(empty line)" if line == "" else code(line)
        shown.append(cell if count == 1 else f"{cell} ({count} times)")
    return "<br>".join(shown)


def bytes_cell(data: bytes) -> str:
    if not data:
        return "nothing"
    shown = code(bytes_text(data))
    if printable(data) and b"\n" not in data:
        return shown
    return f"{shown}, in hex {code(data.hex())}"


def byte_lines(data: bytes) -> str:
    lines = data.split(b"\n")
    if lines and lines[-1] == b"":
        lines.pop()
    if not lines:
        return "nothing"
    return "<br>".join("(empty line)" if not line else code(bytes_text(line)) for line in lines)


def table(header, rows, aligns=None) -> str:
    width = len(header)
    lines = [
        "| " + " | ".join(header) + " |",
        "| " + " | ".join(aligns or ["---"] * width) + " |",
    ]
    for row in rows:
        if len(row) != width or any("\n" in cell for cell in row):
            raise SystemExit(f"table row does not fit {header}: {row}")
        lines.append("| " + " | ".join(row) + " |")
    return "\n".join(lines)


def paragraph(text: str) -> str:
    flat = LINK_TEXT.sub(lambda found: found.group(0).replace(" ", "\0"), " ".join(text.split()))
    filled = textwrap.fill(flat, width=100, break_long_words=False, break_on_hyphens=False)
    return filled.replace("\0", " ")


def anchor(title: str) -> str:
    kept = "".join(ch for ch in title.lower() if ch.isalnum() or ch in " -_")
    return kept.replace(" ", "-")


def link(quirk_id: str) -> str:
    return f"[`{quirk_id}`](#{anchor(quirk_id)})"


def reference_pattern(ids):
    areas = sorted({quirk_id.split(".", 1)[0] for quirk_id in ids})
    return re.compile(r"\b(?:%s)\.[a-z0-9]+(?:-[a-z0-9]+)+\b" % "|".join(map(re.escape, areas)))


def drop_unknown_references(text: str, known, pattern) -> str:
    if all(found in known for found in pattern.findall(text)):
        return text
    kept = [
        sentence
        for sentence in SENTENCE_END.split(text)
        if all(found in known for found in pattern.findall(sentence))
    ]
    return " ".join(kept)


def replay_form(quirk) -> str:
    found = [form for form in FORMS if form in quirk]
    if len(found) == 1:
        return found[0]
    if not found and "window" in quirk:
        return "window"
    raise SystemExit(f"{quirk['id']}: no replay form this generator knows")


def window_rows(quirk) -> list:
    width, height = quirk["window"]
    rows = []
    startup = quirk.get("startup")
    if startup is not None:
        check_keys(f"{quirk['id']} startup", startup, {"files", "config"})
        for name, text in startup.get("files", {}).items():
            rows.append((f"File {code(name)}", text_lines(text)))
        rows.append(("Config", text_lines(startup["config"])))
    rows.append(("Start", code(f"new-session -d -x {width} -y {height}")))
    if quirk["commands"]:
        rows.append(("Commands", lines_cell(quirk["commands"])))
    rows.append(("Observe", code(quirk["observe"])))
    return rows


def step_text(quirk_id: str, step) -> str:
    if "send" in step:
        return f"client {step['client']} sends {code(step['send'])}"
    if "run" in step:
        return f"a `tmux` call runs {code(step['run'])}"
    if "wait" in step:
        return f"client {step['wait']} gets its answer"
    raise SystemExit(f"{quirk_id}: unknown step {step}")


def form_rows(quirk, form: str) -> list:
    spec = quirk[form]
    check_keys(f"{quirk['id']} {form}", spec, FORM_KEYS)
    rows = []
    if spec.get("pane"):
        rows.append(
            ("Pane", "`new-session -d -E -s s0` with a program that records what the pane is sent")
        )
    if spec["commands"]:
        rows.append(("Setup", lines_cell(spec["commands"])))
    if spec.get("env"):
        pairs = [f"{name}={value}" for name, value in sorted(spec["env"].items())]
        rows.append(("Environment", lines_cell(pairs)))
    if "clients" in spec:
        names = ", ".join(code(name) for name in spec["clients"])
        rows.append(("Clients", f"numbered from 0, attached to {names}"))
    if "steps" in spec:
        steps = "<br>".join(step_text(quirk["id"], step) for step in spec["steps"])
        rows.append(("Steps", steps))
    if "client" in spec:
        rows.append(("Client", f"attached to {code(spec['client'])}"))
    rows.append(("Observe", code(spec["observe"])))
    return rows


def parse_rows(quirk) -> list:
    spec = quirk["parse"]
    check_keys(f"{quirk['id']} parse", spec, {"kind", "hex", "hidden"})
    kind = spec["kind"]
    if kind not in PARSE_LABELS:
        raise SystemExit(f"{quirk['id']}: unknown parse kind {kind}")
    if kind == "argv":
        items = [bytes.fromhex(item) for item in spec["hex"]]
        shown = code(shlex.join(bytes_text(item) for item in items))
        plain = all(printable(item) for item in items)
        raw = " ".join(spec["hex"])
    else:
        data = bytes.fromhex(spec["hex"])
        shown = byte_lines(data)
        plain = printable(data)
        raw = spec["hex"]
    rows = [(PARSE_LABELS[kind], shown)]
    if not plain:
        rows.append(("In hex", code(raw)))
    expect = quirk["expect"]
    check_keys(f"{quirk['id']} expect", expect, PARSE_EXPECT_KEYS)
    if "printed_hex" in expect:
        rows.append(("tmux prints", bytes_cell(bytes.fromhex(expect["printed_hex"]))))
    if "output_hex" in expect:
        rows.append(("tmux prints", byte_lines(bytes.fromhex(expect["output_hex"]))))
    if "error" in expect:
        rows.append(("tmux fails with", code(expect["error"])))
    if "hidden" in expect:
        names = ", ".join(code(name) for name in expect["hidden"]) or "none"
        rows.append(("Hidden variables left", names))
    return rows


def expect_rows(quirk) -> list:
    expect = quirk["expect"]
    check_keys(f"{quirk['id']} expect", expect, EXPECT_KEYS)
    if not expect.get("alive", True):
        if expect.get("hung"):
            return [("tmux", "the server stops answering")]
        return [("tmux", "the server exits")]
    rows = []
    printed = expect.get("lines", expect.get("stdout"))
    if printed is not None:
        rows.append(("tmux prints", lines_cell(printed)))
    if "stdout_hex" in expect:
        rows.append(("Output in hex", code(expect["stdout_hex"])))
    if "stderr_any" in expect:
        choices = " or ".join(lines_cell(choice) for choice in expect["stderr_any"])
        rows.append(("On standard error", choices))
    elif expect.get("stderr"):
        rows.append(("On standard error", lines_cell(expect["stderr"])))
    if "exit" in expect:
        rows.append(("Exit status", str(expect["exit"])))
    if "pane_hex" in expect:
        rows.append(("Pane receives", bytes_cell(bytes.fromhex(expect["pane_hex"]))))
    return rows


def replay_rows(quirk) -> list:
    form = replay_form(quirk)
    if form == "parse":
        return parse_rows(quirk)
    if form == "window":
        return window_rows(quirk) + expect_rows(quirk)
    return form_rows(quirk, form) + expect_rows(quirk)


def record_commands(record) -> list:
    if "commands_hex" in record:
        return [
            [bytes_text(bytes.fromhex(item)) for item in command]
            for command in record["commands_hex"]
        ]
    return record["commands"]


def run_cell(record) -> str:
    shown = []
    for command in record_commands(record):
        if len(command) == 1 and " " in command[0]:
            shown.append(prose(command[0]))
        else:
            shown.append(code(shlex.join(command)))
    return "<br>".join(shown) if shown else "nothing"


def answer_lines(value, name: str) -> list:
    if f"{name}_hex" in value:
        lines = bytes.fromhex(value[f"{name}_hex"]).split(b"\n")
        if lines and lines[-1] == b"":
            lines.pop()
        return [bytes_text(line) for line in lines]
    return (value.get(name) or "").splitlines()


def tmux_answer(record) -> str:
    value = record["tmux"]
    if isinstance(value, str):
        return code(value)
    check_keys(
        f"record {record['id']} tmux",
        value,
        {"exit", "stdout", "stderr", "behavior", "stdout_hex", "stderr_hex"},
    )
    parts = []
    if "behavior" in value:
        parts.append(prose(value["behavior"]))
    parts.extend(
        "(empty line)" if line == "" else code(line) for line in answer_lines(value, "stdout")
    )
    parts.extend(f"error {code(line)}" for line in answer_lines(value, "stderr"))
    if value["exit"] != 0:
        parts.append(f"exit status {value['exit']}")
    return "<br>".join(parts) if parts else "prints nothing"


def library_answer(record) -> str:
    value = record["library"]
    if isinstance(value, str):
        return code(value)
    check_keys(
        f"record {record['id']} library",
        value,
        {"ok", "lines", "error", "lines_hex", "error_hex"},
    )
    if "lines_hex" in value:
        lines = [bytes_text(bytes.fromhex(line)) for line in value["lines_hex"]]
    else:
        lines = value.get("lines") or []
    parts = ["(empty line)" if line == "" else code(line) for line in lines]
    if not value["ok"]:
        error = " ".join(answer_lines(value, "error"))
        parts.append(f"error {code(error)}" if error else "fails with no message")
    return "<br>".join(parts) if parts else "prints nothing"


def fixed_cell(quirk) -> str:
    fixed = quirk["fixed"]
    return f"{prose(fixed['version'])} ({code(fixed['commit'][:12])})"


def library_cell(quirk_id: str, state: str, records: dict) -> str:
    if state != FIXED:
        return state
    return f"{FIXED}: {library_answer(fix_record(quirk_id, records))}"


def replay_commands(quirk) -> list:
    form = replay_form(quirk)
    if form == "parse":
        if quirk["parse"]["kind"] != "string":
            return []
        text = bytes_text(bytes.fromhex(quirk["parse"]["hex"]))
        store = ["set-option", "-s", "default-client-command", text]
        return [[store, ["show-options", "-sv", "default-client-command"]]]
    spec = quirk if form == "window" else quirk[form]
    setup = [shlex.split(command) for command in spec["commands"]]
    return [setup, setup + [shlex.split(spec["observe"])]]


def library_rows(quirk, state: str, records: dict, decisions: dict, tidy) -> list:
    quirk_id = quirk["id"]
    found = records.get(quirk_id, [])
    if state == FIXED:
        record = fix_record(quirk_id, records)
        files = ", ".join(
            f"[`{name}`](../conformance/{name})" for name in dict.fromkeys(name for name, _ in found)
        )
        rows = [("Library", f"{FIXED}. {prose(tidy(record['why']))}")]
        if record_commands(record) in replay_commands(quirk):
            rows.append(("Library prints", library_answer(record)))
        else:
            rows.append(("Recorded run", run_cell(record)))
            rows.append(("tmux there", tmux_answer(record)))
            rows.append(("Library there", library_answer(record)))
        rows.append(("Record", files))
        return rows
    decision = decisions.get(quirk_id)
    if state == SAME:
        why = found[0][1]["why"] if found else decision["why"]
        return [("Library", f"{SAME}. {prose(tidy(why))}")]
    if found:
        return [("Library", f"{OPEN}. {prose(tidy(found[0][1]['why']))}")]
    if decision is not None and decision.get("proposal") == "fix":
        return [("Library", f"{OPEN}. A fix is decided and has no record yet.")]
    return [("Library", f"{OPEN}. No decision is written down yet.")]


def reported_cell(value) -> str:
    if value is True:
        return "yes"
    if value is False or value is None:
        return "no"
    return prose(str(value))


def harness_rules(read, registry_ids) -> list:
    notes = {}
    for line in read(HARNESS_NOTES).splitlines():
        match = NOTE_ROW.match(line)
        if match:
            notes[match.group(1)] = match.group(2)
    rules = []
    for path in HARNESS_RULES:
        for rule in json.loads(read(path)):
            if rule["id"] not in notes:
                raise SystemExit(f"{path}: rule {rule['id']} has no row in {HARNESS_NOTES}")
            text = LINK.sub("", notes[rule["id"]]).strip().rstrip("·").strip()
            named = [found for found in re.findall(r"`([^`]+)`", text) if found in registry_ids]
            rules.append((rule["id"], text, list(dict.fromkeys(named))))
    return rules


def render(registry, model_commit, rules, records, decisions) -> str:
    quirks = list(registry["quirks"])
    resolved = fixed_upstream(registry)
    listed = {quirk["id"] for quirk in quirks + resolved}
    if len(listed) != len(quirks) + len(resolved):
        raise SystemExit(f"{REGISTRY}: an id is listed twice")

    known = listed | set(records)
    pattern = reference_pattern(known)

    def tidy(text: str) -> str:
        return drop_unknown_references(text, known, pattern)

    areas = {}
    for quirk in quirks:
        areas.setdefault(quirk["id"].split(".", 1)[0], []).append(quirk)
    state = {quirk["id"]: library_state(quirk["id"], records, decisions) for quirk in quirks}
    for quirk in resolved:
        state[quirk["id"]] = FIXED if fix_record(quirk["id"], records) else SAME
    own = {quirk_id: found for quirk_id, found in records.items() if quirk_id not in listed}
    limits = {quirk_id: found for quirk_id, found in own.items() if quirk_id.startswith("limit.")}
    changes = {quirk_id: found for quirk_id, found in own.items() if quirk_id not in limits}
    outside = [rule for rule in rules if not rule[2]]

    blocks = []
    headings = set()

    def heading(level: int, title: str) -> None:
        slug = anchor(title)
        if slug in headings:
            raise SystemExit(f"two headings share the anchor {slug}")
        headings.add(slug)
        blocks.append("#" * level + " " + title)

    pin = registry["pin"]
    total = len(quirks)
    reported = sum(1 for quirk in quirks if quirk.get("reported_upstream") not in (False, None))

    heading(1, "tmux quirks")
    blocks.append(
        paragraph(
            f"""A quirk is a tmux behavior that looks wrong: a crash, a hang, an answer that
            depends on memory tmux has already freed, or a result nobody would ask for. This page
            lists the {total} quirks found by tmuxspec, a Lean model of tmux, and what the library does about each one."""
        )
    )
    origin = f"""Each quirk has a replay: commands that show it on a real tmux. The replays were
        run on tmux {pin['version']} at commit `{pin['commit']}`."""
    if model_commit is not None:
        origin += f""" The list is the model's registry at commit `{model_commit}`, last changed
            on {registry['updated_on']}."""
    if reported == 0:
        origin += " None of the quirks has been reported upstream yet."
    else:
        origin += f" {reported} of the quirks have been reported upstream."
    if resolved:
        origin += f""" Upstream has fixed {len(resolved)} more since they were found. Those are
            under [fixed upstream](#fixed-upstream) and in no count."""
    blocks.append(paragraph(origin))

    contents = [
        "- [Counts](#counts)",
        "- Quirks by area: " + ", ".join(f"[{area}](#{anchor(area)})" for area in areas),
        "- [Fixed upstream](#fixed-upstream)",
        "- [Reading a replay](#reading-a-replay)",
        "- [Replays](#replays)",
        "- [Harness rules](#harness-rules)",
        "- [Differences the library records on its own](#differences-the-library-records-on-its-own)",
    ]
    blocks.append("\n".join(contents))

    heading(2, "Counts")
    count_rows = []
    for area, members in areas.items():
        counts = [sum(1 for quirk in members if state[quirk["id"]] == name) for name in STATES]
        count_rows.append([f"[{area}](#{anchor(area)})", str(len(members))] + [str(n) for n in counts])
    totals = [sum(1 for quirk in quirks if state[quirk["id"]] == name) for name in STATES]
    count_rows.append(["all", str(total)] + [str(n) for n in totals])
    blocks.append(
        table(
            ["Area", "Quirks", "Same as tmux", "Fixed", "Not covered"],
            count_rows,
            ["---", "---:", "---:", "---:", "---:"],
        )
    )
    blocks.append("What the library does with a quirk:")
    blocks.append(
        table(
            ["Library", "Quirks", "Means"],
            [[name, str(n), STATE_MEANS[name]] for name, n in zip(STATES, totals)],
            ["---", "---:", "---"],
        )
    )
    blocks.append("What the model does with a quirk:")
    model_rows = []
    for name, means in registry["decisions"].items():
        n = sum(1 for quirk in quirks if quirk["decision"] == name)
        model_rows.append([code(name), str(n), prose(means)])
    undecided = sorted({quirk["decision"] for quirk in quirks} - set(registry["decisions"]))
    if undecided:
        raise SystemExit(f"{REGISTRY}: decisions with no meaning: {', '.join(undecided)}")
    blocks.append(table(["Model", "Quirks", "Means"], model_rows, ["---", "---:", "---"]))

    extra = f"""The model's harness also skips {len(rules)} cases by rule. {len(outside)} of
        those rules cover a tmux bug that has no quirk of its own. They are under
        [harness rules](#harness-rules). The model's audit of its own reading of tmux's source,
        and its list of inputs it declines, describe gaps in the model and not in tmux, so they
        are left out."""
    blocks.append(paragraph(extra))
    blocks.append(
        paragraph(
            f"""The library also records {len(own)} differences that no quirk names:
            {len(changes)} more tmux behaviors it changes and {len(limits)} limits it has and tmux
            lacks. They are in the
            [last section](#differences-the-library-records-on-its-own)."""
        )
    )

    for area, members in areas.items():
        heading(2, area)
        rows = []
        for quirk in members:
            quirk_id = quirk["id"]
            rows.append(
                [
                    link(quirk_id),
                    prose(tidy(quirk["title"])),
                    "<br>".join(code(name) for name in quirk["upstream"]),
                    code(quirk["decision"]),
                    library_cell(quirk_id, state[quirk_id], records),
                    reported_cell(quirk.get("reported_upstream")),
                ]
            )
        blocks.append(
            table(
                [
                    "Id",
                    "What tmux does",
                    "Upstream function",
                    "Model",
                    "Library",
                    "Reported upstream",
                ],
                rows,
            )
        )

    heading(2, "Fixed upstream")
    if resolved:
        blocks.append(
            paragraph(
                f"""tmux {pin['version']} no longer does these. Each replay shows what the last
                version with the bug printed. The library follows tmux {pin['version']} unless
                the row says otherwise."""
            )
        )
        blocks.append(
            table(
                [
                    "Id",
                    "What tmux did",
                    "Upstream function",
                    "Last seen in",
                    "Fixed in",
                    "What tmux does now",
                    "Library",
                ],
                [
                    [
                        link(quirk["id"]),
                        prose(tidy(quirk["title"])),
                        "<br>".join(code(name) for name in quirk["upstream"]),
                        prose(quirk["last_seen"]),
                        fixed_cell(quirk),
                        prose(tidy(quirk["after"])),
                        library_cell(quirk["id"], state[quirk["id"]], records),
                    ]
                    for quirk in resolved
                ],
            )
        )
    else:
        blocks.append("None of the quirks found so far has been fixed upstream.")

    heading(2, "Reading a replay")
    blocks.append(
        paragraph(
            """Each entry under [replays](#replays) is a small table. These are its rows. Each
            call ran with `LC_ALL=C.UTF-8`."""
        )
    )
    blocks.append(table(["Row", "Means"], [list(row) for row in FIELD_MEANS]))
    blocks.append("How the server starts depends on the area:")
    by_form = {}
    for quirk in quirks + resolved:
        by_form.setdefault(replay_form(quirk), {})[quirk["id"].split(".", 1)[0]] = True
    missing = sorted(set(by_form) - {form for form, _ in FORM_STARTS})
    if missing:
        raise SystemExit(f"replay forms with no description: {', '.join(missing)}")
    start_rows = {}
    for form, means in FORM_STARTS:
        for area in by_form.get(form, {}):
            shared = sum(1 for areas_of_form in by_form.values() if area in areas_of_form) > 1
            if not shared:
                label = area
            elif form == "window":
                label = f"{area} entries with a `Start` row"
            else:
                label = f"other {area} entries"
            start_rows.setdefault(means, []).append(label)
    blocks.append(
        table(["Area", "Start"], [[", ".join(labels), means] for means, labels in start_rows.items()])
    )

    heading(2, "Replays")
    for quirk in quirks + resolved:
        quirk_id = quirk["id"]
        heading(3, f"`{quirk_id}`")
        rows = replay_rows(quirk)
        rows.append(("Reason", prose(tidy(quirk["reason"]))))
        if "fixed" in quirk:
            rows.append(("Last seen in", f"tmux {prose(quirk['last_seen'])}"))
            rows.append(("Fixed in", f"tmux {fixed_cell(quirk)}"))
            rows.append(("tmux now", prose(tidy(quirk["after"]))))
            if state[quirk_id] == SAME:
                rows.append(("Library", f"{SAME}. It follows the upstream fix."))
            else:
                rows.extend(library_rows(quirk, state[quirk_id], records, decisions, tidy))
        else:
            rows.extend(library_rows(quirk, state[quirk_id], records, decisions, tidy))
        blocks.append(table(["Quirk", prose(tidy(quirk["title"]))], [list(row) for row in rows]))

    heading(2, "Harness rules")
    blocks.append(
        paragraph(
            """The model's server harness skips some comparisons with tmux by rule. Every rule is
            there because tmux's answer depends on a freed address being used again. A rule
            that names no quirk is a tmux bug the registry does not list."""
        )
    )
    rule_rows = []
    for rule_id, text, named in rules:
        if named:
            quirk_cell = "<br>".join(link(quirk_id) for quirk_id in named)
            library = "<br>".join(state[quirk_id] for quirk_id in named)
        else:
            quirk_cell = "none"
            record_id = HARNESS_RULE_RECORDS.get(rule_id)
            if record_id is None:
                library = OPEN
            elif record_id not in records:
                raise SystemExit(f"rule {rule_id} points at a missing record {record_id}")
            else:
                library = f"{FIXED}, recorded as {code(record_id)} below"
        rule_rows.append([code(rule_id), text, quirk_cell, library])
    blocks.append(table(["Rule", "What the harness skips and why", "Quirk", "Library"], rule_rows))

    heading(2, "Differences the library records on its own")
    blocks.append(
        paragraph(
            f"""These {len(own)} records are in `conformance/` beside the fixes above, and no
            quirk of the model names them. A run is the record's commands through the first
            answer that differs. The record of a limit holds the command that reaches it."""
        )
    )

    def own_rows(found, with_run: bool) -> list:
        rows = []
        for quirk_id, entries in found.items():
            record = entries[0][1]
            if record["decision"] != "fix":
                raise SystemExit(f"record {quirk_id}: expected a fix, found {record['decision']}")
            row = [code(quirk_id)]
            if with_run:
                row.append(run_cell(record))
            row.extend([tmux_answer(record), library_answer(record), prose(tidy(record["why"]))])
            rows.append(row)
        return rows

    heading(3, "tmux behaviors the library changes")
    blocks.append(table(["Id", "Run", "tmux", "Library", "Why"], own_rows(changes, True)))
    heading(3, "Limits the library has and tmux lacks")
    blocks.append(table(["Id", "tmux", "Library", "Why"], own_rows(limits, False)))

    return "\n\n".join(blocks) + "\n"


def main() -> None:
    repo_root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", type=Path, default=default_source(repo_root))
    parser.add_argument("--commit")
    parser.add_argument("--working-tree", action="store_true")
    parser.add_argument("--records", type=Path, default=repo_root / "conformance")
    parser.add_argument(
        "--decisions", type=Path, default=repo_root / "conformance" / "proposed-decisions.json"
    )
    parser.add_argument("--output", type=Path, default=repo_root / "docs" / "quirks.md")
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()

    commit = None
    if not args.working_tree:
        pin_file = repo_root / "tools" / "reference" / "tmuxspec.commit"
        commit = args.commit or pin_file.read_text(encoding="utf-8").strip()

    def read(path: str) -> str:
        return read_source(args.source, commit, path)

    registry = json.loads(read(REGISTRY))
    listed = {quirk["id"] for quirk in registry["quirks"] + fixed_upstream(registry)}
    page = render(
        registry,
        commit,
        harness_rules(read, listed),
        load_records(args.records),
        load_decisions(args.decisions),
    )
    if args.check:
        current = args.output.read_text(encoding="utf-8") if args.output.is_file() else ""
        if current != page:
            sys.exit(f"{args.output} is out of date: run python3 tools/generate/quirks_page.py")
        return
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(page, encoding="utf-8")


if __name__ == "__main__":
    main()
