#!/usr/bin/env python3
"""The licenses of everything built into the program, in one text for the packages.

    packaging/licenses.py <target triple> [<package> <output folder>] [--native-browser | --reader]
    With only a target, print the browser package licenses to stdout.

Cargo downloads what it has not yet: also packages that only tests use.
"""

import argparse
import json
import pathlib
import shutil
import subprocess
import sys

NAMES = ("license", "licence", "copying", "notice", "unlicense", "copyright")

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("target")
parser.add_argument("package", nargs="?")
parser.add_argument("destination", nargs="?")
browser = parser.add_mutually_exclusive_group()
browser.add_argument("--native-browser", dest="feature", action="store_const", const="native")
browser.add_argument("--reader", dest="feature", action="store_const", const="reader")
args = parser.parse_args()
if bool(args.package) != bool(args.destination):
    parser.error("Provide both a package and an output folder")
target, product, destination = args.target, args.package or "varco-browser", args.destination
run = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target]
if args.feature:
    if product != "varco-browser":
        parser.error("Selecting a browser feature requires varco-browser")
    run += ["--no-default-features", "--features", f"varco-browser/{args.feature}"]
data = json.loads(subprocess.run(run, check=True, stdout=subprocess.PIPE).stdout)
packages = {package["id"]: package for package in data["packages"]}
nodes = {node["id"]: node for node in data["resolve"]["nodes"]}

# What the program is linked with: not what only its build or its tests use.
wanted, left = set(), [p["id"] for p in data["packages"] if p["name"] == product and p["id"] in data["workspace_members"]]
if not left:
    sys.exit(f"Unknown workspace package {product}")
while left:
    one = left.pop()
    if one in wanted:
        continue
    wanted.add(one)
    left += [dep["pkg"] for dep in nodes[one]["deps"] if any(kind["kind"] is None for kind in dep["dep_kinds"])]

texts = {}
for package in sorted((packages[one] for one in wanted), key=lambda p: (p["name"], p["version"])):
    folder = pathlib.Path(package["manifest_path"]).parent
    name = f"{package['name']} {package['version']} ({package['license'] or 'see its text'})"
    files = sorted(f for f in folder.iterdir() if f.is_file() and f.name.lower().startswith(NAMES))
    text = "\n\n".join(f.read_text("utf-8", "replace").strip() for f in files)
    texts.setdefault(text, []).append(f"{name}  {package['repository'] or ''}".rstrip())

out = ["Varco is under the Mozilla Public License 2.0 (LICENSE). It is built with the packages below, each under its own license."]
for text, names in sorted(texts.items(), key=lambda item: item[1][0].lower()):
    out.append("=" * 100 + "\n" + "\n".join(names) + ("\n\n" + text if text else "\n\nIts license is the one named above; the package has no text of it."))
report = "\n\n".join(out) + "\n"
if destination is None:
    sys.stdout.buffer.write(report.encode())
    sys.exit(0)

out_dir = pathlib.Path(destination)
out_dir.mkdir(parents=True, exist_ok=True)
(out_dir / "PACKAGES.txt").write_bytes(report.encode())
shutil.copyfile("LICENSE", out_dir / "LICENSE.txt")
shutil.copyfile("crates/ui/assets/fonts/Inter-LICENSE.txt", out_dir / "Inter-LICENSE.txt")
shutil.copyfile("crates/ui/assets/icons/LICENSE.txt", out_dir / "ICONS-LICENSE.txt")
