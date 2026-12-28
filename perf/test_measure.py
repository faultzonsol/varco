from pathlib import Path
import sys
import unittest
from unittest.mock import patch

import measure


class MeasurementTests(unittest.TestCase):
    def test_partial_pss_is_never_used(self):
        for last in ("Pss: 512 kB", PermissionError()):
            with self.subTest(last=last), patch.object(Path, "read_text", side_effect=[
                "VmRSS: 5120 kB\nRssAnon: 1024 kB", "RssAnon: 2048 kB",
                "Pss_Anon: 1024 kB\nPss: 1536 kB", last,
            ]):
                result = measure._memory([100, 101])
                expected = {"tabs_rss_anon_mib": 3}
                if isinstance(last, str):
                    expected["tabs_pss_mib"] = 2
                self.assertEqual(result, expected)

    def test_tab_activation(self):
        # The title of the previous tab can still be on screen after Ctrl+Tab.
        events = ["123", "VARCO_TAB_10 - Varco", "VARCO_TAB_10 - Varco"]
        events.extend(f"VARCO_TAB_{i} - Varco" for i in range(1, 10))
        with (patch.object(measure, "_xdotool", side_effect=lambda *args: (
                "" if args[0] == "key" else events.pop(0))) as xdotool,
              patch.object(measure.subprocess, "Popen") as launch,
              patch.object(measure.os, "killpg"),
              patch.object(measure.time, "sleep"),
              patch.object(measure, "pids", return_value=[100, 101]),
              patch.object(measure, "_memory") as memory):
            launch.return_value.poll.return_value = None
            measure.measure(Path(sys.executable), "tabs")
            self.assertEqual(len(launch.call_args.args[0]), 11)
            keys = [call.args for call in xdotool.call_args_list if call.args[0] == "key"]
            self.assertEqual(keys, [("key", "--window", "123", "ctrl+Tab")] * 9)
            memory.assert_called_once_with([100, 101])
            self.assertFalse(events)

    def test_page_failure_cleans_up_process_group_and_profile(self):
        with (patch.object(measure, "_xdotool", side_effect=["123", "VARCO_ERROR missing image - Varco"]),
              patch.object(measure.subprocess, "Popen") as launch,
              patch.object(measure.os, "killpg") as kill):
            process = launch.return_value
            process.poll.return_value = None
            with self.assertRaisesRegex(RuntimeError, "missing image"):
                measure.measure(Path(sys.executable), "canvas")
            self.assertTrue(launch.call_args.kwargs["start_new_session"])
            kill.assert_called_once()
            self.assertEqual(kill.call_args.args[0], process.pid)
            process.wait.assert_called_once()
            self.assertFalse(Path(launch.call_args.kwargs["env"]["VARCO_PROFILE"]).exists())


if __name__ == "__main__":
    unittest.main()
