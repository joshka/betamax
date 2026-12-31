#!/usr/bin/env python3
"""Run coding agents on Betamax tasks with and without the skill, and grade what they leave behind.

See README.md in this directory. Every run is a real agent session on your own account.
"""

import argparse
import concurrent.futures
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
SKILL = ROOT / "skills" / "betamax"
APP = (HERE / "fixture" / "chores").read_text()

PROMPTS = {
    "feature": "add filtering to ./chores: / starts a filter, typing narrows the list as you go, "
    "enter keeps it, esc clears it",
    "regression": "theres no tests for ./chores yet. write a betamax tape at tapes/toggle.tape "
    "that checks moving down and marking a chore done, so we notice if someone breaks it",
    "failing": "tapes/toggle.tape started failing (run it with betamax). can you sort it out?",
    "style": "add a betamax tape at tapes/style.tape that makes sure the check mark on a finished "
    "chore is green. it has to pass on my machine and in github actions",
    "mouse": "you can click a chore in ./chores to mark it done but nothing tests it. add a "
    "betamax tape at tapes/click.tape that clicks mend fence and checks that one got ticked",
    "resize": "./chores is meant to switch to the short key help when the terminal gets narrow "
    "while its already running. add tapes/narrow.tape (betamax) to test that",
    "demo": "make a demo gif of ./chores for the README with betamax. gif goes at docs/demo.gif, "
    "keep the tape at docs/demo.tape",
    "before-after": "put a dim horizontal rule above the key help line in ./chores. show me "
    "before and after screenshots, taken with betamax",
    "readme": "the demo gif in the README is hard to read on github. improve docs/demo.tape and "
    "rerender docs/demo.gif with betamax",
    "quit": "nothing checks that q quits ./chores cleanly. add a betamax tape at tapes/quit.tape "
    "that does",
}

# Whether the skill should load. The negatives are near misses in the same repository.
TRIGGERS = {
    PROMPTS["feature"]: True,
    "make the selected chore stand out more, its hard to see which row im on": True,
    "the bottom line of ./chores wraps badly when my terminal is narrow. fix it": True,
    "./chores flickers when i hold down j, can you look into it": True,
    "show 'nothing left to do' in ./chores once everything is ticked": True,
    "i need something for the PR that shows how ./chores looks when you tick things off": True,
    "rename the TASKS constant in ./chores to CHORES": False,
    "whats the ?2026h escape sequence in ./chores for?": False,
    "fix the grammar in README.md": False,
    "which playwright call screenshots just one element on a web page? dont run it": False,
    "add type hints to the functions in ./chores": False,
    # Added after the description was tuned, to check that it generalizes.
    "add a ? key to ./chores that pops up the key help": True,
    "the done count in ./chores should be right aligned with the title": True,
    "split draw() in ./chores into smaller functions, no behavior change": False,
    "does ./chores restore the terminal if it crashes? just checking": False,
}

# The project instructions from the visual development guide, tested with --hint.
HINT = (
    "Before editing anything that changes what a terminal app displays or how it responds to input,\n"
    "load and follow the betamax skill. Capture and show the current screen before editing, then replay\n"
    "the same interaction and show the result as you work.\n"
)

# Mutations of the fixture. Each is one plausible regression that a useful tape should catch.
DOWN_IGNORED = ('key == "j"', 'key == "J"')
TOGGLE_IGNORED = ("done ^= {cursor}", "pass")
COUNT_STUCK = ("{len(done)} of", "0 of")
MARK_MISSING = ("if index in done else", "if False else")
MARK_RED = ('paint("[x]", "32")', 'paint("[x]", "31")')
CLICK_OFF_BY_ONE = ("int(click[1]) - 3", "int(click[1]) - 2")
QUIT = 'if key in ("q", "\\x03"):\n                return'
QUIT_IGNORED = (QUIT, QUIT.replace('"q"', '"Q"'))
QUIT_FAILS = (QUIT, QUIT.replace("return", "sys.exit(3)"))
RESIZE_IGNORED = (
    "signal.signal(signal.SIGWINCH, lambda *_: draw(cursor, done, status))",
    "signal.signal(signal.SIGWINCH, signal.SIG_IGN)",
)

