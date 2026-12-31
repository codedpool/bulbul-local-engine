#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (c) 2026 Romanch Roshan Singh
"""Builds crates/core/menu.json from models.json.

To add a model, add an entry to models.json and run this. Every size and sha256
in the menu comes from the real file, never typed by hand: archives are
downloaded once (cached), hashed, cross-checked against the digest GitHub
publishes when there is one, and opened to learn their contents; Hugging Face
files take size and sha256 from the repository's LFS metadata and are pinned to
a commit.

A model already in the menu keeps its files as they are unless its entry here
points somewhere else or it is named with --rebuild. Its description (name,
claims, licence, ...) is always taken from models.json.

Usage:
  python build_menu.py                     # add new and changed models
  python build_menu.py --rebuild ID ...    # fetch these again
  python build_menu.py --inspect ID        # list what's inside a model's source

Standard library only. Set GITHUB_TOKEN if you hit GitHub's anonymous rate limit.
"""
import argparse
import datetime
import functools
import hashlib
import json
import os
import re
import sys
import tarfile
import tempfile
import time
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
SPECS = os.path.join(HERE, "models.json")
OUT = os.path.join(HERE, "..", "crates", "core", "menu.json")
HF = "https://huggingface.co"
SMALL_FILE = 5 * 1024 * 1024  # non-LFS files below this are hashed here
AGENT = {"User-Agent": "bulbul-engine-menu"}
# Copied from the entry in models.json as they are.
DESCRIPTION = ["id", "name", "claims", "backend", "type", "languages", "multilingual",
               "experimental", "license"]
OPTIONAL = ["memory_mb", "max_chunk_seconds", "platforms", "min_engine"]


def open_url(url):
    req = urllib.request.Request(url, headers=dict(AGENT))
    token = os.environ.get("GITHUB_TOKEN")
    if token and url.startswith("https://api.github.com/"):
        # Unredirected, so a redirect to another host never receives the token.
        req.add_unredirected_header("Authorization", f"Bearer {token}")
    return urllib.request.urlopen(req, timeout=120)


def http_json(url):
    with open_url(url) as r:
        return json.load(r)


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def download(url, dest):
    if os.path.exists(dest):
        return
    part = dest + ".part"
    print(f"  downloading {url}", file=sys.stderr)
    with open_url(url) as r, open(part, "wb") as f:
        while chunk := r.read(1 << 20):
            f.write(chunk)
    os.replace(part, dest)


@functools.lru_cache(maxsize=None)
def release_assets(repo, tag):
    """A release's assets by name, listed once a run: GitHub limits requests."""
    release = http_json(f"https://api.github.com/repos/{repo}/releases/tags/{tag}")
    out, page = {}, 1
    while True:
        batch = http_json(f"https://api.github.com/repos/{repo}/releases/{release['id']}"
                          f"/assets?per_page=100&page={page}")
        if not batch:
            return out
        out.update({a["name"]: a for a in batch})
        page += 1


def github_digest(repo, tag, name):
    """The sha256 GitHub publishes for a release asset; None for older ones."""
    asset = release_assets(repo, tag).get(name) or sys.exit(f"{repo} {tag}: no asset called {name}")
    digest = asset.get("digest")
    return digest.split(":", 1)[-1] if digest else None


def from_archive(spec, cache, inspect):
    a = spec["archive"]
    url = f"https://github.com/{a['github']}/releases/download/{a['tag']}/{a['file']}"
    path = os.path.join(cache, os.path.basename(a["file"]))
    download(url, path)
    got = sha256_file(path)
    published = github_digest(a["github"], a["tag"], a["file"])
    if published and published != got:
        sys.exit(f"{a['file']}: sha256 {got} doesn't match the published {published}")

    keep = re.compile(a.get("keep", ".*"))
    top, kept = None, []
    # One streaming pass, hashing every kept file as it goes by. Nothing is
    # extracted to disk.
    with tarfile.open(path, "r|bz2") as tar:
        for member in tar:
            if not member.isfile():
                continue
            full = member.name[2:] if member.name.startswith("./") else member.name
            first, _, rest = full.partition("/")
            if not rest:
                sys.exit(f"{a['file']}: {full} isn't inside a top-level folder")
            if top is None:
                top = first
            elif first != top:
                sys.exit(f"{a['file']}: two top-level folders, {top} and {first}")
            if inspect:
                print(f"   {member.size:>13,}  {rest}")
                continue
            if ("test_wavs" in rest or rest.startswith(".")
                    or rest.lower().endswith((".md", ".wav")) or not keep.search(rest)):
                continue
            h = hashlib.sha256()
            f = tar.extractfile(member)
            for chunk in iter(lambda: f.read(1 << 20), b""):
                h.update(chunk)
            kept.append(dict(path=rest, size=member.size, sha256=h.hexdigest()))
    kept.sort(key=lambda f: f["path"])
    size = os.path.getsize(path)
    source = dict(type="archive", url=url, size=size, sha256=got, format="tar_bz2",
                  strip_prefix=top, files=kept)
    return source, size, sum(f["size"] for f in kept)


