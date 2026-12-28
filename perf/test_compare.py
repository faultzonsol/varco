import contextlib
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import compare


class CompareTests(unittest.TestCase):
    def test_pairs_alternate_and_exclude_warmups(self):
        paths = {"A": Path("a"), "B": Path("b")}
        values = [42, 42, 10, 5, 10, 100, 500, 550]
        with patch.object(compare, "measure", side_effect=[{"ms": x} for x in values]) as measure:
            samples = compare.collect(paths, "layout", runs=3, warmups=1)
        self.assertEqual([str(call.args[0]) for call in measure.call_args_list], list("baabbaab"))
        self.assertEqual(len(samples), 3)
        stats = compare.summarize(samples)["ms"]
        self.assertEqual(stats["A"], {"median": 100, "mad": 90})
        # Median paired change differs from the ratio of the two medians.
        pct = stats["paired_change_pct"]
        self.assertAlmostEqual(pct["median"], -50)
        self.assertAlmostEqual(pct["min"], -90)
        self.assertAlmostEqual(pct["max"], 10)

    def test_bad_samples_fail_with_context(self):
        for bad in [{}, {"time": 2}, {"ms": 0}, {"ms": -1}, {"ms": float("nan")},
                    {"ms": float("inf")}, {"ms": True}, {"ms": "2"}, TimeoutError("page hung")]:
            with self.subTest(bad=bad), patch.object(compare, "measure", side_effect=[{"ms": 1}, bad]):
                with self.assertRaisesRegex(RuntimeError, "canvas B, run 1"):
                    compare.collect({"A": Path("a"), "B": Path("b")}, "canvas", 1, 0)

    def test_partial_pss_stays_in_raw_samples_only(self):
        readings = [{"tabs_rss_anon_mib": 100, "tabs_pss_mib": 123}, {"tabs_rss_anon_mib": 95}]
        with patch.object(compare, "measure", side_effect=readings):
            samples = compare.collect({"A": Path("a"), "B": Path("b")}, "tabs", 1, 0)
        self.assertEqual(samples[0]["A"]["tabs_pss_mib"], 123)
        self.assertEqual(list(compare.summarize(samples)), ["tabs_rss_anon_mib"])

    def test_single_executable_report(self):
        with tempfile.TemporaryDirectory() as folder:
            output = Path(folder) / "report.json"
            args = [sys.executable, "--case", "startup", "--runs", "1", "--warmups", "0", "--output", str(output)]
            with patch.object(compare, "measure", return_value={"startup_ms": 8}) as measure:
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                    compare.main(args)
            measure.assert_called_once_with(Path(sys.executable).resolve(), "startup")
            report = json.loads(output.read_text())
            self.assertEqual(len(report["executables"]["A"]["sha256"]), 64)
            self.assertIn("pages/layout.html", report["harness_sha256"])
            self.assertEqual(list(report["cases"]), ["startup"])
            result = report["cases"]["startup"]
            self.assertEqual(result["samples"], [{"A": {"startup_ms": 8}}])
            self.assertEqual(result["metrics"]["startup_ms"], {"A": {"median": 8, "mad": 0}})

    def test_animated_canvas_is_opt_in(self):
        for args, expected in [
            ([], ["startup", "tabs", "layout", "canvas"]),
            (["--case", "canvas_frames"], ["canvas_frames"]),
        ]:
            with patch.object(compare, "measure", return_value={"ms": 10}) as measure:
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                    compare.main([sys.executable, "--runs", "1", "--warmups", "0", *args])
                self.assertEqual([call.args[1] for call in measure.call_args_list], expected)

    def test_reject_invalid_arguments_before_running(self):
        with patch.object(compare, "measure") as measure, contextlib.redirect_stderr(io.StringIO()):
            for args in [["--runs", "0"], ["--warmups", "-1"], ["--case", "missing"]]:
                with self.subTest(args=args), self.assertRaises(SystemExit) as error:
                    compare.main([sys.executable, *args])
                self.assertEqual(error.exception.code, 2)
            measure.assert_not_called()


if __name__ == "__main__":
    unittest.main()