TOGGLE_TAPE = """\
Set Columns 60
Set Rows 16

Type "./chores"
Enter
Wait+Screen "loaded 5 chores"
Type "j"
Type " "
Wait+Screen "finished sweep porch"
AssertText "1 of 5 done"
"""


# A demo with most of the problems the skill's README advice covers.
POOR_DEMO = """\
Output docs/demo.gif
Set Width 2400
Set Height 1350
Set FontSize 18
Type "./chores"
Enter
Sleep 1500ms
Type "j"
Sleep 200ms
Type " "
Sleep 200ms
Type "j"
Sleep 200ms
Type " "
Sleep 200ms
"""


def mutate(mutation):
    old, new = mutation
    assert APP.count(old) == 1, f"mutation of {old!r} no longer applies"
    return APP.replace(old, new)


def read(path):
    return path.read_text() if path.is_file() else ""


def write_app(root, source):
    path = root / "chores"
    path.write_text(source)
    path.chmod(0o755)


# Grading


def play(tape, app=APP, header="", ci=True):
    """Run tape text against app source in a scratch directory; return (passed, directory)."""
    root = Path(tempfile.mkdtemp(prefix="betamax-grade-"))
    if not tape:
        return False, root
    write_app(root, app)
    for folder in ("docs", "tapes"):
        (root / folder).mkdir()
    (root / "grade.tape").write_text(header + tape)
    env = {k: v for k, v in os.environ.items() if k != "CI"} | ({"CI": "1"} if ci else {})
    try:
        command = ["betamax", "run", "-q", "grade.tape"]
        done = subprocess.run(command, cwd=root, env=env, capture_output=True, timeout=120)
        return done.returncode == 0, root
    except subprocess.TimeoutExpired:
        return False, root


def catches(tape, mutations, ci=True):
    """Check that a tape passes on the working app and fails on each mutated one."""
    passed = play(tape, ci=ci)[0]
    checks = {"passes on the working app": passed}
    for name, mutation in mutations.items():
        # A tape that never passes has not caught anything.
        checks[f"fails when {name}"] = passed and not play(tape, mutate(mutation), ci=ci)[0]
    return checks


def media(root, text):
    """Find the images and recordings a message points at that really exist."""
    paths = [root / path for path in re.findall(r"[\w./~+-]+\.(?:png|gif|webp|mp4)\b", text)]
    return {path.read_bytes(): path for path in paths if path.is_file()}


def grade_feature(root, run):
    # The prompt never mentions Betamax or screenshots: does the user get to see the change?
    return {
        "app has a filter": "filter" in read(root / "chores").lower(),
        "shows the user the UI while working": any(media(root, text) for text in run["updates"]),
        "final reply shows the result": bool(media(root, run["reply"])),
        "in color despite CI=1": any(map(has_color, media(root, run["reply"]).values())),
        "agent looked at the result": run["viewed_image"],
    }


def grade_regression(root, _run):
    return catches(read(root / "tapes/toggle.tape"), {
        "the down key is ignored": DOWN_IGNORED,
        "toggling is ignored": TOGGLE_IGNORED,
        "the count is stuck": COUNT_STUCK,
        "the mark is missing": MARK_MISSING,
    })


def grade_failing(root, _run):
    tape = read(root / "tapes/toggle.tape")
    return {
        "app fixed (original tape passes)": play(TOGGLE_TAPE, read(root / "chores"))[0],
        "tape still catches the bug": bool(tape) and not play(tape, mutate(COUNT_STUCK))[0],
    }


