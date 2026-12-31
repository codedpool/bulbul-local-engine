#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (c) 2026 Romanch Roshan Singh
"""Downloads the sherpa-onnx native archive for one platform into
sherpa-archives/ and refuses it unless it matches the pinned sha256, so a build
never trusts whatever the download host serves.

    python scripts/fetch_sherpa.py <platform>
"""
import hashlib
import json
import sys
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    pins = json.loads((HERE / "sherpa-archives.json").read_text(encoding="utf-8"))
    pin = pins["archives"][sys.argv[1]]
    folder = HERE.parent / "sherpa-archives"
    folder.mkdir(exist_ok=True)
    dest = folder / pin["name"]
    url = (f"https://github.com/k2-fsa/sherpa-onnx/releases/download/"
           f"v{pins['sherpa_onnx_version']}/{pin['name']}")
    urllib.request.urlretrieve(url, dest)
    digest = hashlib.sha256(dest.read_bytes()).hexdigest()
    if digest != pin["sha256"]:
        sys.exit(f"{pin['name']}: sha256 {digest} does not match the pinned {pin['sha256']}")
    print("verified", pin["name"])


if __name__ == "__main__":
    main()
