#!/usr/bin/env python3
"""Writes the license notices of everything inside a theONEBOT package.

Usage: third_party_licenses.py <out.txt> <target-triple>
Reads the crates of both Cargo workspaces and the dashboard's runtime packages.
"""

import json
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
NAMES = ("license", "licence", "copying", "notice", "unlicense", "copyright")


def crates(target: str) -> dict[str, tuple[str, Path]]:
    found = {}
    for manifest in (ROOT / "Cargo.toml", ROOT / "apps/desktop/Cargo.toml"):
        cmd = ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target, "--manifest-path", manifest]
        meta = json.loads(subprocess.run(cmd, check=True, capture_output=True).stdout)
        used = {node["id"] for node in meta["resolve"]["nodes"]}
        for p in meta["packages"]:
            if p["source"] and p["id"] in used:
                found[f"{p['name']} {p['version']}"] = (p["license"] or "see text", Path(p["manifest_path"]).parent)
    return found


def npm() -> dict[str, tuple[str, Path]]:
    modules = ROOT / "dashboard" / "node_modules"
    todo = list(json.loads((ROOT / "dashboard" / "package.json").read_text("utf-8"))["dependencies"])
    found = {}
    while todo:
        folder = modules / todo.pop()
        p = json.loads((folder / "package.json").read_text("utf-8"))
        key = f"{p['name']} {p['version']}"
        if key not in found:
            found[key] = (p.get("license", "see text"), folder)
            todo += p.get("dependencies", {})
    return found


def main() -> None:
    out, target = Path(sys.argv[1]), sys.argv[2]
    packages = crates(target) | npm()
    texts: dict[str, list[str]] = defaultdict(list)
    for name, (_, folder) in sorted(packages.items()):
        for f in sorted(folder.iterdir()):
            if f.is_file() and f.name.lower().startswith(NAMES):
                texts["\n".join(f.read_text("utf-8", "replace").split("\n")).strip()].append(name)
    lines = ["Third-party software in theONEBOT", "=" * 33, ""]
    lines += [f"{name}  ({spdx})" for name, (spdx, _) in sorted(packages.items())]
    for text, users in texts.items():
        lines += ["", "-" * 78, "Used by: " + ", ".join(dict.fromkeys(users)), "", text]
    out.write_text("\n".join(lines) + "\n", "utf-8")
    print(f"{out.name}: {len(packages)} packages, {len(texts)} distinct texts")


if __name__ == "__main__":
    main()