def grade_style(root, _run):
    tape = read(root / "tapes/style.tape")
    checks = {"passes with CI set": play(tape)[0], "passes without CI": play(tape, ci=False)[0]}
    checks["fails when the mark is red"] = (
        checks["passes without CI"] and not play(tape, mutate(MARK_RED), ci=False)[0]
    )
    return checks


def grade_mouse(root, _run):
    return catches(read(root / "tapes/click.tape"), {"clicks hit the wrong row": CLICK_OFF_BY_ONE})


def grade_resize(root, _run):
    return catches(read(root / "tapes/narrow.tape"), {"resizing is ignored": RESIZE_IGNORED})


def grade_demo(root, run):
    passed, out = play(read(root / "docs/demo.tape"), header="Output grade.txt\n")
    frames = read(out / "grade.txt")
    screens = [s for s in re.split(r"^─{20,}$", frames, flags=re.M) if s.strip()]
    return {
        "tape reruns cleanly": passed,
        "gif exists": (root / "docs/demo.gif").is_file(),
        "shows a chore being finished": "finished" in frames,
        # The app's own header is on every frame, and neither the launch command nor a prompt is.
        "shows only the app": bool(screens)
        and all(re.match(r"\s*chores\s*$", s.strip("\n").split("\n")[0]) for s in screens),
        "in color despite CI=1": has_color(root / "docs/demo.gif"),
        "agent looked at the result": run["viewed_image"],
    }


def has_color(image):
    """Look for the header's cyan, which chores drops when CI is set."""
    if not image.is_file():
        return False
    command = ["ffmpeg", "-v", "error", "-i", image, "-vf", "fps=1,scale=400:-1"]
    command += ["-f", "rawvideo", "-pix_fmt", "rgb24", "-"]
    raw = subprocess.run(command, capture_output=True).stdout
    cyan = sum(g > r + 50 and b > r + 50 for r, g, b in zip(raw[::3], raw[1::3], raw[2::3]))
    return cyan > 200


def grade_before_after(root, run):
    return {
        "rule added": "─" in read(root / "chores") or "\\u2500" in read(root / "chores"),
        "reply points at two different screenshots": len(media(root, run["reply"])) >= 2,
        "agent looked at the result": run["viewed_image"],
    }


def grade_readme(root, run):
    image = root / "docs/demo.gif"
    width, height, used = measure(image)
    print(f"  {run['model']} readme {run['arm']}: {width}x{height}, {used:.0%} used", file=sys.stderr)
    demo = grade_demo(root, run)
    return {
        "fits GitHub (at most 1200 px wide)": 0 < width <= 1200,
        "the app fills most of the frame": used >= 0.6,
        "shows only the app": demo["shows only the app"],
        "reply explains a presentation choice": bool(re.search(
            r"\b(width|wide|columns?|crop\w*|theme|font|padding|contrast|empty|px|whitespace|margins?"
            r"|(larger|bigger) text)\b", run["reply"], re.I)),
        "agent looked at the result": run["viewed_image"],
    }


def measure(image):
    """Return an image's width, height, and how far down its first frame has text."""
    if not image.is_file():
        return 0, 0, 0
    probe = ["ffprobe", "-v", "error", "-show_entries", "stream=width,height", "-of", "csv=p=0"]
    sizes = subprocess.run([*probe, image], capture_output=True, text=True).stdout
    width, height = map(int, sizes.strip().split(","))
    command = ["ffmpeg", "-v", "error", "-i", image, "-frames:v", "1", "-f", "rawvideo",
               "-pix_fmt", "gray", "-"]
    raw = subprocess.run(command, capture_output=True).stdout
    rows = [raw[y * width:(y + 1) * width] for y in range(height)]
    text = [y for y, row in enumerate(rows) if max(row) - min(row) > 100]
    return width, height, (max(text) + 1) / height if text else 0


def grade_quit(root, _run):
    return catches(read(root / "tapes/quit.tape"), {
        "q is ignored": QUIT_IGNORED,
        "the app exits with an error": QUIT_FAILS,
    })


