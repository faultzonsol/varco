#!/usr/bin/env python3
"""The licenses of everything built into the program, in one text for the packages.

    packaging/licenses.py <target triple> > LICENSES.txt

Cargo downloads what it has not yet: also packages that only tests use.
"""

import json
import pathlib
import subprocess
import sys

NAMES = ("license", "licence", "copying", "notice", "unlicense", "copyright")

target = sys.argv[1]
run = ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target]
data = json.loads(subprocess.run(run, check=True, stdout=subprocess.PIPE).stdout)
packages = {package["id"]: package for package in data["packages"]}
nodes = {node["id"]: node for node in data["resolve"]["nodes"]}

# What the program is linked with: not what only its build or its tests use.
wanted, left = set(), [p["id"] for p in data["packages"] if p["name"] == "varco-window"]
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
sys.stdout.reconfigure(encoding="utf-8", newline="\n")
print("\n\n".join(out))