def from_huggingface(spec, inspect):
    h = spec["huggingface"]
    repo = h["repo"]
    rev = h.get("revision") or http_json(f"{HF}/api/models/{repo}")["sha"]
    tree = {t["path"]: t for t in http_json(f"{HF}/api/models/{repo}/tree/{rev}?recursive=true")
            if t["type"] == "file"}
    if inspect:
        for name, t in sorted(tree.items()):
            print(f"   {t['size']:>13,}  {name}")
        return None, 0, 0
    files = []
    for name in h["files"]:
        t = tree.get(name)
        if not t:
            sys.exit(f"{repo}: {name} not found at {rev}")
        sha = (t.get("lfs") or {}).get("oid")
        if not sha:
            if t["size"] > SMALL_FILE:
                sys.exit(f"{repo}/{name}: large file without LFS metadata")
            with open_url(f"{HF}/{repo}/resolve/{rev}/{name}") as r:
                sha = hashlib.sha256(r.read()).hexdigest()
        files.append(dict(path=name, size=t["size"], sha256=sha))
    total = sum(f["size"] for f in files)
    return dict(type="files", base_url=f"{HF}/{repo}/resolve/{rev}", files=files), total, total


def points_at_the_same_files(spec, entry):
    source = entry["source"]
    if "archive" in spec:
        a = spec["archive"]
        return (source["type"] == "archive"
                and source["url"].endswith(f"/{a['tag']}/{a['file']}"))
    h = spec["huggingface"]
    prefix = f"{HF}/{h['repo']}/resolve/{h.get('revision', '')}"
    return (source["type"] == "files" and source["base_url"].startswith(prefix)
            and sorted(f["path"] for f in source["files"]) == sorted(h["files"]))


def check_layout(spec, files):
    names = {f["path"] for f in files}
    for role, path in spec["layout"].items():
        if path not in names and not any(n.startswith(path + "/") for n in names):
            sys.exit(f"{spec['id']}: layout {role} -> {path} isn't a kept file ({sorted(names)})")


def build_entry(spec, old, cache, rebuild):
    entry = {k: spec[k] for k in DESCRIPTION}
    entry.update({k: spec[k] for k in OPTIONAL if k in spec})
    if old and not rebuild and points_at_the_same_files(spec, old):
        source = old["source"]
        download_bytes, disk_bytes = old["download_bytes"], old["disk_bytes"]
    else:
        print(f"{spec['id']}: fetching", file=sys.stderr)
        if "archive" in spec:
            source, download_bytes, disk_bytes = from_archive(spec, cache, False)
        else:
            source, download_bytes, disk_bytes = from_huggingface(spec, False)
    check_layout(spec, source["files"])
    entry.update(source=source, layout=spec["layout"],
                 download_bytes=download_bytes, disk_bytes=disk_bytes)
    return entry


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rebuild", nargs="*", default=[])
    ap.add_argument("--inspect")
    ap.add_argument("--cache", default=os.path.join(tempfile.gettempdir(), "bulbul-engine-menu"))
    args = ap.parse_args()
    os.makedirs(args.cache, exist_ok=True)

    with open(SPECS, encoding="utf-8") as f:
        specs = json.load(f)["models"]
    ids = [s["id"] for s in specs]
    for wanted in args.rebuild + ([args.inspect] if args.inspect else []):
        if wanted not in ids:
            sys.exit(f"no model called {wanted} in models.json")

    if args.inspect:
        spec = specs[ids.index(args.inspect)]
        if "archive" in spec:
            from_archive(spec, args.cache, True)
        else:
            from_huggingface(spec, True)
        return

    with open(OUT, encoding="utf-8") as f:
        menu = json.load(f)
    old = {m["id"]: m for m in menu["models"]}
    models = [build_entry(s, old.get(s["id"]), args.cache, s["id"] in args.rebuild) for s in specs]
    if models == menu["models"]:
        print("nothing changed")
        return
    menu.update(version=max(menu["version"] + 1, int(time.time())), generated=datetime.date.today().isoformat(),
                models=models)
    with open(OUT, "w", encoding="utf-8", newline="\n") as f:
        json.dump(menu, f, indent=2, ensure_ascii=False)
        f.write("\n")
    print(f"wrote version {menu['version']} with {len(models)} models")


if __name__ == "__main__":
    main()