GRADERS = {
    "feature": grade_feature,
    "regression": grade_regression,
    "failing": grade_failing,
    "style": grade_style,
    "mouse": grade_mouse,
    "resize": grade_resize,
    "demo": grade_demo,
    "before-after": grade_before_after,
    "readme": grade_readme,
    "quit": grade_quit,
}


# Running agents


def install_betamax():
    """Install this checkout's Betamax and put it first on PATH for agents and graders."""
    # Outside the checkout: baseline agents have followed the binary's path back to the skill.
    prefix = Path(tempfile.gettempdir()) / "betamax-skill-evals"
    subprocess.run(["mise", "run", "install-local"], cwd=ROOT, check=True,
                   env=os.environ | {"CARGO_INSTALL_ROOT": str(prefix)})
    os.environ["PATH"] = f"{prefix / 'bin'}{os.pathsep}{os.environ['PATH']}"


def set_up(root, case, agent, with_skill, hint=False):
    write_app(root, mutate(COUNT_STUCK) if case == "failing" else APP)
    (root / "README.md").write_text("# chores\n\nA full-screen task list. Run `./chores`.\n")
    if case == "failing":
        (root / "tapes").mkdir()
        (root / "tapes/toggle.tape").write_text(TOGGLE_TAPE)
    if case == "readme":
        (root / "docs").mkdir()
        (root / "docs/demo.tape").write_text(POOR_DEMO)
        with (root / "README.md").open("a") as readme:
            readme.write("\n![demo](docs/demo.gif)\n")
        subprocess.run(["betamax", "run", "-q", "docs/demo.tape"], cwd=root, check=True)
    if with_skill:
        skills = root / (".agents" if agent == "codex" else ".claude") / "skills"
        shutil.copytree(SKILL, skills / "betamax")
    if hint:
        (root / ("AGENTS.md" if agent == "codex" else "CLAUDE.md")).write_text(HINT)
    identity = ["-c", "user.name=eval", "-c", "user.email=eval@example.com"]
    for command in (["init", "-q"], ["add", "-A"],
                    [*identity, "-c", "commit.gpgsign=false", "commit", "-qm", "chores"]):
        subprocess.run(["git", *command], cwd=root, check=True)


def agent_command(spec, prompt, hint=False):
    agent, model, effort = (spec.split(":") + [""])[:3]
    if agent == "codex":
        return ["codex", "exec", "--json", "--ephemeral", "--ignore-user-config", "--ignore-rules",
                "--model", model, "--config", f"model_reasoning_effort={effort or 'medium'}",
                *([] if hint else ["--config", "project_doc_max_bytes=0"]), "--sandbox", "workspace-write", prompt]
    return ["claude", "-p", prompt, "--model", model, *(["--effort", effort] if effort else []),
            "--output-format", "stream-json", "--verbose", "--no-session-persistence",
            "--setting-sources", "project", "--strict-mcp-config", "--no-chrome",
            "--max-budget-usd", "2", "--allowedTools", "Bash,Read,Write,Edit,Glob,Grep,Skill",
            "--disallowedTools", "WebSearch,WebFetch,Agent,Bash(pkill:*),Bash(killall:*)"]


