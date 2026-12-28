from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch

import measure
import threads


class ThreadTests(unittest.TestCase):
    def test_cpu_time_for_live_threads(self):
        before = {("app", "1", "worker"): 30, ("child", "3", "gone"): 55}
        after = {("app", "1", "worker"): 40, ("app", "2", "worker"): 15, ("child", "4", "worker"): 80}
        self.assertEqual(threads.by_name(before, after), {("app", "worker"): 25, ("child", "worker"): 80})

    def test_counters_bracket_only_the_timed_run(self):
        events = []
        answers = iter(["123", "VARCO_RUNNING", "VARCO_READY", "", "VARCO_RESULT 200"])

        def respond(*args):
            events.append(args[0])
            return next(answers)

        process = Mock(pid=42)
        process.poll.return_value = None
        with (patch.object(measure, "_xdotool", side_effect=respond),
              patch.object(measure.subprocess, "Popen", return_value=process) as launch,
              patch.object(measure.os, "killpg"), patch.object(measure.time, "sleep")):
            result = measure.measure(Path(sys.executable), "canvas", inspect=events.append)
        self.assertTrue(launch.call_args.args[0][-1].endswith("canvas.html#profile"))
        self.assertEqual(events, ["search", "getwindowname", "getwindowname", 42, "key", "getwindowname", 42])
        self.assertEqual(result, {"canvas_ms": 200})
