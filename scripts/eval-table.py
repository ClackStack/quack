"""Compare `quack eval` results: one row per suite, model, profile and planner, summed over
the tasks, with each failure's label (see `Failure` in crates/quack-exec/src/eval.rs).

Usage: python3 scripts/eval-table.py evals/results/<date> [more dirs or files...]
When one ran more than once, the newest file (`-2`, `-3`, ...) wins.
"""

import json
import re
import sys
from collections import Counter
from pathlib import Path


def newest_first(path):
    m = re.search(r"-(\d+)\.json$", path.name)
    return int(m.group(1)) if m else 1


def main(args):
    files = []
    for a in args or ["evals/results"]:
        p = Path(a)
        files += sorted(p.rglob("*.json")) if p.is_dir() else [p]
    runs = {}
    for f in sorted(files, key=lambda f: (str(f.parent), newest_first(f))):
        r = json.loads(f.read_text())
        suite = r.get("suite", "tasks")
        if r.get("window"):
            suite += f"@{r['window'] // 1024}k"
        runs[(suite, r["model"], r["profile"], r.get("planner") or "-")] = r
    header = ("| suite | model | profile | planner | pass | steps | tool err | parse | edit fail "
              "| redundant reads / cycles / repeated failures | recoveries / recovery steps "
              "| verification passes / attempts | stale checks | reminders "
              "| prompt k (cached) | out k | peak k | compact / pruned | cost | time | failures |")
    print(header)
    print("|" + "---|" * (header.count("|") - 1))
    total = 0.0
    priced_total = ran_total = 0
    for (suite, model, profile, planner), r in sorted(runs.items()):
        rs = [x for x in r["results"] if not x.get("skipped")]

        def s(key):
            return sum(x.get(key) or 0 for x in rs)

        def progress(*keys):
            # Don't present unmeasured trials from older reports as zero incidents.
            if not rs or any(x.get(k) is None for x in rs for k in keys):
                return "n/a"
            return " / ".join(str(s(k)) for k in keys)

        costs = [x["cost"] for x in rs if x.get("cost") is not None]
        cost = sum(costs)
        total += cost
        priced_total += len(costs)
        ran_total += len(rs)
        cost_label = f"${cost:.3f}" if costs else "n/a"
        if len(costs) != len(rs):
            cost_label += f" ({len(costs)}/{len(rs)} priced)"
        cached = 100 * s("cached_tokens") / max(1, s("prompt_tokens"))
        failures = Counter(x.get("failure") or "?" for x in rs if not x["passed"])
        labels = ", ".join(f"{k} {v}" for k, v in failures.most_common()) or "-"
        coverage = (f" ({len(r['results'])}/{r['planned_trials']} recorded)"
                    if r.get("planned_trials", 0) > len(r["results"]) else "")
        print(f"| {suite} | {model} | {profile} | {planner} | {sum(x['passed'] for x in rs)}/{len(rs)}{coverage} "
              f"| {s('steps')} | {s('tool_errors')} | {s('parse_failures')} "
              f"| {s('edit_failures')} "
              f"| {progress('redundant_reads', 'cycles', 'repeated_failures')} "
              f"| {progress('recoveries', 'recovery_steps')} "
              f"| {progress('verification_passes', 'verification_attempts')} "
              f"| {progress('stale_checks')} | {progress('reminders')} "
              f"| {s('prompt_tokens') / 1000:.0f} ({cached:.0f}%) "
              f"| {s('completion_tokens') / 1000:.1f} "
              f"| {max((x.get('peak_prompt') or 0 for x in rs), default=0) / 1000:.0f} "
              f"| {s('compactions')} / {s('pruned')} | {cost_label} | {s('seconds'):.0f}s "
              f"| {labels} |")
    if priced_total == ran_total and ran_total:
        print(f"\ntotal ${total:.2f}")
    else:
        subtotal = f"${total:.2f}" if priced_total else "n/a"
        print(f"\npriced subtotal {subtotal} ({priced_total}/{ran_total} trials)")
    for (suite, model, profile, planner), r in sorted(runs.items()):
        for x in r["results"]:
            if not x.get("passed") and not x.get("skipped"):
                why = x.get("error") or "; ".join(x.get("failed_checks", []))
                label = x.get("failure") or "?"
                print(f"FAIL {suite} {model} {profile} {planner} {x['task']} ({label}): {why[:200]}")


if __name__ == "__main__":
    main(sys.argv[1:])
