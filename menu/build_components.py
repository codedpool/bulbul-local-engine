#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (c) 2026 Romanch Roshan Singh
"""Builds crates/core/components.json from components.json.

Sizes and sha256 are the ones GitHub publishes for each release asset, and each
archive is downloaded once, checked against them and opened to find where the
program sits inside it.

Usage:
  python build_components.py

Standard library only. Set GITHUB_TOKEN if you hit GitHub's anonymous rate limit.
"""
import json
import os
import sys
import tarfile
import tempfile
import zipfile

from build_menu import download, http_json, sha256_file

HERE = os.path.dirname(os.path.abspath(__file__))
SPECS = os.path.join(HERE, "components.json")
OUT = os.path.join(HERE, "..", "crates", "core", "components.json")
FORMATS = {".zip": "zip", ".tar.gz": "tar_gz", ".tar.bz2": "tar_bz2"}


def assets_of(repo, tag):
    release = http_json(f"https://api.github.com/repos/{repo}/releases/tags/{tag}")
    out, page = {}, 1
    while True:
        batch = http_json(f"https://api.github.com/repos/{repo}/releases/{release['id']}"
                          f"/assets?per_page=100&page={page}")
        if not batch:
            return out
        out.update({a["name"]: a for a in batch})
        page += 1


def find_program(path, fmt, program, platform):
    name = program + (".exe" if platform.startswith("windows") else "")
    if fmt == "zip":
        with zipfile.ZipFile(path) as z:
            names = z.namelist()
    else:
        with tarfile.open(path) as t:
            names = [m.name for m in t.getmembers() if m.isfile()]
    found = [n[2:] if n.startswith("./") else n for n in names if n.rsplit("/", 1)[-1] == name]
    if len(found) != 1:
        sys.exit(f"{os.path.basename(path)}: expected one {name}, found {found}")
    return found[0]


def main():
    cache = os.path.join(tempfile.gettempdir(), "bulbul-engine-menu")
    os.makedirs(cache, exist_ok=True)
    with open(SPECS, encoding="utf-8") as f:
        specs = json.load(f)["components"]
    built = []
    for spec in specs:
        assets = assets_of(spec["github"], spec["tag"])
        for b in spec["builds"]:
            asset = assets.get(b["file"]) or sys.exit(f"{spec['tag']}: no asset {b['file']}")
            digest = asset.get("digest") or sys.exit(f"{b['file']}: GitHub publishes no digest")
            sha = digest.split(":", 1)[-1]
            path = os.path.join(cache, b["file"])
            download(asset["browser_download_url"], path)
            if os.path.getsize(path) != asset["size"] or sha256_file(path) != sha:
                sys.exit(f"{b['file']}: the download doesn't match what GitHub publishes")
            fmt = next(v for k, v in FORMATS.items() if b["file"].endswith(k))
            built.append(dict(
                name=spec["name"], version=spec["tag"], platform=b["platform"],
                variant=b["variant"], url=asset["browser_download_url"], size=asset["size"],
                sha256=sha, format=fmt,
                program=find_program(path, fmt, spec["program"], b["platform"])))

    with open(OUT, encoding="utf-8") as f:
        current = json.load(f)
    if current["components"] == built:
        print("nothing changed")
        return
    current.update(version=current["version"] + 1, components=built)
    with open(OUT, "w", encoding="utf-8", newline="\n") as f:
        json.dump(current, f, indent=2)
        f.write("\n")
    print(f"wrote version {current['version']} with {len(built)} builds")


if __name__ == "__main__":
    main()
