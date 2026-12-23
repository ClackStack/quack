"""Offline fixtures for eval-table.py."""

import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


TABLE = Path(__file__).with_name("eval-table.py")


class EvalTableTest(unittest.TestCase):
    def row(self, results):
        report = {"model": "mock", "profile": "generic", "results": results}
        with tempfile.TemporaryDirectory(dir=TABLE.parent) as tmp:
            path = Path(tmp) / "report.json"
            path.write_text(json.dumps(report))
            output = subprocess.check_output([sys.executable, TABLE, path], text=True)
        header, divider, row = output.splitlines()[:3]
        self.assertEqual(header.count("|"), divider.count("|"))
        keys, values = (line.strip("|").split(" | ") for line in (header, row))
        return dict(zip((k.strip() for k in keys), (v.strip() for v in values), strict=True))

    def test_sums_trials_but_not_skips(self):
        trial = dict(task="fix", passed=True, redundant_reads=1, cycles=2, repeated_failures=3,
                     recoveries=4, recovery_steps=9, verification_attempts=6,
                     verification_passes=5, stale_checks=0, reminders=7)
        row = self.row([trial, dict(trial, passed=False, failure="wrong-fix"),
                        dict(trial, skipped="missing tool")])
        self.assertEqual(row["pass"], "1/2")
        self.assertEqual(row["redundant reads / cycles / repeated failures"], "2 / 4 / 6")
        self.assertEqual(row["recoveries / recovery steps"], "8 / 18")
        self.assertEqual(row["verification passes / attempts"], "10 / 12")
        self.assertEqual(row["stale checks"], "0")
        self.assertEqual(row["reminders"], "14")
        self.assertEqual(row["failures"], "wrong-fix 1")

    def test_legacy_report_does_not_claim_zero_attempts(self):
        row = self.row([dict(task="fix", passed=False, failure="untested", steps=3)])
        self.assertEqual(row["verification passes / attempts"], "n/a")
        self.assertEqual(row["steps"], "3")
        self.assertEqual(row["failures"], "untested 1")


if __name__ == "__main__":
    unittest.main()