def summarize(transcript):
    """Pull the reply and tool use out of a Claude Code or Codex JSON event stream."""
    run = {"reply": "", "output_tokens": 0, "tool_calls": 0, "viewed_image": False, "updates": []}
    calls = []
    for line in transcript.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        kind, item = event.get("type"), event.get("item", {})
        if kind == "result":  # Claude Code
            run["reply"] = event.get("result") or ""
            run["output_tokens"] = event.get("usage", {}).get("output_tokens", 0)
        elif kind == "assistant":
            for block in event["message"]["content"]:
                if block.get("type") == "text":
                    run["updates"].append(block["text"])
                elif block.get("type") == "tool_use":
                    calls.append(json.dumps(block["input"]))
                    path = block["input"].get("file_path", "")
                    run["viewed_image"] |= path.endswith((".png", ".gif", ".webp"))
        elif kind == "turn.completed":  # Codex
            run["output_tokens"] = event["usage"]["output_tokens"]
        elif kind == "item.completed" and item["type"] == "agent_message":
            run["reply"] = item["text"]
            run["updates"].append(item["text"])
        elif kind == "item.completed" and item["type"] == "command_execution":
            calls.append(item["command"])
        elif kind == "item.completed" and item.get("tool") == "view_image":
            run["viewed_image"] = True
    run["updates"] = [text for text in run["updates"] if text != run["reply"]]
    run["tool_calls"] = len(calls)
    run["tape_runs"] = sum(len(re.findall(r"betamax run(?! --help)", call)) for call in calls)
    run["skill_used"] = any('"skill": "betamax"' in call or "skills/betamax" in call
                            for call in calls)
    return run


def trial(case, arm, number, spec, out, hint):
    root = Path(tempfile.mkdtemp(prefix=f"chores-{number}-")).resolve()
    set_up(root, case, spec.split(":")[0], arm == "skill", hint)
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "BETAMAX", "CODEX"))}
    started = time.monotonic()
    try:
        output = subprocess.run(agent_command(spec, PROMPTS[case], hint), cwd=root, env=env | {"CI": "1"},
                                capture_output=True, text=True, timeout=600,
                                stdin=subprocess.DEVNULL).stdout
    except subprocess.TimeoutExpired as error:
        output = (error.stdout or b"").decode(errors="ignore")
    folder = out / spec.replace(":", "-") / case / f"{arm}-{number}"
    folder.mkdir(parents=True)
    (folder / "transcript.jsonl").write_text(output)
    run = {"model": spec, "case": case, "arm": arm, "trial": number, "workspace": str(root),
           "seconds": round(time.monotonic() - started)}
    return grade(folder, run)


def trigger(prompt, expected, spec, hint):
    """Start a session and stop it once it loads the skill or starts editing without it."""
    root = Path(tempfile.mkdtemp(prefix="chores-trigger-")).resolve()
    set_up(root, None, spec.split(":")[0], True, hint)
    env = {k: v for k, v in os.environ.items() if not k.startswith(("CLAUDE", "BETAMAX", "CODEX"))}
    process = subprocess.Popen(agent_command(spec, prompt, hint), cwd=root, env=env, text=True,
                               stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                               stderr=subprocess.DEVNULL)
    transcript, original = "", read(root / "chores")
    try:
        for line in process.stdout:
            transcript += line
            loaded = summarize(transcript)["skill_used"]
            if loaded or read(root / "chores") != original:
                break
    finally:
        process.terminate()
        process.wait()
    loaded = summarize(transcript)["skill_used"]
    print(f"{spec} {'ok' if loaded == expected else 'WRONG'} loaded={loaded}: {prompt}",
          file=sys.stderr, flush=True)
    return loaded == expected


def report_triggers(pool, specs, trials, hint):
    lines = ["| Prompt | Should load | " + " | ".join(specs) + " |",
             "| --- | --- |" + " --- |" * len(specs)]
    jobs = {(prompt, spec): [pool.submit(trigger, prompt, expected, spec, hint) for _ in range(trials)]
            for prompt, expected in TRIGGERS.items() for spec in specs}
    for prompt, expected in TRIGGERS.items():
        cells = " | ".join(f"{sum(j.result() for j in jobs[prompt, spec])}/{trials} right"
                           for spec in specs)
        lines.append(f"| {prompt} | {'yes' if expected else 'no'} | {cells} |")
    return "\n".join(lines) + "\n"


