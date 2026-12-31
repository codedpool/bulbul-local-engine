#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (c) 2026 Romanch Roshan Singh
"""Packs what the release workflows built into the files they publish.

`<built>/<platform>/` holds one platform's programs.

  release.py backends <built> <out> <url-base>
      Packs each sherpa-onnx worker and the Python runner, and writes
      <out>/own-components.json listing them.
  release.py components <own.json> <out.json>
      The third-party builds of crates/core/components.json plus our own.
      <own.json> may be that file or a whole published list, of which only
      our own entries are kept.
  release.py manifest <built> <out> <url-base>
      Packs each engine program and writes <out>/engine-manifest.json.

Sign the JSON files afterwards.
"""
import gzip
import hashlib
import json
import re
import shutil
import sys
import tarfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OWN = ("sherpa", "runner")
SERVERS = {
    ("llamacpp", "macos-x86_64", "cpu"),
    ("whispercpp", "macos-x86_64", "cpu"),
    ("whispercpp", "macos-aarch64", "metal"),
    *(("whispercpp", f"{os}-{arch}", "vulkan")
      for os in ("windows", "linux") for arch in ("x86_64", "aarch64")),
}


def managed(c):
    return c["name"] in OWN or (c["name"], c["platform"], c["variant"]) in SERVERS

PROTOCOL_SRC = ROOT / "crates" / "protocol" / "src" / "lib.rs"


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def version():
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    return re.search(r'^\[workspace\.package\][^\[]*?^version\s*=\s*"([^"]+)"', text, re.M | re.S).group(1)


def platforms(built):
    return sorted(p for p in Path(built).iterdir() if p.is_dir())


def program_in(folder, stem):
    for name in (stem, stem + ".exe"):
        if (folder / name).is_file():
            return folder / name
    sys.exit(f"no {stem} in {folder}")


def pack_gz(source, dest):
    # mtime=0 so the same program always gives the same file.
    with open(source, "rb") as i, gzip.GzipFile(dest, "wb", compresslevel=9, mtime=0) as o:
        shutil.copyfileobj(i, o)


def write_json(path, value):
    Path(path).write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8", newline="\n")


def component(name, platform, path, base, fmt, program):
    return dict(name=name, version=version(), platform=platform, variant="cpu",
                url=f"{base}/{path.name}", size=path.stat().st_size, sha256=sha256(path),
                format=fmt, program=program)


def pack_runner(out):
    archive = out / f"bulbul-engine-runner-{version()}.tar.gz"
    runner = ROOT / "runner"

    def clean(info):
        if "__pycache__" in info.name:
            return None
        info.mtime, info.uid, info.gid, info.uname, info.gname = 0, 0, 0, "", ""
        return info

    with gzip.GzipFile(archive, "wb", compresslevel=9, mtime=0) as gz, \
            tarfile.open(fileobj=gz, mode="w") as tar:
        for path in sorted(runner.iterdir()):
            tar.add(path, arcname=path.name, filter=clean)
    return archive


def backends(built, out, base):
    out.mkdir(parents=True, exist_ok=True)
    runner = pack_runner(out)
    own = []
    for folder in platforms(built):
        worker = program_in(folder, "bulbul-engine-sherpa")
        packed = out / f"bulbul-engine-sherpa-{version()}-{folder.name}.gz"
        pack_gz(worker, packed)
        own.append(component("sherpa", folder.name, packed, base, "gz", worker.name))
        # PyTorch publishes no builds for Intel Macs.
        if folder.name != "macos-x86_64":
            own.append(component("runner", folder.name, runner, base, "tar_gz", "server.py"))
    if len(platforms(built)) != 6:
        sys.exit("incomplete worker matrix")
    for name, platform, variant in sorted(SERVERS):
        folder = Path("staged") / f"server-{name}-{platform}-{variant}"
        server = program_in(folder, "whisper-server" if name == "whispercpp" else "llama-server")
        packed = out / f"bulbul-engine-{name}-{version()}-{platform}-{variant}.gz"
        pack_gz(server, packed)
        c = component(name, platform, packed, base, "gz", server.name)
        c["variant"] = variant
        own.append(c)
    write_json(out / "own-components.json", {"components": own})


def components(own_file, out):
    pinned = json.loads((ROOT / "crates" / "core" / "components.json").read_text(encoding="utf-8"))
    own = json.loads(Path(own_file).read_text(encoding="utf-8"))["components"]
    merged = [c for c in pinned["components"] if not managed(c)]
    merged += [c for c in own if managed(c)]
    keys = {(c["name"], c["platform"], c["variant"]) for c in merged}
    if len(keys) != len(merged) or not SERVERS <= keys:
        sys.exit("duplicate or missing native server builds")
    write_json(out, {"schema": 1, "version": int(time.time()), "components": merged})


def manifest(built, out, base):
    out.mkdir(parents=True, exist_ok=True)
    protocol = int(re.search(r"PROTOCOL_VERSION:\s*u32\s*=\s*(\d+)",
                             PROTOCOL_SRC.read_text(encoding="utf-8")).group(1))
    assets = {}
    for folder in platforms(built):
        exe = program_in(folder, "bulbul-engine")
        packed = out / f"bulbul-engine-{version()}-{folder.name}.gz"
        pack_gz(exe, packed)
        assets[folder.name] = dict(url=f"{base}/{packed.name}", size=packed.stat().st_size,
                                   sha256=sha256(packed), exe_size=exe.stat().st_size,
                                   exe_sha256=sha256(exe))
    write_json(out / "engine-manifest.json",
               dict(schema=1, version=version(), protocol=protocol, assets=assets))


def main():
    args = sys.argv[1:]
    if len(args) == 4 and args[0] in ("backends", "manifest"):
        (backends if args[0] == "backends" else manifest)(args[1], Path(args[2]), args[3].rstrip("/"))
    elif len(args) == 3 and args[0] == "components":
        components(args[1], args[2])
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
