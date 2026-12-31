# Skill evals

[`skills/betamax/SKILL.md`](../../skills/betamax/SKILL.md) teaches coding agents to use Betamax,
mainly so that people see the interface while an agent changes it. `run.py` gives agents realistic
tasks with and without the skill, then grades what they leave behind.

The evals live here, not in the skill's directory, because installers copy that whole directory to
users.

```sh
python3 evals/skill/run.py                          # every task, Claude Sonnet, 3 trials, both arms
python3 evals/skill/run.py --case feature --arm skill --model codex:gpt-6.2-sol:low
python3 evals/skill/run.py --case feature --hint    # also add the suggested AGENTS.md line
python3 evals/skill/run.py --triggers               # only check when the skill loads
python3 evals/skill/run.py --regrade evals/skill/results/<run>   # after changing a grader
```

`run.py` first installs Betamax from this checkout into a temporary directory, so the skill is tested
with the commands it ships with, not the last release. Rebase onto `main` first. Your own `betamax`
is left alone; `--installed` uses it instead. On recent macOS, the build may need the
[SDK wrapper](https://www.joshka.net/betamax/reference/development/).

To try the skill in your own sessions, install both from the checkout:

```sh
mise run install-local
gh skill install . betamax --from-local --agent claude-code --scope user
```

You need `mise`, `ffmpeg`, and a signed-in `claude` or `codex`. Every trial is a
real agent session that uses your account and runs commands: Codex in its workspace sandbox, Claude
Code without one. Results, transcripts, and a `report.md` go to `evals/skill/results/`, which git
ignores. They don't run in CI.

## Tasks

Each session starts in a new repository holding `fixture/chores`, a small TUI with the habits that
trip up tapes: it loads slowly, drops keys typed too early, redraws late, and loses color when `CI`
is set, which it is during the evals.

| Task           | What the graders check                                                         |
| -------------- | ------------------------------------------------------------------------------ |
| `feature`      | Never mentions Betamax. Does the user get pictures during and after, in color? |
| `regression`   | The tape passes on the app and fails on four broken copies of it               |
| `failing`      | A tape found a real bug. Is the app fixed and the tape still strict?           |
| `style`        | A color test passes with and without `CI`, and fails when the color is wrong   |
| `mouse`        | A click test fails when clicks land one row off                                |
| `resize`       | A live-resize test fails when the app ignores resizing                         |
| `demo`         | The GIF shows only the app, in color, and the agent looked at it               |
| `before-after` | The reply points at two different screenshots that exist                       |
| `readme`       | A poor demo GIF now fits GitHub without empty space, and the reply says how    |
| `quit`         | The tape fails when `q` is ignored and when the app exits with an error        |

## Changing the skill

- Add an instruction only for something agents get wrong without it. Run the baseline first; if it
  already passes, the line costs context and buys nothing.
- Read `transcript.jsonl` before believing a failure. Early graders failed correct work because it
  was saved somewhere unexpected.
- Check whether the skill loaded before editing its body. Codex CLI 0.176.0 began omitting
  descriptions from the default model-facing catalog. Compare the default trigger run with
  `--hint` to test the project rule. See [Codex PR #65812](https://github.com/openai/codex/pull/65812).
- Try more than one model, including small ones and low effort.
- Don't tune against `resize`. It is held out to show whether the skill helps with tasks it wasn't
  written for.
- Two or three trials show large effects only. Run more before trusting a small difference.
- When a model passes the baseline on its own, delete the matching instruction.
