#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-only
"""Ship only explicitly selected, compact native models in the Android ZIP."""
import json
from pathlib import Path
import sys


def main(source, destination):
    menu = json.loads(Path(source).read_text(encoding="utf-8"))
    selected = []
    for entry in menu["models"]:
        if "android" not in entry.get("platforms", []):
            continue
        if entry["backend"] not in ("sherpa", "whispercpp") or entry["disk_bytes"] > 100 * 1024**2:
            sys.exit(f"Review the mobile footprint of {entry['id']} before shipping")
        selected.append(entry)
    if not selected:
        sys.exit("No Android models selected")
    menu["models"] = selected
    Path(destination).write_text(json.dumps(menu, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"Packaged {len(selected)} Android models")


if __name__ == "__main__":
    main(*sys.argv[1:])
