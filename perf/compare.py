#!/usr/bin/env python3
"""Measure a Varco binary or compare two on this machine, one pair at a time."""

import argparse
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import platform
from statistics import median
import subprocess
import sys

from measure import CASES, DEFAULT_CASES, measure


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as binary:
        for block in iter(lambda: binary.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def environment():
    cpu = platform.processor()
    cpuinfo = Path("/proc/cpuinfo")
    if cpuinfo.exists():
        cpu = next((line.split(":", 1)[1].strip() for line in cpuinfo.read_text().splitlines()
                    if line.startswith("model name")), cpu)
    return {
        "utc": datetime.now(timezone.utc).isoformat(),
        "system": platform.platform(),
        "cpu": cpu,
        "logical_cpus": os.cpu_count(),
        "python": platform.python_version(),
        "graphics": {k: os.environ[k] for k in ("GALLIUM_DRIVER", "LIBGL_ALWAYS_SOFTWARE",
                                                "MESA_LOADER_DRIVER_OVERRIDE", "VK_LOADER_DRIVERS_SELECT",
                                                "VARCO_CANVAS", "WGPU_BACKEND")
                     if k in os.environ},
    }


def collect(paths, case, runs, warmups):
    samples = []
    names = None
    for i in range(-warmups, runs):
        pair = {}
        # Alternate who runs first to share the effects of heat and caches.
        for label in (reversed(paths) if i % 2 else paths):
            try:
                values = measure(paths[label], case)
                # The sandbox can prevent the runner from reading page processes' PSS.
                required = values.keys() - {"tabs_pss_mib"} if case == "tabs" else values.keys()
                if not required or (names is not None and required != names):
                    raise ValueError(f"missing or inconsistent metrics: {values}")
                names = required
                for name, value in values.items():
                    if type(value) not in (int, float) or not math.isfinite(value) or value <= 0:
                        raise ValueError(f"invalid {name}: {value!r}")
            except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
                step = f"warmup {i + warmups + 1}" if i < 0 else f"run {i + 1}"
                raise RuntimeError(f"{case} {label}, {step}: {error}") from error
            pair[label] = values
        if i >= 0:
            samples.append(pair)
    return samples


def summarize(samples):
    metrics = {}
    for name in samples[0]["A"]:
        if any(name not in values for pair in samples for values in pair.values()):
            continue
        metric = {}
        for label in samples[0]:
            values = [pair[label][name] for pair in samples]
            middle = median(values)
            metric[label] = {"median": middle, "mad": median(abs(v - middle) for v in values)}
        if "B" in metric:
            # Keep each comparison close in time, even when the machine slows down.
            changes = [100 * (p["B"][name] / p["A"][name] - 1) for p in samples]
            metric["paired_change_pct"] = {"median": median(changes), "min": min(changes), "max": max(changes)}
        metrics[name] = metric
    return metrics


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("first", type=Path, help="baseline executable (A)")
    parser.add_argument("second", type=Path, nargs="?", help="candidate executable (B)")
    parser.add_argument("--case", action="append", choices=CASES, help="repeat to select cases (default: startup, tabs, layout, canvas)")
    parser.add_argument("--runs", type=int, default=5, help="measured runs per case and executable (default: 5)")
    parser.add_argument("--warmups", type=int, default=1, help="discarded runs before each case (default: 1)")
    parser.add_argument("--output", type=Path, help="write raw samples and summaries to this JSON file")
    args = parser.parse_args(argv)
    if args.runs < 1 or args.warmups < 0:
        parser.error("--runs must be positive and --warmups must be nonnegative")
    paths = {"A": args.first.resolve()}
    if args.second:
        paths["B"] = args.second.resolve()
    for path in paths.values():
        if not path.is_file() or not os.access(path, os.X_OK):
            parser.error(f"not an executable file: {path}")
        if args.output and args.output.exists() and args.output.samefile(path):
            parser.error("--output would overwrite an executable")

    folder = Path(__file__).resolve().parent
    files = [folder / "compare.py", folder / "measure.py", folder / "run", *sorted(folder.glob("pages/*.html"))]
    report = {
        "environment": environment(),
        "executables": {label: {"path": str(path), "sha256": sha256(path)} for label, path in paths.items()},
        "harness_sha256": {str(path.relative_to(folder)): sha256(path) for path in files},
        "runs": args.runs,
        "warmups": args.warmups,
        "cases": {},
    }
    print(f"Runs per case {args.runs}, warmups {args.warmups}. Lower is better. Values show median ± MAD.")
    for label, path in paths.items():
        print(f"{label} = {path}")
    if args.second:
        print("Change is the median of paired differences (B/A − 1), with the observed range.")
    for case in dict.fromkeys(args.case or DEFAULT_CASES):
        print(f"Measuring {case}...", file=sys.stderr)
        samples = collect(paths, case, args.runs, args.warmups)
        metrics = summarize(samples)
        report["cases"][case] = {"samples": samples, "metrics": metrics}
        if case == "tabs" and "tabs_pss_mib" not in metrics:
            print("PSS unavailable for at least one sample. No PSS summary.")
        for name, metric in metrics.items():
            fields = [f"{name:<20}"]
            for label in paths:
                fields.append(f"{label} {metric[label]['median']:.3f} ± {metric[label]['mad']:.3f}")
            if args.second:
                pct = metric["paired_change_pct"]
                fields.append(f"{pct['median']:+.1f}% [{pct['min']:+.1f}%, {pct['max']:+.1f}%]")
            print("  ".join(fields), flush=True)
    if args.output:
        args.output.write_text(json.dumps(report, indent=2, allow_nan=False) + "\n", encoding="utf-8")


if __name__ == "__main__":
    try:
        main()
    except (OSError, RuntimeError, ValueError) as error:
        sys.exit(f"compare: {error}")
