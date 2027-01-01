#!/usr/bin/env python3
"""The web platform tests by area: Varco beside Servo's own build.

    table.py report.json...                 the table, from the reports of `run`
    table.py --worse report.json...         the tests that pass less than known.txt says, and an error if there are any
    table.py --known run run run...         writes known.txt anew, from the folders of three or more runs of all the tests

A test passes when all of its checks do, as wpt.fyi counts. Of a test in more reports of one run the best counts: it
had another try. For known.txt that of the worst run, whatever the test is about, so that one which passes only at
times is not taken for mended.
"""

import collections
import gzip
import json
from pathlib import Path
import sys
import urllib.request

KNOWN = Path(__file__).with_name("known.txt")
# Servo's own run on wpt.fyi, and the revision of the tests it ran.
REVISION = "b4f5c7411b8847accedc6d6601f376444633c2cf"
SERVO = f"https://storage.googleapis.com/wptd/{REVISION}/servo-Servo_0.9.0-0528e6efb-linux-22.04-5b7bf33baf-summary_v2.json.gz"


def read(reports):
    """How many checks of each test passed, and of how many. The test itself is one of them."""
    results = {}
    for report in reports:
        for test in json.loads(Path(report).read_text())["results"]:
            checks = [test["status"] in ("OK", "PASS"), *(check["status"] == "PASS" for check in test["subtests"])]
            result = (sum(checks), len(checks))
            old = results.get(test["test"], result)
            # One that stopped halfway has fewer checks.
            results[test["test"]] = max(old, result, key=lambda it: (it[0] == it[1], it[0]))
    return results


def servo():
    with urllib.request.urlopen(SERVO) as answer:
        data = answer.read()
    tests = json.loads(gzip.decompress(data) if data[:2] == b"\x1f\x8b" else data)
    return {name: test["s"] in ("O", "P") and test["c"][0] == test["c"][1] for name, test in tests.items()}


def table(ours):
    # Of a part of the tests, the same part.
    theirs = {name: whole for name, whole in servo().items() if name in ours}
    areas = collections.defaultdict(lambda: [0, 0, 0, 0])
    for column, results in ((0, {name: good == all_ for name, (good, all_) in ours.items()}), (2, theirs)):
        for name, whole in results.items():
            for area in (name.split("/")[1], ""):
                areas[area][column] += whole
                areas[area][column + 1] += 1
    print("| Area | Tests | Varco | Servo |\n| --- | --- | --- | --- |")
    for area, (good, count, servo_good, servo_count) in sorted(areas.items(), key=lambda it: -it[1][1]):
        if count:
            share = f"{100 * servo_good / servo_count:.1f}" if servo_count else ""
            print(f"| {f'`{area}`' if area else '**All**'} | {count} | {100 * good / count:.1f} | {share} |")


def known():
    lines = (line.rsplit(" ", 1) for line in KNOWN.read_text().splitlines())
    return {name: int(good) for name, good in lines}


def main():
    if sys.argv[1] == "--revision":
        print(REVISION)
    elif sys.argv[1] == "--known":
        runs = [read(Path(run).rglob("*.json")) for run in sys.argv[2:]]
        if len(runs) < 3 or any(run.keys() != runs[0].keys() for run in runs):
            sys.exit("known.txt takes three or more runs, each of all the tests: one alone calls mended what passes at times")
        worst = {name: min((run[name] for run in runs), key=lambda it: (it[0] == it[1], it[0])) for name in runs[0]}
        short = {name: good for name, (good, count) in worst.items() if good < count}
        KNOWN.write_text("".join(f"{name} {good}\n" for name, good in sorted(short.items())))
    elif sys.argv[1] == "--worse":
        before = known()
        worse = [name for name, (good, count) in read(sys.argv[2:]).items() if good < before.get(name, count)]
        print("\n".join(sorted(worse)))
        sys.exit(bool(worse))
    else:
        table(read(sys.argv[1:]))


if __name__ == "__main__":
    main()
