"""Show which threads spend CPU time during a layout or canvas run."""

import argparse
from collections import Counter
from pathlib import Path
import subprocess
import sys

from measure import measure, pids


def snapshot(root):
    # Linux schedstat counts CPU time in ns, including for closed page processes.
    times = {}
    for pid in pids(root):
        role = "app" if pid == root else "child"
        for task in Path(f"/proc/{pid}/task").iterdir():
            try:
                name = (task / "comm").read_text(errors="replace").strip()
                runtime = int((task / "schedstat").read_text().split()[0])
            except (FileNotFoundError, ProcessLookupError):
                continue  # the thread ended while we read its counters
            times[(role, task.name, name)] = runtime
    return times


def by_name(before, after):
    totals = Counter()
    for key, runtime in after.items():
        role, _, name = key
        totals[role, name] += runtime - before.get(key, 0)
    return totals


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("case", choices=("layout", "canvas", "canvas_frames"))
    args = parser.parse_args()
    readings = []
    result = measure(args.executable, args.case, inspect=lambda pid: readings.append(snapshot(pid)))
    times = by_name(*readings)
    if sum(times.values()) <= 0:
        raise RuntimeError("no CPU time available in /proc/*/task/*/schedstat")
    print(f"{args.case} took {result[args.case + '_ms']:.1f} ms of wall time.")
    print("CPU time by thread name between snapshots, including input and result delivery")
    for (role, name), ns in times.most_common():
        if ns >= 100_000:
            print(f"{ns / 1e6:9.1f} ms  {role:5}  {name}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
        sys.exit(f"threads: {error}")