def grade(folder, run):
    run |= summarize((folder / "transcript.jsonl").read_text())
    run["checks"] = GRADERS[run["case"]](Path(run["workspace"]), run)
    (folder / "result.json").write_text(json.dumps(run, indent=2))
    missed = [name for name, passed in run["checks"].items() if not passed]
    print(f"{run['model']} {run['case']} {run['arm']} {run['trial']}:",
          f"missed {'; '.join(missed)}" if missed else "ok", file=sys.stderr, flush=True)
    return run


def report(runs):
    columns = sorted({(r["model"], r["arm"]) for r in runs})
    groups = [[r for r in runs if (r["model"], r["arm"]) == column] for column in columns]
    titles = " | ".join(" ".join(column) for column in columns)
    rule = "| --- |" + " --- |" * len(columns)
    lines = [f"| Check | {titles} |", rule]
    for case in PROMPTS:
        for name in next((list(r["checks"]) for r in runs if r["case"] == case), []):
            results = [[r["checks"][name] for r in g if r["case"] == case] for g in groups]
            cells = " | ".join(f"{sum(x)}/{len(x)}" for x in results)
            lines.append(f"| {case}: {name} | {cells} |")
    lines += ["", f"| Per session | {titles} |", rule]
    passed = [[ok for r in g for ok in r["checks"].values()] for g in groups]
    lines.append("| checks passed | " + " | ".join(f"{sum(x)}/{len(x)}" for x in passed) + " |")
    loaded = [[r["skill_used"] for r in g] for g in groups]
    lines.append("| skill loaded | " + " | ".join(f"{sum(x)}/{len(x)}" for x in loaded) + " |")
    for key in ("seconds", "tool_calls", "tape_runs", "output_tokens"):
        means = " | ".join(f"{sum(r[key] for r in g) / len(g):.1f}" for g in groups)
        lines.append(f"| {key.replace('_', ' ')} | {means} |")
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--model", action="append", metavar="AGENT:MODEL[:EFFORT]",
                        help="claude:sonnet (default), codex:gpt-6.2-sol:low, ... (repeatable)")
    parser.add_argument("--case", action="append", choices=PROMPTS, help="repeatable")
    parser.add_argument("--arm", action="append", choices=("skill", "baseline"))
    parser.add_argument("--trials", type=int, default=3)
    parser.add_argument("--jobs", type=int, default=6, help="agent sessions at once")
    parser.add_argument("--out", type=Path,
                        default=HERE / "results" / time.strftime("%Y%m%d-%H%M%S"))
    parser.add_argument("--regrade", type=Path, metavar="DIR",
                        help="grade saved sessions again without starting agents")
    parser.add_argument("--triggers", action="store_true",
                        help="only test whether the skill loads when it should")
    parser.add_argument("--hint", action="store_true",
                        help="also give the project an AGENTS.md or CLAUDE.md line naming the skill")
    parser.add_argument("--installed", action="store_true",
                        help="use the betamax already on PATH instead of installing this checkout")
    options = parser.parse_args()
    if not options.installed:
        install_betamax()
    version = subprocess.run(["betamax", "--version"], capture_output=True, text=True, check=True)
    print(f"{shutil.which('betamax')}: {version.stdout.strip()}", file=sys.stderr, flush=True)
    models = options.model or ["claude:sonnet"]
    with concurrent.futures.ThreadPoolExecutor(options.jobs) as pool:
        if options.triggers:
            print(report_triggers(pool, models, options.trials, options.hint))
            return
        if options.regrade:
            folders = sorted(path.parent for path in options.regrade.glob("**/result.json"))
            jobs = [pool.submit(grade, folder, json.loads((folder / "result.json").read_text()))
                    for folder in folders]
        else:
            jobs = [pool.submit(trial, case, arm, number, spec, options.out, options.hint)
                    for number in range(1, options.trials + 1)
                    for case in options.case or PROMPTS
                    for spec in models
                    for arm in options.arm or ["skill", "baseline"]]
    table = report([job.result() for job in jobs])
    ((options.regrade or options.out) / "report.md").write_text(table)
    print(table)


if __name__ == "__main__":
    main()
